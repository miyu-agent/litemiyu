//! 配置程序里的鼠标。画的时候每一行自己记下在哪（[`row`]），一块放到屏幕上时换算成点它等于按几下哪个键（[`placed`]）；点了就真的按
//! 那几下，所以改什么、存什么只有按键那一份。属于 config 层。

use super::*;
use crate::base::split::lean;
use std::cell::Cell;
use std::mem::ManuallyDrop;
use std::ops::Range;

/// 点得到的一处：在哪里，先按几下哪个键，再往下走几行（负的往上）。
struct Hit {
    x: Range<usize>,
    y: usize,
    /// 左右键走到了还要按 Enter，别的键自己就是要做的。
    side: (Key, usize),
    down: isize,
    /// 正停在这一行上。
    picked: bool,
    /// 点一下只是选中，选中着的再点才进去；停在上面不选中。
    slow: bool,
    /// 预设的窗里的第几样。那里排成两列，不能照行数走过去。
    nth: Option<usize>,
}

/// 画的地方只拿得到要画的那几行，所以记在这里。
#[derive(Default)]
struct Seen {
    /// 还没有放到屏幕上的一块里的，位置从那一块的左上角算起。
    new: Vec<Hit>,
    hits: Vec<Hit>,
    /// 这一帧的几个列表各从第几行露起，画到第几个了。
    tops: Vec<usize>,
    at: usize,
    /// 上一下动的是鼠标：列表留在原来露着的地方。总把停着的放在正中的话，底下的一条会自己换掉。
    still: bool,
    /// 什么时候进去、按下按钮的。
    entered: u64,
}

// 用完整个程序就结束了，不用析构：登记析构要多带上 C 库的一套，多占一页。
thread_local! {
    static SEEN: Cell<ManuallyDrop<Seen>> = const { Cell::new(ManuallyDrop::new(Seen { new: Vec::new(), hits: Vec::new(), tops: Vec::new(), at: 0, still: false, entered: 0 })) };
}

#[inline(never)]
fn with<T>(f: impl FnOnce(&mut Seen) -> T) -> T {
    let mut all = SEEN.take();
    let out = f(&mut all);
    SEEN.set(all);
    out
}

/// 这一块的第 `y` 行选得中，`w` 列宽。
#[cold]
pub fn row(y: usize, w: usize, picked: bool) {
    with(|s| s.new.push(Hit { x: 0..w, y, side: (Key::Right, 0), down: 0, picked, slow: false, nth: None }));
}

/// 这一块的第 `y` 行的一个按钮，等于按 `n` 下 `key`。
#[cold]
pub fn button(y: usize, x: Range<usize>, key: Key, n: usize) {
    with(|s| s.new.push(Hit { x, y, side: (key, n), down: 0, picked: false, slow: false, nth: None }));
}

/// 刚记下的那一行选不了：栏的名字、搜的字、改不了的一格。
#[cold]
pub fn none() {
    with(|s| _ = s.new.pop());
}

/// 刚记下的那一行是这一栏停着的，别的栏亮着。
#[cold]
pub fn pick() {
    with(|s| s.new.last_mut().into_iter().for_each(|h| h.picked = true));
}

/// 刚记下的那一行是预设的窗里的第 `i` 样。
#[cold]
pub fn nth(i: usize) {
    with(|s| s.new.last_mut().into_iter().for_each(|h| h.nth = Some(i)));
}

/// 记下了几处。
#[cold]
pub fn count() -> usize {
    with(|s| s.new.len())
}

/// 第 `from` 处起的几处，往右、往下挪。
#[cold]
pub fn shift(from: usize, x: usize, y: usize) {
    with(|s| s.new[from..].iter_mut().for_each(|h| (h.x, h.y) = (h.x.start + x..h.x.end + x, h.y + y)));
}

/// 这一块只露出第 `from` 行起的 `room` 行。
#[lean]
pub fn cut(from: usize, room: usize) {
    with(|s| {
        s.new.retain(|h| (from..from.saturating_add(room)).contains(&h.y));
        s.new.iter_mut().for_each(|h| h.y -= from);
    });
}

/// 这一块的第 `y` 行去掉了，下面的往上挪。
#[cold]
pub fn gone(y: usize) {
    with(|s| s.new.iter_mut().for_each(|h| h.y -= (h.y > y) as usize));
}

/// 屏幕上的都不算了：被小窗盖住了。
#[cold]
pub fn clear() {
    with(|s| s.hits.clear());
}

/// 要画新的一帧。
#[cold]
pub fn frame() {
    with(|s| (s.at, _) = (0, s.hits.clear()));
}

/// 按过键了：画面要变，记下的不算，列表照停着的放。
#[cold]
pub fn forget() {
    with(|s| (s.still, _) = (false, s.hits.clear()));
}

