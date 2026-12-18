//! `shellhook say`、`shellhook report` 的前台（旧程序 `cli/shellhook/say.rs`）：前台的那个进程。shell 的脚本把那句话从标准
//! 输入交来，这里起一个后台的进程（`shellhook worker`，`crates/lm2/src/cli/shellhook/worker.rs`）去办，自己只做三件事：
//! 把终端切到原始模式并在任何退出的路上还原、把那句话交过去、等后台的进程说办完了。它一退出，shell 就回到提示符。
//!
//! 为什么分两个进程（施工线 shellhook 第三节「后台、循环和到点继续」）：后台命令、循环、到点继续都活在拿着会话的那个进程里，
//! 一轮结束以后提示符要马上回来、这些又不能跟着没了，所以拿着会话的进程要能比这一句活得久。这个仓库禁用 `unsafe`，不能
//! `fork`，后台的进程是再启动一次自己（`shellhook worker`）。新主干的后台命令（P2）、循环（P6）还没接上，后台的进程现在
//! 没有要等的，这一句办完就一起退出；留下来的那一套照旧程序搬了（`run.rs`）。
//!
//! 终端直接交给后台的进程用（它的标准输入、标准输出就是终端这个设备），不经这里转交字节：读按键用的是全屏界面那一套
//! （`reader.rs`、`term/`，同旧程序的 crossterm），它只认「0 号描述符是终端就读它」，接成套接字的话它会绕过这里自己去开
//! 终端。后台的进程和这个进程在同一个进程组里（shell 给这条命令的前台进程组），读得到按键、收得到终端变大小的信号。
//!
//! 终端的规矩：
//!
//! - 那句话是从管道交来的，读完以后终端另开一份来用（坑 P1；开的是终端的设备本身，见 `terminal`）。
//! - 原始模式在这一头进、这一头出：只关掉输入这一边的处理（不回显、不攒整行、`Ctrl+C` 是一个字节不是信号），输出照旧把换行
//!   补成回车换行。后台的进程崩了、被杀了，终端也由这一头还原（发行版是 `panic = "abort"`，另装了一个出错时还原的钩子）。
//! - 后台的进程说办完了以后不再读终端：之后敲的字留在终端自己的缓冲里，shell 回到提示符时自己读得到，不丢（坑 P8）。
//!
//! 读那句话、说错的字在命令行那一边（`crates/lm2/src/cli/shellhook/say.rs`）；这里是终端、进程、控制线这几样。

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::termios::{
    InputModes, LocalModes, OptionalActions, OutputModes, SpecialCodeIndex, Termios, tcgetattr,
    tcsetattr,
};

use super::wire::{Hello, ToFront, ToWorker};
use crate::term::terminal::{POP_KEYBOARD, PUSH_KEYBOARD, as_given};

/// 前台这一条命令带的选项（脚本给的，命令行那一边读好交来）。
#[derive(Debug, Default, Clone)]
pub struct Front {
    /// `--shell-pid`：哪个 shell 在调。
    pub shell_pid: Option<String>,
    /// `--terminal`：这个终端的记号。
    pub terminal: Option<String>,
    /// `--leftover`：提前敲的字写在哪。
    pub leftover: Option<String>,
    /// `--redo`：这一句是 `/edit` 改过的。
    pub redo: bool,
    /// `--reports`：这个 shell 接后台回报的信号。
    pub reports: bool,
    /// `report --pending`：只问有没有要印的。
    pub pending: bool,
    /// `report --above <行数>`：提示符在光标那一行上面占了几行。
    pub above: Option<String>,
}

