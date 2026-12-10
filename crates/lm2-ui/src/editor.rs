//! 在这个终端里用编辑器写字（Miyu 终端 `editor.rs`）：`Ctrl+G` 写输入框、配置界面里写几行字的窗（提示词、具体描述）。用哪个编辑器、
//! 怎么跑；让出、收回屏幕在 `main.rs`。

use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

/// 用哪个编辑器：`$VISUAL`，没有的用 `$EDITOR`，都没有、都是空的用 `vi`。
pub fn command(var: impl Fn(&str) -> Option<String>) -> String {
    ["VISUAL", "EDITOR"]
        .into_iter()
        .filter_map(var)
        .map(|v| v.trim().to_string())
        .find(|v| !v.is_empty())
        .unwrap_or_else(|| "vi".to_string())
}

/// 用 `editor` 打开 `file`，等它退出，交回它怎么退的（2026-11-28 帮手七十九：非零退出、被信号结束的不取回草稿，`app/compose.rs`）。
/// `editor` 可以带参数（`code --wait`），照 shell 的样子拆。
///
/// # Errors
///
/// 起不来 `sh`。
pub fn run(editor: &str, file: &Path) -> io::Result<ExitStatus> {
    shell(editor, file).status()
}

fn shell(editor: &str, file: &Path) -> Command {
    let mut command = Command::new("sh");
    for var in crate::embed::VARS {
        command.env_remove(var);
    }
    command
        .env_remove(crate::rescue::API_KEY)
        .arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg("litemiyu-edit")
        .arg(file);
    command
}

/// 同 [`run`]，等的时候也看要结束的信号（`quit`，2026-11-28 帮手四十九）：原来主线程等编辑器、读按键的线程停着，编辑器开着时
/// 来的 `SIGTERM`、`SIGHUP` 要等编辑器退出才办。现在等编辑器的是一条小线程（退出了往一对本机套接字里写一个字节），主线程同时等
/// 它和信号的那几对：来了信号的先叫编辑器结束（`SIGTERM`，1 秒不退的 `SIGKILL`），交回是哪个信号，照收到信号退出。编辑器那头
/// 按的 `Ctrl+C`（`SIGINT`）不算。交回编辑器怎么退的（起不来、等不到的是错误）、来了哪个信号。
pub fn run_heeding(
    editor: &str,
    file: &Path,
    quit: Option<&crate::term::signals::Quit>,
) -> (io::Result<ExitStatus>, Option<i32>) {
    let Some(quit) = quit else {
        return (run(editor, file), None);
    };
    let mut child = match shell(editor, file).spawn() {
        Ok(child) => child,
        Err(e) => return (Err(e), None),
    };
    let pid = child.id();
    let pair = UnixStream::pair();
    let (knock, door) = match pair {
        Ok(pair) => pair,
        Err(_) => return (child.wait(), None),
    };
    let waiter = std::thread::Builder::new()
        .name("editor-wait".into())
        .stack_size(32 * 1024)
        .spawn(move || {
            let waited = child.wait();
            let _ = (&knock).write_all(&[1]);
            waited
        });
    let Ok(waiter) = waiter else {
        // 起不了等的线程：闭包没交出去，编辑器跟着闭包放掉了也照样跑着，等不到它。当成没等到办（2026-11-28 帮手七十九）：原来
        // 当成正常退出，草稿当场读回、删掉，编辑器后来存的字落进一个已经删了的文件；现在草稿文件留着，提示里写它在哪。
        return (Err(io::Error::other("couldn't wait for the editor")), None);
    };
    let mut signal = None;
    loop {
        match wait_for(&door, quit, None) {
            Ok(true) => break,
            Ok(false) => {}
            Err(_) => break,
        }
        if let Some(got) = quit.noticed_while_editing() {
            signal = Some(got);
            stop(pid, &door, quit);
            break;
        }
    }
    let ran = waiter
        .join()
        .unwrap_or_else(|_| Err(io::Error::other("couldn't wait for the editor")));
    (ran, signal)
}

/// 叫编辑器结束：`SIGTERM`，1 秒里没退的 `SIGKILL`。
fn stop(pid: u32, door: &UnixStream, quit: &crate::term::signals::Quit) {
    use rustix::process::{Pid, Signal, kill_process};
    let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return;
    };
    let _ = kill_process(pid, Signal::TERM);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
    while let Ok(false) = wait_for(door, quit, Some(until)) {
        if std::time::Instant::now() >= until {
            let _ = kill_process(pid, Signal::KILL);
            return;
        }
        // 又来了一个信号：上过膛，[`crate::term::signals::Quit::noticed`] 当场退。
        quit.noticed_while_editing();
    }
}

/// 等编辑器退出（`door` 有字，交回真）或者来了信号（交回假），最多等到 `until`（到点也交回假）。
fn wait_for(
    door: &UnixStream,
    quit: &crate::term::signals::Quit,
    until: Option<std::time::Instant>,
) -> io::Result<bool> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    loop {
        let mut fds: Vec<PollFd<'_>> = std::iter::once(door)
            .chain(quit.doors())
            .map(|d| PollFd::new(d, PollFlags::IN))
            .collect();
        let left = until.map(|at| at.saturating_duration_since(std::time::Instant::now()));
        if left.is_some_and(|l| l.is_zero()) {
            return Ok(false);
        }
        let timeout = left
            .map(Timespec::try_from)
            .transpose()
            .map_err(io::Error::other)?;
        match poll(&mut fds, timeout.as_ref()) {
            Ok(0) => return Ok(false),
            Ok(_) => return Ok(fds[0].revents().contains(PollFlags::IN)),
            Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(e.into()),
        }
    }
}

/// 主循环要让出终端去开的编辑器：用哪个、开哪个文件、开完以后做什么。
#[derive(Debug)]
pub struct Edit {
    /// 编辑器的命令。
    pub editor: String,
    /// 开的文件。
    pub file: PathBuf,
    /// 编辑器退出以后。
    pub then: Then,
}

/// 编辑器退出以后做什么。
#[derive(Debug)]
pub enum Then {
    /// 读回来放进输入框（`Ctrl+G`），临时文件删掉：写之前输入框里的样子（块照它接回去）。
    Compose(crate::input::Draft),
    /// 配置界面写几行字的窗里 `Ctrl+G`（提示词、具体描述，2026-11-30）：读回来放回那个窗里接着写，临时文件删掉。
    Sheet,
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::command;

    #[test]
    fn visual_comes_before_editor_and_blanks_do_not_count() {
        let env = |pairs: &[(&str, &str)]| {
            let map: HashMap<String, String> = pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            move |name: &str| map.get(name).cloned()
        };
        assert_eq!(command(env(&[("EDITOR", "vim")])), "vim");
        let both = env(&[("VISUAL", "nvim"), ("EDITOR", "vim")]);
        assert_eq!(command(both), "nvim");
        assert_eq!(command(env(&[("VISUAL", "  "), ("EDITOR", "vim")])), "vim");
        assert_eq!(command(env(&[])), "vi", "都没有的用 vi");
    }
}
