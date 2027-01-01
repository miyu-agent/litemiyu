//! 接在 shell 的提示符下面画（`mi shellhook say`）：定下来的行写出去就留在终端的历史里，不再改；还会变的画在它们下面，至多露最新的
//! 一截。从哪条起还没有写出去，记着一处起点（[`Strip`]），每一帧从它排起。步骤一直是一步一步的样子：写出去的收不成概要，也点不开。
//! 属于 head 层。

use super::*;

pub(super) struct Strip {
    /// 头一条要画的是第几条：说的那一句留在提示符后面了，从它下面那一条起。
    pub first: u32,
    /// 接着画的那一行上面要空一行。提示符被擦掉了的，上面已经空着。
    pub lead: bool,
    /// 起点在第几条、它的哪里。`from` 是默认的，是这一条一行都还没有写出去；别的总算前面有一行：最前面不空行，接着的要空。
    pub item: u32,
    pub from: Mark,
}

impl View {
    /// 接下来的画在提示符下面。`said`：接着要说一句，它自己留在提示符后面，不再画。后台做的事还没有画过的，从那里画起，连这一句一起。
    #[cold]
    pub fn below(&mut self, core: &Core, said: bool) {
        self.sync_core(core);
        self.begin(said);
    }

    #[cold]
    pub(super) fn begin(&mut self, said: bool) {
        // 写出去了就改不了：等写进日志再画。
        self.undue();
        if self.unseen() {
            self.strip.iter_mut().for_each(|s| s.lead = said);
        } else {
            let first = self.items.len() as u32 + said as u32;
            self.strip = Some(Strip { first, lead: said, item: first, from: Mark::default() });
        }
    }

