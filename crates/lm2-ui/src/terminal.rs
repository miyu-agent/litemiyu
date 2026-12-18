//! 进出全屏：原始模式、备用屏、粘贴括起来、鼠标、焦点报告（`?1004`，跟着鼠标一起开关）；终端认得 kitty 键盘协议的另打开它（Shift+Enter 才分得出来，同 miyu-tui
//! `main.rs`）。出去的时候（正常退、出错、崩了）都要把终端还回原样。

use std::io::{self, Write};
use std::panic::PanicHookInfo;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use crate::term::terminal::{
    self, CLEAR_ALL, DISABLE_BRACKETED_PASTE, DISABLE_FOCUS_CHANGE, DISABLE_MOUSE_CAPTURE,
    ENABLE_BRACKETED_PASTE, ENABLE_FOCUS_CHANGE, ENABLE_MOUSE_CAPTURE, ENTER_ALTERNATE_SCREEN,
    HIDE_CURSOR, LEAVE_ALTERNATE_SCREEN, POP_KEYBOARD, PUSH_KEYBOARD, SHOW_CURSOR, execute,
};

/// kitty 键盘协议开着（[`keyboard_on`]）：退出、挂起、让出终端时照它关，回来再开。崩的时候 panic 钩子里也照它关。
static KEYBOARD: AtomicBool = AtomicBool::new(false);

/// 终端答了认得 kitty 键盘协议：打开（只要分得出 Shift+Enter 这类，同 miyu-tui 的 `DISAMBIGUATE_ESCAPE_CODES`）。
///
/// # Errors
///
/// 写不进终端。
pub fn keyboard_on() -> io::Result<()> {
    KEYBOARD.store(true, Ordering::Relaxed);
    push_keyboard(&mut io::stdout())
}

/// kitty 键盘协议开着没有（CF-1：交给设置页的子进程，`embed.rs`）。
pub fn keyboard() -> bool {
    KEYBOARD.load(Ordering::Relaxed)
}

/// 开着键盘协议的：再开一次（挂起、让出终端回来以后）。
fn push_keyboard(out: &mut impl Write) -> io::Result<()> {
    if KEYBOARD.load(Ordering::Relaxed) {
        execute(out, &[PUSH_KEYBOARD])?;
    }
    Ok(())
}

/// 开着键盘协议的：关掉（交还终端以前）。
fn pop_keyboard(out: &mut impl Write) -> io::Result<()> {
    if KEYBOARD.load(Ordering::Relaxed) {
        execute(out, &[POP_KEYBOARD])?;
    }
    Ok(())
}

/// 全屏期间拿着它；放掉的时候把终端还回原样。
pub struct Fullscreen;

impl Fullscreen {
    /// 进全屏。崩的时候也先把终端还回去，再照原来的样子报。
    ///
    /// # Errors
    ///
    /// 标准输出不是终端，或者终端不让改模式。
    pub fn enter() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        execute(
            &mut io::stdout(),
            &[
                ENTER_ALTERNATE_SCREEN,
                ENABLE_BRACKETED_PASTE,
                ENABLE_MOUSE_CAPTURE,
                ENABLE_FOCUS_CHANGE,
            ],
        )?;
        let report = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| on_panic(info, report.as_ref())));
        // 退出时写还原转义的那一份终端先开好（2026-11-27 帮手四十七）。
        terminal::prepare_soon();
        FULL.store(true, Ordering::Relaxed);
        Ok(Self)
    }
}

/// 这一个进程是对话里起的设置页（CF-1，`embed.rs`）：对话进程的进程号。终端的模式归对话进程，进出都不写；对话进程不在了（被
/// `SIGKILL` 了，退出时父进程号变了）的照单独运行把终端完全还原。0 是不是。
static EMBEDDED: AtomicI32 = AtomicI32::new(0);

/// 这一个进程是对话里起的设置页、对话进程还在（[`EMBEDDED`]）。
pub fn embedded() -> bool {
    let parent = EMBEDDED.load(Ordering::Relaxed);
    parent != 0 && rustix::process::Pid::as_raw(rustix::process::getppid()) == parent
}

