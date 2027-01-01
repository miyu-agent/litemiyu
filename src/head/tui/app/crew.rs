//! 输入框下面的子代理：状态行下面空一行，主会话一行，没有做完的子代理一个一行，写着它在做什么。焦点从输入框往下走到这里，切换进去看，停下它。
//! 样子、按键照旧版的 `ui/agents.rs`、`focus.rs`。属于 head 层。
//!
//! 每一行写什么都在画的时候向核心要（[`Core::crew`]），这里只记画了哪几行、滚到了第几个。没有子代理的时候什么都没有，也走不到这里。

use super::super::style::{BOLD, Role, Sty};
use super::super::term::Key;
use super::super::timeline::Place;
use super::{App, Panel, Spot, T_CREW, geo, held_up, keys, meter, opt, text, theme, tx, words};
use crate::base::fmt;
use crate::core::{Core, Doing, Mate, SessionId};

/// 焦点在哪里：输入框；状态行里的「N 个后台命令」；下面的一行，里面是那一行的会话（主会话也是一行）。
#[derive(Clone, Copy, Default, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub(super) enum Focus {
    #[default]
    Input,
    Jobs,
    Row(u32),
    /// 首页列着的第几个会话，见 `recents.rs`。
    Seat(u16),
}

/// 画着的一行：一个会话；没有画出来的还有几个，在下面的是真。
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Row {
    Talk(u32),
    More(u16, bool),
}

/// 画着的几行。
#[derive(Default)]
pub(super) struct Crew {
    /// 从上到下，头一行是主会话。窗口太矮、没有地方画的是空的。
    pub rows: Vec<Row>,
    /// 各行合成的两个数，见 [`App::heed`]。
    pub sign: (u32, u32),
    /// 从第几个子代理画起；上一次要看得见的是哪一个、在第几行（主会话是 0）、那时一共几个、画得下几个：换了才跟着滚，不然人用滚轮滚开了又被拉回来。
    top: usize,
    aim: (u32, usize, usize, usize),
    /// 焦点的那一行到这几行的底有几行（连它自己）：别的做完了，它还在屏幕上原来的地方。不在选、刚换了一行、滚开了的是 0。
    low: usize,
    /// 从哪个主会话换出去的，那时正文停在哪里。
    back: Option<(SessionId, Place)>,
}

