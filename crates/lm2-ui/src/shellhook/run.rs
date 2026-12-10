//! 在 shell 里跑一轮（旧程序 `cli/shellhook/inline.rs`，施工线 shellhook 的 SH-2）：后台的进程里起全屏界面的那一份状态
//! （[`App`]），不画整屏，只把「这一句以后的正文」照全屏时间线的样子排成行，交给 `paint.rs` 印在光标下面。
//!
//! 会话那一侧的消息照全屏交给 `App::core`，所以正文、任务、抽屉、输入框都是全屏的那一套；这里只管几件事：说那一句、每一帧
//! 把排好的行分成「定下来的」（印进滚动历史）和「还会变的」（留在活动区，最多终端高减一行）、把按键分给抽屉或者输入框、
//! 认出了结。会话由新主干的会话线程拥有（`core/engine/`），同全屏，这里不另存对话。
//!
//! 活动区从上到下：还会变的那几行正文；空一行；开着的抽屉（一个圆角框，最多占终端一半高），没有抽屉的时候是排着的插话
//! 和输入那几行。AI 一开始答输入那一行就在、光标亮着停在那里（坑 P9）。
//!
//! 搬的时候拆成三份（每份不超过 500 行）：这一份是入口和几条线程，`step.rs` 是办一件、跟到了结，`frame.rs` 是收消息、按键、
//! 画一帧。kitty 键盘协议没开，`Shift+回车`、`Ctrl+回车` 认不出来（换行用 `Alt+回车`、`Ctrl+J`），同旧程序。

use lm2_core::mpsc;
use std::io::{self, IsTerminal};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::Texts;
use super::paint::Painter;
use super::wire::ToWorker;
use crate::app::App;
use crate::app::inline::Laying;
use crate::core::Core;
use crate::incoming::Incoming;
use crate::reader::{self, Got};

mod frame;
mod step;

/// 收尾时等会话停下（日志落好盘、放锁）最多多久：停不下的（卡在写盘上）不一直等。同全屏界面退出时的期限（`core::CLOSING`）：
/// 原来是 30 秒，盘卡住时提示符半天不回来（2026-11-28 帮手八十二）。到点没收完的不等：日志里已经写下的行都完整（每一行一次
/// `write`），没写成的 `meta.json` 下次照日志现算。
const CLOSING: Duration = crate::core::CLOSING;

/// 过一道栅栏（引擎把交给它的都办完了）最多等多久：同 [`CLOSING`]，原来也是 30 秒。
const BARRIER: Duration = crate::core::CLOSING;

/// 等栅栏的时候多久看一眼按键（等的时候 `Ctrl+C` 要有反应）：只在等栅栏的那一下，平常栅栏当场就回。
const BARRIER_LOOK: Duration = Duration::from_millis(20);

/// 被打断的退出码（同 `ask`）。
const INTERRUPTED: u8 = 3;

/// 一个抽屉开着满这么久才画（坑 P7）：接上会话时补发来的、以前问过又答了的，开一下马上收起，画出来会一闪。
const DRAWER_SETTLE: Duration = Duration::from_millis(150);

/// 留着的时候多久看一眼 shell 还在不在。
const SHELL_CHECK: Duration = Duration::from_secs(5);

/// 新接上的前台交完它那几样最多等多久。
const HELLO: Duration = Duration::from_secs(5);

/// 等前台、等信号、读前台指令的几条线程的栈：它们只读几个字节、往通道里送，用不着默认的 2 MB。默认的那一块映射比 2 MB 大一点，
/// 系统开着透明大页时会整个换成一个 2 MB 的大页，留着的进程一直多占 2 MB（2026-11-23 量到）。
const STACK: usize = 128 * 1024;

/// 主循环等的东西。
enum In {
    /// 终端的事件、引擎的消息（同全屏的主循环）。
    App(Incoming),
    /// 第几个前台的进程不在了（控制线关了：终端关了、它被杀了，或者它收到退出码走了）。
    Gone(u64),
    /// 同一个终端又来了一个前台（再说一句、印回报）。
    Front(Box<Ask>),
    /// 收到的信号：`SIGINT` 是假（没有进原始模式的时候 `Ctrl+C` 是信号，照按了一下 `Ctrl+C` 办），`SIGTERM`、`SIGHUP`
    /// 是真（被要求结束、终端关了：停下会话退出，不留）。
    Signal(bool),
}

