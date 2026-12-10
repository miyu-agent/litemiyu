//! 终端的前台归谁（2026-11-27 帮手五十五：工具起的命令抢了终端的前台）。
//!
//! 第二层（同日帮手五十九，`lm2-core/src/tools/shell/alone.rs`）以后，替模型、替配置起的子进程都起在新的会话里，没有我们的控制
//! 终端，抢不了前台；这一层留着当保险，管的是还在我们会话里的子进程：外部编辑器（要拿着终端，起在我们这一组里；编辑器是
//! `zsh -ic …` 这类包装、半路没了的，前台就留在一个没有进程的组上，`crates/lm2/tests/pty/foreground_more.rs` 的
//! `an_editor_that_leaves_the_foreground_elsewhere_is_taken_back`）、剪贴板和打开链接的小程序、shell 集成的前台进程。下面说的
//! 「命令」在第二层以前就是工具起的命令。
//!
//! 工具起的命令只换了进程组，没有离开我们的会话，控制终端还是我们的终端。命令里有一个会「抢前台」的程序（最典型的是交互式
//! 的 shell：`zsh -lic …`，启动时把自己的组设成终端的前台组，退出时还给它起来时所在的那一组，也就是命令那一组，随后那一组
//! 被整组杀掉），我们就成了后台组：之后一读终端，内核给我们整个进程发 `SIGTTIN`，默认的处理是停住，外面的 shell 收回终端，
//! 鼠标上报、原始模式、全屏都还开着；我们自己是会话的头时（没有外层 shell）进程组是孤儿组，读终端直接得 `EIO`，原来当成终端
//! 断了而退出。
//!
//! 这里的做法：每次碰终端以前（读按键、改终端模式）先看一眼前台是不是我们（[`look`]）；被我们起的命令抢走了的
//! （[`Front::Stolen`]）先拿回来（[`take_back`]），再碰。命令结束（`SIGCHLD`）、被继续（`SIGCONT`）的时候读按键的线程醒过来
//! 看一眼（[`Doors`]），拿回来以后终端模式重新设好、整屏重画（`terminal.rs` 的 `regained`）。不用定时器：空闲时没有命令结束，
//! 不多醒一次。
//!
//! 为什么不装 `SIGTTIN`、`SIGTTOU` 的处理函数：装了以后，后台组读终端、改终端模式、`tcsetpgrp` 不再停住，而是内核发信号、
//! 系统调用返回「重来」，处理函数（`signal-hook` 装的带 `SA_RESTART`）跑完系统调用自动重来，又发信号，一直转下去占满一个核，
//! 前台还回来以前出不来，人也没法用 `fg` 救。照默认的停住，最坏（先看过一眼、读的那一下之间正好被抢）也就是和原来一样停住，
//! `fg` 回来以后 `SIGCONT` 叫醒读按键的线程重画。忽略（`SIG_IGN`）会被子进程继承，改变命令的行为（同样不用）；挡住
//! （`sigprocmask`）要 `unsafe`，标准库起子进程时照旧继承信号屏蔽字，也会带给命令。
//!
//! 拿回来要 `tcsetpgrp`：后台组调它会收到 `SIGTTOU`（不忽略、不挡住的就停住），这个仓库不写 `unsafe`，改不了自己的处置。
//! 所以起一个小的帮手：`/bin/sh -c 'trap "" TTOU; exec <这个程序> …'`，shell 忽略了 `SIGTTOU` 再换成这个程序（忽略会继承
//! 过 `exec`），帮手里 [`helper`] 把我们的组设成前台，当场退出。帮手和我们在同一个会话（同一个控制终端）里，不碰别的进程。
//!
//! 哪些算抢（[`Front::Stolen`]）：只有「我们拿着前台、一直在跑的时候丢的」。一个在前台跑着的作业，前台只可能被同一个会话里调
//! `tcsetpgrp` 的进程拿走：外面的 shell 只在我们停住、退出的时候才拿（停住再回来必定先收到 `SIGCONT`），剩下的就是我们起的命令。
//! 所以记着「上一次看的时候前台是我们的」（[`HELD`]），被继续（`SIGCONT`，处理函数当场记下）、自己挂起（`Ctrl+Z`，[`release`]）
//! 以后清掉，起来时没看到前台是我们的也是没拿着；没拿着的时候前台不是我们，一律当外面的人拿着（[`Front::Away`]），照原来的
//! 规矩碰终端就停住，等人 `fg`，不去抢：人用 `litemiyu &`、`bg` 放到后台以后前台开着的 `vim`、`less`、另一个 litemiyu 都不碰。
//! 前台是会话的头那一组（外面的 shell 自己）、父进程那一组（启动我们的 shell）的也一律不算抢，当保险。
//!
//! shell 集成留着的进程（`not_a_job`）不是 shell 的作业：一句说完它还在，接着那一句的 `say`、shell 的别的作业照常在前台，它
//! 原来照「拿过前台」就抢，子进程一退出就去抢（CI-1c）。它只认我们起的组（`started_by_us`：组里没人了，或者开这一组的是我们的
//! 子孙），同一个会话里别人的组照 [`Front::Away`] 不碰。全屏界面这些是作业的照旧：拿着的时候前台到了别的组都算抢。原来连它们
//! 一起只认我们起的、前台到了别人手里就不再算拿着（CI-1c 的头一版），编辑器、工具命令里的 `zsh -i` 退出得慢一拍时（组里还有
//! 进程、开组的那个已经收走了），头一眼认不出是我们的，之后也不再看，GitHub 的 macOS 上拿不回前台的那一条红了（CI-3）。
//!
//! 起帮手的 shell：先 `/bin/sh`，没有的（Android 上的终端环境、busybox 装在别处的设备）照 `PATH` 找 `sh`。都起不来、拿不回来的，
//! 在屏幕最下面一行留一句说明（`terminal.rs` 的 `cannot_take_back`），读按键的线程先不读终端，收到要结束的信号照常退。
//!
//! 拿不回来以后不接着狂起帮手（2026-11-28 帮手九十，LM-47）：帮手（起不来的那个子进程也一样）退出时自己就是一个 `SIGCHLD`，原来
//! 读按键的线程被它叫醒、看前台还是被抢着、再起一个，一直转下去（另一台测试机上量到：起不了帮手时一秒一千来个子进程、占满一个
//! 核；帮手起得来、拿不回来时一秒四百来个）。现在照 `Tries` 退避：失败一次以后隔 50 毫秒才许再起，每失败一次间隔翻一倍；
//! 帮手自己退出的那个 `SIGCHLD` 落在间隔里，不再起下一个，循环就断了，之后只在别的命令结束、被继续时再试。连着失败
//! [`MOST_TRIES`] 次就不再起，在最下面一行照实说一句（`gave_up`）；被继续（`SIGCONT`）以后从头再试。拿回来了的清零。

