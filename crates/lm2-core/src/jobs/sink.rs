//! 后台命令的输出往哪里放、进程组（阶段 3 P2，照旧程序 `jobs/output.rs`、`shell/lifeline.rs`、`shell/process/group.rs`）：读管道的线程
//! 把读到的放进 [`Sink`]（前台只留开头和结尾，后台写进 `jobs/<编号>.out`，`\r\n` 换成 `\n`、不截，写过 [`OUTPUT_LIMIT`] 叫停）；结束了数出有多少
//! 个字、留最后一段；主程序没了命令跟着没（[`watcher`]）。

use super::locked;
use super::place::{Out, Place};
use super::run::{Ctl, TAIL, TAIL_BYTES};
use crate::jobs::Why;
use crate::mpsc;
use crate::tools::shell::{Capture, binary};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// 读输出的线程的栈：8 kB 的缓冲加上调用。
const READ_STACK: usize = 64 * 1024;
/// 一条后台命令的输出最多多少字节：100 MiB（2026-11-28 帮手八十五，审计戊 1；旧程序是 5 GiB）。写过了停下，回报的原因是
/// `too_large`；模型看的是回报里的最后一段和 `jobs output` 一页页读的，100 MiB 早够了。一个会话加起来的上限见 `budget.rs`。
pub(crate) const OUTPUT_LIMIT: u64 = 100 * 1024 * 1024;

pub(super) enum Held {
    /// 前台：只留开头、结尾，数一共多少字节、多少个字、多少行（[`Capture`]）。
    Keep(Capture),
    /// 后台：写进文件（应急模式写进内存，[`Out`]）；上一段最后是 `\r` 的记着（下一段开头是 `\n` 时去掉它）。
    File {
        file: Out,
        cr: bool,
    },
    Closed,
}

/// 读到的输出往哪里放。
pub(crate) struct Sink {
    pub(super) held: Mutex<Held>,
    written: AtomicU64,
    /// 写过上限时叫停的口子（后台的才有）。
    pub(super) over: Mutex<Option<mpsc::Sender<Ctl>>>,
}

impl Sink {
    /// 前台：只留开头和结尾。
    pub(crate) fn keep() -> Arc<Sink> {
        Arc::new(Sink {
            held: Mutex::new(Held::Keep(Capture::default())),
            written: AtomicU64::new(0),
            over: Mutex::new(None),
        })
    }

    pub(super) fn file(file: Out, control: mpsc::Sender<Ctl>) -> Arc<Sink> {
        Arc::new(Sink {
            held: Mutex::new(Held::File { file, cr: false }),
            written: AtomicU64::new(0),
            over: Mutex::new(Some(control)),
        })
    }

    fn write(&self, bytes: &[u8]) {
        let total = self
            .written
            .fetch_add(bytes.len() as u64, Ordering::Relaxed)
            + bytes.len() as u64;
        let mut limit = OUTPUT_LIMIT;
        match &mut *locked(&self.held) {
            Held::Keep(capture) => capture.push(bytes),
            held @ Held::File { .. } => {
                let Held::File { file, cr } = held else {
                    return;
                };
                limit = file.limit(OUTPUT_LIMIT);
                if file.write_all(&crlf(bytes, cr)).is_err() {
                    // 写不进去了（盘满了）：之后的都不写，命令照跑、照读，不卡在写满的管道上。
                    *held = Held::Closed;
                }
            }
            Held::Closed => {}
        }
        if total > limit
            && let Some(control) = locked(&self.over).take()
        {
            let _ = control.send(Ctl::Stop(Why::TooLarge, None));
        }
    }

    /// 前台读到的（拿走，之后读到的不再留）：挪到后台以后就是文件了，没有。
    pub(crate) fn take_kept(&self) -> Capture {
        match &mut *locked(&self.held) {
            Held::Keep(capture) => std::mem::take(capture),
            _ => Capture::default(),
        }
    }

