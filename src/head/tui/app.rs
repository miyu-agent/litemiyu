//! 界面的应用层：事件分派、竖直方向的版面、斜杠命令、多会话。属于 head 层。
//!
//! 同一个 `Core` 里可以开着几个会话，只显示一个（`view`）。别的会话照常跑，它们的更新这里不攒；
//! 切回去时从日志重建，正在收的那一截让核心重放（`Core::replay`）。

use crate::base::split::lean;
use std::cell::Cell;
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::Ordering::Relaxed};

use super::geo::{self, Geo, Rect};
use super::input::Input;
use super::jobs::Panel;
use super::menu::{self, Kind, Menu};
use super::path::Look;
use super::screen::Screen;
use super::status::Pulse;
use super::style::{Line, Role, Sty};
use super::term::{self, Act, CTRL, Decoder, Key, Term};
use super::timeline::{self, Pos, View};
use super::toast::Toast;
use super::{footer, keys, meter, opt, text, theme, tx, words};
use crate::base::ev::{self, Event, Loop};
use crate::base::split::{self, boot};
use crate::base::fmt::{self, Arg};
use crate::base::{fsx, opt as base_opt, sys};
use crate::core::acp::{self, NO_LOG, NOT_READ, Said, StopReason, Update};
use crate::core::{Core, SessionId, UNDONE};
use crate::head::clip::{self, Clip};
use crate::head::{env, line};

mod compose;
mod crew;
pub use crew::doing;
mod export;
mod handover;
mod help;
mod herdr;
mod history;
mod jump;
pub mod pick;
mod presets;
mod recents;
mod sessions;
mod sheet;
mod side;
mod status;
mod tell;
pub mod under;

use crew::{Crew, Focus};

/// 界面自己的事件 token（核心用的种类在它下面，信号在最上面）。
const T_KEYS: u32 = 0x1000_0000;
const T_TICK: u32 = 0x1000_0001;
const T_TOAST: u32 = 0x1000_0002;
const T_FRAME: u32 = 0x1000_0003;
/// 读到的末尾是单独一个 ESC：到点还没有下文就当 Esc。
const T_ESC: u32 = 0x1000_0004;
/// 起来、换会话、拿回终端以后的头一个空闲：把输入历史读进内存（见 [`Input::load_history`]），放掉只有起来时走到的代码。
const T_IDLE: u32 = 0x1000_0005;

/// 后台面板开着、有在跑的：用时该走一格了；固定的那句话该再读一次了（见 [`View::cold`]）。
const T_PANEL: u32 = 0x1000_0006;

/// 鼠标停下来了（只有还没有认过它底下的东西时才等）。
const T_REST: u32 = 0x1000_0007;

/// 会话列表里按过第二次 `Ctrl+D` 以后安静够久了，见 [`App::erase`]。
const T_ERASE: u32 = 0x1000_0008;
/// 上次读不了的会话日志该再读一次了，见 [`App::again`]；请了别的窗口放手的有回音了、等够了，见 [`App::answered`]。
const T_AGAIN: u32 = 0x1000_0009;
/// 攒着的键不再等要读的列表了，见 [`App::patience`]。
const T_HELD: u32 = 0x1000_000a;
/// 输入框下面的子代理，用时该走一格了，见 [`App::tell`]。
const T_CREW: u32 = 0x1000_000b;

/// 鼠标这么久没有动就算停下来了：只是从窗口上划过去的，不为它载入认链接、认路径的代码（`tools/cold.ld`）。
const REST_MS: u64 = 60;

/// 读输入历史的那一刻正好有键、固定的那句话还不在内存里：隔这么久再看。
const RETRY_MS: u64 = 100;

/// 剪贴板过了这么久还没有读到才说在读：平常几十毫秒就读到了，说了也只是一闪而过（同旧版）。
const CLIP_MS: u64 = 300;

/// 没有写 `tui.opener` 的时候依次试的，一行一个，没有装的试下一个。头一个很快就退出，退出码说得清成没成；`xdg-open` 可能一直等到打开的
/// 程序退出。测试里点了链接的不真的打开。
pub const OPENERS: &str = if cfg!(test) { "true" } else if cfg!(target_os = "macos") { "open" } else { "gio open\nxdg-open" };

/// 鼠标底下的东西。按过、在像能点的东西上停过才有。
#[derive(Default)]
struct Hand {
    /// 左键按下、还没有松开的，按在哪一格、那时那里是什么。
    press: Option<(u16, u16, Spot)>,
    /// 底下的链接写的地址，或者像路径的一截和它在哪几格；都不是的是空的。
    said: String,
    place: Option<(Pos, Pos)>,
    /// 是话里的一块的话，那句话在日志的第几行，那时正文多宽：鼠标还在这一块里就不再读。换了宽度，同一格上可能是另一块。
    row: u32,
    wide: u16,
    /// 问过的、正在问的那一个路径在不在。
    look: Option<Arc<Look>>,
    /// 状态行上写的：链接的地址、路径的全名；点了打不打开它。
    under: String,
    opens: bool,
    /// 状态行、输入框上面那一行里停在哪一处上，它亮着；别的地方是 `None`。
    lit: Spot,
    /// 上一次在输入框里按下是什么时候、光标到了第几个字节：紧接着在同一处再按是双击。
    last: Option<(u64, usize)>,
    /// 到什么时候为止，点在列表上不算：双击一条命令、一张预设，第二下会落在刚打开的列表、刚弹出来的询问上。
    calm: u64,
    /// 按下的时候指着列表里的哪一条。松开以前列表可能变了，指着的不是它了就不算点。
    key: String,
}

/// 鼠标底下的一格是什么，照上一帧画的认。
#[derive(Clone, Copy, Default, PartialEq)]
#[cfg_attr(test, derive(Debug))]
enum Spot {
    #[default]
    None,
    /// 状态行里的「N 个后台命令」、右边的用量、会话卡住时最右边的「压缩」。
    Jobs,
    Usage,
    Compact,
    /// 后台面板的第几行。
    Panel(u16),
    /// 输入框上面那一行「跳转到底部」。
    Bottom,
    /// 能选的列表，框的第几行。
    List(u16),
    /// 等着送的第几句；来信不算，它撤不回来。
    Queued(u16),
    /// 输入框，连边框。
    Input,
    /// 正文右边的滚动条，见 [`App::bar`]。
    Bar,
    /// 正文的一行，见 [`View::at`]。
    Body((u32, u16, u16)),
    /// 输入框下面的子代理的第几行。
    Mate(u16),
    /// 右边的侧边栏的第几行。
    Side(u16),
    /// 首页列着的第几个会话。
    Seat(u16),
}

pub struct App {
    core: Core,
    /// 正在读的剪贴板、正在认的拖进来的文件。
    clip: Option<clip::Reading>,
    lp: Loop,
    term: Term,
    scr: Screen,
    pub geo: Geo,
    view: View,
    /// 要换过去、日志还没扫完的会话（见 [`App::show`]）。
    next: Option<View>,
    pub input: Input,
    pub menu: Option<Menu>,
    /// 正在读的列表，见 [`App::gather`]。
    jumping: Option<history::Coming>,
    /// 正在导出的一份，见 [`App::export`]。
    exporting: Option<export::Exporting>,
    /// 人按 Esc 关掉了命令列表：字再变之前不弹。
    hushed: bool,
    /// 后台面板，和它现在占着哪里。
    panel: Option<Panel>,
    panel_at: Rect,
    /// 流光行下面画着几句等着送的话，后面是还没有交给模型的来信。
    queued: u16,
    /// 它们各画到哪一列为止；来信点不得，是 0。
    ends: Vec<u16>,
    /// 焦点在哪里；状态行里的「N 个后台命令」画在哪里，没有写的是空的。
    focus: Focus,
    jobs_at: Rect,
    /// 输入框下面的子代理；没有的是 `None`。
    crew: Option<Box<Crew>>,
    /// 右边的侧边栏；没有出现的是 `None`，占几列记在 `scr` 里。
    side: Option<Box<side::Side>>,
    /// 首页列着的会话；不在首页、没有会话可列、设成不列的没有。
    recents: Option<Box<recents::Recents>>,
    /// 状态行里的用量从第几列起；「压缩」从第几列起，没有写的在这一行的右边以外。
    usage_x: u16,
    compact_x: u16,
    toast: Option<Toast>,
    /// 提示不照时间收，停到下一次动键盘。
    held: bool,
    pulse: Pulse,
    /// 切走时有事在运行的、后来在后台开了回合的会话，这一轮从什么时候开始的：切回来时流光行的用时接着算。没有回合在跑的是 0；
    /// 什么都不在运行了还留在这里的，是运行完了、还没有看过的。切回来就取走。
    began: Vec<(SessionId, u64)>,
    /// `/delete`、删了当前的换走以后，正在删的会话的标题，删完了说的时候用。
    gone: String,
    /// 等列表、等时候才办的一件事；没有的时候只占一个指针。
    later: Option<Box<sessions::Later>>,
    /// 要打开的会话列表，见 [`App::list`]。
    look: Option<Box<sessions::Look>>,
    dec: Decoder,
    line: Line,
    /// 流光那一行的字节（复用）。
    glow: Vec<u8>,
    /// 上一次动键盘以后是什么时候画的，没有动过的是起来的时候；动了键盘，还没有画；`/color` 正等着终端回答；
    /// 有信号叫它重新读配置和终端的颜色，还没有做（见 [`App::signalled`]）；这次用着的配置，几个文件是什么样子（[`Core::stamp`]）。
    keyed: u64,
    typed: bool,
    recolouring: bool,
    nudged: bool,
    stamp: u64,
    /// 这次打断以后，模型要是什么都还没做，就撤掉这一轮、原话放回输入框。
    undo: bool,
    /// Enter 把没有打全的命令补成了 `/delete`，还没有删，见 [`App::brink`]：1 是等着再按一次，2 是按过了、等着看是不是松了手，3 是没有松手。
    brink: u8,
    esc_at: u64,
    /// 窗口没有焦点（终端不说的，当作一直有）。
    blur: bool,
    dirty: bool,
    last_draw: u64,
    /// 上一帧的版面：输入框从哪一行起、状态行在哪一行、正文区多高。
    input_y: u16,
    foot_y: u16,
    /// 首页状态行下面的几行照哪个会话、状态行在哪一行画的：都没变就不重画。不在首页的是 `None`。
    below_at: Option<(SessionId, u16)>,
    /// 列表、面板、提示条盖住的最上面一行：从这一行到输入框之间点下去不算点正文。
    cover: u16,
    body_h: u16,
    /// 「跳转到底部」写着、没有被盖住。
    below: (u16, u16),
    /// 上一帧的光标，见 [`Screen::flush`]。不归输入框的时候藏在框里原来的地方。
    cursor: Option<(u16, u16, bool)>,
    /// 鼠标最后在哪一格。
    at: (u16, u16),
    /// 没有按过鼠标、也没有在像能点的东西上停过的没有。
    hand: Option<Box<Hand>>,
    /// 占着终端的配置器。
    child: Option<sys::Child>,
    /// 借给外部编辑器的草稿，见 [`App::compose`]；借给配置器的没有。
    draft: Option<Box<compose::Loan>>,
    /// 打开程序时就交给了配置器，它在走首次引导。
    guided: bool,
    cwd: PathBuf,
    /// 在 herdr 的窗格里才有。
    herdr: Option<Box<herdr::Herdr>>,
    /// 报给终端的状态。
    tell: tell::Tell,
    quit: bool,
    /// 起来时要接的会话没有转换过，打不开。
    unfit: bool,
}

/// 多久以前：`3 分钟前`。
#[cold]
fn ago(secs: u64, out: &mut String) {
    let (unit, word) = match secs {
        86400.. => (86400, tx::DAYS),
        3600.. => (3600, tx::HOURS),
        60.. => (60, tx::MINUTES),
        _ => (1, tx::NOW),
    };
    word.num(secs / unit, out);
}

/// 是不是网页的地址，协议的大小写不分。别的协议都不打开。
#[cold]
fn web(to: &str) -> bool {
    [&b"http://"[..], b"https://"].iter().any(|p| fmt::find(to.as_bytes(), p) == Some(0))
}

/// 会话 `sid` 的回合停下来在等什么：等着重试，或者等压缩。没有在等的是空的。
#[cold]
#[inline(never)]
pub fn held_up(core: &Core, sid: SessionId) -> String {
    if core.folding(sid) {
        return tx::COMPACTING.get().into();
    }
    core.retrying(sid).map_or_else(String::new, |(n, most, why)| words::retry(n, most, why))
}

/// 上一句（`at`，见 [`Core::latest`]）改成了 `text`，`asked` 是它写的命令：是一句话的、开得成循环的，撤掉那一句和它以后的，交回 true；别的命令不撤。
/// 撤不了的交回为什么，什么都不动。
#[lean]
pub fn amend(core: &mut Core, sid: SessionId, (text, asked): (&str, Option<&str>), at: Option<(u32, u32)>, lp: &mut Loop) -> Result<bool, &'static str> {
    let gone = match asked {
        None => true,
        Some("loop") => core.loops(sid, menu::named(&text[1..], false).1)?,
        _ => false,
    };
    if gone && !at.is_some_and(#[cold] |at| core.edit(sid, at, lp)) {
        return Err(if core.busy(sid) { tx::TURN_RUNNING } else { tx::NO_EDIT }.get());
    }
    Ok(gone)
}

impl App {
    #[boot]
    pub fn new(mut core: Core, lp: Loop, term: Term, sid: SessionId, cwd: &Path) -> App {
        let stamp = core.stamp();
        core.hosts = true;
        App {
            core,
            clip: None,
            lp,
            term,
            scr: Screen::default(),
            geo: Geo { home: true, ..Geo::default() },
            view: View::new(sid),
            next: None,
            input: Input::new(),
            menu: None,
            jumping: None,
            exporting: None,
            hushed: false,
            panel: None,
            panel_at: Rect::default(),
            queued: 0,
            focus: Focus::Input,
            jobs_at: Rect::default(),
            crew: None,
            side: None,
            recents: None,
            usage_x: 0,
            compact_x: u16::MAX,
            toast: None,
            held: false,
            pulse: Pulse::default(),
            began: Vec::new(),
            gone: String::new(),
            later: None,
            look: None,
            dec: Decoder::default(),
            line: Line::new(),
            glow: Vec::new(),
            keyed: fmt::mono_ms(),
            typed: false,
            recolouring: false,
            nudged: false,
            stamp,
            undo: false,
            brink: 0,
            esc_at: 0,
            blur: false,
            dirty: false,
            last_draw: 0,
            input_y: 0,
            foot_y: 0,
            below_at: None,
            cover: 0,
            body_h: 0,
            below: (0, 0),
            ends: Vec::new(),
            cursor: None,
            at: (0, 0),
            hand: None,
            child: None,
            draft: None,
            guided: false,
            cwd: cwd.to_path_buf(),
            herdr: None,
            tell: tell::Tell::new(sid),
            quit: false,
            unfit: false,
        }
    }

