//! 原始模式、终端大小、问认不认 kitty 键盘协议（同 crossterm 0.29 `terminal/sys/unix.rs` 的做法），和写出去的那几句
//! 转义（同 crossterm 的命令逐字节一样）。

use std::fs::File;
use std::io::{self, Write};
use std::sync::{Mutex, MutexGuard, PoisonError};

use rustix::fd::{AsFd, BorrowedFd};
use rustix::termios::{OptionalActions, Termios};

pub use super::source::supports_keyboard_enhancement;

/// 进备用屏（crossterm 的 `EnterAlternateScreen`）。
pub const ENTER_ALTERNATE_SCREEN: &str = "\x1b[?1049h";
/// 离开备用屏（`LeaveAlternateScreen`）。
pub const LEAVE_ALTERNATE_SCREEN: &str = "\x1b[?1049l";
/// 粘贴括起来（`EnableBracketedPaste`）。
pub const ENABLE_BRACKETED_PASTE: &str = "\x1b[?2004h";
/// 不再括起来（`DisableBracketedPaste`）。
pub const DISABLE_BRACKETED_PASTE: &str = "\x1b[?2004l";
/// 报鼠标（`EnableMouseCapture`）：按下松开、拖、一切挪动，坐标用 rxvt、SGR 的写法（超过 223 列也报得出）。
pub const ENABLE_MOUSE_CAPTURE: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1015h\x1b[?1006h";
/// 不再报鼠标（`DisableMouseCapture`）：倒着关。
pub const DISABLE_MOUSE_CAPTURE: &str = "\x1b[?1006l\x1b[?1015l\x1b[?1003l\x1b[?1002l\x1b[?1000l";
/// 终端窗口得到、失去焦点时报一声（`?1004`，xterm 的 focus tracking）：重新得到焦点时重问终端的颜色（`app/recolor.rs`）。
/// 跟着鼠标一起开关（`terminal.rs`）：交还终端的时候关掉，不让终端把 `ESC [ I`、`ESC [ O` 送给别的程序。
pub const ENABLE_FOCUS_CHANGE: &str = "\x1b[?1004h";
/// 不再报焦点。
pub const DISABLE_FOCUS_CHANGE: &str = "\x1b[?1004l";
/// 打开 kitty 键盘协议、只要分得出转义码那一档（`PushKeyboardEnhancementFlags(DISAMBIGUATE_ESCAPE_CODES)`）。
pub const PUSH_KEYBOARD: &str = "\x1b[>1u";
/// 关掉一档（`PopKeyboardEnhancementFlags`）。
pub const POP_KEYBOARD: &str = "\x1b[<1u";
/// 藏起光标（`cursor::Hide`）。
pub const HIDE_CURSOR: &str = "\x1b[?25l";
/// 显示光标（`cursor::Show`）。
pub const SHOW_CURSOR: &str = "\x1b[?25h";
/// 清屏（`Clear(ClearType::All)`）。
pub const CLEAR_ALL: &str = "\x1b[2J";

/// 依次写出去，再冲一次（同 crossterm 的 `execute!`）。
///
/// # Errors
///
/// 写不进去。
pub fn execute(out: &mut impl Write, commands: &[&str]) -> io::Result<()> {
    // 写不进去（终端被别的程序设成了不阻塞）的等到写得进（`out.rs`，LM-46）。
    let mut out = super::out::Patient::new(out);
    for command in commands {
        out.write_all(command.as_bytes())?;
    }
    out.flush()
}

/// 在原始模式里时，出来要还回去的样子；`None` 是不在原始模式（同 crossterm 的 `TERMINAL_MODE_PRIOR_RAW_MODE`）。进了原始模式
/// 一直是 [`FIRST`] 那一份（2026-11-28 帮手七十九）。
static PRIOR: Mutex<Option<Termios>> = Mutex::new(None);

fn prior() -> MutexGuard<'static, Option<Termios>> {
    PRIOR.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 在不在原始模式。
pub fn is_raw_mode_enabled() -> bool {
    prior().is_some()
}

/// 进原始模式（已经在的不再进）。
///
/// 「原样」只认头一回进原始模式以前读到的那一份（[`FIRST`]，起来时、进全屏以前），只读一次（2026-11-28 帮手七十九，LM-11）：
/// 以后每一次让出终端回来（外部编辑器、`Ctrl+Z` 挂起以后 `fg`、前台被抢了又拿回来）都从这一份出发重新设原始模式，出来、退出
/// 时也还回这一份。原来每进一次都把当时的模式当成原样：编辑器改了模式没还原就结束（被 `kill -9`、崩了、被 `SIGTERM` 照默认
/// 动作结束）的，回来那一下把编辑器留下的原始模式记成了原样，程序退出以后终端停在原始模式（回显、行编辑、信号键、输出处理全
/// 关着），要敲 `reset`。
///
/// `Ctrl+Z` 挂起期间人在 shell 里用 `stty` 改了模式再 `fg`：回来以后照的仍是起来时的那一份，人改的那些退出时不留。这同 zsh 的
/// 规矩（作业停住时记下它的终端模式，`fg` 时设回去：我们停住以前已经还回了起来时的那一份，zsh 记下、交回的也是它）；bash 不记，
/// `fg` 时交来的是它自己当时的模式，原来照它重读（同 ncurses 回来时重读 shell 的模式）。起来时终端本身就不正常（上一个程序留下
/// 的原始模式）的程序认不出，照它办。
///
/// # Errors
///
/// 找不到终端、终端不让改。
pub fn enable_raw_mode() -> io::Result<()> {
    let mut prior = prior();
    if prior.is_some() {
        return Ok(());
    }
    may_change()?;
    with_tty(|tty| {
        let original = match FIRST.get() {
            Some(first) => first.clone(),
            None => rustix::termios::tcgetattr(tty)?,
        };
        let mut raw = original.clone();
        raw.make_raw();
        set_now(tty, &raw)?;
        // 改成了才记下原样。头一回的另存一份，退出时看门的线程不加锁也拿得到（[`reset_now`]）。
        drop(FIRST.set(original.clone()));
        *prior = Some(original);
        Ok(())
    })
}

/// 当场改终端的模式；被信号打断的再改一遍（2026-11-27 帮手五十五在 Mac 上量到：后台的 litemiyu 改模式时被停住，`fg` 回来以后
/// 这一下交回 `EINTR`，原来当成出错、整个程序退出，`bg` 再 `fg` 就没了；Linux 上内核自己重来，见不到）。
fn set_now(tty: BorrowedFd<'_>, modes: &Termios) -> io::Result<()> {
    let modes = as_given(modes);
    loop {
        match rustix::termios::tcsetattr(tty, OptionalActions::Now, &modes) {
            Err(rustix::io::Errno::INTR) => {}
            done => return done.map_err(io::Error::from),
        }
    }
}

/// 交给 `tcsetattr` 的那一份，让终端的模式照读到的原样写回去。
///
/// rustix 在 Linux 上走 libc 那一套的平台（它没有直接发系统调用那一套的，比如 LoongArch）上，`tcsetattr` 总照输入速度把
/// `c_cflag` 里输入波特率那几位（`CIBAUD`）明写出来。内核给的那几位常是 0（输入速度同输出），照原样写回就该还是 0；不改的话
/// `stty -g` 看到的 `c_cflag` 多了那几位（例如 `bf` 成了 `f00bf`），终端没有原样还回去。输入速度记成 0 时它写的正是 0。
/// 只在那几位本来就是 0 时这样办（`set_input_speed(0)` 清掉那几位以后什么都没变）；别的平台上 rustix 照原样发，这里不碰。
pub(crate) fn as_given(modes: &Termios) -> std::borrow::Cow<'_, Termios> {
    let libc_backend = cfg!(all(
        target_os = "linux",
        not(any(
            target_arch = "x86",
            target_arch = "x86_64",
            target_arch = "arm",
            target_arch = "aarch64",
            target_arch = "riscv64"
        ))
    ));
    let mut given = modes.clone();
    match libc_backend
        && given.set_input_speed(0).is_ok()
        && given.control_modes == modes.control_modes
    {
        true => std::borrow::Cow::Owned(given),
        false => std::borrow::Cow::Borrowed(modes),
    }
}

