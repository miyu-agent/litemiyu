//! 会话列表：打开、跟着几个会话的动静变，勾选和删除。属于 head 层。
//!
//! 删除要按两次 `Ctrl+D`：头一次问，第二次以后安静够久（`tui.confirm_quiet_ms`）了才删。还没安静下来又来了的，是按着没有松手，不算确认：
//! 终端重复送来的键和一下一下按的，除了隔多久，看不出差别。

use crate::base::split::lean;
use super::handover::Asked;
use std::path::Path;
use std::sync::Arc;
use super::status::tilde;
use super::{App, Core, NOT_READ, SessionId, UNDONE, Key, Kind, Menu, ago, fmt, menu, opt, text, tx, words};
use crate::base::fmt::Arg::{N, S};
use crate::base::sys;
use crate::core::{Ask, Fits, Live, Meta, Uid};
use crate::head::tui::term::CTRL;

/// 过一会儿才办的一件事，同一时刻至多一件。
pub(super) enum Later {
    /// 这个会话的日志一时读不了，再试一次；后一格是试过这一次，还能试几次。
    Again(String, u32),
    /// 这个会话开在别的窗口里，请了那边放手。
    Asked(Asked),
}

/// 看得见的几个还没有读到，至多等这么多毫秒再画。
const BLANK_MS: u64 = 50;

/// `/sessions` 要打开的列表，正在读。
pub(super) struct Look {
    asked: Arc<crate::core::Asked>,
    /// 命令后面写的（见 [`Menu::meant`]），没有写的是空的。
    word: String,
    /// 读到的几个，列不出来的几个，见 [`lines`]。
    lines: String,
    bad: Vec<Uid>,
}

/// 读到的几个会话写成列表里的几行，接在 `out` 后面；没有标题又没有在运行的不列，记进 `bad`。工作目录和 `cwd` 不同的才写。
#[lean]
fn lines(metas: &[Meta], cwd: &Path, out: &mut String, bad: &mut Vec<Uid>) {
    let (now, around, mut buf) = (fmt::now_ms(), tilde(&cwd.to_string_lossy()), String::new());
    for m in metas {
        if m.title.is_empty() && m.live != Live::Busy {
            bad.extend(fmt::pack(&m.id));
            continue;
        }
        let label = if m.title.is_empty() { tx::UNTITLED.get() } else { text::one_line(&m.title, &mut buf) };
        fmt::put(out, &[&m.id, "\t", label, "\t"]);
        fmt::put(out, &[core::str::from_utf8(&menu::both(m.live, m.unseen)).unwrap_or_default()]);
        let dir = tilde(&m.cwd);
        if dir != around {
            brief(text::one_line(&dir, &mut buf), out);
        }
        out.push('\t');
        ago(now.saturating_sub(m.updated) / 1000, out);
        out.push_str("\t\n");
    }
}