use std::io;
use std::os::unix::net::UnixStream;
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use rustix::process::{Pid, getpgid, getpgrp, getppid, getsid};

/// 帮手认的第一个参数（[`helper`]）：人不会这样敲，`--help` 里也没有。
const HELPER: &str = "__litemiyu_take_terminal";

/// 帮手最多等多久（它只开终端、调一次 `tcsetpgrp`；内存紧时起进程要久一点）。到点没退的杀掉，当没拿回来。
const HELPER_WAIT: Duration = Duration::from_secs(2);

/// 等帮手退出时每隔多久看一眼（只在拿回前台的那一下，不是空闲时）。
const HELPER_POLL: Duration = Duration::from_millis(2);

/// 测试的口子：设了的只用它当起帮手的 shell（`crates/lm2/tests/pty/foreground_more.rs` 设成不存在的路径，演起不了帮手）。
const HELPER_SH_ENV: &str = "LITEMIYU_TEST_HELPER_SH";

/// 上一次看的时候前台是我们的（见模块的说明）。
static HELD: AtomicBool = AtomicBool::new(false);

/// 被继续过（`SIGCONT` 的处理函数当场置上，`signal-hook` 的 `flag`）：下一次看的时候先清掉 [`HELD`]，拿回前台的退避从头算
/// （[`TRIES`]）。
static CONTINUED: OnceLock<Arc<AtomicBool>> = OnceLock::new();

/// 连着失败几次以后不再起帮手（LM-47）。
const MOST_TRIES: u32 = 8;

/// 头一次失败以后隔多久才许再起帮手；之后每失败一次翻一倍（50、100、200……毫秒，第 7 次以后 3.2 秒）。帮手退出的那个
/// `SIGCHLD` 在它被收尸的同时就到，落在这段间隔里。
const FIRST_GAP: Duration = Duration::from_millis(50);

/// 拿回前台的退避（LM-47，[`take_back`]）。
static TRIES: Mutex<Tries> = Mutex::new(Tries::new());

/// 拿回前台连着失败了几次、下一次最早什么时候许再起帮手。
#[derive(Debug)]
struct Tries {
    failed: u32,
    next: Option<Instant>,
}

