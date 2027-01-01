//! 窗口够宽的时候右边的侧边栏：这个会话叫什么、用哪一张预设、在哪里工作，上下文，说过的话。属于 head 层。
//!
//! 几段的先后、用词、颜色照旧版的 `ui/sidebar.rs`。数都是现成的，里面的东西变了才重排一遍，只写变了的行。没有出现的时候只占一个空指针，
//! 这里的代码也不载入。

use std::sync::Arc;

use super::super::screen::fnv;
use super::super::style::{Line, REVERSE, Role, Sty};
use super::super::timeline::bar::{groove, thumb};
use super::super::timeline::{Ends, View, chosen, pos};
use super::sessions::live;
use super::{App, Core, SessionId, fmt, geo, menu, meter, opt, status, text, theme, tx, words};
use crate::base::fmt::Arg::S;
use crate::base::opt::nth;
use crate::base::split::boot;
use crate::core::{Listing, Live, log};

/// 和正文之间的竖线；它后面空一格，右边也空一格。
const EDGE: &str = "│";

/// 点一行是做什么。
#[derive(Clone, Copy, Default, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub(super) enum Hit {
    #[default]
    None,
    /// 跳到日志第几行的那句话。
    Jump(u32),
    /// 切到列着的第几个会话。
    Go(usize),
    /// 复制会话的完整编号。
    Id,
}

/// 「最近会话」的一行。
pub(super) struct Seat {
    pub(super) id: String,
    name: String,
    /// 怎么样了，见 [`menu::icon_of`]。
    pub(super) live: u8,
}

/// 要读硬盘才知道的几样，只在变了以后再看一次。
#[derive(Default)]
pub(super) struct Side {
    /// 照哪个会话（它的编号）看的，那时换过几次预设。
    seen: (u64, usize),
    /// 工作目录、预设两行，见 [`status::fixed`]。空的是还没有看过。
    fixed: String,
    /// 最近说过的几句，老的在前：在日志的第几行，头一行写着什么。日志变过（`rev`）就都重新读。
    jumps: Vec<(u32, String)>,
    rev: u32,
    /// 上一次认的是第几行、点了做什么：重画以前不变，鼠标停着不动时不用每一帧都排。
    on: Option<(u16, Hit)>,
    /// 最近的会话，近的在前，当前的在内（排在名额以外的在最后）；列好了、还没有画的；正在列的那一次，上一次是几时开始列的。
    pub(super) seats: Vec<Seat>,
    next: Option<Vec<Seat>>,
    pub(super) look: Option<Arc<Listing>>,
    pub(super) asked: u64,
    /// 要重新列。
    pub(super) stale: bool,
    /// 这个窗口里开着的几个会话各怎么样，算成一个数；有几个在跑。
    sign: u32,
    works: usize,
    /// 转圈的记号在哪几行，现在画的是第几格。
    pub(super) spins: Vec<u16>,
    /// 当前的那一个转着的话在哪一行，它的颜色和别的不一样。
    mine: u16,
    pub(super) step: usize,
    /// 一共几行，露着的头一行是第几行；鼠标在它上面，放不下的画滚动条。
    pub(super) total: u16,
    pub(super) top: u16,
    pub(super) near: bool,
    /// 选中的字，见 [`App::holds`]：第几行从内容的头一行数，列从竖线数。
    pub(super) held: Ends,
}

/// 内容从窗口的第几行起，上面空着，不跟着滚。
const TOP: u16 = 1;

/// 窗口 `w` 列宽、`h` 行高时侧边栏连竖线占几列，没有的是 0。
#[boot]
#[inline(never)]
pub(super) fn wide(w: u16, h: u16) -> u16 {
    let (from, side) = (opt::SIDEBAR_FROM.get() as u16, opt::SIDEBAR_WIDTH.get() as u16 + 1);
    if from > 0 && w >= from.max(side + geo::MIN_W) && h >= geo::MIN_H { side } else { 0 }
}

/// 一行一行地排，排好一行交给 `f` 一行，连同它是第几行、点了做什么、是不是上一行放不下折下来的。
struct Rows<'a> {
    line: &'a mut Line,
    /// 标题有几列；内容缩进两格。
    room: usize,
    /// 点正在排的这一行是做什么。
    hit: Hit,
    more: bool,
    /// 排到第几行。
    y: u16,
    f: &'a mut dyn FnMut(u16, &mut Line, Hit, bool),
}

