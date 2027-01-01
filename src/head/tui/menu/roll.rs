//! 会话列表背后的全部会话：一个只留编号，读过的才有字。看到哪里读到哪里，搜索的时候全部过一遍，只留对得上的。这里只记账，去读的是
//! `App::reach`。属于 head 层。
//!
//! 勾选、选中、读到的字都照编号认，不照第几行：先后改了、旧的一段后到，也落不到别的会话上。

use super::{ALIAS, BUSY_ELSEWHERE, CLOSED, ID_LEAST, KEY, Kind, LABEL, Live, Menu, THERE, bare, distance, keys, letters, nth, opt, same, short};
use crate::base::fmt;
use crate::base::split::lean;
use crate::core::{Asked, Meta, Uid};
use crate::head::tui::term::{CTRL, Key};
use crate::head::tui::{text, tx};
use std::sync::Arc;

/// 一个会话：编号，它的那一行在 [`Menu::all`] 里从哪起，勾没勾（最高的一位）。
#[derive(Clone, Copy)]
struct One {
    id: Uid,
    at: u32,
}

const TICK: u32 = 1 << 31;
/// 还没有读。
const UNREAD: u32 = TICK - 1;

#[derive(Default)]
pub struct Roll {
    /// 近的在前。
    ids: Vec<One>,
    /// 还有几个不知道编号。
    beyond: usize,
    /// 搜索以前选中的是谁：不搜了回到它。
    pub back: Option<Uid>,
    /// 留着的字是照哪几个词找来的；接着往长里打，还在它们里面筛。
    want: Option<String>,
    /// 照它找的，头一批到了。到以前画着的还是原来的几行。
    landed: bool,
    /// 要全部过一遍：在找、记着的不全、勾了还没有读过的。
    pub need: bool,
    /// 全选了：不知道编号的那几个，知道了也要勾上。
    owes: bool,
    /// 搜索里按了 `Ctrl+A`，还没有找完：找完再勾。
    late_all: bool,
    /// 按了 `Ctrl+D`，还数不出删的是哪几个：数得出来再问。
    pub wait: bool,
    /// 这几行画出来过：以后到的不换选中的。
    pub seen: bool,
    /// 等来的几行、等来的那一问，人还没有看见：这时按的切过去、确认删除都不算。
    pub fresh: bool,
    /// 几时打开的：以后才建的会话，全选不算它。
    since: u64,
    /// 看得见的里从什么时候起有没读到的，没有的是 0。
    pub blank: u64,
    /// 正在读的一段，正在全部过的一遍。
    pub near: Option<Arc<Asked>>,
    /// 看得见的几个读过了也再读一遍：窗口重新得到了焦点，隔一阵看别的窗口里的做完了没有。
    pub again: bool,
    /// 上一次去读是什么时候。
    pub asked: u64,
    pub pass: Option<Arc<Asked>>,
    /// 正在删的那一个的标题，删完了说的时候用；一起删几个的是空的。
    pub gone: String,
    /// 画着的还是原来的几行时按的键，见 [`Menu::stale`]。
    pub held: Vec<(Key, u8)>,
}

/// 测试里的编号有写得短的。
#[cold]
pub fn uid(id: &str) -> Uid {
    fmt::pack(id).unwrap_or_else(#[cold] || {
        let mut out = [0; 16];
        out.iter_mut().zip(id.bytes()).for_each(#[cold] |(o, b)| *o = b);
        out
    })
}