/// 一个前台交来的一件事。
pub struct Ask {
    /// 那句话；印回报的是空的。
    pub text: String,
    /// 是印回报：不说话，把上一次印到的地方以后的正文印出来、跟到了结。
    pub report: bool,
    /// 那句话是 `/edit` 改过的上一句。
    pub redo: bool,
    /// 提前敲的字写在哪。
    pub leftover: Option<String>,
    /// 这个终端里 `Ctrl+V` 贴进命令行的块记在哪（SP-1，`paste.rs`）：说这句话时照它换回原文、带上附件。后来接上的前台是同一个
    /// 终端，照头一个的。
    pub pasted: Option<std::path::PathBuf>,
    /// 和这个前台连着的控制线。
    pub control: UnixStream,
    /// 这个前台的进程组（接上留下来的进程时给的）：挪进去才读得了终端。头一个前台起的这个进程，本来就在一起。
    pub group: Option<i32>,
}

/// 留下来要的两样。
pub struct Linger {
    /// 等同一个终端的下一个前台的套接字放在哪。
    pub socket: PathBuf,
    /// shell 的进程号：它不在了就不留了。
    pub shell: Option<i32>,
    /// 留着的时候有了新的东西就放上这个标记、给 shell 发 `SIGUSR1`（脚本收到跑 `shellhook report`）。脚本说了它接这个
    /// 信号的才有：没接的 shell 收到 `SIGUSR1` 会被系统直接结束，绝不能发。
    pub notify: Option<PathBuf>,
}

/// 办完以后这个终端的会话。
pub enum Session {
    /// 是这一个（说了话的、`/sessions` 换过去的）。
    Is(String),
    /// 没有了（`/new`、还没说过话）：下一句新开。
    None,
    /// 照原来记的（要接着说的会话没开成，什么都没变）。
    Kept,
}

/// 那一句要进全屏界面办的：交回起全屏界面用的参数（`/config` 是配置界面；`/tui` 是打开这个终端的会话 `session`，还没
/// 说过话的就是新的）。别的是 `None`。只看命令的名字：全屏界面自己起来、自己读配置，这里不起引擎、不开会话。
#[optimize(size)]
pub fn fullscreen(text: &str, session: Option<&str>) -> Option<Vec<String>> {
    let words = |list: &[&str]| Some(list.iter().map(|word| (*word).to_string()).collect());
    match (text.trim(), session) {
        ("/config", _) => words(&["config"]),
        ("/tui", Some(id)) => words(&["-s", id]),
        ("/tui", None) => words(&[]),
        _ => None,
    }
}