impl Front {
    /// 原样带给后台进程的那几个（照旧程序的先后：`--shell-pid`、`--terminal`、`--leftover`）。
    #[optimize(size)]
    fn passed(&self) -> [(&'static str, Option<&str>); 3] {
        [
            ("shell-pid", self.shell_pid.as_deref()),
            ("terminal", self.terminal.as_deref()),
            ("leftover", self.leftover.as_deref()),
        ]
    }
}

/// 后台的进程退出以后请这一头接着做的。
enum After {
    /// 用这几个参数起全屏界面（`/config`、`/tui`）。
    Fullscreen(Vec<String>),
    /// 起配置引导，走完了把这句话再交一次。
    Setup,
}

/// 用 `args` 起这个程序的全屏界面，直接用终端 `tty`；等它退出，交回退出码。
///
/// 全屏界面按 `Ctrl+Z` 停的是它所在的整个进程组（`terminal::suspend`，2026-11-30 起；原来只停它自己，这个进程还在等它，shell
/// 看这一整个作业没停，不出提示符，人要再按一次，2026-11-28 F7）：这个进程跟着一起停。`fg` 回来以后这里叫醒全屏界面（shell
/// 不一定叫醒它：zsh 只叫醒这个进程），它接着画，这里接着等。
///
/// 全屏界面停了、这里却没跟着停的（别人只停了它，`kill -STOP`）：照原来的办，把这一整个进程组都停下，同终端发的 `Ctrl+Z`，
/// 回来以后同样叫醒它。两种照「看到它停了的时候，这个进程是不是已经被继续过」分（`SIGCONT` 的处理函数置一个标记）：一起停的，
/// 这里看到它停了的那一刻自己也正停着，往下走以前一定先收到 `fg` 的 `SIGCONT`；原来不分，回来以后照「它停了」又把整组停一遍，
/// `fg` 回不了全屏。fish 起的这一组是孤儿进程组，内核把 `SIGTSTP` 丢掉，全屏界面本来就停不下来。
#[optimize(size)]
fn fullscreen(tty: &File, args: &[String]) -> io::Result<u8> {
    use rustix::process::{Signal, WaitOptions, kill_current_process_group, waitpid};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let continued = Arc::new(AtomicBool::new(false));
    // 装不上的照原来的办（看到它停了就把整组停下）。
    let _hooked = signal_hook::flag::register(signal_hook::consts::SIGCONT, Arc::clone(&continued));
    let child = Command::new(std::env::current_exe()?)
        .args(args)
        .stdin(Stdio::from(tty.try_clone()?))
        .stdout(Stdio::from(tty.try_clone()?))
        .stderr(Stdio::from(tty.try_clone()?))
        .spawn()?;
    let pid = rustix::process::Pid::from_child(&child);
    loop {
        continued.store(false, Ordering::SeqCst);
        match waitpid(Some(pid), WaitOptions::UNTRACED) {
            Ok(Some((_, status))) if status.stopped() => {
                if !continued.swap(false, Ordering::SeqCst) {
                    let _stopped = kill_current_process_group(Signal::TSTP);
                }
                // 到这里是 `fg` 回来了：shell 只叫醒它认得的进程（zsh 只叫醒这个进程），全屏界面这时还停着，身上还挂着上面
                // 那个 `SIGTSTP`（它停着时收不走）。这里叫醒它：`SIGCONT` 同时清掉挂着的停止信号。
                let _woken = rustix::process::kill_process(pid, Signal::CONT);
            }
            Ok(Some((_, status))) => {
                return Ok(status
                    .exit_status()
                    .and_then(|code| u8::try_from(code).ok())
                    .unwrap_or(1));
            }
            Ok(None) | Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

/// 同一个终端留着的进程在的话接上它，不在的起后台的进程；等到它说这一句办完了，交回退出码。
///
/// # Errors
///
/// 起不了后台的进程、写不进控制线。
#[optimize(size)]
pub fn hand_over(parsed: &Front, text: &str) -> io::Result<u8> {
    // 终端：那句话是从管道交来的，标准输入不是它（坑 P1）。没有终端的（被别的程序调）照样办：后台的进程没有按键可读，
    // 印在这个进程的标准输出上。
    let tty = terminal();
    // 配置引导走过一趟了没有：走过的再交这一句时告诉后台的进程（`--asked`），还是没有模型的它不再问。
    let mut asked = false;
    loop {
        // 先进原始模式再把这一句交出去：中间没有「`Ctrl+C` 还是信号、后台的进程还没装好处理」的空当。
        let mut raw = tty.as_ref().and_then(|tty| Raw::enter(tty).ok());
        let (mut control, mut child) = match attach(parsed, Some(text)) {
            Some(control) => (control, None),
            None => {
                let (mut control, child) = spawn(parsed, tty.as_ref(), asked)?;
                ToWorker::Message(text.to_string()).write(&mut control)?;
                (control, Some(child))
            }
        };
        let said = wait(&mut control, &mut raw);
        drop(raw);
        let (said, after) = said?;
        // 后台的进程没说退出码就没了：它可能把光标藏着。没有脚本在后面亮光标的时候（直接敲这条命令）也亮回来。
        if said.is_none()
            && let Some(mut tty) = tty.as_ref()
        {
            use std::io::Write;
            drop(tty.write_all(b"\x1b[?25h"));
        }
        match (after, &tty) {
            // 后台的进程请这一头起全屏界面（`/config`、`/tui`）：它没有开会话，终端也还原了。全屏界面直接用终端。
            (Some(After::Fullscreen(args)), Some(tty)) => return fullscreen(tty, &args),
            // 还没配供应商，人按了 `Enter`：起配置引导。走完了（或者中途退出了）把这句话再交一次，配好了的照常回答。
            (Some(After::Setup), Some(tty)) if !asked => {
                fullscreen(tty, &["shellhook".to_string(), "setup".to_string()])?;
                asked = true;
                continue;
            }
            _ => {}
        }
        return Ok(match (said, child.as_mut()) {
            // 说了退出码的：不等后台的进程退出（它可能留下来等后台任务、循环）。
            (Some(code), _) => code,
            // 没说退出码就关了控制线：自己起的那个是崩了、被杀了，照它的退出码，没有的算出错。
            (None, Some(child)) => child
                .wait()?
                .code()
                .and_then(|code| u8::try_from(code).ok())
                .filter(|code| *code != 0)
                .unwrap_or(1),
            (None, None) => 1,
        });
    }
}

/// 办 `shellhook report`：脚本收到留着的进程发的信号以后调的。同一个终端留着的进程有要印的（后台任务结束了、被叫醒
/// 开了一轮、在等确认）就接上它，印出来、跟到了结。没有要印的、没有留着的进程，什么都不动，退出码 1。
///
/// `--pending` 只问有没有要印的（zsh 停在提示符上：有的才让出提示符）；`--above <行数>` 是提示符在光标那一行上面占了
/// 几行（zsh 先 `zle -I` 换到了下一行，是提示符的行数；fish 的光标还在提示符最后一行，是行数减一），有要印的才往上回
/// 这么多行、从那里往下清掉，在那里印。
#[optimize(size)]
pub fn report(parsed: &Front) -> u8 {
    let waiting = || {
        let paths = lm2_core::setup::Paths::from_env().ok()?;
        let mark = super::records::Terminal::of(&paths, parsed.terminal.as_deref()?)?.pending();
        mark.exists().then_some(mark)
    };
    let Some(mark) = waiting() else {
        return 1;
    };
    if parsed.pending {
        return 0;
    }
    let tty = terminal();
    let mut raw = tty.as_ref().and_then(|tty| Raw::enter(tty).ok());
    let Some(mut control) = attach(parsed, None) else {
        // 标记在、留着的进程却不在了（它被结束了）：标记是旧的，清掉。
        drop(std::fs::remove_file(mark));
        return 1;
    };
    // 停在提示符上：往上擦掉提示符那几行，回报印在那里，脚本印完再把提示符画回来。
    if let (Some(mut tty), Some(rows)) = (
        tty.as_ref(),
        parsed
            .above
            .as_deref()
            .and_then(|rows| rows.parse::<u16>().ok()),
    ) {
        use std::io::Write;
        let up = match rows {
            0 => String::new(),
            up => format!("\x1b[{up}A"),
        };
        drop(tty.write_all(format!("\r{up}\x1b[J").as_bytes()));
    }
    let said = wait(&mut control, &mut raw);
    drop(raw);
    match said {
        Ok((Some(code), _)) => code,
        _ => 1,
    }
}

/// 留着的进程收下新接上的前台最多等多久：没回音的（它正在退出）照没有留着的办，自己起后台的进程。
const ACK: std::time::Duration = std::time::Duration::from_secs(2);

/// 同一个终端有留着的进程（上一句以后还在等后台任务、循环）：连上它的套接字，交这一句，等它说收下了，交回这条连接
/// （之后就是控制线）。没有终端的记号、没有留着的、它没回音的是 `None`。
///
/// `text` 是那句话；`None` 是印回报（不说话）。
#[optimize(size)]
fn attach(parsed: &Front, text: Option<&str>) -> Option<UnixStream> {
    let token = parsed.terminal.as_deref()?;
    let paths = lm2_core::setup::Paths::from_env().ok()?;
    // 照先后挨着连（现在的名字、升级以前的名字，`records.rs` 的 `sockets`），连上第一个在听的。
    let mut control = super::records::sockets(&paths, token)
        .into_iter()
        .find_map(|socket| UnixStream::connect(socket).ok())?;
    let hello = Hello {
        report: text.is_none(),
        redo: parsed.redo,
        group: rustix::process::getpgrp().as_raw_nonzero().get(),
        leftover: parsed.leftover.clone().unwrap_or_default(),
    };
    ToWorker::Hello(hello).write(&mut control).ok()?;
    if let Some(text) = text {
        ToWorker::Message(text.to_string())
            .write(&mut control)
            .ok()?;
    }
    control.set_read_timeout(Some(ACK)).ok()?;
    let acked = matches!(ToFront::read(&mut control), Ok(Some(ToFront::Ack)));
    control.set_read_timeout(None).ok()?;
    acked.then_some(control)
}

/// 起后台的进程：交回和它连着的控制线、它自己。
#[optimize(size)]
fn spawn(
    parsed: &Front,
    tty: Option<&File>,
    asked: bool,
) -> io::Result<(UnixStream, std::process::Child)> {
    let (control, control_far) = UnixStream::pair()?;
    // 后台进程的标准输入、标准输出是终端，标准错误先是控制线（它起来以后另存一份、再把标准错误接到标准输出上）。
    // 这个 `Command` 拿着控制线对面那一头，起完就放掉：不放的话后台进程退出了这里也等不到控制线关上。
    let mut command = Command::new(std::env::current_exe()?);
    command.args(["shellhook", "worker"]);
    for (long, value) in parsed.passed() {
        if let Some(value) = value {
            command.arg(format!("--{long}")).arg(value);
        }
    }
    for (flag, on) in [("redo", parsed.redo), ("reports", parsed.reports)] {
        if on {
            command.arg(format!("--{flag}"));
        }
    }
    if asked {
        command.arg("--asked");
    }
    match tty {
        Some(tty) => command
            .stdin(Stdio::from(tty.try_clone()?))
            .stdout(Stdio::from(tty.try_clone()?)),
        None => command.stdin(Stdio::null()).stdout(Stdio::inherit()),
    };
    let child = command
        .stderr(Stdio::from(OwnedFd::from(control_far)))
        .spawn()?;
    Ok((control, child))
}

/// 等后台的进程说退出码（没说就关了控制线的是 `None`），和它要不要这一头接着起全屏界面。这期间被要求结束的（`SIGTERM`、`SIGHUP`：终端关了）当场回来：
/// 调的一方还原终端就走，后台的进程看到控制线关了自己收场。
///
/// 后台的进程说「办完了」（[`ToFront::Done`]）就把终端还原（放掉 `raw`）：它接着收尾（日志落盘、放锁，最多几秒）再交退出码，
/// 这几秒里 `Ctrl+C` 照常是发给这一组的信号，后台的进程收到当场退（2026-11-28 帮手八十二）；原来一直是原始模式，`Ctrl+C` 只是
/// 一个没人读的字节。
#[optimize(size)]
fn wait(
    control: &mut UnixStream,
    raw: &mut Option<Raw>,
) -> io::Result<(Option<u8>, Option<After>)> {
    let signals = Signals::listen();
    let code = None;
    let mut after = None;
    loop {
        let (told, ended) = {
            let mut fds = vec![PollFd::new(&*control, PollFlags::IN)];
            if let Some(signals) = &signals {
                fds.push(PollFd::new(&signals.ended, PollFlags::IN));
            }
            match poll(&mut fds, None) {
                Ok(_) => {}
                // 被信号打断：再等一圈。
                Err(rustix::io::Errno::INTR) => continue,
                Err(error) => return Err(error.into()),
            }
            let ready = |at: usize| fds.get(at).is_some_and(|fd| !fd.revents().is_empty());
            (ready(0), ready(1))
        };
        if ended {
            return Ok((Some(128 + 15), None));
        }
        if told {
            match ToFront::read(control) {
                // 说了退出码就走：不等它关控制线（它可能留下来）。
                Ok(Some(ToFront::Exit(exit))) => return Ok((Some(exit), after)),
                Ok(Some(ToFront::Fullscreen(args))) => after = Some(After::Fullscreen(args)),
                Ok(Some(ToFront::Setup)) => after = Some(After::Setup),
                // 办完了：下一格就是退出码（收完尾才来），终端先还原。
                Ok(Some(ToFront::Done)) => drop(raw.take()),
                Ok(Some(ToFront::Ack)) => {}
                Ok(None) | Err(_) => return Ok((code, after)),
            }
        }
    }
}

/// 这个进程的终端，能读能写的一份；没有终端的是 `None`。
///
/// 先照标准错误、标准输出认出终端的设备名（`/dev/pts/3`、`/dev/ttys003`）再开，认不出的才开 `/dev/tty`：macOS 的 `poll`
/// 等不了 `/dev/tty` 这个设备（当场回「这个描述符不对」），只等得了真的终端设备。shell 的脚本调过来时这两样都接着终端。
#[optimize(size)]
fn terminal() -> Option<File> {
    use std::os::unix::ffi::OsStrExt;
    let open = |path: &std::ffi::OsStr| File::options().read(true).write(true).open(path).ok();
    let named = |fd: rustix::fd::BorrowedFd<'_>| {
        let name = rustix::termios::ttyname(fd, Vec::new()).ok()?;
        open(std::ffi::OsStr::from_bytes(name.to_bytes()))
    };
    named(rustix::stdio::stderr())
        .or_else(|| named(rustix::stdio::stdout()))
        .or_else(|| open(std::ffi::OsStr::new("/dev/tty")))
}

/// 终端切到「只关输入处理」的原始模式；放掉时还原。
struct Raw {
    tty: File,
    saved: Termios,
}

impl Raw {
    #[optimize(size)]
    fn enter(tty: &File) -> io::Result<Raw> {
        let saved = tcgetattr(tty)?;
        let mut raw = saved.clone();
        raw.local_modes
            .remove(LocalModes::ICANON | LocalModes::ECHO | LocalModes::ISIG | LocalModes::IEXTEN);
        raw.input_modes
            .remove(InputModes::IXON | InputModes::ICRNL | InputModes::INLCR | InputModes::IGNCR);
        // 输出这一边照旧处理：换行补成回车换行（zsh 的行编辑器里这一项可能是关着的，这里明着打开，收工时照原样还回去）。
        raw.output_modes
            .insert(OutputModes::OPOST | OutputModes::ONLCR);
        raw.special_codes[SpecialCodeIndex::VMIN] = 1;
        raw.special_codes[SpecialCodeIndex::VTIME] = 0;
        tcsetattr(tty, OptionalActions::Now, &as_given(&raw))?;
        // 打开 kitty 键盘协议的头一档（同全屏的 `PUSH_KEYBOARD`）：认得的终端把 `Ctrl+Enter` 报成带修饰键的回车，答话时按它
        // 打断这一轮、排着的马上发（SH-7，`run/frame.rs`）。不认得的终端照规矩不理这一句，`Ctrl+Enter` 还是回车（插话）。还原
        // 终端的每一条路上都关掉（下面的 `Drop`、出错的钩子）：开着它的话 shell 收到的 `Esc`、`Ctrl+` 字母会变成另一种写法。
        drop((&*tty).write_all(PUSH_KEYBOARD.as_bytes()));
        let kept = Raw {
            tty: tty.try_clone()?,
            saved,
        };
        // 发行版出错直接中止，走不到 `Drop`：出错时也先还原。
        if let Ok(tty) = tty.try_clone() {
            let saved = kept.saved.clone();
            let before = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                drop((&tty).write_all(POP_KEYBOARD.as_bytes()));
                let _restored = tcsetattr(&tty, OptionalActions::Now, &as_given(&saved));
                before(info);
            }));
        }
        Ok(kept)
    }
}