impl Fullscreen {
    /// 接过对话进程的全屏（CF-1，`embed.rs`），一个字节都不写：备用屏、粘贴括起来、鼠标、kitty 键盘协议（`keyboard` 是它开着没有）
    /// 对话进程都开好了。原始模式也开着：这里照样「进」一遍，「原样」照对话进程交来的（`tty`，开外部编辑器时交给编辑器的是它）。
    ///
    /// # Errors
    ///
    /// 标准输出不是终端。
    #[optimize(size)]
    pub fn adopt(parent: i32, keyboard: bool, tty: Option<&str>) -> io::Result<Self> {
        EMBEDDED.store(parent, Ordering::Relaxed);
        KEYBOARD.store(keyboard, Ordering::Relaxed);
        if let Some(tty) = tty {
            terminal::adopt_original(tty);
        }
        terminal::enable_raw_mode()?;
        let report = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| on_panic(info, report.as_ref())));
        terminal::prepare_soon();
        FULL.store(true, Ordering::Relaxed);
        Ok(Self)
    }
}

/// 设置页的子进程退出了、没照约定交回（崩了、被杀、程序文件换成了认不出交接的别的版本，CF-1）：它可能自己离开了备用屏、关了
/// 模式、还了终端模式。照进全屏那样再来一遍（宁可闪一下，不能坏）；整屏重画由调的一方做。
pub fn retake() {
    if let Err(error) = terminal::reapply_raw_mode().or_else(|_| terminal::enable_raw_mode()) {
        eprintln!("litemiyu: raw mode not restored: {error}");
    }
    let mut out = io::stdout();
    let back = pop_keyboard(&mut out)
        .and_then(|()| {
            execute(
                &mut out,
                &[
                    ENTER_ALTERNATE_SCREEN,
                    ENABLE_BRACKETED_PASTE,
                    ENABLE_MOUSE_CAPTURE,
                    ENABLE_FOCUS_CHANGE,
                ],
            )
        })
        .and_then(|()| push_keyboard(&mut out));
    if let Err(error) = back {
        eprintln!("litemiyu: terminal modes not restored: {error}");
    }
}

/// 进了全屏（[`Fullscreen::enter`]）：前台拿回来以后（[`regained`]）要把全屏、鼠标、粘贴重新打开。shell 集成不进全屏，不开。
static FULL: AtomicBool = AtomicBool::new(false);

/// 终端的前台被我们起的命令抢走、又拿回来了以后（2026-11-27 帮手五十五，`term/front.rs`；读按键的线程调）：命令可能改过终端的
/// 模式（`stty sane`、交互式 shell 退出时设回它的那一套），也可能直接往终端上写过字。还在原始模式的重新进一遍；全屏的再把备用屏、
/// 粘贴括起来、鼠标、kitty 键盘协议打开一遍（键盘协议先关一档再开一档，没被动过的叠不上第二档），清屏。整屏重画由调的一方送一个
/// 窗口大小的事件给主循环（`Screen::resize`）。挂起、让出终端给编辑器的时候不在原始模式，什么都不做；编辑器抢了前台、当时拿不
/// 回来的（[`edit`]）这时进原始模式。
pub fn regained() {
    if RAW_WANTED.swap(false, Ordering::SeqCst) {
        if let Err(error) = terminal::enable_raw_mode() {
            eprintln!("litemiyu: raw mode not restored: {error}");
        }
    } else if !terminal::is_raw_mode_enabled() {
        return;
    } else if let Err(error) = terminal::reapply_raw_mode() {
        eprintln!("litemiyu: raw mode not restored: {error}");
    }
    if !FULL.load(Ordering::Relaxed) {
        return;
    }
    let mut out = io::stdout();
    let restored = pop_keyboard(&mut out)
        .and_then(|()| {
            execute(
                &mut out,
                &[
                    ENTER_ALTERNATE_SCREEN,
                    ENABLE_BRACKETED_PASTE,
                    ENABLE_MOUSE_CAPTURE,
                    ENABLE_FOCUS_CHANGE,
                    CLEAR_ALL,
                ],
            )
        })
        .and_then(|()| push_keyboard(&mut out));
    if let Err(error) = restored {
        eprintln!("litemiyu: terminal modes not restored: {error}");
    }
}

