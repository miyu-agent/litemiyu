//! `Ctrl+R`：列出输入过的话和命令，选一条填进输入框；它和 `/jump` 的预览。属于 head 层。
//!
//! 内存里的只有按 `↑` 翻的那一份，没有时间；更早的、什么时候说的都在文件里，由另一个线程从末尾往前读，读好了才画列表：主循环不等硬盘。
//! 关掉列表就都放掉。

use crate::base::split::lean;
use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use super::super::{input, peek, screen, timeline};
use super::jump::{self, Got};
use super::super::term::Input;
use super::{App, Key, Kind, Menu, SessionId, T_KEYS, ago, fmt, keys, opt, tx};
use crate::base::disk::Out;
use crate::base::{ev, sys};

/// 从最近的列起，只看这么多条（同旧版），列出来的合计至多这么多字节。
const KEEP: usize = 1000;
const MOST: usize = 256 << 10;

/// 正在读的列表：哪一种，哪个会话的，读好了的放在这里，按的键攒到什么时候。
pub(super) type Coming = (Kind, SessionId, Arc<Mutex<Option<Got>>>, u64);

impl App {
    /// 打开输入历史的列表。一样的只列最近的一次。
    #[lean]
    pub(super) fn open_history(&mut self) {
        // 按过回车、还在等剪贴板的，不发了：要换成别的话。
        self.input.sending = None;
        // 选中的那一条要在内存里的历史里找到，所以两样都读好了才打开（见 [`App::arrived`]）。
        self.input.load_history();
        let (mem, path) = self.input.past();
        let (mem, path) = (mem.to_vec(), path.map(Path::to_path_buf));
        let (of, written) = (self.input.of.clone(), crate::base::disk::waiter());
        self.gather(Kind::History, move || {
            // 换会话时交去写的一句可能还排着，内存里又正在重新读：等它写完，不然列表里少它。
            if !of.is_empty() {
                written();
            }
            list(&mem, path.as_deref(), &of)
        });
    }

    /// 「共享输入历史」关着的，翻的、列的只有看着的这个会话里输入过的：换了会话、改了设置的重新读。开着的列表里是换以前的，关掉。
    #[lean]
    pub(super) fn own_history(&mut self) {
        let of = if opt::SHARED.get() > 0 { "" } else { self.core.id(self.view.sid) };
        if self.input.belong(of) {
            self.menu.take_if(#[cold] |m| m.kind == Kind::History);
            if self.jumping.as_ref().is_some_and(#[cold] |j| j.0 == Kind::History) {
                self.call_off();
            }
        }
    }

    /// 打开一种要读文件的列表，`read` 在另一个线程里跑。这时起按的键都归它，读好了才画、才办（见 [`App::run`]）。
    #[cold]
    pub(super) fn gather<F: FnOnce() -> Got + Send + 'static>(&mut self, kind: Kind, read: F) {
        let to: Arc<Mutex<Option<Got>>> = Arc::default();
        self.menu.take_if(#[cold] |m| m.kind != Kind::Commands);
        self.jumping = Some((kind, self.view.sid, Arc::clone(&to), fmt::mono_ms() + opt::TICK_MS.get() as u64));
        sys::aside(64 << 10, #[cold] move || {
            let got = read();
            *to.lock().unwrap_or_else(PoisonError::into_inner) = Some(got);
            ev::poke();
        });
        self.wait();
    }

    /// 列表还在读，手里攒着键 `got`：读得慢的，到时候醒一次，不攒了。
    #[lean]
    pub(super) fn hold(&mut self, got: &[Input]) {
        if !got.is_empty()
            && let ms @ 1.. = self.patience()
        {
            self.lp.timer(ms, super::T_HELD);
        }
    }