    /// 弹一条提示。提示里可能有核心交回的原话（带着会话编号、路径），一律先洗过。
    pub(super) fn say(&mut self, said: &str, good: bool) {
        let mut buf = String::new();
        self.toast = Some(Toast { text: text::one_line(said, &mut buf).into(), good });
        self.held = false;
        self.lp.timer(opt::NOTICE_MS.get() as u64, T_TOAST);
        self.dirty = true;
    }

    /// 有读不成的技能：AI 看不到它，别处不会说。一次运行只说一次，停到人动键盘。
    #[cold]
    fn say_odd(&mut self) {
        let odd = self.core.take_odd();
        let n = odd.matches('/').count();
        let mut said = String::new();
        if n > 1 { tx::ODD_SKILLS.num(n as u64, &mut said) } else { tx::ODD_SKILL.put(&[Arg::S(odd.trim_end_matches('/'))], &mut said) }
        self.say(&said, false);
        self.held = true;
    }

    /// 重开的会话里，挂着的定时、循环没有恢复。说的和下一句话后面写的一样；要重新开始得人来办，所以留到按下一个键。
    #[lean]
    fn say_stopped(&mut self, looped: bool) {
        let mut said = String::from(if looped { tx::LOOP_STOPPED } else { tx::WAKEUP_STOPPED }.get());
        timeline::because("aborted", &mut said);
        if looped {
            fmt::put(&mut said, &[words::sep(), tx::LOOP_AGAIN.get()]);
        }
        self.say(&said, false);
        self.held = true;
    }

    /// 里面有按键名的提示。
    #[cold]
    fn say_keys(&mut self, s: &str) {
        let mut said = String::new();
        keys::told(s, usize::MAX, &mut said);
        self.say(&said, false);
    }

    /// 中间夹着一个数的提示。
    #[cold]
    fn say_num(&mut self, said: tx::T, n: u64, good: bool) {
        let mut out = String::new();
        said.num(n, &mut out);
        self.say(&out, good);
    }

    /// 别的用户读得到密钥：说一次，停到人动键盘。说过了就在状态目录里留一个空文件，以后不再说；有别的提示要说的留到下一次。
    #[boot]
    fn say_exposed(&mut self) {
        let Some(dir) = env::conf_dir().filter(|_| self.toast.is_none() && !self.core.ephemeral()) else { return };
        if fsx::exposed(&dir.join("secrets.toml"))
            && let Some(dir) = env::state_dir()
            && fsx::mkdir_p(&dir).is_ok()
            && fsx::create_new(&dir.join("exposed")).is_ok()
        {
            self.say(tx::EXPOSED.get(), false);
            self.held = true;
        }
    }

    /// 配置文件里有写错的：弹头一处，后面说还有几处。两秒看不完，所以停到人动键盘；全部的在退出以后逐条写出来（见 [`run`]）。
    #[boot]
    fn say_bad_config(&mut self) {
        if self.core.bad_config().is_empty() && self.core.odd_config().is_empty() {
            return;
        }
        let mut all = line::ignored(self.core.bad_config(), self.core.odd_config());
        let (rest, mut said) = (all.len() - 1, all.swap_remove(0));
        if rest > 0 {
            said.push_str(words::sep());
            tx::MORE_BAD.num(rest as u64, &mut said);
        }
        self.say(&said, false);
        self.held = true;
    }

    fn busy(&self) -> bool {
        self.core.busy(self.view.sid)
    }

    /// 回合开始跑了（或者切到了一个正在跑的会话）：流光行和转圈字的节拍走起来。
    fn start_ticking(&mut self, start: u64) {
        self.pulse.begin(fmt::mono_ms(), start);
        self.lp.timer(opt::TICK_MS.get() as u64, T_TICK);
    }

    /// 换成显示这个会话。日志还没扫完的，扫完了才换：在那以前屏幕上还是原来那个；再选别的，换到最后选的那个。
    #[boot]
    fn show(&mut self, sid: SessionId) {
        if sid != self.view.sid && (self.look.is_some() || self.input.sending.is_some()) {
            self.unsend();
        }
        let mut next = View::new(sid);
        next.sub = self.core.sub(sid);
        self.next = Some(next);
        self.core.hold(self.view.sid, sid, &mut self.lp);
        self.turn();
        self.wait();
        self.lp.timer(0, T_IDLE);
    }

    /// 人在等硬盘、等剪贴板的话，过一拍说一声在等什么：多数一眨眼就好了。
    fn wait(&mut self) {
        if self.waiting().is_some() {
            self.lp.timer(opt::TICK_MS.get() as u64, T_TOAST);
        }
    }

    fn waiting(&self) -> Option<&'static str> {
        if self.switching() || self.later.is_some() && self.asking() {
            Some(tx::SWITCHING.get())
        } else if self.clip.is_some() && self.input.held() {
            Some(if self.input.sending.is_some() { tx::CLIP_WAIT } else { tx::CLIP_READ }.get())
        } else if self.look.is_some() || self.menu.as_ref().is_some_and(Menu::waits) {
            Some(tx::LISTING.get())
        } else if self.exporting.is_some() {
            Some(tx::EXPORTING.get())
        } else {
            self.jumping.as_ref().map(#[cold] |j| history::loading(j.0).get())
        }
    }

    /// 选中了别的会话，屏幕上还没换过去。起来时要接的会话不算：屏幕上的就是它。
    fn switching(&self) -> bool {
        self.next.as_ref().is_some_and(|n| n.sid != self.view.sid)
    }

    /// 要换过去的会话：扫到哪，正文的索引建到哪；扫完了就换上，正在收的那一截让核心重放一遍。
    fn turn(&mut self) {
        let Some(next) = &mut self.next else { return };
        next.sync_core(&self.core);
        let sid = next.sid;
        if !self.core.loading(sid) {
            self.enter(sid);
        }
    }