impl Tries {
    const fn new() -> Self {
        Self {
            failed: 0,
            next: None,
        }
    }

    /// `now` 许不许起帮手：没到上限、过了间隔。
    fn allowed(&self, now: Instant) -> bool {
        self.failed < MOST_TRIES && self.next.is_none_or(|next| now >= next)
    }

    /// 又失败了一次（`now`）：记下，排好下一次的间隔。交回是不是正好到了上限（这一次起不再试）。
    fn failed(&mut self, now: Instant) -> bool {
        self.failed = self.failed.saturating_add(1);
        let doubled = 1u32 << self.failed.saturating_sub(1).min(16);
        self.next = Some(now + FIRST_GAP * doubled);
        self.failed == MOST_TRIES
    }
}

fn tries() -> std::sync::MutexGuard<'static, Tries> {
    TRIES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 自己交出终端（`Ctrl+Z` 挂起以前，`terminal.rs`）：从这以后到下一次看到前台是我们为止，不算拿着。
pub fn release() {
    HELD.store(false, Ordering::SeqCst);
}

/// 前台现在归谁。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Front {
    /// 是我们这一组（或者看不出来：不是终端、没有控制终端），照常碰终端。
    Ours,
    /// 被别的组拿走了，而那一组不是外面的 shell：是我们起的命令抢的（或者抢完退出了、前台是一个已经没有进程的组）。
    Stolen,
    /// 外面的 shell 拿着（人把我们放到了后台）：照原来的规矩，碰终端就停住，等人 `fg`。
    Away,
}

/// 看一眼前台归谁，顺带记下前台是不是我们的（[`HELD`]）。前台是我们的（平常每读一次按键都是这样）只要一次系统调用
/// （`tcgetpgrp`）：自己的组起来以后不会变（别人只能在我们 `exec` 以前改），头一回问过就记着；会话的头、父进程那一组只在前台
/// 不是我们的时候才问（2026-11-27 帮手五十九：原来每次都问，读一次按键多五次系统调用）。
pub fn look() -> Front {
    if CONTINUED
        .get()
        .is_some_and(|continued| continued.swap(false, Ordering::SeqCst))
    {
        release();
        *tries() = Tries::new();
    }
    let Ok(tty) = super::terminal::input() else {
        return Front::Ours;
    };
    let me = own_group();
    let front = match rustix::termios::tcgetpgrp(tty) {
        Ok(front) => Some(front),
        // 没有前台组（Linux 上读到 0，`rustix` 报 `OPNOTSUPP`）：拿着的时候丢的照被抢办。
        Err(rustix::io::Errno::OPNOTSUPP) => None,
        // 不是终端、不是我们的控制终端：没有前台这一说，照常。
        Err(_) => return Front::Ours,
    };
    let held = HELD.load(Ordering::SeqCst);
    let leftover = NOT_A_JOB.load(Ordering::SeqCst);
    let found = if front == Some(me) {
        Front::Ours
    } else {
        classify(
            front,
            me,
            held,
            getsid(None).ok(),
            getppid().and_then(|p| getpgid(Some(p)).ok()),
            |front| !leftover || started_by_us(front),
        )
    };
    if found == Front::Ours {
        HELD.store(true, Ordering::SeqCst);
    }
    found
}

/// 这个进程不是 shell 的作业（shell 集成留着的进程，`shellhook/run.rs` 起来时调）：前台到了同一个会话里别人的组不算抢
/// （[`started_by_us`]）。
static NOT_A_JOB: AtomicBool = AtomicBool::new(false);

/// 记下这个进程不是 shell 的作业（[`NOT_A_JOB`]）。
pub(crate) fn not_a_job() {
    NOT_A_JOB.store(true, Ordering::SeqCst);
}

/// 前台组 `front` 是不是我们起的（[`Front::Stolen`] 只认这种）：组里已经没有进程了（抢了前台的命令退出了、编辑器的包装半路
/// 没了），或者开这一组的进程（组号就是它的进程号）是我们的子孙。Linux、Android 照 `/proc` 一层层往上找父进程；别的系统
/// 只认得出直接的子进程（`waitid` 加 `WNOWAIT` 问，不收它的退出状态）。
fn started_by_us(front: Pid) -> bool {
    if rustix::process::test_kill_process_group(front) == Err(rustix::io::Errno::SRCH) {
        return true;
    }
    descends(front)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn descends(pid: Pid) -> bool {
    let me = std::process::id();
    let mut at = pid.as_raw_nonzero().get().unsigned_abs();
    // 最多往上找 64 层（再深的不是我们起的）。
    for _ in 0..64 {
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{at}/stat")) else {
            return false;
        };
        // 第四项是父进程；进程名（第二项）在括号里，可能带空格、括号，从最后一个右括号往后数。
        let parent = stat
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().nth(1))
            .and_then(|p| p.parse::<u32>().ok());
        match parent {
            Some(parent) if parent == me => return true,
            Some(parent) if parent > 1 => at = parent,
            _ => return false,
        }
    }
    false
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn descends(pid: Pid) -> bool {
    use rustix::process::{WaitId, WaitIdOptions, waitid};
    let asking = WaitIdOptions::NOHANG
        | WaitIdOptions::NOWAIT
        | WaitIdOptions::EXITED
        | WaitIdOptions::STOPPED
        | WaitIdOptions::CONTINUED;
    waitid(WaitId::Pid(pid), asking).is_ok()
}