impl Drop for Raw {
    #[optimize(size)]
    fn drop(&mut self) {
        // 用 `Now`，不清终端的输入缓冲：办完以后敲的字留给 shell（坑 P8）。先关掉 kitty 键盘协议（`Raw::enter` 开的）。
        drop((&self.tty).write_all(POP_KEYBOARD.as_bytes()));
        let _restored = tcsetattr(&self.tty, OptionalActions::Now, &as_given(&self.saved));
    }
}

/// 这个进程等的信号：写进一对套接字，和控制线一起等（不轮询）。
struct Signals {
    /// 被要求结束（`SIGTERM`、`SIGHUP`）。
    ended: UnixStream,
    /// `SIGINT` 写进去的那一对的这一头：留着不读（见 [`Signals::listen`]）。
    _interrupted: UnixStream,
}

impl Signals {
    /// 装上；装不上的照常等，只是收不到。`SIGINT` 也接住、什么都不做：没有终端的时候 `Ctrl+C` 是发给整个进程组的信号，
    /// 后台的进程照它打断这一轮，这一头得等到它收完场。
    #[optimize(size)]
    fn listen() -> Option<Signals> {
        use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
        use signal_hook::low_level::pipe::register;
        let (ended, on_end) = UnixStream::pair().ok()?;
        let (interrupted, on_interrupt) = UnixStream::pair().ok()?;
        register(SIGTERM, on_end.try_clone().ok()?).ok()?;
        register(SIGHUP, on_end).ok()?;
        register(SIGINT, on_interrupt).ok()?;
        Some(Signals {
            ended,
            _interrupted: interrupted,
        })
    }
}