/// 崩了的时候（[`Fullscreen::enter`] 装的钩子）：先把终端还回原样，再记下崩在哪（`crash.rs`），终端里照旧用原来的钩子
/// （`report`）打出报错，另说一句记在哪。
pub fn on_panic(info: &PanicHookInfo<'_>, report: &(dyn Fn(&PanicHookInfo<'_>) + Send + Sync)) {
    restore();
    let kept = crate::crash::record(info);
    report(info);
    if let Some(path) = kept {
        eprintln!("litemiyu: crash recorded in {}", path.display());
    }
}

/// 挂起到后台（`Ctrl+Z`，Miyu 蓝图「按键」）：把终端还原（鼠标、粘贴、全屏、原始模式都退掉），给自己所在的整个进程组发
/// `SIGTSTP`（同终端发的 `Ctrl+Z`，同 vim、less）；`fg` 回来以后重新进全屏。引擎线程跟着整个进程停，回来接着走。交回以后下一帧
/// 要整屏重画（`Screen::resize`）。
///
/// 发给整组，不只发给自己（2026-11-30 帮手九十五，Mac 上碰到、和平台无关）：外面套着一层不管作业的进程时（`sh -c 'litemiyu; …'`、
/// 不带 `exec` 的启动脚本），只停自己的话那一层还在等它，shell 看这个作业没停，提示符不回来，终端卡在停住的程序手里。组里另外
/// 只有我们自己留在组里的子进程（拿回前台的帮手、剪贴板的小程序、外部编辑器不会同时开着）和 shell 集成的前台进程
/// （`shellhook/front.rs`，它本来就把整组停下）；工具、MCP、后台任务起的子进程都在新的会话里，不受影响。
///
/// # Errors
///
/// 发不了信号、回来以后进不了全屏。
pub fn suspend() -> io::Result<()> {
    restore();
    // 自己交出终端：回来以前前台不是我们的，不算被抢（`term/front.rs`，`bg` 以后前台开着别的程序也不去抢）。
    crate::term::front::release();
    rustix::process::kill_current_process_group(rustix::process::Signal::TSTP)?;
    // 到这里已经 `fg` 回来了（没有作业控制的会话里信号被丢掉，当场回来）。
    terminal::enable_raw_mode()?;
    execute(
        &mut io::stdout(),
        &[
            ENTER_ALTERNATE_SCREEN,
            ENABLE_BRACKETED_PASTE,
            ENABLE_MOUSE_CAPTURE,
            ENABLE_FOCUS_CHANGE,
            CLEAR_ALL,
        ],
    )?;
    push_keyboard(&mut io::stdout())
}

/// 让出终端给编辑器（[`edit`]）的结果。
pub struct Edited {
    /// 编辑器怎么退的（起不来、等不到的是错误）。
    pub ran: io::Result<std::process::ExitStatus>,
    /// 编辑器开着时收到了要结束的哪个信号。
    pub signal: Option<i32>,
    /// 编辑器抢了前台没还、又拿不回来（`term/front.rs`）：读按键的线程还停着，由调的一方整屏画完一帧以后叫它接着读
    /// （[`crate::reader::Reader::resume`]），它见前台拿不回来，在最下面一行留那句说明（[`cannot_take_back`]），先画的一帧盖不掉。
    pub lost: bool,
}

/// 编辑器抢了前台、拿不回来（[`edit`]）：前台再回到我们手里时（[`regained`]）要重新进原始模式。
static RAW_WANTED: AtomicBool = AtomicBool::new(false);