    /// 扫完了，换上。起来时一次，以后只有换会话、新建时才走。
    #[boot]
    #[inline(never)]
    fn enter(&mut self, sid: SessionId) {
        let left = self.view.sid != sid;
        if left && self.core.works(self.view.sid) {
            self.began.push((self.view.sid, if self.busy() { self.pulse.start() } else { 0 }));
        }
        let start = self.began.iter().position(|b| b.0 == sid).map(|i| self.began.swap_remove(i).1).filter(|&at| at > 0).unwrap_or_else(fmt::mono_ms);
        // 按过的一下 Esc、等着撤回的那一轮、后台面板都是上一个会话的。等着删的从头等：Enter 可能还按着，不能当成自己打全的，当场就删。
        (self.esc_at, self.undo, self.brink, self.panel) = (0, false, self.brink.min(1), None);
        if self.focus == Focus::Jobs {
            self.focus = Focus::Input;
        }
        if let Some(next) = self.next.take() {
            self.view = next;
        }
        if opt::SHARED.get() == 0 {
            self.own_history();
        }
        if self.later.is_some() {
            self.stay();
        }
        if self.hand.is_some() {
            self.forget_hand();
        }
        // 上次退出时没有做完的，接着做。新开的不走这几样：每次起来都要多载入一片。
        let old = self.core.log(sid).len() > 0;
        if old {
            self.core.carry_on(sid, &mut self.lp);
        }
        // 空闲的没有正在收的；人要的压缩在写摘要时也算空闲。
        if self.busy() || self.core.compacting(sid) {
            let view = &mut self.view;
            self.core.replay(sid, &mut #[cold] |_, u| {
                view.update(u);
            });
        }
        self.view.sync_core(&self.core);
        self.take_back(sid);
        if self.busy() {
            self.start_ticking(start);
        }
        self.core.hold(sid, sid, &mut self.lp);
        if self.crew.is_some() {
            self.landed_on(sid);
        }
        self.toast.take_if(|t| t.text == tx::SWITCHING.get());
        if left && (self.menu.is_some() || self.input.editing.is_some()) {
            self.parted();
        }
        if old {
            self.core.touch(sid);
            if let Some(looped) = self.core.stopped(sid) {
                self.say_stopped(looped);
            }
        }
        let from = if old { self.core.replaced(sid) } else { String::new() };
        if !from.is_empty() {
            self.say(&line::replaced(&self.core, &from, sid), false);
            // 换了模型，价钱也变了：停到按下一个键，免得没看见。
            self.held = true;
        }
        // 换过去马上画，不等下一帧。
        (self.dirty, self.last_draw) = (true, 0);
        // 日志大的，扫完了才走到这里：`show` 定的那一下空闲早过了。
        self.lp.timer(0, T_IDLE);
    }

    /// 换了会话：办在上一个会话上的列表关掉；编辑着它的话的不编辑了，字留着当平常的草稿。
    ///
    /// 两个会话只比 [`SessionId`] 就够：关掉、删掉的会话空出来的位置会给下一个用，但是看着的那一个不会空出来——删它以前先换到新会话
    /// （[`App::bury`]），别的窗口要的只给不在看的（`Core::hold`）。所以后来的不会和它同一个位置，换走的时候这里也已经清掉了。
    #[lean]
    fn parted(&mut self) {
        if self.menu.as_ref().is_some_and(#[cold] |m| m.of.is_some()) {
            self.unask(None);
            self.menu = None;
        }
        if self.input.editing.take().is_some() && !self.input.is_empty() {
            self.say(tx::EDIT_LEFT.get(), false);
        }
    }

    /// 要换到别的会话：等着列好了再去的那一个（`/sessions 名字`）不去了；按过回车、等着剪贴板的话不发了，读到的照样补进框里。
    #[cold]
    #[inline(never)]
    fn unsend(&mut self) {
        if self.look.is_some() {
            self.unlist();
        }
        if self.input.sending.take().is_some() {
            self.not_waiting();
        }
    }

    /// 会话停了以后没送出去的话退回输入框。
    fn take_back(&mut self, sid: SessionId) {
        let back = self.core.take_back(sid);
        if !back.is_empty() {
            self.put_back(back);
        }
    }

    /// 开着命令以外的列表：不跟着输入框里的字走。
    fn choosing(&self) -> bool {
        self.menu.as_ref().is_some_and(|m| m.kind != Kind::Commands)
    }

    /// 几条原话放回输入框，放不进去的收着，说一句（见 [`Input::accept`]）；交回有没有放进去的。框里的字变了，命令列表跟着换；别的列表留着。
    #[lean]
    pub fn put_back(&mut self, mut said: Vec<Said>) -> bool {
        if let Some(d) = &mut self.draft {
            d.back.append(&mut said);
            return false;
        }
        let all = said.len();
        let rest = self.input.accept(said);
        let left = rest.len();
        if left < all {
            // 等着删的不等了：框里不再只是 `/delete`，会连同退回来的一起发出去。
            self.brink = 0;
            self.refresh_menu();
        }
        if left > 0 {
            self.input.put_by(rest);
            let mut said = String::new();
            tx::KEPT_BACK.num(left as u64, &mut said);
            self.say(&said, false);
        }
        left < all
    }

    /// 点了排着的第 `k` 条：不送了，退回来。
    #[lean]
    fn unsay(&mut self, k: usize) {
        let (sid, key) = (self.view.sid, core::mem::take(&mut self.hand().key));
        if self.core.waiting(sid).get(k).is_some_and(|s| s.text == key)
            && let Some(said) = self.core.unsay(sid, k)
        {
            self.put_back(vec![said]);
        }
    }

    fn send(&mut self, said: Said) {
        if self.look.is_some() {
            self.unlist();
        }
        if self.later.is_some() {
            self.stay();
        }
        let was_busy = self.busy();
        self.core.say(self.view.sid, said, &mut self.lp);
        if self.core.still_thinks(self.view.sid) {
            self.always_thinks();
        }
        // 起来时要接的会话还没扫完：话排着，扫完了核心自己说出去。
        if self.core.loading(self.view.sid) {
            return;
        }
        self.view.sync_core(&self.core);
        self.view.bottom();
        if !was_busy {
            self.start_ticking(fmt::mono_ms());
        }
    }

    #[lean]
    fn always_thinks(&mut self) {
        self.say(tx::ALWAYS_THINKS.get(), false);
    }

    /// 正要发出去的话带着图，这时的模型看不了，也没有别的模型替它看：说一句，每一次都说。没有资料的当成看得了，不说；会话还没扫完的，不知道用的
    /// 是哪个模型，也不说。
    #[lean]
    fn tell_blind(&mut self) {
        if !self.core.loading(self.view.sid) && self.core.blind(self.view.sid) {
            self.say(tx::BLIND.get(), false);
        }
    }

    /// 打断正在跑的回合。不内联：用它的三处各展开一份，最小构建多一百多字节。
    #[inline(never)]
    fn interrupt(&mut self) {
        self.core.cancel(self.view.sid, &mut self.lp);
        self.toast = None; // 「再按一次 Esc」那条
        self.dirty = true;
    }

    /// 会话还没列好，人已经说下一句了：不等了，免得列表过后弹出来，接走那时按的键。
    #[lean]
    fn unlist(&mut self) {
        self.look = None;
        self.toast.take_if(|t| t.text == tx::LISTING.get());
    }

    /// 复制 `text`，没有给的是选中的字，见 [`term::Clip`]。
    #[cold]
    #[inline(never)]
    fn copy(&mut self, text: Option<String>) {
        let max = opt::COPY_MAX_MB.get();
        let mut clip = term::Clip::new((max as usize) << 20);
        // 选中的是画出来的字，已经洗过。
        let mut clean = String::new();
        let text = text.as_deref().map(|t| text::tidy(t, &mut clean));
        loop {
            match text {
                Some(text) => _ = clip.put(text),
                None => self.view.copy(&self.core, &mut clip),
            }
            if clip.send {
                break;
            }
            if clip.bytes > clip.most {
                return self.say_num(tx::COPY_TOO_BIG, max as u64, false);
            }
            if clip.bytes == 0 {
                // 选中的都是空白：剪贴板里原来的留着。
                if text.is_some() {
                    self.say(tx::NOTHING_TO_COPY.get(), false);
                }
                return;
            }
            clip.begin();
        }
        self.say_num(tx::COPIED, clip.chars as u64, true);
        clip.end();
    }

    #[cold]
    fn configure(&mut self) {
        self.arrange(&[]);
    }

    /// 把终端交给配置器，`args` 是给它的参数；它退出以后（`SIGCHLD`）再拿回来。等它的时候循环照常转，后台的会话不停。
    #[lean]
    fn arrange(&mut self, args: &[&CStr]) {
        // 它和本程序装在同一个目录里；PATH 里的可能是别的版本。先看它在不在再交出终端：没有的话不闪一下屏。
        let found = Some(crate::head::shell::configurator()).filter(|f| f.is_file());
        let Some(child) = found.and_then(|exe| {
            let exe = CString::new(exe.into_os_string().into_encoded_bytes()).ok()?;
            term::watch(&mut self.lp, T_KEYS, false);
            self.term.leave();
            sys::lend(&exe, args, &self.core.pin())
        }) else {
            term::watch(&mut self.lp, T_KEYS, true);
            self.resume_screen();
            return self.say(tx::NO_CONFIGURATOR.get(), false);
        };
        self.child = Some(child);
    }

    /// 配置器退出了：拿回终端，重新读配置。
    #[lean]
    fn configured(&mut self) {
        let ended = self.child.take().and_then(|mut c| c.try_wait());
        term::watch(&mut self.lp, T_KEYS, true);
        // 应急模式用的是命令行上写的，不看配置：只看了一张预设，没有要重新读的。
        if !self.core.ephemeral() {
            self.reread();
        }
        // 首次引导没有走完就退出了：没有配置，留在界面里什么都做不了。
        let guided = core::mem::take(&mut self.guided);
        if guided && self.core.fresh() {
            // 被强行结束的，终端还是它用的样子。自己退出的已经还过了，再还一遍会动到 shell 的按键设置。
            if ended.is_some_and(|st| st.code().is_none()) {
                self.term.take_back(None, 0);
                // 退出时说一声，见 [`run`]。
                self.guided = true;
            }
            return self.quit = true;
        }
        if guided {
            self.core.guided(self.view.sid, &mut self.lp);
        }
        self.renewed();
    }

    /// 重新读配置。
    #[lean]
    fn reread(&mut self) {
        // 先看样子再读：读的时候又改了的，下一次还读。
        self.stamp = self.core.stamp();
        base_opt::reset(&opt::TABLE);
        let mut at = keys::Lines::default();
        self.core.reload(&mut env::host, &mut at.taker());
        at.settle(self.core.bad_config_mut());
    }

    /// 重新读过配置以后，界面跟着换。
    #[lean]
    fn renewed(&mut self) {
        // 版面、行数、图标、进度字都可能变了：重算，正文重排。
        self.pulse.pick(fmt::mono_ms());
        self.view.stale(&self.core);
        self.resize();
        self.resume_screen();
        self.relist(true);
        self.own_history();
        // 列几个会话也可能变了。
        self.side.iter_mut().for_each(#[cold] |s| s.stale = true);
        self.clear_recents();
        // 还停着的提示里可能有旧的按键名、换以前的语言。
        self.toast = None;
        self.say_bad_config();
    }

    /// 收到要退出的信号。终端还借着的先结束配置器，退出时再照原样还：它改过的终端没有别人还原。
    /// 它存盘是写好了再换名，打断了也不会剩半份。
    #[lean]
    fn told_to_quit(&mut self) {
        (self.quit, self.guided) = (true, false);
        if self.child.is_some() {
            // 它要先收掉编辑器、存下首次引导里填了一半的：没办完就被强行结束的话，编辑器留在后台，填的丢了。一退出就不再等。
            self.term.take_back(self.child.take(), opt::CONFIG_EXIT_MS.get() / 10);
        }
    }

    /// 终端答完了它的颜色：换了的整个重画。排好的正文里记的是哪种字，不是颜色，不用重排。每次起来都走到，
    /// 所以和起来时的放在一起。
    #[boot]
    #[inline(never)]
    fn recolour(&mut self) {
        let (told, changed) = theme::change(!self.core.ephemeral());
        if changed {
            self.scr.reset(self.geo.w, self.geo.h);
            self.dirty = true;
        }
        // 没有答全：下一次按键就再问一遍，当成已经停了很久。
        if told == 0 {
            self.keyed = 0;
        }
        if core::mem::take(&mut self.recolouring) {
            self.say(if told < 2 { tx::COLORS_SILENT } else if changed { tx::COLORS_CHANGED } else { tx::COLORS_SAME }.get(), told == 2);
        }
        self.lp.timer(0, T_IDLE);
    }

    fn resume_screen(&mut self) {
        self.quit |= !self.term.back(); // 已经在界面里的话什么都不做
        self.tell.forget();
        self.scr.reset(self.geo.w, self.geo.h);
        self.dirty = true;
        self.lp.timer(0, T_IDLE);
    }

    /// 办 `/` 后面打的 `typed`。
    #[lean]
    fn command(&mut self, typed: &str) {
        let (name, rest) = menu::named(typed, self.core.ephemeral());
        if name.is_empty() {
            return self.say(tx::UNKNOWN_COMMAND.get(), false);
        }
        self.view.bottom();
        // 有的命令读配置，会走到起来时的代码：下一个空闲放掉。
        self.lp.timer(0, T_IDLE);
        let (sid, busy, folded) = (self.view.sid, self.busy(), self.view.folded());
        // 撤的是清空，还是压缩：撤了就看不出来了。
        let cleared = name == "undo" && folded && self.core.blank(sid);
        // 办别的事，不接着编辑了；打错了命令的接着编辑。
        self.input.editing = None;
        match name {
            "undo" => match self.core.undo(sid, &mut self.lp) {
                Some(said) => {
                    self.view.sync_core(&self.core);
                    if folded {
                        self.say(if cleared { tx::UNCLEARED } else { tx::UNCOMPACTED }.get(), true);
                    }
                    if self.put_back(said) {
                        self.input.pick();
                    }
                    self.unkept();
                }
                None => self.say((if busy { tx::TURN_RUNNING } else { tx::NO_UNDO }).get(), false),
            },
            "redo" if self.core.redo(sid, &mut self.lp) => {
                self.view.sync_core(&self.core);
                self.start_ticking(fmt::mono_ms());
            }
            "redo" => self.say((if busy { tx::TURN_RUNNING } else { tx::NO_REDO }).get(), false),
            "edit" => match self.core.latest(sid) {
                Some((at, said)) => {
                    self.put_back(said);
                    self.input.editing = Some((sid, at)).filter(#[cold] |_| !self.input.is_empty());
                }
                None => self.say((if busy { tx::TURN_RUNNING } else { tx::NO_EDIT }).get(), false),
            },
            "jump" => self.jump(),
            "clear" if busy => self.say(tx::TURN_RUNNING.get(), false),
            "clear" => match self.core.clear(sid, &mut self.lp) {
                // 同 Ctrl+L 清屏，「上下文已清空」在新的一屏顶上。
                Ok(()) => {
                    self.view.clear();
                    self.view.sync_core(&self.core);
                }
                Err(why) => self.say(&words::told(why), false),
            },
            "compact" if self.core.compact(sid, rest, &mut self.lp) => {
                // 要等摘要的。
                if self.busy() {
                    self.start_ticking(fmt::mono_ms());
                }
            }
            "compact" => self.say((if busy { tx::TURN_RUNNING } else { tx::NO_COMPACT }).get(), false),
            "loop" => match self.core.repeat(sid, rest, &mut self.lp) {
                Err(why) => self.say(&words::told(why), false),
                // 正忙的时候开的，正文里那一行要等下一次请求才有。
                Ok(()) if busy && self.core.standing(sid).1.is_some() => self.say(tx::LOOPING.get(), true),
                Ok(()) => {
                    self.view.sync_core(&self.core);
                    if self.busy() && !busy {
                        self.start_ticking(fmt::mono_ms());
                    }
                }
            },
            "new" => self.anew(rest),
            "sessions" => self.list(rest),
            "rename" => self.rename(rest),
            "context" => self.widen(rest),
            "delete" => self.delete(),
            "model" => self.choose(Kind::Models, rest),
            "effort" => self.choose(Kind::Efforts, rest),
            "preset" => self.preset(rest),
            "color" => {
                self.recolouring = true;
                term::ask_again();
            }
            "icons" => self.icons(),
            "config" => self.configure(),
            "stop" if self.core.stop(self.view.sid, &mut self.lp) => {}
            "stop" => self.say(tx::NOTHING_TO_STOP.get(), false),
            "copy" => {
                let answer = self.view.answer(&self.core, (opt::COPY_MAX_MB.get() as usize) << 20);
                self.copy(Some(answer));
            }
            "export" => self.export(),
            "status" => self.open_sheet(Kind::Status),
            "help" => self.open_sheet(Kind::Help),
            _ => self.quit = true,
        }
    }

    /// 撤回没有写成的说一声。
    fn unkept(&mut self) {
        if self.core.unkept(self.view.sid) {
            self.say(tx::UNDO_LOST.get(), false);
        }
    }

    /// `/rename`：会话的名字改成 `name`，`-` 是不要名字了。
    #[lean]
    fn rename(&mut self, name: &str) {
        let (sid, most, mut buf) = (self.view.sid, opt::NAME_CHARS.get(), String::new());
        let name = text::one_line(name, &mut buf).trim();
        if name.is_empty() {
            self.say(tx::RENAME_USE.get(), false);
        } else if self.core.log(sid).entries().is_empty() {
            self.say(tx::NOTHING_TO_NAME.get(), false);
        } else if name.chars().count() > most as usize {
            self.say_num(tx::NAME_TOO_LONG, most as u64, false);
        } else if !self.core.rename(sid, if name == "-" { "" } else { name }) {
            self.switched(Core::NAME, None);
        }
        self.unfix(false);
    }

    /// `/context`：会话的上下文窗口改成 `size`，`default` 是照模型的资料；没有写的只说现在多大。
    #[lean]
    fn widen(&mut self, size: &str) {
        let sid = self.view.sid;
        let to = if size.eq_ignore_ascii_case("default") { Some(0) } else { meter::parse(size).filter(#[cold] |n| Core::WINDOWS.contains(n)) };
        match to {
            None if !size.is_empty() => return self.say(tx::WINDOW_USE.get(), false),
            None => {}
            Some(n) => {
                self.core.set_window(sid, n as u32);
                self.dirty = true;
            }
        }
        let (now, (set, model)) = (self.core.window(sid), self.core.windows(sid));
        let (mut has, mut own, mut out) = (String::new(), String::new(), String::new());
        meter::short(now, &mut has);
        meter::short(model, &mut own);
        let what = match () {
            _ if now == 0 => tx::WINDOW_NONE,
            // 对方报过更小的，用的是它的。
            _ if now != set => tx::WINDOW_MODEL,
            _ if model == 0 => tx::WINDOW_ONLY,
            _ => tx::WINDOW_SET,
        };
        what.put(&[fmt::Arg::S(&has), fmt::Arg::S(&own)], &mut out);
        self.say(&out, true);
    }

    /// 屏幕上的会话还没换过来、还没读完（`read` 是要等它读完）：说一声，交回 true。
    fn must_wait(&mut self, read: bool) -> bool {
        let held = self.switching() || read && self.core.loading(self.view.sid);
        if held {
            self.say((if self.switching() { tx::SWITCHING } else { tx::UNREAD }).get(), false);
        }
        held
    }

    /// 办框里写着的。`now` 是按的 `Ctrl+Enter`：连同等着的马上发，见 [`Core::send_now`]；斜杠命令不带着它，写错的也不。
    fn submit(&mut self, now: bool) {
        // 贴的还没有读到：读到了再发，见 [`App::clipped`]。
        if self.clip.is_some() && self.input.held() {
            // 还没换过来的同下面一样不办：读到的时候可能已经换了，会发进那一个。
            if !self.must_wait(false) {
                self.input.sending = Some(now);
                self.wait();
            }
            return;
        }
        // 话只进屏幕上的会话，下面几个命令也只管它：还没换过来、还没读完的时候不办，字留在框里。别的命令照办，`/new` 就是不等了。
        let asked = if self.input.bang() {
            if self.input.has_image() {
                return self.say(tx::BANG_IMAGES.get(), false);
            }
            None
        } else {
            menu::asked(self.input.text(), self.core.ephemeral())
        };
        let held = match asked {
            None => self.must_wait(false),
            Some(name) => self.barred(name),
        };
        if held || self.input.editing.is_some() && !self.amended(asked) {
            return;
        }
        if let Some(said) = self.input.take_in(self.core.id(self.view.sid)) {
            // 先说这一句：它每次都说，下面发送时说的只说一次，不能让它盖掉。
            if core::mem::take(&mut self.input.pictured) && asked.is_none() {
                self.tell_blind();
            }
            if asked.is_some() { self.command(&said.text[1..]) } else { self.send(said) }
        }
        if now && asked.is_none() {
            self.core.send_now(self.view.sid, &mut self.lp);
        }
    }

    /// 命令 `name` 现在办不了，字留在框里。
    #[lean]
    fn barred(&mut self, name: &str) -> bool {
        match name {
            // 这两个后面的字是交给模型的，图带不过去：说一声，命令留在框里，不悄悄把图丢掉。
            "loop" | "compact" if self.input.has_image() => {
                self.say(tx::NO_IMAGES.get(), false);
                true
            }
            "delete" if self.brink > 0 => {
                self.brink();
                true
            }
            "rename" | "delete" | "undo" | "redo" | "edit" | "jump" | "clear" | "compact" | "context" | "loop" | "stop" | "model" | "effort" | "preset" | "export" => self.must_wait(true),
            _ => false,
        }
    }

    /// `/edit` 改好了，`asked` 见 [`menu::asked`]：改成了一句话、开得成循环的，撤掉原来的那一句和它以后的，改过的接着照平常的发；别的命令不撤。
    /// 发不出去的、开不成循环的、撤不了的交回 false，什么都不动，字留着接着改。
    #[lean]
    fn amended(&mut self, asked: Option<&str>) -> bool {
        let text = self.input.text().trim();
        // 全是空白的发不出去。
        if text.is_empty() {
            return false;
        }
        // 不是这个会话里的那一句，绝不撤。
        let at = self.input.editing.filter(#[cold] |e| e.0 == self.view.sid).map(#[cold] |e| e.1);
        match amend(&mut self.core, self.view.sid, (text, asked), at, &mut self.lp) {
            Ok(gone) => _ = self.input.editing.take_if(#[cold] |_| gone),
            Err(why) => {
                self.say(&words::told(why), false);
                return false;
            }
        }
        true
    }

    /// 命令列表跟着输入框里的字走：`/` 后面像命令的名字时弹出；按 ↑ ↓ 翻出来的不弹，一条都对不上时没有列表——
    /// 看不见的列表会把 ↑ ↓ 接走。
    pub(super) fn refresh_menu(&mut self) {
        if self.choosing() {
            // 贴了字，问的那一句已经收起来了：不能再按一下就删。会话的那一句写在列表里，还看得到。
            self.menu.iter_mut().filter(#[cold] |m| m.kind == Kind::Presets).for_each(#[cold] |m| m.ask = 0);
            return;
        }
        let typed = self.input.slash().filter(|t| menu::like(t));
        self.menu = typed.filter(|_| !self.hushed && !self.input.recalled).map(|t| Menu::commands(t, self.core.ephemeral())).filter(|m| !m.is_empty());
    }

    /// 列表开着时的键；不归列表管的交回 `false`。
    #[lean]
    fn menu_key(&mut self, key: Key, mods: u8) -> bool {
        let choosing = self.choosing();
        // 保底：换会话的时候已经关了（见 [`App::parted`]）。
        if choosing && self.menu.as_ref().is_some_and(|m| m.of.is_some_and(|s| s != self.view.sid)) {
            self.menu = None;
            return true;
        }
        if choosing && (self.picking(key, mods) || self.preset_key(key, mods)) {
            return true;
        }
        let Some(menu) = &mut self.menu else { return false };
        match (keys::act(key, mods, menu.group()), key) {
            (Some(opt::LIST_UP), _) | (None, Key::Up) => menu.step(false),
            (Some(opt::LIST_DOWN), _) | (None, Key::Down) => menu.step(true),
            (None, Key::PgUp | Key::PgDn) if choosing => menu.page(key == Key::PgDn, self.input_y),
            (_, Key::Esc) => {
                self.menu = None;
                self.hushed = !choosing;
            }
            (_, Key::Tab | Key::Enter) if mods == 0 => {
                let (kind, pick) = (menu.kind, menu.pick());
                if matches!(kind, Kind::Models | Kind::Efforts) {
                    self.pick(true);
                    return true;
                }
                self.menu = None;
                if kind == Kind::Sessions {
                    self.go(&pick);
                } else if key == Key::Tab {
                    let mut full = String::from("/");
                    full.push_str(&pick);
                    self.input.replace(&full);
                    self.refresh_menu();
                } else {
                    // 命令照样记进输入历史。
                    let mut full = String::from("/");
                    full.push_str(&pick);
                    // 光一个 `/loop` 会让模型自己找事做，`/delete` 删了找不回来：没有打全的不当场办，补全了等人往后写、再按一次。
                    let wait = matches!(&*pick, "loop" | "delete") && self.input.text() != full;
                    if wait && pick == "loop" {
                        full.push(' ');
                    }
                    self.input.replace(&full);
                    if wait {
                        self.refresh_menu();
                        if pick == "delete" {
                            self.brink();
                        }
                    } else {
                        self.submit(false);
                    }
                }
            }
            // 列表不管的键里只有这几个照常，列表留着。别的不起作用（照旧版）：它们改的、打开的是列表后面的东西。退出也不起作用：
            // 默认的 Ctrl+D 在会话列表里是删除，容易按错。
            _ => return choosing && !matches!(keys::act(key, mods, 0), Some(opt::CLEAR | opt::REDRAW | opt::SUSPEND | opt::PAGE_UP | opt::PAGE_DOWN | opt::BOTTOM)),
        }
        true
    }

    /// 后台面板开着时的键；没开的时候见 [`App::walk`]。不归它们管的交回 `false`。
    fn jobs_key(&mut self, key: Key, mods: u8) -> bool {
        let Some(p) = &mut self.panel else {
            // 平常的 ↓ 走不到那里：有后台命令、子代理，或者首页列着会话，才有地方去。
            let any = self.focus != Focus::Input || key == Key::Down && (self.crew.is_some() || self.recents.is_some() || self.core.standing(self.view.sid).0 > 0);
            return any && self.walk(key, mods);
        };
        match (keys::act(key, mods, keys::PANEL), key) {
            (Some(opt::JOB_UP), _) | (None, Key::Up) => p.step(false),
            (Some(opt::JOB_DOWN), _) | (None, Key::Down) => p.step(true),
            (Some(opt::JOB_STOP), _) => {
                if let Some((sid, n)) = p.running() {
                    self.core.stop_jobs(sid, (n, n), Some(false), &mut self.lp);
                }
            }
            // 带着修饰键的也归面板：不然 Ctrl+Enter 会把底下的草稿发出去。
            (None, Key::Enter) => p.enter(),
            (None, Key::Esc) => self.panel = None,
            _ => return false,
        }
        true
    }

    fn key(&mut self, key: Key, mods: u8) {
        let act = keys::act(key, mods, 0);
        if (self.view.sel.is_some() || self.boxed() || self.side.is_some()) && self.picked_key(key, matches!(act, Some(opt::CLEAR))) {
            return;
        }
        if matches!(act, Some(opt::PASTE)) && self.read_clip(key, mods) {
            return;
        }
        // 面板盖着的列表（面板开着时粘贴一条命令）看不见，不收键。
        if self.menu.is_some() && self.panel.is_none() && self.menu_key(key, mods) || self.jobs_key(key, mods) {
            return;
        }
        let busy = self.busy();
        let now = fmt::mono_ms();
        match (act, key) {
            (Some(opt::CLEAR), _) if self.copy_input() => {}
            (Some(opt::CLEAR), _) => {
                if self.input.clear() {
                    self.refresh_menu();
                    self.say(tx::INPUT_CLEARED.get(), false);
                } else if busy {
                    self.interrupt();
                } else if !self.boxed() {
                    self.say_keys(tx::EXIT_HINT.get());
                }
            }
            (Some(opt::QUIT), _) if self.input.is_empty() && self.panel.is_none() => self.quit = true,
            // 清屏；回答进行中不清。终端被别的输出弄花了也按它，所以两种情况下都整屏重画。
            (Some(opt::REDRAW), _) => {
                self.scr.reset(self.geo.w, self.geo.h);
                self.lp.timer(0, T_IDLE);
                if busy {
                    self.say(tx::NO_CLEAR.get(), false);
                } else {
                    self.view.clear();
                }
            }
            // 停着的时候窗口变了，SIGWINCH 发给的是 shell：回来以后重读大小。
            (Some(opt::SUSPEND), _) => {
                self.untell();
                self.quit |= !self.term.suspend();
                // 停着的时候终端归 shell 用。
                self.tell.forget();
                self.resize();
                self.lp.timer(0, T_IDLE);
            }
            (Some(opt::HISTORY), _) if self.panel.is_none() => self.open_history(),
            (Some(opt::EDITOR), _) if self.panel.is_none() => self.compose(),
            (_, Key::Esc) if self.clip.is_some() && self.unpaste() => {}
            // 上边框写着 Esc 取消：回答进行中也先取消编辑。改过的字按 ↑ 找得回。
            (_, Key::Esc) if self.input.editing.is_some() => {
                self.input.clear();
                self.refresh_menu();
            }
            (_, Key::Esc) if self.input.bang() && self.input.is_empty() => self.input.turn(false),
            (_, Key::Esc) if busy => {
                if now - self.esc_at <= opt::ESC_WINDOW_MS.get() as u64 {
                    // 这一对用掉了：紧接着的下一次 Esc 重新算头一次。
                    self.esc_at = 0;
                    // 停的是 `/compact` 的话，它前面那一轮不撤。
                    self.undo = self.input.is_empty() && !self.core.compacting(self.view.sid);
                    self.interrupt();
                } else {
                    self.esc_at = now;
                    self.say(tx::ESC_HINT.get(), false);
                }
            }
            // 看着的子代理没有在工作：回主会话。
            (_, Key::Esc) if self.crew.is_some() && self.input.is_empty() && self.homeward() => {}
            (_, Key::Enter) if mods & !CTRL == 0 => self.submit(mods != 0),
            (Some(opt::PAGE_UP | opt::PAGE_DOWN), _) => {
                let by = self.view.page();
                self.view.scroll(&self.core, if matches!(act, Some(opt::PAGE_UP)) { -by } else { by });
            }
            (Some(opt::BOTTOM), _) => self.view.bottom(),
            (Some(opt::EFFORT_UP | opt::EFFORT_DOWN), _) => self.shift(matches!(act, Some(opt::EFFORT_UP))),
            // 面板开着时不改输入框。
            _ if self.panel.is_some() => {}
            (None, Key::Tab) if mods == 0 && self.complete() => {}
            (None, Key::Left) if mods == 0 && self.input.is_empty() && self.retreat() => {}
            _ => {
                if self.input.key(key, mods, self.geo.text_w) {
                    self.hushed = false;
                    self.refresh_menu();
                }
            }
        }
    }

    /// 粘贴的按键：在光标那里放一个块占着位置，开始读剪贴板；打字不等它。开着能搜索的列表的，不放块，读到的字当成搜索的字。同一个地方的前一下
    /// 还没有读到的不再读，别的地方的就不要了。后台面板、开着的列表自己用着这个按键的，交回假。
    #[cold]
    #[inline(never)]
    fn read_clip(&mut self, key: Key, mods: u8) -> bool {
        let list = self.menu.as_mut().filter(|m| m.kind != Kind::Commands);
        let group = if self.panel.is_some() { keys::PANEL } else { list.as_ref().map_or(0, |m| m.group()) };
        if group != 0 && keys::act(key, mods, group).is_some() {
            return false;
        }
        let list = list.filter(|m| m.kind.finds());
        let finds = list.is_some();
        if list.map_or_else(|| self.input.asked(), |m| core::mem::replace(&mut m.pasting, true)) {
            return true;
        }
        if finds {
            self.input.release();
            self.read_in(String::new());
        } else {
            self.pend("");
        }
        true
    }

    /// 终端贴进来的一段字：开着能搜索的列表的当成搜索的字。像是拖进来的文件的，和按键粘贴一样放一个块占着位置，另一个线程去认；是一个命令的（`/help`）
    /// 不算。都不是的交回假。
    #[cold]
    #[inline(never)]
    fn dropped(&mut self, s: &str) -> bool {
        if self.choosing() && self.search(s) {
            return true;
        }
        let like = super::input::like_files(s) && menu::asked(s, self.core.ephemeral()).is_none_or(str::is_empty);
        if like {
            self.pend(s);
        }
        like
    }

    /// 放一个块占着位置，开始读；`said` 是拖进来的原文，空的是读剪贴板。框里前一块还没有读到、别处拖进来的还没有认完的，排在它后面。
    #[cold]
    #[inline(never)]
    fn pend(&mut self, said: &str) {
        let later = self.clip.is_some() && (self.input.held() || self.input.drops());
        if !later {
            self.input.release();
        }
        let placed = self.input.hold(said, later);
        self.refresh_menu();
        // 块满了：拖进来的已经照原文放进去了，剪贴板里的没有地方放。
        if !placed {
            if said.is_empty() {
                self.say(tx::PASTE_FULL.get(), false);
            }
            return;
        }
        if !later {
            self.read_in(said.into());
        }
    }

    /// 开始读，见 [`App::pend`]。框里是要运行的命令、`/命令` 的，文件和图都写成路径：命令要的是路径。
    #[cold]
    #[inline(never)]
    fn read_in(&mut self, said: String) {
        // 列表里搜的只要字。
        let name = self.input.holds() as u8 * clip::NAME;
        let plain = self.input.bang() || menu::asked(self.input.text(), self.core.ephemeral()).is_some();
        let most = (opt::CLIP_S.get() * 1000, (opt::PASTE_MAX_MB.get() as u64) << 20);
        clip::start(&mut self.clip, &self.core, Some(self.view.sid), most, &self.input.images(), said, name | plain as u8 * clip::PATHS);
        // 写着别的提示的，等它到时候再说。
        if self.toast.is_none() {
            self.lp.timer(CLIP_MS, T_TOAST);
        }
    }

    /// 剪贴板读好了的话，读到的换掉那个块，没有读到的去掉它、说为什么；等着它的话这时发送，少了一样的不发。块被人删掉了、列表关掉了的，
    /// 什么都不做。
    #[cold]
    #[inline(never)]
    fn clipped(&mut self) {
        let Some((got, mut last)) = clip::done(&mut self.clip) else { return };
        let (held, list) = (self.input.holds(), self.menu.as_mut().is_some_and(|m| core::mem::take(&mut m.pasting)));
        let (mut all, mut why) = (Vec::new(), String::new());
        for clip in got {
            if let Clip::File(path, kind @ 1..) = &clip
                && !list
            {
                all.push((super::input::named(path, *kind == acp::FOLDER), path.clone()));
                continue;
            }
            // 图不能当成搜索的字。
            match words::pasted(if held || !matches!(clip, Clip::Image(_)) { clip } else { Clip::Nothing }, &mut last) {
                Ok(one) => all.push(one),
                Err(bad) => why = bad,
            }
        }
        let send = self.input.sending.take();
        if list {
            all.iter().for_each(#[cold] |s| _ = self.search(&s.1));
        } else if held {
            self.input.fill(all);
            self.refresh_menu();
        }
        // 后面还排着的接着读，发送也等它。
        if let Some(said) = self.input.next_held() {
            self.input.sending = send.filter(#[cold] |_| why.is_empty());
            self.read_in(said);
        }
        if !held && !list {
            return;
        }
        self.not_waiting();
        if !why.is_empty() {
            self.say(&why, false);
        } else if let Some(now) = send
            && self.clip.is_none()
        {
            self.submit(now);
        }
        // 马上画，不等下一帧。
        (self.dirty, self.last_draw) = (true, 0);
    }

    /// 等着剪贴板时按 Esc：等着发送的先只是不发，再按就不贴了。框里没有在等的交回假。
    #[cold]
    #[inline(never)]
    fn unpaste(&mut self) -> bool {
        let held = self.input.held();
        if held && self.input.sending.take().is_none() {
            self.input.release();
        }
        held
    }

    /// 不再等剪贴板、不再等着发送的话，收掉说在等的那一句。
    #[cold]
    fn not_waiting(&mut self) {
        let what = self.waiting();
        self.toast.take_if(#[cold] |t| what != Some(&*t.text) && [tx::CLIP_READ, tx::CLIP_WAIT].iter().any(#[cold] |w| t.text == w.get()));
    }

    /// 有选中的字：再复制一次、取消选中，都只管选中的字，不当成停下 AI。交回是不是这样的一个键。
    #[cold]
    #[inline(never)]
    fn picked_key(&mut self, key: Key, again: bool) -> bool {
        if !(again || key == Key::Esc) {
            return false;
        }
        let mine = self.view.picked() || self.holds();
        if mine {
            if again {
                self.copied();
            }
            self.view.drop_pick();
            self.loose();
        }
        mine
    }

    /// 屏幕的第 `x` 列在正文一行的内容（槽后面）里是第几列。
    fn col(&self, x: u16) -> u16 {
        x.saturating_sub(self.geo.box_x + self.geo.indent + 2)
    }

    /// 同上，槽是负的：点正文照它认，见 [`View::target`]。固定在顶上的那句话不缩进。
    #[inline]
    fn cell(&self, (x, y): (u16, u16)) -> u16 {
        let indent = if self.view.pinned_at(y - 1) { 0 } else { self.geo.indent };
        x.wrapping_sub(self.geo.box_x + indent + 2)
    }

    /// 开着的列表占几行，没地方画的关掉。`/status` 先照现在的数重写。
    #[lean]
    pub(super) fn listed(&mut self, room: u16) -> u16 {
        if self.menu.as_ref().is_some_and(|m| m.kind.shows()) {
            self.restate(room);
        }
        // 问删不删的那一句弹在列表上面：窗口矮的时候列表让出地方，不能看不见它就删了。
        let asked = self.menu.as_ref().and_then(Menu::question).map_or(0, #[cold] |t| t.height(&self.geo));
        let room = room.saturating_sub(asked).max(room.min(3));
        self.reach(room);
        self.menu.iter_mut().filter(#[cold] |m| !m.stale()).filter_map(#[cold] |m| m.roll.as_mut()).for_each(#[cold] |r| (r.seen, r.fresh) = (true, false));
        self.preview(room);
        self.menu.take_if(|m| m.height(room) == 0);
        self.menu.as_ref().map_or(0, |m| m.height(room))
    }

    /// 会话像是卡住了：真是的话，状态行上写明，写一个能点的「压缩」。
    #[lean]
    fn stuck(&mut self) {
        let (core, sid, view) = (&self.core, self.view.sid, &self.view);
        if let Some(failed) = core.clogged(sid, view.used(core).used, core.window(sid)) {
            let lit = self.hand.as_ref().map_or(Spot::None, |h| h.lit);
            let (names, lit) = (words::used(core, sid), [lit == Spot::Usage, lit == Spot::Compact]);
            self.compact_x = footer::stuck(&self.geo, names, &view.cost, failed, lit, &mut self.jobs_at, &mut self.usage_x, &mut self.line);
        }
    }

    /// 鼠标在状态行上的哪里。
    #[cold]
    fn foot(&self, x: u16) -> Spot {
        if self.jobs_at.has(x, self.foot_y) {
            Spot::Jobs
        } else if (self.usage_x..self.geo.text_x + self.geo.text_w).contains(&x) {
            if x < self.compact_x { Spot::Usage } else { Spot::Compact }
        } else {
            Spot::None
        }
    }

    fn spot(&self, (x, y): (u16, u16)) -> Spot {
        if self.geo.small() {
            Spot::None
        } else if self.view.bar.is_some() {
            Spot::Bar
        } else if x >= self.geo.w {
            Spot::Side(y)
        } else if y == self.foot_y {
            self.foot(x)
        } else if y > self.foot_y {
            self.mate((x, y))
        } else if y >= self.input_y {
            if x >= self.geo.box_x && x < self.geo.box_x + self.geo.box_w { Spot::Input } else { Spot::None }
        } else if self.panel.is_some() && self.panel_at.has(x, y) {
            Spot::Panel(y - self.panel_at.y)
        } else if self.below.1 > 0 && y as u32 + 1 == self.input_y as u32 {
            if x >= self.below.0 && x < self.below.1 { Spot::Bottom } else { Spot::None }
        } else if y < self.panel_at.y && y.wrapping_sub(self.body_h + 3) < self.queued {
            let k = y - self.body_h - 3;
            let end = self.ends.get(k as usize).map_or(0, |&e| e);
            if x >= self.geo.text_x && x < end { Spot::Queued(k) } else { Spot::None }
        } else if y >= 1 && y - 1 < self.body_h && y < self.cover {
            self.view.at(y - 1).map_or(Spot::None, Spot::Body)
        } else {
            self.on_list(x, y)
        }
    }

    /// 鼠标在能选的列表的第几行。
    #[cold]
    fn on_list(&self, x: u16, y: u16) -> Spot {
        let on = self.panel_at.has(x, y) && self.menu.as_ref().is_some_and(#[cold] |m| !m.kind.shows());
        if on { Spot::List(y - self.panel_at.y) } else { Spot::None }
    }

    /// 鼠标在能选的列表上：选中底下的那一条，列表先滚 `by` 条；底下没有一条的交回 `false`。
    #[cold]
    #[inline(never)]
    fn point(&mut self, by: isize) -> bool {
        // 确认了要删、在等安静的时候不换选中的：删的就是它。
        let (Spot::List(row), Some(m)) = (self.spot(self.at), self.menu.as_mut().filter(#[cold] |m| m.ask < 2)) else { return false };
        let was = m.sel;
        let on = m.point(&self.geo, (self.at.0, row), self.panel_at.h, by);
        if m.sel != was {
            if m.kind == Kind::Presets {
                m.about.clear();
            }
            // 换了一条，和按 ↑ ↓ 一样不再问要不要删。
            self.unask(None);
            self.dirty = true;
            self.lp.timer(opt::FRAME_MS.get() as u64, T_FRAME);
        }
        on
    }

    /// 列表问着删不删的时候来了 `input`：除了问它的那个键，按什么键、贴字、点鼠标、滚滚轮都当场不再问，确认过了、在等安静的也是。放在最前面：
    /// 后面有的键不经过列表（选中了字的 `Esc`、`Ctrl+C`），有的没有做成事。只移动鼠标的，换了选中的那一条才不问，那时没有 `input`。
    #[lean]
    fn unask(&mut self, input: Option<&term::Input>) {
        // 等着删当前的会话：按了别的键、贴了字的就不等了；点了一下的，点的可能还是列表里那一条，从头等。
        self.brink = match input {
            Some(term::Input::Key(Key::Enter, _)) => self.brink,
            Some(term::Input::Key(..) | term::Input::Paste(_)) => 0,
            Some(term::Input::Mouse(Act::Press, ..)) => self.brink.min(1),
            _ => self.brink,
        };
        let Some(m) = self.menu.as_mut().filter(|m| m.asking()) else { return };
        let stays = match input {
            Some(term::Input::Key(key, mods)) => (*key, *mods) == (Key::Char('d'), if m.kind == Kind::Sessions { CTRL } else { 0 }),
            Some(term::Input::Mouse(act, ..)) => *act != Act::Press,
            Some(term::Input::Focus(_)) => true,
            _ => false,
        };
        if stays {
            return;
        }
        let asked = m.ask > 0;
        m.unask();
        self.dirty = true;
        // 预设问的那一句在提示里。
        if asked && m.kind == Kind::Presets && core::mem::take(&mut self.held) {
            self.toast = None;
            self.wait();
        }
    }

    #[cold]
    fn hand(&mut self) -> &mut Hand {
        self.hand.get_or_insert_default()
    }

    /// 换了会话：按着的、底下的、问过的路径（工作目录不一样）都是上一个会话的。
    #[cold]
    fn forget_hand(&mut self) {
        *self.hand() = Hand::default();
        self.view.hand = true;
        self.unbar();
    }

    /// 开着面板或者列表。
    fn boxed(&self) -> bool {
        self.panel.is_some() || self.menu.is_some()
    }

    /// 开着列表、面板，有子代理、选中了字，或者鼠标在输入框里、侧边栏上的时候，滚轮滚 `n` 格（正文是 `by` 行）归不归它们；不归的交回 `false`，照平常滚正文。
    #[cold]
    #[inline(never)]
    fn rolled(&mut self, n: isize, by: isize) -> bool {
        match self.spot(self.at) {
            Spot::List(_) => _ = self.point(n),
            Spot::Input if self.view.sel.is_none() => self.input.roll(n),
            // 从别处按着拖过来的，滚的还是那边。窗口刚变窄、没有侧边栏了的，记着的位置还在外面，照平常滚。
            Spot::Side(_) if self.side.is_some() && (self.aside() || self.hand().press.is_none()) => {
                self.roll_side(by);
                // 松开了的，选中的不跟着鼠标走。
                if self.hand().press.is_some() {
                    self.tug(0);
                }
                self.hover();
            }
            _ => return self.boxed() && self.roll(n) || self.crew.is_some() && self.roll_crew(n) || self.view.sel.is_some() && self.wheel(by),
        }
        true
    }

    /// 滚轮在只看的列表上：滚它，一格一行；不在它上面的交回 false。
    #[lean]
    fn roll(&mut self, by: isize) -> bool {
        let on = self.panel_at.has(self.at.0, self.at.1);
        // 按着拖的时候，选中的那一头一起动。
        if self.hand.as_ref().is_some_and(#[cold] |h| h.press.is_some()) && self.tug(by) {
            return true;
        }
        let Some(m) = self.menu.as_mut().filter(|m| on && m.kind.shows()) else { return false };
        m.roll(by, self.input_y);
        true
    }

    /// 按着拖的时候滚轮连选中的那一头一起动；不是在拖的交回 false。
    #[cold]
    fn wheel(&mut self, by: isize) -> bool {
        // 离开了按下的那一格，或者已经选到了字。
        let (at, picked) = (self.at, self.view.picked());
        let on = self.hand().press.as_ref().is_some_and(#[cold] |p| picked || (p.0, p.1) != at);
        if on {
            self.drag(by);
        }
        on
    }

    /// 按着拖：选中的那一头跟着鼠标，画面先滚 `by` 行。
    #[cold]
    fn drag(&mut self, by: isize) {
        let rows = self.body_h.min(self.cover.saturating_sub(1));
        let (x, y) = self.at;
        self.view.pull(&self.core, &self.geo, (self.col(x), y as i32 - 1), rows, by);
        self.dirty |= self.view.sel.is_some();
    }

    /// 鼠标停下来了：底下像是能点的，才去细认。别的只是记着它在哪。
    fn rest(&mut self) {
        let near = match self.spot(self.at) {
            Spot::Jobs | Spot::Usage | Spot::Compact | Spot::Bottom | Spot::List(_) | Spot::Panel(_) | Spot::Mate(_) | Spot::Queued(_) | Spot::Side(_) | Spot::Seat(_) => true,
            Spot::Body(_) => self.at.0 + 1 == self.geo.w || self.view.maybe(self.at.1 - 1, self.col(self.at.0)),
            _ => false,
        };
        if near && self.hand.is_none() {
            self.mouse(Act::Move);
        }
    }

    /// 正文右边的滚动条，照旧版的 `bar_mouse`：鼠标在那一列上才露出来，按在滑块上拖着走，按在别处的滑块先跳过来；松开以前鼠标都归它。
    /// 不归它的收起来，交回 `false`。
    #[cold]
    #[inline(never)]
    fn bar(&mut self, act: Act) -> bool {
        let (at, y) = self.term.1.at(self.at, (self.geo.w + self.scr.side, self.geo.h));
        self.at = at;
        // 正文区从第二行起。
        let (y, held) = (y - term::CELL, self.view.held());
        if held && act == Act::Drag {
            self.view.slide(&self.core, y);
            self.dirty = true;
            return true;
        }
        let bar = self.view.bar.take();
        let was = bar.is_some();
        // 从别处按着拖过来的、在这里松开的，是别处的事。
        let on = at.0 + 1 == self.geo.w && act != Act::Drag && (held || act != Act::Release) && self.view.tall() && matches!(self.spot(at), Spot::Body(_));
        if on {
            // 在别处按着、没有收到松开的，到这里算松开了：停着的画面接着跟。
            self.dirty |= self.view.let_go();
            self.view.bar = Some(bar.unwrap_or_default().free());
            if act == Act::Press {
                self.view.grab(&self.core, y);
            }
            // 亮着的、指针的样子跟着换。
            self.hand().press = None;
            self.hover();
        }
        if on || was {
            self.term.fine(self.view.held());
            self.dirty |= on != was || held || act == Act::Press;
        }
        on || held && act == Act::Release
    }

    /// 换了会话、窗口变了大小：滚动条收起来，按着的不作数了。
    #[cold]
    fn unbar(&mut self) {
        self.view.bar = None;
        self.term.fine(false);
    }

    /// 松开的时候才算点击，要和按下时是同一格。按下以后正文挪了的，点的仍是按下时那里的东西。按着拖过几格的是选中，松开就复制。
    #[cold]
    #[inline(never)]
    fn mouse(&mut self, act: Act) {
        // 窗口太小、什么都看不见的时候不收，同按键（见 [`App::on_input`]）：按着的不算了。
        if self.geo.small() {
            self.hand().press = None;
            self.dirty |= self.view.let_go();
            return self.ask();
        }
        // 在最右一列的、正按着滚动条的先给它，它不要的照平常办。
        if (self.view.bar.is_some() || self.at.0 + 1 == self.geo.w) && self.bar(act) {
            return;
        }
        let at = self.at;
        self.hand();
        if !self.view.hand {
            self.view.aim(&self.core, &self.geo);
        }
        if !matches!(act, Act::Drag) {
            self.dirty |= self.view.let_go();
        }
        if matches!(act, Act::Move | Act::Press) {
            self.point(0);
        }
        match act {
            Act::Press => {
                // 不报告移动的终端：按下的时候才知道鼠标在哪。
                self.hand().press = None;
                self.hover();
                let spot = self.spot(at);
                self.hand().press = Some((at.0, at.1, spot));
                if matches!(spot, Spot::List(_) | Spot::Queued(_) | Spot::Seat(_)) {
                    self.mark(spot);
                }
                self.dirty |= self.view.picked();
                // 平常点一下正文，走不到框里那一份。
                if self.boxed() || self.side.is_some() {
                    self.grab();
                }
                self.view.sel = matches!(spot, Spot::Body(_)).then(|| self.view.pos(at.1 - 1, self.col(at.0))).flatten().map(|p| (p, p));
                if let Spot::Input = spot {
                    self.in_box(false);
                }
            }
            // 没有收到按下的那一下：选中过的留着，画面也不停住（没有松开叫它接着跟）。
            Act::Drag => match self.hand().press {
                Some((_, _, Spot::Input)) => self.in_box(true),
                Some(_) => {
                    if !self.tug(0) {
                        self.drag(0);
                    }
                }
                None => {}
            },
            Act::Release => {
                if let Some((x, y, spot)) = self.hand().press.take() {
                    let took = if let Spot::Input = spot {
                        self.copy_input();
                        true
                    } else {
                        (self.view.picked() || self.boxed() || self.side.is_some()) && self.copied()
                    };
                    if !took && (x, y) == at {
                        if self.hand().opens {
                            self.open();
                        } else {
                            self.click(spot, x);
                        }
                    }
                }
            }
            // 没有按着键的移动：松开的那一下没有收到。面板里停在哪一条上就选中哪一条。
            Act::Move => {
                self.hand().press = None;
                if let (Spot::Panel(row), Some(p)) = (self.spot(at), &mut self.panel) {
                    self.dirty |= p.point(row);
                }
            }
        }
        // 松开了，什么都没有选中。
        if (self.boxed() || self.side.is_some()) && self.hand().press.is_none() && !self.holds() {
            self.loose();
        }
        self.hover();
        self.ask();
    }

    /// 按在列表、首页的会话上：记下是哪一条，见 [`App::tap`]。按在等着送的一句上：松开以前前面的可能送走了，记下是哪一句。
    #[cold]
    fn mark(&mut self, spot: Spot) {
        let key = match spot {
            Spot::Queued(k) => self.core.waiting(self.view.sid).get(k as usize).map(|s| s.text.clone()),
            Spot::Seat(i) => self.recent(i),
            _ => self.menu.as_ref().map(Menu::pick),
        }
        .unwrap_or_default();
        self.hand().key = key;
    }

    #[cold]
    #[inline(never)]
    fn click(&mut self, spot: Spot, x: u16) {
        match spot {
            Spot::None | Spot::Input | Spot::Bar => return,
            Spot::Jobs => (self.menu, self.panel) = (None, Some(Panel::of(self.view.sid))),
            Spot::Panel(row) => {
                if let Some(p) = &mut self.panel {
                    p.click(row);
                }
            }
            Spot::Usage => self.open_sheet(Kind::Status),
            Spot::Compact if self.must_wait(true) => {}
            Spot::Compact => self.command("compact"),
            Spot::Bottom => self.view.bottom(),
            Spot::Queued(k) => self.unsay(k as usize),
            Spot::List(_) => {
                if self.point(0) {
                    self.tap();
                }
            }
            Spot::Body(at) => self.view.click(&self.core, at, self.cell((x, self.at.1))),
            Spot::Mate(row) => self.tap_crew(row),
            Spot::Side(y) => self.tap_side(y),
            Spot::Seat(_) => {
                let id = core::mem::take(&mut self.hand().key);
                self.enter_recent(&id);
            }
        }
        self.dirty = true;
    }

    /// 鼠标在输入框里按下、按着拖（照旧版的 `input/mouse.rs`）：放光标，选字；双击选一个词，当场复制。
    #[lean]
    fn in_box(&mut self, drag: bool) {
        let (g, at, now) = (self.geo, self.at, fmt::mono_ms());
        let from = (at.0 as i32 - g.text_x as i32, at.1 as i32 - self.input_y as i32 - 1);
        let at = self.input.point(from, (g.text_w, self.foot_y - self.input_y - 2), drag);
        self.dirty = true;
        if drag {
            return;
        }
        // 点进框里，就不再选中着下面的会话。
        if let Focus::Seat(_) = self.focus {
            self.focus = Focus::Input;
        }
        let last = self.hand().last.replace((now, at));
        if last.is_some_and(#[cold] |(t, p)| p == at && now - t < opt::DOUBLE_CLICK_MS.get() as u64) {
            (self.hand().last, self.hand().press) = (None, None);
            self.input.pick_word();
            self.copy_input();
        }
    }

    /// 复制输入框里选着的字，照旧选着。没有选着的交回 `false`。
    #[cold]
    fn copy_input(&mut self) -> bool {
        let text = self.input.chosen();
        let any = text.is_some();
        if any {
            self.copy(text);
        }
        any
    }

    /// 把鼠标底下的链接、路径交给打开它的程序。
    #[cold]
    #[inline(never)]
    fn open(&mut self) {
        let Some(h) = &self.hand else { return };
        let (own, all) = (opt::OPENER.get() != 0, opt::OPENER.text(OPENERS));
        let try_one = |k| match base_opt::nth(all, '\n', k) {
            "" => false,
            line => self.core.launch(line, &h.under, !own && k == 0),
        };
        if !try_one(0) && !try_one(1) {
            self.say(if own { tx::NOT_OPENED } else { tx::NO_OPENER }.get(), false);
        }
    }

    /// 鼠标底下的像本机的路径，就问一次它在不在。同时只问一个：硬盘不回话的时候不越堆越多。
    #[cold]
    #[inline(never)]
    fn ask(&mut self) {
        let Some(h) = &mut self.hand else { return };
        if h.look.is_none() && !h.said.is_empty() && !web(&h.said) {
            h.look = Some(Look::new(self.core.cwd(self.view.sid), &h.said));
        }
    }

    /// 路径问完了。鼠标已经挪到了别的上面的，接着问那一个。
    #[cold]
    fn looked(&mut self) {
        if self.hand().look.is_some() {
            self.hover();
            self.ask();
        }
    }

    /// 鼠标底下的东西可能换了（动了鼠标，画面变了，路径问完了）：指针、亮着的字、状态行上的地址跟着换。没有换就什么都不画。
    #[cold]
    #[inline(never)]
    fn hover(&mut self) {
        // 点过以后、画出来以前不认：下一帧画完再看；窗口太小的不画正文，不等它。终端借出去了的不往里写。
        if self.child.is_some() || self.body_h > 0 && !self.geo.small() && self.view.at(0).is_none() {
            return;
        }
        let Some(mut h) = self.hand.take() else { return };
        // 正拖着选字的时候，底下的东西不是要点的。
        let drag = match &h.press {
            Some(p) => self.view.picked() || self.holds() || matches!(p.2, Spot::Input),
            None => false,
        };
        let spot = if drag { Spot::None } else { self.spot(self.at) };
        let (y, x) = (self.at.1.wrapping_sub(1), self.col(self.at.0));
        let over = match spot {
            Spot::Body(_) => self.view.target(y, self.cell(self.at)),
            _ => None,
        };
        // 按着的时候还是按下那里的，拖起来了就没有。
        if drag || h.press.is_none() {
            // 一行正好从链接开始的话，它左边的留白不是链接。
            let on = matches!(spot, Spot::Body(_)) && self.at.0 >= self.geo.box_x + self.geo.indent + 2;
            let link = String::from(if on { self.view.link(y, x) } else { "" });
            let word = if on && link.is_empty() { self.under(y, x, &mut h) } else { None };
            h.place = word.as_ref().map(|w| (w.1, w.2));
            h.said = word.map_or(link, |w| w.0);
        }
        let (mut found, mut other) = (String::new(), false);
        if let Some(l) = &h.look
            && let Some(to) = l.found()
        {
            other = l.said != h.said;
            if !other {
                found.push_str(&to);
            }
        }
        // 问完了的是别的：不要了，移回来重新问。
        if other {
            h.look = None;
        }
        h.opens = web(&h.said) || !found.is_empty();
        let mark = h.place.filter(|_| h.opens);
        // 链接总写出地址，路径要在才写。
        let under = if found.is_empty() && h.place.is_none() { h.said.clone() } else { found };
        let lit = if matches!(spot, Spot::Jobs | Spot::Usage | Spot::Compact | Spot::Bottom | Spot::Mate(_) | Spot::Queued(_) | Spot::Seat(_) | Spot::Bar) { spot } else { Spot::None };
        // 侧边栏的代码不和鼠标的在一起，没有它就不去载入。
        if self.side.is_some() {
            self.near_side();
        }
        let hit = matches!(spot, Spot::Side(y) if self.beside(y) != side::Hit::None);
        self.term.pointer(over.is_some() || h.opens || lit != Spot::None || hit);
        if over != self.view.over || mark != self.view.mark || under != h.under || lit != h.lit {
            (self.view.over, self.view.mark, h.under, h.lit) = (over, mark, under, lit);
            self.dirty = true;
            self.lp.timer(opt::FRAME_MS.get() as u64, T_FRAME);
        }
        self.hand = Some(h);
    }

    pub fn on_input(&mut self, input: term::Input) {
        if self.brink > 0 || self.menu.as_ref().is_some_and(Menu::asking) {
            self.unask(Some(&input));
        }
        if let term::Input::Mouse(act, x, y) = input {
            self.at = (x, y);
            if act == Act::Move && self.hand.is_none() {
                return self.lp.timer(REST_MS, T_REST);
            }
            return self.mouse(act);
        }
        if let term::Input::Focus(on) = input {
            self.blur = !on;
            // 离开的时候可能换过配色。刚问过的，接着按键不再问。
            if on {
                self.keyed = term::ask_again();
                // 别的窗口里可能说了话、删了会话。
                if self.geo.home {
                    self.renew_recents();
                }
                self.look_again();
            }
            // 走得快慢变了，不等上一拍。
            return self.lp.timer(0, T_TICK);
        }
        self.typed = true;
        // 窗口太小、什么都看不见的时候只收退出（默认 Ctrl+D，不管框里有没有字）和停下回答（默认 Ctrl+C，不清看不见的字）：别的键
        // 会改看不见的东西（照旧版的配置界面）。
        if self.geo.small() {
            let term::Input::Key(k, m) = input else { return };
            match keys::act(k, m, 0) {
                Some(opt::QUIT) => self.quit = true,
                Some(opt::CLEAR) if self.busy() => self.interrupt(),
                _ => {}
            }
            return;
        }
        if !matches!(input, term::Input::Wheel(_)) && core::mem::take(&mut self.held) {
            self.toast = None;
            // 它盖着的时候可能在等硬盘：接着说。
            self.wait();
        }
        match input {
            term::Input::Key(k, m) => self.key(k, m),
            term::Input::Paste(s) => {
                // 标点开头的可能是 `/路径`、引号，`f` 是 `file://`：别的不走少用的代码。
                let odd = self.menu.is_some() || s.as_bytes().first().is_some_and(|b| matches!(b, ..b'0' | b'~' | b'f'));
                if !odd || !self.dropped(&s) {
                    self.input.paste(s);
                    self.refresh_menu();
                }
            }
            term::Input::PasteTooBig => self.say_num(tx::PASTE_TOO_BIG, opt::PASTE_MAX_MB.get() as u64, false),
            term::Input::Wheel(n) => {
                let by = n as isize * opt::WHEEL_ROWS.get() as isize;
                let over = self.boxed() || self.crew.is_some() || self.view.sel.is_some() || self.at.1 >= self.input_y || self.at.0 >= self.geo.w;
                if !(over && self.rolled(n as isize, by)) {
                    self.view.scroll(&self.core, by);
                }
            }
            term::Input::Mouse(..) | term::Input::Focus(_) => {}
        }
        if self.clip.is_some() {
            self.not_waiting();
        }
        self.dirty = true;
    }

    /// 正文的这一格底下像路径的一截，见 `View::word`；是一块的话读日志才知道是哪个文件，还在 `h` 说的那一块里的不再读。
    #[cold]
    #[inline(never)]
    fn under(&mut self, y: u16, x: u16, h: &mut Hand) -> Option<(String, Pos, Pos)> {
        let (sid, file, on) = (self.view.sid, Cell::new(0), Cell::new(h.row));
        let mut word = self.view.word(y, x, &#[cold] |(row, a, z), name, n| {
            if (h.row, h.wide) == (row, self.view.width) && h.place == Some((a, z)) {
                return Some(h.said.clone());
            }
            on.set(row);
            file.set(n);
            if n > 0 { Some(String::new()) } else { self.core.image(sid, row, name) }
        });
        (h.row, h.wide) = (on.get(), self.view.width);
        if let Some(w) = word.as_mut().filter(|_| file.get() > 0) {
            w.0 = self.view.filed(&self.core, h.row, file.get());
        }
        word
    }

    /// 核心的一件事：更新交给正显示的会话，别的会话的不攒。
    fn on_core(&mut self, e: Event) {
        if e.token == ev::LANDED {
            self.unkept();
            if self.hand.is_some() {
                self.looked();
            }
            if self.clip.is_some() {
                self.clipped();
            }
            if self.side.as_ref().is_some_and(|s| s.look.is_some()) {
                self.seat();
            }
        }
        let was_busy = self.busy();
        let standing = (self.core.standing(self.view.sid), self.core.folding(self.view.sid), self.core.noted(self.view.sid));
        let by_hand = self.core.compacting(self.view.sid);
        let App { core, lp, view, next, dirty, began, panel, tell, .. } = self;
        let (opening, led) = (next.as_ref().map(|n| n.sid), core.leads());
        let (mut step, mut ended, mut failed, mut unsaved, mut unseen) = (false, None, None, false, String::new());
        core.on_event(e, lp, &mut |s, u| {
            if let Update::TurnEnd { error: Some(why), .. } = u {
                unsaved |= *why == NO_LOG && s != view.sid;
                failed = Some((s, String::from(*why)));
            }
            // 还没扫完的会话只报上面这一件事：读不了。
            if Some(s) == opening {
                return;
            }
            if let Update::TurnEnd { stop, error } = u {
                tell.ended(*stop, error.is_some());
            }
            if s != view.sid {
                let at = match u {
                    Update::TurnEnd { .. } => 0,
                    Update::UserMessageChunk { .. } => fmt::mono_ms(),
                    _ => return,
                };
                match began.iter_mut().find(|b| b.0 == s) {
                    // 一轮当中又说的，还从这一轮开始的时候算。
                    Some(b) => b.1 = if at > 0 && b.1 > 0 { b.1 } else { at },
                    // 它刚自己开的一回合（到点的 `schedule_wakeup`）。
                    None => began.push((s, at)),
                }
                return;
            }
            if let Update::Unseen { message } = u {
                words::unseen(message, &mut unseen);
            }
            let (redraw, event) = view.update(u);
            *dirty |= redraw;
            if let (Update::JobUpdate { job, .. }, Some(p)) = (u, &mut *panel)
                && p.open == *job
            {
                (p.fresh, *dirty) = (true, true);
            }
            step |= event;
            if let Update::TurnEnd { stop, .. } = u {
                ended = Some(*stop == StopReason::Cancelled);
            }
        });
        if !self.core.news.is_empty() {
            self.abreast();
        }
        while let Some(sid) = self.core.called() {
            self.called(sid);
        }
        if let Some(said) = self.core.looked() {
            self.learned(&said);
        }
        if self.core.keeping() {
            self.kept();
        }
        if self.core.erasing() {
            self.erased();
        }
        if self.core.odd() {
            self.say_odd();
        }
        if self.exporting.is_some() {
            self.exported();
        }
        // 别的会话写不进日志的也说一声：硬盘满了，每一个都受影响。眼前这个的写在结束行里。
        if unsaved {
            self.say(&words::told(NO_LOG), false);
        }
        if !unseen.is_empty() {
            self.say(&unseen, false);
        }
        // `/compact` 没有压成的，日志里没有结束的那一行可画。
        if let Some((sid, why)) = failed.filter(|f| self.core.loading(f.0) || by_hand && f.0 == self.view.sid) {
            self.unopened(sid, &why);
        }
        let lines = self.view.lines();
        // 起来时要接的会话还没扫完：屏幕上空着，不照扫到的那几行画。
        if !self.core.loading(self.view.sid) {
            self.view.sync_core(&self.core);
        }
        // 后台命令少了一条、定时到点了，开始等压缩、不等了，来了一封信，正文可能什么都没变：状态行、输入框上面那一格、末尾转圈的那一行要重画。
        self.dirty |= standing != (self.core.standing(self.view.sid), self.core.folding(self.view.sid), self.core.noted(self.view.sid));
        // 说的话等读好了记忆、技能才写进日志，那时没有别的更新。马上画，不等下一帧：人刚按了回车，在等它出来。
        let more = lines != self.view.lines();
        self.dirty |= more;
        if more && e.token == ev::LANDED {
            self.last_draw = 0;
        }
        // 记着的别的会话，可能让给了别的窗口。
        if led || self.core.leads() || self.crew.is_some() || !self.began.is_empty() {
            self.heed();
        }
        self.turn();
        if self.recents.is_some() {
            self.tend_recents();
        }
        if self.look.is_some() {
            self.open_sessions();
        }
        if self.menu.is_some() {
            self.follow();
        }
        if step {
            self.pulse.event(fmt::mono_ms());
        }
        // 回合不是这里开的（到点的 `schedule_wakeup`、上一回合没赶上的话接着开的）：流光行从这时算起。
        if (!was_busy || ended.is_some()) && self.busy() {
            self.start_ticking(fmt::mono_ms());
        }
        let Some(cancelled) = ended else { return };
        // 这一轮按过的一下 Esc 不留给下一轮。
        self.esc_at = 0;
        // 先退没送出去的话：它在后说的，框里有了它就不再撤这一轮。
        self.take_back(self.view.sid);
        if core::mem::take(&mut self.undo) && cancelled && self.input.is_empty() {
            if let Some(said) = self.core.withdraw(self.view.sid, &mut self.lp) {
                self.put_back(said);
                self.view.sync_core(&self.core);
            }
        }
    }

    /// 屏上有转圈的：AI 空着的时候照它走不走节拍。窗口太小、什么都不画的没有，放大以后画的那一帧再定时。
    fn spinning(&self) -> bool {
        // 平常的会话走不到少用的代码。
        self.child.is_none() && !self.geo.small() && (self.view.spinning() || self.side.as_ref().is_some_and(|s| !s.spins.is_empty()) || (self.menu.is_some() || self.panel.is_some() || self.recents.is_some()) && self.turning())
    }

    /// 屏上转圈的字现在是第几格、再过多少毫秒到下一格。照时刻算：各处走在同一格，停过再走也不用记。没有焦点的窗口多半还看得见，
    /// 停住了像卡死，所以只是慢下来；回合在跑（`busy`）的时候一样快，进度文字也在动。人自己运行的命令（`!`）不是 AI 在工作，照样慢下来。
    #[inline(never)]
    fn beat(&self, busy: bool) -> (usize, u64) {
        let ms = (if self.blur && (!busy || self.view.owns()) { opt::BLUR_TICK_MS } else { opt::TICK_MS }).get();
        // 只留低 32 位：除起来省一百多字节，开机满 49 天的那一刻跳一格。
        let now = fmt::mono_ms() as u32;
        ((now / ms) as usize, (ms - now % ms) as u64)
    }

    fn tick(&mut self) {
        let busy = self.busy();
        if !busy && !self.spinning() {
            return;
        }
        let (step, left) = self.beat(busy);
        self.lp.timer(left, T_TICK);
        if self.menu.is_some() {
            self.doubt();
        }
        if self.child.is_some() || self.geo.small() {
            return;
        }
        if step.is_multiple_of(if busy { 128 } else { 16 }) {
            // 循环等不到安静下来的那一刻（见 [`Loop::wait`]），用不到的过一阵在这里放掉一次：只有它们在转的时候；回合进行着，一条命令要跑很久的时候。
            // 下一拍只带回画它们要的一两片。
            split::rest();
        }
        if self.view.thinking() {
            self.view.touch_seg();
        }
        // 空闲的时候开着后台面板的，面板里也只重画在转的几行。
        let calm = !busy && self.panel.is_some();
        if self.dirty || self.view.thinking() || self.cover < self.input_y && !calm {
            return self.draw();
        }
        // 快路径：只重画流光那一行和几个转圈字。
        if busy {
            self.draw_pulse();
        } else if calm {
            self.spin();
        }
        self.view.draw_spin(&mut self.scr, &self.geo, self.cover, step, &mut self.line);
        if self.side.is_some() {
            self.spin_side(step);
        }
        if self.recents.is_some() {
            self.spin_recents(step);
        }
        self.scr.flush(self.cursor);
    }

    fn draw_pulse(&mut self) {
        // 停下来等压缩、正在重试的话每一次向核心问：切走再切回、重画都是现在的样子。
        let sid = self.view.sid;
        let note = if self.core.folding(sid) || self.core.retrying(sid).is_some() { held_up(&self.core, sid) } else { String::new() };
        self.pulse.render(fmt::mono_ms(), self.geo.text_x, self.geo.w.saturating_sub(self.geo.text_x), &note, &mut self.glow);
        self.scr.raw(self.body_h + 2, &self.glow);
    }

    fn blank(&mut self, y: u16) {
        geo::clear(&mut self.line);
        self.scr.line(y, &self.line);
    }

    /// 窗口太小：整屏空着，正中一行写「窗口过小，请放大」（放不下就截短），不显示光标。
    fn draw_small(&mut self) {
        let g = self.geo;
        for y in 0..g.h {
            geo::clear(&mut self.line);
            if y == g.h / 2 {
                let mut said = String::new();
                text::truncate(tx::TOO_SMALL.get(), g.w as usize, &mut said);
                geo::pad(&mut self.line, (g.w as usize - text::width(&said)) / 2, theme::TEXT);
                self.line.push(&said, theme::DIM);
            }
            self.scr.line(y, &self.line);
        }
        self.cursor = None;
        self.scr.flush(None);
    }

    fn draw(&mut self) {
        if self.menu.is_some() && self.blank_yet() {
            return;
        }
        self.draw_frame();
        if self.hand.is_some() {
            self.hover();
        }
    }

    /// 排着几封来信。
    #[cold]
    #[inline(never)]
    fn lettered(&self) -> usize {
        self.core.letters(self.view.sid).len()
    }

    /// 画一整帧。每一行只归一样东西：浮层先画，被它占了的行正文不再画。
    fn draw_frame(&mut self) {
        self.dirty = false;
        self.last_draw = fmt::mono_ms();
        if self.geo.small() {
            return self.draw_small();
        }
        let busy = self.busy();
        // 还没说过话。要打开的旧会话还没读完的，正文也是空的：照平常的样子画，不先闪一下。
        // 刚派出、还没有说过话的子代理不是首页。
        let home = self.view.is_home() && !busy && !self.core.loading(self.view.sid) && !(self.core.leads() && self.core.led(self.view.sid));
        if home != self.geo.home {
            self.settle(home);
        }
        let g = self.geo;
        // 有来信排着、马上就为它开回合的：和忙的时候一样排，不然这一帧里哪儿都没有它。
        let letters = if self.core.noted(self.view.sid) > 0 { self.lettered() } else { 0 };
        let tall = busy || letters > 0;
        let (jobs, wake) = self.core.standing(self.view.sid);
        // 挂着的定时自己占一行，上面照样空一行；矮窗口里行数要紧，占着空的那一行。
        let apart = wake.is_some() && g.h >= 2 * geo::MIN_H;
        let mut status_h = if tall { 3 } else { 1 } + apart as u16;
        // 顶上的空行、状态行、中间固定的几行总有地方，输入框不盖住它们。
        // 输入框再高也不盖住下面的子代理。
        let crew_h = if self.core.leads() || self.crew.is_some() { self.muster(home, status_h) } else { 0 };
        let ih = self.input.height(&g, g.h - status_h - 2 - crew_h);
        let low = g.h.saturating_sub(1 + ih + crew_h);
        // 等着送的话一句一行，放不下的不画。
        self.queued = ((self.core.waiting(self.view.sid).len() + letters) as u16).min(low.saturating_sub(status_h + 1));
        status_h += self.queued;
        // 输入框高得列表、面板没地方画了：当没有，不然看不见却接走 ↑ ↓、Enter。
        let mut mh = if self.menu.is_some() { self.listed(low) } else { 0 };
        if let Some(p) = &mut self.panel {
            mh = p.height(&self.core, &g, low);
        }
        self.panel.take_if(|_| mh == 0);
        // 首页的一组上下居中，状态行下面空一行、写工作目录。上面至少空两行，和平常一样；放不下列表、提示的往下让，把目录让到窗口外面也行。
        let mut input_y = low;
        if home {
            let above = (mh + if self.toast.is_some() || self.menu.is_some() { self.notice(None) } else { 0 }).max(2);
            input_y = (low.saturating_sub(2) / 2).max(above).min(low);
            // 状态行下面还没有画过：刚到首页。
            if self.below_at.is_none() || self.recents.is_some() {
                input_y = self.greet(input_y, above, ih);
            }
        }
        let body_h = input_y.saturating_sub(status_h + 1);
        (self.input_y, self.foot_y, self.body_h) = (input_y, input_y + ih, body_h);
        let top = input_y - mh;
        self.cover = top;
        let (step, left) = self.beat(busy);
        if let Some(m) = &mut self.menu {
            m.frame = step;
        }
        self.panel_at = Rect { x: g.box_x, y: top, w: g.box_w, h: mh };
        for r in 0..mh {
            self.sheet(r, mh);
            self.scr.line(top + r, &self.line);
        }
        // 底边贴着输入框上面那一行空行（回答时是流光行上面那一行）；开着列表时在列表上面。
        let bottom = (1 + body_h).min(top.saturating_sub(1));
        if self.menu.is_some() {
            self.cover = top.min(self.notice(Some(bottom)));
        } else if let Some(t) = &self.toast {
            self.cover = top.min(t.draw(&mut self.scr, &g, bottom, &mut self.line));
        }
        self.blank(0);
        let lit = self.hand.as_ref().map_or(Spot::None, |h| h.lit);
        // 输入框变矮时正文区高出来的行，正文先排好（见 `View::room`）。
        self.view.room = ih - 3;
        self.view.draw(&self.core, &mut self.scr, &g, (1, body_h), step, &mut self.line);
        // 关了面板的下一帧就不再醒。
        if self.panel.is_some() && jobs > 0 {
            self.lp.timer(opt::JOB_TICK_MS.get() as u64, T_PANEL);
        } else {
            self.lp.timer_del(T_PANEL);
        }
        // 固定的那句话、列表里选中的那一条还在硬盘上：一会儿再画一次。
        if self.view.cold || self.menu.as_ref().is_some_and(#[cold] |m| m.peek.as_ref().is_some_and(#[cold] |p| p.cold())) {
            self.lp.timer(RETRY_MS, T_PANEL);
        }
        // 输入框上面那一行：正中是回到底部的提示，靠右是挂着的定时。画过正文才知道人还在不在底部以上（内容变短了的话视口已经
        // 收回到底）。这一行不在正文区里；列表盖着它就不写。
        // 回答的时候、它自己占一行的时候，提示框的底边在它上面，不盖着它。
        self.below = (0, 0);
        if top == input_y && (!self.view.following() || wake.is_some()) && input_y > 0 {
            geo::clear(&mut self.line);
            if !self.view.following() {
                let mut hint = String::new();
                keys::told(tx::TO_BOTTOM.get(), g.box_w as usize, &mut hint);
                let wide = text::width(&hint) as u16;
                let from = g.box_x + g.box_w.saturating_sub(wide) / 2;
                if busy || apart || self.cover == input_y {
                    self.below = (from, from + wide);
                }
                geo::pad(&mut self.line, from as usize, theme::TEXT);
                self.line.push(&hint, Sty::of(if lit == Spot::Bottom { Role::Hover } else if self.view.fresh { Role::Accent } else { Role::Dim }));
            }
            if let Some(at) = wake {
                footer::wake(&g, at, fmt::now_ms(), &mut self.line);
            }
            self.scr.line(input_y - 1, &self.line);
        }
        self.blank(1 + body_h);
        if tall {
            if busy {
                self.draw_pulse();
            } else {
                self.blank(2 + body_h);
            }
            if self.queued > 0 {
                self.draw_queued();
            }
            self.blank(input_y.saturating_sub(1 + apart as u16));
            self.blank(input_y.saturating_sub(1));
        }
        // 选中着会话的时候，提示符在它前面。
        let at = self.input.draw(&mut self.scr, &g, (input_y, ih), &mut self.line, home, self.core.name(self.view.sid));
        // 没有按钮可选了就回输入框，以后又有了也不算选中着。
        if self.focus != Focus::Input && (jobs == 0 && self.focus == Focus::Jobs || !self.input.is_empty()) {
            self.focus = Focus::Input;
        }
        let aimed = self.focus == Focus::Jobs;
        let (core, sid) = (&self.core, self.view.sid);
        let window = core.window(sid);
        // 估的不写回去：换回来以后，日志里报的那个数就没有了。
        let u = self.view.used(core);
        let used = (&u, window, &self.view.cost);
        (self.jobs_at, self.usage_x) = footer::draw(&g, words::used(core, sid), (jobs, aimed), used, [lit == Spot::Jobs, lit == Spot::Usage], &mut self.line);
        self.compact_x = u16::MAX;
        if self.core.strained(sid, u.used, window) {
            self.stuck();
        }
        if let Some(h) = self.hand.as_ref().filter(|_| !aimed) {
            footer::address(&g, &h.under, &mut self.line);
        }
        self.jobs_at.y = self.foot_y;
        self.scr.line(self.foot_y, &self.line);
        if self.crew.is_some() {
            self.draw_crew();
        }
        let below = Some((self.view.sid, self.foot_y));
        if home && (self.below_at != below || self.recents.is_some() || self.scr.fresh(g.h - 1)) {
            self.draw_below(below, step);
        }
        if self.scr.side > 0 {
            // 侧边栏里的东西跟着这几个数变，别的变了的地方自己叫 [`App::unfix`]。
            let log = self.core.log(sid);
            let now = [log.len() as u64 | (log.rev() as u64) << 32, u.used + window, self.view.spoken as u64, jobs as u64 * 2 + busy as u64].into_iter().fold(sid.0 as u64 + 1, |h, n| h.wrapping_mul(0x0100_0193).wrapping_add(n));
            if core::mem::replace(&mut self.scr.told, now) != now {
                // 多半是一轮刚说完：为它走过的那几片先放掉，不和侧边栏的叠在一起。
                crate::base::split::rest();
                self.draw_side();
            } else {
                self.spin_side(step);
            }
        }
        // 空闲的时候有转圈的才有下一拍，没有了当场就不再醒。
        if !busy {
            if !self.spinning() {
                self.lp.timer_del(T_TICK);
            } else if !self.lp.armed(T_TICK) {
                self.lp.timer(left, T_TICK);
            }
        }
        self.cursor = at.map(|at| (at.0, at.1, self.focus == Focus::Input && self.panel.is_none() && !self.choosing()));
        self.scr.flush(self.cursor);
    }

    /// 列表上面写的一句，底边在第 `bottom` 行，交回它从哪一行起；没有给 `bottom` 的不画，交回它占几行。正在问要不要删除的写问的那一句，问多久
    /// 写多久；没有在问的是弹出来的提示；都没有的不占地方。
    #[lean]
    fn notice(&mut self, bottom: Option<u16>) -> u16 {
        let asked = self.menu.as_ref().and_then(Menu::question);
        match (asked.as_ref().or(self.toast.as_ref()), bottom) {
            (Some(t), Some(at)) => t.draw(&mut self.scr, &self.geo, at, &mut self.line),
            (Some(t), None) => t.height(&self.geo),
            (None, Some(_)) => u16::MAX,
            (None, None) => 0,
        }
    }

    /// 流光行下面等着送的话，一句一行；鼠标停着的亮一档，后面写着点一下撤回（照旧版的 `ui/status.rs`）。来信排在后面，撤不回来。每一帧
    /// 向核心读，自己不留一份。
    #[lean]
    fn draw_queued(&mut self) {
        let (g, lit) = (self.geo, self.hand.as_ref().map_or(Spot::None, #[cold] |h| h.lit));
        let (sid, waiting) = (self.view.sid, self.core.waiting(self.view.sid));
        let letters = if self.queued as usize > waiting.len() { self.core.letters(sid) } else { Vec::new() };
        self.ends.clear();
        for k in 0..self.queued {
            let own = (k as usize) < waiting.len();
            let letter;
            let (said, bang) = match waiting.get(k as usize) {
                Some(said) => (&*said.text, said.bang),
                None => {
                    letter = timeline::letter(letters[k as usize - waiting.len()], self.core.sub(sid));
                    (&*letter, false)
                }
            };
            let (hint, sty) = if own && lit == Spot::Queued(k) { (tx::WITHDRAW.get(), Sty::of(Role::Hover)) } else { ("", theme::DIM) };
            let room = (g.w.saturating_sub(g.text_x + 3) as usize).saturating_sub(if hint.is_empty() { 0 } else { text::width(hint) + 2 });
            // 很长的一句只看露得出来的一截。
            let (mut row, mut buf) = (String::from(if bang { "!" } else { "" }), String::new());
            for word in said[..said.floor_char_boundary(room * 8)].split_whitespace() {
                let gap = if row.is_empty() { "" } else { " " };
                fmt::put(&mut row, &[gap, word]);
            }
            geo::clear(&mut self.line);
            geo::pad(&mut self.line, g.text_x as usize, theme::TEXT);
            self.line.mark(opt::ICON_WAITING.char(), sty);
            self.line.cut(text::one_line(&row, &mut buf), room, sty);
            if !hint.is_empty() {
                geo::pad(&mut self.line, 2, theme::TEXT);
                self.line.push(hint, Sty::of(Role::Faint));
            }
            self.ends.push(if own { text::width(&self.line.text) as u16 } else { 0 });
            self.scr.line(self.body_h + 3 + k, &self.line);
        }
    }

    /// 说了第一句、撤回到一句都没有：换一份版面。首页的代码在起来时走的那一段里，用完放掉。
    #[boot]
    #[inline(never)]
    fn settle(&mut self, home: bool) {
        let (w, h) = (self.geo.w + self.scr.side, self.geo.h);
        let side = if home { 0 } else { side::wide(w, h) };
        if side != self.scr.side {
            self.flank(side);
            self.scr.reset(w - side, h);
        }
        self.geo = if home { Geo::home(w, h) } else { Geo::of(w - side, h) };
        if self.boxed() {
            self.loose();
        }
        // 平常的会话也走这里：没有列着就不去载入那一份。
        self.below_at = None;
        if self.recents.is_some() {
            self.clear_recents();
        }
        self.lp.timer(0, T_IDLE);
    }

    /// 首页的状态行下面：隔一行写工作目录，在窗口外面就不写，和框里的字左对齐，放不下的截掉前面；别的空着。再下面列着会话的归 [`App::draw_recents`]。
    #[boot]
    #[inline(never)]
    fn draw_below(&mut self, below: Option<(SessionId, u16)>, step: usize) {
        if self.recents.is_none() {
            self.lp.timer(0, T_IDLE);
        }
        let g = self.geo;
        // 先问，画了会话就问不出了。
        let same = self.below_at == below && !self.scr.fresh(g.h - 1);
        self.below_at = below;
        if self.recents.is_some() {
            self.draw_recents(step);
            if same {
                return;
            }
        }
        // 太矮的窗口里，列着会话的不空这一行，见 [`App::fit_recents`]。
        let (at, end) = self.recents.as_ref().map_or((2, g.h), |r| (r.dir, (self.foot_y + r.dir + 1).min(g.h)));
        for y in self.foot_y + 1..end {
            geo::clear(&mut self.line);
            if y == self.foot_y + at {
                let (dir, mut buf) = (status::tilde(&self.core.cwd(self.view.sid).to_string_lossy()), String::new());
                let dir = text::one_line(&dir, &mut buf);
                let (mut left, mut from) = (text::width(dir), 0);
                geo::pad(&mut self.line, g.text_x as usize, theme::TEXT);
                if left > g.text_w as usize {
                    for (c, w) in text::clusters(dir) {
                        if left < g.text_w as usize {
                            break;
                        }
                        (left, from) = (left - w, from + c.len());
                    }
                    self.line.push("…", theme::DIM);
                }
                self.line.push(&dir[from..], theme::DIM);
            }
            self.scr.line(y, &self.line);
        }
    }

    /// 开着列表、面板的时候窗口变了：列表不再定在鼠标底下。`new` 是宽度变了，折的行都变了，选中的不作数。
    #[cold]
    fn refit(&mut self, new: bool) {
        self.menu.iter_mut().for_each(#[cold] |m| m.unpin());
        if new {
            self.loose();
        }
    }

    #[boot]
    fn resize(&mut self) {
        let (w, h) = Term::size();
        self.size(w, h);
    }

    #[boot]
    fn size(&mut self, w: u16, h: u16) {
        // 首页没有侧边栏。是不是首页，画的时候再看一次（见 [`App::settle`]）。
        let home = self.geo.home;
        let side = if home { 0 } else { side::wide(w, h) };
        if side != self.scr.side {
            self.flank(side);
        }
        let w = w - side;
        if self.boxed() {
            self.refit(w != self.geo.w);
        }
        self.geo = if home { Geo::home(w, h) } else { Geo::of(w, h) };
        self.scr.reset(w, h);
        self.dirty = true;
        if self.view.bar.is_some() {
            self.unbar();
        }
    }

    /// 收到 SIGWINCH（`winch`），或者被停住又接着跑了：重读窗口的大小，整屏重画。大小没有变的，是 `mi reload` 叫它重新读配置和终端的颜色
    /// （`docs/命令行.md`）。等到空闲才办：拖动窗口时几个信号会挤在一起，后几个看着也像大小没有变。
    #[boot]
    #[inline(never)]
    fn signalled(&mut self, winch: bool) {
        // 主列一样宽，侧边栏出现了、收起了的，也是变了。
        let was = (self.geo.w, self.geo.h, self.scr.side);
        if !winch {
            self.tell.forget();
        }
        self.resize();
        self.nudged |= winch && was == (self.geo.w, self.geo.h, self.scr.side);
        // 重排走的是起来时的代码：画完了放掉。
        self.lp.timer(RETRY_MS, T_IDLE);
    }

    /// 信号叫它办的。终端借出去了的，还回来以后再办；要退出的不办：问了终端，答的会留给 shell，当成人打的字。几个文件都没有动过的，不重新
    /// 读配置：平铺式桌面也会发大小没有变的信号，写错了的几处也不用再说一遍。上一轮颜色还没有答完、因此没有问的，答的可能是换以前的，答完了
    /// 再问一轮：那时又有一个空闲。问出去了的就办完了：`tui.color_recheck_s` 是 0 的时候，没有答完也会问，再记着的话，答一轮问一轮，停不下来。
    #[boot]
    #[inline(never)]
    fn catch_up(&mut self) {
        if self.child.is_some() || self.quit {
            return;
        }
        if self.stamp != self.core.stamp() {
            self.reread();
            self.renewed();
        }
        let owed = term::owed();
        term::ask_again();
        self.nudged = owed > 0 && term::owed() == owed;
    }

    /// 平常一直在转的循环。不内联：叫它的 [`run`] 标着 `#[boot]`，内联进去，这一段起来以后就放不掉。
    #[inline(never)]
    fn run(&mut self) {
        let mut events: Vec<Event> = Vec::new();
        let mut keys = [0u8; 4096];
        let mut got = Vec::new();
        while !self.quit {
            // 没有事件的那一圈是刚放掉少用的代码（见 [`Loop::wait`]），不能又载入。
            if self.herdr.is_some() && !events.is_empty() {
                self.report();
            }
            events.clear();
            if self.jumping.is_some() {
                self.hold(&got);
            }
            self.lp.wait(&mut events);
            if events.is_empty() {
                self.view.rest();
                self.input.rest();
            }
            // 键盘先处理：可读和留着的 ESC 到点同在这一批时要一起看（见 `Decoder::batch`）。
            let left = got.len();
            let wait = self.dec.batch(&events, (T_KEYS, T_ESC), &mut keys, &mut term::read, &mut |i| term::put(&mut got, i));
            if wait.is_some() && theme::answered() {
                self.recolour();
            }
            match wait {
                Some(Some(ms)) => self.lp.timer(ms, T_ESC),
                Some(None) => self.lp.timer_del(T_ESC),
                None => {}
            }
            if self.input.land() {
                self.dirty = true;
            }
            // 列表还在读：键先攒着，读好了照先后办。读得慢的不攒了，见 [`App::leave`]。
            let (landed, reads, old) = if self.jumping.is_some() { self.landed(&events, left, got.len()) } else { (false, false, 0) };
            // 只动了鼠标的不算急：亮着的字照平常的间隔画。
            let urgent = wait.is_some() && !matches!(got[..], [term::Input::Mouse(Act::Move, ..)]);
            // 按了 ↑、输入历史还没读到：和它同一批到的是没看到它就按下的，等它到了再办，不然 ↑ 加回车只剩一个空行。
            // 又来了新的就不等了，盘停着也打得进字；有等着的时候，鼠标路过不算新的。
            if !reads && (self.input.owed == 0 || got[left..].iter().any(|i| left == 0 || !matches!(i, term::Input::Mouse(Act::Move, ..)))) {
                // 列表读得慢、不等了：等的时候按下的回车是给列表的，不能把写了一半的发出去。
                let since = got.len() - old;
                let mut keys = core::mem::take(&mut got).into_iter();
                while let Some(i) = keys.next() {
                    if self.jumping.is_some() && self.leave(&i) || keys.len() >= since && matches!(i, term::Input::Key(Key::Enter, _)) {
                        continue;
                    }
                    let was = (self.input.owed, self.jumping.is_some());
                    self.on_input(i);
                    if was.0 == 0 && self.input.owed > 0 || !was.1 && self.jumping.is_some() {
                        break;
                    }
                }
                got = keys.collect();
            }
            let mut idle = false;
            // 这一批里配置器退出的信号可能排在 Ctrl+C 的前面（后到的信号处理函数先跑）：照这一批开始时算。
            let lent = self.child.is_some();
            for &e in &events {
                match e.token {
                    T_KEYS | T_ESC | T_FRAME | T_HELD => {}
                    T_IDLE => idle = true,
                    T_REST => self.rest(),
                    T_ERASE => self.erase(),
                    T_AGAIN => self.retry(),
                    T_TICK => self.tick(),
                    T_PANEL => self.dirty = true,
                    T_CREW => self.count_on(),
                    // 同一批里先办的键刚说了一句：循环里又有它的定时器了，取出来的这一次是上一句的。
                    T_TOAST if self.held || self.lp.armed(T_TOAST) => {}
                    T_TOAST => {
                        self.toast = None;
                        self.dirty = true;
                        // 等到以前一直写着。
                        if let Some(what) = self.waiting() {
                            self.say(what, false);
                        }
                    }
                    term::WINCH | term::CONT => {
                        self.quit |= e.token == term::CONT && !self.term.woken();
                        self.signalled(e.token == term::WINCH);
                    }
                    // 终端交给配置器时是熟模式，人按 Ctrl+C、Ctrl+\ 的信号发给整个前台进程组：那是给配置器的，不是要退出。
                    term::INT | term::QUIT if lent => ev::forget_stop(),
                    t if term::is_quit(t) => self.told_to_quit(),
                    _ => {
                        if e.token == term::CHLD && sys::reap() {
                            self.say(tx::NOT_OPENED.get(), false);
                        }
                        if e.token == term::CHLD && self.child.as_mut().is_some_and(|c| c.try_wait().is_some()) {
                            if self.draft.is_none() { self.configured() } else { self.composed() }
                        }
                        self.on_core(e);
                    }
                }
            }
            // 输入历史趁空闲读进内存，按 ↑ 的那一下不用等。这一批里有键就不算空闲。
            if idle {
                if urgent {
                    self.lp.timer(RETRY_MS, T_IDLE);
                } else {
                    self.input.load_history();
                    if self.nudged {
                        self.catch_up();
                    }
                    if self.core.watching() {
                        self.unheed();
                    }
                    split::settled();
                }
            }
            // 没有事件的那一圈不能载入少用的代码，见上面。
            if !events.is_empty() && term::knows() as usize | env::token().len() > 0 {
                self.tell_state();
            }
            // 要退出的不再画：终端可能已经不是自己的了。
            if !self.dirty || self.child.is_some() || self.quit {
                continue;
            }
            // 更新来得再密，也隔一小会儿才画一帧；按键、人等着的列表马上画。
            let since = fmt::mono_ms().saturating_sub(self.last_draw);
            let frame = opt::FRAME_MS.get() as u64;
            if urgent || landed || since >= frame {
                self.lp.timer_del(T_FRAME);
                self.draw();
                if core::mem::take(&mut self.typed) {
                    // 不离开终端也能换配色：停了一阵再按键的，先画完再问。没有定时器，空闲时不为它醒。
                    let was = core::mem::replace(&mut self.keyed, self.last_draw);
                    let rest = opt::COLOR_RECHECK_S.get() as u64 * 1000;
                    if rest > 0 && self.last_draw.saturating_sub(was) >= rest {
                        term::ask_again();
                    }
                }
            } else {
                self.lp.timer(frame - since, T_FRAME);
            }
        }
    }
}

/// 进全屏界面。`args` 里有要接着的会话，或者是应急模式。
#[boot]
pub fn run(args: &line::Args, cwd: &Path) -> Result<(), &'static str> {
    let mut at = keys::Lines::default();
    let mut core = Core::open(&mut env::host, &mut at.taker());
    at.settle(core.bad_config_mut());
    if args.rescue {
        line::rescue(args, &mut core);
    } else if core.no_file() {
        line::left_behind(concat!(own!(), ": "));
    }
    words::SETTINGS.store(2 * !core.ephemeral() as u8, Relaxed);
    let mut lp = Loop::new();
    let mut moved = None;
    let sid = line::opened(match args.val[line::PRESET] {
        _ if args.old() => handover::resume(&mut core, args.val[0], args.picks.map(|p| (p, cwd)), term::is_tty(), &mut lp, &mut moved),
        Some(name) => line::fresh(&mut core, cwd, name, false),
        _ => core.new_session(cwd),
    });
    let Some(term) = Term::open().filter(|_| term::is_tty() && term::signals(&mut lp)) else {
        return Err(tx::NOT_TTY.get());
    };
    lp.set(sys::STDIN, T_KEYS, ev::READ);
    let mut app = App::new(core, lp, term, sid, cwd);
    if args.rescue {
        app.input.rescue();
    }
    if opt::SHARED.get() == 0 {
        app.own_history();
    }
    if std::env::var_os("HERDR_ENV").is_some_and(|v| v == "1") {
        app.herdr = herdr::Herdr::find();
        // 同一件事只走一条路。
        if app.herdr.is_some() {
            term::told_elsewhere();
        }
    }
    app.resize();
    // 退出时还会再写一遍配置里的错，所以让会话自己的提示盖过它。
    app.say_bad_config();
    match moved {
        Some(n) => app.bring(sid, n),
        None => app.show(sid),
    }
    // 还没有配置的，直接是首次引导，这边的界面不先闪一下；配置程序不在的照常进来。
    if app.core.fresh() && !args.rescue {
        app.configure();
        app.guided = app.child.is_some();
    }
    if app.child.is_none() {
        app.say_exposed();
        app.term.enter();
        // 接着一个会话打开的，不等有了事件才报。
        if !env::token().is_empty() {
            app.tell_state();
        }
        app.draw();
    }
    if app.herdr.is_some() {
        app.report();
    }
    app.run();
    app.input.save(true);
    app.untell();
    app.term.leave();
    // 收到信号的（关了终端、关机）不算人退出：herdr 再打开时照恢复命令接着这个会话。
    let done = ev::stopping() == 0;
    if app.herdr.is_some() && !done {
        app.report();
    }
    if let Some(h) = app.herdr.take() {
        h.leave(done);
    }
    // 终端先还给人，再停下在跑的回合。没有转换过的那一个什么都不记，`meta.json` 也不写。
    let unfit = app.unfit;
    if !unfit {
        app.core.halt(app.core.boss(app.view.sid), &mut app.lp);
    }
    app.finish_export();
    line::tell_bad_config(&app.core);
    if std::env::var_os(own!("STATS")).is_some() {
        let mut s = String::from("wakes ");
        fmt::num(app.lp.wakes, &mut s);
        s.push_str(" frames ");
        fmt::num(app.scr.frames, &mut s);
        s.push_str(" session ");
        s.push_str(app.core.id(app.view.sid));
        s.push('\n');
        term::write_all(s.as_bytes());
    }
    let last = app.core.resumable(app.core.boss(app.view.sid)).filter(#[cold] |_| term::seen());
    let died = app.guided;
    // 正在跑的命令先停下，再等日志写完。
    drop(app);
    if unfit {
        line::leave(1, &[&words::told(UNDONE)]);
    }
    if died {
        return Err(tx::CONFIGURATOR_DIED.get());
    }
    // 从 shell 的提示符后面打开的，那个终端本来就接着用这个会话；在这里换过别的才写。
    if let Some((id, log)) = last.filter(#[cold] |l| args.picks.is_none() || args.val[0] != Some(&l.0)) {
        line::farewell(&id, &log);
    }
    Ok(())
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