/// 头一回进原始模式以前终端的样子：「原样」只认它（[`enable_raw_mode`]、[`reset_now`]）。
static FIRST: std::sync::OnceLock<Termios> = std::sync::OnceLock::new();

/// 头一回进原始模式以前的样子写成一串字（CF-1，交给对话里起的设置页子进程，`embed.rs`）：`cfmakeraw` 动的只有四组标志和
/// `VMIN`、`VTIME`，就记这几样，十六进制、冒号隔开。还没进过原始模式的是 `None`。
pub fn original_text() -> Option<String> {
    use rustix::termios::SpecialCodeIndex as I;
    let first = FIRST.get()?;
    Some(format!(
        "{:x}:{:x}:{:x}:{:x}:{:x}:{:x}",
        first.input_modes.bits(),
        first.output_modes.bits(),
        first.control_modes.bits(),
        first.local_modes.bits(),
        first.special_codes[I::VMIN],
        first.special_codes[I::VTIME],
    ))
}

/// 照 [`original_text`] 那串字定「原样」（CF-1，子进程起来时、进原始模式以前）：拿现在的模式（父进程设的原始模式）换上那几样。
/// 读不懂的、已经定过的什么都不做（照现在的当原样，同单独起来）。
#[allow(
    clippy::useless_conversion,
    reason = "标志在 Linux 上是 32 位、macOS 上是 64 位，照平台换"
)]
pub fn adopt_original(text: &str) {
    use rustix::termios::{
        ControlModes, InputModes, LocalModes, OutputModes, SpecialCodeIndex as I,
    };
    let fields: Vec<u64> = text
        .split(':')
        .filter_map(|part| u64::from_str_radix(part, 16).ok())
        .collect();
    let [input, output, control, local, vmin, vtime] = fields[..] else {
        return;
    };
    let read = with_tty(|tty| rustix::termios::tcgetattr(tty).map_err(io::Error::from));
    let (Ok(mut modes), Ok(vmin), Ok(vtime)) = (read, u8::try_from(vmin), u8::try_from(vtime))
    else {
        return;
    };
    // 标志的类型照平台（Linux 上 32 位，macOS 上 64 位）。
    let (Some(input), Some(output), Some(control), Some(local)) = (
        input.try_into().ok(),
        output.try_into().ok(),
        control.try_into().ok(),
        local.try_into().ok(),
    ) else {
        return;
    };
    modes.input_modes = InputModes::from_bits_retain(input);
    modes.output_modes = OutputModes::from_bits_retain(output);
    modes.control_modes = ControlModes::from_bits_retain(control);
    modes.local_modes = LocalModes::from_bits_retain(local);
    modes.special_codes[I::VMIN] = vmin;
    modes.special_codes[I::VTIME] = vtime;
    drop(FIRST.set(modes));
}