/// 让出终端给编辑器（Miyu 终端 `main.rs` 的 `edit`）：读按键的停下，关掉鼠标、粘贴和原始模式；不离开备用屏（离开会露出
/// 底下 shell 的内容，光标先飞到左下角再飞进编辑器），光标藏起来等编辑器自己画上来。编辑器退出了回全屏（它自己离开了
/// 备用屏的马上进回去）、接着读。交回编辑器跑没跑起来；回全屏回不去的是错误。
///
/// 编辑器（或者包它的 `zsh -ic …`）抢了前台没还、又拿不回来的（2026-11-27 帮手六十）：原来进原始模式那一下报错、提前交回，读按键
/// 的线程一直停着，屏幕空白、按键没反应、`SIGTERM` 也没人管。现在照拿不回来办（[`Edited::lost`]）：后台组改不了终端模式（硬改会
/// 被停住），只往终端写得进的那几样（回备用屏、清屏、kitty 键盘协议那一档，终端设了 `tostop` 的一样都不写）；鼠标、粘贴括起来
/// 不开（这时没人读终端，开了以后鼠标一动，上报的字就回显在屏幕上）。前台回到我们手里时 [`regained`] 进原始模式、把它们都开好。
///
/// # Errors
///
/// 回不去全屏。
pub fn edit(
    keys: &crate::reader::Reader,
    editor: &str,
    file: &std::path::Path,
    quit: Option<&crate::term::signals::Quit>,
) -> io::Result<Edited> {
    // 读按键的线程叫不停（敲门写不进，RD-1）：不开编辑器（它和那条线程会抢着读终端），照编辑器起不来交回，同现成的说法。
    if let Err(error) = keys.pause() {
        return Ok(Edited {
            ran: Err(error),
            signal: None,
            lost: false,
        });
    }
    // 下面哪一步出了错提前交回的，先叫读按键的接着读（2026-11-28 帮手八十二，清单庚 1 第三件）：原来停着不恢复，之后按键再也读不到，
    // 头一次 `SIGTERM` 也没人读。
    let resumed = |error: io::Error| {
        keys.resume();
        error
    };
    let mut out = io::stdout();
    if let Err(error) = crate::pointer::reset(&mut out) {
        eprintln!("litemiyu: pointer not restored: {error}");
    }
    // 像素坐标关掉（Miyu 终端 `main.rs` 的 `leave`）。
    crate::pixel_mouse::PixelMouse::default()
        .reset(&mut out)
        .map_err(resumed)?;
    pop_keyboard(&mut out).map_err(resumed)?;
    execute(
        &mut out,
        &[
            DISABLE_FOCUS_CHANGE,
            DISABLE_MOUSE_CAPTURE,
            DISABLE_BRACKETED_PASTE,
            HIDE_CURSOR,
        ],
    )
    .map_err(resumed)?;
    terminal::disable_raw_mode().map_err(resumed)?;
    // 等编辑器的时候也看要结束的信号（`editor.rs` 的 `run_heeding`）：来了的叫编辑器结束，交回是哪个信号。
    let (ran, signal) = crate::editor::run_heeding(editor, file, quit);
    match terminal::enable_raw_mode() {
        Err(error) if crate::term::front::is_taken(&error) => {
            RAW_WANTED.store(true, Ordering::SeqCst);
            if terminal::may_write() {
                let mut out = io::stdout();
                let back = execute(&mut out, &[ENTER_ALTERNATE_SCREEN, CLEAR_ALL])
                    .and_then(|()| push_keyboard(&mut out));
                if let Err(error) = back {
                    eprintln!("litemiyu: terminal modes not restored: {error}");
                }
            }
            return Ok(Edited {
                ran,
                signal,
                lost: true,
            });
        }
        other => other.map_err(resumed)?,
    }
    execute(
        &mut io::stdout(),
        &[
            ENTER_ALTERNATE_SCREEN,
            ENABLE_BRACKETED_PASTE,
            ENABLE_MOUSE_CAPTURE,
            ENABLE_FOCUS_CHANGE,
            CLEAR_ALL,
        ],
    )
    .map_err(resumed)?;
    push_keyboard(&mut io::stdout()).map_err(resumed)?;
    keys.resume();
    Ok(Edited {
        ran,
        signal,
        lost: false,
    })
}

