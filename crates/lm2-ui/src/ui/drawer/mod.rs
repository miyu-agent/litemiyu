//! 画提问的抽屉（蓝图 `tui.md`「确认和提问的抽屉」第 2、3 条，样子照旧版的提问面板）：画在输入框里，框往上长；
//! 放不下时问题钉在上面、按键提示钉在下面，中间的选项跟着选中的那一项滚。选项的写法在 `items.rs`，
//! 右边的文字画在 `preview.rs`。

pub(crate) mod field;
mod items;
mod preview;

pub use preview::{Look as PreviewLook, wanted as preview_wanted};

#[cfg(test)]
mod tests;

use crate::ui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::rows::clip;
use crate::caret::Caret;
use crate::drawer::{Drawer, Texts};
use crate::input::pieces;
use crate::theme;

/// 排好的抽屉：每一行、每一行是第几项、选中那一项从第几行起、打字的光标在哪（行、列）。
#[derive(Debug, Default)]
pub struct View {
    /// 每一行。
    pub lines: Vec<Line<'static>>,
    /// 每一行是第几项；不是项的是 `None`。
    pub items: Vec<Option<usize>>,
    /// 选中那一项的第一行、最后一行。
    pub focus: (usize, usize),
    /// 编辑时光标的行、列。
    pub cursor: Option<(usize, u16)>,
    /// 选项前面有几行（谁在问、标签、问题、空行）：放不下时钉在上面。
    pub head: usize,
    /// 前面那几行里放不下时也不裁的几行（以前确认的问题行，2026-10-22：长命令把问题顶没了；现在只有提问，是 0）。
    pub pinned: usize,
    /// 编辑时写字的那一块在哪（`field.rs`）：画的时候记回去，鼠标照它放光标。
    pub field: Option<field::Spot>,
}

impl View {
    fn push(&mut self, line: Line<'static>, item: Option<usize>) {
        self.lines.push(line);
        self.items.push(item);
    }
}

/// 排成的全部行（还没按高度裁）。
/// `vim`：按键模式是 Vim，按键提示写「j/k」（蓝图「按键」表「按键模式」那一行）。
pub fn view(d: &Drawer, texts: &Texts, look: &PreviewLook, width: u16, vim: bool) -> View {
    let mut v = View::default();
    // 子代理问的：第一行暗色写谁在问（Miyu 蓝图「确认和提问的抽屉」第 2 条），放不下时钉在上面。
    if let Some(who) = &d.who {
        let who = texts.asking.replace("{who}", who);
        v.push(
            Line::styled(crate::cells::clip(&who, usize::from(width)), theme::dim()),
            None,
        );
    }
    if d.has_review() {
        v.push(tabs(d, texts), None);
        v.push(Line::default(), None);
    }
    if !d.on_review() {
        head(d, width, &mut v);
        v.push(Line::default(), None);
    }
    v.head = v.lines.len();
    v.focus = (v.head, v.head);
    if d.on_review() {
        items::review(d, texts, width, &mut v);
    } else {
        preview::body(d, texts, look, width, &mut v);
        items::notes(d, texts, width, &mut v);
    }
    v.push(Line::default(), None);
    // 按过一下 `Esc`：这一行换成黄色的「再按一次 Esc 取消」（第 3、5 条）。
    let last = if d.armed.is_some() {
        Line::styled(clip(&texts.cancel_hint, width), theme::warn())
    } else {
        let hint = super::panel::moves(&keys(d, texts), vim);
        Line::styled(clip(&hint, width), theme::dim())
    };
    v.push(last, None);
    v
}

/// 最后一行按键提示：照这一页能做什么写；编辑时只写保存、退出编辑。
fn keys(d: &Drawer, texts: &Texts) -> String {
    if d.editing.is_some() {
        return texts.keys_edit.clone();
    }
    let mut keys = if d.on_review() {
        texts.keys_review.clone()
    } else if d.multiple(d.tab) {
        texts.keys_multi.clone()
    } else {
        texts.keys.clone()
    };
    if d.has_review() {
        keys.push_str(&texts.keys_tabs);
    }
    // 预览放不下：第一项后面插「Ctrl+J/K 滚动预览」。
    if d.command_scrolls() {
        let sep = " · ";
        let at = keys.find(sep).unwrap_or(keys.len());
        keys.insert_str(at, &format!("{sep}{}", texts.keys_scroll_preview));
    }
    keys
}

