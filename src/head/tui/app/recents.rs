//! 首页（还没有说过话的会话）的输入框下面的「最近会话」：最近用过的几个，按 ↓ 或者用鼠标选中一个就进去。旧版没有。
//! 属于 head 层。
//!
//! 先后在来到首页的时候定下，停在这里就不动，各个会话怎么样了跟着变；窗口重新得到焦点的时候再排一次。离开首页，这里的都放掉。

use std::sync::Arc;

use super::super::style::{BOLD, Bg, Line, Role, Sty};
use super::super::term::{CTRL, Key};
use super::sessions::live;
use super::{App, Focus, Geo, RETRY_MS, SessionId, Spot, T_FRAME, T_IDLE, ago, fmt, geo, menu, meter, opt, sys, text, theme, tx};
use crate::base::split::{boot, lean};
use crate::core::{Listing, Live};

/// 状态行和「最近会话」四个字中间隔几行：空行、工作目录、空行。
const GAP: u16 = 3;
/// 窗口太矮，放不下这么多个会话的，先不写那四个字，再去掉工作目录上面、下面的空行。编辑器里的终端常常只有十来行。
const FEW: u16 = 3;
/// 输入框比这窄的不写用了多少 token。
const WIDE: u16 = 50;
/// 标题至少留这么多列，不够的先不写 token，再不写时间。
const LEAST: usize = 8;
/// 列得快的话，头一帧就带着它们：至多等这么多毫秒，再慢的先画输入框。
const SOON_MS: u32 = 8;

/// 列着的一个会话。
struct Seat {
    id: String,
    title: String,
    /// 用了多少 token；不知道的是空的。
    used: String,
    /// 怎么样了，见 [`menu::icon_of`]。
    live: u8,
    /// 最后有过动静的时刻；正在做的这一轮从什么时候开始的（[`fmt::mono_ms`]），没有在做、不知道的是 0。
    updated: u64,
    start: u64,
}

#[derive(Default)]
pub(super) struct Recents {
    seats: Vec<Seat>,
    /// 正在列的那一次，几时开始的；要再列一次；下一次列好了整个换掉（不然只改各个会话怎么样了，先后不动）。
    pub(super) look: Option<Arc<Listing>>,
    asked: u64,
    stale: bool,
    anew: bool,
    /// 正在列的那一次整个换。开始列以后又要重排的，等下一次。
    whole: bool,
    /// 头一个会话在第几行，画几个，上面写不写那四个字。
    y: u16,
    rows: u16,
    head: bool,
    /// 工作目录写在状态行下面第几行：平常空一行，太矮的不空。
    pub(super) dir: u16,
    /// 用量、时间两列各多宽，不写的是 0。
    wide: (usize, usize),
    /// 各个会话怎么样了，上一次画的时候照着什么画的，都算成一个数。
    sign: u64,
    drawn: u64,
    /// 有转圈的。
    pub(super) spins: bool,
    /// 按 ← 从哪个会话来的：列出来以后选中它，再按 → 就回去。
    back: String,
}

/// 会话 `live` 这样的有事在运行。
#[cold]
fn works(live: u8) -> bool {
    matches!(live, menu::BUSY | menu::BUSY_ELSEWHERE)
}

/// 一列占几格，连它前面空的。
#[cold]
fn after(w: usize) -> usize {
    if w > 0 { w + 3 } else { 0 }
}