impl Drop for Fullscreen {
    fn drop(&mut self) {
        // 退出时已经还原过的（[`leave_now`]）不再写一遍：终端那头可能已经不在了。
        if !LEFT.load(Ordering::SeqCst) {
            restore();
        }
    }
}

/// 前台被我们起的命令抢了、又拿不回来（`term/front.rs`：起不了帮手）的时候，在屏幕最下面一行留一句说明（2026-11-27 帮手五十五）：
/// 这时读按键的线程不读终端，人按什么都没反应，要让人看得出为什么、怎么办。后台组照常能往终端写字；终端设了 `tostop` 的写了会
/// 被停住，不写。写不进去的不管。拿回来以后整屏重画，这一行跟着没。
pub fn cannot_take_back() {
    if !terminal::may_write() {
        return;
    }
    let rows = terminal::size().map_or(24, |(_, rows)| rows);
    let line = format!(
        "\x1b7\x1b[{rows};1H\x1b[2K\x1b[7m litemiyu: a command took over this terminal and it could not be taken back \
         (no shell to run the helper); keys work again once the command ends. To quit: close the window or send SIGTERM. \x1b[0m\x1b8"
    );
    if execute(&mut io::stdout(), &[&line]).is_err() {}
}

/// 主线程退出时写还原终端的转义最多等多久（[`leave_now`]）：终端那头卡住时多等一会儿，又给收尾（总期限 1 秒，
/// `term/signals.rs` 的 `QUIT_BY`）留一半。终端窗口关了的写不进去是当场出错，不等。
const LEAVE_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// 看门的线程 `_exit` 以前补写还原终端的转义最多等多久（[`leave_last`]）：进程最晚在总期限加余量再加这么久退出。
const LAST_WAIT: std::time::Duration = std::time::Duration::from_millis(300);

/// 退出时开始还原终端了（[`leave_now`]）。
static LEFT: AtomicBool = AtomicBool::new(false);

/// 退出时还原终端的转义写完了（[`leave_now`] 做完了那一步）。
static LEFT_DONE: AtomicBool = AtomicBool::new(false);

/// 退出时 termios 改回去了（[`leave_now`] 做完了那一步）。
static RESET_DONE: AtomicBool = AtomicBool::new(false);

/// 还原终端要写的转义（[`leave_now`]、[`leave_last`]）：写进内存里的一份，不会出错。
fn leaving_bytes() -> Vec<u8> {
    let mut bytes: Vec<u8> = Vec::with_capacity(128);
    // 同步输出先收尾（LM-45）：一帧写到一半就退出的（终端卡住、看门的线程到点退），终端还在攒着等这一帧的结尾，后面的还原和
    // shell 的字都不画。
    bytes.extend_from_slice(b"\x1b[?2026l");
    drop(crate::pointer::reset(&mut bytes));
    drop(crate::pixel_mouse::PixelMouse::default().reset(&mut bytes));
    if embedded() {
        return bytes;
    }
    drop(pop_keyboard(&mut bytes));
    for command in [
        DISABLE_FOCUS_CHANGE,
        DISABLE_MOUSE_CAPTURE,
        DISABLE_BRACKETED_PASTE,
        LEAVE_ALTERNATE_SCREEN,
        SHOW_CURSOR,
    ] {
        bytes.extend_from_slice(command.as_bytes());
    }
    bytes
}