/// `id` 在 `ids` 的第几个，先看 `hint` 和它后面的：两份的先后多半一样。
#[lean]
fn seek(ids: &[One], id: &Uid, hint: usize) -> Option<usize> {
    let hint = hint.min(ids.len());
    let hit = #[cold] |o: &One| o.id == *id;
    ids[hint..].iter().position(hit).map(#[cold] |i| hint + i).or_else(#[cold] || ids[..hint].iter().position(hit))
}

/// 会话 `id` 的标题、编号里有没有 `words` 的每一个词，同 [`Menu::filter`]。编号不管词多短都比：词打长了也还在里面。
#[lean]
fn fits(id: &str, title: &str, words: &str) -> bool {
    let mut buf = String::new();
    let title = text::one_line(title, &mut buf);
    words.split_ascii_whitespace().all(#[cold] |w| distance(title, w, &mut 0) < i32::MAX || fmt::find(short(id).as_bytes(), w.as_bytes()).is_some())
}

/// `/sessions` 后面写的 `word`（只有 [`letters`] 留下的字）说的是不是这个会话，见 [`Menu::meant`]。
#[lean]
fn says(id: &str, title: &str, word: &str) -> bool {
    let head = #[cold] |id: &str| word.len() >= ID_LEAST && letters(id).get(..word.len()).is_some_and(#[cold] |head| same(head, word));
    same(&letters(title), word) || head(short(id)) || head(id)
}

/// 命令后面写着 `word` 的，要看哪几个：说的是它的，和照着搜得到的。
#[lean]
pub fn wanted(m: &Meta, word: &str) -> bool {
    fits(&m.id, &m.title, &bare(word)) || says(&m.id, &m.title, &letters(word))
}

/// 照 `words` 搜得到的；一个词都没有的不是在搜，都不要。
#[lean]
pub fn found(m: &Meta, words: &str) -> bool {
    !words.is_empty() && fits(&m.id, &m.title, words)
}

impl Roll {
    /// 第 `i` 个的那一行；没有读的是空的。
    #[lean]
    pub fn text<'a>(&self, i: usize, all: &'a str) -> &'a str {
        match self.ids.get(i).map(#[cold] |o| o.at & UNREAD) {
            Some(at) if at != UNREAD => all[at as usize..].lines().next().unwrap_or(""),
            _ => "",
        }
    }

    #[cold]
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// 都读过了：不用再过一遍。
    #[cold]
    fn full(&self) -> bool {
        self.beyond == 0 && self.ids.iter().all(#[cold] |o| o.at & UNREAD != UNREAD)
    }

    /// 全选的时候才知道有的 `id` 勾不勾。
    #[cold]
    fn owed(&self, id: Uid) -> One {
        let born = id[..6].iter().fold(0, #[cold] |n, b| n << 8 | *b as u64);
        One { id, at: UNREAD | if self.owes && born <= self.since { TICK } else { 0 } }
    }
}

impl Menu {
    /// 会话的列表：`ids` 近的在前，还有 `beyond` 个不知道编号。选中的是 `at`，没有它的是头一个。
    #[lean]
    pub fn sessions(ids: &[Uid], beyond: usize, at: &str) -> Menu {
        let mut m = Menu::new(Kind::Sessions, String::new(), tx::NO_SUCH_SESSION);
        let ids: Vec<One> = ids.iter().map(#[cold] |&id| One { id, at: UNREAD }).collect();
        m.sel = seek(&ids, &uid(at), 0).unwrap_or(0);
        m.rows = (0..ids.len() as u32).collect();
        m.roll = Some(Box::new(Roll { ids, beyond, since: fmt::now_ms(), asked: fmt::mono_ms(), ..Roll::default() }));
        m
    }

    /// 一行一个会话的几行字，编号就是这几个。
    #[cfg(test)]
    pub fn of_lines(&mut self, all: &str) {
        let ids = all.lines().map(|l| One { id: uid(nth(l, '\t', KEY)), at: UNREAD }).collect();
        self.roll = Some(Box::new(Roll { ids, ..Roll::default() }));
        all.split_inclusive('\n').enumerate().for_each(|(i, l)| _ = self.put(l, i));
    }

    /// 露出来的第 `i` 条在全部会话里是第几个。
    #[cold]
    fn whose(&self, i: usize) -> Option<(usize, &Roll)> {
        Some((*self.rows.get(i)? as usize, self.roll.as_deref()?))
    }

    /// 露出来的第 `i` 条的编号，没有读到的也有。
    #[cold]
    pub(super) fn id(&self, i: usize) -> Option<Uid> {
        self.whose(i).and_then(#[cold] |(k, r)| r.ids.get(k)).map(#[cold] |o| o.id)
    }

    /// 选中的那一条的键，同 [`Menu::key`]；还没有读到的会话也有。
    #[lean]
    pub fn pick(&self) -> String {
        self.name(self.sel)
    }

    #[lean]
    pub(super) fn name(&self, i: usize) -> String {
        match self.id(i) {
            Some(id) if self.cell(i, KEY).is_empty() => fmt::unpack(&id),
            _ => self.cell(i, KEY).into(),
        }
    }

    #[cfg(test)]
    pub fn pick_at(&self, i: usize) -> String {
        self.name(i)
    }

    /// 全选以后，还有不知道编号的要勾。
    #[cfg(test)]
    pub fn owing(&self) -> bool {
        self.roll.as_ref().is_some_and(|r| r.owes)
    }

    /// 勾着的全部，筛掉了的也算。
    #[cfg(test)]
    pub fn all_ticked(&self) -> Vec<String> {
        self.roll.as_ref().map_or(Vec::new(), |r| r.ids.iter().filter(|o| o.at & TICK > 0).map(|o| fmt::unpack(&o.id)).collect())
    }

    /// 留着几行字。
    /// 全部的第 `i` 个的两个字，见 [`HERE`](super::HERE)；没有读着的是空的。
    #[cfg(test)]
    pub fn mark_at(&self, i: usize) -> Vec<u8> {
        self.roll.as_ref().map_or(Vec::new(), |r| nth(r.text(i, &self.all), '\t', ALIAS).into())
    }

    /// 留着的字一共多长。
    #[cfg(test)]
    pub fn kept(&self) -> usize {
        self.all.len()
    }

    #[cfg(test)]
    pub fn held(&self) -> usize {
        self.all.lines().count()
    }

    #[cfg(test)]
    pub fn label_at(&self, i: usize) -> &str {
        self.cell(i, LABEL)
    }

    /// 第 `i` 条读到了没有。
    #[cold]
    fn read(&self, i: usize) -> bool {
        !self.row(i).is_empty()
    }

    /// 第 `i` 条勾着。
    #[cold]
    pub(super) fn picked(&self, i: usize) -> bool {
        self.whose(i).is_some_and(#[cold] |(k, r)| r.ids[k].at & TICK > 0)
    }

    /// 正在找，画着的还是原来的几行：选择、勾选、删除的键攒着，头一批到了照先后办，问了删不删就停下；切过去的不攒，人看见了再按。
    #[cold]
    pub fn stale(&self) -> bool {
        self.roll.as_ref().is_some_and(#[cold] |r| r.want.is_some() && !r.landed || r.late_all)
    }

    /// 这个键是切到选中的那一个。Vim 正在打字的时候 `Enter` 只收起搜索，不是。
    #[lean]
    pub fn opens(&self, key: Key, mods: u8) -> bool {
        let moves = matches!(keys::act(key, mods, self.group()), Some(opt::LIST_UP | opt::LIST_DOWN));
        mods == 0 && !moves && (key == Key::Tab || key == Key::Enter && !(keys::vim() && self.typing))
    }

    /// 这个键要看画着的是哪几行：选择、勾选、删除。打字、关掉列表的不是。
    #[lean]
    pub fn acts(&self, key: Key, mods: u8) -> bool {
        match keys::act(key, mods, self.group()) {
            Some(opt::LIST_UP | opt::LIST_DOWN) => true,
            _ => match key {
                Key::Up | Key::Down | Key::PgUp | Key::PgDn => true,
                Key::Char('d' | 'a') => mods == CTRL,
                Key::Char(' ') => mods == 0 && self.ticks(),
                _ => false,
            },
        }
    }

    /// 人在等硬盘。
    #[cold]
    pub fn waits(&self) -> bool {
        self.stale() || self.roll.as_ref().is_some_and(#[cold] |r| r.wait)
    }

    /// 还在找，一条都没有的时候先不说没有。
    #[cold]
    pub fn finding(&self) -> bool {
        self.roll.as_ref().is_some_and(#[cold] |r| r.want.is_some() && r.need)
    }

    /// 不知道编号的还有几个；画着搜到的，不算。
    #[cold]
    pub(super) fn beyond(&self) -> usize {
        self.roll.as_ref().filter(#[cold] |r| r.want.is_none() || !r.landed).map_or(0, #[cold] |r| r.beyond)
    }

    /// 过一遍的时候照什么找；不是在找的是 `None`。
    #[cold]
    pub fn sought(&self) -> Option<String> {
        self.roll.as_ref()?.want.clone()
    }

    /// 搜索的字变了，或者重新开始、不搜了。交回要不要照留着的字筛：不搜了的全部列出来，要去读的等读到。
    #[lean]
    pub(super) fn turn(&mut self) -> bool {
        let (bare, now, typing) = (self.bare(), self.id(self.sel), self.typing && keys::vim());
        let Some(r) = self.roll.as_deref_mut() else { return true };
        (r.seen, r.late_all, r.wait, r.fresh) = (false, false, false, false);
        r.held.clear();
        if bare.trim_ascii().is_empty() {
            // 字删光了还在搜索的，以后不搜了也回到它。
            let back = if typing { r.back } else { r.back.take() }.or(now);
            (r.want, r.need, r.pass) = (None, r.owes, None);
            self.rows = (0..r.ids.len() as u32).collect();
            self.sel = back.and_then(#[cold] |id| seek(&r.ids, &id, 0)).unwrap_or(0);
            self.measure();
            return false;
        }
        r.back = r.back.or(now);
        if r.full() {
            (r.want, r.landed, r.need, r.pass) = (Some(bare), true, false, None);
        } else if !r.want.as_deref().is_some_and(#[cold] |w| bare.starts_with(w)) {
            (r.want, r.landed, r.need, r.pass) = (Some(bare), false, true, None);
        }
        r.landed
    }

    /// 记下 `line` 这一行（末尾带着换行），原来有的换掉；没有见过的会话排在末尾。`hint` 见 [`seek`]，交回它是第几个。
    #[lean]
    fn put(&mut self, line: &str, hint: usize) -> usize {
        let Some(r) = self.roll.as_deref_mut() else { return 0 };
        let id = uid(nth(line, '\t', KEY));
        let i = seek(&r.ids, &id, hint).unwrap_or_else(#[cold] || {
            let one = r.owed(id);
            r.ids.push(one);
            r.ids.len() - 1
        });
        // 读过了又读一遍的换在原来的地方：列表开多久，留着的字都不会越来越多。
        let (at, old) = ((r.ids[i].at & UNREAD) as usize, r.text(i, &self.all).len() + 1);
        if old > 1 {
            self.all.replace_range(at..at + old, line);
            r.ids.iter_mut().filter(#[cold] |o| o.at & UNREAD != UNREAD && (o.at & UNREAD) as usize > at).for_each(#[cold] |o| o.at = o.at + line.len() as u32 - old as u32);
            return i;
        }
        r.ids[i].at = r.ids[i].at & TICK | self.all.len() as u32;
        self.all.push_str(line);
        i
    }

    /// 读到了 `lines` 这几个；`bad` 是列不出来的几个：没有了、没有标题。`found` 是过一遍的时候交来的，`ids` 是全部过完了，近的在前的编号。
    #[lean]
    pub fn learn(&mut self, lines: &str, bad: &[Uid], found: bool, ids: Option<&[Uid]>) {
        let (was, pin, id) = (self.sel, self.pin, self.id(self.sel));
        let known = self.roll.as_ref().map_or(0, #[cold] |r| r.ids.len());
        let mut hint = 0;
        for l in lines.split_inclusive('\n') {
            hint = self.put(l, hint) + 1;
        }
        // 开始找以前要的几个这时才到：不是搜到的，画着的几行照旧；列不出来的，过一遍的时候自然没有它们。
        if !found && self.stale() {
            return;
        }
        let Some(r) = self.roll.as_deref_mut() else { return };
        if let Some(ids) = ids {
            let (old, mut hint) = (core::mem::take(&mut r.ids), 0);
            r.ids = Vec::with_capacity(ids.len());
            for &id in ids {
                let one = match seek(&old, &id, hint) {
                    Some(k) => {
                        hint = k + 1;
                        old[k]
                    }
                    None => r.owed(id),
                };
                r.ids.push(one);
            }
            (r.beyond, r.need, r.owes, r.pass) = (0, false, false, None);
        } else {
            // 找着的时候才知道的几个，原来算在里面。
            r.beyond = r.beyond.saturating_sub(r.ids.len() - known);
        }
        if !bad.is_empty() {
            r.ids.retain(#[cold] |o| !bad.contains(&o.id));
        }
        let (total, ticked) = (r.ids.len() as u32, r.ids.iter().filter(#[cold] |o| o.at & TICK > 0).count() as u32);
        // 问着的那几个变了，不能接着算到别的头上。
        let same = ticked == self.ticked;
        self.ticked = ticked;
        let (find, keep) = (r.want.is_some(), r.want.is_none() || r.seen);
        if find {
            r.landed = true;
            self.score();
        } else {
            self.rows = (0..total).collect();
            self.measure();
        }
        let at = id.filter(#[cold] |_| keep).and_then(#[cold] |id| (0..self.rows.len()).find(#[cold] |&i| self.id(i) == Some(id)));
        if at.is_none() || !same {
            self.ask = 0;
        }
        self.sel = at.unwrap_or(if keep { was } else { 0 }).min(self.rows.len().saturating_sub(1));
        self.pin = None;
        self.repin(was, pin.filter(#[cold] |_| keep));
        if total == 0 {
            self.none = tx::NO_SESSIONS;
        }
        if ids.is_some() && self.roll.as_mut().is_some_and(#[cold] |r| core::mem::take(&mut r.late_all)) {
            self.tick_all();
        }
    }

    /// 要去读哪几个：看得见的和前后一屏，正要问删不删时说不清的。`room` 同 [`Menu::height`]。翻远了的字放掉，翻到了末尾还有别的，
    /// 要全部过一遍。
    #[lean]
    pub fn lacks(&mut self, room: u16) -> Vec<Uid> {
        let n = self.inside(self.height(room)).max(1);
        let (top, all) = (self.top(n), self.rows.len());
        let (from, upto) = (top.saturating_sub(n), (top + 2 * n).min(all));
        let mut out = if self.roll.as_ref().is_some_and(#[cold] |r| r.wait && !r.need) { self.vague(n) } else { Vec::new() };
        let Some(r) = self.roll.as_deref_mut() else { return out };
        if r.again && r.near.is_none() && !r.wait && (r.want.is_none() || r.landed) {
            r.again = false;
            return (top..(top + n).min(all)).filter_map(#[cold] |i| self.id(i)).collect();
        }
        if r.want.is_some() || r.wait {
            return out;
        }
        r.need |= upto == all && r.beyond > 0;
        let has = r.ids.iter().filter(#[cold] |o| o.at & UNREAD != UNREAD).count();
        // 正问着的，问的那一句、删完换到哪一个都照着留着的字。
        if has > 5 * n && self.ask == 0 {
            self.trim(from, upto);
        }
        // 前后还够半屏的先不读：不一行一行地去读。
        if (top.saturating_sub(n / 2)..(top + n + n / 2 + 1).min(all)).any(#[cold] |i| !self.read(i)) {
            out.extend((from..upto).filter(#[cold] |&i| !self.read(i)).filter_map(#[cold] |i| self.id(i)));
        }
        out
    }

    /// 只留从第 `from` 条到第 `upto` 条的字，和选中的那一条的。最前面的一屏也留着：一开始搜索就回到那里，搜的时候画着的是它。
    #[lean]
    fn trim(&mut self, from: usize, upto: usize) {
        let Some(r) = self.roll.as_deref_mut() else { return };
        let mut all = String::new();
        for i in 0..r.ids.len() {
            let line = if (from..upto).contains(&i) || i == self.sel || i < (upto - from) / 2 { r.text(i, &self.all) } else { "" };
            let at = if line.is_empty() { UNREAD } else { all.len() as u32 };
            r.ids[i].at = r.ids[i].at & TICK | at;
            if !line.is_empty() {
                fmt::put(&mut all, &[line, "\n"]);
            }
        }
        self.all = all;
    }

    /// 问删不删以前还要读哪几个：只删一个的要它的标题；删了眼前的会话要换到剩下的头一个，它在不在别的窗口里开着。一次至多 `n` 个，都清楚的没有。
    #[lean]
    pub fn vague(&self, n: usize) -> Vec<Uid> {
        let mut out = Vec::new();
        let gone = self.marked();
        if let [i] = gone[..]
            && !self.read(i)
        {
            out.extend(self.id(i));
        }
        let Some(r) = &self.roll else { return out };
        let doomed: Vec<u32> = gone.iter().map(#[cold] |&i| self.rows[i]).collect();
        let mut k = 0;
        for i in 0..r.ids.len() {
            // 没有在搜索的，两份的先后一样。
            if doomed.get(k) == Some(&(i as u32)) {
                k += 1;
            } else if !(self.finds_now() && doomed.contains(&(i as u32))) {
                let line = r.text(i, &self.all);
                if line.is_empty() {
                    out.push(r.ids[i].id);
                } else if !away(line) {
                    break;
                }
                if out.len() >= n {
                    break;
                }
            }
        }
        out
    }

    #[cold]
    fn finds_now(&self) -> bool {
        self.roll.as_ref().is_some_and(#[cold] |r| r.want.is_some())
    }

    /// 数得出要删的是哪几个了：勾着的都读过，要找的都找完了。
    #[cold]
    pub fn sure(&self) -> bool {
        self.vague(1).is_empty() && self.roll.as_ref().is_none_or(#[cold] |r| self.ticked == 0 || !r.need)
    }

    /// 看得见的几条里有没读到的。`room` 同 [`Menu::height`]。
    #[cold]
    pub fn gaps(&self, room: u16) -> bool {
        let n = self.inside(self.height(room));
        let top = self.top(n);
        self.roll.is_some() && (top..(top + n).min(self.rows.len())).any(#[cold] |i| !self.read(i))
    }

    /// 勾上选中的那一条；勾着的不勾了。还没有读到的不知道是谁，不勾。
    #[lean]
    pub fn tick(&mut self) {
        let on = self.picked(self.sel);
        if !on && !self.read(self.sel) {
            return;
        }
        if let (Some(&i), Some(r)) = (self.rows.get(self.sel), &mut self.roll) {
            r.ids[i as usize].at ^= TICK;
            self.ticked = if on { self.ticked - 1 } else { self.ticked + 1 };
        }
    }

    /// 露出来的几条都勾上；都勾着的，都不勾了。筛掉了的照旧。还没有读过的也勾，另外全部过一遍：列不出来的去掉，不知道编号的补上；还没有找完的，
    /// 找完再勾。
    #[lean]
    pub fn tick_all(&mut self) {
        let on = (0..self.rows.len()).all(#[cold] |i| self.picked(i));
        let Some(r) = &mut self.roll else { return };
        if r.want.is_some() && r.need {
            return r.late_all = true;
        }
        for &i in &self.rows {
            r.ids[i as usize].at = r.ids[i as usize].at & !TICK | if on { 0 } else { TICK };
        }
        if r.want.is_none() {
            r.owes = !on && !r.full();
            r.need |= r.owes;
        }
        self.ticked = r.ids.iter().filter(#[cold] |o| o.at & TICK > 0).count() as u32;
    }

    /// 要删的是露出来的第几条：搜到的里勾着的；筛掉了的不算，人看不见（同旧版）。哪里都没有勾的，是选中的那一条；勾着的都筛掉了，就一条都没有。
    #[lean]
    pub(super) fn marked(&self) -> Vec<usize> {
        (0..self.rows.len()).filter(#[cold] |&i| if self.ticked > 0 { self.picked(i) } else { i == self.sel }).collect()
    }

    /// 要删的几个会话的编号。
    #[lean]
    pub fn doomed(&self) -> Vec<String> {
        self.marked().into_iter().map(#[cold] |i| self.name(i)).collect()
    }

    /// 会话 `id` 的标题；没有读着的是空的。
    #[lean]
    pub fn titled(&self, id: &str) -> &str {
        let Some(r) = &self.roll else { return "" };
        seek(&r.ids, &uid(id), 0).map_or("", #[cold] |i| nth(r.text(i, &self.all), '\t', LABEL))
    }

    /// 会话 `id` 怎么样了，换成 `live` 这两个字；交回和原来一不一样。没有读着它的不管。
    #[lean]
    pub fn mark(&mut self, id: &str, live: [u8; 2]) -> bool {
        let Some(r) = &self.roll else { return false };
        let Some(i) = seek(&r.ids, &uid(id), 0) else { return false };
        let line = r.text(i, &self.all);
        if line.is_empty() {
            return false;
        }
        let at = (r.ids[i].at & UNREAD) as usize + nth(line, '\t', KEY).len() + nth(line, '\t', LABEL).len() + 2;
        let live = core::str::from_utf8(&live).unwrap_or_default();
        let new = !self.all[at..].starts_with(live);
        if new {
            self.all.replace_range(at..at + live.len(), live);
            self.measure();
        }
        new
    }

    /// 删了 `gone` 说的几个会话以后，剩下的里最近有过动静的；别的窗口开着的切不过去，不算（同旧版）。还没有读的也不算，见 [`Menu::vague`]。
    #[lean]
    pub fn after(&self, gone: &dyn Fn(&str) -> bool) -> Option<String> {
        let r = self.roll.as_ref()?;
        let line = (0..r.ids.len()).map(#[cold] |i| r.text(i, &self.all)).find(#[cold] |l| !l.is_empty() && !away(l) && !gone(nth(l, '\t', KEY)))?;
        Some(nth(line, '\t', KEY).into())
    }

    /// 去掉编号在 `gone` 里的几条。选中的还是原来那一条；它也去掉了的，是它下面的那一条。
    #[lean]
    pub fn without(&mut self, gone: &[Uid]) {
        let (mut left, was) = (Vec::new(), self.sel);
        let (mut sel, pin, stale) = (self.sel, self.pin, self.stale());
        for i in 0..self.rows.len() {
            let id = self.id(i);
            if id.is_some_and(#[cold] |id| gone.contains(&id)) {
                sel -= (i < was) as usize;
            } else {
                left.extend(id);
            }
        }
        if let Some(r) = &mut self.roll {
            r.ids.retain(#[cold] |o| !gone.contains(&o.id));
            // 正在读的可能是删以前读的，里面还有它：重新读。
            (r.near, r.pass) = (None, None);
            if stale {
                let mut hint = 0;
                self.rows = left.iter().filter_map(#[cold] |id| seek(&r.ids, id, hint).inspect(#[cold] |i| hint = i + 1)).map(#[cold] |i| i as u32).collect();
            }
        }
        self.learn("", &[], false, None);
        self.sel = sel.min(self.rows.len().saturating_sub(1));
        self.pin = None;
        self.repin(was, pin);
        // 正问着的可能就是刚去掉的那一条：不能接着算到别的头上。
        self.ask = 0;
    }

    /// `/sessions` 后面写的 `word` 说的是哪一个会话：标题就是它，或者它是短编号、整个编号的开头；只看 [`letters`] 留下的字，不分大小写。
    /// 不止一条的不算。
    #[lean]
    pub fn meant(&self, word: &str) -> Option<usize> {
        let word = letters(word);
        let mut hits = (0..self.rows.len()).filter(#[cold] |&i| self.read(i) && says(self.cell(i, KEY), self.cell(i, LABEL), &word));
        let one = hits.next().filter(#[cold] |_| !word.is_empty());
        if hits.next().is_some() { None } else { one }
    }

    /// 照着 `word` 找来的：几个都在了，接着照它筛。
    #[lean]
    pub fn sift(&mut self, word: String) {
        self.typed = word;
        let bare = self.bare();
        if let Some(r) = self.roll.as_deref_mut().filter(#[cold] |_| !bare.trim_ascii().is_empty()) {
            r.back = r.ids.get(self.sel).map(#[cold] |o| o.id);
            (r.want, r.landed) = (Some(bare), true);
            self.score();
        }
    }
}

/// 在别的窗口里开着，切不过去。
#[cold]
fn away(line: &str) -> bool {
    const OPEN: u8 = CLOSED + Live::Elsewhere as u8;
    matches!(nth(line, '\t', ALIAS).as_bytes(), [OPEN..=BUSY_ELSEWHERE, ..] | [_, THERE])
}