/// 我们这一组（头一回问过就记着：起来以后不会变）。
fn own_group() -> Pid {
    static OWN: OnceLock<Pid> = OnceLock::new();
    *OWN.get_or_init(getpgrp)
}

/// 照前台组 `front`（没有前台组的是 `None`）、我们的组 `me`、之前拿没拿着 `held`、会话的头 `session`、父进程那一组 `parent`、
/// 那一组算不算我们的（`ours`，要用时才问；是作业的一律算）分。
fn classify(
    front: Option<Pid>,
    me: Pid,
    held: bool,
    session: Option<Pid>,
    parent: Option<Pid>,
    ours: impl FnOnce(Pid) -> bool,
) -> Front {
    if front == Some(me) {
        Front::Ours
    } else if !held || front.is_some() && (front == session || front == parent) {
        Front::Away
    } else if front.is_some_and(|front| !ours(front)) {
        // 不是作业的进程（shell 集成留着的进程）见前台在同一个会话里别人的组（接着那一句的 `say`、shell 的别的作业）：不是
        // 我们起的命令抢的，不碰（CI-1c：原来照它抢，抢成了那一句被 `SIGTTOU` 停住，抢不成在终端最下面一行写「拿不回来」）。
        Front::Away
    } else {
        Front::Stolen
    }
}

/// 起帮手把我们的组设成前台（见模块的说明），等它退出，交回现在前台是不是我们。起不来、到点没退的是假；照 `Tries` 退避着，
/// 还在间隔里、到了上限的不起，也是假。
pub fn take_back() -> bool {
    if !tries().allowed(Instant::now()) {
        return false;
    }
    // 起帮手、等它的时候不拿着锁：最后看前台的那一下（[`look`]）被继续过的要清零，也要拿它。
    if helped() {
        *tries() = Tries::new();
        return true;
    }
    let last = tries().failed(Instant::now());
    if last {
        gave_up();
    }
    false
}