impl Rows<'_> {
    /// 另起一行，内容前面空 `n` 格。
    #[cold]
    fn open(&mut self, n: usize) {
        geo::clear(self.line);
        self.line.push(EDGE, theme::DIM);
        geo::pad(self.line, n, theme::TEXT);
        self.line.lead = self.line.text.len() as u16;
    }

    #[cold]
    fn close(&mut self) {
        (self.f)(self.y, self.line, core::mem::take(&mut self.hit), core::mem::take(&mut self.more));
        self.y += 1;
    }

    /// 一段的标题，它前面空一行；头一段的不空。
    #[cold]
    fn head(&mut self, s: &str, first: bool) {
        if !first {
            self.open(0);
            self.close();
        }
        self.open(1);
        self.line.cut(s, self.room, Sty::of(Role::Accent));
        self.close();
    }

    #[cold]
    fn item(&mut self, s: &str) {
        self.open(3);
        self.line.cut(s, self.room - 2, theme::DIM);
        self.close();
    }

    /// 前面带一格记号的一行，记号写在缩进里。
    #[cold]
    #[inline(never)]
    fn marked(&mut self, icon: char, sty: Sty, s: &str, say: Sty, hit: Hit) {
        self.open(1);
        let (mut buf, was) = ([0; 4], self.line.text.len());
        self.line.push(icon.encode_utf8(&mut buf), sty);
        let wide = text::width(&self.line.text[was..]);
        geo::pad(self.line, 2usize.saturating_sub(wide), theme::TEXT);
        // 记号不能选中。
        self.line.lead = self.line.text.len() as u16;
        self.line.cut(s, self.room - 2, say);
        self.hit = hit;
        self.close();
    }

    /// 路径折行：一行尽量多放，断在这一行最后一个 `/` 后面；打头的那个不算，一级目录自己就放不下的从中间断开。
    #[cold]
    #[inline(never)]
    fn path(&mut self, mut s: &str) {
        while !s.is_empty() {
            let fits = text::fit(s, self.room - 2).0;
            let end = if fits == s.len() { fits } else { s.as_bytes()[1..fits].iter().rposition(#[cold] |&b| b == b'/').map_or(fits, #[cold] |i| i + 2) };
            self.item(&s[..end]);
            s = &s[end..];
            self.more = true;
        }
        self.more = false;
    }
}

/// 从上到下排一遍，窗口放不下的也排，每一行交给 `f`（见 [`Rows`]），交回一共几行；`wide` 是侧边栏连竖线几列。没有东西的一段
/// 整个不要。数和 `/status` 的是同一份。
#[cold]
#[inline(never)]
fn each(side: &Side, core: &Core, view: &View, (line, wide): (&mut Line, u16), f: &mut dyn FnMut(u16, &mut Line, Hit, bool)) -> u16 {
    let rows = &mut Rows { line, room: (wide as usize).saturating_sub(3), hit: Hit::None, more: false, y: 0, f };
    let (sid, u, mut buf, mut said) = (view.sid, view.used(core), String::new(), String::new());
    let title = text::one_line(core.title(sid), &mut buf);
    // 那一根条至多占给它的三分之一。
    let (all, bar) = status::facts(core, view, &side.fixed, (rows.room - 2) * 3);
    let cell = #[cold] |row, k| nth(nth(&all, '\n', row), '\t', k);
    let mut item = #[cold] |rows: &mut Rows, parts: &[&str]| {
        said.clear();
        fmt::put(&mut said, parts);
        rows.item(&said);
    };
    rows.head(if title.is_empty() { tx::UNTITLED.get() } else { title }, true);
    // 不留在硬盘上的，编号没有用处。
    if !cell(0, 0).is_empty() {
        rows.hit = Hit::Id;
        item(rows, &["#", menu::short(cell(0, 0))]);
    }
    let mut worn = String::new();
    let (name, is) = (S(cell(2, 0)), cell(2, 1));
    if is.is_empty() { tx::SIDE_PRESET.put(&[name], &mut worn) } else { tx::SIDE_PRESET_IS.put(&[name, S(is)], &mut worn) }
    rows.item(&worn);

    rows.head(tx::SIDE_DIR.get(), false);
    rows.path(cell(1, 0));

    if u.used > 0 {
        rows.head(tx::ST_NAMES.at(4).get(), false);
        let (window, [mut used, mut whole, mut part]) = (core.window(sid), [const { String::new() }; 3]);
        meter::short(u.used, &mut used);
        if window > 0 {
            meter::short(window, &mut whole);
            meter::percent(u.used, window, &mut part);
            item(rows, &[&used, " / ", &whole, words::sep(), &part, "%"]);
            rows.open(3);
            meter::tint(cell(4, 0), bar, rows.line);
            rows.close();
        } else {
            rows.item(&used);
        }
        let folds = core.log(sid).entries()[core.log(sid).own()..].iter().filter(#[cold] |e| e.kind == log::COMPACT).count();
        if folds > 0 {
            used.clear();
            tx::SIDE_FOLDS.num(folds as u64, &mut used);
            rows.item(&used);
        }
    }

    // 老的在上，同正文。跟着最新的时候，现在的是最后一句。
    if let Some(last) = side.jumps.last() {
        rows.head(tx::SIDE_JUMPS.get(), false);
        let now = if view.spoken == u32::MAX { last.0 } else { view.spoken };
        for &(l, ref s) in &side.jumps {
            rows.marked(if l == now { opt::ICON_PROMPT.char() } else { ' ' }, Sty::of(Role::Accent), s, theme::DIM, Hit::Jump(l));
        }
    }

    if !side.seats.is_empty() {
        rows.head(tx::SIDE_RECENT.get(), false);
        let is_here = #[cold] |s: &Seat| matches!(s.live, menu::HERE | menu::HERE_BUSY);
        let (most, now) = (opt::SIDEBAR_SESSIONS.get() as usize, side.seats.iter().position(is_here).unwrap_or(0));
        for i in 0..side.seats.len().min(most) {
            // 当前的排在名额以外：接在最后。
            let i = if i + 1 == most { now.max(i) } else { i };
            let s = &side.seats[i];
            let (icon, role) = menu::icon_of(s.live, side.step);
            let role = if s.live == menu::HERE_BUSY { Role::Accent } else { role };
            rows.marked(icon, Sty::of(role), &s.name, if i == now { theme::TEXT } else { theme::DIM }, Hit::Go(i));
        }
    }

    rows.y
}

/// 选中的是第 `y` 行（`l`）的哪几个字节。
#[cold]
fn held(ends: Ends, y: u16, l: &Line) -> (usize, usize) {
    chosen(ends.map(#[cold] |(a, b)| (a.min(b), a.max(b))), pos(y as u32, 0, 0), l)
}

/// 空的一行，只有竖线。
#[cold]
fn blank(line: &mut Line) {
    geo::clear(line);
    line.push(EDGE, theme::DIM);
}

/// 会话的名字，截到 `room` 列；还没有的是「新会话」。
#[cold]
#[inline(never)]
fn named(title: &str, room: usize) -> String {
    let (mut buf, mut out) = (String::new(), String::new());
    text::truncate(if title.is_empty() { tx::UNTITLED.get() } else { text::one_line(title, &mut buf) }, room, &mut out);
    out
}

/// `live` 这样的会话有事在运行。
#[cold]
pub(super) fn spins_at(live: u8) -> bool {
    matches!(live, menu::HERE_BUSY | menu::BUSY | menu::BUSY_ELSEWHERE)
}

/// 这个窗口里开着的几个会话各怎么样，算成一个数；有几个在跑。
#[cold]
fn signed(core: &Core, began: &[(SessionId, u64)], mine: SessionId) -> (u32, usize) {
    let (mut sign, mut works) = (0u32, 0);
    core.each(&mut #[cold] |s, _| {
        let live = live(core, began, mine, s);
        works += spins_at(live) as usize;
        sign = (sign ^ live as u32).wrapping_mul(0x0100_0193);
    });
    (sign, works)
}

impl Side {
    /// 去列最近的会话，列好了见 [`App::seat`]。
    #[cold]
    #[inline(never)]
    fn ask(&mut self, core: &Core) {
        (self.look, self.asked, self.stale) = (Some(core.scan(opt::SIDEBAR_SESSIONS.get() as usize, false)), fmt::mono_ms(), false);
    }

    /// 这几个删掉了：列着的去掉，下一帧重新列。
    #[cold]
    #[inline(never)]
    pub(super) fn gone(&mut self, all: &[(String, Result<bool, String>)]) {
        self.seats.retain(#[cold] |s| !all.iter().any(#[cold] |(id, r)| r.is_ok() && *id == s.id));
        (self.on, self.stale) = (None, true);
    }

    /// 列着的会话怎么样了，照现在的写；`moved` 是换了会话。换了会话的、有一个跑完了的，重新列。
    #[cold]
    #[inline(never)]
    fn mind(&mut self, core: &Core, began: &[(SessionId, u64)], mine: SessionId, moved: bool, room: usize) {
        // 没有这一段的也记下，不然核心每办一件事都当作变了（见 [`App::minded`]），整屏重画一遍。
        let ((sign, works), most) = (signed(core, began, mine), opt::SIDEBAR_SESSIONS.get() as usize);
        let less = core::mem::replace(&mut self.works, works) > works;
        self.sign = sign;
        if most == 0 || core.ephemeral() {
            return self.seats.clear();
        }
        if let Some(next) = self.next.take() {
            self.seats = next;
        }
        if moved || less || self.stale && self.look.is_none() {
            self.ask(core);
        }
        let id = core.id(mine);
        // 当前的还没有列着：在列的话先放在最后，不然是刚开始的，它最新。
        if !self.seats.iter().any(#[cold] |s| s.id == id) {
            let at = if self.look.is_some() { self.seats.len() } else { 0 };
            self.seats.insert(at, Seat { id: id.into(), name: String::new(), live: menu::HERE });
        }
        core.each(&mut #[cold] |s, id| {
            if let Some(seat) = self.seats.iter_mut().find(#[cold] |x| x.id == id) {
                seat.live = live(core, began, mine, s);
                if s == mine {
                    seat.name = named(core.title(s), room - 2);
                }
            }
        });
    }

    /// 再看一遍最近说过的几句，没有读过的才读。交回是不是都读到了。
    #[cold]
    #[inline(never)]
    fn recall(&mut self, core: &Core, view: &mut View, room: usize) -> bool {
        let rev = core.log(view.sid).rev();
        if core::mem::replace(&mut self.rev, rev) != rev {
            self.jumps.clear();
        }
        let (mut old, mut all) = (core::mem::take(&mut self.jumps), true);
        for l in view.lately(core, opt::SIDEBAR_JUMPS.get() as usize) {
            let said = match old.iter_mut().find(#[cold] |j| j.0 == l) {
                Some(j) => Some(core::mem::take(&mut j.1)),
                None => view.opening(core, l, room - 2),
            };
            all &= said.is_some();
            self.jumps.extend(said.map(#[cold] |s| (l, s)));
        }
        all
    }
}

impl App {
    /// 里面有什么可能变了，画的时候看不出来的：下一帧重画。预设可能改过、删了的（`worn`），重新看。
    #[cold]
    pub(super) fn unfix(&mut self, worn: bool) {
        self.scr.told = 0;
        self.side.iter_mut().filter(#[cold] |_| worn).for_each(#[cold] |s| s.fixed.clear());
    }

    /// 画侧边栏，从上到下，只写变了的行。里面的东西变了才叫它（见 [`Screen::told`]），所以走完就把少用的代码放掉：回答流着字的时候、停着的时候，
    /// 这里的代码都不占内存。
    ///
    /// [`Screen::told`]: super::super::screen::Screen::told
    #[cold]
    #[inline(never)]
    pub(super) fn draw_side(&mut self) {
        let step = self.beat(self.busy()).0;
        let App { core, view, scr, geo: g, line, side, lp, began, at, .. } = self;
        let (side, room) = (side.get_or_insert_default(), scr.side as usize - 3);
        (side.on, side.near) = (None, at.0 >= g.w);
        let worn = core.log(view.sid).entries().iter().filter(#[cold] |e| (e.kind, e.n) == (log::OTHER, log::PRESET)).count();
        let seen = (fnv(core.id(view.sid).as_bytes()), worn);
        // 读配置会走到起来时的代码，同 [`App::command`]。
        let was = core::mem::replace(&mut side.seen, seen);
        if was != seen || side.fixed.is_empty() {
            side.fixed = status::fixed(core, view.sid);
            lp.timer(0, super::T_IDLE);
        }
        if was.0 != seen.0 {
            side.jumps.clear();
            side.held = None;
        }
        // 说过的话还有没读到的：先画别的，一会儿再来。
        if !side.recall(core, view, room) {
            scr.told = 0;
            lp.timer(super::RETRY_MS, super::T_PANEL);
        }
        if !core.watching() {
            core.listen_in(true, lp);
        }
        side.mind(core, began, core.boss(view.sid), was.0 != seen.0, room);
        side.step = step;
        lp.spent();
        // 滚下去过的、要画滚动条的，先数一共几行；人滚到的地方不动，内容少了才往上收。
        let (h, wide) = (g.h - TOP, scr.side);
        if side.top > 0 || side.near {
            side.total = each(side, core, view, (line, wide), &mut #[cold] |_, _, _, _| {});
        }
        side.top = side.top.min(side.total.saturating_sub(h));
        // 滑块只在鼠标停在这里时画：先看在不在，不在的连算它的那一片都不载入。
        let (top, bar) = (side.top, if side.near { thumb(side.total as u64, h, side.top as u64) } else { None });
        let mut put = #[cold] |y: u16, l: &mut Line| {
            if let Some(bar) = bar {
                groove(l, wide as usize - 1, bar, y);
            }
            scr.beside(y + TOP, l);
        };
        let (mut spins, mut mine) = (Vec::new(), 0);
        let total = each(side, core, view, (line, wide), &mut #[cold] |i, l, hit, _| {
            let Some(y) = i.checked_sub(top).filter(#[cold] |&y| y < h) else { return };
            if let Hit::Go(i) = hit && spins_at(side.seats[i].live) {
                spins.push(y + TOP);
                mine = if side.seats[i].live == menu::HERE_BUSY { y + TOP } else { mine };
            }
            let (a, b) = held(side.held, i, l);
            if a < b {
                l.over(a, b, REVERSE, 0);
            }
            put(y, l);
        });
        // 上面空着的一行，剩下的几行。
        for y in total.saturating_sub(top)..h {
            blank(line);
            put(y, line);
        }
        blank(line);
        scr.beside(0, line);
        (side.total, side.spins, side.mine) = (total, spins, mine);
    }

    /// 侧边栏里露着的头一行是第几行内容、露着几行。
    #[cold]
    pub(super) fn shows(&self) -> (u16, usize, usize) {
        self.side.as_ref().map_or((0, 0, 0), #[cold] |s| (TOP, s.top as usize, s.total.saturating_sub(s.top).min(self.geo.h - TOP) as usize))
    }

    /// 选中的字在侧边栏里。
    #[cold]
    pub(super) fn aside(&self) -> bool {
        self.side.as_ref().is_some_and(#[cold] |s| s.held.is_some())
    }

    /// 侧边栏滚 `by` 行。
    #[cold]
    pub(super) fn roll_side(&mut self, by: isize) {
        let h = self.geo.h - TOP;
        let Some(s) = &mut self.side else { return };
        s.top = s.top.saturating_add_signed(by as i16).min(s.total.saturating_sub(h));
        self.unfix(false);
    }

    /// 鼠标来到侧边栏上、离开了：放不下的，滚动条跟着出现、收起。
    #[cold]
    pub(super) fn near_side(&mut self) {
        let (h, on) = (self.geo.h - TOP, self.at.0 >= self.geo.w);
        let Some(s) = &mut self.side else { return };
        if core::mem::replace(&mut s.near, on) != on && s.total > h {
            self.unfix(false);
            self.dirty = true;
            self.lp.timer(opt::FRAME_MS.get() as u64, super::T_FRAME);
        }
    }

    /// 复制侧边栏里选中的字：滚出去的也抄，空的一行不要，折下来的接回上一行。
    #[cold]
    #[inline(never)]
    pub(super) fn take_side(&mut self) {
        let App { core, view, scr, line, side: Some(side), .. } = self else { return };
        let mut out = String::new();
        each(side, core, view, (line, scr.side), &mut #[cold] |y, l, _, more| {
            let (a, b) = held(side.held, y, l);
            if a < b {
                let seam = if more || out.is_empty() { "" } else { "\n" };
                fmt::put(&mut out, &[seam, &l.text[a..b]]);
            }
        });
        if !out.trim_ascii().is_empty() {
            self.copy(Some(out));
        }
    }

    /// 转圈的记号走到第 `step` 格：只写这一个字。隔一阵再看一次别的窗口里的跑完了没有。
    #[cold]
    #[inline(never)]
    pub(super) fn spin_side(&mut self, step: usize) {
        let App { core, scr, line, side: Some(side), .. } = self else { return };
        if side.spins.is_empty() || side.step == step {
            return;
        }
        side.step = step;
        let icon = menu::icon_of(menu::BUSY, step).0;
        for &y in &side.spins {
            geo::clear(line);
            line.push(icon.encode_utf8(&mut [0; 4]), Sty::of(if y == side.mine { Role::Accent } else { Role::Dim }));
            scr.speck(y, line);
        }
        if side.seats.iter().any(#[cold] |s| s.live == menu::BUSY_ELSEWHERE) && side.look.is_none() && fmt::mono_ms() - side.asked > opt::SIDEBAR_REFRESH_S.get() as u64 * 1000 {
            side.ask(core);
        }
    }

    /// 最近的会话列好了：下一帧换上。
    #[cold]
    #[inline(never)]
    pub(super) fn seat(&mut self) {
        let App { core, view, scr, side: Some(side), .. } = self else { return };
        let Some(found) = side.look.as_ref().and_then(#[cold] |l| core.gather(l)) else { return };
        let mut seats: Vec<Seat> = Vec::new();
        let (mine, most, room) = (core.id(core.boss(view.sid)), opt::SIDEBAR_SESSIONS.get() as usize, (scr.side as usize).saturating_sub(5));
        for m in found {
            let here = m.id == mine;
            if m.title.is_empty() && m.live != Live::Busy && !here {
                continue;
            }
            if seats.len() < most || here {
                seats.push(Seat { id: m.id, name: named(&m.title, room), live: menu::both(m.live, m.unseen)[0] });
            }
        }
        (side.look, side.next) = (None, Some(seats));
        self.unfix(false);
        self.dirty = true;
    }

    /// 核心办完了一件事：开着的几个会话里有哪个和画着的不一样了，要重画。
    #[cold]
    pub(super) fn minded(&mut self) {
        let App { core, view, began, side: Some(side), .. } = self else { return };
        if side.sign != signed(core, began, core.boss(view.sid)).0 {
            self.unfix(false);
            self.dirty = true;
        }
    }

    /// 侧边栏的第 `y` 行点了做什么。
    #[inline(always)]
    pub(super) fn beside(&mut self, y: u16) -> Hit {
        match self.side.as_ref().and_then(#[cold] |s| s.on) {
            Some((at, hit)) if at == y => hit,
            _ => self.look_beside(y),
        }
    }

    /// 照现在的再排一遍来认。
    #[cold]
    #[inline(never)]
    fn look_beside(&mut self, y: u16) -> Hit {
        let App { core, view, scr, line, side: Some(side), .. } = self else { return Hit::None };
        let (at, mut on) = (y.checked_sub(TOP).map(#[cold] |y| y + side.top), Hit::None);
        each(side, core, view, (line, scr.side), &mut #[cold] |i, _, hit, _| if at == Some(i) { on = hit });
        side.on = Some((y, on));
        on
    }

    /// 点了侧边栏的第 `y` 行。
    #[cold]
    #[inline(never)]
    pub(super) fn tap_side(&mut self, y: u16) {
        match self.beside(y) {
            Hit::None => {}
            Hit::Jump(line) => _ = self.view.jump(&self.core, line),
            Hit::Id => self.copy(Some(self.core.id(self.view.sid).into())),
            Hit::Go(i) => {
                let id = self.side.as_ref().map_or(String::new(), #[cold] |s| s.seats[i].id.clone());
                if id != self.core.id(self.view.sid) {
                    self.menu = None;
                    self.go(&id);
                }
            }
        }
    }

    /// 侧边栏出现、收起，占 `side` 列：接着要整屏重画。
    #[cold]
    #[inline(never)]
    pub(super) fn flank(&mut self, side: u16) {
        (self.scr.side, self.side) = (side, None);
    }
}
