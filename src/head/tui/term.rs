//! 终端：原始模式、备用屏、括号粘贴、鼠标报告，和把读到的字节解成按键。属于 head 层。

use crate::base::split::lean;
use super::{opt, theme, tx};
use crate::base::ev::{self, Loop};
use crate::base::opt::{load, store};
use crate::base::split::{apart, boot};
#[cfg(not(target_os = "macos"))]
use crate::base::split::section;
use super::crash;
use crate::base::{fmt, fsx, sys};
use core::sync::atomic::{AtomicBool, AtomicU32};
use core::sync::atomic::Ordering::Relaxed;

pub use crate::base::keys::{ALT, CTRL, SHIFT};

#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    Back,
    Del,
    Esc,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PgUp,
    PgDn,
}

impl Key {
    /// 配置里存成哪个数（见 `base/keys.rs`）；配不了的字是 0。
    pub const fn code(self) -> u8 {
        match self {
            Key::Char(c @ '!'..='~') => c as u8,
            Key::Char(_) => 0,
            Key::Enter => 1,
            Key::Tab => 2,
            Key::Back => 3,
            Key::Del => 4,
            Key::Esc => 5,
            Key::Up => 6,
            Key::Down => 7,
            Key::Left => 8,
            Key::Right => 9,
            Key::Home => 10,
            Key::End => 11,
            Key::PgUp => 12,
            Key::PgDn => 13,
        }
    }
}

/// 左键按下、按着移动、松开，和没有按着键的移动。
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum Act {
    Press,
    Drag,
    Release,
    Move,
}

#[cfg_attr(test, derive(Debug, PartialEq))]
pub enum Input {
    Key(Key, u8),
    /// 粘贴的原文（不合法的 UTF-8 换成替换字）。洗字、回车换行在输入框里做。
    Paste(String),
    /// 粘贴的内容超过 `tui.paste_max_mb`，没收。
    PasteTooBig,
    /// 鼠标在哪一格做了什么：列、行（都从 0 数）。
    Mouse(Act, u16, u16),
    /// 滚轮：负的往上。
    Wheel(i8),
    /// 窗口有了焦点、没了焦点。
    Focus(bool),
}

/// 进界面时写的：备用屏、关掉自动换行（各家终端对一个字占几列的看法不一样，多出来的只挤在那一行的右端，不冲掉下一行）、括号粘贴、
/// 鼠标报告（按下松开、按着移动、没按着的移动，终端认哪几种就用哪几种）、窗口有没有焦点、kitty 键盘协议的「消除歧义」（开没开成见 [`ask`]），
/// 和 xterm 的 modifyOtherKeys：不认 kitty 协议的 xterm、开了 `extended-keys` 的 tmux 靠它才分得出 Shift+Enter。先写 kitty 的：两样都认的用它。
const ENTER: &[u8] = b"\x1b[?1049h\x1b[?7l\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h\x1b[?1004h\x1b[?2004h\x1b[>1u\x1b[>4;1m";
const LEAVE: &[u8] = b"\x1b[?1004l\x1b[?1016l\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?1000l\x1b]22;default\x07\x1b[>4m\x1b[<u\x1b[?2004l\x1b[0m\x1b[?25h\x1b[?7h\x1b[?1049l";
/// 接在 shell 的提示符下面画的（见 [`Term::below`]）不换屏、不要鼠标，也不关自动换行（画出去的留在那里给人看、给人复制，不能少字），只写其中
/// 一截：[`ENTER`] 从哪起，[`LEAVE`] 从哪起、到哪。依次是全屏的、接在提示符下面的、那时不读键盘的。
const SPAN: [[u8; 3]; 3] = [[0, 0, 101], [53, 61, 88], [73, 78, 88]];
/// 不读键盘的那一种。
const MUTE: usize = 2;
/// 现在是哪一种。
static HOW: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// 问终端的：认不认得 OSC 7501（见 `app/tell.rs`，[`STATE`] 个字节）；kitty 键盘协议现在开着哪些标记（先开后问，答的 `CSI ? 标记 u` 是开没开成），
/// 它自己的 1 到 6 号颜色（[`PALETTE`] 那几个字节）、字色、底色；最后问它是哪一种终端，差不多每一种都答，答到这一句就是一轮答完了。
const ASK: &str = apart!(
    "boot.again",
    "\x1b]7501;?\x1b\\\x1b[?u\x1b]4;1;?\x1b\\\x1b]4;2;?\x1b\\\x1b]4;3;?\x1b\\\x1b]4;4;?\x1b\\\x1b]4;5;?\x1b\\\x1b]4;6;?\x1b\\\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b[c"
);
const STATE: usize = 10;
const PALETTE: core::ops::Range<usize> = STATE + 4..STATE + 4 + 6 * 9;
/// AI 的状态已经走别的路报了：不问终端认不认得，也就不会再报一遍。
static ELSEWHERE: AtomicU32 = AtomicU32::new(0);
/// 问了、终端还没有答完的有几轮；最近一次是什么时候问的（毫秒，只留低 32 位）。
static OWED: AtomicU32 = AtomicU32::new(0);
static ASKED: AtomicU32 = AtomicU32::new(0);
/// 终端认得 OSC 7501 的哪几种状态，一种一位：空闲、工作中、做完了、出错了；不认得这个协议的是 0。[`FRESH`] 是这一轮里答过了。
static KNOWS: AtomicU32 = AtomicU32::new(0);
const FRESH: u32 = 1 << 4;
/// 撤掉报过的状态。
pub const CLEAR: &[u8] = b"\x1b]7501;state=clear\x1b\\";

/// 问终端一遍，见 [`ASK`]；回答由 [`Decoder`] 认出来，交给 `theme.rs`。
#[boot]
pub fn ask() {
    store(&OWED, load(&OWED) + 1);
    store(&ASKED, fmt::mono_ms() as u32);
    theme::listen();
    let (whole, ask) = (theme::mux(&theme::var).1, ASK.as_bytes());
    write_all(&ask[load(&ELSEWHERE) as usize..if whole { ask.len() } else { PALETTE.start }]);
    if !whole {
        write_all(&ask[PALETTE.end..]);
    }
}

/// 问了，终端还没有答完的有几轮。
#[boot]
pub fn owed() -> u32 {
    load(&OWED)
}

/// 见 [`ELSEWHERE`]；在头一次问以前叫。
#[cold]
pub fn told_elsewhere() {
    store(&ELSEWHERE, STATE as u32);
}

/// 见 [`KNOWS`]。
pub fn knows() -> u32 {
    load(&KNOWS)
}

/// OSC 7501 的回答里，`?` 后面的一段写着认得哪几种；没有写的就是五种都认得（规范「Feature detection」）。等人的那一种我们不报，不记。
#[cold]
#[inline(never)]
fn states(said: &[u8]) -> u32 {
    let Some(list) = said.split(#[cold] |b| *b == b':').find_map(#[cold] |p| p.strip_prefix(b"states=")) else { return 0b1111 };
    list.split(#[cold] |b| *b == b',').fold(0, #[cold] |all, s| {
        all | match s {
            b"idle" => 1,
            b"working" => 2,
            b"done" => 4,
            b"error" => 8,
            _ => 0,
        }
    })
}

/// 终端可能换了配色：再问一遍。答完以后 `App::recolour` 会放掉起来时的那一段。上一轮还没有答完的不问；问了 `tui.color_recheck_s` 还没有答完的，当它不会答了。交回现在的时刻。
#[boot]
pub fn ask_again() -> u64 {
    let now = fmt::mono_ms();
    let since = (now as u32).wrapping_sub(load(&ASKED));
    // 测试里不写终端。
    if !cfg!(test) && (load(&OWED) == 0 || since >= opt::COLOR_RECHECK_S.get() * 1000) {
        ask();
    }
    now
}

/// 终端还给 shell 以前，把还没有答完的读完：没有人读的话，会当成人打的字。从问出去的那一刻起至多等 `tui.color_wait_ms`，答完了马上走。
#[lean]
fn hear_out() {
    let (from, owed, mut got, mut buf) = (load(&ASKED), load(&OWED), Vec::new(), [0u8; 512]);
    while closed(&got) < owed as usize {
        let left = opt::COLOR_WAIT_MS.get().saturating_sub((fmt::mono_ms() as u32).wrapping_sub(from));
        // 被信号打断的接着等。
        match if left == 0 { 0 } else { sys::ready(sys::STDIN, false, left as i32) } {
            0 => break,
            1.. => {}
            _ => continue,
        }
        let n = sys::read(sys::STDIN, &mut buf);
        if n <= 0 {
            break;
        }
        got.extend_from_slice(&buf[..n as usize]);
    }
    // 没有等到的还欠着：回到界面以后才到的，照样认得。
    store(&OWED, owed.saturating_sub(closed(&got) as u32));
}

/// OSC 7501 的回答的开头。
const STATUS: &[u8] = b"7501;?";

/// 里面有几句最后那一句的回答：`CSI ? 62 ; 22 c`。
#[cold]
fn closed(got: &[u8]) -> usize {
    let end = #[cold] |at: usize| got[at + 3..].iter().find(#[cold] |c| !matches!(c, b'0'..=b'9' | b';'));
    (0..got.len()).filter(#[cold] |&at| got[at..].starts_with(b"\x1b[?") && end(at) == Some(&b'c')).count()
}

/// `rest` 从 `ESC ]`（或 `ESC P`、`ESC _` 这些）起：终端说的一段话，是颜色的记下来，交回它有几个字节。人打不出收尾来，所以收了尾的不管问没问过、
/// 是不是问的那几种，都不当成打的字。问过、还没有收全的是 `None`；收了一半就来了别的，交回断掉的那一半；都不像的是 0，那是人按的 Alt+]。
#[boot]
#[inline(never)]
fn told(rest: &[u8]) -> Option<usize> {
    let all = &rest[2..];
    let n = all.iter().position(|c| !(b' '..=b'~').contains(c)).unwrap_or(all.len());
    let end = match all[n..] {
        [7, ..] => 1,
        [0x1b, b'\\', ..] => 2,
        _ if rest[1] != b']' || load(&OWED) == 0 => return Some(0),
        // OSC 7501 的回答列着几种状态，比颜色的长。
        _ if n < 512 && matches!(all[n..], [] | [0x1b]) && (all.starts_with(STATUS) || STATUS.starts_with(all)) && n > 0 => return None,
        _ if all.starts_with(&STATUS[..4]) => return Some(2 + n),
        // 头上有几个字节像颜色的回答。问的几种都是 1、4 打头，一句至多三十来个字节。
        _ => {
            let like = all.iter().position(|c| !(c.is_ascii_hexdigit() || b";:/#rg".contains(c))).unwrap_or(all.len());
            return match all[..like] {
                [] | [b'1' | b'4'] | [b'1', _] | [b'1', _, b';', ..] | [b'4', b';', ..] if like < 64 && matches!(all[like..], [] | [0x1b]) => None,
                [b'1', _, b';', ..] | [b'4', b';', ..] => Some(2 + like),
                _ => Some(0),
            };
        }
    };
    if rest[1] == b']' {
        match all[..n].strip_prefix(STATUS) {
            Some(said) => store(&KNOWS, FRESH | states(said)),
            None => theme::hear(&all[..n]),
        }
    }
    Some(2 + n + end)
}

/// 一轮答完了。
#[boot]
#[inline(never)]
fn over() {
    store(&OWED, load(&OWED).saturating_sub(1));
    // 这一轮里没有答的，是换了一个不认得的终端（重新接上的 `ssh`、套着的终端）。
    let knows = load(&KNOWS);
    if knows > 0 {
        store(&KNOWS, if knows & FRESH > 0 { knows ^ FRESH } else { 0 });
    }
    theme::heard();
}

/// 退出时写的。
fn bye(how: usize) -> &'static [u8] {
    let [_, from, to] = SPAN[how];
    &LEAVE[from as usize..to as usize]
}

/// 全部写给终端；它不读就等着，收到了要停下的信号才不一直等（见 [`last_words`]）。平常一次写完，不另外问写不写得下。
pub fn write_all(mut bytes: &[u8]) {
    while !bytes.is_empty() {
        if ev::stopping() != 0 {
            return last_words(bytes);
        }
        // SAFETY: bytes 是合法的切片。
        let n = unsafe { libc::write(1, bytes.as_ptr().cast(), bytes.len()) };
        if n <= 0 {
            if n < 0 && matches!(fsx::errno(), libc::EINTR | libc::EAGAIN) {
                continue;
            }
            return;
        }
        bytes = &bytes[n as usize..];
    }
}

/// 要停下的时候，终端等了一秒还是不读：以后什么都不写给它了。
static DEAF: AtomicBool = AtomicBool::new(false);

/// 要停下的时候写给终端的。没有第二个信号来叫醒它了，不能停在 `write` 里：写得下才写。写得下的伪终端至少放得下 256 个字节。
/// 已经还给 shell 的（停着的时候 `kill %1`）不写：同一批里还没有办完的键、定时器也会走到这里。
#[lean]
fn last_words(bytes: &[u8]) {
    if !ON.load(Relaxed) && behind() {
        return;
    }
    if !DEAF.load(Relaxed) && !bytes.chunks(256).all(|part| sys::write_all(sys::STDOUT, part) == 0) {
        DEAF.store(true, Relaxed);
    }
}

/// 往剪贴板（OSC 52）写的字，一截一截交来，同样的要交两遍：头一遍只数有多长（写给终端的收不回来，太长的一个字节都不能写），
/// [`Clip::begin`] 以后的一遍边编边写，手里至多几 kB。
///
/// macOS 自带的「终端」不认 OSC 52：不是经 SSH 连过来的，另交一份给 `pbcopy`。先写进没有名字的文件，它自己去读，界面不等它。
#[derive(Default)]
pub struct Clip {
    /// 至多几个字节；数到了几个字节、几个字。
    pub most: usize,
    pub bytes: usize,
    pub chars: usize,
    pub send: bool,
    raw: Vec<u8>,
    enc: Vec<u8>,
    #[cfg(target_os = "macos")]
    file: Option<std::fs::File>,
    /// 头一遍数过的字。
    #[cfg(test)]
    pub said: String,
}