/// 退出时看门的线程用（2026-11-27 帮手四十七）：不管主线程走到了哪里，把终端改回头一回进原始模式以前的样子。不加 [`PRIOR`]
/// 那把锁：主线程可能正拿着它卡在缺页上，等它就退不了。改 termios 是当场生效的那一种，重复改一遍也没有坏处。出错的不管。
///
/// 前台不是我们的不改（2026-11-27 帮手五十五）：后台组改终端模式会被停住，看门的线程在这里停住就退不了；也不起帮手去拿回来
/// （内存紧的时候起进程要等）。
pub fn reset_now() {
    if super::front::look() != super::front::Front::Ours {
        return;
    }
    if let Some(original) = FIRST.get() {
        drop(with_tty(|tty| set_now(tty, original)));
    }
}

/// 还回进原始模式以前的样子（不在原始模式的什么都不做）。
///
/// # Errors
///
/// 找不到终端、终端不让改。
pub fn disable_raw_mode() -> io::Result<()> {
    let mut prior = prior();
    let Some(original) = prior.clone() else {
        return Ok(());
    };
    // 外面的 shell 拿着终端（人把我们放到了后台）：改不了，也不用改（shell 拿回终端时自己设回它的模式）；硬改会被停住，退出时
    // 停在这里就退不了（2026-11-27 帮手五十五）。被我们起的命令抢了的先拿回来。
    match super::front::look() {
        super::front::Front::Away => {
            *prior = None;
            return Ok(());
        }
        super::front::Front::Stolen if !super::front::take_back() => {
            return Err(super::front::taken());
        }
        _ => {}
    }
    with_tty(|tty| {
        set_now(tty, &original)?;
        *prior = None;
        Ok(())
    })
}