/// 看门的线程 `_exit` 以前做的最后一件事（`run.rs` 装信号时交给 `term/signals.rs`）：主线程还没写完还原终端的转义的，写一遍
/// （写不进去就算了，重复了也没坏处）；termios 不管主线程走到了哪里都改回去（[`terminal::reset_now`]，不加锁）。2026-11-27 内存紧
/// 时量到过：主线程开始还原了、卡在缺页上，看门的线程原来看到「开始了」就不做，退出以后回显还关着。
///
/// 主线程做完了的那一步不再做：内存紧的时候看门的线程每多碰一页代码都可能要等。
pub fn leave_last() {
    if !LEFT_DONE.load(Ordering::SeqCst) {
        terminal::write_within(&leaving_bytes(), LAST_WAIT);
    }
    if !RESET_DONE.load(Ordering::SeqCst) && !embedded() {
        terminal::reset_now();
    }
}

/// 退出的第一件事（2026-11-27 帮手四十七：收到信号、按键退出、终端那头断了都先做它，再收尾）：离开备用屏、光标显示出来、关掉
/// 鼠标、粘贴括起来、像素坐标、kitty 键盘协议、指针变的手，回显和行缓冲开回来。主线程只做一次；看门的线程到点另做一遍没做完的
/// （[`leave_last`]）。
///
/// 写转义的那一下不许卡住退出：终端窗口关了（`SIGHUP`）、那头不读了，写不进去就算了（[`terminal::write_within`]，最多等 [`LEAVE_WAIT`]）；改 termios
/// 是当场生效的那一种，不等输出写完。出了错也没处可报（正在退出），不报。
pub fn leave_now() {
    if LEFT.swap(true, Ordering::SeqCst) {
        return;
    }
    // 标准输出的缓冲里排着没写出去的先写出去（LM-45）：还原终端的那几句要是最后写到终端的。原来抓着滚动条时那句「开像素坐标」
    // 留在缓冲里，进程退出时标准库才冲出去，排在还原之后。缓冲是空的（平常）时不做系统调用；写不进的最多等同样的
    // 100 毫秒。
    crate::term::out::flush_soon(std::time::Duration::from_millis(100));
    // 终端卡住（那头停着不读、流控停着）的最多等 [`LEAVE_WAIT`]（LM-46）：原来只等 100 毫秒，没写完就放弃，备用屏、鼠标上报都
    // 留着。没写完的不算做完，看门的线程到点再写一遍（写到一半的转义被下一句的 ESC 打断，终端照新的一句认）。
    if terminal::write_within(&leaving_bytes(), LEAVE_WAIT) {
        LEFT_DONE.store(true, Ordering::SeqCst);
    }
    if embedded() || terminal::disable_raw_mode().is_ok() {
        RESET_DONE.store(true, Ordering::SeqCst);
    }
}

/// 把终端还回原样。还不回去也没处可报（正在退出），照做能做的。
fn restore() {
    if embedded() {
        drop(io::stdout().write_all(&leaving_bytes()));
        drop(io::stdout().flush());
        return;
    }
    let mut out = io::stdout();
    // 鼠标指针变过手的，还原成终端默认的样子。
    if let Err(error) = crate::pointer::reset(&mut out) {
        eprintln!("litemiyu: pointer not restored: {error}");
    }
    // 拖滚动条时开的像素坐标关掉（Miyu 终端 `main.rs` 的 `leave`）。
    if let Err(error) = crate::pixel_mouse::PixelMouse::default().reset(&mut out) {
        eprintln!("litemiyu: pixel mouse not left: {error}");
    }
    if let Err(error) = pop_keyboard(&mut out) {
        eprintln!("litemiyu: keyboard protocol not left: {error}");
    }
    if let Err(error) = execute(
        &mut out,
        &[
            DISABLE_FOCUS_CHANGE,
            DISABLE_MOUSE_CAPTURE,
            DISABLE_BRACKETED_PASTE,
            LEAVE_ALTERNATE_SCREEN,
            SHOW_CURSOR,
        ],
    ) {
        // 备用屏没退出来，这一行人多半看不到，但错误不吞。
        eprintln!("litemiyu: terminal not restored: {error}");
    }
    if let Err(error) = terminal::disable_raw_mode() {
        eprintln!("litemiyu: raw mode not left: {error}");
    }
    if let Err(error) = out.flush() {
        eprintln!("litemiyu: terminal not flushed: {error}");
    }
}
