//! 开着的框（后台面板、`/status`、`/help`）、侧边栏里的字按着拖选，松开就复制，做法照正文的。选了哪些记在它们自己那里，关了就没有了。属于
//! head 层。

use crate::base::split::lean;
use super::super::menu::{self, Menu};
use super::super::style::REVERSE;
use super::super::timeline::{Ends, Pos, UNK, chosen, pos};
use super::App;

impl App {
    /// 开着的框里选到了哪：第几行内容从头数，滚出去的也算；列是屏幕的。前一个是按下的地方。
    #[cold]
    fn held(&mut self) -> Option<&mut Ends> {
        if self.aside() {
            return self.side.as_mut().map(#[cold] |s| &mut s.held);
        }
        match (&mut self.panel, &mut self.menu) {
            (Some(p), _) => Some(&mut p.held),
            (_, Some(m)) if m.kind.shows() => Some(&mut m.held),
            _ => None,
        }
    }

    /// 框里选中了字。
    #[cold]
    pub(super) fn holds(&mut self) -> bool {
        self.held().is_some_and(#[cold] |h| h.is_some_and(#[cold] |(a, b)| a != b))
    }

    /// 内容的头一行画在框的第几行、露着的头一行是第几行内容、露着几行。
    #[lean]
    fn window(&self) -> (u16, usize, usize) {
        if self.aside() {
            return self.shows();
        }
        match (&self.panel, &self.menu) {
            (Some(p), _) => p.window(),
            (_, Some(m)) => m.window(self.panel_at.h),
            _ => (0, 0, 0),
        }
    }

    /// 按下了：在框里、侧边栏里的从这里选起，先前选中的不作数。
    #[lean]
    pub(super) fn grab(&mut self) {
        self.loose();
        let on = if self.at.0 >= self.geo.w {
            self.side.iter_mut().for_each(#[cold] |s| s.held = Some((0, 0)));
            self.aside()
        } else {
            self.panel_at.has(self.at.0, self.at.1)
        };
        let at = on.then(#[cold] || self.here()).map(#[cold] |at| (at, at));
        self.held().into_iter().for_each(#[cold] |h| *h = at);
    }

    /// 不选了：选着的时候停住的内容接着跟。
    #[cold]
    pub(super) fn loose(&mut self) {
        if self.aside() {
            self.unfix(false);
        }
        self.dirty |= self.held().is_some_and(#[cold] |h| h.take().is_some());
    }

    /// 鼠标在第几行内容的第几列。露着的几行的上面算头一行的开头，下面算末一行的末尾。
    #[lean]
    fn here(&self) -> Pos {
        let (top, first, n) = self.window();
        let y = self.at.1 as usize + first;
        // 侧边栏的从竖线数起，它从窗口的头一行起。
        let (left, over) = if self.aside() { (self.geo.w, 0) } else { (0, self.panel_at.y) };
        let up = (over + top) as usize;
        let (row, x) = if y < up + first { (first, 0) } else if y - up >= first + n { (first + n.max(1) - 1, UNK) } else { (y - up, self.at.0.saturating_sub(left)) };
        pos(row as u32, 0, x)
    }

    /// 按着拖：选中的那一头跟着鼠标，框先滚 `by` 行；拖到了露着的几行外面，就往那边再滚一行。不是从框里按下的交回 false。
    #[lean]
    pub(super) fn tug(&mut self, by: isize) -> bool {
        if !matches!(self.held(), Some(Some(_))) {
            return false;
        }
        let (top, _, n) = self.window();
        let (y, up) = (self.at.1, self.panel_at.y + top);
        let by = by + (y >= up + n as u16) as isize - (y < up) as isize;
        let aside = self.aside();
        match (&mut self.panel, &mut self.menu) {
            _ if aside => {}
            (Some(p), _) => p.roll(by),
            (_, Some(m)) => m.roll(by, self.input_y),
            _ => {}
        }
        let to = self.here();
        let moved = self.held().and_then(#[cold] |h| h.as_mut()).is_some_and(#[cold] |h| core::mem::replace(&mut h.1, to) != to);
        if moved && aside {
            self.unfix(false);
        }
        self.dirty |= moved;
        true
    }

    /// 框的第 `row` 行画到 `self.line` 里，整个框高 `height` 行；选中的字反色。
    #[lean]
    pub(super) fn sheet(&mut self, row: u16, height: u16) {
        // 框占满了上面，弹出的提示没有地方画：写在下边框里，盖着按键。正在问要不要删除的，写问的那一句。
        if row + 1 == height
            && self.panel_at.y < 3
            && let asked = self.menu.as_ref().and_then(Menu::question)
            && let Some(t) = asked.as_ref().or(self.toast.as_ref())
        {
            return menu::edge(&self.geo, false, [&t.text, "", "", ""], false, &mut self.line);
        }
        self.lay(row, height);
        // 侧边栏里选着的，由它自己画。
        if !self.aside() && self.holds() {
            let (top, first, n) = self.window();
            if let Some(k) = row.checked_sub(top).filter(#[cold] |&k| (k as usize) < n) {
                let (x, y) = self.part(first + k as usize);
                self.line.over(x, y, REVERSE, 0);
            }
        }
    }

    /// 空闲的时候开着后台面板的一拍：只重画有在跑的那几行，它们左边的盲文接着转。
    #[cold]
    pub(super) fn spin(&mut self) {
        for row in 0..self.panel_at.h {
            if self.panel.as_ref().is_some_and(#[cold] |p| p.turns(row)) {
                self.sheet(row, self.panel_at.h);
                self.scr.line(self.panel_at.y + row, &self.line);
            }
        }
    }

    #[lean]
    fn lay(&mut self, row: u16, height: u16) {
        let step = self.beat(self.busy()).0;
        match (&self.panel, &self.menu) {
            (Some(p), _) => p.draw(&self.geo, row, height, step, &mut self.line),
            (_, Some(m)) => m.draw(&self.geo, row, height, &mut self.line),
            _ => {}
        }
    }

    /// `self.line` 里画着第 `i` 行内容，选中的是它的哪几个字节。左边的指针、右边的边框和边框前面的空白不算。
    #[lean]
    fn part(&mut self, i: usize) -> (usize, usize) {
        let ends = self.held().and_then(#[cold] |h| *h).map(#[cold] |(a, b)| (a.min(b), a.max(b)));
        let (x, y) = chosen(ends, pos(i as u32, 0, 0), &self.line);
        let said = self.line.text.strip_suffix('│').unwrap_or("").trim_end_matches(' ').len();
        (x.min(said), y.min(said))
    }

    /// 复制选中的字：正文里的，不然是框里的；都没有选中的交回 false。
    #[cold]
    pub(super) fn copied(&mut self) -> bool {
        if !self.view.picked() {
            return self.take();
        }
        self.copy(None);
        true
    }

    /// 复制框里选中的字，没有选中的交回 false。滚出去的也抄；窗口窄得折下来的接回去；行末的空格不带，列表里的行首也不带。
    #[lean]
    fn take(&mut self) -> bool {
        if !self.holds() {
            return false;
        }
        if self.aside() {
            self.take_side();
            return true;
        }
        let Some(Some((a, b))) = self.held().map(#[cold] |h| *h) else { return false };
        let (from, to) = ((a.min(b) >> 32) as usize, (a.max(b) >> 32) as usize);
        let ((top, was, _), mut out) = (self.window(), String::new());
        for i in from..=to {
            // 照样画一遍，画成露着的头一行。
            match (&mut self.panel, &mut self.menu) {
                (Some(p), _) => p.peek(&self.core, i),
                (_, Some(m)) => m.sel = i,
                _ => {}
            }
            self.lay(top, self.panel_at.h);
            let (x, y) = self.part(i);
            let said = &self.line.text[x..y];
            let (seam, said) = match (&self.panel, &self.menu) {
                (Some(p), _) => (p.seam(i), said),
                (_, Some(m)) => (m.seam(i), said.trim_ascii_start()),
                _ => ("", said),
            };
            // 开头的空行不要。
            if !out.is_empty() {
                out.push_str(seam);
            }
            out.push_str(said.trim_ascii_end());
        }
        match (&mut self.panel, &mut self.menu) {
            (Some(p), _) => p.peek(&self.core, was),
            (_, Some(m)) => m.sel = was,
            _ => {}
        }
        // 选中的都是空白：剪贴板里原来的留着。
        out.truncate(out.trim_ascii_end().len());
        if !out.is_empty() {
            self.copy(Some(out));
        }
        true
    }
}