/// 办 `first` 这一件；`session` 是这个终端接着说的会话，没有的新开。办完一件就照 `kept` 记下这个终端的会话。
///
/// 给了 `linger` 的能留下来：一件办完还有要等的（后台任务、循环、到点继续），这个进程不退出，在 `linger.socket` 上等同
/// 一个终端的下一个前台，接上再办（施工线 shellhook 第三节「后台、循环和到点继续」）。没有要等的、shell 不在了才停下会话
/// 交回。
///
/// # Errors
///
/// 配置读不懂（编进程序的字表坏了、`config.toml` 读不了）：原话。
#[optimize(size)]
pub fn run(
    first: Ask,
    session: Option<String>,
    linger: Option<Linger>,
    texts: &Texts<'_>,
    kept: &mut dyn FnMut(&Session),
) -> Result<(), String> {
    // 不是 shell 的作业：前台到了别人的组不去抢（`term/front.rs`，CI-1c）。
    crate::term::front::not_a_job();
    let env = |name: &str| std::env::var(name).ok();
    let config = super::paste::config()?;
    // 颜色照上次全屏界面记下的终端颜色（没有的照 16 色那一套）。这里不问终端：问了要等它回，回话晚到的会漏给 shell。
    let recorded = crate::theme::record::path()
        .as_deref()
        .and_then(crate::theme::record::read);
    crate::theme::start(crate::theme::Depth::detect(env), recorded);
    let (tx, rx) = mpsc::channel();
    let keys = tx.clone();
    let reader = match io::stdin().is_terminal() {
        true => reader::spawn(
            move |got| {
                let message = match got {
                    Got::Event(event) => Incoming::Terminal(event),
                    Got::Color(which, rgb) => Incoming::Color(which, rgb),
                    Got::Keyboard(ask) => Incoming::Keyboard(ask),
                    Got::Signal(signal) => Incoming::Signal(signal),
                };
                keys.send(In::App(message)).is_ok()
            },
            None,
        )
        .ok(),
        false => None,
    };
    // 留得下来的：在套接字上等同一个终端的下一个前台。绑不上的（地址太长、已经有一个在听）就不留。
    let listening = linger
        .as_ref()
        .filter(|linger| listen(&linger.socket, tx.clone()))
        .map(|linger| (linger.socket.clone(), linger.shell, linger.notify.clone()));
    let events = tx.clone();
    let closing = Arc::new(AtomicBool::new(false));
    let quit = signals(&events, &closing);
    let mut core = Core::new(move |update| tx.send(In::App(Incoming::Core(update))).is_ok());
    core.language(config.language.code());
    let mut run = Run {
        pasted: first.pasted.clone(),
        app: App::new(config, core),
        rx,
        painter: Painter::new(io::stdout()),
        size: (80, 24),
        painted: Instant::now(),
        mark: (0, None),
        shown: None,
        laying: Laying::default(),
        printed: 0,
        asked: None,
        unopened: false,
        results: Vec::new(),
        restored: false,
        restored_text: texts.get("shellhook.slash.restored"),
        settings_text: texts.get("shellhook.slash.preset_edit"),
        view_text: texts.get("shellhook.slash.preset_view"),
        interrupted: false,
        fresh: false,
        withdrawing: None,
        withdrawn: false,
        lead: false,
        failed: false,
        gone: false,
        front: 0,
        next: None,
        wait_jobs: listening.is_none(),
        quit: false,
        signals: quit,
    };
    let mut ask = first;
    let mut session = session;
    loop {
        run.front += 1;
        orders(events.clone(), &ask.control, run.front);
        // 新接上的前台：挪进它的进程组（留着的时候不在任何前台的进程组里，读终端会被作业控制拦住），接着读按键。
        if let Some(group) = ask.group.and_then(rustix::process::Pid::from_raw) {
            let _moved = rustix::process::setpgid(None, Some(group));
        }
        if let Some(reader) = &reader {
            reader.resume();
        }
        let code = run.go(&ask, session.take(), texts);
        // 先让读按键的线程停下（它停好了才回，读走的按键都收下了，坑 P8），之后敲的字留在终端的缓冲里给 shell。
        // 叫不停的（敲门写不进，RD-1）照旧往下走：不等，读按键的线程接着读，这一下敲的字可能被它收走、不进 shell。
        if let Some(reader) = &reader
            && reader.pause().is_err()
        {}
        run.drain_keys();
        kept(
            &match (run.unopened, run.app.talk.transcript.session.clone()) {
                (true, _) => Session::Kept,
                (false, Some(id)) => Session::Is(id),
                (false, None) => Session::None,
            },
        );
        // 没交出去的字写给脚本放回命令行（坑 S13）；`/edit` 放回来的上一句旁边放一个标记（坑 C4）。
        let typed = run.app.typed_inline();
        if let Some(path) = ask.leftover.as_deref().filter(|_| !typed.is_empty()) {
            drop(std::fs::write(path, &typed));
            if run.app.editing_inline() {
                drop(lm2_core::private::write(
                    std::path::Path::new(&format!("{path}.redo")),
                    b"",
                ));
            }
        }
        run.app.clear_typed_inline();
        let stay = listening.is_some()
            && !run.gone
            && !run.quit
            && !run.unopened
            && run.app.lingering_inline();
        if !stay {
            // 有计划地停下会话（日志落好盘、放锁，后台命令整组停掉），再让前台走：下一句话来的时候会话已经放掉了。收尾以前先请
            // 前台把终端改回原样（说「办完了」）：收尾的这几秒里 `Ctrl+C` 是信号，按了当场退（[`signals`]），不再是原始模式下没人读
            // 的一个字节（2026-11-28 帮手八十二）。
            closing.store(true, Ordering::SeqCst);
            run.let_go(&mut ask);
            run.close();
            run.dismiss(&mut ask, code);
            break;
        }
        // 留下来：前台先走（提示符回来），这里接着等后台任务的回报、循环到点、同一个终端的下一个前台。
        run.dismiss(&mut ask, code);
        drop(ask);
        run.shown = Some(run.app.last_entry_inline());
        let (shell, notify) = listening
            .as_ref()
            .map_or((None, None), |(_, shell, notify)| {
                (*shell, notify.as_deref())
            });
        let next = run.detached(shell, notify);
        // 接上了、不留了：那个标记都不要了。
        if let Some(mark) = notify {
            drop(std::fs::remove_file(mark));
        }
        match next {
            Some(mut next) => {
                drop(super::wire::ToFront::Ack.write(&mut next.control));
                ask = *next;
            }
            None => {
                run.close();
                break;
            }
        }
    }
    if let Some((socket, _, _)) = &listening {
        drop(std::fs::remove_file(socket));
    }
    Ok(())
}

