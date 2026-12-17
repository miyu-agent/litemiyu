//! 正文区的视口和鼠标：滚到哪了、悬在哪、选了哪一段、点了哪一行。
//!
//! - 没滚过时跟着最新的走；滚过以后钉在那里，新来的字不会把看着的地方挤走。
//! - 点开、收起时，被点的那一行留在原来的屏幕位置，展开的内容往下长（设计稿「思考的输出」）。
//! - 拖着选字，松开复制并留着选区，Ctrl+C 仍可复制；复制的字不带行首的竖线和缩进（`13-终端界面.md` 第六节）。

use std::collections::HashSet;

use crate::term::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::ui::row_cache::Rows;
use crate::ui::rows::Target;

/// 滚轮一格翻几行。
const WHEEL: usize = 3;

/// 选区的一头：第几行（全部行里的）、正文区里第几列。
pub type Point = (usize, u16);

/// 鼠标在正文上做完一件事以后，要外面做的。
#[derive(Debug, PartialEq, Eq)]
pub enum BodyAction {
    /// 什么都不用做。
    None,
    /// 选区完成，请外面复制已展开的原文。
    Copy(String),
    /// 展开或收起这一样。
    Toggle(Target),
    /// 用系统的打开方式开这个地址。
    Open(String),
}

/// 正文区的状态。
#[derive(Debug, Default)]
pub struct BodyView {
    /// 第一行露出的是第几行；`None` 是跟着最新的。
    pub top: Option<usize>,
    /// 下一帧要把这一样的第一行放在屏幕的这一行（点开、收起时不让它跳）。
    pub anchor: Option<(Target, u16)>,
    /// 鼠标悬在哪一样上。
    pub hover: Option<Target>,
    /// 鼠标悬在哪个链接上。
    pub hover_link: Option<String>,
    /// 上一帧第一行露出的是第几行。
    pub first: usize,
    /// `/jump` 跳到的那一条（条目编号）和亮到几时：它的竖线亮一下（「跳到说过的话」第 3 条）。
    pub flash: Option<(u64, std::time::Instant)>,
    /// `/jump` 跳到刚读回来的一条（条目编号、亮到几时）：画的那一帧排好了它的行再跳（`app/jump.rs`）。
    pub goto: Option<(u64, std::time::Instant)>,
    /// 按过 Ctrl+L：清屏那一刻一共有几行。最底下至少滚到这里，所以清过的视口是空的，往回滚内容还在。
    pub cleared_at: Option<usize>,
    /// 跟着最新的时，视口底边至少露到第几行（不含）：只往下走、不往回退，内容变短时看着的行不掉下来；
    /// 记底边不记第一行，视口变高变矮时贴着底边走，不留空白（`tui.md`「正文」第 1 条）。
    pub floor_end: usize,
    /// 下一帧视口长高（一轮结束，运行状态行那一块收起）时不往下落，见 [`BodyView::hold`]。
    pub hold: bool,
    /// 这一轮还在跑（画之前由正文区填上）：中途收起的一段（后面插进了答问题这类信息）不留空档，见 `ui/body.rs` 的
    /// `shrunk_for_insert`（Miyu `f45126c5`，发版前 check 45）。
    pub live: bool,
    /// 还算在看的那段正文：编号、第一行是第几行。画之前由正文区填上；长过视口时停在它的开头（`tui.md`「正文」第 1 条）。
    pub reading: Option<(u64, usize)>,
    /// 上一帧最新的那段回答（在写的、写完了后面只有收尾那一行的）：编号、第一行是第几行。写完了的那段，上一帧开头还露着
    /// 才算在看：后到的图、卡片把它撑高时停住，一口气整段到的、补发来的照旧跟着最新的。
    pub latest: Option<(u64, usize)>,
    /// 上一帧最新那段回答占几行、当时正文多宽（行排齐了的帧才记）：写完了的那段只有比上一帧长了（同一个宽度下）才算撑高，
    /// 只是重画了一帧（改窗口大小、读回放掉的段、计时器）、窗口变宽变窄重折的，不算（2026-11-30 帮手九十六）。
    pub latest_rows: Option<(u16, usize)>,
    /// 已经停过的那段正文的编号：一段只停一次，人滚回底以后不再停。
    pub paused: Option<u64>,
    /// 现在钉着的地方是替人停的（不是人滚的）：她开始下一步时放开，见 [`BodyView::resume`]。
    pub auto: bool,
    /// 最后一次跟着最新的时一共有几行：离开底部以后多出来的，回到底部的按钮变成强调色（`ui/bottom_button.rs`）。
    pub seen_end: usize,
    /// 上一帧的全部行（引用按条缓存的那一份，不复制）。
    pub rows: Rows,
    /// 上一帧正文区的位置。
    pub area: Rect,
    /// 选中的一段，两头照拖的先后；画和复制时再排前后。
    pub select: Option<(Point, Point)>,
    /// 按下左键的地方；松开时没拖过就算点了一下。
    press: Option<Point>,
    /// 指针停在滚动条那一列上（`scrollbar.rs`）：滚动条露出来、指针变手。平时藏着（2026-10-23 项目主人）。
    pub bar_hover: bool,
    /// 滚动条在哪一列：正文这一栏最右边，贴着侧边栏的竖线、没有侧边栏的贴着窗口右边（2026-10-23 项目主人：原来贴着输入框
    /// 右边，不合理）；还没画过的照正文区最右一列。
    pub bar_x: Option<u16>,
    /// 正抓着滚动条拖：抓的是滑块往下第几格（带小数）。
    bar_grab: Option<f64>,
    /// 这一个鼠标事件按像素算的第几行（带小数，`pixel_mouse.rs`）；按格报的是 `None`，照那一格当中算。
    pub pixel_y: Option<f64>,
    /// 上一帧正文的字多宽（不含缩进、两格槽）：放掉一段时照它估行数（`app/window.rs`）。
    pub text_width: u16,
    /// 上一帧时正文放掉、读回过几次（`Transcript::reshaped`）。
    pub reshaped: u64,
    /// 最后一次看见的已有内容在空档（还没读回的段）的哪一边：整屏都是空档时读回以后照这一边找回视口（`ui/body.rs`）。
    pub seen_side: Side,
}