impl Clip {
    pub fn new(most: usize) -> Clip {
        Clip { most, ..Clip::default() }
    }

    /// 交一截，交回还要不要接着交。
    #[cold]
    #[inline(never)]
    pub fn put(&mut self, s: &str) -> bool {
        const PART: usize = 3072;
        if !self.send {
            (self.bytes, self.chars) = (self.bytes + s.len(), self.chars + s.chars().count());
            #[cfg(test)]
            self.said.push_str(s);
            return self.bytes <= self.most;
        }
        for part in s.as_bytes().chunks(PART) {
            self.raw.extend_from_slice(part);
            if self.raw.len() >= PART {
                // 三个字节编成四个：剩下的零头留给下一截。
                self.write(self.raw.len() / 3 * 3);
            }
        }
        true
    }

    #[cold]
    pub fn begin(&mut self) {
        self.send = true;
        #[cfg(target_os = "macos")]
        if std::env::var_os("SSH_TTY").is_none() {
            self.file = fsx::nameless(std::path::Path::new("")).ok();
        }
        self.enc.extend_from_slice(b"\x1b]52;c;");
    }

    #[cold]
    pub fn end(mut self) {
        self.write(self.raw.len());
        self.enc.push(7);
        self.write(0);
        #[cfg(target_os = "macos")]
        self.hand_over();
    }

    /// 写好的那一份交给系统的剪贴板。
    #[cfg(target_os = "macos")]
    #[cold]
    fn hand_over(&mut self) {
        if let Some(mut f) = self.file.take()
            && std::io::Seek::rewind(&mut f).is_ok()
        {
            // 测试里不碰真的剪贴板，留着看。
            #[cfg(test)]
            FILE.set(Some(f));
            #[cfg(not(test))]
            let at = std::os::fd::AsRawFd::as_raw_fd(&f);
            #[cfg(not(test))]
            if let Ok(run) = sys::spawn(sys::SH, &[c"-c", PBCOPY], &|n| n == b"PATH" || n == b"HOME", &[], Some((c"/", [0, at, at]))) {
                run.loose(false);
            }
        }
    }

    #[cold]
    fn write(&mut self, n: usize) {
        // 写不下的（磁盘满了），剪贴板里原来的留着，不换成半截。
        #[cfg(target_os = "macos")]
        self.file.take_if(|f| std::io::Write::write_all(f, &self.raw[..n]).is_err());
        fmt::base64(&self.raw[..n], &mut self.enc);
        self.raw.drain(..n);
        // 测试里不写终端，攒着看。
        #[cfg(not(test))]
        write_all(&self.enc);
        #[cfg(test)]
        CLIP.with_borrow_mut(|c| c.extend_from_slice(&self.enc));
        self.enc.clear();
    }
}

/// 要复制的在标准输出上，见 [`sys::spawn`]。它照语言环境认字的编码，没有设的会认错。
#[cfg(target_os = "macos")]
const PBCOPY: &core::ffi::CStr = c"LC_ALL=en_US.UTF-8 pbcopy <&1 >/dev/null 2>&1";

#[cfg(all(test, target_os = "macos"))]
thread_local!(static FILE: std::cell::Cell<Option<std::fs::File>> = const { std::cell::Cell::new(None) });

#[cfg(test)]
thread_local!(pub static CLIP: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) });

/// 信号在事件循环里的 token。
pub const WINCH: u32 = ev::SIGNAL | libc::SIGWINCH as u32;
pub const CHLD: u32 = ev::SIGNAL | libc::SIGCHLD as u32;
pub const CONT: u32 = ev::SIGNAL | libc::SIGCONT as u32;
pub const INT: u32 = ev::SIGNAL | libc::SIGINT as u32;
pub const QUIT: u32 = ev::SIGNAL | libc::SIGQUIT as u32;

/// 要程序退出的信号。
pub fn is_quit(token: u32) -> bool {
    [libc::SIGINT, libc::SIGTERM, libc::SIGHUP].iter().any(|&s| token == ev::SIGNAL | s as u32)
}

/// 界面要接的信号都变成循环里的事件。
pub fn signals(lp: &mut Loop) -> bool {
    #[cfg(any(target_os = "macos", target_os = "android"))]
    crate::head::heap::mind(lp);
    lp.signals(&[libc::SIGCHLD, libc::SIGWINCH, libc::SIGCONT, libc::SIGINT, libc::SIGTERM, libc::SIGHUP])
}

/// 标准输入输出是不是都接着终端。
pub fn is_tty() -> bool {
    sys::tty(sys::STDIN) && sys::tty(sys::STDOUT)
}

/// 终端在别的进程组手里：自己在后台。没有控制终端的问不出来，也没有别人和它抢，不算。
#[cold]
fn behind() -> bool {
    // SAFETY: 只问，不改。
    let front = unsafe { libc::tcgetpgrp(0) };
    front > 0 && front != unsafe { libc::getpgrp() }
}

/// 用哪个外部编辑器（照旧版）。
#[lean]
pub fn editor() -> std::ffi::OsString {
    ["VISUAL", "EDITOR"].iter().filter_map(std::env::var_os).find(#[cold] |v| !v.as_encoded_bytes().trim_ascii().is_empty()).unwrap_or("vi".into())
}

/// 等到终端回到自己手里；`stop` 是先停下自己这一组。还在 shell 手里的（`bg`），停着等 `fg`：碰了也会被系统停住。那时收到了要停下的信号
///（`kill %1`）的交回 false：没有拿回来，马上退出，不要再碰它。
#[cold]
fn front(stop: bool) -> bool {
    // 这里等来的 SIGCONT 不是被别人停住的，不变成 [`CONT`]。
    // SAFETY: 换回去的是原来那一个；信号发给自己这一组。没有 shell 管着的时候 SIGTSTP 停不下，会空转；SIGSTOP 停得下。
    unsafe {
        let on_cont = libc::signal(libc::SIGCONT, libc::SIG_DFL);
        if stop {
            libc::kill(0, libc::SIGTSTP);
        }
        while behind() && ev::stopping() == 0 {
            libc::kill(0, libc::SIGSTOP);
        }
        libc::signal(libc::SIGCONT, on_cont);
    }
    !behind()
}

/// 退出以后写在终端上的字有没有人看：终端关掉了的、一直不读的没有；在 shell 手里的（停着时 `kill %1`）不往它上面写。
#[cold]
pub fn seen() -> bool {
    ev::stopping() != libc::SIGHUP && !DEAF.load(Relaxed) && !behind()
}

/// 终端交给子进程（`on` 是假）以前、拿回来以后：停止、接着等键盘。交出去以后有三种信号是给子进程的，却发给整个进程组，这里接住，不照着做：
/// 人按 Ctrl+\ 的 SIGQUIT（[`Term::enter`] 换回来）；它在后台碰了终端的 SIGTTOU、SIGTTIN，照平常的处置自己也停住，就没有人收它了。
#[lean]
pub fn watch(lp: &mut Loop, token: u32, on: bool) {
    if !on {
        lp.signals(&[libc::SIGQUIT, libc::SIGTTOU, libc::SIGTTIN]);
    } else {
        // SAFETY: 只改信号的处置。
        unsafe {
            libc::signal(libc::SIGTTOU, libc::SIG_DFL);
            libc::signal(libc::SIGTTIN, libc::SIG_DFL);
        }
    }
    lp.set(0, token, if on { ev::READ } else { 0 });
}

/// 终端没了：当成收到了 SIGHUP，照平常关掉窗口那样退出。没有控制终端的（`setsid mi`），系统不会发它，读到的一直是空的。
#[lean]
fn hang_up() {
    // SAFETY: 给自己发信号，处理函数是 [`signals`] 装的。
    unsafe { libc::raise(libc::SIGHUP) };
}

/// 读一次键盘（循环说可读了才调，不会卡住）；交回读到几个字节。
pub fn read(buf: &mut [u8]) -> usize {
    // 被别人停住、shell 里又 `kill %1` 的：在后台读终端，系统会再停住它一次，退不出。
    if ev::stopping() != 0 && behind() {
        return 0;
    }
    let n = sys::read(0, buf);
    if n == 0 || n < 0 && !matches!(fsx::errno(), libc::EINTR | libc::EAGAIN) {
        hang_up();
    }
    let n = n.max(0) as usize;
    // 进界面以前打的，回车已经由终端换成了 `\n`，和 Ctrl+J、粘贴里的换行分不开：只有一行普通的字、末尾跟着它的才当回车，别的留在框里。
    // 终端那时最多存 4095 个字节，满了的也留着：一行再长的已经丢了；几行的，剩下的现在才进来，回车是真的 `\r`，也当换行，直到人按了一个键。
    let early = EARLY.load(Relaxed);
    if early >= 4095 && n > 1 && buf[0] != 0x1b {
        buf[..n].iter_mut().filter(|b| **b == b'\r').for_each(|b| *b = b'\n');
        return n;
    }
    EARLY.store(0, Relaxed);
    if let Some([line @ .., b @ b'\n']) = buf[..n].get_mut(..early) && !line.iter().any(u8::is_ascii_control) {
        *b = b'\r';
    }
    n
}

/// 头一次进界面以前就打进来的有多少字节，读走以后是 0（满了的见 [`read`]）；还没进过界面是 `usize::MAX`。
static EARLY: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(usize::MAX);

/// 进界面以前的终端设置，和现在是不是在界面里。放在静态区：崩溃时的信号处理函数也要用（见 [`crashed`]）。
static mut SAVED: core::mem::MaybeUninit<libc::termios> = core::mem::MaybeUninit::uninit();
static ON: AtomicBool = AtomicBool::new(false);

/// 崩溃时把终端还回去：只做 write 和 tcsetattr（都能在信号处理函数里调）。
#[cold]
fn restore() {
    if ON.swap(false, Relaxed) {
        // SAFETY: 写的是合法的切片；SAVED 在进界面以前写好了。
        unsafe {
            let leave = bye(HOW.load(Relaxed));
            libc::write(1, leave.as_ptr().cast(), leave.len());
            if KNOWS.load(Relaxed) > 0 {
                libc::write(1, CLEAR.as_ptr().cast(), CLEAR.len());
            }
            libc::tcsetattr(0, libc::TCSANOW, (&raw const SAVED).cast());
        }
    }
}

/// 崩溃了，或者别人发来了 SIGQUIT（不算崩溃，不记）：还回终端，记一段，照默认的动作结束。
#[cold]
extern "C" fn crashed(sig: libc::c_int, info: *const libc::siginfo_t, ctx: *const libc::c_void) {
    restore();
    if sig != libc::SIGQUIT {
        // SAFETY: 后三个参数是系统交来的，原样交过去。
        unsafe { crash::record(apart!("cold", crate::NAME), tx::CRASHED.get(), !NO_FILE.load(Relaxed), panicked(), sig, info, ctx) };
    }
    // 处理函数装的时候带着 SA_RESETHAND，已经换回默认：再发一次，返回以后照默认的动作结束（退出状态还是这个信号）。
    // macOS 上 SIGILL、SIGTRAP 不换（xnu `bsd/kern/kern_sig.c` 的 `postsig_locked`），要自己换，不然一直回到这里，退不出，记录一遍一遍地写。
    // SAFETY: 换回默认的动作，给自己发信号。
    unsafe {
        #[cfg(target_os = "macos")]
        libc::signal(sig, libc::SIG_DFL);
        libc::raise(sig)
    };
}

/// 不许写盘（应急模式）：崩溃的记录写在终端上。
pub static NO_FILE: AtomicBool = AtomicBool::new(false);

/// 平常的发布版 panic 时在哪个文件的哪一行，前面有一个空格。
#[cfg(not(panic = "immediate-abort"))]
static PLACE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

#[cfg(not(panic = "immediate-abort"))]
fn panicked() -> &'static str {
    PLACE.get().map_or("", |s| s)
}

/// 最小构建里没有 panic 钩子。
#[cfg(panic = "immediate-abort")]
const fn panicked() -> &'static str {
    ""
}

/// 先还回终端，panic 说的话才看得到；在哪一行记下来，给崩溃的记录。说的话不记：切字符串切错了的，里面有那段字。
#[cfg(not(panic = "immediate-abort"))]
fn on_panic() {
    static SET: std::sync::Once = std::sync::Once::new();
    SET.call_once(|| {
        let old = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore();
            let _ = PLACE.set(info.location().map_or(String::new(), |at| [" ", &at.to_string()].concat()));
            old(info);
        }));
    });
}

/// 从这时起，[`sys::CRASHES`] 的前 `n` 种都走 [`crashed`]。
#[boot]
pub fn catch(n: usize) {
    #[cfg_attr(not(target_os = "macos"), section(".bss.spare"))]
    static mut SPARE: core::mem::MaybeUninit<[u8; sys::SPARE]> = core::mem::MaybeUninit::uninit();
    sys::spare((&raw mut SPARE).cast());
    // SAFETY: sa 全零以后填上处理函数。
    unsafe {
        let mut sa: libc::sigaction = core::mem::zeroed();
        sa.sa_sigaction = crashed as extern "C" fn(libc::c_int, *const libc::siginfo_t, *const libc::c_void) as libc::sighandler_t;
        sa.sa_flags = libc::SA_RESETHAND | libc::SA_ONSTACK | libc::SA_SIGINFO;
        for &sig in &sys::CRASHES[..n] {
            libc::sigaction(sig, &sa, core::ptr::null_mut());
        }
    }
    #[cfg(not(panic = "immediate-abort"))]
    on_panic();
}

/// 里面记的是鼠标指针现在是不是手形，和照像素报的鼠标。
pub struct Term(bool, pub Pixels);

/// [`Pixels::at`] 里一格的高分成这么多份。
pub const CELL: i32 = 256;