    /// 前台读到的最近的 `most` 个字节（照 UTF-8 解，开头切断的半个字去掉）和一共读到了多少字节；不是前台的没有（U-2）。
    pub(crate) fn recent(&self, most: usize) -> Option<(u64, String)> {
        match &*locked(&self.held) {
            Held::Keep(capture) => Some((capture.bytes, capture.recent(most))),
            _ => None,
        }
    }

    pub(super) fn close(&self) {
        *locked(&self.held) = Held::Closed;
    }
}

/// `\r\n` 换成 `\n`：`cr` 记着上一段的最后是不是 `\r`（是的话先没写它）。
pub(super) fn crlf(bytes: &[u8], cr: &mut bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 1);
    for &b in bytes {
        if std::mem::take(cr) && b != b'\n' {
            out.push(b'\r');
        }
        if b == b'\r' {
            *cr = true;
        } else {
            out.push(b);
        }
    }
    out
}

/// 起一条读管道的线程：读到的放进 `sink`，监视的另交一份字给 `tee`；读完了往 `drained` 回一声。
pub(crate) fn pump(
    mut pipe: std::io::PipeReader,
    sink: Arc<Sink>,
    tee: Option<mpsc::Sender<String>>,
    drained: mpsc::Sender<()>,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("job-output".into())
        .stack_size(READ_STACK)
        .spawn(move || {
            let mut buf = [0u8; 8192];
            let mut partial: Vec<u8> = Vec::new();
            loop {
                match pipe.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        sink.write(&buf[..n]);
                        if let Some(tee) = &tee {
                            partial.extend_from_slice(&buf[..n]);
                            let text = whole_chars(&mut partial);
                            if !text.is_empty() && tee.send(text).is_err() {}
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            if let Some(tee) = &tee
                && !partial.is_empty()
            {
                let _ = tee.send(String::from_utf8_lossy(&partial).into_owned());
            }
            let _ = drained.send(());
            // 后台的：叫等它的那条线程马上看一眼退出了没有（[`Ctl::Eof`]）。
            if let Some(control) = locked(&sink.over).as_ref() {
                let _ = control.send(Ctl::Eof);
            }
        })
        .map(|_| ())
}

/// 读到的字节里完整的那些字（`\r\n` 换成 `\n`），末尾半个字留着等下一段。
fn whole_chars(partial: &mut Vec<u8>) -> String {
    let cut = match std::str::from_utf8(partial) {
        Ok(_) => partial.len(),
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        Err(_) => partial.len(),
    };
    let rest = partial.split_off(cut);
    let text = String::from_utf8_lossy(partial).replace("\r\n", "\n");
    *partial = rest;
    text
}

/// 主程序没了、后台命令跟着没（同旧程序 `shell/lifeline.rs`）：一根管道的写端只在这个进程手里，每条命令起来以后另起一个看门的
/// `/bin/sh`，标准输入是读端，读到结尾（这个进程没了，内核关掉了写端）就杀掉命令那一组（`$0`）。命令在自己的会话里
/// （`tools/shell/alone.rs`），看门的跨会话加不进它那一组，所以照组号杀；命令结束时起的一方先整组杀掉、收掉看门的，再给命令收尸，
/// 看门的活着时那个组号一直被命令占着（2026-11-27 帮手五十九；原来是命令起在看门的那一组里、看门的杀自己那一组 `kill 0`）。
const LIFELINE: &str = r#"while read -r _; do :; done; kill -s KILL -- "-$0""#;

/// 这个进程的那一根：第一次要用时建，一直拿到进程结束（写端不写）。建不起来的不起看门的。
fn lifeline() -> Option<&'static std::io::PipeReader> {
    static LINE: std::sync::OnceLock<Option<(std::io::PipeReader, std::io::PipeWriter)>> =
        std::sync::OnceLock::new();
    LINE.get_or_init(|| std::io::pipe().ok())
        .as_ref()
        .map(|(r, _)| r)
}

/// 起一个看着 `group` 那一组的看门的，自成一组：环境清空、工作目录 `/`、标准输入是生命线的读端。起不来的交回 `None`（命令照跑，
/// 只是主程序被 `kill -9` 时不跟着没）。
pub(crate) fn watcher(group: u32) -> Option<Child> {
    use std::os::unix::process::CommandExt;
    let reader = lifeline()?.try_clone().ok()?;
    Command::new(crate::tools::shell::program::SYSTEM_SH)
        .args(["-c", LIFELINE])
        .arg(group.to_string())
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::from(reader))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .ok()
}