/// 空档的哪一边。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// 上面（视口顶上露着正文、往下翻进空档的；翻到了第 0 行的）。
    #[default]
    Above,
    /// 下面（往上翻进空档、视口底下露着空档下面那一条的）。
    Below,
}

impl BodyView {
    /// 处理一个落在正文区上（或者从正文区开始拖）的鼠标事件。
    pub fn mouse(&mut self, event: MouseEvent) -> BodyAction {
        if self.bar_mouse(event) {
            return BodyAction::None;
        }
        let at = self.point(event.column, event.row);
        match event.kind {
            MouseEventKind::Moved => {
                self.hover = at.and_then(|(r, _)| self.rows.get(r)?.target());
                self.hover_link = at.and_then(|p| self.link_at(p));
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.press = at;
                self.select = None;
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                // 拖出正文区的上下边，跟着滚一行。
                if event.row < self.area.y {
                    self.scroll_to(self.first.saturating_sub(1));
                } else if event.row >= self.area.bottom() {
                    self.scroll_to(self.first + 1);
                }
                if let (Some(press), Some(head)) =
                    (self.press, self.clamped(event.column, event.row))
                {
                    self.select = Some((press, head)).filter(|(a, b)| a != b);
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                let press = self.press.take();
                // 拖过的：松开复制原文，保留选区；空白和装饰不覆盖剪贴板。
                if press.is_some() && self.select.is_some() {
                    let text = self.selected_text();
                    return if text.is_empty() {
                        BodyAction::None
                    } else {
                        BodyAction::Copy(text)
                    };
                }
                // 点在链接上：开它，不展开收起。
                if let Some(url) = press.and_then(|p| self.link_at(p)) {
                    return BodyAction::Open(url);
                }
                let target = press.and_then(|(r, c)| self.target_at(r, c));
                if let Some(target) = target {
                    // 这一样的第一行在屏幕上的位置；滚出上边的，算在第一行。
                    let above = self.first_row_of(target).saturating_sub(self.first);
                    let y = self.area.y + u16::try_from(above).unwrap_or(0);
                    self.anchor = Some((target, y));
                    return BodyAction::Toggle(target);
                }
            }
            MouseEventKind::ScrollUp => self.scroll_by(true, WHEEL),
            MouseEventKind::ScrollDown => self.scroll_by(false, WHEEL),
            _ => {}
        }
        BodyAction::None
    }

    /// 选中的字：不带行首的槽和引子；折下来的行接回上一行，只在原文换行的地方换行；布局行尾空白去掉，展开原文的空白保留。
    pub fn selected_text(&self) -> String {
        let Some((a, b)) = self.select else {
            return String::new();
        };
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        // 每行记住最后一次展开的原文到哪里，不能把原文末尾的空格、换行当布局空白删掉。
        let mut lines: Vec<(String, usize)> = Vec::new();
        let mut copied = HashSet::new();
        for r in start.0..=end.0 {
            let Some(row) = self.rows.get(r).filter(|row| row.copy()) else {
                continue;
            };
            let from = if r == start.0 { start.1 } else { 0 };
            let to = if r == end.0 { end.1 + 1 } else { u16::MAX };
            let from = from.saturating_sub(row.content_x());
            let to = to.saturating_sub(row.content_x());
            let mut piece = String::new();
            let mut protected = 0;
            let mut at = from;
            for block in row.copy_blocks() {
                let (s, e) = block.cols;
                if from >= e || to <= s {
                    continue;
                }
                piece.push_str(&slice(row.plain(), at, s.max(at)));
                if copied.insert(block.id) {
                    piece.push_str(&block.text);
                    protected = piece.len();
                }
                at = e.min(to);
            }
            piece.push_str(&slice(row.plain(), at, to));
            match lines.last_mut() {
                Some((last, end)) if row.joined() => {
                    if protected > 0 {
                        *end = last.len() + protected;
                    }
                    last.push_str(&piece);
                }
                _ => lines.push((piece, protected)),
            }
        }
        lines
            .iter()
            .map(|(line, end)| format!("{}{}", &line[..*end], line[*end..].trim_end()))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// 第 `row` 行里选中的列 `[起, 止)`，正文区里的列；这一行没选中是 `None`。
    pub fn selected_cols(&self, row: usize) -> Option<(u16, u16)> {
        let (a, b) = self.select?;
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        if row < start.0 || row > end.0 {
            return None;
        }
        let content_x = self.rows.get(row)?.content_x();
        let from = if row == start.0 { start.1 } else { 0 }.max(content_x);
        let to = if row == end.0 {
            end.1 + 1
        } else {
            self.area.width
        };
        (from < to).then_some((from, to))
    }

    /// 发出一句话、执行一条命令时：滚上去看过的回到最底下、跟着最新的。不动 `floor_end`：本来就跟着的照旧只往下走，
    /// 不因为发了一句话往回跳（撤销后底下空着的那一截，由新的字填上）。
    ///
    /// 往上（`up`）、往下滚 `n` 行（滚轮、`PgUp` `PgDn`）。已经在最底下的往下滚不动（原来还把滑下去的提问抽屉滑回来，
    /// 2026-12-14 随 `ask_user` 删了，CT-3b）。
    pub(super) fn scroll_by(&mut self, up: bool, n: usize) {
        if up {
            if n > 0 {
                self.scroll_to(self.first.saturating_sub(n));
            }
        } else if self.top.is_some() {
            self.scroll_to(self.first + n);
        }
    }

    /// 最新那段回答记成停过：人要回到最底下，下一帧不再把它停回开头（2026-11-30 帮手九十六：往上翻过最新那段的开头再按
    /// Ctrl+End，原来照「上一帧开头露着」又停回它的开头）。
    pub fn follow(&mut self) {
        self.top = None;
        self.auto = false;
        self.seen_latest();
    }

    /// 最新那段回答已经看过了（人回到了最底下、清了屏）：不再替人停在它的开头。
    pub(crate) fn seen_latest(&mut self) {
        if let Some((id, _)) = self.latest {
            self.paused = Some(id);
        }
    }

    /// `/jump`：第 `row` 行顶到视口第一行，停在那里不跟着新的字走（和 `PgUp` 翻上去一样）；条目 `id` 的竖线亮到
    /// `until`（「跳到说过的话」第 3 条）。
    pub fn jump_to(&mut self, row: usize, id: u64, until: std::time::Instant) {
        self.scroll_to(row);
        self.flash = Some((id, until));
    }

    /// 她开始下一步（思考、调工具）：长正文替人停着的，回到最底下接着跟；人自己滚上去的不动（`tui.md`「正文」第 1 条）。
    pub fn resume(&mut self) {
        if self.auto {
            self.follow();
        }
    }

    pub fn settle(&mut self) {
        self.floor_end = 0;
    }

    /// 一轮结束、开着「限制工具时间线滚动区域」：运行状态行那一块收起、视口长高的那几行空着，
    /// 不贴着底边往下落，顶出屏幕的行不回来（`tui.md`「正文」第 1 条）。只管下一帧。
    pub fn hold(&mut self) {
        self.hold = true;
    }

    /// 换了一份正文（切会话、开旧会话、切进子会话）用的新视口：只照旧留正文区的大小、字宽（读的时候照它定留几屏），
    /// 别的都是新的。不能拿 [`BodyView::clear`] 顶：它照上一份正文排出来的行数记清屏那一行，换上来的短的整块落在那一行上面，
    /// 一行都看不见。
    pub fn fresh(&self) -> BodyView {
        BodyView {
            area: self.area,
            text_width: self.text_width,
            ..BodyView::default()
        }
    }

    /// Ctrl+L：把视口顶空，往回滚内容还在（照旧版）。新的字从空着的视口顶上往下长：
    /// 清屏那一行就是新的顶（画的时候照 `cleared_at` 定），不用再记底边。
    pub fn clear(&mut self) {
        self.top = None;
        self.floor_end = 0;
        // 末尾转着的那几行不算（等第一个字时有，过一会儿就没了）：算进去的话，后来的字落在新的一屏外面，整块空白
        // （2026-10-15，`/clear` 开轮和清空之间画过一帧时）。
        self.cleared_at = Some(self.rows.content_len());
        // 清掉的就是看过的：最新那段回答记成停过，不再「停在开头」把它拉回来（2026-10-16 项目主人报：回答一屏放得下、
        // 没停过时，第一下 Ctrl+L 被停回回答的开头，回答和收尾行留着，再按一次才清干净）。
        self.seen_latest();
    }

    /// PgUp、PgDn：往上、往下翻半屏（`tui.md`「按键」）。翻到底由画的时候改回跟着最新的。
    pub fn page(&mut self, down: bool) {
        let step = usize::from((self.area.height / 2).max(1));
        self.scroll_by(!down, step);
    }

    /// 这一帧的滚动条：内容放不下才有，画在正文区最右一列。
    pub fn bar(&self) -> Option<crate::scrollbar::Bar> {
        crate::scrollbar::Bar::new(self.rows.len(), self.area.height, self.first)
    }

    /// 正抓着滚动条拖（滑块照粗的画）。
    pub fn bar_held(&self) -> bool {
        self.bar_grab.is_some()
    }

    /// 滚动条那一列的鼠标（2026-10-22 项目主人照 Pi 要的：能拖、能点）：悬停变粗；按在滑块上拖着滚，按在轨道别处滑块
    /// 中间跳过去、接着能拖；松开放手。拿了交回 `true`，别的照正文办。
    fn bar_mouse(&mut self, event: MouseEvent) -> bool {
        let bar = self.bar();
        let a = self.area;
        let on = bar.is_some() && self.on_bar_column(event.column, event.row);
        // 正文区高 0、又不在第 0 行时下界大于上界：`clamp` 断言失败（审计第一批第 7 条）。上界至少是下界。
        let y = event.row.clamp(a.y, a.bottom().saturating_sub(1).max(a.y)) - a.y;
        // 带小数的第几行：按像素报的照像素，按格报的照那一格当中。
        let yf = self
            .pixel_y
            .take()
            .map_or(f64::from(y) + 0.5, |py| py - f64::from(a.y));
        match (event.kind, bar) {
            (MouseEventKind::Moved, _) => {
                self.bar_hover = on;
                on
            }
            (MouseEventKind::Down(MouseButton::Left), Some(bar)) if on => {
                let grab = if bar.holds(y) {
                    yf - bar.start
                } else {
                    bar.len / 2.0
                };
                self.bar_grab = Some(grab);
                self.scroll_to(bar.first_at(yf, grab));
                true
            }
            (MouseEventKind::Drag(MouseButton::Left), Some(bar)) if self.bar_grab.is_some() => {
                self.scroll_to(bar.first_at(yf, self.bar_grab.unwrap_or(0.0)));
                true
            }
            (MouseEventKind::Up(MouseButton::Left), _) if self.bar_grab.is_some() => {
                self.bar_grab = None;
                true
            }
            _ => false,
        }
    }

    /// 滚动条在第几列。
    pub fn bar_column(&self) -> u16 {
        self.bar_x
            .unwrap_or_else(|| self.area.right().saturating_sub(1))
    }

    /// `(x, y)` 落在滚动条那一列、正文的那几行上（正文区外面那一列的鼠标也归正文，`app/mouse.rs`）。
    pub fn on_bar_column(&self, x: u16, y: u16) -> bool {
        x == self.bar_column() && (self.area.y..self.area.bottom()).contains(&y)
    }

    fn scroll_to(&mut self, first: usize) {
        self.top = Some(first);
        self.auto = false;
    }

    /// 点在第 `r` 行第 `col` 列开关什么：字右边的空白（没有字的行整行）照 `blank`，别的照 `target`（「时间线」第 17a 条）。
    pub(crate) fn target_at(&self, r: usize, col: u16) -> Option<Target> {
        let row = self.rows.get(r)?;
        let text =
            u16::try_from(UnicodeWidthStr::width(row.plain().trim_end())).unwrap_or(u16::MAX);
        let blank = row.plain().trim().is_empty() || col >= row.content_x().saturating_add(text);
        match row.blank() {
            Some(target) if blank => Some(target),
            _ => row.target(),
        }
    }

    /// 这一格上的链接。
    /// 画完一帧的行以后，照指针 `pointer` 现在的位置重认悬停着的链接（MD-1）：滚轮滚过、流着的字把内容挤走以后，指针下面
    /// 可能已经不是那个链接了，底栏的地址、下划线跟着换成现在下面的那个，或者收掉。没悬停着链接的不认（指针不动时不新认出
    /// 链接，等下一次移动）。只在画帧时做，不加定时器。
    pub fn rehover(&mut self, pointer: Option<Position>) {
        if self.hover_link.is_none() {
            return;
        }
        self.hover_link = pointer
            .and_then(|p| self.point(p.x, p.y))
            .and_then(|at| self.link_at(at));
    }

    /// 指针 `pointer` 下面那一行是哪一条正文的（编号）；不在正文区里的是 `None`。
    pub fn entry_under(&self, pointer: Option<Position>) -> Option<u64> {
        let (r, _) = pointer.and_then(|p| self.point(p.x, p.y))?;
        self.rows.entry_at(r)
    }

    pub(crate) fn link_at(&self, (r, col): Point) -> Option<String> {
        let row = self.rows.get(r)?;
        let x = col.checked_sub(row.content_x())?;
        row.links()
            .find(|(from, to, _)| (*from..*to).contains(&x))
            .map(|(_, _, url)| url.to_string())
    }

    fn first_row_of(&self, target: Target) -> usize {
        self.rows
            .iter()
            .position(|r| r.target() == Some(target))
            .unwrap_or(self.first)
    }

    /// 屏幕坐标对应的行和列；不在正文区里的是 `None`。
    fn point(&self, column: u16, row: u16) -> Option<Point> {
        let a = self.area;
        let inside = column >= a.x && column < a.right() && row >= a.y && row < a.bottom();
        inside
            .then(|| (self.first + usize::from(row - a.y), column - a.x))
            .filter(|(r, _)| *r < self.rows.len())
    }

    /// 同上，出了正文区的贴到最近的边上（拖选时用）。
    fn clamped(&self, column: u16, row: u16) -> Option<Point> {
        let a = self.area;
        if a.height == 0 || self.rows.is_empty() {
            return None;
        }
        let row = row.clamp(a.y, a.bottom() - 1);
        let column = column.clamp(a.x, a.right().saturating_sub(1).max(a.x));
        let r = (self.first + usize::from(row - a.y)).min(self.rows.len() - 1);
        Some((r, column - a.x))
    }
}

/// 一行字里第 `[from, to)` 列的那一段，按显示宽度；宽字只要起点落在里面就算。照字素簇算列，和排版、画面一样
/// （review C2，2026-10-11：原来逐字符算，`⚠️`、带 ZWJ 的 emoji 算窄了，后面复制出来的字错位）。
pub(crate) fn slice(text: &str, from: u16, to: u16) -> String {
    let mut col = 0u16;
    let mut out = String::new();
    for g in text.graphemes(true) {
        if col >= from && col < to {
            out.push_str(g);
        }
        col = col.saturating_add(u16::try_from(g.width()).unwrap_or(0));
    }
    out
}

#[cfg(test)]
mod tests;