/// 在 `socket` 上等同一个终端的下一个前台：来一个，读完它交的那几样，交给主循环。交回绑上了没有。地址上已经有东西的：
/// 连得上的是另一个进程在听（不抢它的，这个进程不留），连不上的是上次留下的，删了重绑。
#[optimize(size)]
fn listen(socket: &Path, events: mpsc::Sender<In>) -> bool {
    if socket.exists() {
        if UnixStream::connect(socket).is_ok() {
            return false;
        }
        drop(std::fs::remove_file(socket));
    }
    let Ok(listener) = UnixListener::bind(socket) else {
        return false;
    };
    let spawned = std::thread::Builder::new()
        .name("fronts".into())
        .stack_size(STACK)
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut control) = stream else {
                    return;
                };
                drop(control.set_read_timeout(Some(HELLO)));
                let Ok(Some(ToWorker::Hello(hello))) = ToWorker::read(&mut control) else {
                    continue;
                };
                let text = match hello.report {
                    true => String::new(),
                    false => match ToWorker::read(&mut control) {
                        Ok(Some(ToWorker::Message(text))) => text,
                        _ => continue,
                    },
                };
                drop(control.set_read_timeout(None));
                let ask = Ask {
                    text,
                    report: hello.report,
                    redo: hello.redo,
                    leftover: Some(hello.leftover).filter(|path| !path.is_empty()),
                    control,
                    group: Some(hello.group),
                    pasted: None,
                };
                if events.send(In::Front(Box::new(ask))).is_err() {
                    return;
                }
            }
        });
    spawned.is_ok()
}

/// `SIGINT`、`SIGTERM`、`SIGHUP` 交给主循环（不轮询）。装不上的照常跑，只是收不到。不装的话这几个信号照系统的默认直接结束这个
/// 进程：会话没有停好，后台命令没人管、接着跑。
///
/// `SIGINT` 写进一对套接字，一条线程读出来（没有进原始模式的时候 `Ctrl+C` 是信号，照按了一下办）。`closing` 置上以后（了结了、
/// 前台把终端改回了原样、在等会话收尾）来的 `SIGINT` 不再交给主循环（它正等着收尾，不收消息），当场以 130 退出：收尾等的是日志
/// 落盘、放锁，日志里已经写下的行都完整，后台命令、MCP 服务挂在看门的进程上，进程一没跟着没。`SIGTERM`、`SIGHUP` 照
/// `term/signals.rs`（2026-11-27 帮手四十七）：一条线程等着交给主循环，接着当看门的：再来一个直接以 128 加信号编号退出；
/// 过了收尾的总期限加一点余量还没退完的，看门的线程退出原始模式以后也这样退。
#[optimize(size)]
fn signals(
    events: &mpsc::Sender<In>,
    closing: &Arc<AtomicBool>,
) -> Option<Arc<crate::term::signals::Quit>> {
    use crate::term::signals::{self, SIGHUP, SIGINT, SIGTERM};
    if let Ok((knock, mut listen)) = UnixStream::pair()
        && signal_hook::low_level::pipe::register(SIGINT, knock).is_ok()
    {
        let events = events.clone();
        let closing = Arc::clone(closing);
        let spawned = std::thread::Builder::new()
            .name("signals".into())
            .stack_size(STACK)
            .spawn(move || {
                use std::io::Read;
                let mut byte = [0u8; 1];
                while matches!(listen.read(&mut byte), Ok(1)) {
                    if closing.load(Ordering::SeqCst) {
                        signal_hook::low_level::exit(signals::conventional(SIGINT));
                    }
                    if events.send(In::Signal(false)).is_err() {
                        return;
                    }
                }
            });
        if spawned.is_err() {}
    }
    let ends = [SIGTERM, SIGHUP];
    // 看门的线程退出以前只把 termios 改回去（不加锁，`term/terminal.rs` 的 `reset_now`）：这一路没有进备用屏。
    let raw_off = crate::term::terminal::reset_now;
    let quit = Arc::new(signals::install(&ends, signals::conventional, raw_off).ok()?);
    let (events, waiting) = (events.clone(), Arc::clone(&quit));
    let spawned = std::thread::Builder::new()
        .name("signals".into())
        .stack_size(STACK)
        .spawn(move || {
            while waiting.wait() {
                if let Some(signal) = waiting.noticed() {
                    drop(events.send(In::Signal(true)));
                    // 这条线程接着当看门的：到总期限加一点余量还没退完的直接退。
                    waiting.stand_watch(signal);
                    return;
                }
            }
        });
    spawned.ok().map(|_| quit)
}

