//! MCP 服务的标准错误日志跑着时也封顶（2026-11-28 帮手八十五，审计戊 1）：原来子进程的标准错误直接接到日志文件，只在
//! 拉起时看一次大小（过了 [`LARGEST`] 挪成 `.old`），跑着时一直往后长。现在中间接一根管道，一条小线程读了往文件里写，写到过
//! [`LARGEST`] 时照拉起时的规矩轮转：现在的挪成 `.old`（盖掉上一份），另开一份接着写。所以一个服务的日志最多约两份 [`LARGEST`]，
//! 留下的是末尾那一截。线程堵在读上，子进程关掉标准错误（退出）时读到结尾就退出，空闲时不醒。起不了管道、线程的照原来直接接文件。
//!
//! 服务起过脱离了它那一组、又拿着它的标准错误的后代（守护进程那一类）时，服务收掉以后管子的写端还开着，读不到结尾（2026-11-30
//! 帮手一百零四，复核第四节第 2 条：原来这条线程和两个描述符一直留着）。所以另有一根「收尾」的管子：线程同时等两头，调的一方
//! 收掉服务以后放下 [`Done`]，线程把管子里已有的读完（至多 [`DRAIN`] 次）就退出。之后那个后代再往标准错误写，写的是一根没人读的
//! 管子（`EPIPE`，没有忽略 `SIGPIPE` 的会被这个信号结束）；原来直接接文件时它一直往日志里写。

use std::fs::File;
use std::io::{PipeReader, PipeWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::stdio::{LARGEST, stderr};

/// 读标准错误的线程的栈：4 kB 的缓冲加上调用。
const STACK: usize = 32 * 1024;

/// 收尾以后最多再读几次（每次至多 4 kB）：后代一直在写的也不让线程留下。
const DRAIN: u32 = 256;

/// 收尾的那一头：子进程收掉以后放下它，读标准错误的线程读完管子里已有的就退出（见模块的说明）。
pub(crate) struct Done(#[allow(dead_code)] PipeWriter);

/// 子进程的标准错误接到 `path`（目录没有的建，太大的先挪成 `.old`，追加），跑着时封顶（见模块的说明）。另交回收尾的那一头：
/// 收掉子进程以后放下它；直接接文件的没有。
#[optimize(size)]
pub(crate) fn piped(path: &Path) -> std::io::Result<(Stdio, Option<Done>)> {
    let file = stderr(path)?;
    let (Ok((reader, writer)), Ok((stop, done))) = (std::io::pipe(), std::io::pipe()) else {
        return Ok((Stdio::from(file), None));
    };
    let size = file.metadata().map_or(0, |m| m.len());
    let at = path.to_path_buf();
    let started = std::thread::Builder::new()
        .name("stderr-log".into())
        .stack_size(STACK)
        .spawn(move || copy((reader, stop), file, size, &at));
    match started {
        Ok(_) => Ok((Stdio::from(writer), Some(Done(done)))),
        Err(_) => stderr(path).map(|f| (Stdio::from(f), None)),
    }
}

/// 读到结尾为止，或者收尾了（`stop` 的写端放下了）、管子里已有的读完了：写进 `file`（现在有 `size` 字节），过了上限轮转。写不进
/// 的丢掉（这只是给人看的线索），照样读，不让子进程堵在写满的管道上。
#[optimize(size)]
fn copy((mut from, stop): (PipeReader, PipeReader), mut file: File, mut size: u64, path: &Path) {
    use rustix::event::{PollFd, PollFlags, poll};
    let mut buf = [0u8; 4096];
    let mut drained = 0u32;
    loop {
        let mut fds = [
            PollFd::new(&from, PollFlags::IN),
            PollFd::new(&stop, PollFlags::IN),
        ];
        match poll(&mut fds, None) {
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => break,
        }
        let ready = !fds[0].revents().is_empty();
        if !fds[1].revents().is_empty() {
            drained += 1;
            if !ready || drained > DRAIN {
                break;
            }
        }
        if !ready {
            continue;
        }
        let n = match from.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        if size > 0
            && size + n as u64 > LARGEST
            && let Ok(fresh) = rotate(path)
        {
            file = fresh;
            size = 0;
        }
        if file.write_all(&buf[..n]).is_ok() {
            size += n as u64;
        }
    }
}

/// 现在的挪成 `.old`，另开一份。
#[optimize(size)]
fn rotate(path: &Path) -> std::io::Result<File> {
    let mut old = path.as_os_str().to_owned();
    old.push(".old");
    std::fs::rename(path, PathBuf::from(old))?;
    crate::private::options()
        .create(true)
        .append(true)
        .open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一个子进程往标准错误写 3 MiB（中文、表情）：日志和 `.old` 各不过上限，末尾那一截在最新的那一份里。
    #[test]
    fn a_chatty_stderr_is_rotated_while_it_runs() {
        let s = crate::fs::tests::Scratch::new("mcp-errlog");
        let log = s.0.join("logs/服务🙂.log");
        let script = "i=0; while [ $i -lt 30000 ]; do printf '第%05d行：错误🙂 abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz\\n' $i >&2; i=$((i+1)); done; printf '最后一行🎉\\n' >&2";
        // 收尾的那一头留到读完：这里等子进程自己关掉标准错误。
        let (errors, _done) = piped(&log).expect("接得上");
        let status = std::process::Command::new("/bin/sh")
            .args(["-c", script])
            .stderr(errors)
            .status()
            .expect("跑得起");
        assert!(status.success());
        let mut old = log.as_os_str().to_owned();
        old.push(".old");
        // 线程在子进程退出后读到结尾才写完最后一段：等它（最多 10 秒）。
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let text = loop {
            let text = std::fs::read_to_string(&log).unwrap_or_default();
            if text.ends_with("最后一行🎉\n") || std::time::Instant::now() > deadline {
                break text;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert!(text.ends_with("最后一行🎉\n"), "末尾在最新的一份里");
        let now = std::fs::metadata(&log).unwrap().len();
        let before = std::fs::metadata(PathBuf::from(old)).expect("轮转过").len();
        assert!(now <= LARGEST && before <= LARGEST, "{now} {before}");
        assert!(text.contains("错误🙂"), "中间的行照原样写下");
    }
}