/// 顶上那一排标签，最后一个是「确认」：当前那个反色，答过的后面加 `✓`，别的暗。
fn tabs(d: &Drawer, texts: &Texts) -> Line<'static> {
    let mut spans = Vec::new();
    for page in 0..=d.pages() {
        if page > 0 {
            spans.push(Span::raw("  "));
        }
        let mut label = if page == d.pages() {
            texts.review_tab.clone()
        } else {
            d.label(page)
        };
        if d.answers.get(page).is_some_and(Option::is_some) {
            label.push_str(&texts.answered_tab);
        }
        if page == d.tab {
            let on = Style::new().add_modifier(Modifier::REVERSED);
            spans.push(Span::styled(format!(" {label} "), on));
        } else {
            spans.push(Span::styled(label, theme::dim()));
        }
    }
    Line::from(spans)
}

/// 问题：加粗、放不下折行。
fn head(d: &Drawer, width: u16, v: &mut View) {
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let title = d
        .question_at(d.tab)
        .map(|q| crate::tabs::printable(q.question.trim()).into_owned())
        .unwrap_or_default();
    for (piece, _) in pieces(&title, width) {
        v.push(Line::styled(piece, bold), None);
    }
}

/// 抽屉要几行：排出来的行数，最多 `max`。
pub fn rows(d: &Drawer, texts: &Texts, look: &PreviewLook, width: u16, max: u16) -> u16 {
    // 写字的地方最多露几行照抽屉能用的高度定，这一帧画的时候照同一个数排（`Drawer::fit_field`）。
    d.fit_field(usize::from(max));
    // 按键提示只有一行，换不换「j/k」行数一样。
    let n = view(d, texts, look, width, false).lines.len();
    u16::try_from(n).unwrap_or(u16::MAX).min(max).max(1)
}

/// 按高度裁：放得下全画。放不下时最后两行（空行、按键提示）钉在下面，问题那几行钉在上面，中间的选项跟着
/// 选中那一项滚（照旧版 `panel_layout`）：选项至少留三行（不超过剩下的一半），问题太长留它的后半截。
/// 矮到四行以下（「窗口小的时候」第 3 条）：先去按键提示上面那一行空行，再去问题，最后去按键提示，选项至少留一行；
/// 问题被裁时不留它后面那行空行。交回裁好的样子，顺手把选项滚到哪记进 `scroll`。
pub fn fit(v: View, height: usize, scroll: &mut usize) -> View {
    let n = v.lines.len();
    if n <= height {
        *scroll = 0;
        return v;
    }
    let tail = 2.min(n - v.head);
    let body_len = n - tail - v.head;
    let foot = match height {
        0 | 1 => 0,
        2 | 3 => 1,
        _ => 2,
    }
    .min(tail);
    let avail = height - foot;
    let reserved = body_len
        .min(3)
        .min(avail / 2)
        .max(body_len.min(1))
        .min(avail);
    let top = v.head.min(avail - reserved);
    let room = avail - top;
    // 问题被裁时，留下的是问题的字，不是它后面那行空行。
    let blank = |k: usize| v.lines[k].width() == 0;
    let head_end = if top < v.head {
        (0..v.head).rev().find(|&k| !blank(k)).map_or(0, |k| k + 1)
    } else {
        v.head
    };
    let (first, last) = (v.focus.0 - v.head, v.focus.1 - v.head);
    let mut start = (*scroll).min(body_len.saturating_sub(room));
    if first < start || last - first >= room {
        start = first;
    } else if last >= start + room {
        start = (last + 1).saturating_sub(room);
    }
    // 在写字：光标那一行一定露着（选中那一项连写字的几行高过能露的、补充写在选项下面的时候）。
    if let Some(row) = v
        .cursor
        .and_then(|(row, _)| row.checked_sub(v.head))
        .filter(|&row| row < body_len)
    {
        if row < start {
            start = row;
        } else if row >= start + room {
            start = (row + 1).saturating_sub(room);
        }
    }
    *scroll = start;
    // 留下的行在原来的第几行：钉住的几行、问题的后半截、选项的一段、按键提示。
    let pinned = v.pinned.min(top);
    let from = head_end.saturating_sub(top - pinned).max(pinned);
    let kept: Vec<usize> = (0..pinned)
        .chain(from..head_end)
        .chain(v.head + start..(v.head + start + room).min(n - tail))
        .chain(n - foot..n)
        .collect();
    let at = |row: usize| kept.iter().position(|&k| k == row);
    let cursor = v.cursor.and_then(|(row, col)| at(row).map(|r| (r, col)));
    // 写字的那一块露出来的几行（裁掉了头几行的从露着的第一行算起）。
    let field = v.field.and_then(|spot| {
        let (r, k) = (spot.row..spot.row + spot.rows).find_map(|k| at(k).map(|r| (r, k)))?;
        let gone = k - spot.row;
        let rows = (k..spot.row + spot.rows)
            .take_while(|&k| at(k).is_some())
            .count();
        Some(field::Spot {
            row: r,
            rows,
            skip: gone,
            ..spot
        })
    });
    View {
        lines: kept.iter().map(|&k| v.lines[k].clone()).collect(),
        items: kept.iter().map(|&k| v.items[k]).collect(),
        focus: v.focus,
        head: top,
        pinned,
        cursor,
        field,
    }
}

