//! 正文右边的滚动条，照旧版的 `scrollbar.rs`、`body_view.rs`：平时藏着，鼠标停在最右一列、正按着拖的时候才画。旧版知道每一条
//! 有几行；这里没有排过的不知道，照它在日志里有几个字节估，露着的都是真的。按下的时候算好一份，拖的时候都照那一份，排出来的真行数不会
//! 让滑块跳；松开以后也是，直到正文又滚了、来了新内容。都放在少用的一段。属于 head 层。

use super::super::term::CELL;
use super::*;

/// 位置都从正文区的顶上数，一格是 [`CELL`] 份：滑块画的时候照八分之一格，拖的时候照像素。
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
pub struct Bar {
    /// 滑块从哪里起、多长；都放得下的是 0。
    start: i32,
    len: i32,
    /// 视口顶最低停在第几行。
    last: u32,
    /// 按在滑块的哪里，从它的开头数。
    grab: Option<i32>,
    /// 按下的时候，第 `i` 格是头 `i + 1` 条一共几行。
    sums: Vec<u32>,
    /// 上一帧照那时的内容算出来的（`start`、`len`、`last`）。按着的、刚松开还没有画过的，是最后拖到哪里（见 [`View::here`]），头一个是负的。
    now: (i32, i32, u32),
}

impl Bar {
    /// 没有按着了，滑块留在原处。
    #[cold]
    pub fn free(mut self) -> Bar {
        self.grab = None;
        self
    }

    /// 画的还是上次按下时的那一份。
    #[cfg(test)]
    pub fn kept(&self) -> bool {
        !self.sums.is_empty()
    }
}