/// 进原始模式以前看一眼前台（2026-11-27 帮手五十五，`front.rs`）：被我们起的命令抢了的先拿回来，拿不回来的报 [`super::front::taken`]
/// （硬改会被停住）。外面的 shell 拿着的照原来的规矩改：内核让我们停住，等人 `fg`。
fn may_change() -> io::Result<()> {
    match super::front::look() {
        super::front::Front::Stolen if !super::front::take_back() => Err(super::front::taken()),
        _ => Ok(()),
    }
}

/// 往终端写字会不会被停住（`front.rs` 拿不回前台时留说明用）：前台是我们的、终端没设 `tostop` 的写得了。读不了终端模式的当
/// 写得了（写不进去的由写的那一下报）。
pub fn may_write() -> bool {
    if super::front::look() == super::front::Front::Ours {
        return true;
    }
    with_tty(|tty| rustix::termios::tcgetattr(tty).map_err(io::Error::from)).map_or(true, |modes| {
        !modes
            .local_modes
            .contains(rustix::termios::LocalModes::TOSTOP)
    })
}

/// 前台拿回来以后（`front.rs`）：还在原始模式的照进原始模式以前的样子重新进一遍（命令可能改过终端的模式，比如 `stty sane`），
/// 不在的什么都不做。
///
/// # Errors
///
/// 找不到终端、终端不让改。
pub fn reapply_raw_mode() -> io::Result<()> {
    let prior = prior();
    let Some(original) = prior.as_ref() else {
        return Ok(());
    };
    let mut raw = original.clone();
    raw.make_raw();
    with_tty(|tty| {
        set_now(tty, &raw)?;
        Ok(())
    })
}

/// 读按键、等按键的那个终端（[`super::source`] 读、`reader.rs` 等）：标准输入是终端的就是它，Linux 上和原来一样；不是的（接了
/// 管道、`/dev/null`），照 [`device`] 开一份，整个进程开一次留着。
///
/// 原来标准输入不是终端时读的是 `/dev/tty`、等的却是标准输入：接 `/dev/null` 的一直有得读，读按键的线程空转、占满一个核；
/// 接着一个没人写的管道的从来等不到，按键读不进来；管道那一头关了的当场当成挂断，程序退出（旧程序 crossterm 那一路也是这样）。
/// 现在读、等的是同一个终端。macOS 上 `poll` 等不了 `/dev/tty` 这个设备（当场回 `POLLNVAL`，原来会当成挂断退出），所以先照
/// 设备名开真的终端，同 shell 集成的前台进程（`shellhook/front.rs` 的 `terminal`，照旧程序 `cli/shellhook/say.rs`）。
///
/// # Errors
///
/// 标准输入不是终端，又开不了终端（没有终端的进程）：照开 `/dev/tty` 报的错。
pub fn input() -> io::Result<BorrowedFd<'static>> {
    static DEVICE: std::sync::OnceLock<Result<File, i32>> = std::sync::OnceLock::new();
    let stdin = rustix::stdio::stdin();
    if rustix::termios::isatty(stdin) {
        return Ok(stdin);
    }
    let opened = DEVICE.get_or_init(|| {
        device().map_err(|e| {
            e.raw_os_error()
                .unwrap_or(rustix::io::Errno::NXIO.raw_os_error())
        })
    });
    match opened {
        Ok(file) => Ok(file.as_fd()),
        Err(code) => Err(io::Error::from_raw_os_error(*code)),
    }
}