/// 工作目录写短：长过 [`opt::CWD_WIDTH`] 列的只写最后两层（照旧版）。
#[lean]
fn brief(dir: &str, out: &mut String) {
    let cut = dir.trim_end_matches('/').rmatch_indices('/').nth(1).map_or(0, #[cold] |m| m.0);
    let long = cut > 0 && text::width(dir) > opt::CWD_WIDTH.get() as usize;
    fmt::put(out, &[if long { "…" } else { "" }, if long { &dir[cut..] } else { dir }]);
}

/// 这个窗口里开着的会话 `s` 怎么样了，见 [`menu::HERE`]；`mine` 是当前的那一个。
#[cold]
#[inline(never)]
pub(super) fn live(core: &Core, began: &[(SessionId, u64)], mine: SessionId, s: SessionId) -> u8 {
    match (s == mine, core.works(s)) {
        (true, on) => if on { menu::HERE_BUSY } else { menu::HERE },
        (_, true) => menu::BUSY,
        _ if began.iter().any(#[cold] |b| b.0 == s) => if core.ended_badly(s) { menu::FAILED } else { menu::UNSEEN },
        _ => menu::IDLE,
    }
}

impl App {
    /// `/sessions`：列出会话。后面写了 `word` 的，列好了直接切到它说的那一个。
    #[lean]
    pub(super) fn list(&mut self, word: &str) {
        let mut buf = String::new();
        let word = text::one_line(word, &mut buf);
        self.stay();
        let what = if word.is_empty() {
            Ask::Near(self.core.id(self.core.boss(self.view.sid)).into(), opt::SESSION_ROWS.get() as usize)
        } else {
            Ask::All(Fits(menu::wanted, word.into()))
        };
        self.core.listen_in(true, &mut self.lp);
        self.look = Some(Box::new(Look { asked: self.core.turn_to(what), word: word.into(), lines: String::new(), bad: Vec::new() }));
        self.wait();
    }

    /// 会话 `sid` 没有读成，或者 `/compact` 没有压成。选了它要换过去的，一时读不了的过一会儿再试。
    #[lean]
    pub(super) fn unopened(&mut self, sid: SessionId, why: &str) {
        let wanted = self.next.take_if(|n| n.sid == sid).is_some();
        self.core.hold(self.view.sid, self.view.sid, &mut self.lp);
        self.take_back(sid);
        if wanted && why == NOT_READ {
            self.again(self.core.id(sid).into());
        } else if sid == self.view.sid && why == UNDONE {
            // 起来时要接的就是它，没有别的会话可留：退出去说，见 [`super::run`]。
            (self.quit, self.unfit) = (true, true);
        } else {
            self.say(&words::told(why), false);
        }
    }

    /// 要打开的会话 `id` 读不了，日志本身没有坏（盘出错、网络上的目录断了一下）：过几秒自己再打开一次，试够了才算了。照旧版。
    #[lean]
    pub(super) fn again(&mut self, id: String) {
        let left = match self.later.take().map(#[cold] |l| *l) {
            Some(Later::Again(was, left)) if was == id => left,
            _ => opt::RETRIES.get(),
        };
        if left == 0 {
            return self.say(tx::READ_LATER.get(), false);
        }
        let secs = opt::RETRY_S.get() as u64;
        self.later = Some(Box::new(Later::Again(id, left - 1)));
        self.lp.timer(secs * 1000, super::T_AGAIN);
        self.say_num(tx::READ_AGAIN, secs, false);
    }

    /// 等着的那一个该再试了，或者有回音了（见 [`App::answered`]）。等的时候又选了别的会话、说了话的不试了，打着字、开着列表和面板的也不试：不能抢走
    /// 正在用的会话。起来时要接的那一个就在屏幕上，总是试。
    #[lean]
    pub(super) fn retry(&mut self) {
        let id = match self.later.as_deref() {
            Some(Later::Asked(_)) => return self.answered(),
            Some(Later::Again(id, _)) => id.clone(),
            _ => return,
        };
        if self.next.is_some() {
            self.later = None;
        } else if self.core.id(self.view.sid) == id || self.input.is_empty() && !self.boxed() {
            self.go(&id);
        } else {
            self.later = None;
            self.say(tx::READ_LATER.get(), false);
        }
    }

    /// 人留在了一个会话里（换过去了、说了话）：等着再试的、等着别的窗口放手的那一个不要了。
    #[cold]
    pub(super) fn stay(&mut self) {
        let gone = self.later.take();
        if let Some(Later::Asked(Asked { line: Some(line), .. })) = gone.as_deref() {
            self.lp.del(sys::raw(line));
        }
    }

    /// 等着别的窗口放手。
    #[cold]
    pub(super) fn asking(&self) -> bool {
        matches!(self.later.as_deref(), Some(Later::Asked(_)))
    }

    /// 会话列好了就打开列表：近的在前，选中当前的。等的时候又打了字、开了别的列表或者面板的，不打开：不能抢走正在按的键。
    /// 命令后面写了是哪一个的，正好对上一个就切过去，等的时候打了字也切；不然拿它搜索。
    #[lean]
    pub(super) fn open_sessions(&mut self) {
        let App { core, look: Some(l), cwd, .. } = self else { return };
        let Some(page) = core.page(&l.asked) else { return };
        lines(&page.metas, cwd, &mut l.lines, &mut l.bad);
        // 走到了起来时的代码：下一个空闲放掉。
        self.lp.timer(0, super::T_IDLE);
        // 照名字找的，全部过完了才知道是不是只有一个。
        if !l.word.is_empty() && !page.last {
            return;
        }
        let Some(l) = self.look.take() else { return };
        self.toast.take_if(#[cold] |t| t.text == tx::LISTING.get());
        (self.dirty, self.last_draw) = (true, 0); // 马上画，不等下一帧
        let free = self.input.is_empty() && !self.boxed();
        if l.word.is_empty() && !free {
            return;
        }
        // 看着子代理的时候，当前的是派出它的主会话（照旧版）：子代理不在列表里。
        let mut m = Menu::sessions(&page.ids, page.beyond, self.core.id(self.core.boss(self.view.sid)));
        m.learn(&l.lines, &l.bad, true, None);
        if m.is_empty() {
            return self.say(tx::NO_SESSIONS.get(), false);
        }
        if !l.word.is_empty() {
            if let Some(i) = m.meant(&l.word) {
                m.sel = i;
                return self.go(&m.pick());
            }
            m.sift(l.word);
        }
        if free {
            self.menu = Some(m);
            self.follow();
        }
    }

    /// 开着的列表要的几个读到了：放进去。等着它们的几个键这时办。
    #[lean]
    fn supplied(&mut self) {
        let App { core, menu: Some(m), cwd, .. } = self else { return };
        let (stale, asked) = (m.stale(), m.ask > 0);
        let Some(r) = &mut m.roll else { return };
        let near = r.near.as_ref().and_then(#[cold] |a| core.page(a));
        let pass = r.pass.as_ref().and_then(#[cold] |a| core.page(a));
        let (mut all, mut bad, mut ids) = (String::new(), Vec::new(), None);
        if near.is_none() && pass.is_none() {
            return;
        }
        if let (Some(p), Some(a)) = (&near, r.near.take_if(#[cold] |_| near.is_some())) {
            lines(&p.metas, cwd, &mut all, &mut bad);
            // 没有读到的：没有了，或者打不开。
            bad.extend(a.these().iter().filter(#[cold] |id| !p.metas.iter().any(#[cold] |m| fmt::pack(&m.id).as_ref() == Some(id))));
        }
        let found = pass.is_some();
        if let Some(p) = pass {
            lines(&p.metas, cwd, &mut all, &mut bad);
            ids = p.last.then_some(p.ids);
        }
        m.learn(&all, &bad, found, ids.as_deref());
        (self.dirty, self.last_draw) = (true, 0); // 人在等着看，不等下一帧
        self.lp.timer(0, super::T_IDLE);
        if m.roll.as_ref().is_some_and(#[cold] |r| r.wait) {
            self.doom();
        }
        let Some(m) = &mut self.menu else { return };
        if !m.waits() {
            self.toast.take_if(#[cold] |t| t.text == tx::LISTING.get());
        }
        if m.stale() {
            return;
        }
        for (key, mods) in m.roll.as_mut().map_or(Vec::new(), #[cold] |r| core::mem::take(&mut r.held)) {
            self.key(key, mods);
            // 问出来了，或者还数不出来：后面攒的都不算，人看见了要删几个再按。又要等着找的（`Ctrl+A`），后面的接着攒。
            if self.menu.as_ref().is_none_or(#[cold] |m| m.ask > 0 || m.roll.as_ref().is_some_and(#[cold] |r| r.wait)) {
                break;
            }
        }
        if let Some(m) = &mut self.menu {
            let new = stale || m.ask > 0 && !asked;
            m.roll.iter_mut().for_each(#[cold] |r| r.fresh |= new);
        }
    }

    /// 列表画在 `room` 行里（同 [`Menu::height`]）：看得见的、前后一屏的还没有读，要全部过一遍的，去读。同一样同时只读一段，读到了再看还缺哪几个。
    #[lean]
    pub(super) fn reach(&mut self, room: u16) {
        let App { core, menu: Some(m), .. } = self else { return };
        if m.roll.is_none() {
            return;
        }
        let (ids, words, slow) = (m.lacks(room), m.sought(), m.waits());
        let Some(r) = &mut m.roll else { return };
        if r.near.is_none() && !ids.is_empty() {
            r.asked = fmt::mono_ms();
            r.near = Some(core.turn_to(Ask::These(ids)));
        }
        if r.need && r.pass.is_none() {
            r.pass = Some(core.turn_to(Ask::All(Fits(menu::found, words.unwrap_or_default()))));
        }
        if slow {
            self.wait();
        }
    }

    /// 看得见的几个还没有读到：平常几毫秒就到，这一帧先不画，不然标题要闪一下。至多等 [`BLANK_MS`]，硬盘再慢就先画着编号。
    #[lean]
    pub(super) fn blank_yet(&mut self) -> bool {
        let room = self.input_y;
        self.reach(room);
        let Some(m) = self.menu.as_mut().filter(#[cold] |m| m.roll.is_some()) else { return false };
        // 等着找的、问着删不删的时候不等：打的字、问的话要马上看得到。
        let (gaps, now) = (m.gaps(room) && !m.waits() && m.ask == 0, fmt::mono_ms());
        let Some(r) = &mut m.roll else { return false };
        r.blank = if !gaps { 0 } else if r.blank == 0 { now } else { r.blank };
        let left = (r.blank + BLANK_MS).saturating_sub(now);
        if !gaps || left == 0 {
            return false;
        }
        self.dirty = true;
        self.lp.timer(left, super::T_FRAME);
        true
    }

    /// 开着的列表要读的都读到了，攒着的键也办了。
    #[cfg(test)]
    pub fn settle_list(&mut self) {
        let t0 = fmt::mono_ms();
        loop {
            self.reach(self.input_y);
            if self.menu.as_ref().is_none_or(|m| m.roll.as_ref().is_none_or(|r| r.near.is_none() && r.pass.is_none())) {
                return;
            }
            assert!(fmt::mono_ms() - t0 < 60_000, "读不完");
            self.follow();
            std::thread::yield_now();
        }
    }

    /// 别的窗口说它们那边的会话怎么样了：列着的只换记号、状态，先后、选中的、勾着的都不动。首页、侧边栏里没有列着的，重新列一遍；`/sessions` 里没有的
    /// 等下次打开。
    #[lean]
    pub(super) fn abreast(&mut self) {
        let news = core::mem::take(&mut self.core.news);
        for (id, live, unseen) in &news {
            if id.is_empty() {
                self.look_again();
                self.renew_recents();
                continue;
            }
            let is = menu::both(*live, *unseen);
            if let Some(m) = self.menu.as_mut().filter(#[cold] |m| m.kind == Kind::Sessions) {
                let new = m.mark(id, is);
                self.dirty |= new;
                // 做完了的，用量、最近一次动静也变了。
                if new && *live != Live::BusyElsewhere {
                    self.recheck();
                }
            }
            if let Some(r) = &mut self.recents {
                self.dirty |= r.hear(id, is[0]);
            }
            if let Some(s) = &mut self.side {
                let new = match s.seats.iter_mut().find(#[cold] |x| x.id == *id) {
                    Some(x) => core::mem::replace(&mut x.live, is[0]) != is[0],
                    // 没有列着、忙起来了的，重新列。
                    None => super::side::spins_at(is[0]),
                };
                s.stale |= new && *live == Live::BusyElsewhere;
                if new {
                    self.unfix(false);
                    self.dirty = true;
                }
            }
        }
    }

    /// 安静下来的时候一处都没有列着会话：不用再听别的窗口说。不当场就收：从首页进到会话里，侧边栏接着就列。
    #[lean]
    pub(super) fn unheed(&mut self) {
        if self.recents.is_none() && self.side.is_none() && self.look.is_none() && self.menu.is_none() {
            self.core.listen_in(false, &mut self.lp);
        }
    }

    /// 窗口重新得到了焦点：列着的再看一遍，中间没有听到的也对得上。
    #[lean]
    pub(super) fn look_again(&mut self) {
        self.recheck();
        if let Some(s) = &mut self.side {
            s.stale = true;
            self.unfix(false);
        }
    }

    /// `/sessions` 里有在别的窗口里做着的：隔一阵看一次是不是真的还在做。
    #[lean]
    pub(super) fn doubt(&mut self) {
        if self.menu.as_mut().is_some_and(#[cold] |m| m.doubts(opt::SIDEBAR_REFRESH_S.get() as u64 * 1000)) {
            self.recheck();
        }
    }

    /// `/sessions` 里看得见的几个再读一遍。
    #[lean]
    pub(super) fn recheck(&mut self) {
        if let Some(r) = self.menu.as_mut().and_then(#[cold] |m| m.roll.as_mut()) {
            (r.again, self.dirty) = (true, true);
        }
    }

    /// 会话列表开着：读到的放进去；这个窗口里开着的几个怎么样了，照现在的写。别的窗口里的照读到的那一刻（同旧版）。
    #[lean]
    pub(super) fn follow(&mut self) {
        self.supplied();
        let App { core, menu, began, view, dirty, .. } = self;
        let Some(m) = menu.as_mut().filter(#[cold] |m| m.kind == Kind::Sessions) else { return };
        let mine = core.boss(view.sid);
        core.each(&mut #[cold] |s, id| {
            *dirty |= m.mark(id, [live(core, began, mine, s), if core.standing(s).1.is_some() { menu::WAKES } else { b' ' }]);
        });
    }

    /// 会话列表里按了 `Ctrl+D`：问要不要删。还数不出是哪几个的，读到了再问。
    #[lean]
    fn doom(&mut self) {
        let Some(m) = &mut self.menu else { return };
        let sure = m.sure();
        if let Some(r) = &mut m.roll {
            r.wait = !sure;
        }
        if !sure {
            return self.wait();
        }
        let doomed = m.doomed();
        if doomed.iter().any(#[cold] |id| self.core.running(id)) {
            self.say(tx::TURN_RUNNING.get(), false);
        } else if !doomed.is_empty() {
            m.ask = 1;
        }
    }

    /// 会话列表开着时另外认的键。别的键照常办，只是不再问了。
    #[lean]
    pub(super) fn session_key(&mut self, key: Key, mods: u8) -> bool {
        let switching = self.switching();
        let Some(m) = self.menu.as_mut().filter(|m| m.kind == Kind::Sessions) else { return false };
        let (stale, opens, acts) = (m.stale(), m.opens(key, mods), m.acts(key, mods));
        let sure = m.ask > 0 && (key, mods) == (Key::Char('d'), CTRL);
        if let Some(r) = &mut m.roll {
            if stale && acts {
                r.held.push((key, mods));
            }
            if stale && (acts || opens) || r.fresh && (opens || sure) {
                return true;
            }
            r.wait = false;
            r.seen |= acts; // 自己选过了：还没有画出来的，后到的也不换
        }
        let asked = core::mem::take(&mut m.ask);
        match (key, mods) {
            (Key::Char('d'), CTRL) if asked > 0 => {
                m.ask = (asked + 1).min(3);
                self.lp.timer(opt::CONFIRM_MS.get() as u64, super::T_ERASE);
            }
            (Key::Char('d'), CTRL) if switching => self.say(tx::SWITCHING.get(), false),
            (Key::Char('d'), CTRL) => self.doom(),
            (Key::Char(' '), 0) if m.ticks() => m.tick(),
            (Key::Char('a'), CTRL) => m.tick_all(),
            _ => return false,
        }
        true
    }

    /// 按 Enter 补全成了 `/delete`，或者补全以后又按了一次。按着不放的话 Enter 会一直来，头一次隔得还特别久，所以两头都要安静：离上一次够久的才算，
    /// 算了以后再安静够久才删（见 [`App::erase`]）。自己打全的不走这里，当场就删。
    #[lean]
    pub(super) fn brink(&mut self) {
        self.brink = if self.brink == 0 { 1 } else if self.lp.armed(super::T_ERASE) { 3 } else { 2 };
        self.lp.timer(opt::CONFIRM_MS.get() as u64, super::T_ERASE);
        self.refresh_menu();
        self.dirty = true;
    }

    /// 最后一次 `Ctrl+D` 以后安静够久了：确认了的删掉，按着没有松手的回到问的时候。补全出来的 `/delete` 也这样。
    #[lean]
    pub(super) fn erase(&mut self) {
        // 收到了一个 Esc，还没认出来是不是一串的开头：先等它，它可能是取消。
        if self.lp.armed(super::T_ESC) {
            self.lp.timer(opt::ESC_WAIT_MS.get() as u64, super::T_ERASE);
        }
        if self.brink > 0 && !self.lp.armed(super::T_ERASE) {
            if self.brink != 2 {
                self.brink = 1;
                return;
            }
            (self.brink, self.menu) = (0, None);
            return self.submit(false);
        }
        // 同一批里先办的键可能刚把它改到以后：循环里又有这个定时器了，取出来的这一次就不算。
        let Some(m) = self.menu.as_mut().filter(|m| m.ask > 1 && !self.lp.armed(super::T_ERASE)) else { return };
        self.dirty = true;
        let sure = m.ask == 2;
        m.ask = !sure as u8;
        if !sure {
            return;
        }
        let (mut ids, here, mut mine) = (Vec::<String>::new(), self.view.sid, false);
        for id in m.doomed() {
            // 它派的子代理还在做的不会删，也就不离开。
            mine |= self.core.under(self.core.id(here), &id) && !self.core.running(&id);
            ids.push(id);
        }
        let mine = mine && !self.core.busy(here);
        // 删的会话派的子代理一起没了，也切不过去。
        let gone = #[cold] |at: &str| ids.iter().any(#[cold] |id| self.core.under(at, id));
        let next = if mine { m.after(&gone) } else { None };
        // 删完再看就晚了：翻远了的字放掉了，要换过去的列表也关上了。
        let title = if let [id] = &ids[..] { m.titled(id).to_owned() } else { String::new() };
        // 删当前的：切到剩下的里最近用过的一个，列表关上；都在别的窗口开着的，留在新会话里。列表打开以后那一个才删了、才在别的窗口打开的，切不过去：
        // 不离开当前的，一个也不删（同旧版）。
        if let Some(next) = &next
            && let Err(e) = self.core.load_session(next, &mut self.lp)
        {
            return self.say(&words::told(e), false);
        }
        if self.bury(&ids, mine)
            && let Some(next) = next
        {
            (self.menu, self.gone) = (None, title);
            self.go(&next);
        } else if let Some(r) = self.menu.as_mut().and_then(#[cold] |m| m.roll.as_mut()) {
            // 人先关了列表的只说个数。
            r.gone = title;
        }
    }

    /// `/delete`：删掉当前的会话，连停后台命令，换到新会话。不问（照旧版）；有回合在跑的不删，还没有说过话的没有可删的。看着子代理的时候
    /// 什么都不删：别的命令都作用在它身上，人会以为删的是它。
    #[lean]
    pub(super) fn delete(&mut self) {
        let here = self.view.sid;
        if self.core.led(here) {
            return self.say(tx::DELETE_LED.get(), false);
        }
        let (id, title) = (self.core.id(here).to_string(), self.core.title(here).to_string());
        if self.core.running(&id) {
            return self.say(tx::DELETE_RUNNING.get(), false);
        }
        if self.core.log(here).entries().is_empty() {
            return self.say(tx::NOTHING_TO_DELETE.get(), false);
        }
        if self.bury(&[id], true) {
            self.gone = title;
        }
    }

    /// 把编号是 `ids` 的几个交给核心删；屏幕上的也在里面（`mine`），先换到新会话：再要换到的那一个可能要读一会儿，也可能打不开。交回换了没有。
    #[lean]
    fn bury(&mut self, ids: &[String], mine: bool) -> bool {
        let here = self.view.sid;
        if mine {
            self.anew("");
            // 新会话开不了的，原来的还在屏幕上，不能删。
            if self.view.sid == here {
                return false;
            }
        }
        // 记着的里面有做完放开了的子代理，它的编号已经没有了：从开着的里面找。
        self.core.each(&mut #[cold] |s, id| if ids.iter().any(#[cold] |x| x == id) { self.began.retain(#[cold] |b| b.0 != s) });
        for id in ids {
            self.core.erase(id, &mut self.lp);
        }
        // 放开会话走到起来时的代码，同 [`App::command`]。
        self.lp.timer(0, super::T_IDLE);
        mine
    }

    /// 要删的几个都有结果了，见 [`Core::erased`](super::Core::erased)：删掉的从列表里去掉，没删成的留着。
    #[lean]
    pub(super) fn erased(&mut self) {
        let all = self.core.erased();
        if all.is_empty() {
            return;
        }
        let (mut done, mut bad, mut left, mut out) = (0, 0, "", String::new());
        let mut why = None;
        // 侧边栏里的当场去掉，再重新列。
        self.unfix(false);
        self.side.iter_mut().for_each(#[cold] |s| s.gone(&all));
        self.renew_recents();
        for (id, r) in &all {
            match r {
                Ok(more) => {
                    done += 1;
                    left = if *more { id } else { left };
                }
                Err(e) => {
                    bad += 1;
                    why = why.or(Some(e));
                }
            }
        }
        let mut title = core::mem::take(&mut self.gone);
        if let Some(m) = self.menu.as_mut().filter(|m| m.kind == Kind::Sessions) {
            let gone: Vec<_> = all.iter().filter(#[cold] |x| x.1.is_ok()).map(#[cold] |x| menu::uid(&x.0)).collect();
            title = m.roll.as_mut().map_or(String::new(), #[cold] |r| core::mem::take(&mut r.gone));
            m.without(&gone);
        }
        let why = why.map(#[cold] |w| if w.is_empty() { tx::TURN_RUNNING.get().into() } else { words::os(&words::told(w)).to_owned() }).unwrap_or_default();
        match (done, bad) {
            (0, _) => tx::NOT_DELETED.put(&[S(&why)], &mut out),
            (_, 1..) => tx::PART_DELETED.put(&[N(done), N(bad), S(&why)], &mut out),
            _ if !left.is_empty() => tx::FILES_LEFT.put(&[S(left)], &mut out),
            (1, _) if !title.is_empty() => tx::DELETED.put(&[S(&title)], &mut out),
            _ => tx::DELETED_MANY.num(done, &mut out),
        }
        self.say(&out, false);
    }
}
