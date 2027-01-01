//! 装在 shell 里的脚本调的几条：`mi shellhook script` 印脚本，`say` 说一句话、把回答画在提示符下面，
//! `report` 画后台的事有了什么结果，`paste` 读剪贴板（见 [`paste`]），`tui` 在这个终端的会话里打开全屏界面。
//! 给人用的 `install`、`uninstall`、`status` 在配置程序里，这里只换过去运行。属于 head 层。

use crate::base::split::lean;
use std::ffi::CString;
use std::path::PathBuf;

use super::env;
use super::line::{self, bad, die, leave};
use super::tui::app::{self, held_up, under};
use super::tui::geo::{self, Geo};
use super::tui::input::Input;
use super::tui::screen::Screen;
use super::tui::style::Line;
use super::tui::term::{self, CTRL, Decoder, Key, Term};
use super::tui::timeline::View;
use super::tui::{keys, menu, opt, text, theme, tx, words};
use crate::base::ev::{self, Event, Loop};
use crate::base::opt as base_opt;
use crate::base::split::{self, apart};
use crate::base::{disk, door, fmt, fsx, sys};
use crate::core::acp::{Said, StopReason, Update};
use crate::core::{Core, SessionId};

mod paste;

pub const T_KEYS: u32 = 1;
pub const T_ESC: u32 = 2;
const T_FRAME: u32 = 3;
const T_TICK: u32 = 4;
/// 等着画完的那一头有事。
pub const T_FRONT: u32 = 5;
/// 在后台等着时：有人来连；那个 shell 退出了。
const T_DOOR: u32 = 6;
const T_SHELL: u32 = 7;
/// 看一眼那个 shell 还在不在，见 [`Talk::born`]。
const T_LOOK: u32 = 8;
const HUP: u32 = ev::SIGNAL | sys::SIGHUP as u32;

/// 三种 shell，先后同 [`hook`]。
pub const SHELLS: &str = "bash\nzsh\nfish\n";
pub const FISH: usize = 2;

/// 脚本去掉整行的注释、缩进和空行，交回还剩多长：它在程序里、在每个 shell 的内存里各占一份。
const fn squeeze<const N: usize>(src: &[u8]) -> ([u8; N], usize) {
    let (mut out, mut n, mut i) = ([0; N], 0, 0);
    while i < N {
        let note = src[i] == b'#' || src[i] == b'\n';
        while i < N && src[i] == b' ' {
            i += 1;
        }
        let note = note || i < N && src[i] == b'#';
        while i < N {
            if !note {
                out[n] = src[i];
                n += 1;
            }
            i += 1;
            if src[i - 1] == b'\n' {
                break;
            }
        }
    }
    (out, n)
}

macro_rules! hook {
    ($path:literal) => {{
        const SRC: &[u8] = include_bytes!($path);
        const LEFT: &([u8; SRC.len()], usize) = &squeeze(SRC);
        apart!("cold", match core::str::from_utf8(LEFT.0.split_at(LEFT.1).0) {
            Ok(s) => s,
            Err(_) => panic!(),
        })
    }};
}

/// 这种 shell 的脚本：开头两处 `@` 填程序在哪、会话编号。
fn hook(shell: usize) -> &'static str {
    match shell {
        0 => hook!("shell/hook.bash"),
        1 => hook!("shell/hook.zsh"),
        _ => hook!("shell/hook.fish"),
    }
}

/// 几条的选项；后面两个没有值。
const OPTIONS: &str = apart!("cold", "--shell\n--program\n--session\n--pid\n--no-keys\n--command\n");
const SHELL: usize = 0;
const PROGRAM: usize = 1;
const SESSION: usize = 2;
const PID: usize = 3;
const MUTE: usize = 4;
const COMMAND: usize = 5;
/// 交给留在后台的那个进程的一个字节：不来说话，只要它把会话让给这里打开的全屏界面。别的两位是不读键盘、只来画，见 [`say`]。
const YIELD: u8 = 4;
/// 不是 `script` 的，这一个带的是还没有说话就选好的几样（[`Core::picked`]），见 `hook.zsh` 的 `__mi_agent_call`。
const PICKS: usize = PROGRAM;