/// 同 [`menu::first`]；上一下动的是鼠标的，留在原来露着的地方，除非停着的看不见了。
#[lean]
pub fn first(mid: usize, shown: usize, all: usize) -> usize {
    with(|s| {
        let was = s.tops.get(s.at).copied().filter(|&at| s.still && (at..at + shown).contains(&mid) && at + shown <= all.max(shown));
        let top = was.unwrap_or_else(|| menu::first(mid, shown, all));
        match s.tops.get_mut(s.at) {
            Some(at) => *at = top,
            None => s.tops.push(top),
        }
        s.at += 1;
        top
    })
}

/// 这一块放好了：左上角在屏幕的 `(x, y)`，从它的第 `skip` 行起露出 `room` 行。`side` 是几栏里的一栏：先按几下哪个键才走到。
#[lean]
pub fn placed((x, y): (usize, usize), skip: usize, room: usize, side: Option<(Key, usize)>) {
    with(|s| {
        // 一项可能占几行。
        let (at, tall) = (s.new.iter().position(|h| h.picked), s.new.iter().filter(|h| h.picked).count().max(1));
        for (i, mut h) in s.new.drain(..).enumerate() {
            let Some(row) = h.y.checked_sub(skip).filter(|&row| row < room) else { continue };
            if h.side.1 == 0 && h.nth.is_none() {
                // 一行都没有停着的，不是用来选的。
                let Some(at) = at else { continue };
                h.down = (i / tall) as isize - (at / tall) as isize;
                if let Some(side) = side {
                    (h.side, h.slow) = (side, true);
                }
            }
            (h.x, h.y) = (h.x.start + x..h.x.end + x, row + y);
            s.hits.push(h);
        }
    });
}

impl App {
    /// 正在填的是一整个窗的字：点别处不算，照旧版。
    #[cold]
    fn writing(&self) -> bool {
        matches!(self.over, Some(Over::Num(..) | Over::Text(..))) || self.presets.as_ref().is_some_and(|p| p.naming())
    }

    /// 鼠标在屏幕的第 `x` 列、第 `y` 行：停在一条上的选中它；`press` 是按下了左键，等于再按 Enter。
    #[lean]
    pub fn point(&mut self, x: usize, y: usize, press: bool) {
        let now = fmt::mono_ms();
        // 习惯双击的，第二下会落在刚打开的那一页上。
        let soon = press && with(|s| now < s.entered + opt::DOUBLE_CLICK_MS.get() as u64);
        if soon || self.writing() {
            return;
        }
        // 盖在上面的后记下。
        // 技能页、MCP 页点一下就换，可以接着点；刚打开的那一下不算。
        let still = self.skills.is_some() || self.servers.is_some();
        let Some(hit) = with(|s| s.hits.iter().rposition(|h| h.y == y && h.x.contains(&x)).map(|i| s.hits.remove(i))) else { return };
        let there = hit.side.1 == 0 && hit.down == 0 && hit.nth.is_none();
        let go = self.leave(there, press) && (press || !hit.slow && hit.side.1 == 0);
        let (side, down, slow, picked, nth, said) = (hit.side, hit.down, hit.slow, hit.picked, hit.nth, (self.said.0.clone(), self.said.1));
        with(|s| {
            s.still |= go;
            if press && go {
                // 一帧只认一下：按过以后画面就变了，记下的不再对。
                return s.hits.clear();
            }
            // 选中的换成了这一条，别的离它几行跟着变。
            s.hits.push(hit);
            s.hits.iter_mut().filter(|h| go && h.side.1 == 0).for_each(|h| h.down -= down);
            // 一行里的另一格（[`super::providers::Form::draw`]）只对画的时候停着的那一行算数。
            if go && down != 0 {
                s.hits.retain(|h| h.slow || h.side.0 != Key::Right || h.side.1 == 0);
                s.hits.iter_mut().for_each(|h| h.picked = false);
            }
        });
        if !go {
            return;
        }
        (0..side.1).for_each(|_| self.key(side.0, 0));
        (0..down.unsigned_abs()).for_each(|_| self.key(if down < 0 { Key::Up } else { Key::Down }, 0));
        if let (Some(i), Some(p)) = (nth, &mut self.presets) {
            p.reach(i);
        }
        if !press {
            // 挪过去不收掉说着的话。
            return self.said = said;
        }
        // 要勾选的一行有几格，画成停着的以后才认得出点的是哪一格：这一下只走到这一行。
        if slow && !there || side.1 == 0 && !picked && self.ticking() {
            return;
        }
        if side.1 == 0 || matches!(side.0, Key::Left | Key::Right) {
            self.key(Key::Enter, 0);
        }
        // 开关可以接着点下一样。
        if !still && nth.is_none_or(|i| i == 0) {
            with(|s| s.entered = now);
        }
    }

    /// 滚轮和上下键一样。
    #[cold]
    pub fn wheel(&mut self, n: i8) {
        self.key(if n < 0 { Key::Up } else { Key::Down }, 0);
    }
}