/// 抽屉放不下时提问的预览最少露几行。
const PREVIEW_MIN: usize = 3;

/// 画在输入框的字的地方（`area`）；交回每一行是第几项，鼠标照它认。
pub fn draw(
    frame: &mut Frame,
    (area, cut): (Rect, u16),
    d: &mut Drawer,
    texts: &Texts,
    look: &PreviewLook,
    vim: bool,
    caret: &mut Caret,
) -> Vec<Option<usize>> {
    // 选中那一项的预览（`preview.rs`）：排成几行、一次露几行。
    (d.command_rows, d.command_window) = preview::scroll(d, texts, look, area.width);
    let mut v = view(d, texts, look, area.width, vim);
    let over = v.lines.len().saturating_sub(usize::from(area.height));
    if over > 0 && d.command_rows > 0 {
        // 提问的预览太高：少露几行（最少 [`PREVIEW_MIN`] 行，能滚），「下面还有 N 行」照露出来的算（Miyu `3822a27a`：
        // 原来照高度一裁，预览下半截没了也不说）。
        let tight = PreviewLook {
            rows: look.rows.saturating_sub(over).max(PREVIEW_MIN),
            ..look.clone()
        };
        (d.command_rows, d.command_window) = preview::scroll(d, texts, &tight, area.width);
        v = view(d, texts, &tight, area.width, vim);
    }
    // 往下滑着的（`cut` 是底下裁掉几行）：照整个的高排，只画上面露出来的那几行。
    let mut v = fit(v, usize::from(area.height + cut), &mut d.scroll);
    let shown = usize::from(area.height);
    v.lines.truncate(shown);
    v.items.truncate(shown);
    // 写字的那一块画在屏幕上哪里：记回去，下一帧照它少滚，鼠标照它放光标（往下滑着、底下裁掉的几行不算）。
    if let (Some(spot), Some(f)) = (v.field, d.field_mut()) {
        let rows = spot.rows.min(shown.saturating_sub(spot.row));
        let place = Rect::new(
            area.x + spot.col,
            area.y + u16::try_from(spot.row).unwrap_or(u16::MAX),
            spot.width,
            u16::try_from(rows).unwrap_or(0),
        );
        f.place(place, spot.top, spot.skip);
    }
    if let Some((row, col)) = v.cursor.filter(|(row, _)| *row < shown) {
        let x = area.x + col.min(area.width.saturating_sub(1));
        caret.put(
            Position::new(x, area.y + u16::try_from(row).unwrap_or(0)),
            true,
        );
    }
    frame.render_widget(Paragraph::new(v.lines), area);
    v.items
}
