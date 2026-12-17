//! 写字的那几行（2026-11-27 项目主人：光标挪不了、换行看不出来、长的只留末尾一截）：照输入框的画法画 [`Field`]（粘贴块、选区的
//! 样子同输入框，`ui/input_box.rs` 的 `styled_line`），放不下的软换行，长高到上限以后在里面滚，光标所在的那一行一定露着；空的写
//! 暗色的提示。设置页的填写窗用（原来也画提问的抽屉里写字的地方，CT-3b 随 `ask_user` 删了抽屉）。

use ratatui::text::Span;

use crate::input::Field;
use crate::theme;

/// 排好的写字处：每一行的字（不带前面的缩进）、光标在第几行第几列（从这一块的第一行、字的第一列数）。
pub struct Rows {
    /// 每一行。
    pub lines: Vec<Vec<Span<'static>>>,
    /// 光标。
    pub cursor: (usize, u16),
}

/// 照 `width` 列折、最多露 `cap` 行排好 `field`；空的写暗色的 `hint`（截到 `width` 列）。
pub fn rows(field: &Field, width: u16, cap: usize, hint: &str) -> Rows {
    if field.text().is_empty() {
        let hint = crate::cells::clip(hint, usize::from(width));
        let lines = vec![if hint.is_empty() {
            Vec::new()
        } else {
            vec![Span::styled(hint, theme::dim())]
        }];
        return Rows {
            lines,
            cursor: (0, 0),
        };
    }
    let shown = field.shown(width, cap);
    let editor = field.editor();
    let blocks = editor.blocks();
    let lines = shown
        .lines
        .iter()
        .map(|l| {
            crate::ui::input_box::styled_line(editor.text(), *l, editor.selection(), &blocks, None)
                .spans
                .into_iter()
                .map(|s| Span::styled(s.content.into_owned(), s.style))
                .collect()
        })
        .collect();
    let (row, col) = shown.cursor;
    Rows {
        lines,
        cursor: (row, u16::try_from(col).unwrap_or(u16::MAX)),
    }
}