/// 一共 `total` 个，至多画 `most` 个，从第 `top` 个画起：交回从第几个画到第几个（不含）、前面要不要写还有几个。前后没有画的各占一行，所以两头
/// 都有的时候少画一个；只画得下一个的只写后面的。要看得见的是第 `aim` 个。
#[cold]
#[inline(never)]
pub(super) fn window(total: usize, most: usize, top: usize, aim: Option<usize>) -> (usize, usize, bool) {
    let last = total.saturating_sub(most);
    let from = #[cold] |top: usize| {
        let top = top.min(last);
        let ends = top == 0 || top == last;
        (top, (top + if ends { most } else { (most - 1).max(1) }).min(total), top > 0 && (ends || most > 1))
    };
    let mut w = from(aim.map_or(top, #[cold] |a| top.min(a)));
    while aim.is_some_and(#[cold] |a| a >= w.1) && w.0 < last {
        w = from(w.0 + 1);
    }
    w
}

/// 焦点在第 `row` 行（主会话是 0），从第几个画起，它到底才正好是 `low` 行；离 `top` 最近的那一个。
#[cold]
#[inline(never)]
fn seat(total: usize, most: usize, top: usize, row: usize, low: usize) -> Option<usize> {
    let fits = #[cold] |&t: &usize| {
        let (from, to, up) = window(total, most, t, None);
        let down = to + (to < total) as usize;
        low == if row == 0 { 1 + up as usize + down - from } else if (from + 1..=to).contains(&row) { down + 1 - row } else { 0 }
    };
    (0..=total.saturating_sub(most)).filter(fits).min_by_key(#[cold] |t| t.abs_diff(top))
}

/// 第 `i` 行往下，它的第 `depth` 层还有没有别的：先碰到更浅的就没有了。
#[cold]
fn more(all: &[Mate], i: usize, depth: u32) -> bool {
    all[i + 1..].iter().find(#[cold] |m| m.depth <= depth).is_some_and(#[cold] |m| m.depth == depth)
}

/// 带着派它的会话的对话的，名字前面的记号，别的没有。
#[cold]
fn fork(m: &Mate, out: &mut String) {
    if m.fork {
        words::put(opt::ICON_FORK.char(), " ", out);
    }
}

/// 第 `i` 行名字那一格：连线、记号、名字、收着几个。太深的只画靠外的几层，记号前面写它是第几层。
#[cold]
#[inline(never)]
fn name(all: &[Mate], i: usize, mark: char, most: u32) -> String {
    let (m, mut out, mut buf) = (&all[i], String::new(), String::new());
    // 第 1 层前面没有线，和主会话对齐。
    for d in 2..m.depth.min(most + 1) {
        out.push_str(if more(all, i, d) { "│ " } else { "  " });
    }
    if m.depth > 1 {
        out.push_str(if more(all, i, m.depth) { "├ " } else { "└ " });
    }
    if m.depth > most + 1 {
        fmt::num(m.depth as u64, &mut out);
        out.push_str("› ");
    }
    words::put(mark, " ", &mut out);
    fork(m, &mut out);
    out.push_str(if m.depth == 0 { tx::MAIN_ROW.get() } else { text::one_line(m.title, &mut buf) });
    if m.folded > 0 {
        tx::MATES_IN.num(m.folded as u64, &mut out);
    }
    out
}

/// 右边那一格：用了多少 token、多久，没有的不写。
#[cold]
#[inline(never)]
fn spent(m: &Mate) -> String {
    let mut out = String::new();
    if m.tokens > 0 {
        meter::short(m.tokens, &mut out);
    }
    if let Some(ms) = m.ms {
        out.push_str(if out.is_empty() { "" } else { words::sep() });
        meter::clock(ms / 1000, &mut out);
    }
    out
}

/// 中间那一格：它在做什么。
#[cold]
#[inline(never)]
pub fn doing(core: &Core, m: &Mate) -> String {
    // 重试、压缩的时候写的和进度那一行一样。
    if m.depth > 0 && m.busy && (core.folding(m.sid) || core.retrying(m.sid).is_some()) {
        return held_up(core, m.sid);
    }
    let said = match (m.doing, m.tool) {
        (Doing::Nothing, _) => return String::new(),
        (Doing::Replying, _) => tx::REPLYING,
        (Doing::Calling, "shell") => tx::RUN_COMMAND,
        (Doing::Calling, "view") => tx::VIEW,
        (Doing::Thinking | Doing::Calling, _) => tx::THINKING,
        (Doing::Interrupted, _) => tx::INTERRUPTED,
        (how, _) => tx::MATE_IS.at(how as usize - Doing::Queued as usize),
    };
    let (mut out, mut buf) = (String::from(said.get()), String::new());
    if !m.said.is_empty() {
        out.push_str(words::sep());
        out.push_str(text::one_line(m.said, &mut buf));
    }
    out
}

impl App {
    /// 核心办完了一件事：哪几个、收着几个、在不在做事和画着的不一样了，要重画。只是换了一步的，
    /// 单单重画这几行；多用了 token 的等下一秒，见 [`App::draw_crew`]。
    #[cold]
    #[inline(never)]
    pub(super) fn heed(&mut self) {
        self.forget();
        if self.side.is_some() {
            self.minded();
        }
        let (all, mut sign) = (self.core.crew(self.view.sid), (0u32, 0u32));
        // 派了子代理的是别的会话。
        if all.len() == 1 && self.crew.is_none() {
            return;
        }
        for m in &all {
            for n in [m.sid.0, m.folded as u32, if m.busy { 0 } else { 1 + m.doing as u32 }] {
                sign.0 = (sign.0 ^ n).wrapping_mul(0x0100_0193);
            }
            sign.1 = sign.1.wrapping_mul(31).wrapping_add(m.doing as u32 * 512 + (m.said.len() + m.tool.len()) as u32);
        }
        let was = core::mem::replace(&mut self.crew.get_or_insert_default().sign, sign);
        if was.0 != sign.0 {
            self.dirty = true;
        } else if was.1 != sign.1 {
            self.lp.timer(0, T_CREW);
        }
    }

    /// 收走了的子代理、让给了别的窗口的会话不再记着：它的编号会给下一个会话，那一个就带着它的开始时刻、「还没有看过」。
    #[cold]
    #[inline(never)]
    fn forget(&mut self) {
        let App { core, began, .. } = self;
        began.retain(#[cold] |b| core.seated(b.0));
    }

    /// 列着的几行各是哪个会话，头一个是主会话。
    #[cold]
    #[inline(never)]
    fn listed_crew(&self) -> Vec<u32> {
        self.core.crew(self.view.sid).iter().map(#[cold] |m| m.sid.0).collect()
    }

    /// 画一帧以前：这几行连上面的空行占多高；画哪几个也在这里定下。首页不画，窗口太矮的也不画。人在这几行里选的时候，做完的先留着：拿掉以后焦点
    /// 的那一行不挪，才拿掉它。
    #[cold]
    #[inline(never)]
    pub(super) fn muster(&mut self, home: bool, status_h: u16) -> u16 {
        let App { core, view, input, focus, crew, geo: g, lp, .. } = self;
        let at = if let Focus::Row(at) = *focus && input.is_empty() { at } else { u32::MAX };
        core.picking(Some(view.sid).filter(#[cold] |_| at != u32::MAX), lp);
        // 正文的头一行、中间固定的几行、输入框的头一行字、这里的空行和主会话让出来，剩下的才是子代理的。很矮的窗口里至多占四分之一：正文也要有地方。
        let room = if home { 0 } else { g.h.saturating_sub(status_h + 7) as usize };
        let most = (opt::AGENT_ROWS.get() as usize).min(g.h as usize / 4);
        // 列不完的，要写还有几个。
        let most = #[cold] |n: usize| most.min(if n > most.min(room) { room.saturating_sub(1) } else { room });
        let (top, low) = crew.as_ref().map_or((0, 0), #[cold] |c| (c.top, if c.aim.0 == at { c.low } else { 0 }));
        let mut from = None;
        while at != u32::MAX {
            let all = core.crew(view.sid);
            // 选中的没了的，见下面：留着的都不用留。
            let row = all.iter().position(#[cold] |m| m.sid.0 == at);
            let stays = #[cold] |n: usize, row| if low.min(most(n)) > 0 { seat(n, most(n), top, row, low) } else { None };
            from = row.and_then(#[cold] |r| stays(all.len() - 1, r));
            let goes = #[cold] |&(i, m): &(usize, &Mate)| m.over && row != Some(i) && (from.is_none() || row.and_then(#[cold] |r| stays(all.len() - 2, r - (i < r) as usize)).is_some());
            let Some(gone) = all.iter().enumerate().find(goes).map(#[cold] |x| x.1.sid) else { break };
            core.shed(gone, lp);
        }
        let (all, mut buf) = (core.crew(view.sid), String::new());
        let mut title = String::new();
        if let Some(m) = all.iter().find(#[cold] |m| m.sid == view.sid) {
            fork(m, &mut title);
            title.push_str(text::one_line(m.title, &mut buf));
        }
        if *input.agent != title {
            input.agent = title.into();
        }
        let n = all.len() - 1;
        if n == 0 {
            *crew = None;
        }
        let most = most(n);
        if n == 0 || most == 0 {
            if let Focus::Row(_) = *focus {
                *focus = Focus::Input;
            }
            crew.iter_mut().for_each(#[cold] |c| c.rows.clear());
            return 0;
        }
        let crew = crew.get_or_insert_default();
        // 焦点在的那一个没了的，落到同一行现在的那一个上；下面没有了的是最后一行。
        let find = #[cold] |x: u32| all.iter().position(#[cold] |m| m.sid.0 == x);
        let row = match focus {
            Focus::Row(at) => {
                let row = find(*at).unwrap_or(crew.aim.1).min(n);
                *at = all[row].sid.0;
                row
            }
            _ => find(view.sid.0).unwrap_or(0),
        };
        let aim = (all[row].sid.0, row, n, most);
        let moved = core::mem::replace(&mut crew.aim, aim) != aim;
        let aim = row.checked_sub(1).filter(#[cold] |_| moved);
        let (from, to, up) = if let Some(top) = from { window(n, most, top, None) } else { window(n, most, crew.top, aim) };
        crew.top = from;
        crew.rows.clear();
        for (i, m) in all.iter().enumerate() {
            if i == 0 || (from..to).contains(&(i - 1)) {
                crew.rows.push(Row::Talk(m.sid.0));
            }
            if i == 0 && up {
                crew.rows.push(Row::More(from as u16, false));
            }
        }
        if to < n {
            crew.rows.push(Row::More((n - to) as u16, true));
        }
        crew.low = if at == all[row].sid.0 { crew.rows.iter().rev().position(#[cold] |r| *r == Row::Talk(at)).map_or(0, |k| k + 1) } else { 0 };
        crew.rows.len() as u16 + 1
    }

    /// 画这几行。有用时在走的，一秒重画一次：对着头一个的整秒，各行都是一次走一格。
    #[cold]
    #[inline(never)]
    pub(super) fn draw_crew(&mut self) {
        let focus = self.focus;
        let lit = self.hand.as_ref().map_or(Spot::None, #[cold] |h| h.lit);
        let App { core, scr, line, view, geo: g, crew: Some(crew), foot_y, lp, .. } = self else { return };
        if crew.rows.is_empty() {
            return;
        }
        // 记号和状态行的字同一列，前面两格是焦点的 `❯`；右边也和状态行对齐。
        let left = g.text_x.saturating_sub(2) as usize;
        let wide = ((g.text_x + g.text_w) as usize).saturating_sub(left + 2);
        let all = core.crew(view.sid);
        // 名字、用量各占多宽照全部的子代理算，没有画出来的也算：滚的时候这两列不跳。名字让着用量，不把它挤出窗口。
        let (mut cells, mut names, mut rights) = (Vec::new(), 0, 0);
        for (i, m) in all.iter().enumerate() {
            let mark = if m.sid == view.sid { opt::ICON_CURRENT.char() } else { '○' };
            let (a, b) = (name(&all, i, mark, (wide as u32 / 12).clamp(1, 3)), spent(m));
            (names, rights) = (if i > 0 { text::width(&a).max(names) } else { 0 }, text::width(&b).max(rights));
            cells.push((a, b));
        }
        names = names.min(wide.saturating_sub(rights + 2).max(8));
        geo::clear(line);
        scr.line(*foot_y + 1, line);
        for (y, &row) in crew.rows.iter().enumerate() {
            let at = all.iter().position(#[cold] |m| row == Row::Talk(m.sid.0));
            let on = at.is_some() && focus == Focus::Row(all[at.unwrap_or(0)].sid.0);
            // 正在看的、在做事的、焦点在的正常亮度，鼠标在的亮一档，别的暗。
            let right = if on { theme::TEXT } else { Sty::of(if lit == Spot::Mate(y as u16) { Role::Hover } else { Role::Dim }) };
            let sty = if at.is_some_and(#[cold] |i| all[i].busy || all[i].sid == view.sid) { theme::TEXT } else { right };
            geo::clear(line);
            geo::pad(line, left, theme::TEXT);
            line.mark(if on { opt::ICON_PROMPT.char() } else { ' ' }, Sty::of(Role::Level).with(BOLD));
            if let Some(i) = at {
                let (a, b) = &cells[i];
                let used = line.cut(a, if i > 0 { names } else { wide }, sty);
                // 中间那一格两边各空两列；放不下的不写。
                let room = wide.saturating_sub(names + text::width(b) + 4);
                let gap = names.saturating_sub(used) + 2 * (room > 0) as usize;
                geo::pad(line, gap, sty);
                let did = if room > 0 { line.cut(&doing(core, &all[i]), room, sty) } else { 0 };
                geo::pad(line, wide.saturating_sub(used + gap + did + text::width(b)), sty);
                line.push(b, right);
            } else if let Row::More(n, down) = row {
                let mut said = String::new();
                (if down { tx::MATES_BELOW } else { tx::MATES_ABOVE }).num(n as u64, &mut said);
                line.cut(&said, wide, sty);
            }
            scr.line(*foot_y + 2 + y as u16, line);
        }
        let goes = all.iter().filter(#[cold] |m| m.busy || m.doing == Doing::Queued).find_map(#[cold] |m| m.ms);
        match goes {
            Some(ms) => lp.timer(1000 - ms % 1000, T_CREW),
            None => lp.timer_del(T_CREW),
        }
    }

    /// 过了一秒、哪一个换了一步：只重画这几行。
    #[cold]
    pub(super) fn count_on(&mut self) {
        if !self.dirty && self.child.is_none() && !self.geo.small() {
            // 一秒醒一次，循环等不到安静下来的那一刻：用不到的代码隔八秒放掉一次，同 [`App::tick`]。
            if (fmt::mono_ms() / 1000).is_multiple_of(8) {
                crate::base::split::rest();
            }
            self.draw_crew();
            self.scr.flush(self.cursor);
        }
    }

    /// 正文以外有转圈的：后台面板、会话列表里的，首页列着的会话。
    #[cold]
    pub(super) fn turning(&self) -> bool {
        self.panel.is_some() && self.core.standing(self.view.sid).0 > 0
            || self.menu.as_ref().is_some_and(#[cold] |m| m.spins(self.panel_at.h))
            || self.recents.as_ref().is_some_and(#[cold] |r| r.spins)
    }

    /// 屏幕上的一格在状态行下面：是这几行里的哪一行。
    #[cold]
    pub(super) fn mate(&self, (x, y): (u16, u16)) -> Spot {
        if self.recents.is_some() {
            return self.on_recents((x, y));
        }
        let g = &self.geo;
        let (row, rows) = (y.wrapping_sub(self.foot_y + 2), self.crew.as_ref().map_or(0, #[cold] |c| c.rows.len()));
        if (row as usize) < rows && x + 2 >= g.text_x && x < g.text_x + g.text_w { Spot::Mate(row) } else { Spot::None }
    }

    /// 后台面板没有开着的时候，焦点怎么走：输入框空着按 ↓，先到「N 个后台命令」，再到子代理的几行；↑ 往回。`Enter` 打开它、切换进去，焦点留着；
    /// 停止后台命令的按键停下选中的子代理。别的键回输入框，交回假的，由它接着办。
    #[cold]
    #[inline(never)]
    pub(super) fn walk(&mut self, key: Key, mods: u8) -> bool {
        if self.recents.is_some() && self.walk_recents(key, mods) {
            return true;
        }
        let was = core::mem::take(&mut self.focus);
        if !self.input.is_empty() {
            return false;
        }
        let jobs = self.core.standing(self.view.sid).0 > 0;
        // 做完了还留着的，只有焦点在它上面才算。
        let listed = self.crew.as_ref().is_some_and(#[cold] |c| !c.rows.is_empty());
        let all: Vec<u32> = self.core.crew(self.view.sid).iter().filter(#[cold] |m| listed && (!m.over || was == Focus::Row(m.sid.0))).map(#[cold] |m| m.sid.0).collect();
        let first = if all.len() > 1 { Focus::Row(all[0]) } else { was };
        // 上一次画完以后没了的，从它那一行算起，见 [`App::muster`]。
        let row = self.crew.as_ref().map_or(0, #[cold] |c| c.aim.1).min(all.len().saturating_sub(1));
        let here = |at| all.iter().position(|&x| x == at).unwrap_or(row);
        self.focus = match (was, key) {
            (Focus::Input, Key::Down) if mods == 0 => if jobs { Focus::Jobs } else { first },
            (Focus::Input, _) => return false,
            (_, Key::Esc | Key::Left) | (Focus::Jobs, Key::Up) => Focus::Input,
            (Focus::Jobs, Key::Down) if mods == 0 => first,
            // 关了面板以后还选中着。
            (Focus::Jobs, Key::Enter) if jobs => {
                self.panel = Some(Panel::of(self.view.sid));
                was
            }
            (Focus::Row(at), Key::Down) if mods == 0 => Focus::Row(all.get(here(at) + 1).copied().unwrap_or(at)),
            (Focus::Row(at), Key::Up) if mods == 0 => match here(at) {
                0 if jobs => Focus::Jobs,
                0 => Focus::Input,
                i => Focus::Row(all[i - 1]),
            },
            (Focus::Row(at), Key::Enter) => {
                self.visit(at);
                was
            }
            (Focus::Row(at), _) if matches!(keys::act(key, mods, keys::PANEL), Some(opt::JOB_STOP)) => {
                self.core.halt_mate(SessionId(at), &mut self.lp);
                was
            }
            _ => return false,
        };
        self.focus != Focus::Input || was != Focus::Input
    }

    /// 换过去看会话 `to`，它要是列着的一行；正在看、正要换过去的不用换。
    #[cold]
    #[inline(never)]
    pub(super) fn visit(&mut self, to: u32) {
        let (now, coming) = (self.view.sid, self.next.as_ref().map_or(self.view.sid, |n| n.sid));
        let all = self.listed_crew();
        if to == coming.0 || !all.contains(&to) {
            return;
        }
        if now.0 == all[0] && let Some(crew) = &mut self.crew {
            crew.back = self.view.place().map(|p| (now, p));
        }
        self.show(SessionId(to));
    }

    /// 回主会话；看着的就是它的交回假。
    #[cold]
    pub(super) fn homeward(&mut self) -> bool {
        let boss = self.core.boss(self.view.sid);
        let away = boss != self.view.sid;
        if away {
            self.visit(boss.0);
        }
        away
    }

    /// 刚换上一个会话：是从它换到子代理去的，回到离开时停着的地方。人在看才留着的几个，这时收走了。
    #[cold]
    pub(super) fn landed_on(&mut self, sid: SessionId) {
        self.forget();
        if let Some((_, at)) = self.crew.as_mut().and_then(|c| c.back.take_if(|b| b.0 == sid)) {
            self.view.park_at(&self.core, &self.geo, at);
        }
    }

    /// 滚这几行，`by` 行；鼠标不在上面的交回假。
    #[cold]
    pub(super) fn roll_crew(&mut self, by: isize) -> bool {
        let on = self.mate(self.at) != Spot::None;
        if let Some(c) = self.crew.as_mut().filter(#[cold] |_| on) {
            (c.top, c.low) = (c.top.saturating_add_signed(by), 0);
        }
        on
    }

    /// 点了第 `y` 行：换过去看它；「还有 % 个」的往那一头翻一页。
    #[cold]
    pub(super) fn tap_crew(&mut self, y: u16) {
        let Some(c) = &mut self.crew else { return };
        match c.rows.get(y as usize) {
            Some(&Row::Talk(to)) => self.visit(to),
            Some(&Row::More(_, down)) => {
                let page = c.rows.iter().skip(1).filter(#[cold] |r| matches!(r, Row::Talk(_))).count().max(1);
                (c.top, c.low) = (if down { c.top + page } else { c.top.saturating_sub(page) }, 0);
            }
            None => {}
        }
    }
}