/// 按着滚动条的时候让终端照像素报鼠标（DEC 1016，照旧版的 `pixel_mouse.rs`），拖起来不一格一跳。不认它的终端照旧照格子报。
#[derive(Default)]
pub struct Pixels {
    /// 开着的话，一格几个像素宽、几个像素高；没开是 0。
    pub cell: (u16, u16),
    /// 开了以后收到过超出屏幕的位置：这个终端认，以后报的都是像素。
    seen: bool,
}

impl Pixels {
    /// 报的 `at` 在 `w` 列 `h` 行的屏幕上是哪一格，和从屏幕顶上往下多少（一格是 [`CELL`]；照格子报的算那一格当中）。
    #[cold]
    pub fn at(&mut self, at: (u16, u16), (w, h): (u16, u16)) -> ((u16, u16), i32) {
        let (cw, ch) = self.cell;
        if ch == 0 || !self.seen && at.0 < w && at.1 < h {
            return (at, at.1 as i32 * CELL + CELL / 2);
        }
        self.seen = true;
        (((at.0 / cw).min(w - 1), (at.1 / ch).min(h - 1)), at.1 as i32 * CELL / ch as i32)
    }
}

impl Term {
    /// 测试里的：不进界面就什么都不碰。
    #[cfg(test)]
    pub fn none() -> Term {
        Term(false, Pixels::default())
    }

    /// 标准输入不是终端时是 `None`。
    pub fn open() -> Option<Term> {
        // SAFETY: SAVED 是合法的出参，只在这里写，这时还没有处理函数会读它（见 `enter`）。
        if unsafe { libc::tcgetattr(0, (&raw mut SAVED).cast()) } != 0 {
            return None;
        }
        Some(Term(false, Pixels::default()))
    }

    /// 接在 shell 的提示符下面画，`keys` 是读不读键盘。
    #[cold]
    pub fn below(&mut self, keys: bool) {
        HOW.store(if keys { 1 } else { MUTE }, Relaxed);
        // 每一趟都是头一次进来，见 [`read`]。
        EARLY.store(usize::MAX, Relaxed);
    }

    /// 丢掉已经敲了、还没读的。
    #[cold]
    pub fn forget_keys(&self) {
        // SAFETY: 只丢终端里还没读的字节。
        unsafe { libc::tcflush(0, libc::TCIFLUSH) };
    }

    #[boot]
    pub fn enter(&mut self) {
        if ON.swap(true, core::sync::atomic::Ordering::Relaxed) {
            return;
        }
        // SAFETY: SAVED 在 open 里写好了。
        let mut raw = unsafe { (&raw const SAVED).cast::<libc::termios>().read() };
        let how = HOW.load(Relaxed);
        raw.c_lflag &= !libc::ECHO;
        // 不读键盘的只是不让提前敲的字显示出来：它们留在终端里，shell 下一次读命令行时照样收到。
        if how != MUTE {
            raw.c_lflag &= !(libc::ICANON | libc::ISIG | libc::IEXTEN);
            raw.c_iflag &= !(libc::IXON | libc::ICRNL | libc::BRKINT | libc::INPCK | libc::ISTRIP);
            raw.c_oflag &= !libc::OPOST;
            raw.c_cc[libc::VMIN] = 1;
            raw.c_cc[libc::VTIME] = 0;
        }
        // SAFETY: raw 是从 tcgetattr 得来的合法设置。不清掉已经打进来的字：人可能没等界面出来就开始打了。
        unsafe { libc::tcsetattr(0, libc::TCSANOW, &raw) };
        // 每次进来都装：借出去的时候 SIGQUIT 换成了别的（见 `watch`）。
        catch(sys::CRASHES.len());
        // 只有头一次：`fg` 回来、配置器退出的时候，框里可能有写了一半的草稿，多按的回车不能把它发出去。
        if EARLY.load(Relaxed) == usize::MAX {
            EARLY.store(sys::readable(0), Relaxed);
        }
        write_all(&ENTER[SPAN[how][0] as usize..]);
        // 接在提示符下面画的不问：那时屏幕只归它一小会儿，颜色用全屏的界面记下的。
        if how == 0 {
            ask();
        }
    }

    /// 结束借着终端的那个（`ticks` 见 [`sys::Child::end`]；已经没了的是 `None`）。终端可能还是它改过的样子：记成还在界面里，[`Term::leave`] 就照原样还一遍。
    /// 停着的时候被结束的，终端已经还给 shell 了，不碰。
    pub fn take_back(&mut self, child: Option<sys::Child>, ticks: u32) {
        if let Some(child) = child {
            child.end(ticks);
        }
        ON.store(!behind(), Relaxed);
    }

    /// 把终端还回去（退出、挂起、交给子进程之前）；可以重复调。先还再落标记：中间来了崩溃的信号，处理函数还能看到
    /// 还在界面里、照样还一遍（多还一遍没有坏处）。
    #[cfg_attr(target_os = "android", lean)] // 平常走不到，那里平常的一段快满了
    pub fn leave(&mut self) {
        if ON.load(core::sync::atomic::Ordering::Relaxed) {
            let how = HOW.load(Relaxed);
            write_all(bye(how));
            // 照像素报鼠标的也关了（在 [`LEAVE`] 里）：kitty 里它和照格子报的是同一个开关，foot 里 `?1006l` 关不掉它。
            (self.0, self.1) = (false, Pixels::default());
            if load(&OWED) != 0 && !behind() {
                hear_out();
            }
            // 在后台的（被别人停住、shell 里又 `kill %1`），设置 shell 已经换成它自己的了；改的话会被系统停住，退不出。
            if !behind() {
                // SAFETY: SAVED 是进来时读到的设置。
                // 退出界面时还没读的不要；接在提示符下面的留给 shell。
                #[cfg(not(target_os = "macos"))]
                unsafe { libc::tcsetattr(0, if how == 0 { libc::TCSAFLUSH } else { libc::TCSADRAIN }, (&raw const SAVED).cast()) };
                // SAFETY: 同上。那两种在 macOS 上会一直等终端读完，见 [`sys::heard`]。
                #[cfg(target_os = "macos")]
                unsafe {
                    sys::heard(sys::STDOUT, !DEAF.load(Relaxed));
                    if how == 0 {
                        libc::tcflush(0, libc::TCIFLUSH);
                    }
                    libc::tcsetattr(0, libc::TCSANOW, (&raw const SAVED).cast());
                }
            }
            ON.store(false, core::sync::atomic::Ordering::Relaxed);
        }
    }

    /// 鼠标指针换成手形，或者换回平常的（OSC 22，不认识它的终端不理会）。
    pub fn pointer(&mut self, hand: bool) {
        if core::mem::replace(&mut self.0, hand) != hand {
            #[cfg(not(test))]
            write_all(if hand { b"\x1b]22;pointer\x07" } else { b"\x1b]22;default\x07" });
        }
    }

    /// 鼠标照像素报，或者换回照格子报。不说一格有多大的终端（窗口的像素大小报 0）不开。kitty、xterm 里这两种是同一个开关的两挡，关掉
    /// 像素的就变成最老的那一种报法，所以再要一次照格子的。
    #[cold]
    #[inline(never)]
    pub fn fine(&mut self, on: bool) {
        #[cfg(not(test))]
        const FINE: &[u8] = b"\x1b[?1016l\x1b[?1006h\x1b[?1016h";
        // SAFETY: ws 是合法的出参。
        let mut ws: libc::winsize = unsafe { core::mem::zeroed() };
        if on {
            unsafe { libc::ioctl(1, libc::TIOCGWINSZ, &mut ws) };
        }
        let mut cell = (ws.ws_xpixel / ws.ws_col.max(1), ws.ws_ypixel / ws.ws_row.max(1));
        if cell.0 == 0 || cell.1 == 0 {
            cell = (0, 0);
        }
        #[cfg(not(test))]
        if cell != self.1.cell {
            // 写成一个：恰好 8 个、16 个字节的，链接器放进平常的一段。
            write_all(if cell.1 > 0 { &FINE[16..] } else { &FINE[..16] });
        }
        self.1 = Pixels { cell, seen: false };
    }

    #[cfg(test)]
    pub fn hand(&self) -> bool {
        self.0
    }

    /// Ctrl+Z：还回终端、停下；`fg` 回来以后接着用。和终端自己做的一样，停的是整个前台进程组：只停自己的话，等着它的那个
    ///（包着它的脚本；配置程序开着时的 `mi`）还占着终端。没有 shell 管着的时候系统不理这个信号，不会停下就再也回不来。
    /// 交回什么见 [`front`]。
    #[cold]
    pub fn suspend(&mut self) -> bool {
        self.leave();
        self.retake(true)
    }

    /// 还出去的终端拿回来。交回什么见 [`front`]。
    #[cold]
    pub fn back(&mut self) -> bool {
        self.retake(false)
    }

    #[cold]
    fn retake(&mut self, stop: bool) -> bool {
        let front = front(stop);
        // 测试的标准输出不是界面的。
        if front && !cfg!(test) {
            self.enter();
        }
        front
    }

    /// 被停住又接着跑了（[`CONT`]）。来不及还终端，shell 拿去用过，屏幕、多半还有行模式都不是进来时的样子了：照退出时那样还一遍，
    /// 重新进来，画面要整个重画。终端借出去了的什么都不做。交回什么见 [`front`]。
    #[cold]
    pub fn woken(&mut self) -> bool {
        if !ON.load(Relaxed) {
            return true;
        }
        let front = front(false);
        if front {
            write_all(bye(HOW.load(Relaxed)));
            self.0 = false;
            ON.store(false, Relaxed);
            self.enter();
        }
        front
    }

    /// 列数、行数。
    pub fn size() -> (u16, u16) {
        // SAFETY: ws 是合法的出参。
        let mut ws: libc::winsize = unsafe { core::mem::zeroed() };
        unsafe { libc::ioctl(1, libc::TIOCGWINSZ, &mut ws) };
        if ws.ws_col == 0 || ws.ws_row == 0 { (80, 24) } else { (ws.ws_col, ws.ws_row) }
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        self.leave();
    }
}

/// 见 [`kitty`]。用配置项的读写：测试里各个线程各有一份。
static KITTY: AtomicU32 = AtomicU32::new(0);

/// 终端答 kitty 键盘协议的询问（[`ask`]）时说「消除歧义」开着（标记第 1 位）：人按的 Esc 这时送成 `CSI 27 u`。
/// 只答了询问、这一位没置上的（`CSI ? 0 u`）没开，Esc 仍是裸的 ESC。
pub fn kitty() -> bool {
    load(&KITTY) != 0
}

/// 粘贴等不到结束记号、交出去以后，多久以内来的还可能是剩下的：比等结束记号长得多，网络一停几秒是常有的，认错了会把没有粘完的发出去。
/// 只是认换行认得严一些，打字、单独按的回车不受影响。
fn late_ms() -> u64 {
    10 * opt::PASTE_END_MS.get() as u64
}

/// 把字节流解成按键。没收全的转义序列、半个字、粘贴到一半的内容留到下一次。
#[derive(Default)]
pub struct Decoder {
    pend: Vec<u8>,
    paste: Option<Vec<u8>>,
    /// 正在收的粘贴超过了上限：只留末尾几个字节找结束记号。
    over: bool,
    /// 上一次粘贴等不到结束记号，已经交出去了（见 [`Decoder::cut`]）：这个时刻以前来的可能是剩下的，见 [`Decoder::rest`]。0 是没有这回事。
    late: u64,
    /// 那一次断在结束记号中间，收到了它的头几个字节。
    stub: u8,
    /// 没有标记的粘贴（见 [`Decoder::burst`]）：`pend` 留着的头几个字节是它，等着下文；已经认准了是粘贴。
    run: usize,
    sure: bool,
    /// 上一批字是什么时候到的。
    typed: u64,
}

/// 一次粘贴最多收多少字节。
fn paste_max() -> usize {
    (opt::PASTE_MAX_MB.get() as usize) << 20
}

/// 开着 kitty 协议时，末尾单独一个 `ESC`（或者 `ESC O`）等下文最多等多久：裸的 `ESC` 只会是序列的头，等 1 秒是怕终端
/// 不守规矩时 Esc 失灵。没开时等 `tui.esc_wait_ms`（默认照旧版：在 Linux 上实测一个序列拆成两次读，间隔最多 49 微秒）。
const KITTY_HOLD_MS: u64 = 1000;

/// kitty 协议小键盘的码（57399 起，照协议文档的先后）对应的键；`None` 是插入、Begin 这些没有用处的。
const KEYPAD: [Option<Key>; 29] = [
    Some(Key::Char('0')), Some(Key::Char('1')), Some(Key::Char('2')), Some(Key::Char('3')), Some(Key::Char('4')),
    Some(Key::Char('5')), Some(Key::Char('6')), Some(Key::Char('7')), Some(Key::Char('8')), Some(Key::Char('9')),
    Some(Key::Char('.')), Some(Key::Char('/')), Some(Key::Char('*')), Some(Key::Char('-')), Some(Key::Char('+')),
    Some(Key::Enter), Some(Key::Char('=')), Some(Key::Char(',')), Some(Key::Left), Some(Key::Right),
    Some(Key::Up), Some(Key::Down), Some(Key::PgUp), Some(Key::PgDn), Some(Key::Home), Some(Key::End), None, Some(Key::Del), None,
];

const PASTE_END: &[u8] = b"\x1b[201~";

/// 一口气来这么多个字，人打不出来（照旧版）。
const LONG: usize = 16;

/// UTF-8 里一个字的头一个字节。
#[inline(always)]
fn starts(b: &u8) -> bool {
    *b as i8 >= -0x40
}