/// 杀掉 `group` 这个进程组。组里已经没有进程的不碍事。
pub(crate) fn kill_pgid(group: u32) {
    use rustix::process::{Pid, Signal, kill_process_group};
    // Android 上先杀组长底下另开了会话的子孙（`tree.rs`，AD-55）。
    #[cfg(target_os = "android")]
    super::told::tree::kill_below(group);
    if let Some(pid) = i32::try_from(group).ok().and_then(Pid::from_raw) {
        let _ = kill_process_group(pid, Signal::KILL);
    }
}

/// 输出有多少个字（不是接续字节的每个字节算一个字）、最后一段（[`TAIL`] 个字以内）和它代表原来的多少个字；一个字都没有的没有
/// 最后一段。读不出来的都没有（回报里就不写输出）。边读边数，不整份读进内存。最后一段里的二进制段换成一行（CT-17，
/// [`crate::tools::shell::binary`]），它代表的字数把换掉的也算上；输出文件里存的是原文。
pub(super) fn counted(path: &Place) -> (Option<u64>, Option<(String, u64)>) {
    let Ok(mut file) = path.open() else {
        return (None, None);
    };
    let mut chars = 0u64;
    let mut end: VecDeque<u8> = VecDeque::new();
    let mut buf = [0u8; 8192];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                chars += buf[..n].iter().filter(|&&b| b & 0xC0 != 0x80).count() as u64;
                end.extend(&buf[..n]);
                let over = end.len().saturating_sub(TAIL_BYTES);
                end.drain(..over);
            }
            Err(_) => return (None, None),
        }
    }
    let end = end.make_contiguous();
    let tail = (chars > 0).then(|| {
        if binary::has_binary(end) {
            binary::Shown::of(&binary::pieces(end)).tail(TAIL)
        } else {
            let tail = tail_of(end, TAIL);
            let shown = tail.chars().count() as u64;
            (tail, shown)
        }
    });
    (Some(chars), tail)
}

/// 末尾的 `end` 字节里最后 `most` 个字（同旧程序 `tail_of`）：开头切在一个字中间的照替换字符解；不是从一行开头起的，下一行在
/// 后一半里的从下一行起。
pub(crate) fn tail_of(end: &[u8], most: usize) -> String {
    let text = String::from_utf8_lossy(end);
    let total = text.chars().count();
    if total <= most {
        return text.into_owned();
    }
    let start = text
        .char_indices()
        .nth(total - most)
        .map_or(text.len(), |(at, _)| at);
    let part = &text[start..];
    if text[..start].ends_with('\n') {
        return part.to_string();
    }
    match part.find('\n') {
        Some(at) if at < part.len() / 2 => part[at + 1..].to_string(),
        _ => part.to_string(),
    }
}

/// 输出的末尾一截（后台面板、正文里结束的那一行点开看的，同旧程序界面引擎的 `TAIL`：64 kB）：从中间截的头上半个字照替换字符读。
/// 读不了的是 `None`。
pub(crate) fn tail_bytes(path: &Place) -> Option<String> {
    use std::io::{Seek, SeekFrom};
    const END: u64 = 64 * 1024;
    let mut file = path.open().ok()?;
    let len = file.seek(SeekFrom::End(0)).ok()?;
    file.seek(SeekFrom::Start(len.saturating_sub(END))).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}
