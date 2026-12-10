//! 画选择窗、编辑窗、勾选窗（Miyu 终端 `ui/floating.rs` 的 `choose`、`ui/settings/more_popups.rs` 的 `line`、
//! `dialog_popups.rs` 的 `ticks`，蓝图「配置页」第 33、34、47a 条）：盖在整屏正中，背后调暗；浅一档的底、不画边框，标题
//! 强调色加粗，一个选项一行（选中的那一行铺底、左边竖条，现在的值不另加记号），编辑窗一行字（遮住的写成点），填错的红字写在
//! 窗里；问一句的窗（恢复默认）一排按钮；按键提示写在窗里最下面。

use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::floating::{self, Lines, fit};
use crate::settings::texts::Texts;
use crate::settings::{Hits, Popup, Window};
use crate::theme;
use crate::ui::frame::Frame;

/// 窗多宽、最高占几成（Miyu `layout.json` 的 `popup_wide`、`popup_width`、`popup_height_percent`）：问一句的窗 66，选择窗、
/// 编辑窗、勾选窗 78（Miyu `ui/settings/popup.rs` 的 `wide`）。
const WIDTH: u16 = 66;
pub(super) const WIDE: u16 = 78;
pub(super) const HEIGHT_PERCENT: u16 = 86;
/// 写几行字的窗最多露几行字。
const SHEET_ROWS: usize = 10;

/// 整屏调暗，在正中画 `popup`；编辑窗交回光标的位置。`_area` 是配置界面那一块（窗照整屏摆，同 Miyu）。`vim`：按键模式是
/// Vim（[`lines`]）。
#[optimize(size)]
pub fn draw(
    frame: &mut Frame,
    _area: Rect,
    (popup, hits): (&Popup, &Hits),
    (texts, vim): (&Texts, bool),
) -> Option<Position> {
    // 写几行字的窗：照 Miyu 引导的大编辑浮窗画（`opening/popup.rs` 的 `sheet`），按键提示照这个窗的几个键连成一行。
    if let Window::Sheet(sheet) = &popup.window {
        let hint = texts
            .key_hints
            .sheet
            .iter()
            .map(|[key, does]| format!("{key} {does}"))
            .collect::<Vec<_>>()
            .join(" · ");
        return super::opening::sheet(frame, sheet, &hint);
    }
    let area = frame.area();
    frame
        .buffer_mut()
        .set_style(area, Style::new().add_modifier(Modifier::DIM));
    let wide = !matches!(popup.window, Window::Confirm(_));
    let width = if wide { WIDE } else { WIDTH }.min(area.width.saturating_sub(2));
    let max_height = (area.height * HEIGHT_PERCENT / 100).max(6).min(area.height);
    let lines = lines(popup, texts, width, vim);
    floating::centered(frame, area, (width, max_height), &lines, hits)
}

/// 窗里的一行行（`width` 是窗宽）。按键模式是 Vim（`vim`）时按键提示里的「↑/↓」写成「j/k」（`hint_keys.rs`，同开头最下面
/// 那一行、对话里各框的下边框；几种窗都认 `j` `k`，`settings/popup.rs`）：第二十六趟验收时报的，窗里写「↑/↓ 选择」、屏幕底下
/// 写「j/k 选择」。Miyu 的窗里也照写「↑/↓」，没换，这一处照 Miyu 别处的规矩统一。
#[optimize(size)]
fn lines(popup: &Popup, texts: &Texts, width: u16, vim: bool) -> Lines {
    let room = usize::from(width.saturating_sub(6));
    let mut lines = Lines::default();
    match &popup.window {
        Window::Choose(choose) => {
            lines.title(choose.title.clone(), String::new());
            for (i, name) in choose.names.iter().enumerate() {
                let name = fit(name, room);
                lines.row(Line::from(Span::raw(format!("  {name}"))), i == choose.at);
            }
            lines.hints.clone_from(&texts.key_hints.choose);
        }
        Window::Confirm(confirm) => {
            lines.title(confirm.title.clone(), String::new());
            for line in &confirm.lines {
                lines.plain(Line::styled(line.clone(), theme::dim()));
            }
            lines.buttons.clone_from(&confirm.buttons);
            lines.button = Some(confirm.at);
            lines.hints.clone_from(&texts.models.popup_hints[3]);
        }
        Window::Edit(edit) => {
            lines.title(edit.title.clone(), String::new());
            let shown = edit.shown();
            let before: String = shown.chars().take(edit.cursor).collect();
            lines.caret = Some((0, 2 + u16::try_from(before.width()).unwrap_or(u16::MAX)));
            lines.row(Line::raw(format!("  {shown}")), true);
            lines.error.clone_from(&edit.error);
            lines.hints.clone_from(&texts.key_hints.edit);
        }
        // 写几行字的窗（「具体描述」）：同抽屉里写字的地方，软换行，最多露 10 行，光标那一行一定露着。
        Window::Sheet(sheet) => {
            lines.title(sheet.title.clone(), String::new());
            let wrap = width.saturating_sub(6).max(1);
            let rows = crate::ui::drawer::field::rows(&sheet.field, wrap, SHEET_ROWS, "");
            let (row, col) = rows.cursor;
            lines.caret = Some((row, col.saturating_add(2)));
            for (i, spans) in rows.lines.into_iter().enumerate() {
                let mut line = vec![Span::raw("  ")];
                line.extend(spans);
                lines.row(Line::from(line), i == row);
            }
            lines.hints.clone_from(&texts.key_hints.sheet);
        }
    }
    for hint in &mut lines.hints {
        for part in hint.iter_mut() {
            *part = crate::ui::hint_keys::vim(part, vim);
        }
    }
    lines
}