#[cold]
fn mix(all: &[u64]) -> u64 {
    all.iter().fold(1, #[cold] |h, n| (h ^ n).wrapping_mul(0x0100_0000_01b3))
}

impl Seat {
    /// 最右边写的：正在做一轮的写做了多久，别的写多久以前用过。
    #[lean]
    fn since(&self) -> String {
        let mut out = String::new();
        if works(self.live) && self.start > 0 {
            meter::clock(fmt::mono_ms().saturating_sub(self.start) / 1000, &mut out);
        } else {
            ago(fmt::now_ms().saturating_sub(self.updated) / 1000, &mut out);
        }
        out
    }
}

impl Recents {
    /// 画出来的有几个。
    #[cold]
    pub(super) fn shown(&self) -> usize {
        self.seats.len().min(self.rows as usize)
    }

    /// 第 `i` 个写进 `line`；`on` 是选中着，`lit` 是鼠标停在上面，`step` 是转圈的第几格。
    #[lean]
    fn paint(&self, g: &Geo, i: usize, (on, lit): (bool, bool), step: usize, line: &mut Line) {
        let (s, (used, time)) = (&self.seats[i], self.wide);
        // 鼠标停在上面的垫一层底色，和框一样宽，两头各让出边框的一格。
        let under = #[cold] |sty: Sty| if lit { Sty { bg: Bg::Shade, ..sty } } else { sty };
        geo::clear(line);
        geo::pad(line, g.box_x as usize + 1, theme::TEXT);
        geo::pad(line, g.text_x.saturating_sub(g.box_x + 3) as usize, under(theme::TEXT));
        line.mark(if on { opt::ICON_PROMPT.char() } else { ' ' }, under(Sty::of(Role::Level).with(BOLD)));
        let (icon, role) = menu::icon_of(s.live, step);
        line.mark(icon, under(Sty::of(role)));
        let sty = if on { theme::TEXT.with(BOLD) } else { Sty::of(if lit { Role::Hover } else { Role::Dim }) };
        // 记号可能是两列宽的。
        let room = ((g.text_x + g.text_w) as usize).saturating_sub(text::width(&line.text) + after(used) + after(time));
        let mut left = room - line.cut(&s.title, room, under(sty)).min(room);
        let quiet = Sty::of(if on || lit { Role::Dim } else { Role::Faint });
        for (w, said) in [(used, &*s.used), (time, &*s.since())] {
            if w > 0 {
                geo::pad(line, left + (w + 3).saturating_sub(text::width(said)), under(theme::TEXT));
                line.push(said, under(quiet));
                left = 0;
            }
        }
        if lit {
            geo::pad(line, ((g.box_x + g.box_w) as usize).saturating_sub(text::width(&line.text) + 1), under(theme::TEXT));
        }
    }

    /// 两列各多宽：画着的里面最宽的；窗口窄的不写。
    #[lean]
    fn measure(&mut self, g: &Geo) {
        let (mut used, mut time) = (0, 0);
        for s in &self.seats[..self.shown()] {
            (used, time) = (text::width(&s.used).max(used), text::width(&s.since()).max(time));
        }
        let tight = #[cold] |used, time| 2 + after(used) + after(time) + LEAST > g.text_w as usize;
        if g.box_w < WIDE || tight(used, time) {
            used = 0;
        }
        self.wide = (used, if tight(used, time) { 0 } else { time });
    }
}

impl App {
    /// 首页的输入框画在第几行，见 [`App::fit_recents`]。刚到首页、换了一个还没有说过话的会话：有别的会话的先去列出来。一个都没有的，和没有这一块一样，
    /// 这里少用的代码也不载入。
    #[boot]
    #[inline(never)]
    pub(super) fn greet(&mut self, y: u16, above: u16, ih: u16) -> u16 {
        if self.recents.is_some() {
            // 列着的里面可能有现在这一个。
            if self.below_at.is_some_and(|b| b.0 != self.view.sid) {
                self.renew_recents();
            }
        } else if opt::HOME_SESSIONS.get() > 0 && self.core.any(self.view.sid) {
            self.list_recents();
        }
        // 列着会话的，每画一帧都走起来时的代码：过一阵一起放掉，不为每一帧多醒一次。
        self.lp.timer(if self.recents.is_some() { RETRY_MS } else { 0 }, T_IDLE);
        if self.recents.is_some() { self.fit_recents(y, above, ih) } else { y }
    }

    #[lean]
    fn list_recents(&mut self) {
        self.core.listen_in(true, &mut self.lp);
        self.recents.get_or_insert_default().ask(&self.core);
        for _ in 0..SOON_MS {
            // 不看哪个描述符，只等一会儿。
            sys::ready(-1, false, 1);
            if self.land_recents() {
                return;
            }
        }
    }

    /// 列好了的收下来；交回是不是有。
    #[lean]
    fn land_recents(&mut self) -> bool {
        let App { core, view, focus, recents: Some(r), .. } = self else { return false };
        let Some(found) = r.look.as_ref().and_then(#[cold] |l| core.gather(l)) else { return false };
        r.look = None;
        let (now, mono, mut buf) = (fmt::now_ms(), fmt::mono_ms(), String::new());
        // 正在选的时候不换先后：要按下回车的可能就换了一个。
        let anew = r.whole && !matches!(focus, Focus::Seat(_)) || r.seats.is_empty();
        // 别的窗口里正在做着、这一次没有列到的（又有几个排到前面去了）：不知道它做完了没有，下一次重新排。
        // 选中着、这一次没有重排成的也是。
        r.anew |= !anew && (r.whole || r.seats.iter().any(#[cold] |x| x.live == menu::BUSY_ELSEWHERE && !found.iter().any(#[cold] |m| m.id == x.id)));
        let mut next = Vec::new();
        for m in found {
            if m.id == core.id(view.sid) || m.title.is_empty() && m.live != Live::Busy {
                continue;
            }
            let mut used = String::new();
            if m.paid.tokens > 0 {
                // 写坏了的可能大得没边。
                meter::short(m.paid.tokens.min(u64::MAX / 10), &mut used);
            }
            let title = if m.title.is_empty() { tx::UNTITLED.get() } else { text::one_line(&m.title, &mut buf) };
            let start = if m.since > 0 { mono.saturating_sub(now.saturating_sub(m.since as u64 * 1000)).max(1) } else { 0 };
            let s = Seat { title: title.into(), used, live: menu::both(m.live, m.unseen)[0], updated: m.updated, start, id: m.id };
            if !anew {
                // 不在名额里的（别的排到前面去了）留着原来的样子。
                if let Some(x) = r.seats.iter_mut().find(#[cold] |x| x.id == s.id) {
                    *x = s;
                }
            } else if next.len() < opt::HOME_SESSION_ROWS.get() as usize {
                next.push(s);
            }
        }
        if anew {
            r.seats = next;
        }
        r.drawn = 0;
        // 个数变了，工作目录写在哪一行也可能变。
        self.below_at = None;
        if r.seats.is_empty() {
            self.clear_recents();
            // 看过了，没有：下面重画，不再去列。
            self.below_at = Some((self.view.sid, u16::MAX));
        }
        self.mind_recents();
        // 马上画，不等下一帧。
        (self.dirty, self.last_draw) = (true, 0);
        true
    }

    /// 离开首页、重新读过配置：放掉，再到首页时重新列。
    #[cold]
    #[inline(never)]
    pub(super) fn clear_recents(&mut self) {
        (self.recents, self.input.left, self.below_at) = (None, false, None);
        if let Focus::Seat(_) = self.focus {
            self.focus = Focus::Input;
        }
    }

    /// 核心办完了一件事：列好了的收下来，有哪个会话变了的要重画。
    #[cold]
    pub(super) fn tend_recents(&mut self) {
        self.land_recents();
        self.dirty |= self.mind_recents();
    }

    /// 这个窗口里开着的几个，怎么样了照内存里的写；有一个做完了的，它的用量、时刻要重新读。交回有没有哪个变了。
    #[lean]
    fn mind_recents(&mut self) -> bool {
        let App { core, began, view, focus, recents: Some(r), .. } = self else { return false };
        let Recents { seats, stale, .. } = &mut **r;
        // 让给了别的窗口的不在下面几个里了：算在那边做着，隔一阵看一次做完了没有。
        seats.iter_mut().filter(#[cold] |x| x.live == menu::BUSY).for_each(#[cold] |x| x.live = menu::BUSY_ELSEWHERE);
        core.each(&mut #[cold] |s: SessionId, id: &str| {
            if let Some(x) = seats.iter_mut().find(#[cold] |x| x.id == id) {
                let is = live(core, began, view.sid, s);
                *stale |= works(x.live) && !works(is);
                (x.live, x.start) = (is, began.iter().find(#[cold] |b| b.0 == s).map_or(0, #[cold] |b| b.1));
            }
        });
        let sign = r.seats.iter().fold(1, #[cold] |h, s| mix(&[h, s.live as u64, s.start]));
        r.spins = r.seats[..r.shown()].iter().any(#[cold] |s| works(s.live));
        // 欠着的重排等到不再选中着才做。
        if (r.stale || r.anew && !matches!(focus, Focus::Seat(_))) && r.look.is_none() {
            r.ask(core);
        }
        core::mem::replace(&mut r.sign, sign) != sign
    }

    /// 输入框空着按 ←：看着子代理的回到主会话，别的回到首页，同 `/new`；原来的会话在做的接着做。没有地方去的交回假：已经在首页；框里写的是命令、
    /// 在改一句说过的话；应急模式里没有 `/sessions`，走了就回不来。
    #[lean]
    pub(super) fn retreat(&mut self) -> bool {
        if self.geo.home || self.next.is_some() || self.input.bang() || self.input.editing.is_some() || self.clip.is_some() {
            return false;
        }
        if self.homeward() {
            return true;
        }
        if self.core.ephemeral() {
            return false;
        }
        let id = self.core.id(self.view.sid).to_owned();
        // 上一次来首页时开的空会话还占着地方：来回走多少次也只有一个。
        self.core.drop_blank(self.view.sid, &mut self.lp);
        self.anew("");
        if self.view.is_home() {
            // 版面先换好：画的时候再换，会把下面这一份也放掉。
            self.settle(true);
            if opt::HOME_SESSIONS.get() > 0 {
                self.recents.get_or_insert_default().back = id;
                self.list_recents();
            }
        }
        true
    }

    /// 几个会话删掉了、有一个打不开、窗口重新得到了焦点：重新列，先后也重新排。
    #[cold]
    #[inline(never)]
    pub(super) fn renew_recents(&mut self) {
        match &mut self.recents {
            Some(r) => (r.stale, r.anew) = (true, true),
            // 原来一个都没有的，再看一次。
            None => self.below_at = None,
        }
        self.dirty = true;
    }

    /// 输入框高 `ih` 行，本来在第 `y` 行。下面放不下的往上让，至多让到第 `above` 行；再放不下的先不写「最近会话」，然后少列几个；一个都放不下的
    /// 不让。交回它在第几行。
    #[lean]
    pub(super) fn fit_recents(&mut self, y: u16, above: u16, ih: u16) -> u16 {
        let App { recents: Some(r), geo: g, focus, input, menu, .. } = self else { return y };
        // 框里有了字（粘贴进来的），焦点就回去了。
        if !input.is_empty() && matches!(focus, Focus::Seat(_)) {
            *focus = Focus::Input;
        }
        // 还没有列好的照设的个数留出地方：列好了，输入框多半不再挪。
        let n = if r.seats.is_empty() && r.look.is_some() { opt::HOME_SESSION_ROWS.get() as u16 } else { r.seats.len() as u16 };
        // 最下面空一行。
        let free = g.h.saturating_sub(above.min(y) + ih + 1 + 1);
        let gap = GAP - (GAP + n.min(FEW)).saturating_sub(free).min(GAP - 1);
        let (taken, room) = (ih + 1 + gap, free.saturating_sub(gap));
        r.head = room > n.min(FEW);
        r.rows = n.min(room - r.head as u16);
        r.dir = if gap < GAP && r.rows > 0 { 1 } else { 2 };
        let to = if r.rows > 0 { y.min(g.h - 1 - taken - r.head as u16 - r.rows) } else { y };
        r.y = to + taken + r.head as u16;
        // 开着 `/sessions` 的时候，同样的几个不写两遍；地方留着，关掉以后输入框还在原处。
        if menu.as_ref().is_some_and(#[cold] |m| m.kind == menu::Kind::Sessions) {
            (r.rows, r.head) = (0, false);
        }
        // 从一个会话按 ← 回来的，列好了选中它。它不在列着的里面、这时已经在打字的，不选。
        if !r.seats.is_empty() {
            let id = core::mem::take(&mut r.back);
            let at = r.seats[..r.shown()].iter().position(#[cold] |s| s.id == id);
            if let Some(i) = at.filter(#[cold] |_| *focus == Focus::Input && input.is_empty()) {
                *focus = Focus::Seat(i as u16);
            }
        }
        if let Focus::Seat(i) = *focus {
            *focus = r.shown().checked_sub(1).map_or(Focus::Input, #[cold] |last| Focus::Seat((i as usize).min(last) as u16));
        }
        input.left = matches!(focus, Focus::Seat(_));
        to
    }

    /// 画工作目录下面的几行，直到窗口底下。要写的都没有变就不走一遍。
    #[lean]
    pub(super) fn draw_recents(&mut self, step: usize) {
        self.mind_recents();
        let (lit, focus) = (self.hand.as_ref().map_or(Spot::None, #[cold] |h| h.lit), self.focus);
        let App { scr, line, geo: g, recents: Some(r), foot_y, .. } = self else { return };
        let on = if let Focus::Seat(i) = focus { i } else { u16::MAX };
        let near = if let Spot::Seat(i) = lit { i } else { u16::MAX };
        let turn = if r.spins { step as u64 } else { 0 };
        let now = mix(&[r.sign, on as u64, near as u64, *foot_y as u64, r.dir as u64, r.y as u64, r.rows as u64, r.head as u64, turn, fmt::now_ms() / 1000]);
        if core::mem::replace(&mut r.drawn, now) == now && !scr.fresh(g.h - 1) {
            return;
        }
        r.measure(g);
        for y in *foot_y + r.dir + 1..g.h {
            let i = y.wrapping_sub(r.y);
            if (i as usize) < r.shown() {
                r.paint(g, i as usize, (i == on, i == near), step, line);
            } else {
                geo::clear(line);
                if r.head && y + 1 == r.y {
                    geo::pad(line, g.text_x as usize, theme::TEXT);
                    line.cut(tx::SIDE_RECENT.get(), g.text_w as usize, Sty::of(Role::Faint));
                }
            }
            scr.line(y, line);
        }
    }

    /// 转圈的走了一格：只重画那几行。隔一阵看一次别的窗口里的做完了没有。
    #[lean]
    pub(super) fn spin_recents(&mut self, step: usize) {
        let (lit, focus) = (self.hand.as_ref().map_or(Spot::None, #[cold] |h| h.lit), self.focus);
        let App { core, scr, line, geo: g, recents: Some(r), dirty, .. } = self else { return };
        let mut away = false;
        for i in 0..r.shown() {
            let s = &r.seats[i];
            if !works(s.live) {
                continue;
            }
            away |= s.live == menu::BUSY_ELSEWHERE;
            // 用时变宽了：几列一起挪。
            if r.wide.1 > 0 && text::width(&s.since()) > r.wide.1 {
                (r.drawn, *dirty) = (0, true);
                return self.lp.timer(0, T_FRAME);
            }
            r.paint(g, i, (focus == Focus::Seat(i as u16), lit == Spot::Seat(i as u16)), step, line);
            scr.line(r.y + i as u16, line);
        }
        if away && r.look.is_none() && fmt::mono_ms() - r.asked > opt::SIDEBAR_REFRESH_S.get() as u64 * 1000 {
            r.ask(core);
        }
    }

    /// 屏幕上的一格在哪一个会话上。
    #[cold]
    pub(super) fn on_recents(&self, (x, y): (u16, u16)) -> Spot {
        let (g, i) = (&self.geo, y.wrapping_sub(self.recents.as_ref().map_or(0, #[cold] |r| r.y)));
        let on = (i as usize) < self.recents.as_ref().map_or(0, #[cold] |r| r.shown());
        if on && x > g.box_x && x + 1 < g.box_x + g.box_w { Spot::Seat(i) } else { Spot::None }
    }

    /// 第 `i` 个会话的编号。
    #[cold]
    pub(super) fn recent(&self, i: u16) -> Option<String> {
        self.recents.as_ref()?.seats.get(i as usize).map(#[cold] |s| s.id.clone())
    }

    /// 输入框空着按 ↓ 走到会话上，↑、Esc、← 回来，Enter、→ 进去。别的键回输入框，交回假的，由它接着办。
    #[lean]
    pub(super) fn walk_recents(&mut self, key: Key, mods: u8) -> bool {
        let n = self.recents.as_ref().map_or(0, #[cold] |r| r.shown()) as u16;
        let jobs = self.core.standing(self.view.sid).0 > 0;
        self.focus = match (self.focus, key) {
            (_, _) if n == 0 => return false,
            // 有后台命令的先到「N 个后台命令」。
            (Focus::Input, Key::Down) if mods == 0 && !jobs && self.input.is_empty() && !self.input.bang() => Focus::Seat(0),
            (Focus::Jobs, Key::Down) if mods == 0 => Focus::Seat(0),
            (Focus::Seat(i), Key::Down) if mods == 0 => Focus::Seat((i + 1).min(n - 1)),
            (Focus::Seat(0), Key::Up) if mods == 0 => if jobs { Focus::Jobs } else { Focus::Input },
            (Focus::Seat(i), Key::Up) if mods == 0 => Focus::Seat(i - 1),
            (Focus::Seat(_), Key::Esc | Key::Left) if mods == 0 => Focus::Input,
            (Focus::Seat(i), Key::Enter | Key::Right) if mods & !CTRL == 0 => {
                let id = self.recent(i).unwrap_or_default();
                self.enter_recent(&id);
                return true;
            }
            (Focus::Seat(_), _) => {
                self.focus = Focus::Input;
                return false;
            }
            _ => return false,
        };
        true
    }

    /// 进入编号是 `id` 的会话。当场打不开的重新列一遍：多半是刚删掉了，或者刚在别的窗口里打开。
    #[lean]
    pub(super) fn enter_recent(&mut self, id: &str) {
        let was = self.view.sid;
        self.focus = Focus::Input;
        if !id.is_empty() {
            self.go(id);
        }
        if self.view.sid == was && self.next.is_none() {
            self.renew_recents();
        }
    }
}

impl Recents {
    /// 会话 `id` 在别的窗口里变成 `live` 这样了；交回要不要重画。做完了的，用量、时刻重新读，先后不动；没有列着、忙起来了的，重新排一次。
    #[lean]
    pub(super) fn hear(&mut self, id: &str, live: u8) -> bool {
        let Some(x) = self.seats.iter_mut().find(#[cold] |x| x.id == id) else {
            (self.stale, self.anew) = (self.stale || works(live), self.anew || works(live));
            return works(live);
        };
        let was = core::mem::replace(&mut x.live, live);
        self.stale |= works(was) && !works(live);
        if works(was) != works(live) {
            x.start = if works(live) { fmt::mono_ms() } else { 0 };
        }
        was != live
    }

    /// 去列最近的几个，多列一个：当前的会话可能也在里面（说过的话都撤回了）。
    #[cold]
    #[inline(never)]
    fn ask(&mut self, core: &super::Core) {
        (self.look, self.asked, self.stale) = (Some(core.scan(opt::HOME_SESSION_ROWS.get() as usize + 1, true)), fmt::mono_ms(), false);
        self.whole = core::mem::take(&mut self.anew);
    }
}