/// 起一次帮手（[`take_back`]）。
fn helped() -> bool {
    let Ok(program) = program() else {
        return false;
    };
    let me = own_group().as_raw_nonzero().to_string();
    let spawned = shells().into_iter().find_map(|shell| {
        Command::new(shell)
            .args(["-c", r#"trap "" TTOU; exec "$0" "$1" "$2""#])
            .arg(&program)
            .args([HELPER, me.as_str()])
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
    });
    let Some(mut child) = spawned else {
        return false;
    };
    let until = Instant::now() + HELPER_WAIT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < until => std::thread::sleep(HELPER_POLL),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
    look() == Front::Ours
}

/// 连着 [`MOST_TRIES`] 次拿不回前台、不再起帮手了：在屏幕最下面一行照实说一句，盖掉原来那句「命令结束以后按键就好了」
/// （同 `terminal.rs` 的 `cannot_take_back`：终端设了 `tostop` 的不写，写不进去的不管）。
fn gave_up() {
    use super::terminal;
    if !terminal::may_write() {
        return;
    }
    let rows = terminal::size().map_or(24, |(_, rows)| rows);
    let line = format!(
        "\x1b7\x1b[{rows};1H\x1b[2K\x1b[7m litemiyu: gave up taking this terminal back after {MOST_TRIES} tries. \
         To try again: kill -CONT {pid}. To quit: close the window or send SIGTERM. \x1b[0m\x1b8",
        pid = std::process::id()
    );
    if terminal::execute(&mut io::stdout(), &[&line]).is_err() {}
}

/// 起帮手用的 shell，照先后：`/bin/sh`，再照 `PATH` 找的 `sh`（测试的口子 [`HELPER_SH_ENV`] 设了的只用它）。
fn shells() -> Vec<std::path::PathBuf> {
    if let Some(only) = std::env::var_os(HELPER_SH_ENV) {
        return vec![only.into()];
    }
    let mut found = vec![std::path::PathBuf::from("/bin/sh")];
    for dir in std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
    {
        let sh = dir.join("sh");
        if sh.is_file() && !found.contains(&sh) {
            found.push(sh);
        }
    }
    found
}

/// 帮手换成的程序：这一个程序文件本身。Linux 上用 `/proc/<进程号>/exe`（程序文件被换掉、删掉了也还是正在跑的这一份），
/// Android 等别的系统照标准库认的路径（Termux 里经 `/proc/*/exe` 执行会落进受限的 `com_android_runtime` namespace 导致 `libtermux-exec.so` 加载失败）。那个路径上已经没有文件的（macOS 上 `brew upgrade` 换了版本目录、删了旧的）是错误：起不了帮手，
/// 不去起一个当场失败的进程（2026-11-28 帮手八十二，同帮手六十四给命令的跳板定的办法）。
fn program() -> io::Result<std::path::PathBuf> {
    if cfg!(target_os = "linux") {
        let own = std::path::PathBuf::from(format!("/proc/{}/exe", std::process::id()));
        if own.exists() {
            return Ok(own);
        }
    }
    let own = std::env::current_exe()?;
    match own.exists() {
        true => Ok(own),
        false => Err(io::Error::from(io::ErrorKind::NotFound)),
    }
}

/// 帮手（`crates/lm2/src/main.rs` 头一件事调）：命令行是 `<程序> __litemiyu_take_terminal <进程组>` 的，开控制终端、把那一组设成
/// 前台，交回退出码；别的命令行交回 `None`，照常往下走。`SIGTTOU` 由起它的 `/bin/sh` 忽略好了（[`take_back`]）。
pub fn helper() -> Option<ExitCode> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != HELPER {
        return None;
    }
    let group = args
        .next()
        .and_then(|arg| arg.to_str()?.parse::<i32>().ok())
        .and_then(Pid::from_raw);
    let done = group.is_some_and(|group| {
        std::fs::File::options()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .is_ok_and(|tty| rustix::termios::tcsetpgrp(&tty, group).is_ok())
    });
    Some(if done {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// 读按键的线程多等的两头：子进程结束（`SIGCHLD`：命令做完了，看前台还是不是我们）、被继续（`SIGCONT`：`fg` 回来了，模式
/// 重新设好、整屏重画）。处理函数只往套接字里写一个字节（`signal-hook` 的 `pipe`，同 `SIGWINCH`）；子进程 `exec` 时处理函数
/// 复位成默认的，命令看到的信号处置和原来一样。
pub struct Doors {
    /// `SIGCHLD` 写这一头的另一头。
    pub child: UnixStream,
    /// `SIGCONT` 写这一头的另一头。
    pub cont: UnixStream,
}

impl Doors {
    /// 装上。
    ///
    /// # Errors
    ///
    /// 开不了本机套接字、登记不了信号。
    pub fn install() -> io::Result<Doors> {
        let continued = CONTINUED.get_or_init(|| Arc::new(AtomicBool::new(false)));
        signal_hook::flag::register(signal_hook::consts::SIGCONT, Arc::clone(continued))?;
        let doors = Doors {
            child: door(signal_hook::consts::SIGCHLD)?,
            cont: door(signal_hook::consts::SIGCONT)?,
        };
        // 起来时看一眼：前台是我们的就记下拿着（shell 集成的后台进程不进全屏，不然要等头一次读按键才记）。
        look();
        Ok(doors)
    }
}

/// `signal` 来了往里写一个字节的那一对的读的一头（不阻塞）。
fn door(signal: i32) -> io::Result<UnixStream> {
    let (knock, door) = UnixStream::pair()?;
    door.set_nonblocking(true)?;
    knock.set_nonblocking(true)?;
    signal_hook::low_level::pipe::register(signal, knock)?;
    Ok(door)
}

/// 前台被抢了、拿不回来（[`take_back`] 失败）：读按键的线程见到它先不读终端，等下一个命令结束、被继续再看。
#[derive(Debug)]
pub struct Taken;

impl std::fmt::Display for Taken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the terminal foreground was taken by another process group")
    }
}

impl std::error::Error for Taken {}

/// [`Taken`] 的错误。
pub fn taken() -> io::Error {
    io::Error::other(Taken)
}

/// 是不是 [`taken`]。
pub fn is_taken(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|inner| inner.is::<Taken>())
}

#[cfg(test)]
mod tests;