    /// 同 [`View::below`]，接下来的画在一条斜杠命令下面，`lead` 是上面空一行。`seen`：现有的都不用画了，命令的结果已经说过，或者上一句撤掉重做，
    /// 条数变少了。
    #[cold]
    pub fn under(&mut self, core: &Core, seen: bool, lead: bool) {
        self.strip.take_if(#[cold] |_| seen);
        self.below(core, false);
        self.strip.iter_mut().for_each(#[cold] |s| s.lead = lead);
    }

    /// 有还没有画过的。
    #[cold]
    pub fn unseen(&self) -> bool {
        self.strip.as_ref().is_some_and(|s| (s.item as usize) < self.items.len())
    }

    /// 画一帧，还会变的至多露最新的 `room` 行；交回它们有几行，下面的接着往下画。
    #[cold]
    pub fn print(&mut self, core: &Core, scr: &mut Screen, g: &Geo, room: u16, frame: usize, line: &mut Line) -> u16 {
        let mut rows = 0;
        with(self, core, &mut |v, s| rows = v.print_src(s, scr, g, room, frame, line));
        rows
    }

    #[cold]
    #[inline(never)]
    pub(super) fn print_src(&mut self, src: &mut Src, scr: &mut Screen, g: &Geo, room: u16, frame: usize, line: &mut Line) -> u16 {
        self.area = (0, room);
        if self.width != g.cw {
            self.width = g.cw;
            self.relay(src);
        }
        let Some(strip) = &mut self.strip else { return 0 };
        // 断了的回合照日志重建过，条数可能少了。
        let last = strip.first.max(self.items.len() as u32);
        if strip.item > last {
            (strip.item, strip.from) = (last, Mark::default());
        }
        let (item, begun) = (strip.item, strip.from.rows);
        // 每一条上面空一行；已经写出去一截的、最上面不用空的除外。
        let tight = begun > 0 || !strip.lead;
        let gap = |i: u32, h: usize| h > 0 && !(tight && i == item);
        // 先数清楚：一共几行，前面多少行定下来了。
        let (mut all, mut fixed) = (0, 0);
        for i in item..self.total() {
            self.extent(src, i);
            let (h, done) = self.settled(i);
            let above = gap(i, h) as usize;
            if fixed == all && done > 0 {
                fixed += above + done;
            }
            all += above + h;
        }
        let from = fixed.max(all.saturating_sub(room as usize));
        let (mut n, mut y) = (0, 0);
        for i in item..self.total() {
            let (h, _) = self.settled(i);
            if gap(i, h) {
                self.compose(g, None, frame, line);
                self.strip_line(scr, line, (n, fixed, from), &mut y);
                n += 1;
            }
            let over = if i == item { begun } else { 0 };
            for k in 0..h as u16 {
                if n < fixed || n >= from {
                    match self.items.get(i as usize) {
                        Some(_) => {
                            // 一次排一段：一长段思考铺开着写出去，不为每一行从前面的记号读一遍。
                            let at = self.lay(src, i, ((over + k) / PICK * PICK, PICK));
                            self.compose(g, self.row_at(at, (over + k) as usize), frame, line);
                        }
                        // 等第一个字：末尾转着。
                        None => self.compose(g, Some((&Line::new(), Meta { gut: G_SPIN, ..Meta::default() })), frame, line),
                    }
                    self.strip_line(scr, line, (n, fixed, from), &mut y);
                }
                n += 1;
            }
        }
        self.advance();
        y
    }

    /// 第 `n` 行：定下来的写完就不再算；还会变的，露得出来的接着往下画。
    #[cold]
    fn strip_line(&self, scr: &mut Screen, line: &Line, (n, fixed, from): (usize, usize, usize), y: &mut u16) {
        if n < fixed {
            scr.line(0, line);
            scr.settle();
        } else if n >= from {
            scr.line(*y, line);
            *y += 1;
        }
    }

    /// 第 `i` 条还会长：正在收的回答、正在办的几步。这一刻一行都没有的也算（列多的表格，头一行还没有收完时）。
    #[cold]
    fn grows(&self, i: u32) -> bool {
        let last = i as usize + 1 == self.items.len();
        self.items.get(i as usize).is_none_or(|it| self.busy && last && (self.seg == Some(i) || self.live.on && self.live.line == it.line))
    }

    /// 第 `i` 条还没有写出去的有几行，其中前几行定下来了，以后不会再变。
    #[cold]
    fn settled(&self, i: u32) -> (usize, usize) {
        let Some(it) = self.items.get(i as usize) else { return (1, 0) };
        let over = self.strip.as_ref().map_or(0, |s| if s.item == i { s.from.rows as usize } else { 0 });
        let h = (it.h as usize).saturating_sub(over);
        (h, if self.grows(i) { self.strip_mark(i).map_or(0, |m| m.rows as usize - over) } else { h })
    }

    /// 第 `i` 条还在长：它前面的行都定下来了的最后一处。回答的记号本来就只留作数的（见 [`View::reply`]）；步骤到还没有结果的头一步。
    #[cold]
    #[inline(never)]
    fn strip_mark(&self, i: u32) -> Option<Mark> {
        let l = self.cache.iter().find(|l| l.item == i)?;
        let steps = self.seg == Some(i);
        let over = self.strip.as_ref().map_or(0, |s| if s.item == i { s.from.rows } else { 0 });
        l.marks.iter().rfind(|m| m.rows > over && (!steps || m.aux & NO < l.loose as u32)).copied()
    }

    /// 写出去了的不再排：起点挪到还没有定下来的头一行。
    #[cold]
    #[inline(never)]
    fn advance(&mut self) {
        let Some(mut item) = self.strip.as_ref().map(|s| s.item) else { return };
        let was = item;
        while !self.grows(item) {
            item += 1;
        }
        let from = self.strip_mark(item);
        if item == was && from.is_none() {
            return;
        }
        self.cache.retain(|l| l.item > item);
        if let Some(it) = self.items.get_mut(item as usize) {
            it.h = UNK;
        }
        if let Some(s) = &mut self.strip {
            (s.item, s.from, s.lead) = (item, from.map_or_else(Mark::default, |m| Mark { rows: 1, ..m }), true);
        }
    }

    /// 回答一行都没有写成：日志写不进去的，没有结束的那一行可画。
    #[cold]
    pub fn unsaid(&self) -> bool {
        self.strip.as_ref().is_none_or(|s| (self.items.len() as u32) < s.first)
    }
}