/// `mi shellhook …`，`list` 是后面的几个词。只有 `tui` 回来：照交回的打开全屏界面。
#[cold]
#[inline(never)]
pub fn run(list: &[String]) -> line::Args<'_> {
    let [what, rest @ ..] = list else { configure("shellhook", list) };
    // 旧版的脚本每一次都先带上它：这个终端是升级以前开的。退出码是 1：它拿写成几行的话来问是不是命令，别的数它都当命令，会一行一行执行。
    if what == "--hook" {
        leave(1, &[tx::OLD_HOOK.get()]);
    }
    if !matches!(what.as_str(), "script" | "say" | "report" | "paste" | "tui") {
        configure("shellhook", list);
    }
    let (mut vals, mut args) = ([""; 6], rest.iter());
    while let Some(arg) = args.next() {
        let val = match base_opt::index(OPTIONS, b'\n', arg) {
            Some(k @ (MUTE | COMMAND)) => Some((k, " ")),
            k => k.zip(args.next().map(|s| &**s)),
        };
        // 脚本是开终端的时候印的，程序后来换成了别的版本。
        let Some((k, val)) = val else { die(&[tx::OLD_HOOK.get()]) };
        vals[k] = val;
    }
    match what.as_str() {
        "script" => script(&vals),
        "tui" => {
            // 留在后台的那个进程先答应把会话让出来，见 [`Talk::let_in`]。
            drop(door::dial(&place(vals[SESSION])).filter(#[cold] |p| door::hand_over(sys::raw(p), YIELD)));
            line::Args::shell(vals[SESSION], vals[PICKS])
        }
        "paste" => paste::run(!vals[COMMAND].is_empty(), base_opt::index(SHELLS, b'\n', vals[SHELL]).unwrap_or(0)),
        _ => say(&vals, what == "report"),
    }
}

/// 一句话是斜杠命令，和全屏界面里一样认：后面多写了字的是一句话，见 [`menu::asked`]。`/edit` 后面写着字的换掉上一句，见 [`Talk::amend`]。
#[cold]
fn orders(said: &str) -> bool {
    menu::asked(said.trim(), false).is_some()
}

/// 编号是 `id` 的那个终端，留在后台的进程在哪里等。
#[lean]
fn place(id: &str) -> PathBuf {
    let mut name = String::new();
    // 只用编号的末一段，都是随机的：套接字的路径在 Linux 上最多 107 个字节，macOS 上 103 个，家目录长的就放不下了。
    fmt::put(&mut name, &[concat!(home!(), "-"), id.rsplit('-').next().unwrap_or(""), ".sock"]);
    env::runtime_dir().map(|d| d.join(&*name)).unwrap_or_default()
}

/// 和本程序放在一起的配置程序。
#[cold]
pub fn configurator() -> PathBuf {
    env::sibling(concat!(own!(), "-config"))
}

/// 给人用的几条和 `mi config`：换成配置程序去运行，前面的词是 `first`（可以没有），后面的照旧。
#[lean]
pub fn configure(first: &str, list: &[String]) -> ! {
    let exe = configurator();
    let args: Vec<CString> = core::iter::once(first).filter(|a| !a.is_empty()).chain(list.iter().map(|a| &**a)).filter_map(|a| CString::new(a.as_bytes()).ok()).collect();
    if let Ok(prog) = CString::new(exe.as_os_str().as_encoded_bytes()) {
        sys::become_program(&prog, &args);
    }
    let mut said = String::new();
    tx::WHERE_CONFIGURATOR.put(&[fmt::Arg::S(&exe.parent().unwrap_or(&exe).to_string_lossy())], &mut said);
    leave(1, &[&said])
}

/// `mi mcp …`：换成旁边的 `mi-mcp` 去办，参数原样；换不成的说是哪一个、为什么。
#[lean]
pub fn servers(list: &[String]) -> ! {
    let (exe, why) = super::tool::beside(&[], list);
    leave(1, &[&exe.to_string_lossy(), ": ", words::os(&fsx::strerror(why))])
}

/// 写成这种 shell 里的一个词。
#[lean]
pub fn quote(shell: usize, s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        match (shell, c) {
            (FISH, '\'' | '\\') => out.push('\\'),
            (_, '\'') => out.push_str("'\\'"),
            _ => {}
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// 装在启动文件里的那一行运行的：印脚本，前面是程序在哪和一个新的会话编号。
#[lean]
fn script(vals: &[&str; 6]) -> ! {
    let Some(shell) = base_opt::index(SHELLS, b'\n', vals[SHELL]) else { bad(tx::NO_VALUE, "--shell") };
    let (mut id, mut out) = (String::new(), String::new());
    fmt::uuid_v7(&mut id);
    for (text, val) in hook(shell).splitn(3, '@').zip([&*quote(shell, vals[PROGRAM]), &id, ""]) {
        fmt::put(&mut out, &[text, val]);
    }
    sys::write_all(sys::STDOUT, out.as_bytes());
    leave(0, &[])
}

/// 从标准输入读来的一句话；不是 UTF-8 的字节换成 `\u{fffd}`。在这个 shell 里贴过东西的，后面接着贴过的每一块，各用 NUL 隔开（见 [`paste`]）：
/// 只留下话里还写着的，`all` 是都留下。
#[lean]
fn heard(all: bool) -> Vec<String> {
    let (mut got, mut part, mut buf) = (Vec::<String>::new(), Vec::new(), [0; 4096]);
    loop {
        // 一句话有多长有限制，块在贴的时候已经看过。
        let n = line::stdin(if got.is_empty() { part.len() } else { 0 }, &mut buf);
        for (i, s) in buf[..n].split(|&b| b == 0).enumerate() {
            if i > 0 {
                keep(&mut got, &mut part, all);
            }
            part.extend_from_slice(s);
        }
        if n == 0 {
            keep(&mut got, &mut part, all);
            return got;
        }
    }
}

/// [`heard`] 读完了一段。
#[lean]
fn keep(got: &mut Vec<String>, part: &mut Vec<u8>, all: bool) {
    let s = String::from_utf8_lossy(&core::mem::take(part)).into_owned();
    if all || got.first().is_none_or(#[cold] |said| paste::within(said, &s)) {
        got.push(s);
    }
}

/// 在 shell 里说一句话，等 AI 答完。`report` 是去画后台的事有了什么结果，没有进程在后台等着就什么都不做。
///
/// 在画的不是 shell 起的那个进程：它分出一个就退出，脚本等的是交回提前敲的字的那根管道关上。分出来的脱开了终端，有后台命令、有约好的时间就留下，
/// 这个终端的下一句话由它接着办。不读键盘的没有那根管道，shell 起的那个一直等到画完。
#[lean]
fn say(vals: &[&str; 6], report: bool) -> ! {
    let keys = vals[MUTE].is_empty();
    if !sys::tty(sys::STDERR) {
        die(&[tx::NOT_TTY.get()]);
    }
    let path = place(vals[SESSION]);
    if let Some(peer) = door::dial(&path).filter(|p| door::hand_over(sys::raw(p), keys as u8 | (report as u8) << 1)) {
        // 只要它的处理函数，循环用不着。
        Loop::new().signals(&[sys::SIGINT]);
        attend(Some(peer), keys);
    }
    if report {
        leave(0, &[]);
    }
    let said = heard(false);
    let back = door::face_tty();
    let Some(mut term) = Term::open() else { die(&[tx::NOT_TTY.get()]) };
    theme::inline();
    let mut at = keys::Lines::default();
    let mut core = Core::open(&mut env::host, &mut at.taker());
    at.settle(core.bad_config_mut());
    core.hosts = true;
    let mut lp = Loop::new();
    if !term::signals(&mut lp) {
        die(&[tx::NO_SIGNALS.get()]);
    }
    if core.no_file() {
        line::left_behind(concat!(own!(), ": "));
    }
    if core.fresh() {
        guide(&mut core, &mut lp, &mut term);
    }
    words::SETTINGS.store(1, core::sync::atomic::Ordering::Relaxed);
    line::tell_bad_config(&core);
    let (mine, front) = door::pair();
    #[cfg(not(any(target_os = "macos", target_os = "android")))]
    let shell_ends = door::part();
    #[cfg(any(target_os = "macos", target_os = "android"))]
    let shell_ends = super::heap::part();
    if shell_ends {
        drop(mine);
        attend(front, keys);
    }
    drop(front);
    let pid = fmt::parse_u64(vals[PID]).unwrap_or(0) as u32;
    let mut slot = Some(Talk::open(core, lp, term, (back, keys), mine.filter(|_| !keys), path, pid, [SESSION, PICKS].map(|k| vals[k])));
    let mut said = Some(said);
    let bare = loop {
        let mut there = said.as_mut().is_none_or(#[cold] |s| slot.as_mut().is_some_and(|t| t.greet(s)));
        if let Some(typed) = said.take_if(#[cold] |s| there && orders(&s[0])) {
            there = Talk::obey(&mut slot, typed);
        }
        let Some(talk) = &mut slot else { break false };
        if there && talk.visit(said) {
            break true;
        }
        match talk.stand_by(pid) {
            Some(next) => said = next,
            None => break false,
        }
    };
    part(&mut slot, bare);
    leave(0, &[])
}

/// 走以前收尾，`bare` 是会话里什么都没有留下。取走 [`Talk`] 的栈在这里，不在 [`say`] 那里：答着话时一直占着。
#[cold]
#[inline(never)]
fn part(slot: &mut Option<Talk>, bare: bool) {
    let Some(mut talk) = slot.take() else { return };
    // 先放开会话，再撤掉等人来连的地方：这时来连的，看到这里退出了就自己接着办。
    if bare {
        talk.core.set_down(&mut talk.lp);
        talk.core.discard(talk.sid);
    } else {
        // 关了终端还没有做完的，和关掉窗口一样，下次打开接着做。
        talk.core.halt(talk.sid, &mut talk.lp);
        drop(talk.core);
        disk::wait();
    }
    let _ = std::fs::remove_file(&talk.path);
}

/// 画的事交给别的进程了。提前敲的字由它交回的，马上退出；不然等到画完。
#[cold]
fn attend(peer: Option<sys::Pipe>, keys: bool) -> ! {
    peer.iter().filter(|_| !keys).for_each(door::attend);
    leave(0, &[])
}

/// 一家供应商都没有：问要不要配置，要的开首次引导，走完接着说那句话；不要的不回来。
#[lean]
fn guide(core: &mut Core, lp: &mut Loop, term: &mut Term) {
    let mut said = String::new();
    for i in 0..tx::HOOK_ASK.len() {
        fmt::put(&mut said, &[if i == 3 { "\n" } else { "" }, tx::HOOK_ASK.at(i).get(), "\n"]);
    }
    term::write_all(said.as_bytes());
    term.below(true);
    term.enter();
    // 看到这句话以前敲的不算回答。
    term.forget_keys();
    let mut key = [0; 64];
    // 换了窗口大小、被停住又接着跑，也会打断它，那不是回答。
    while sys::ready(sys::STDIN, false, -1) < 0 && ev::stopping() == 0 {}
    let go = ev::stopping() == 0 && term::read(&mut key) == 1 && key[0] == b'\r';
    term.leave();
    if !go {
        leave(5, &[]);
    }
    let exe = CString::new(configurator().into_os_string().into_encoded_bytes()).unwrap_or_default();
    term::watch(lp, T_KEYS, false);
    let Some(mut child) = sys::lend(&exe, &[], &core.pin()) else { leave(1, &[tx::NO_CONFIGURATOR.get()]) };
    child.wait(0);
    term::watch(lp, T_KEYS, true);
    lp.set(sys::STDIN, T_KEYS, 0);
    ev::forget_stop();
    reread(core);
    if core.fresh() {
        leave(5, &[]);
    }
}

/// 照现在的配置文件重读。
#[lean]
fn reread(core: &mut Core) {
    base_opt::reset(&opt::TABLE);
    let mut at = keys::Lines::default();
    core.reload(&mut env::host, &mut at.taker());
    at.settle(core.bad_config_mut());
}

/// 这一批事件里敲的键；后一个是终端关了：读到的总是空的，不接着读。
#[cold]
#[inline(never)]
pub fn keyed(events: &[Event], dec: &mut Decoder, buf: &mut [u8], lp: &mut Loop) -> (Vec<term::Input>, bool) {
    let (mut got, mut end) = (Vec::new(), false);
    let mut read = |buf: &mut [u8]| {
        let n = term::read(buf);
        end = n == 0;
        n
    };
    match dec.batch(events, (T_KEYS, T_ESC), buf, &mut read, &mut |i| got.push(i)) {
        Some(Some(ms)) => lp.timer(ms, T_ESC),
        Some(None) => lp.timer_del(T_ESC),
        None => {}
    }
    if end {
        lp.set(sys::STDIN, T_KEYS, 0);
    }
    (got, end)
}

/// 核心的一件事里，画在提示符下面用得着的，见 [`hear`]。
#[derive(Default)]
pub struct Heard {
    pub dirty: bool,
    /// 结束了的一轮：哪个会话，是不是被打断的，出了什么错。
    pub end: Option<(SessionId, bool, String)>,
    /// 默认多模态模型没有看成图的，见 [`words::unseen`]。
    pub unread: String,
}

/// 核心的一件事，画在 `view` 里。
#[cold]
#[inline(never)]
pub fn hear(core: &mut Core, lp: &mut Loop, view: &mut View, e: Event, out: &mut Heard) {
    core.on_event(e, lp, &mut #[cold] |s, u| {
        let mine = s == view.sid;
        if let Update::TurnEnd { stop, error } = u
            && (mine || out.end.is_none())
        {
            out.end = Some((s, *stop == StopReason::Cancelled, error.unwrap_or_default().to_owned()));
        }
        if !mine {
            return;
        }
        out.dirty |= view.update(u).0;
        if let Update::Unseen { message } = u {
            words::unseen(message, &mut out.unread);
        }
    });
}

/// 这个终端里的对话。
struct Talk {
    core: Core,
    lp: Loop,
    sid: SessionId,
    view: View,
    scr: Screen,
    size: (u16, u16),
    line: Line,
    input: Input,
    term: Term,
    /// 提前敲的字往哪里交；读不读键盘，不读的不交。
    back: sys::Fd,
    keys: bool,
    /// 不读键盘时一直等着画完的那个进程：它收到的信号从这里来，它没有了读到头。
    front: Option<sys::Pipe>,
    /// 留在后台时在这里等下一句话；没有的，不能留在后台。
    door: Option<sys::Pipe>,
    /// 来说话的那边的环境变量，正用着的一份。
    env: door::Env,
    /// 那个 shell 退出了就读得到。
    shell: Option<sys::Pipe>,
    /// 脚本记着的会话编号，和还没有说话就选好的几样（[`Core::picked`]）；留在后台时在哪里等。
    own: [String; 2],
    path: PathBuf,
    /// 接着画的是斜杠命令开的，从哪里画起已经定了。
    led: bool,
    /// 转圈字走到第几格；要重画；上一帧是什么时候画的。
    frame: usize,
    dirty: bool,
    drawn: u64,
    /// 按过 Ctrl+C 了，再按一次就不等它停下。
    cut: bool,
    /// 终端没了，或者那边不等了：不再画。
    gone: bool,
    /// 答完了；真的是被打断的。
    over: Option<bool>,
    /// 那个 shell 是什么时候起的。Android 11 以前没有描述符可以等它退出，隔几秒看一次。
    #[cfg(target_os = "android")]
    born: Option<u64>,
    /// 出的错。
    why: String,
    /// 默认多模态模型没有看成图的，见 [`words::unseen`]：答完了再说。
    unread: String,
    /// 没送出去、又放不回命令行的几条，见 [`Input::accept`]。
    rest: Vec<Said>,
}

impl Talk {
    /// `front` 是一直等着的那个进程，见 [`Talk::front`]；`own` 见 [`Talk::own`]。不内联：[`say`] 的栈上不用另外空着一份，答着话时一直占着。
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn open(core: Core, lp: Loop, term: Term, (back, keys): (sys::Fd, bool), front: Option<sys::Pipe>, path: PathBuf, pid: u32, own: [&str; 2]) -> Talk {
        let _ = fsx::mkdir_p(path.parent().unwrap_or(&path));
        // 这个进程里只开一个会话，总是头一个。
        let (sid, door) = (SessionId::default(), door::listen(&path));
        Talk { core, lp, sid, view: View::new(sid), scr: Screen::default(), size: Term::size(), line: Line::new(), input: Input::default(), term, back, keys, front, door, env: Default::default(), shell: door::farewell(pid), #[cfg(target_os = "android")] born: door::born(pid), own: own.map(String::from), path, led: false, frame: 0, dirty: true, drawn: 0, cut: false, gone: false, over: None, why: String::new(), unread: String::new(), rest: Vec::new() }
    }

    /// 画一趟：说 `said`，没有话的接着画后台的事，直到答完；然后把终端还给 shell。交回这个会话里是不是什么都没有留下：头一句话什么都没做就撤回了。
    #[cold]
    #[inline(never)]
    fn visit(&mut self, said: Option<Vec<String>>) -> bool {
        self.term.below(self.keys);
        self.term.enter();
        (self.cut, self.gone, self.over, self.dirty) = (false, false, None, true);
        self.why.clear();
        let mut fresh = false;
        if let Some(said) = said {
            fresh = self.core.log(self.sid).len() == 0;
            self.view.below(&self.core, true);
            self.send(paste::unfold(said));
        } else {
            if !core::mem::take(&mut self.led) {
                self.view.below(&self.core, false);
            }
            // 后台那一轮已经做完了的，画一帧就好。只剩摘要在记的，记完不报结束：等它的话就一直等下去，不退出，也不让别人开这个会话。
            self.over = Some(false).filter(|_| !self.core.busy(self.sid) || self.core.filing(self.sid));
        }
        if self.over.is_none() || self.view.unseen() {
            (self.size, self.scr) = (Term::size(), Screen::default());
            self.scr.below(self.size.0);
            if self.keys {
                self.lp.set(sys::STDIN, T_KEYS, ev::READ);
            }
            let (fd, how) = self.front();
            self.lp.set(fd, T_FRONT, how);
            self.lp.timer(opt::TICK_MS.get() as u64, T_TICK);
            // 画过头一帧才放：宽度是新的，要用起来时的那一段重排。说话以前用过的少用的代码也放掉，答的时候只用到几片。
            self.draw(false);
            split::settled();
            split::rest();
            self.run();
            if !self.gone {
                let rows = self.draw(true);
                self.scr.leave(rows);
                self.scr.flush(None);
            }
            self.lp.del(sys::STDIN);
            self.lp.del(fd);
            [T_ESC, T_FRAME, T_TICK].iter().for_each(|&t| self.lp.timer_del(t));
        }
        self.term.leave();
        let left = self.input.take_in(self.core.id(self.sid)).unwrap_or_default();
        self.put(&left.text);
        // 什么都还没做就打断了的：撤回这一句，头一句的连会话一起删掉。
        let bare = self.over == Some(true) && self.core.withdraw(self.sid, &mut self.lp).is_some() && fresh;
        let unread = core::mem::take(&mut self.unread);
        let why = if self.view.unsaid() { core::mem::take(&mut self.why) } else { self.core.looked().unwrap_or_default() };
        self.let_go(if why.is_empty() { &unread } else { &why });
        bare
    }

    /// 来说 `said` 了：接上会话，看说不说得了。说不了的写明原因，原话退回命令行，交回 false。
    #[lean]
    fn greet(&mut self, said: &mut [String]) -> bool {
        self.term.below(self.keys);
        self.term.enter();
        let why = match self.arrive().and_then(#[cold] |()| if orders(&said[0]) { Ok(()) } else { self.amend(&mut said[0]) }) {
            Ok(()) => return true,
            Err(why) => why,
        };
        self.term.leave();
        // 话里开头就有 `\x1f` 的，不能当成 [`Talk::obey`] 交回的编号。
        self.put(said[0].trim_start_matches('\x1f'));
        self.let_go(&why);
        false
    }

    /// 要说的是 `said`。`/edit` 后面写着字的，撤掉上一句，留下那些字；它们又是一条命令的，只有 `/loop` 也撤，见 [`app::amend`]。现在说不了话、
    /// 没有撤成的交回原因，什么都不动。
    #[lean]
    fn amend(&mut self, said: &mut String) -> Result<(), String> {
        let why = self.core.unready(Some(self.sid));
        if !why.is_empty() {
            return Err(why.into());
        }
        if let Some(("edit", new)) = said.trim().strip_prefix('/').map(#[cold] |t| menu::named(t, false)) {
            let at = self.core.latest(self.sid).map(#[cold] |x| x.0);
            app::amend(&mut self.core, self.sid, (new, menu::asked(new, false)), at, &mut self.lp)?;
            *said = new.to_owned();
        }
        Ok(())
    }

    /// 办提示符后面的斜杠命令。开了一轮的、有没画过的，接着由 [`Talk::visit`] 画；终端没了的交回 false。
    ///
    /// 命令要拿走核心、终端这几样，办完还回来：从 `slot` 里取走再放回。[`Talk`] 有 4 kB，按值交来交去，平常说话时 [`say`] 的栈上也要空着一份。
    #[lean]
    fn obey(slot: &mut Option<Talk>, said: Vec<String>) -> bool {
        let Some(mut me) = slot.take() else { return false };
        let said = paste::unfold(said);
        let name = menu::asked(said.text.trim(), false);
        me.view.under(&me.core, false, true);
        let (back, stays) = (me.back, me.door.is_some());
        let Talk { core, lp, term, view, .. } = me;
        let d = under::obey(core, lp, term, view, &said, name, back, stays);
        let mut t = Talk { core: d.core, lp: d.lp, term: d.term, view: d.view, input: d.input, gone: d.gone, led: true, ..me };
        t.sid = t.view.sid;
        let now = [t.core.id(t.sid).to_owned(), t.core.picked(t.sid)];
        let mut head = String::new();
        fmt::put(&mut head, &["\x1f", &now[0], "\x1f", &now[1], "\x1f"]);
        t.put(&head);
        if now[0] != t.own[0] {
            // 换了会话：以后来连的照新的编号找。
            let _ = std::fs::remove_file(&t.path);
            t.path = place(&now[0]);
            t.door = door::listen(&t.path);
        }
        t.own = now;
        if t.input.puts_by() {
            t.leave_out();
        }
        if name == Some("edit") && !t.input.is_empty() {
            t.put("/edit ");
        }
        if t.gone {
            t.term.leave();
            t.let_go("");
        }
        let there = !t.gone;
        // 原来的已经取走了，是空的。直接赋值会另外编出一份析构整个 [`Talk`] 的代码。
        core::mem::forget(slot.replace(t));
        there
    }

    /// 接着这个终端的会话，在 shell 现在的目录里办。
    #[lean]
    fn arrive(&mut self) -> Result<(), String> {
        let cwd = std::env::current_dir().map_err(|_| tx::NO_CWD.get())?;
        self.sid = self.core.rejoin((&self.own[0], &self.own[1]), &cwd, &mut self.lp)?;
        if self.door.is_none() {
            self.core.single_turn(self.sid, 0);
        }
        // 日志大的，扫完了才说。
        let (mut events, mut why) = (Vec::new(), None);
        while self.core.loading(self.sid) {
            events.clear();
            self.lp.wait(&mut events);
            events.iter().for_each(#[cold] |&e| {
                self.core.on_event(e, &mut self.lp, &mut #[cold] |_, u| {
                    if let Update::TurnEnd { error: Some(e), .. } = u {
                        why = Some(e.to_string());
                    }
                })
            });
            // 读不下去的不会再有动静。
            if let Some(why) = why {
                return Err(why);
            }
        }
        let from = self.core.replaced(self.sid);
        if !from.is_empty() {
            line::note(concat!(own!(), ": "), &[&line::replaced(&self.core, &from, self.sid)]);
        }
        // 还没有说过话、选好的预设后来删掉了。
        let (picked, now) = (self.own[1].rsplit('\t').next().unwrap_or_default(), self.core.preset(self.sid));
        if !picked.is_empty() && picked != now && self.core.log(self.sid).len() == 0 {
            let mut said = String::new();
            tx::NO_PRESET.put(&[fmt::Arg::S(picked)], &mut said);
            said.push_str(words::sep());
            tx::PRESET_NOW.put(&[fmt::Arg::S(words::preset(&now))], &mut said);
            line::note(concat!(own!(), ": "), &[&said]);
        }
        if self.core.still_thinks(self.sid) {
            line::note(concat!(own!(), ": "), &[tx::ALWAYS_THINKS.get()]);
        }
        Ok(())
    }

    /// 字交回命令行。
    #[cold]
    fn put(&self, text: &str) {
        if self.keys {
            sys::write_all(self.back, text.as_bytes());
        }
    }

    /// 放不回命令行的几条：命令行上没有 ↑ 可以翻到它们，全文写出来。
    #[lean]
    fn left_out(&mut self) {
        for s in core::mem::take(&mut self.rest) {
            let mut who = [concat!(own!(), ": "), tx::LEFT_OUT.get(), if s.bang { "!" } else { "" }].concat();
            for l in s.text.split('\n') {
                line::note(&core::mem::take(&mut who), &[l]);
            }
        }
    }

    /// 斜杠命令退回来、没有放进框里的，也收着。
    #[lean]
    fn leave_out(&mut self) {
        self.rest = self.input.put_out();
    }

    /// 没送出去的几条退回来：放得进框的放进去，答完了写回命令行；放不进去的先收着。
    #[lean]
    fn regain(&mut self, back: Vec<Said>) {
        self.rest.append(&mut self.input.accept(back));
    }

    /// 有话要说的写在回答下面，然后放开终端：shell 从这里接着走。
    #[lean]
    fn let_go(&mut self, why: &str) {
        if !self.waits() {
            self.core.leaving();
        }
        if !why.is_empty() {
            line::note(concat!(own!(), ": "), &[&words::told(why)]);
        }
        if !self.rest.is_empty() {
            self.left_out();
        }
        sys::close(self.back);
        door::step_aside();
        self.front = None;
    }

    /// 后台还有要等的（还在写的摘要、来了信才打开的几个会话也算），或者有没画出来的。会话让出去了的都没有：它的位置是空的。
    #[cold]
    fn waits(&mut self) -> bool {
        self.core.linger(self.sid, &mut self.lp) || self.core.awaits(self.sid) || self.view.unseen() || self.core.astir(true, &mut self.lp) || !self.core.retire(&mut self.lp)
    }

    /// 那边还在不在等，看哪个描述符、等什么：不读键盘的看那个进程，读的看收字的管道。
    #[cold]
    fn front(&self) -> (sys::Fd, u8) {
        self.front.as_ref().map_or((self.back, ev::GONE), |p| (sys::raw(p), ev::READ))
    }

    /// 留在后台，等后台命令、约好的时间、还在写的摘要。`pid` 那个 shell 来画的、来说话的，交回接着要说什么（见 [`Talk::visit`]）；没有要等的了、它退
    /// 出了的是 `None`。没有地方等人来连的不等：会话的锁在这里，下一句话要另起一个来说。
    #[cold]
    #[inline(never)]
    fn stand_by(&mut self, pid: u32) -> Option<Option<Vec<String>>> {
        let door = sys::raw(self.door.as_ref()?);
        let shell = self.shell.as_ref().map_or(-1, sys::raw);
        self.lp.set(door, T_DOOR, ev::READ);
        self.lp.set(shell, T_SHELL, ev::READ);
        #[cfg(target_os = "android")]
        if shell < 0 {
            self.lp.timer(0, T_LOOK);
        }
        // 要等多久不知道，用不着的两段先放掉。
        split::settled();
        split::rest();
        // 回答的时候就叫它停下的，不留。
        let (mut events, mut told, mut left, mut next) = (Vec::new(), false, ev::stopping() != 0, None);
        while next.is_none() && self.waits() {
            if left {
                break;
            }
            let busy = self.core.busy(self.sid);
            // 一开始接着做就说：shell 来了，从头画起。
            if !told && (busy && !self.core.filing(self.sid) || self.view.unseen()) {
                told = true;
                door::ring(pid);
            }
            events.clear();
            self.lp.wait(&mut events);
            for &e in &events {
                match e.token {
                    T_DOOR => next = self.let_in(door),
                    #[cfg(target_os = "android")]
                    T_LOOK if self.born.is_some() && door::born(pid) == self.born => self.lp.timer(3000, T_LOOK),
                    t if t == T_SHELL || cfg!(target_os = "android") && t == T_LOOK || term::is_quit(t) => {
                        left = true;
                        self.lp.del(shell);
                    }
                    _ => self.on_core(e),
                }
            }
        }
        self.lp.del(door);
        self.lp.del(shell);
        #[cfg(target_os = "android")]
        self.lp.timer_del(T_LOOK);
        next
    }

    /// 有人来连：终端、目录、环境变量、标准输入里的那句话都换成那边的。
    #[lean]
    fn let_in(&mut self, door: sys::Fd) -> Option<Option<Vec<String>>> {
        let peer = door::answer(door)?;
        let how = door::take_over(sys::raw(&peer), &mut self.env)?;
        // 平常没有说过看着哪个，谁要都不让；说成看着一个没有的，才让（见 `core/session/handover.rs`）。
        self.core.hold(SessionId(u32::MAX - (how == YIELD) as u32), SessionId(u32::MAX), &mut self.lp);
        if how == YIELD {
            door::step_aside();
            return None;
        }
        let said = (how & 2 == 0).then(#[cold] || heard(false));
        (self.back, self.keys) = (door::face_tty(), how & 1 != 0);
        self.front = Some(peer).filter(|_| !self.keys);
        self.term = Term::open()?;
        reread(&mut self.core);
        line::tell_bad_config(&self.core);
        Some(said)
    }

    #[cold]
    fn send(&mut self, said: Said) {
        self.core.say(self.sid, said, &mut self.lp);
        self.view.sync_core(&self.core);
        (self.dirty, self.cut) = (true, false);
    }

    /// 打断；打断过了还没有停下的，不等了。
    #[cold]
    fn interrupt(&mut self) {
        if core::mem::replace(&mut self.cut, true) {
            self.over = Some(!self.core.compacting(self.sid));
        }
        self.core.cancel(self.sid, &mut self.lp);
    }

    #[cold]
    #[inline(never)]
    fn run(&mut self) {
        let (mut events, mut buf, mut dec) = (Vec::<Event>::new(), [0; 4096], Decoder::default());
        while self.over.is_none() {
            events.clear();
            self.lp.wait(&mut events);
            let (got, end) = keyed(&events, &mut dec, &mut buf, &mut self.lp);
            if end {
                self.hang_up();
            }
            let typed = !got.is_empty();
            got.into_iter().for_each(|i| self.on_input(i));
            for &e in &events {
                match e.token {
                    T_KEYS | T_ESC | T_FRAME => {}
                    T_TICK => {
                        self.lp.timer(opt::TICK_MS.get() as u64, T_TICK);
                        self.frame += 1;
                        if self.view.thinking() {
                            self.view.touch_seg();
                        }
                        self.dirty = true;
                    }
                    // 不读键盘的，Ctrl+C 是那边收到的信号。
                    T_FRONT => {
                        let mut got = [0];
                        let n = self.front.as_ref().map_or(0, |p| sys::read(sys::raw(p), &mut got));
                        self.told(if n > 0 { ev::SIGNAL | got[0] as u32 } else { HUP });
                    }
                    t if term::is_quit(t) => self.told(t),
                    _ => self.on_core(e),
                }
            }
            if !self.dirty || self.gone || self.over.is_some() {
                continue;
            }
            // 更新来得再密，也隔一小会儿才画一帧；按键马上画。
            let (since, frame) = (fmt::mono_ms().saturating_sub(self.drawn), opt::FRAME_MS.get() as u64);
            if typed || since >= frame {
                self.lp.timer_del(T_FRAME);
                self.draw(false);
            } else {
                self.lp.timer(frame - since, T_FRAME);
            }
        }
    }

    /// 收到要停下的信号：终端没了的不再画，别的照打断的收尾。
    #[cold]
    fn told(&mut self, t: u32) {
        match t {
            HUP => self.hang_up(),
            t if term::is_quit(t) => self.interrupt(),
            _ => {}
        }
    }

    /// 终端没了、那边不等了：不再画，转到后台去；shell 也退出了的，由 [`Talk::stand_by`] 停下。
    #[cold]
    fn hang_up(&mut self) {
        self.gone = true;
        self.over = Some(false);
        self.lp.del(self.front().0);
    }

    #[lean]
    fn on_input(&mut self, input: term::Input) {
        self.dirty = true;
        match input {
            term::Input::Key(key, mods) => match (keys::act(key, mods, 0), key) {
                (Some(opt::CLEAR), _) => self.interrupt(),
                (_, Key::Enter) if mods & !CTRL == 0 => {
                    // `/stop` 当场停下；别的命令留在框里，答完回到命令行，在那里才办得了。
                    let order = menu::asked(self.input.text().trim(), false);
                    if order.is_none_or(|o| o == "stop")
                        && let Some(said) = self.input.take_in(self.core.id(self.sid))
                    {
                        if order.is_some() {
                            self.core.stop(self.sid, &mut self.lp);
                        } else {
                            self.send(said);
                        }
                    }
                    if mods != 0 && order.is_none() {
                        self.core.send_now(self.sid, &mut self.lp);
                    }
                }
                // 暂存起来的，答完就找不回来了。
                (Some(opt::STASH), _) => {}
                _ => {
                    self.input.key(key, mods, self.size.0);
                }
            },
            term::Input::Paste(s) => self.input.paste(s),
            _ => {}
        }
    }

    #[cold]
    #[inline(never)]
    fn on_core(&mut self, e: Event) {
        // 人要的压缩、压完才换的预设，做完了没有一轮结束的那一件事。
        let (folds, keeps) = (self.core.compacting(self.sid), self.core.keeping());
        let mut h = Heard { dirty: self.dirty, unread: core::mem::take(&mut self.unread), end: None };
        hear(&mut self.core, &mut self.lp, &mut self.view, e, &mut h);
        (self.dirty, self.unread) = (h.dirty, h.unread);
        self.view.sync_core(&self.core);
        // 平常不走进去：它不和答话用到的几片放在一起。
        if self.core.keeping()
            && let Some(said) = app::pick::kept(&mut self.core, self.sid)
        {
            self.unread = said;
        }
        let idle = !self.core.busy(self.sid) && !self.core.compacting(self.sid) && !self.core.keeping();
        let end = h.end.filter(#[cold] |x| x.0 == self.sid);
        if end.is_none() && !((folds || keeps) && idle) {
            return;
        }
        let (_, cancelled, why) = end.unwrap_or_default();
        // 没有压成的，日志里没有结束的那一行可画。
        if folds && !why.is_empty() {
            self.unread = why;
        } else {
            self.why = why;
        }
        let back = self.core.take_back(self.sid);
        if !back.is_empty() {
            self.regain(back);
        }
        if idle {
            // 停下的是压缩：前一轮不撤。
            self.over = Some(cancelled && !folds);
        }
    }

    /// 画一帧，交回还会变的有几行。`last` 是最后一帧：输入的那几行收掉。
    #[cold]
    #[inline(never)]
    fn draw(&mut self, last: bool) -> u16 {
        (self.dirty, self.drawn) = (false, fmt::mono_ms());
        // 不在终端的会话里，改了大小没有信号来。
        if self.size != Term::size() {
            self.size = Term::size();
            self.scr.resized(self.size.0);
        }
        let (w, h) = self.size;
        // 右边空一列：写满一整行的，有的终端擦行尾时会带掉最后一格，改宽度时会和下一行并成一行。
        let g = Geo { w, h, cw: w.saturating_sub(3).max(1), ..Geo::default() };
        let (core, sid) = (&self.core, self.sid);
        let mut rows = Vec::new();
        if !last {
            // 停下来在等什么；要等正在跑的命令结束才送出去的话。
            let held = held_up(core, sid);
            let waiting = core.waiting(sid).iter().take(h as usize / 4).map(|s| (true, s.text.lines().next().unwrap_or("")));
            for (icon, said) in [(false, &*held)].into_iter().chain(waiting).filter(|r| !r.1.is_empty()) {
                let mut row = Line::new();
                geo::pad(&mut row, 2, theme::TEXT);
                if icon {
                    row.mark(opt::ICON_WAITING.char(), theme::DIM);
                }
                row.cut(text::one_line(said, &mut String::new()), g.cw.saturating_sub(2) as usize, theme::DIM);
                rows.push(row);
            }
        }
        let keys = self.keys && !last && !self.gone;
        let most = (opt::MAX_ROWS.get() as u16).min(h / 2).max(1);
        let below = rows.len() as u16 + if keys { self.input.rows(w).min(most) } else { 0 };
        let room = h.saturating_sub(1 + below + (below > 0) as u16).max(1);
        let mut y = self.view.print(core, &mut self.scr, &g, room, self.frame, &mut self.line);
        if below > 0 {
            for row in [Line::new()].iter().chain(&rows) {
                self.scr.line(y, row);
                y += 1;
            }
        }
        let mut cursor = None;
        if keys {
            let (n, at) = self.input.below(&mut self.scr, w, (y, most), &mut self.line);
            (y, cursor) = (y + n, Some((at.0, at.1, true)));
        }
        self.scr.end(y);
        if !last {
            self.scr.flush(cursor);
        }
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 注释、缩进、空行都去掉了，剩下的一行不少；行尾的注释不是整行的，留着。
    #[test]
    fn the_scripts_lose_only_comments_and_indents() {
        const SRC: &[u8] = "# 头😀\n\nif 甲 # 不去掉\n    # 缩进的注释\n    乙 '#'\nfi\n最后没有换行".as_bytes();
        let (out, n) = squeeze::<{ SRC.len() }>(SRC);
        assert_eq!(core::str::from_utf8(&out[..n]).unwrap(), "if 甲 # 不去掉\n乙 '#'\nfi\n最后没有换行");
        for (shell, src) in [include_str!("shell/hook.bash"), include_str!("shell/hook.zsh"), include_str!("shell/hook.fish")].into_iter().enumerate() {
            let want: String = src.lines().map(|l| l.trim_start_matches(' ')).filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| [l, "\n"].concat()).collect();
            assert_eq!(hook(shell), want);
        }
    }

    /// 哪些是斜杠命令：前后有空白的、能在后面写东西的后面写了的也是。没有的命令、不能写东西的，后面有字就是一句话；`/edit` 也是。
    #[test]
    fn a_slash_and_a_name_is_a_command() {
        for said in ["/new", "/new bare", "  /model 甲😀\n", "/modle", "/loop 1h 看😀", "/undo", "/edit", " /edit \n", "/a-b_1", "/clean"] {
            assert!(orders(said), "{said:?}");
        }
        for said in ["", "/ new", "new", "/modle 你好😀", "/undo 一下", "/clean 一下", "/new-session 是什么", "/help\n是做什么的？", "你好 /new", "/usr/bin/x", "/没有这个", "/a.b", "//", "/edit 改过", "/edit\n改过😀"] {
            assert!(!orders(said), "{said:?}");
        }
    }

    /// 引号里的路径，三种 shell 自己读出来都是原来的。
    #[test]
    fn a_quoted_word_is_read_back_as_it_was() {
        let odd = "/tmp/a'b\\ c$x`y`\"😀";
        for (shell, name) in SHELLS.lines().enumerate() {
            let Ok(out) = std::process::Command::new(name).args(["-c", &["printf %s ", &quote(shell, odd)].concat()]).output() else { continue };
            assert_eq!(String::from_utf8(out.stdout).unwrap(), odd, "{name}");
        }
    }
}