/// 终端报的大小 `got`（列、行）；问不到、报成 0 的（有的伪终端、串口上是这样）照 `fallback`。宽、高是 0 的话一行都
/// 排不出来（2026-11-23 量留着的进程时用的伪终端没设大小，程序在分「定下来的」和「还会变的」那一步崩了）。
#[optimize(size)]
fn sized(got: Option<(u16, u16)>, fallback: (u16, u16)) -> (u16, u16) {
    match got {
        Some((width, height)) if width > 0 && height > 0 => (width, height),
        _ => fallback,
    }
}

/// 等第 `front` 个前台的控制线关上：那就是它不在了。
#[optimize(size)]
fn orders(events: mpsc::Sender<In>, control: &UnixStream, front: u64) {
    let Ok(mut control) = control.try_clone() else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("orders".into())
        .stack_size(STACK)
        .spawn(move || {
            while let Ok(Some(_)) = ToWorker::read(&mut control) {}
            let _told = events.send(In::Gone(front));
        });
    if spawned.is_err() {}
}

/// 跑着的这一次。
struct Run {
    /// 这个终端里贴进命令行的块记在哪（[`Ask::pasted`]）。
    pasted: Option<std::path::PathBuf>,
    app: App,
    rx: mpsc::Receiver<In>,
    painter: Painter<io::Stdout>,
    /// 终端多宽、多高。
    size: (u16, u16),
    /// 上一帧什么时候画的。
    painted: Instant,
    /// 说话以前正文里最新一条的编号、开这一轮的那句话的编号（`App::lay_inline`）。
    mark: (u64, Option<u64>),
    /// 上一个前台走的时候正文印到了哪一条（留着的时候后来的还没印过）；头一个前台没有。
    shown: Option<u64>,
    /// 排的时候记着的（还在写的那一段回答前几行定下来了）。
    laying: Laying,
    /// 印进滚动历史的有几行。
    printed: usize,
    /// 抽屉从什么时候开着的（没开着的是 `None`）：开满 [`DRAWER_SETTLE`] 才画。
    asked: Option<Instant>,
    /// 要接着说的会话没开成。
    unopened: bool,
    /// 斜杠命令办完要留的那几行结果（换了模型、换了会话）。
    results: Vec<String>,
    /// 恢复了刚撤销的那几轮（`/restore`）：收尾时留一行结果。
    restored: bool,
    /// 那一行写什么。
    restored_text: String,
    /// 面板里按了要开配置界面的键时留的那一行（给人看的字开头就取好：按键那一步手里没有 `Texts`）。
    settings_text: String,
    /// `/preset` 框里按空格（看详情）时说的。
    view_text: String,
    /// 按过 `Ctrl+C`。
    interrupted: bool,
    /// 这一件说的那一句新开了会话（说以前这个终端没有接着的会话）。
    fresh: bool,
    /// AI 还没开始做事就按了 `Ctrl+C`、在撤这一轮（`frame.rs` 的 `interrupt`）：这一句新开了会话没有。撤着的时候不画。
    withdrawing: Option<bool>,
    /// 撤成了：收尾时照现在被打断的样子印「已中断」那一行；`lead` 是那一刻这一句以后还一行都没印过（前面要空一行）。
    withdrawn: bool,
    lead: bool,
    /// 没发出去、被拒、引擎起不来。
    failed: bool,
    /// 前台不在了。
    gone: bool,
    /// 现在接着的是第几个前台（它的控制线关了才算「前台不在了」）。
    front: u64,
    /// 办着一件的时候同一个终端又来了一个前台：先收着。
    next: Option<Box<Ask>>,
    /// 了结要不要等后台任务都报了：留不下来的等，留得下来的不等。
    wait_jobs: bool,
    /// 被要求结束了（`SIGTERM`、终端关了的 `SIGHUP`）：不留。
    quit: bool,
    /// `SIGTERM`、`SIGHUP` 那一套（`term/signals.rs`）：收尾时上膛，再来一个直接退。装不上的是 `None`。
    signals: Option<Arc<crate::term::signals::Quit>>,
}

#[cfg(test)]
mod closing_tests {
    //! 收尾、栅栏的期限（2026-11-28 帮手八十二，清单甲 3）：同全屏界面退出时的 3 秒，不再是 30 秒。

    use std::time::Duration;

    #[test]
    fn closing_and_barriers_wait_three_seconds_like_the_full_screen() {
        assert_eq!(super::CLOSING, Duration::from_secs(3));
        assert_eq!(super::BARRIER, Duration::from_secs(3));
        assert_eq!(super::CLOSING, crate::core::CLOSING);
    }
}