/// 开这个进程的终端（能读能写）：先照标准错误、标准输出认出终端的设备名（`/dev/pts/3`、`/dev/ttys003`）再开，都认不出的才开
/// `/dev/tty`。
fn device() -> io::Result<File> {
    use std::os::unix::ffi::OsStrExt;
    let open = |path: &std::ffi::OsStr| File::options().read(true).write(true).open(path);
    let named = |fd: BorrowedFd<'_>| {
        let name = rustix::termios::ttyname(fd, Vec::new()).ok()?;
        open(std::ffi::OsStr::from_bytes(name.to_bytes())).ok()
    };
    match named(rustix::stdio::stderr()).or_else(|| named(rustix::stdio::stdout())) {
        Some(file) => Ok(file),
        None => open(std::ffi::OsStr::new("/dev/tty")),
    }
}

/// 退出时写还原转义用的那一份不阻塞的终端（[`soon_tty`]）：进全屏时开好（[`prepare_soon`]）。开不了的是 `None`。
static SOON_TTY: std::sync::OnceLock<Option<rustix::fd::OwnedFd>> = std::sync::OnceLock::new();

/// 进全屏时调：开好退出时写还原转义用的那一份终端（2026-11-27 帮手四十七）。退出时再开的话，内存紧的时候认设备名、开文件
/// 这几步每一步都可能要等，量到退出慢了几秒；照标准输出认设备名（`ttyname`）放在起来的时候，排过函数的程序说一句以后闲下来
/// 多占 64 kB（要多读几页只读数据，红线第 2、3 条）。所以起来时开的是 `/dev/tty`：起来时问窗口大小本来就开它
/// （[`window_size`]），用的是同一句字、同一条路。
pub fn prepare_soon() {
    SOON_TTY.get_or_init(soon_tty);
}

/// 另开一份不阻塞的终端：同一个设备（这个进程的控制终端 `/dev/tty`），不改标准输出那一份的标记，shell 接着用它。标准输出不是
/// 终端的、没有控制终端的没有。
fn soon_tty() -> Option<rustix::fd::OwnedFd> {
    use std::os::unix::fs::OpenOptionsExt;
    if !rustix::termios::isatty(rustix::stdio::stdout()) {
        return None;
    }
    let flags = rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOCTTY;
    let file = File::options()
        .write(true)
        .custom_flags(i32::try_from(flags.bits()).ok()?)
        .open("/dev/tty")
        .ok()?;
    Some(rustix::fd::OwnedFd::from(file))
}

/// 退出时把 `bytes` 写给终端，写不进去的最多等 `wait`（2026-11-27 帮手四十七）：终端窗口关了（`SIGHUP`）、那头不读了（流控停着、
/// 远端卡住）的时候，照平常的写会一直卡在这里，退不了。写的是进全屏时开好的那一份不阻塞的终端（[`prepare_soon`]），出错的当场
/// 不写了。没开好的不写。交回写完了没有（没开好的是没写完）。原来一律只等 100 毫秒、不交回写完没有（2026-11-28 帮手九十，
/// LM-46：终端卡住一百来毫秒，还原就放弃了，备用屏、鼠标上报都留着），现在由调的一方定等多久（`terminal.rs` 的 `leave_now`、
/// `leave_last`）。
pub fn write_within(bytes: &[u8], wait: std::time::Duration) -> bool {
    match SOON_TTY.get() {
        Some(Some(tty)) => write_to(tty.as_fd(), bytes, wait),
        _ => false,
    }
}