impl View {
    /// 上一帧上面还有没露出来的，或者停着没有跟着最新的：有滚动条。
    #[cold]
    pub fn tall(&self) -> bool {
        self.top.is_some() || !self.is_home() && self.at(0).is_some_and(#[cold] |d| (d.0, d.1) != (0, 0))
    }

    /// 正按着滚动条。
    #[cold]
    pub fn held(&self) -> bool {
        self.bar.as_ref().is_some_and(#[cold] |b| b.grab.is_some())
    }

    /// 按在第 `y` 份：按在滑块上的抓住它，按在别处的，滑块的正中先跳过来。
    #[cold]
    pub fn grab(&mut self, core: &Core, y: i32) {
        with(self, core, &mut #[cold] |v, s| v.grab_src(s, y));
    }

    /// 拖到第 `y` 份。
    #[cold]
    pub fn slide(&mut self, core: &Core, y: i32) {
        with(self, core, &mut #[cold] |v, s| v.slide_src(s, y));
    }

    /// 第 `i` 条连它前面的空行有几行，没有排过的估一个。
    #[cold]
    #[inline(never)]
    fn guess(&mut self, src: &mut Src, i: u32) -> u32 {
        let it = match self.items.get(i as usize) {
            Some(it) if it.h == UNK => *it,
            _ => return self.extent(src, i) as u32,
        };
        let rows = match it.kind {
            Kind::User | Kind::Reply if it.line < src.len => {
                let (flags, n) = (src.bits)(it.line);
                let all = (src.size)(it.line) / self.width.max(1) as u32 + 1;
                match it.kind {
                    // 不是人说的、贴的长的字，收成一行。
                    Kind::User if flags & (log::WOKE | log::PEER) != 0 || log::pasted(flags, n) != 0 => 2,
                    // 同一行里还有思考，它不在这一条里。
                    Kind::Reply if flags & log::THOUGHT != 0 => all / 2 + 1,
                    _ => all,
                }
            }
            // 一次请求大约是一步想的、一步做的，一步两行。
            Kind::Steps if self.steps_out(i) => it.n as u32 * 4,
            _ => 1,
        };
        rows + (i > 0) as u32
    }

    /// 滑块现在在哪里、多长；按下的（`sums`）记下每一条到第几行为止。
    #[cold]
    #[inline(never)]
    fn gauge(&mut self, src: &mut Src, sums: bool) -> Bar {
        let h = self.area.1;
        let first = match self.top {
            Some(t) => t,
            None => self.follow_start(src, h),
        };
        let mut bar = Bar::default();
        let (mut all, mut above) = (0, 0);
        for i in 0..self.total() {
            if i == first.0 {
                above = all + first.1 as u32;
            }
            // 露着的几条都排过了。
            all += self.guess(src, i);
            if sums {
                bar.sums.push(all);
            }
        }
        // 清过屏的，视口下面空着。
        let all = all.max(above + h as u32);
        bar.last = all - h as u32;
        if bar.last > 0 {
            // 跟着最新的贴着底。
            let above = if self.top.is_none() { bar.last } else { above };
            (bar.start, bar.len) = thumb(all as u64, h, above as u64).unwrap_or_default();
        }
        bar
    }

    #[cold]
    #[inline(never)]
    pub(super) fn grab_src(&mut self, src: &mut Src, y: i32) {
        // 松开以后没有变过的，接着用上次按下时的那一份：重算的话，滑块在手底下跳一下。
        let mut bar = self.bar.take().filter(#[cold] |b| !b.sums.is_empty()).unwrap_or_else(#[cold] || self.gauge(src, true));
        if bar.len == 0 {
            self.bar = Some(bar);
            return;
        }
        // 滑块碰到的那一格，整格都算按在它上面。
        let cell = y & -CELL;
        let on = cell + CELL > bar.start && cell < bar.start + bar.len;
        bar.grab = Some(if on { y - bar.start } else { bar.len / 2 });
        self.bar = Some(bar);
        if on {
            self.mark(src);
        } else {
            self.slide_src(src, y);
        }
    }

    /// 正文区多高、日志有几行、视口顶在哪：松开时和最后拖到的时候不一样，就是按着的时候滚过、来了新内容，那一份不能再用。
    #[cold]
    fn here(&self, src: &Src) -> (i32, i32, u32) {
        (-1 - self.area.1 as i32, src.len as i32, self.top.map_or(u32::MAX, #[cold] |t| (t.0 << 12).wrapping_add(t.1 as u32)))
    }

    #[cold]
    fn mark(&mut self, src: &Src) {
        let here = self.here(src);
        self.bar.iter_mut().for_each(#[cold] |b| b.now = here);
    }

    #[cold]
    #[inline(never)]
    pub(super) fn slide_src(&mut self, src: &mut Src, y: i32) {
        let track = self.area.1 as i32 * CELL;
        let Some(bar) = &mut self.bar else { return };
        let room = (track - bar.len).max(0);
        bar.start = (y - bar.grab.unwrap_or(0)).clamp(0, room);
        if bar.start == room {
            self.bottom();
            return self.mark(src);
        }
        // 第几行落在哪一条的几分之几：那一条有几行，排出来才知道。
        let at = (bar.start as u64 * bar.last as u64 / room as u64) as u32;
        let (mut i, mut from) = (0, 0);
        while i < bar.sums.len() && bar.sums[i] <= at {
            from = bar.sums[i];
            i += 1;
        }
        let guess = bar.sums.get(i).map_or(1, #[cold] |s| s - from);
        self.top = Some((i as u32, 0));
        let real = self.extent(src, i as u32);
        self.top = Some((i as u32, ((at - from) as u64 * real as u64 / guess as u64) as u16));
        self.scroll_src(src, 0);
        self.mark(src);
    }

    /// 正文区的第 `y` 行画好了，画上最右一列里滚动条的那一格。
    #[cold]
    #[inline(never)]
    pub(super) fn dress(&mut self, src: &mut Src, g: &Geo, y: u16, line: &mut Line) {
        if y == 0 && !self.held() {
            let (new, here) = (self.gauge(src, false), self.here(src));
            let (now, old) = ((new.start, new.len, new.last), self.bar.get_or_insert_default());
            if old.now != if old.now.0 < 0 { here } else { now } {
                *old = new;
            }
            old.now = now;
        }
        let Some(bar) = self.bar.as_ref().filter(#[cold] |b| b.len > 0) else { return };
        groove(line, g.w as usize - 1, (bar.start, bar.len), y);
    }
}

/// 一共 `all` 行、露着 `h` 行、上面有 `above` 行的，滑块从哪里起、多长；都放得下的没有。
#[cold]
pub fn thumb(all: u64, h: u16, above: u64) -> Option<(i32, i32)> {
    let (track, h) = (h as i32 * CELL, h as u64);
    (all > h).then(#[cold] || {
        let len = ((h * track as u64 / all) as i32).max(CELL.min(track));
        ((above * (track - len) as u64 / (all - h)) as i32, len)
    })
}

/// `line` 截到 `room` 列，补齐，后面画上滚动条的第 `y` 格：滑块从 `start` 起、长 `len`，轨道是暗色的细线，滑块的头尾照八分之一格画。
#[cold]
#[inline(never)]
pub fn groove(line: &mut Line, room: usize, (start, len): (i32, i32), y: u16) {
    let (end, mut n) = (text::fit(&line.text, room).0, 0);
    line.text.truncate(end);
    while n < line.spans.len() && (line.spans[n].0 as usize) < end {
        n += 1;
    }
    line.spans.truncate(n + 1);
    if let Some(last) = line.spans.last_mut() {
        last.0 = end as u32;
    }
    geo::pad(line, room - text::width(&line.text), theme::TEXT);
    let part = #[cold] |n| char::from_u32(0x2580 + n as u32).unwrap_or(' ');
    let top = y as i32 * CELL;
    let on = (start + len).min(top + CELL) - start.max(top);
    let (mark, sty) = match (on.max(0) * 8 + CELL / 2) / CELL {
        0 => ('│', Sty::of(Role::Faint)),
        8.. => ('█', theme::DIM),
        // 从这一格当中开始的，画下半截（`▁` 到 `▇` 是一到七份）。
        n if start > top => (part(n), theme::DIM),
        // 在当中结束的，画上半截，只有八分之一、一半、整格三种字。旧版把剩下的下半截反过来画，准到八分之一；终端的背景半透明时，
        // 反过来的底是不透明的，会露出一小块黑。
        1 | 2 => ('▔', theme::DIM),
        3..=5 => ('▀', theme::DIM),
        _ => ('█', theme::DIM),
    };
    line.push(mark.encode_utf8(&mut [0; 4]), sty);
}