/// 这一段字人打不出来：有 [`LONG`] 个，又不全是同一个字（按住不放的）。
#[cold]
fn long(run: &[u8]) -> bool {
    let one = 1 + run.iter().skip(1).take_while(#[cold] |b| !starts(b)).count();
    run.iter().filter(#[cold] |b| starts(b)).count() >= LONG && run[one..] != run[..run.len() - one]
}

/// 交出一次粘贴。合法的 UTF-8 直接拿走这块缓冲，不拷；回车换行留给输入框一趟洗（`input.rs` 的 `tidy`）。
fn paste(p: Vec<u8>, over: bool, on: &mut dyn FnMut(Input)) {
    on(if over || p.len() > paste_max() { Input::PasteTooBig } else { Input::Paste(String::from_utf8(p).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())) });
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// 分号隔开的参数里第 `i` 个的头一个数（`13:2;5` 这种带冒号的只看冒号前）。
fn param(params: &[u8], i: usize) -> u32 {
    let p = params.split(|&c| c == b';').nth(i).unwrap_or(b"");
    p.iter().take_while(|c| c.is_ascii_digit()).fold(0u32, |n, &c| n.saturating_mul(10).saturating_add((c - b'0') as u32))
}

/// xterm 的修饰键编码（1 + 位）换成本模块的位。
fn mods(code: u32) -> u8 {
    let m = code.saturating_sub(1);
    (if m & 1 != 0 { SHIFT } else { 0 }) | (if m & 2 != 0 { ALT } else { 0 }) | (if m & 4 != 0 { CTRL } else { 0 })
}

/// 控制字符和单个字换成按键。
fn plain(c: char) -> (Key, u8) {
    match c {
        '\r' => (Key::Enter, 0),
        '\n' => (Key::Char('j'), CTRL),
        '\t' => (Key::Tab, 0),
        '\x7f' => (Key::Back, 0),
        '\x08' => (Key::Back, CTRL),
        '\x1b' => (Key::Esc, 0),
        '\0'..='\x1a' => (Key::Char((c as u8 + b'a' - 1) as char), CTRL),
        _ => (Key::Char(c), 0),
    }
}

/// 一条 CSI 序列（`params` 是中间的参数，`last` 是结尾的字）。
fn csi(params: &[u8], last: u8) -> Option<Input> {
    if params.first() == Some(&b'<') {
        let (b, x, y) = (param(&params[1..], 0), param(&params[1..], 1), param(&params[1..], 2));
        if b & 64 != 0 {
            return Some(Input::Wheel(if b & 1 != 0 { 1 } else { -1 }));
        }
        return mouse(b, x, y, last);
    }
    if let b'I' | b'O' = last {
        return Some(Input::Focus(last == b'I'));
    }
    let held = param(params, 1);
    // 带着 Super、Hyper、Meta 的都没有用处，不能当字插进输入框。
    if held.saturating_sub(1) & 0b11_1000 != 0 {
        return None;
    }
    let m = mods(held);
    let key = match last {
        b'A' => Key::Up,
        b'B' => Key::Down,
        b'C' => Key::Right,
        b'D' => Key::Left,
        b'H' => Key::Home,
        b'F' => Key::End,
        b'~' => match param(params, 0) {
            1 | 7 => Key::Home,
            4 | 8 => Key::End,
            3 => Key::Del,
            5 => Key::PgUp,
            6 => Key::PgDn,
            // modifyOtherKeys：CSI 27 ; 修饰 ; 码 ~
            27 => {
                let (k, _) = plain(char::from_u32(param(params, 2))?);
                return Some(Input::Key(k, m));
            }
            _ => return None,
        },
        b'u' => {
            let code = param(params, 0);
            // kitty 的功能键码在私用区（U+E000–U+F8FF）：小键盘的认回来，别的丢掉，不能当字插进输入框。
            if (0xe000..=0xf8ff).contains(&code) {
                return KEYPAD.get(code.wrapping_sub(57399) as usize).copied().flatten().map(|k| Input::Key(k, m));
            }
            let (k, extra) = plain(char::from_u32(code)?);
            return Some(Input::Key(k, m | extra));
        }
        _ => return None,
    };
    Some(Input::Key(key, m))
}

/// 不是滚轮的鼠标报告。`b` 的低两位是哪个键（3 是没有按着），32 是移动，128 是侧键。
fn mouse(b: u32, x: u32, y: u32, last: u8) -> Option<Input> {
    let act = match (b & (3 | 32 | 128), last) {
        (0, b'M') => Act::Press,
        (0, _) => Act::Release,
        (32, _) => Act::Drag,
        (35, _) => Act::Move,
        _ => return None,
    };
    Some(Input::Mouse(act, x.saturating_sub(1) as u16, y.saturating_sub(1) as u16))
}

/// 接到 `got` 后面。挨着的几个移动只留最后一个：鼠标从窗口上划过一下，终端就报几十个。不内联：解码的每一处都抄一遍，最小构建多八百多字节。
#[inline(never)]
pub fn put(got: &mut Vec<Input>, new: Input) {
    if let (Some(Input::Mouse(was, x, y)), &Input::Mouse(act @ (Act::Drag | Act::Move), to, row)) = (got.last_mut(), &new)
        && *was == act
    {
        return (*x, *y) = (to, row);
    }
    got.push(new);
}

impl Decoder {
    /// 末尾留着一个单独的 `ESC`（或 `ESC O`、`ESC ]`）、收了一半的终端的回答、一段认不准是不是粘贴的字在等下文：交回最多等几毫秒，调用方到点调 [`Decoder::expire`]。
    pub fn held(&self) -> Option<u64> {
        if self.run > 0 {
            return Some(opt::PASTE_GAP_MS.get() as u64);
        }
        let long = match self.pend[..] {
            _ if self.paste.is_some() => return Some(opt::PASTE_END_MS.get() as u64),
            [0x1b] | [0x1b, b'O' | b']'] => kitty(),
            // 网络一顿，后半截可能过几秒才到。人这时打的字，除了十六进制里也有的那几个，不等它（见 [`told`]）。
            [0x1b, b']', ..] => return Some(10 * KITTY_HOLD_MS),
            _ => return None,
        };
        Some(if long { KITTY_HOLD_MS } else { opt::ESC_WAIT_MS.get() as u64 })
    }

    /// 留着一段认不准是不是粘贴的字。
    #[cold]
    pub fn pausing(&self) -> bool {
        self.run > 0
    }

    /// 到点了下文还没来：留着的 `ESC` 是人按的 Esc（`ESC O` 是 Alt+O，`ESC ]` 是 Alt+]）；收了一半的回答不要了。
    pub fn expire(&mut self, on: &mut dyn FnMut(Input)) {
        if self.run > 0 {
            self.parse(true, on);
        } else if self.paste.is_some() {
            self.cut(on);
        } else if self.held().is_some() {
            match self.pend[..] {
                [_] => on(Input::Key(Key::Esc, 0)),
                [_, c] => on(Input::Key(Key::Char(c as char), ALT)),
                _ => {}
            }
            self.pend.clear();
        }
    }

    /// 粘贴停在一半，等不到结束记号：收到的先交出去，后面的照平常解，不然以后按的键全都被它收走，Ctrl+C 也不管用，只能从外面结束。macOS 上的
    /// 语音输入工具、编辑器里的终端（旧的 node-pty 粘贴超过 1 kB 时截断）真的会这样。
    ///
    /// 只是来得慢的，剩下的几行不能照按键办，见 [`Decoder::rest`]。断在一个字、结束记号中间的，那半个留着等另一半。
    #[lean]
    fn cut(&mut self, on: &mut dyn FnMut(Input)) {
        let mut p = self.paste.take().unwrap_or_default();
        let n = (1..PASTE_END.len()).rev().find(#[cold] |&n| p.ends_with(&PASTE_END[..n])).unwrap_or(0);
        p.truncate(p.len() - n);
        if let Err(e) = core::str::from_utf8(&p)
            && e.error_len().is_none()
        {
            self.pend = p.split_off(e.valid_up_to());
        }
        (self.stub, self.late) = (n as u8, fmt::mono_ms() + late_ms());
        if !p.is_empty() {
            paste(p, core::mem::take(&mut self.over), on);
        }
    }

    /// 粘贴等不到结束记号以后来的一批，分不清是剩下的，还是人按的：`late` 以前，单独一个键是人按的，换行前后还有东西的是粘贴（见 [`Decoder::burst`]）。
    /// 来的不止一个字，就从头再等一遍；人一个一个打的字不往后推，时限一过全照平常。留着的半个字、半个结束记号，接不上就丢掉。交回还要解的。
    #[lean]
    fn rest<'a>(&mut self, bytes: &'a [u8]) -> &'a [u8] {
        let (now, n) = (fmt::mono_ms(), core::mem::take(&mut self.stub) as usize);
        if now >= self.late {
            self.late = 0;
        } else if bytes.first() != Some(&0x1b) && bytes.iter().filter(#[cold] |b| starts(b)).count() > 1 {
            self.late = now + late_ms();
        }
        if self.run == 0 && self.pend.first().is_some_and(#[cold] |b| *b >= 0x80) && bytes.first().is_some_and(starts) {
            self.pend.clear();
        }
        let end = &PASTE_END[n..];
        if n > 0 && bytes.starts_with(end) {
            self.late = 0;
            return &bytes[end.len()..];
        }
        // 又断了一次；单独一个字节是人按的。
        if n > 0 && bytes.len() > 1 && end.starts_with(bytes) {
            self.stub = (n + bytes.len()) as u8;
            return b"";
        }
        bytes
    }

    /// 事件循环一批事件里键盘的那一份：`fresh` 是这次从键盘读到的字节（键盘没就绪是 `None`），`due` 是留着的 `ESC`
    /// 到点了。两样都有时，新字节像序列的后半截（`[`、`O` 打头、后面还有字节）就接上、到点作废：循环忙过了时限
    ///（画一帧重的、机器很忙）时，拆开的序列后半截和到点的定时器会在同一批里一起来，这时还当 Esc 交出去，方向键就成了
    /// Esc 加两个字。别的是人按了 Esc 隔一会儿才按的，先交出 Esc 再认它，不拼成 Alt 加这个字；只有一个字节的 `[`、`O`
    /// 也算（序列的后半截至少两个字节，终端是一口气写出来的）：接上的话 `ESC [` 会一直等，把人按的下一个键吞掉。
    /// 分不出来的一种：循环忙的那一会儿里人在 Esc 后面连按了 `[` 和另一个键，两个字节一起到，照序列认。
    /// 开着 kitty 协议时人按的 Esc 不是裸的 `ESC`：留着的只会是拆开的序列的头，单个的 `[`、`O` 也接上。
    /// 交回下一次最多等几毫秒（见 [`Decoder::held`]）。
    pub fn take(&mut self, fresh: Option<&[u8]>, due: bool, on: &mut dyn FnMut(Input)) -> Option<u64> {
        match fresh {
            Some(b) if !b.is_empty() => {
                let more = matches!(b[0], b'[' | b'O') || b[0] == b']' && load(&OWED) != 0;
                if due && self.pend == [0x1b] && !(more && (kitty() || b.len() > 1)) {
                    self.expire(on);
                }
                self.feed(b, on)
            }
            _ if due => self.expire(on),
            _ => {}
        }
        self.held()
    }

    /// 事件循环的一批事件里键盘的那一份（`tokens` 是键盘可读、留着的 `ESC` 到点这两种事件的号）：可读就用 `read`
    /// 读进 `buf`，和到点一起交给 [`Decoder::take`]。这一批里两样都没有交回 `None`，有就交回 `Some(下一次最多等几毫秒)`。
    /// `app.rs` 的 `run` 就是这样分派的，测试也走这里。
    pub fn batch(&mut self, events: &[ev::Event], tokens: (u32, u32), buf: &mut [u8], read: &mut dyn FnMut(&mut [u8]) -> usize, on: &mut dyn FnMut(Input)) -> Option<Option<u64>> {
        let ready = events.iter().any(|e| e.token == tokens.0);
        let due = events.iter().any(|e| e.token == tokens.1);
        if !(ready || due) {
            return None;
        }
        let n = if ready { read(buf) } else { 0 };
        Some(self.take(ready.then_some(&buf[..n]), due, on))
    }

    pub fn feed(&mut self, bytes: &[u8], on: &mut dyn FnMut(Input)) {
        let bytes = if self.late > 0 || self.stub > 0 { self.rest(bytes) } else { bytes };
        self.pend.extend_from_slice(bytes);
        self.parse(false, on);
    }

    /// 平常打的字：一批里没有换行、不到 [`LONG`] 个字（输入法一次送来几个）；单独一个换行，前面刚刚没有字，是人按的。交回头上几个字节照按键解，
    /// 不像平常打的是 0，再看 [`Decoder::burst`]。
    fn plain(&mut self, rest: &[u8]) -> usize {
        let (mut n, mut chars) = (0, 0);
        while let Some(c) = rest.get(n).filter(|c| !c.is_ascii_control() || **c == b'\t') {
            (n, chars) = (n + 1, chars + starts(c) as usize);
        }
        let (now, line) = (fmt::mono_ms(), matches!(rest.get(n), Some(b'\r' | b'\n')));
        if n == 0 {
            return (!line || (self.late == 0 || rest.len() == 1) && now - self.typed > opt::PASTE_GAP_MS.get() as u64) as usize;
        }
        if line || chars >= LONG {
            return 0;
        }
        self.typed = now;
        n
    }

    /// `rest` 是打字的字节打头的：看头上连着的一段是不是粘贴。有的终端不认括号粘贴，粘进来的几行像按键一样来，换行就是回车，照按键办会一行一行
    /// 发出去。人打字是一个键一批，所以照「一口气到的」认（规则照旧版）：换行后面还有字的、人打不出来的一长串（见 [`long`]），是粘贴。
    /// 字后面的换行在末尾的认不准，留着等 `tui.paste_gap_ms`：又来了字才是粘贴，到点了（`due`）是人按的。
    ///
    /// 交回头上几个字节交出去了、接着几个字节照按键解；都是 0 是留着。
    #[lean]
    fn burst(&mut self, rest: &[u8], due: bool, on: &mut dyn FnMut(Input)) -> (usize, usize) {
        let line = |c: &u8| matches!(c, b'\r' | b'\n');
        // 留着的看过了，不再看一遍：很长的粘贴分几百段来。
        let (from, sure) = (core::mem::take(&mut self.run), core::mem::take(&mut self.sure));
        let n = rest[from..].iter().position(#[cold] |c| c.is_ascii_control() && !line(c) && *c != b'\t').map_or(rest.len(), #[cold] |n| from + n);
        let at = from.saturating_sub(1);
        let end = rest[at..n].iter().position(line).map_or(n, #[cold] |i| at + i);
        // 粘贴剩下的，末尾的换行也不是人按的：前面有字，或者后面就是结束记号（断在中间的也算）。
        let mark = #[cold] || rest.len() > n + 1 && (rest[n..].starts_with(PASTE_END) || PASTE_END.starts_with(&rest[n..]));
        let sure = sure || end + 1 < n || self.late > 0 && end < n && (0 < end || mark());
        // 一行长得要折起来的也等：分几段来的收成一块。
        if n == rest.len() && !due && (sure || end < n || n >= opt::FOLD_CHARS.get() as usize) {
            (self.run, self.sure) = (n.min(paste_max() + 1), sure);
            return (0, 0);
        }
        self.typed = if due || !sure && end < n { 0 } else { fmt::mono_ms() };
        let mut text = if sure { n } else { end };
        if !sure && !long(&rest[..text]) {
            return (0, n);
        }
        // 末尾是半个字的，留着等那一半；等来的是别的，由 `parse` 丢掉。
        if let Err(e) = core::str::from_utf8(&rest[..text])
            && e.error_len().is_none()
        {
            text = e.valid_up_to();
        }
        on(if text > paste_max() { Input::PasteTooBig } else { Input::Paste(String::from_utf8_lossy(&rest[..text]).into_owned()) });
        (text, n - text)
    }

    /// 解 `pend` 里的。`due` 是留着的到点了，不再等。
    fn parse(&mut self, due: bool, on: &mut dyn FnMut(Input)) {
        let mut buf = core::mem::take(&mut self.pend);
        // `keys` 以前的认过了，是按键。
        let (mut i, mut keys) = (0, 0);
        while i < buf.len() {
            if let Some(p) = &mut self.paste {
                // 结束记号可能跨两次读：先全接上再找。
                let from = p.len().saturating_sub(PASTE_END.len());
                p.extend_from_slice(&buf[i..]);
                if let Some(at) = find(&p[from..], PASTE_END) {
                    let mut p = self.paste.take().unwrap_or_default();
                    let rest = p.split_off(from + at + PASTE_END.len());
                    p.truncate(from + at);
                    paste(p, core::mem::take(&mut self.over), on);
                    self.feed(&rest, on);
                } else if self.over || p.len() > paste_max() + PASTE_END.len() {
                    // 已经超了：内容不要了，留下末尾可能是半个结束记号的几个字节。
                    p.drain(..p.len() - PASTE_END.len());
                    self.over = true;
                }
                return;
            }
            let rest = &buf[i..];
            // 单独一个 `ESC`、`ESC O` 在末尾：可能是拆开的序列的头，留着等下文（见 `held`）。
            if rest == [0x1b] || rest == [0x1b, b'O'] {
                break;
            }
            if rest[0] == 0x1b && rest.len() > 1 {
                if rest[1] == b'[' {
                    let Some(n) = rest[2..].iter().position(|c| !(b' '..=b'?').contains(c)) else {
                        break;
                    };
                    let (params, last) = (&rest[2..2 + n], rest[2 + n]);
                    // 断在一半、又来了别的：断掉的不要，从来的那一个重新认。
                    if !(b'@'..=b'~').contains(&last) {
                        i += n + 2;
                        continue;
                    }
                    // Linux 文字界面的 F1 到 F5 是 `ESC [ [ A` 到 `E`，后面还有一个字节。
                    if last == b'[' {
                        match rest.get(n + 3) {
                            None => break,
                            Some(b'A'..=b'E') => i += 1,
                            _ => {}
                        }
                    }
                    i += n + 3;
                    if last == b'~' && matches!(params, b"200" | b"201") {
                        self.late = 0;
                        self.paste = (params == b"200").then(Vec::new);
                    } else if last == b'u' && params.first() == Some(&b'?') {
                        store(&KITTY, param(&params[1..], 0) & 1);
                    } else if last == b'c' && params.first() == Some(&b'?') {
                        over();
                    } else if let Some(input) = csi(params, last) {
                        on(input);
                    }
                    continue;
                }
                // SS3（有的终端的 Home/End、方向键）
                if rest[1] == b'O' && rest.len() > 2 {
                    i += 3;
                    if let Some(input) = csi(b"", rest[2]) {
                        on(input);
                    }
                    continue;
                }
                if matches!(rest[1], b']' | b'P' | b'X' | b'^' | b'_') {
                    match told(rest) {
                        Some(0) => {}
                        Some(n) => {
                            i += n;
                            continue;
                        }
                        None => break,
                    }
                }
                if rest[1] < 0x80 && rest[1] != 0x1b {
                    let (k, m) = plain(rest[1] as char);
                    on(Input::Key(k, m | ALT));
                    i += 2;
                    continue;
                }
            }
            if rest[0] != 0x1b && i >= keys {
                let mut n = if self.run > 0 { 0 } else { self.plain(rest) };
                if n == 0 {
                    let gone;
                    (gone, n) = self.burst(rest, due, on);
                    if gone + n == 0 {
                        break;
                    }
                    i += gone;
                }
                keys = i + n;
                continue;
            }
            let len = match rest[0] {
                0..=0x7f => 1,
                0xc0..=0xdf => 2,
                0xe0..=0xef => 3,
                _ => 4,
            };
            // 还没收全就来了别的：断掉的那一半不要，从来的那一个重新认。
            let len = rest.iter().take(len).skip(1).position(starts).map_or(len, |n| n + 1);
            if rest.len() < len {
                break;
            }
            i += len;
            if let Some(c) = core::str::from_utf8(&rest[..len]).ok().and_then(|s| s.chars().next()) {
                let (k, m) = plain(c);
                on(Input::Key(k, m));
            }
        }
        buf.drain(..i);
        // 太长的不接着留。
        if self.run > 0 {
            buf.truncate(self.run);
        }
        self.pend = buf;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一段一段喂进去，最后到点（末尾单独的 `ESC` 交成 Esc）。
    fn keys(chunks: &[&[u8]]) -> Vec<Input> {
        let (mut d, mut out) = (Decoder::default(), Vec::new());
        for c in chunks {
            d.feed(c, &mut |i| out.push(i));
        }
        d.expire(&mut |i| out.push(i));
        out
    }

    /// 终端的回答在哪里断开都认得出来，不当成人打的字；问了、还没有答的时候才认，别的时候 `ESC ]` 是 Alt+]。
    #[test]
    fn what_the_terminal_answers_is_never_taken_for_typing() {
        let _back = opt::Back;
        let mut rest = ASK.split("\x1b\\").map(|s| s.replace('?', "rgb:1212/3434/5656"));
        let said: String = rest.by_ref().take(9).map(|s| s.replace("7501;rgb:1212/3434/5656", "7501;?:states=idle,working,blocked,new,error:kinds=permission,question,auth:more=1")).map(|s| s.replace("\x1b[rgb:1212/3434/5656u", "\x1b[?1u") + "\x1b\\").collect::<String>() + "\x1b[?62;22;52c";
        assert!(said.starts_with("\x1b]7501;?:states=") && said.contains("\x1b\\\x1b[?1u\x1b]4;1;rgb:") && rest.eq(["\x1b[c"]), "{said:?}");
        for said in [said.clone(), said.replace("\x1b\\", "\x07")] {
            for at in 0..=said.len() {
                store(&OWED, 1);
                let typed = [b"\xe5\xad\x97".as_slice(), &said.as_bytes()[..at]].concat();
                assert_eq!(keys(&[&typed, &said.as_bytes()[at..], "😀".as_bytes()]), [Input::Key(Key::Char('字'), 0), Input::Key(Key::Char('😀'), 0)], "断在第 {at} 个");
                assert!(theme::answered() && load(&OWED) == 0);
                assert_eq!(load(&KNOWS), 0b1011, "断在第 {at} 个");
                assert_eq!(theme::change(false), (2, at == 0 && said.contains('\\')));
            }
        }
        // 头一轮答得太慢、又问了一轮的，两轮的回答都认。
        store(&OWED, 2);
        assert_eq!(keys(&[said.as_bytes(), said.as_bytes(), "字".as_bytes()]), [Input::Key(Key::Char('字'), 0)]);
        assert_eq!(load(&OWED), 0);
        let alt = |c| Input::Key(Key::Char(c), ALT);
        let key = |c| Input::Key(Key::Char(c), 0);
        for asked in [0, 1] {
            store(&OWED, asked);
            assert_eq!(keys(&[b"\x1b]"]), [alt(']')]);
            assert_eq!(keys(&[b"\x1b]", b"5"]), [alt(']'), key('5')]);
            assert_eq!(keys(&[b"\x1b]4;1;rgb:12", b"\x1b[A"]).last(), Some(&Input::Key(Key::Up, 0)), "没有收尾就来了别的");
        }
        // 没有在问的时候，像回答的开头也是人打的。
        store(&OWED, 0);
        assert_eq!(keys(&[b"\x1b]4;1"]), [alt(']'), key('4'), key(';'), key('1')]);
        store(&OWED, 1);
        // 收了一半再也不来的不要了，不当成打的字；还没有收全时等得久一点。
        assert_eq!(keys(&[b"\x1b]11;rgb:12"]), []);
        let mut d = Decoder::default();
        d.feed(b"\x1b]1", &mut |_| panic!());
        assert_eq!(d.held(), Some(10 * KITTY_HOLD_MS));
        // 回答和到点一起来的：ESC 接着后面的认。
        let mut d = Decoder::default();
        d.feed(b"\x1b", &mut |_| panic!());
        assert_eq!(d.take(Some(b"]4;1;rgb:12/34/56\x07"), true, &mut |i| panic!("{i:?}")), None);
    }

    /// 问的几句从整句的边界切开。
    #[test]
    fn the_palette_can_be_left_out_of_the_question() {
        assert_eq!([ASK[..PALETTE.start].to_owned(), ASK[PALETTE.end..].to_owned()].concat(), "\x1b]7501;?\x1b\\\x1b[?u\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b[c");
        assert!(ASK[STATE..].starts_with("\x1b[?u\x1b]4;1;?"));
    }

    /// 认不认得 OSC 7501 照最近一轮的回答；没有答的是不认得。
    #[test]
    fn the_terminal_says_which_states_it_knows() {
        let _back = opt::Back;
        store(&KNOWS, 0);
        for (said, want) in [
            ("", 0),
            ("\x1b]7501;?\x1b\\", 0b1111),
            ("\x1b]7501;?:kinds=auth\x07", 0b1111),
            ("\x1b]7501;?:states=working,idle\x1b\\", 0b0011),
            ("\x1b]7501;?:states=\x07", 0),
            ("\x1b]7501;?:xstates=idle:states=done\x07", 0b0100),
            ("", 0),
        ] {
            store(&OWED, 1);
            assert_eq!(keys(&[said.as_bytes(), b"\x1b[?62c", "字".as_bytes()]), [Input::Key(Key::Char('字'), 0)], "{said:?}");
            assert_eq!(load(&KNOWS), want, "{said:?}");
        }
        // 断了一半就来了别的：那一半不要，别的照常；没有在问的时候是人打的。
        for (owed, parts, want) in [(1, ["\x1b]7501;?:sta", "\x1b[A"], vec![Input::Key(Key::Up, 0)]), (1, ["\x1b]7501", "\x1b[A"], vec![Input::Key(Key::Up, 0)]), (0, ["\x1b]", "7"], vec![Input::Key(Key::Char(']'), ALT), Input::Key(Key::Char('7'), 0)])] {
            store(&OWED, owed);
            assert_eq!(keys(&parts.map(str::as_bytes)), want, "{parts:?}");
        }
    }

    /// 断在一半的、没有用处的序列，不在输入框里多出字，也不吃掉后面人打的字。
    #[test]
    fn a_sequence_cut_short_types_nothing_and_eats_nothing() {
        let _back = opt::Back;
        let (key, char) = (|k| Input::Key(k, 0), |c| Input::Key(Key::Char(c), 0));
        let alt = |c| Input::Key(Key::Char(c), ALT);
        let all: &[(u32, &[&str], Vec<Input>)] = &[
            // Super、Hyper、Meta 加一个字：没有这样的按键，字也不算。大写锁、数字锁不算修饰键。
            (0, &["\x1b[121;9u\x1b[121;10u\x1b[121;73u\x1b[27;9;121~\x1b[1;17A字"], vec![char('字')]),
            (0, &["\x1b[121;69u"], vec![Input::Key(Key::Char('y'), CTRL)]),
            // Alt+[ 以后来了别的。
            (0, &["\x1b[", "\x1b[A"], vec![key(Key::Up)]),
            (0, &["\x1b[", "\x1b[I"], vec![Input::Focus(true)]),
            (0, &["\x1b[", "中a😀"], vec![char('中'), char('a'), char('😀')]),
            (0, &["\x1b[1;5", "\r"], vec![key(Key::Enter)]),
            // Linux 文字界面的 F1 到 F5，断在哪里都一样；别的字不跟着吃。
            (0, &["\x1b[[A\x1b[[E字"], vec![char('字')]),
            (0, &["\x1b[", "[", "B字"], vec![char('字')]),
            (0, &["\x1b[[", "字"], vec![char('字')]),
            (0, &["\x1b[[", "\x1b[A"], vec![key(Key::Up)]),
            // 没有在问，到了一整段：晚到的颜色、剪贴板、终端的名字。
            (0, &["\x1b]11;rgb:1212/3434/5656\x1b\\字"], vec![char('字')]),
            (0, &["\x1b]52;c;5a2X\x07\x1bP>|kitty(0.35.2)\x1b\\\x1b_Gi=1;OK\x1b\\字"], vec![char('字')]),
            (0, &["\x1b]", "a", "\x1bP", "a"], vec![alt(']'), char('a'), alt('P'), char('a')]),
            // 在问，断了一半就来了别的，或者是没有问的一句。
            (1, &["\x1b[?6", "\x1b[?1u"], vec![]),
            (1, &["\x1b]4;1;rgb:12", "\x1b[A"], vec![key(Key::Up)]),
            (1, &["\x1b]4;1;rgb:12", "你好"], vec![char('你'), char('好')]),
            (1, &["\x1b]4;1;rgb:12", "hello"], "hello".chars().map(char).collect()),
            (1, &["\x1b]4;1;rgb:12", "\r"], vec![key(Key::Enter)]),
            (1, &["\x1b]12;rgb:1/2/3\x1b\\\x1b]4;1;#123", "456\x1b", "\\字"], vec![char('字')]),
        ];
        for (owed, parts, want) in all {
            store(&OWED, *owed);
            assert_eq!(keys(&parts.iter().map(|p| p.as_bytes()).collect::<Vec<_>>()), *want, "{parts:?}");
        }
    }

    /// 断在一个字中间的（终端留不下那么长的一行）：断掉的那一半不要，不吃掉后面的。真的分两次读到的照样拼起来。
    #[test]
    fn half_a_character_types_nothing_and_eats_nothing() {
        let _back = opt::Back;
        let (key, char) = (|k| Input::Key(k, 0), |c| Input::Key(Key::Char(c), 0));
        let (answer, long) = ("\x1b]4;1;rgb:12/34/56\x1b\\\x1b[?62;22c", "一二三四五六七八九十甲乙丙丁戊己");
        // 前面短的照按键解，长的是一次粘贴；接着来的各是什么。
        let first = |before: &str| if before == long { vec![Input::Paste(long.into())] } else { before.chars().map(char).collect() };
        let after = |next: &str| match next {
            "\x1b[A" => vec![key(Key::Up)],
            "\x1b" => vec![key(Key::Esc)],
            "\r" => vec![key(Key::Enter)],
            _ if next == answer => vec![],
            _ => next.chars().map(char).collect(),
        };
        for one in ['é', '字', '😀'] {
            let whole = one.to_string();
            for at in 1..whole.len() {
                let (head, tail) = whole.as_bytes().split_at(at);
                assert_eq!(keys(&[head, tail, b"a"]), [char(one), char('a')], "{one} 分在 {at}");
                for (before, next) in ["", "好", long].iter().flat_map(|b| ["\x1b[A", "\x1b", "\r", "a", "ñ中🎉", answer].map(|n| (*b, n))) {
                    let want = || [first(before), after(next)].into_iter().flatten().collect::<Vec<_>>();
                    let (cut, next) = ([before.as_bytes(), head].concat(), next.as_bytes());
                    store(&OWED, 1);
                    assert_eq!(keys(&[&cut, next]), want(), "{one} 断在 {at}，{before:?} 后面，接着 {next:?}");
                    // 长长的一段后面一起来了别的字，是同一次粘贴，断掉的写成替换符。
                    if before != long || next[0] < b' ' {
                        store(&OWED, 1);
                        assert_eq!(keys(&[&[&cut, next].concat()]), want(), "{one} 断在 {at}，{before:?} 后面，一次来的 {next:?}");
                    }
                    store(&OWED, 1);
                    assert_eq!(keys(&[&[tail, next].concat()]), after(core::str::from_utf8(next).unwrap()), "只有 {one} 的 {at} 以后，接着 {next:?}");
                }
            }
        }
        store(&OWED, 0);
    }

    /// 还给 shell 以前读到哪里为止。
    #[test]
    fn an_answer_is_over_with_its_last_part() {
        for (got, over) in [("\x1b[?62;22c", 1), ("字\x1b[?1u\x1b]11;rgb:1/2/3\x07\x1b[?6c😀", 1), ("\x1b[?c", 1), ("\x1b[?6c\x1b[?1u\x1b[?62;22c", 2), ("", 0), ("\x1b[?1u", 0), ("\x1b[?62;2", 0), ("\x1b[62c", 0), ("\x1b[?", 0)] {
            assert_eq!(closed(got.as_bytes()), over, "{got:?}");
        }
    }

    /// 三种进出时写的，每一样都从转义序列的头上切开；接在提示符下面的两种，进来时开了什么，退出时就关什么。
    #[test]
    fn each_way_of_drawing_writes_whole_sequences() {
        let all = |how: usize| [&ENTER[SPAN[how][0] as usize..], bye(how)].map(|b| core::str::from_utf8(b).unwrap());
        assert_eq!(all(0), [ENTER, LEAVE].map(|b| core::str::from_utf8(b).unwrap()));
        assert_eq!(all(1), ["\x1b[?2004h\x1b[>1u\x1b[>4;1m", "\x1b[>4m\x1b[<u\x1b[?2004l\x1b[0m\x1b[?25h"]);
        assert_eq!(all(MUTE), ["", "\x1b[0m\x1b[?25h"]);
        // 全屏的：进来时换掉的每一个模式，退出时都换回来；自动换行是关掉的。
        let [enter, leave] = all(0);
        for one in enter.split("\x1b[?").skip(1) {
            let (n, to) = one.split_at(one.find(['h', 'l']).unwrap());
            assert!(leave.contains(&format!("\x1b[?{n}{}", if to.starts_with('h') { 'l' } else { 'h' })), "{n}");
        }
        assert!(enter.contains("\x1b[?7l"));
    }

    /// 一截一截写进剪贴板的，和整份一起编的一样，不管在哪断开；一次写给终端的不超过几 kB。
    #[test]
    fn the_clipboard_gets_the_same_bytes_however_they_are_cut() {
        for (n, cut) in [(0, 1), (1, 1), (5000, 1), (5000, 3), (5000, 2999), (5000, 3071), (5000, 100_000)] {
            let all = "结尾是中文😀a".repeat(n);
            let mut want = Vec::from(&b"\x1b]52;c;"[..]);
            fmt::base64(all.as_bytes(), &mut want);
            want.push(7);
            CLIP.take();
            let mut clip = Clip::new(usize::MAX);
            for send in [false, true] {
                let mut rest = &*all;
                while !rest.is_empty() {
                    let at = (cut.min(rest.len())..).find(|&i| rest.is_char_boundary(i)).unwrap();
                    assert!(clip.put(&rest[..at]) && clip.raw.len() < 3072 * 2);
                    rest = &rest[at..];
                }
                if !send {
                    assert!((clip.bytes, clip.chars, CLIP.take()) == (all.len(), all.chars().count(), vec![]));
                    clip.begin();
                }
            }
            clip.end();
            assert!(CLIP.take() == want, "{n} {cut}");
            // 另一份从头读得到全部。
            #[cfg(target_os = "macos")]
            {
                let dir = fsx::test_dir("tui-pbcopy");
                let fake = dir.join("pbcopy");
                std::fs::write(&fake, "#!/bin/sh\necho \"$LC_ALL\"\nexec cat\n").unwrap();
                let (out, sh) = (dir.join("got"), PBCOPY.to_str().unwrap().replace("/dev/null", "got"));
                let run = std::process::Command::new("sh").args(["-c", &["chmod 755 pbcopy; ", &sh].concat()]).current_dir(&dir).env("PATH", format!("{}:/bin", dir.display())).stdout(FILE.take().unwrap()).status();
                assert!(run.unwrap().success() && std::fs::read_to_string(out).unwrap() == ["en_US.UTF-8\n", &all].concat(), "{n} {cut}");
            }
        }
    }

    #[test]
    fn decodes_keys_pastes_and_mouse() {
        use Input::Key as K;
        assert_eq!(keys(&[b"a\r\x7f\x1b"]), [K(Key::Char('a'), 0), K(Key::Enter, 0), K(Key::Back, 0), K(Key::Esc, 0)]);
        assert_eq!(keys(&["中😀".as_bytes()]), [K(Key::Char('中'), 0), K(Key::Char('😀'), 0)]);
        // 半个字、半条序列跨两次读
        assert_eq!(keys(&[&"中".as_bytes()[..2], &"中".as_bytes()[2..], b"\x1b[1;5", b"D"]), [K(Key::Char('中'), 0), K(Key::Left, CTRL)]);
        assert_eq!(keys(&[b"\x13\x04\n\x1b\r\x1b\x7f"]), [K(Key::Char('s'), CTRL), K(Key::Char('d'), CTRL), K(Key::Char('j'), CTRL), K(Key::Enter, ALT), K(Key::Back, ALT)]);
        assert_eq!(keys(&[b"\x1b[A\x1b[5~\x1b[3~\x1b[1;5F\x1b[H\x1bOF"]), [K(Key::Up, 0), K(Key::PgUp, 0), K(Key::Del, 0), K(Key::End, CTRL), K(Key::Home, 0), K(Key::End, 0)]);
        // kitty 键盘协议
        assert_eq!(keys(&[b"\x1b[27u\x1b[13;2u\x1b[115;5u\x1b[127;5u\x1b[13;5u"]), [K(Key::Esc, 0), K(Key::Enter, SHIFT), K(Key::Char('s'), CTRL), K(Key::Back, CTRL), K(Key::Enter, CTRL)]);
        assert_eq!(keys(&[b"\x1b[200~a\r\nb\x1b[20", "1~尾".as_bytes()]), [Input::Paste("a\r\nb".into()), K(Key::Char('尾'), 0)]);
        assert_eq!(keys(&[b"\x1b[<0;5;7M\x1b[<0;5;7m\x1b[<64;1;1M\x1b[<65;1;1M"]), [Input::Mouse(Act::Press, 4, 6), Input::Mouse(Act::Release, 4, 6), Input::Wheel(-1), Input::Wheel(1)]);
        assert_eq!(keys(&[b"\x1b[O\x1b[I", "字".as_bytes()]), [Input::Focus(false), Input::Focus(true), K(Key::Char('字'), 0)]);
    }

    /// 按下、拖动、松开、移动各是什么；别的键（中键、右键、侧键）不收，带着修饰键的照收。
    #[test]
    fn the_mouse_reports_the_left_button_and_moves() {
        use Act::*;
        let at = |act| Some(Input::Mouse(act, 4, 6));
        for (seq, want) in [
            ("0;5;7M", at(Press)), ("16;5;7M", at(Press)), ("32;5;7M", at(Drag)), ("48;5;7M", at(Drag)), ("0;5;7m", at(Release)), ("35;5;7M", at(Move)), ("51;5;7M", at(Move)),
            ("1;5;7M", None), ("2;5;7M", None), ("2;5;7m", None), ("33;5;7M", None), ("34;5;7M", None), ("128;5;7M", None), ("128;5;7m", None), ("160;5;7M", None),
            ("64;5;7M", Some(Input::Wheel(-1))), ("65;5;7M", Some(Input::Wheel(1))),
        ] {
            assert_eq!(keys(&[b"\x1b[<", seq.as_bytes()]).pop(), want, "{seq}");
        }
    }

    /// 一批里挨着的几个移动、几个拖动各只留最后一个；中间隔着别的就都留着，先后不变。
    #[test]
    fn only_the_last_of_a_run_of_moves_is_kept() {
        use Act::*;
        let (m, k) = (|act, x| Input::Mouse(act, x, 0), || Input::Key(Key::Char('字'), 0));
        let mut got = Vec::new();
        for i in [m(Move, 1), m(Move, 2), m(Move, 3), k(), m(Move, 4), m(Press, 4), m(Press, 5), m(Drag, 5), m(Drag, 6), m(Release, 6), m(Move, 7), m(Move, 8)] {
            put(&mut got, i);
        }
        assert_eq!(got, [m(Move, 3), k(), m(Move, 4), m(Press, 4), m(Press, 5), m(Drag, 6), m(Release, 6), m(Move, 8)]);
    }

    /// 一批序列和字接在一起，从每一个字节的位置拆成两段、每两个位置拆成三段喂进去，解出来的和一次喂进去的一样。
    /// 拆开的两段之间没有到点（到点以前下文就来了）；全喂完以后让它到点，交出末尾留着的。
    #[test]
    fn a_sequence_cut_anywhere_decodes_as_if_it_came_whole() {
        let stream: &[u8] = "a\x1b[A中\x1bOA\x1b[1;5D\x1b[3~\x1b[5;3~😀\x1b[<0;5;7M\x1b[<32;6;7M\x1b[<0;6;7m\x1b[<64;1;1M\x1b[200~粘贴😀\x1b[A\r\n尾\x1b[201~\
                             \x1b[13;5u\x1b[57414u\x1b[57417;2u\x1b[27u\x1bx\x1b中\x1b[27;5;13~\x1b\x1b[B结尾是中文"
            .as_bytes();
        let whole = |d: &mut Decoder, out: &mut Vec<Input>| d.expire(&mut |i| out.push(i));
        let (mut d, mut want) = (Decoder::default(), Vec::new());
        d.feed(stream, &mut |i| want.push(i));
        whole(&mut d, &mut want);
        assert_eq!(want.len(), 28, "{want:?}");
        for i in 0..=stream.len() {
            for j in i..=stream.len() {
                let (mut d, mut got) = (Decoder::default(), Vec::new());
                for part in [&stream[..i], &stream[i..j], &stream[j..]] {
                    d.feed(part, &mut |k| got.push(k));
                }
                whole(&mut d, &mut got);
                assert_eq!(got, want, "拆在 {i}、{j}");
            }
        }
    }

    /// 超过上限的粘贴不收，交一个「太大」；收的时候缓冲不跟着涨；结束记号拆在两次读之间也认得；后面的键照常。
    #[test]
    fn a_paste_over_the_limit_is_refused_without_growing() {
        let mut d = Decoder::default();
        let mut got = Vec::new();
        d.feed(b"\x1b[200~", &mut |i| got.push(i));
        let chunk = "粘贴的字，结尾是中文😀\n".repeat(200);
        let mut fed = 0;
        while fed < 3 * paste_max() {
            d.feed(chunk.as_bytes(), &mut |i| got.push(i));
            fed += chunk.len();
            assert!(d.paste.as_ref().unwrap().len() <= paste_max() + chunk.len() + PASTE_END.len());
        }
        d.feed(b"\x1b[20", &mut |i| got.push(i));
        d.feed(b"1~a", &mut |i| got.push(i));
        assert_eq!(got, [Input::PasteTooBig, Input::Key(Key::Char('a'), 0)]);
        // 正好在上限上的照收
        got.clear();
        let body = "字".repeat(paste_max() / 3) + "a";
        assert_eq!(body.len(), paste_max());
        d.feed(b"\x1b[200~", &mut |i| got.push(i));
        d.feed(body.as_bytes(), &mut |i| got.push(i));
        d.feed(PASTE_END, &mut |i| got.push(i));
        assert_eq!(got, [Input::Paste(body)]);
        // 多一个字节就不收
        got.clear();
        d.feed(b"\x1b[200~", &mut |i| got.push(i));
        d.feed(&vec![b'b'; paste_max() + 1], &mut |i| got.push(i));
        d.feed(PASTE_END, &mut |i| got.push(i));
        assert_eq!(got, [Input::PasteTooBig]);
    }

    /// 一段一段地来：`None` 是到点了，空的是安静满了时限。
    fn steps(all: &[Option<&[u8]>]) -> (Vec<Input>, Option<u64>) {
        let (mut d, mut got) = (Decoder::default(), Vec::new());
        for s in all {
            match s {
                Some([]) => d.late = d.late.min(1),
                _ => _ = d.take(*s, s.is_none() && d.held().is_some(), &mut |i| got.push(i)),
            }
        }
        (got, d.held())
    }

    /// 等不到结束记号的粘贴：到点了先交出去，后面按的键照常，当场就是字。
    #[test]
    fn a_paste_that_never_ends_does_not_take_the_keyboard() {
        let (text, key) = (|s: &str| Input::Paste(s.into()), |c| Input::Key(Key::Char(c), 0));
        let enter = || Input::Key(Key::Enter, 0);
        let start: &[u8] = "\x1b[200~语音输入的一句😀".as_bytes();
        let line = Some("好\r".as_bytes());
        // 收着的时候一直有时限；到点了交出去，不再等。
        assert_eq!(steps(&[Some(start)]), (vec![], Some(opt::PASTE_END_MS.get() as u64)));
        assert_eq!(steps(&[Some(start), None]), (vec![text("语音输入的一句😀")], None));
        assert_eq!(steps(&[Some(start), None, Some("字".as_bytes()), Some(b"\x03")]), (vec![text("语音输入的一句😀"), key('字'), Input::Key(Key::Char('c'), CTRL)], None));
        assert_eq!(steps(&[Some(b"\x1b[200~"), None, Some(b"a")]), (vec![key('a')], None));
        let after = |all: &[Option<&[u8]>]| steps(&[&[Some(start), None], all].concat()).0.split_off(1);
        // 单独一个回车、方向键照旧是键。
        assert_eq!(after(&[Some(b"\r")]), [enter()]);
        assert_eq!(after(&[Some(b"\r\x1b[A")]), [enter(), Input::Key(Key::Up, 0)]);
        // 字和回车一起到的：过了时限的照平常；人一个一个打的字不把时限往后推。
        assert_eq!(after(&[Some(b""), line, None]), [key('好'), enter()]);
        let (mut d, mut got) = (Decoder::default(), Vec::new());
        d.take(Some(start), false, &mut |_| {});
        d.take(None, true, &mut |_| {});
        let until = d.late;
        std::thread::sleep(std::time::Duration::from_millis(5));
        d.take(Some(b"a"), false, &mut |i| got.push(i));
        assert!(until > 0 && d.late == until && got == [key('a')]);
        d.take(Some("几个字".as_bytes()), false, &mut |i| got.push(i));
        assert!(d.late > until && got.len() == 4);
        // 下一次粘贴照常。
        assert_eq!(after(&[Some(b"\x1b[200~x\ny\x1b[201~"), line, None]), [text("x\ny"), key('好'), enter()]);
    }

    /// 剩下的迟到了：怎样断开、从哪里断开，都没有一行当成一句发出去，字一个不少。
    #[test]
    fn the_rest_of_a_paste_that_comes_late_never_enters() {
        let all = "第一行\r第二行，尾巴😀\r\r第三行\r第四行，结尾是中文😀\r";
        let whole = ["\x1b[200~", all, "\x1b[201~"].concat().into_bytes();
        let check = |parts: &[&[u8]]| {
            // 单独一个换行分不出来是不是人按的。
            if parts[1..].iter().any(|p| matches!(p, [b'\r'])) {
                return;
            }
            let mut all_steps = vec![Some(parts[0]), None];
            parts[1..].iter().for_each(|p| all_steps.extend([Some(*p), None]));
            // 又打了一个字，照常。
            all_steps.push(Some(b"z"));
            let (got, held) = steps(&all_steps);
            let text: String = got.iter().map(|i| match i {
                Input::Key(Key::Char(c), 0) => c.to_string(),
                Input::Paste(s) => s.clone(),
                other => panic!("{other:?}，{:?}", parts.iter().map(|p| String::from_utf8_lossy(p)).collect::<Vec<_>>()),
            }).collect();
            assert_eq!((text, held), ([all, "z"].concat(), None), "{:?}", parts.iter().map(|p| String::from_utf8_lossy(p)).collect::<Vec<_>>());
        };
        // 头一段至少有开头的记号；断在结尾记号里的，只有头一刀（后面的 `ESC` 到点了是 Esc）。
        let end = whole.len() - PASTE_END.len();
        for i in 6..whole.len() {
            check(&[&whole[..i], &whole[i..]]);
            for j in i + 1..=end {
                check(&[&whole[..i], &whole[i..j], &whole[j..]]);
            }
        }
        // 许多行，每一段都隔得久。
        let many = (1..=400).map(|i| format!("第{i}行，粘贴的内容。\r")).collect::<String>();
        let cut = many.find("\r第100行").unwrap();
        let mut all_steps = vec![Some(b"\x1b[200~".as_slice()), Some(&many.as_bytes()[..cut]), None];
        many.as_bytes()[cut..].chunks(700).for_each(|c| all_steps.extend([Some(c), None]));
        let got = steps(&all_steps).0;
        let text: String = got.iter().map(|i| if let Input::Paste(s) = i { &**s } else { panic!("{i:?}") }).collect();
        assert!(text == many);
    }

    /// 断在结束记号中间：另一半到了，两半都不要；来的是别的，只丢留着的那半个，人按的键一个不吞。
    #[test]
    fn half_an_end_mark_never_takes_a_key() {
        let key = |c| Input::Key(Key::Char(c), 0);
        for n in 1..PASTE_END.len() {
            let start = [b"\x1b[200~\xe5\xad\x97", &PASTE_END[..n]].concat();
            let after = |all: &[Option<&[u8]>]| {
                let (mut got, held) = steps(&[&[Some(&start[..]), None], all].concat());
                assert_eq!((&got[0], held), (&Input::Paste("字".into()), None), "断在第 {n} 个字节后面");
                got.split_off(1)
            };
            assert_eq!(after(&[Some(&[&PASTE_END[n..], b"a"].concat())]), [key('a')]);
            assert_eq!(after(&[Some(b""), Some(&PASTE_END[n..]), Some(b"a")]), [key('a')]);
            // 另一半又断成两段。
            if n < 4 {
                assert_eq!(after(&[Some(&PASTE_END[n..n + 2]), Some(&PASTE_END[n + 2..]), Some(b"a")]), [key('a')]);
            }
            assert_eq!(after(&[Some(b"A"), Some(b"B"), Some("中".as_bytes())]), [key('A'), key('B'), key('中')]);
            assert_eq!(after(&[Some(b"\x03"), Some(b"\x1b[A")]), [Input::Key(Key::Char('c'), CTRL), Input::Key(Key::Up, 0)]);
            if n < 5 {
                assert_eq!(after(&[Some(&PASTE_END[n..n + 1]), Some(b"q")]), [key(PASTE_END[n] as char), key('q')]);
            }
        }
        // 半个字：来的是别的，那半个不要，不出乱码。
        for tail in ["a\r第二行", "第二行\r第三行"] {
            assert_eq!(steps(&[Some(b"\x1b[200~x\xf0\x9f"), None, Some(tail.as_bytes()), None]).0, [Input::Paste("x".into()), Input::Paste(tail.into())]);
        }
    }

    #[test]
    fn a_lone_escape_is_the_escape_key_once_nothing_follows_in_time() {
        let _back = opt::Back;
        let mut d = Decoder::default();
        let mut got = Vec::new();
        d.feed(b"\x1b", &mut |i| got.push(i));
        // 没开 kitty 协议：等 30 毫秒；到点以前什么都不交
        assert_eq!((got.len(), d.held()), (0, Some(30)));
        d.expire(&mut |i| got.push(i));
        assert_eq!((got.as_slice(), d.held()), (&[Input::Key(Key::Esc, 0)][..], None));
        // 到点以后再来的 `[A` 是两个字
        d.feed(b"[A", &mut |i| got.push(i));
        assert_eq!(got[1..], [Input::Key(Key::Char('['), 0), Input::Key(Key::Char('A'), 0)]);
        // `ESC O` 也等；到点是 Alt+O
        got.clear();
        d.feed(b"\x1bO", &mut |i| got.push(i));
        assert!(got.is_empty() && d.held().is_some());
        d.expire(&mut |i| got.push(i));
        assert_eq!(got, [Input::Key(Key::Char('O'), ALT)]);
        // 终端答了 kitty 协议的询问：人按的 Esc 是 `CSI 27 u`，裸的 ESC 只会是序列的头，最多等 1 秒
        got.clear();
        d.feed(b"\x1b[?1u\x1b", &mut |i| got.push(i));
        assert_eq!((got.len(), d.held()), (0, Some(1000)));
        d.feed(b"[27u", &mut |i| got.push(i));
        assert_eq!((got.as_slice(), d.held()), (&[Input::Key(Key::Esc, 0)][..], None));
        // 没有留着的时候到点什么都不交
        d.expire(&mut |i| got.push(i));
        assert_eq!(got.len(), 1);
    }

    /// 单独一个 ESC 等多久、一次粘贴收多少照配置来；开着 kitty 协议时等的那 1 秒不归它管。
    #[test]
    fn the_settings_of_the_keyboard_take_effect() {
        let _back = opt::Back;
        opt::ESC_WAIT_MS.set(200);
        opt::PASTE_MAX_MB.set(2);
        let (mut d, mut got) = (Decoder::default(), Vec::new());
        d.feed(b"\x1b", &mut |i| got.push(i));
        assert_eq!(d.held(), Some(200));
        d.expire(&mut |_| ());
        got.clear();
        let body = "字".repeat(600_000);
        for text in [body.clone(), body + &"😀".repeat(200_000)] {
            d.feed(b"\x1b[200~", &mut |i| got.push(i));
            d.feed(text.as_bytes(), &mut |i| got.push(i));
            d.feed(PASTE_END, &mut |i| got.push(i));
        }
        assert!(matches!(&got[..], [Input::Paste(p), Input::PasteTooBig] if p.len() == 1_800_000), "{}", got.len());
        d.feed(b"\x1b[?1u\x1b", &mut |_| ());
        assert_eq!(d.held(), Some(1000));
    }

    /// kitty 键盘协议「消除歧义」下小键盘的键用 57399 起的码报：照协议认回对应的键；别的私用区功能键码丢掉。
    #[test]
    fn kitty_keypad_codes_are_the_keys_they_stand_for() {
        use Input::Key as K;
        assert_eq!(
            keys(&[b"\x1b[57414u\x1b[57414;5u\x1b[57417u\x1b[57418u\x1b[57419u\x1b[57420u\x1b[57421u\x1b[57422u\x1b[57423u\x1b[57424u\x1b[57426u"]),
            [K(Key::Enter, 0), K(Key::Enter, CTRL), K(Key::Left, 0), K(Key::Right, 0), K(Key::Up, 0), K(Key::Down, 0), K(Key::PgUp, 0), K(Key::PgDn, 0), K(Key::Home, 0), K(Key::End, 0), K(Key::Del, 0)]
        );
        assert_eq!(
            keys(&[b"\x1b[57399u\x1b[57408u\x1b[57409u\x1b[57410u\x1b[57411u\x1b[57412u\x1b[57413u\x1b[57415u\x1b[57416u"]),
            "09./*-+=,".chars().map(|c| K(Key::Char(c), 0)).collect::<Vec<_>>()
        );
        // 插入、小键盘 5（Begin）、F13、音量、左 Shift（报全部键时）：认不得，什么都不交，不变成字
        assert_eq!(keys(&[b"\x1b[57425u\x1b[57427u\x1b[57376u\x1b[57439u\x1b[57441u\x1b[63743u\x1b[57344u"]), []);
        // 私用区之外的码照字认；普通的私用区字（图标字体）不经 CSI u 来，照字认
        assert_eq!(keys(&[b"\x1b[97;5u", "\u{e0a0}".as_bytes()]), [K(Key::Char('a'), CTRL), K(Key::Char('\u{e0a0}'), 0)]);
    }

    /// 事件循环忙过了留着的 ESC 的时限（画一帧重的、机器很忙）：拆开的序列后半截和到点的定时器在同一批事件里，
    /// 仍然照一个键认。真的循环、真的管道、真的定时器，交给 `app.rs` 的 `run` 也调的 [`Decoder::batch`]。
    #[test]
    fn a_sequence_cut_after_its_escape_is_one_key_even_when_the_loop_was_late() {
        use crate::base::ev::{Event, Loop, READ};
        const T_KEYS: u32 = 1;
        const T_ESC: u32 = 2;
        let mut p = [0; 2];
        // SAFETY: p 是两个元素的数组。
        assert_eq!(unsafe { libc::pipe(p.as_mut_ptr()) }, 0);
        // SAFETY: 两个 fd 都是这里开的。
        p.iter().for_each(|&fd| assert_eq!(unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) }, 0));
        let mut lp = Loop::new();
        lp.set(p[0], T_KEYS, READ);
        let (mut d, mut got) = (Decoder::default(), Vec::new());
        d.feed(b"\x1b", &mut |i| got.push(i));
        lp.timer(d.held().unwrap(), T_ESC);
        // SAFETY: 写两个字节。
        unsafe { libc::write(p[1], b"[A".as_ptr().cast(), 2) };
        std::thread::sleep(std::time::Duration::from_millis(50));
        let mut ev: Vec<Event> = Vec::new();
        lp.wait(&mut ev);
        let order: Vec<u32> = ev.iter().map(|e| e.token).collect();
        let mut buf = [0u8; 16];
        // SAFETY: buf 长度如实。
        let mut read = |b: &mut [u8]| unsafe { libc::read(p[0], b.as_mut_ptr().cast(), b.len()) }.max(0) as usize;
        let held = d.batch(&ev, (T_KEYS, T_ESC), &mut buf, &mut read, &mut |i| got.push(i));
        assert_eq!(held, Some(None), "事件顺序 {order:?}");
        // SAFETY: 两个 fd 都是这里开的。
        unsafe {
            libc::close(p[0]);
            libc::close(p[1]);
        }
        assert_eq!(got, [Input::Key(Key::Up, 0)], "事件顺序 {order:?}");
    }

    /// 循环忙过了时限，人按的 Esc 和隔一会儿再按的字同一批到：Esc 照 Esc 交、字照字交，不拼成 Alt 加这个字；
    /// 没到点就来的照旧是 Alt 加这个字（终端分不出来，见 `docs/按键.md`）。
    #[test]
    fn an_escape_then_a_late_key_in_one_late_batch_are_two_keys() {
        for (bytes, due, want) in [
            ("中", true, vec![Input::Key(Key::Esc, 0), Input::Key(Key::Char('中'), 0)]),
            ("😀", true, vec![Input::Key(Key::Esc, 0), Input::Key(Key::Char('😀'), 0)]),
            ("a", true, vec![Input::Key(Key::Esc, 0), Input::Key(Key::Char('a'), 0)]),
            ("a", false, vec![Input::Key(Key::Char('a'), ALT)]),
            ("[A", true, vec![Input::Key(Key::Up, 0)]),
            ("OA", true, vec![Input::Key(Key::Up, 0)]),
        ] {
            let (mut d, mut got) = (Decoder::default(), Vec::new());
            d.feed(b"\x1b", &mut |i| got.push(i));
            assert_eq!(d.take(Some(bytes.as_bytes()), due, &mut |i| got.push(i)), None);
            assert_eq!(got, want, "{bytes:?}，到点了：{due}");
        }
    }

    /// 留着一个 ESC、到点了，同一批又来了字节（循环忙过了时限）：只有一个字节的 `[`、`O` 是人隔了一会儿按的，
    /// 先交出 Esc 再认它，下一个键照常；后面还带着字节的是拆开的序列的后半截，接上认。没到点的照旧接上。
    #[test]
    fn a_late_bracket_or_o_after_escape_is_typed_and_a_longer_tail_is_a_sequence() {
        let (esc, key) = (|| Input::Key(Key::Esc, 0), |c| Input::Key(Key::Char(c), 0));
        for (bytes, due, want, wait, next) in [
            (&b"["[..], true, vec![esc(), key('[')], None, vec![key('中')]),
            (b"O", true, vec![esc(), key('O')], None, vec![key('中')]),
            (b"\x1b", true, vec![esc()], Some(30), vec![esc(), key('中')]),
            (b"[A", true, vec![Input::Key(Key::Up, 0)], None, vec![key('中')]),
            (b"OA", true, vec![Input::Key(Key::Up, 0)], None, vec![key('中')]),
            (b"[<0;5;7M\x1b[<0;5;7m", true, vec![Input::Mouse(Act::Press, 4, 6), Input::Mouse(Act::Release, 4, 6)], None, vec![key('中')]),
            ("[200~粘贴的字😀\x1b[201~".as_bytes(), true, vec![Input::Paste("粘贴的字😀".into())], None, vec![key('中')]),
            // 没到点：三段拆开的方向键（ESC、`[`、`A` 各一次读到）仍是一个键；`O` 等下文。
            (b"[", false, vec![], None, vec![]),
            (b"O", false, vec![], Some(30), vec![]),
        ] {
            let (mut d, mut got) = (Decoder::default(), Vec::new());
            d.feed(b"\x1b", &mut |i| got.push(i));
            assert_eq!(d.take(Some(bytes), due, &mut |i| got.push(i)), wait, "{:?}", String::from_utf8_lossy(bytes));
            assert_eq!(got, want, "{:?}，到点了：{due}", String::from_utf8_lossy(bytes));
            // 再下一个键不被吞：到点的先到点，再来一个字。
            got.clear();
            if due {
                d.take(None, true, &mut |i| got.push(i));
                d.take(Some("中".as_bytes()), false, &mut |i| got.push(i));
                assert_eq!(got, next, "{:?} 以后", String::from_utf8_lossy(bytes));
            } else {
                d.take(Some(b"A"), false, &mut |i| got.push(i));
                assert_eq!(got, [Input::Key(Key::Up, 0)]);
            }
        }
    }

    /// 开着 kitty 协议（等 1 秒）、到点了，同一批来的是单个的 `[`、`O`：三段拆开送来的方向键还是一个键，不是 Esc 加两个字。
    /// 别的字节照旧先交出 Esc。
    #[test]
    fn with_the_kitty_protocol_a_lone_bracket_at_the_deadline_continues_the_sequence() {
        let _back = opt::Back;
        let begin = || {
            let mut d = Decoder::default();
            d.feed(b"\x1b[?1u\x1b", &mut |_| {});
            assert_eq!(d.held(), Some(1000));
            d
        };
        for (mid, wait) in [(&b"["[..], None), (b"O", Some(1000))] {
            let (mut d, mut got) = (begin(), Vec::new());
            assert_eq!(d.take(Some(mid), true, &mut |i| got.push(i)), wait);
            d.take(Some(b"A"), false, &mut |i| got.push(i));
            assert_eq!(got, [Input::Key(Key::Up, 0)], "{:?}", String::from_utf8_lossy(mid));
        }
        let (mut d, mut got) = (begin(), Vec::new());
        d.take(Some("中".as_bytes()), true, &mut |i| got.push(i));
        assert_eq!(got, [Input::Key(Key::Esc, 0), Input::Key(Key::Char('中'), 0)]);
    }

    /// 不认括号粘贴的终端：粘进来的几行像按键一样来，换行就是回车。一批里回车后面还有别的，整段是一次粘贴；人单独按的回车马上就是回车。
    #[test]
    fn lines_that_come_in_one_go_are_a_paste_and_never_enter() {
        use Input::{Key as K, Paste as P};
        let (key, enter) = (|c| K(Key::Char(c), 0), || K(Key::Enter, 0));
        let words = |s: &str| s.chars().map(|c| K(Key::Char(c), 0)).collect::<Vec<_>>();
        let long = "sk-一个密钥，结尾是中文和表情😀";
        for (sent, now, late) in [
            // 几行：留着，等一会儿没有下文了整段交出去，末尾的换行也在里面。
            ("第一行\r第二行😀\r", vec![], vec![P("第一行\r第二行😀\r".into())]),
            ("第一行\n第二行😀", vec![], vec![P("第一行\n第二行😀".into())]),
            ("a\r\r", vec![], vec![P("a\r\r".into())]),
            // 字后面一个回车：等一会儿，没有下文就照按键。
            ("好😀\r", vec![], vec![key('好'), key('😀'), enter()]),
            // 人打不出来的一长串：当场是粘贴；最后的回车还是回车。
            (long, vec![P(long.into())], vec![]),
            (&*[long, "\r"].concat(), vec![], vec![P(long.into()), enter()]),
            // 按住一个键、打得快的几个字、打头的回车：马上照按键。
            (&*"字".repeat(40), words(&"字".repeat(40)), vec![]),
            ("十五个字以内的一句话😀", words("十五个字以内的一句话😀"), vec![]),
            ("\r\r", vec![enter(), enter()], vec![]),
            ("\r好", vec![enter(), key('好')], vec![]),
            ("\r好\r的😀", vec![enter()], vec![P("好\r的😀".into())]),
            // 后面跟着别的键、鼠标：不会再有下文，马上交。
            ("好\r\x1b[A", vec![key('好'), enter(), K(Key::Up, 0)], vec![]),
            ("甲\r乙😀\x1b[<35;5;7M", vec![P("甲\r乙😀".into()), Input::Mouse(Act::Move, 4, 6)], vec![]),
            ("\x1b[<35;5;7M甲\r乙😀", vec![Input::Mouse(Act::Move, 4, 6)], vec![P("甲\r乙😀".into())]),
        ] {
            let (mut d, mut got) = (Decoder::default(), Vec::new());
            let wait = d.take(Some(sent.as_bytes()), false, &mut |i| got.push(i));
            assert_eq!((&got, wait), (&now, (!late.is_empty()).then_some(40)), "{sent:?}");
            got.clear();
            assert_eq!(d.take(None, true, &mut |i| got.push(i)), None);
            assert_eq!(got, late, "{sent:?} 到点以后");
            // 过后人按的回车马上就是回车。
            got.clear();
            d.typed = 0;
            assert_eq!((d.take(Some(b"\r"), false, &mut |i| got.push(i)), &got[..]), (None, &[enter()][..]), "{sent:?} 以后的回车");
        }
    }

    /// 一次粘贴分几段送来，从哪里断开都不会有一行被当成一句发出去，字一个不少。
    #[test]
    fn a_paste_cut_anywhere_never_sends_a_line() {
        let _back = opt::Back;
        opt::PASTE_GAP_MS.set(1000);
        // 后一段没有换行：不用等，可断在半个字上的，那半个要留着。
        let samples = ["头一行，中文\r\tif x {\r\r}\r结尾是中文😀\r", "一行长的字，没有换行，超过十六个字，结尾是中文和表情😀"];
        let check = |all: &str, parts: &[&[u8]], late: bool| {
            let (mut d, mut text) = (Decoder::default(), String::new());
            let mut on = |i| match i {
                Input::Key(Key::Char(c), 0) => text.push(c),
                Input::Key(Key::Tab, 0) => text.push('\t'),
                Input::Paste(s) => text.push_str(&s),
                other => panic!("{other:?}，{parts:?}"),
            };
            for p in parts {
                // 循环忙过了时限，到点和下一段同一批来：还是同一次粘贴。
                d.take(Some(p), late, &mut on);
            }
            d.take(None, true, &mut on);
            assert_eq!(text, all, "{parts:?}");
        };
        for (all, late) in samples.iter().flat_map(|s| [(s, false), (s, true)]) {
            let bytes = all.as_bytes();
            for i in 1..bytes.len() {
                for j in i + 1..bytes.len() {
                    check(all, &[&bytes[..i], &bytes[i..j], &bytes[j..]], late);
                }
            }
            // 串口那样一个字节一个字节来的。
            check(all, &bytes.chunks(1).collect::<Vec<_>>(), late);
        }
        // 几行的，断在半个字上又隔久了：先交出前面的，那个字也不丢。
        let (mut d, mut text) = (Decoder::default(), String::new());
        let mut on = |i| match i {
            Input::Key(Key::Char(c), 0) => text.push(c),
            Input::Paste(s) => text.push_str(&s),
            other => panic!("{other:?}"),
        };
        for part in [&b"a\rb\xf0\x9f"[..], b"\x98\x80"] {
            d.take(Some(part), false, &mut on);
            d.take(None, true, &mut on);
        }
        assert_eq!(text, "a\rb😀");
    }

    /// 没有标记的粘贴一样有上限，收的时候不跟着涨；很长的一行分几段来，也是一次粘贴，后面单独来的回车是回车。
    #[test]
    fn a_long_paste_without_marks_is_one_paste_and_has_the_same_limit() {
        let chunk = "粘贴的字，结尾是中文😀\r".repeat(200);
        let (mut d, mut got) = (Decoder::default(), Vec::new());
        for _ in 0..3 * paste_max() / chunk.len() {
            d.take(Some(chunk.as_bytes()), false, &mut |i| got.push(i));
            assert!(d.pend.len() <= paste_max() + chunk.len());
        }
        d.take(None, true, &mut |i| got.push(i));
        assert!(got == [Input::PasteTooBig], "交出了 {} 个", got.len());
        got.clear();
        let line = "一行很长的字😀".repeat(1000);
        for part in line.as_bytes().chunks(4096).chain([&b"\r"[..]]) {
            assert_eq!(d.take(Some(part), false, &mut |i| got.push(i)), Some(40));
        }
        d.take(None, true, &mut |i| got.push(i));
        assert!(got == [Input::Paste(line), Input::Key(Key::Enter, 0)], "交出了 {} 个", got.len());
    }

    /// 终端答了 kitty 协议的询问，可标记里「消除歧义」那一位没置上（`CSI ? 0 u`）：Esc 仍是裸的 ESC，照没开协议的 30 毫秒等。
    #[test]
    fn a_kitty_reply_without_disambiguate_is_not_the_protocol() {
        let _back = opt::Back;
        for (reply, want) in [(&b"\x1b[?0u"[..], 30), (b"\x1b[?1u", 1000), (b"\x1b[?31u", 1000), (b"\x1b[?30u", 30), (b"\x1b[?u", 30)] {
            let mut d = Decoder::default();
            d.feed(reply, &mut |_| {});
            d.feed(b"\x1b", &mut |_| {});
            assert_eq!(d.held(), Some(want), "{}", String::from_utf8_lossy(reply));
        }
        // 先答了开着、后来又答没开（挂起回来重进界面时会再问一次）：照后一次
        let mut d = Decoder::default();
        d.feed(b"\x1b[?1u\x1b[?0u\x1b", &mut |_| {});
        assert_eq!(d.held(), Some(30));
    }
}