/// 把 `bytes` 写进不阻塞的 `tty`：写不进的最多等 `wait`，出错的当场不写了。交回写完了没有。
fn write_to(tty: BorrowedFd<'_>, bytes: &[u8], wait: std::time::Duration) -> bool {
    let until = std::time::Instant::now() + wait;
    let mut left = bytes;
    while !left.is_empty() {
        match rustix::io::write(tty, left) {
            Ok(0) => return false,
            Ok(n) => left = left.get(n..).unwrap_or_default(),
            Err(rustix::io::Errno::INTR) => {}
            Err(rustix::io::Errno::AGAIN) => {
                let wait = until.saturating_duration_since(std::time::Instant::now());
                let Ok(timeout) = rustix::event::Timespec::try_from(wait) else {
                    return false;
                };
                let mut fds = [rustix::event::PollFd::new(
                    &tty,
                    rustix::event::PollFlags::OUT,
                )];
                if wait.is_zero()
                    || !matches!(rustix::event::poll(&mut fds, Some(&timeout)), Ok(n) if n > 0)
                {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
    true
}

/// 拿终端的描述符办事：标准输入是终端的用它，不是的另开 `/dev/tty`（同 crossterm 的 `tty_fd`）。
pub(super) fn with_tty<T>(work: impl FnOnce(BorrowedFd<'_>) -> io::Result<T>) -> io::Result<T> {
    let stdin = rustix::stdio::stdin();
    if rustix::termios::isatty(stdin) {
        return work(stdin);
    }
    let tty = File::options().read(true).write(true).open("/dev/tty")?;
    work(tty.as_fd())
}

/// 窗口多大：几列几行，和像素（不填像素的终端报 0）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowSize {
    /// 几行。
    pub rows: u16,
    /// 几列。
    pub columns: u16,
    /// 宽多少像素。
    pub width: u16,
    /// 高多少像素。
    pub height: u16,
}

/// 窗口多大：问 `/dev/tty`，开不了的问标准输出（同 crossterm）。
///
/// # Errors
///
/// 不是终端。
pub fn window_size() -> io::Result<WindowSize> {
    let size = match File::open("/dev/tty") {
        Ok(tty) => rustix::termios::tcgetwinsize(&tty),
        Err(_) => rustix::termios::tcgetwinsize(rustix::stdio::stdout()),
    }?;
    Ok(WindowSize {
        rows: size.ws_row,
        columns: size.ws_col,
        width: size.ws_xpixel,
        height: size.ws_ypixel,
    })
}

/// 几列、几行。
///
/// crossterm 问不到窗口大小时还会起 `tput` 再问一次；全屏界面进得了原始模式就问得到，这里不起。问到 0 的那一边（嵌入式设备的
/// 串口控制台没人设过窗口大小，busybox 也没有 `stty`）照环境变量 `COLUMNS`、`LINES`，没有的当 80 列、24 行；
/// 问到的不是 0 的照问到的。
///
/// # Errors
///
/// 不是终端。
pub fn size() -> io::Result<(u16, u16)> {
    let size = window_size()?;
    let env = |name: &str| std::env::var(name).ok();
    Ok((
        or_default(size.columns, env("COLUMNS"), 80),
        or_default(size.rows, env("LINES"), 24),
    ))
}

/// 问到的一边是 0 的照环境变量里写的（大于 0 的整数），没有的照 `default`。
fn or_default(asked: u16, env: Option<String>, default: u16) -> u16 {
    if asked > 0 {
        return asked;
    }
    env.and_then(|value| value.trim().parse::<u16>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::or_default;

    #[test]
    fn a_zero_side_falls_back_to_the_environment_then_eighty_by_twenty_four() {
        // 串口控制台：问到 0×0。
        assert_eq!(or_default(0, None, 80), 80);
        assert_eq!(or_default(0, None, 24), 24);
        assert_eq!(or_default(0, Some("132".into()), 80), 132);
        assert_eq!(or_default(0, Some(" 50 ".into()), 24), 50);
        // 写的不是正整数的不算。
        for bad in ["0", "", "abc", "-3", "70000"] {
            assert_eq!(or_default(0, Some(bad.into()), 80), 80, "{bad:?}");
        }
        // 问到的不是 0 的照问到的，环境变量不看。
        assert_eq!(or_default(120, Some("80".into()), 80), 120);
        assert_eq!(or_default(1, None, 24), 1);
    }
}