    /// 按的键还要为正在读的列表攒几毫秒；没有在读的、读得慢的是 0。只看读了多久：说在等什么的提示可能被别的盖着。
    #[cold]
    pub fn patience(&self) -> u64 {
        self.jumping.as_ref().map_or(0, #[cold] |j| j.3.saturating_sub(fmt::mono_ms()))
    }

    /// 不等要读的列表了。
    #[lean]
    fn call_off(&mut self) {
        if let Some((kind, ..)) = self.jumping.take() {
            self.toast.take_if(#[cold] |t| t.text == loading(kind).get());
            self.dirty = true;
        }
    }

    /// 列表读得慢，这时动了键盘：不等它了，键照平常办，不能抢走正在打的字。Esc 就是不等它，办完了，交回 `true`。
    #[lean]
    pub fn leave(&mut self, i: &Input) -> bool {
        if matches!(i, Input::Mouse(..) | Input::Wheel(_)) {
            return false;
        }
        self.call_off();
        matches!(i, Input::Key(Key::Esc, _))
    }

    /// 要读的列表读好了没有（见 [`App::arrived`]），键还要不要接着攒；都不是的，攒着的 `all` 个键里头几个是等的时候就按下的：`left` 个是这一批
    /// 以前的，键盘没有来新的，这一批是留着的到点了才交出来（见 [`term::Decoder::held`]），也是早就按下的。
    #[lean]
    pub(super) fn landed(&mut self, events: &[ev::Event], left: usize, all: usize) -> (bool, bool, usize) {
        let landed = self.arrived();
        let fresh = events.iter().any(#[cold] |e| e.token == T_KEYS);
        // 等不及了才按的，要看是不是粘贴的，过一会儿才交出来（见 [`term::Decoder::held`]）：现在就不等列表了，不然到点时也算早就按下的。
        if fresh && all == 0 && self.dec.pausing() && self.patience() == 0 {
            self.call_off();
        }
        let old = match self.jumping {
            Some(_) if fresh => left,
            Some(_) => all,
            None => 0,
        };
        (landed, self.patience() > 0, old)
    }

    /// 要读的列表读好了就打开；不再等了的交回 `true`。等的时候换了会话、用鼠标开了别的列表、面板的，不要了。
    #[lean]
    fn arrived(&mut self) -> bool {
        let Some((kind, sid, got, _)) = &self.jumping else { return false };
        let gone = *sid != self.view.sid || self.switching() || self.panel.is_some() || self.choosing();
        let got = if *kind == Kind::History && self.input.loading() { None } else { got.lock().unwrap_or_else(PoisonError::into_inner).take() };
        if got.is_none() && !gone {
            return false;
        }
        let (kind, of) = (*kind, Some(*sid).filter(|_| *kind == Kind::Jump));
        self.call_off();
        let Some(got) = got.filter(|_| !gone) else { return true };
        if got.all.is_empty() {
            self.say(if kind == Kind::Jump { tx::NO_SAID } else { tx::NO_HISTORY }.get(), false);
            return true;
        }
        let mut m = Menu::new(kind, got.all, tx::NO_MATCH);
        m.of = of;
        if got.cut {
            m.about = tx::RECENT_ONLY.get().into();
        }
        m.peek.iter_mut().for_each(#[cold] |p| p.from = got.from.clone());
        self.menu = Some(m);
        true
    }

    /// 有预览的列表照窗口排好，选中的换了的把它的全文读来。不等硬盘：不在内存里的先空着，过一会儿再看。
    #[lean]
    pub(super) fn preview(&mut self, room: u16) {
        let geo = self.geo;
        if !self.menu.as_mut().is_some_and(#[cold] |m| m.lay(&geo, room)) {
            return;
        }
        let said = self.chosen_text();
        let Some(p) = self.menu.as_mut().and_then(|m| m.peek.as_mut()) else { return };
        match said {
            Some(s) => p.show(&s.replace(peek::CHIP, "")),
            // 下一帧再读一次，见 [`App::draw_frame`]。
            None => p.at.0 = u32::MAX,
        }
    }

    /// 选中的那一条的全文；没有选中的是空的，还不在内存里的没有。
    #[lean]
    fn chosen_text(&self) -> Option<String> {
        let m = self.menu.as_ref()?;
        if m.is_empty() {
            return Some(String::new());
        }
        if m.kind == Kind::Jump {
            let from = m.peek.as_ref()?.from.as_ref()?;
            let mut said = String::new();
            jump::words(&#[cold] |b, at| whole(from, b, at, true), m.place(), usize::MAX, &mut said)?;
            return Some(timeline::washed(&said, false, &mut String::new()).trim_start().into());
        }
        Some(input::shown(&self.chosen()?).trim_start().into())
    }

    /// 输入历史里选中的那一条（同 [`input::kept`]）；还不在内存里的没有。
    #[lean]
    fn chosen(&self) -> Option<String> {
        let m = self.menu.as_ref()?;
        let (mem, _) = self.input.past();
        if let Some(i) = fmt::parse_u64(m.key()).and_then(#[cold] |n| mem.len().checked_sub(n as usize)) {
            return mem.get(i).cloned();
        }
        let (at, len) = pair(m.place())?;
        let mut line = vec![0; len as usize];
        if !whole(m.peek.as_ref()?.from.as_ref()?, &mut line, at, false) {
            return None;
        }
        Some(input::kept(&String::from_utf8_lossy(&line))?.0)
    }

    /// 点了列表里选中的那一条：和按 `Enter` 一样；点在勾选的那一格上是勾上、取消。
    #[lean]
    pub(super) fn tap(&mut self) {
        let (now, x, calm, key) = (fmt::mono_ms(), self.at.0, self.hand().calm, core::mem::take(&mut self.hand().key));
        let Some(m) = self.menu.as_mut().filter(#[cold] |m| now >= calm && m.pick() == key) else { return };
        if m.boxes(&self.geo, x) {
            m.unask();
            return m.tick();
        }
        // Vim 正在输入搜索的字，`Enter` 只收起搜索；点了哪一条就是要它。
        m.typing &= !(m.kind.finds() && keys::vim());
        self.menu_key(Key::Enter, 0);
        self.hand().calm = now + opt::DOUBLE_CLICK_MS.get() as u64;
    }

    /// 有预览的列表选定了：历史的填进输入框，`/jump` 的跳过去。
    #[lean]
    pub(super) fn decide(&mut self) {
        match &self.menu {
            Some(m) if m.kind == Kind::Jump => {
                let key = m.key().to_string();
                self.menu = None;
                self.jump_to(&key);
            }
            _ => self.fill_in(),
        }
    }

    /// 选中的那一条填进输入框；还没有从文件里读来的，说一声，列表留着。是第几条现在才数：列表是什么时候读的，那时内存里有没有它，都不算。
    #[lean]
    fn fill_in(&mut self) {
        let Some(h) = self.chosen() else { return self.say(tx::LOADING_HISTORY.get(), false) };
        self.menu = None;
        match self.input.past().0.iter().rev().position(#[cold] |x| input::same(x) == input::same(&h)) {
            Some(i) => self.input.recall(i + 1),
            None => self.input.bring(h),
        }
    }
}

/// 从 `off` 起读满 `buf`，不等硬盘。只有前面一截在内存里的接着读，这样剩下的也叫系统去读，下一次就有了；读不满的交回 false。`ahead` 见
/// [`fsx::read_some`]。
#[cold]
fn whole(from: &Out, buf: &mut [u8], off: u64, ahead: bool) -> bool {
    let mut n = 0;
    while n < buf.len() {
        match from.read_now(&mut buf[n..], off + n as u64, ahead) {
            Ok(k) if k > 0 => n += k,
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
impl App {
    pub fn listed_from(path: &Path) -> String {
        list(&[], Some(path), "").all
    }

    /// 屏幕上换成会话 `sid`，没有的是新开一个，或者只是设置改了：和主循环里一样，历史跟着换。交回它是哪一个、编号。
    pub fn watch(&mut self, sid: Option<SessionId>) -> (SessionId, String) {
        let sid = sid.unwrap_or_else(|| self.core.new_session(&std::env::current_dir().unwrap()).unwrap());
        self.view = super::View::new(sid);
        self.own_history();
        (sid, self.core.id(sid).to_owned())
    }

    /// 等要读的列表在另一个线程里读完，照主循环看一眼，交回打开了没有：输入历史还没有收进来的。
    pub fn list_alone(&mut self) -> bool {
        while self.jumping.as_ref().is_some_and(|j| j.2.lock().unwrap().is_none()) {
            std::thread::yield_now();
        }
        self.landed(&[], 0, 0);
        self.menu.is_some()
    }

    /// 等要读的列表在另一个线程里读完、画得出来。
    pub fn list_read(&mut self) {
        while self.jumping.is_some() {
            self.lp.timer(1, super::T_FRAME);
            self.lp.wait(&mut Vec::new());
            self.input.land();
            self.landed(&[], 0, 0);
        }
    }
}

/// 正在读的时候说什么。
#[cold]
pub(super) fn loading(kind: Kind) -> tx::T {
    if kind == Kind::Jump { tx::LOADING_SAID } else { tx::LOADING_HISTORY }
}

/// 用空格隔开的头两个数。
#[lean]
pub(super) fn pair(s: &str) -> Option<(u64, u64)> {
    let mut each = s.split(' ').map(fmt::parse_u64);
    Some((each.next()??, each.next()??))
}

/// 会话 `of` 的输入历史（空的是都算，见 [`input::by`]）写成列表（见 [`peek::item`]），新的在前。`mem` 是内存里的几条，老的在前：它们的键是从新的数第几条；只在文件里的没有键，写着在文件的
/// 哪里。
#[lean]
pub(super) fn list(mem: &[String], path: Option<&Path>, of: &str) -> Got {
    let (now, sum) = (fmt::now_ms(), #[cold] |h: &str| screen::fnv(input::same(h).as_bytes()));
    let sums: Vec<u64> = mem.iter().map(#[cold] |h| sum(h)).collect();
    // 一次要够：慢慢长大的话，一路上用过的小块关掉列表以后还占着。没有写到的不占内存。
    let (mut seen, mut all, mut note) = (Vec::with_capacity(KEEP), String::with_capacity(MOST + peek::HEAD * 4), String::new());
    let mut row = #[cold] |h: &str, sum: u64, at: Option<u64>, place: &str, all: &mut String| {
        let said = input::shown(h);
        let said = said.trim();
        if said.is_empty() {
            return;
        }
        note.clear();
        if let Some(at) = at {
            ago(now.saturating_sub(at) / 1000, &mut note);
        }
        let mut key = String::new();
        if let Some(i) = sums.iter().rposition(#[cold] |s| *s == sum) {
            fmt::num((sums.len() - i) as u64, &mut key);
        }
        peek::item(&key, place, &note, (said, said.matches('\n').count()), all);
    };
    let from = path.and_then(#[cold] |p| File::open(p).ok());
    let mut left = KEEP;
    if let Some(f) = &from {
        let mut lines = input::back(f);
        while left > 0 && all.len() < MOST && let Some(([at, len], l)) = lines.next() {
            if !input::by(&l, of) {
                continue;
            }
            if let Some((h, when)) = input::kept(&l) {
                let sum = sum(&h);
                if !seen.contains(&sum) {
                    let mut place = String::new();
                    fmt::num(at, &mut place);
                    place.push(' ');
                    fmt::num(len, &mut place);
                    seen.push(sum);
                    row(&h, sum, when, &place, &mut all);
                }
            }
            left -= 1;
        }
    }
    // 刚说的，文件里还没有；应急模式的都没有。
    let mut top = String::new();
    let filed = seen.len();
    for (h, &sum) in mem.iter().zip(&sums).rev().take(KEEP) {
        if seen[..filed].contains(&sum) {
            break;
        }
        if !seen.contains(&sum) {
            seen.push(sum);
            row(h, sum, input::when(h).or(path.map(|_| now)), "", &mut top);
        }
    }
    all.insert_str(0, &top);
    Got { all, cut: false, from: from.and_then(#[cold] |f| Out::new(f).ok()) }
}
