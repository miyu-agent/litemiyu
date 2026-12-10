//! 开头里选项行放不下时折行（2026-11-30 帮手一百零五，已知没修的第三条；从 `content.rs` 分出来，500 行的门禁）。

use ratatui::text::Span;

/// 几截带样子的字照 `width` 列折成几行（照正文的折行规则，`input::wrap_words`），每一截保留自己的样子；折下来的行首的空格去掉。
#[optimize(size)]
pub fn wrapped(spans: &[Span<'static>], width: u16) -> Vec<Vec<Span<'static>>> {
    let text: String = spans.iter().map(|s| s.content.as_ref()).collect();
    let mut bounds = Vec::new();
    let mut at = 0;
    for span in spans {
        bounds.push((at, at + span.content.len(), span.style));
        at += span.content.len();
    }
    let lines = crate::input::wrap_words(&text, width);
    lines
        .iter()
        .enumerate()
        .map(|(n, line)| {
            let slice = &text[line.start..line.end];
            let lead = if n > 0 {
                slice.len() - slice.trim_start().len()
            } else {
                0
            };
            let start = line.start + lead;
            let end = line.start + slice.trim_end().len().max(lead);
            bounds
                .iter()
                .filter_map(|&(from, to, style)| {
                    let (from, to) = (from.max(start), to.min(end));
                    (from < to).then(|| Span::styled(text[from..to].to_string(), style))
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use ratatui::style::{Modifier, Style};
    use ratatui::text::Span;

    use super::wrapped;

    #[test]
    fn each_piece_keeps_its_style_and_wrapped_rows_lose_their_leading_spaces() {
        let dim = Style::new().add_modifier(Modifier::ITALIC);
        let spans = vec![
            Span::raw("新建自定义预设"),
            Span::styled("  填写名称并选择功能，建好以后设为默认预设🐚", dim),
        ];
        let rows = wrapped(&spans, 20);
        let text: Vec<String> = rows
            .iter()
            .map(|row| row.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        assert_eq!(
            text.concat().replace(' ', ""),
            "新建自定义预设填写名称并选择功能，建好以后设为默认预设🐚"
        );
        for row in &text {
            assert!(
                unicode_width::UnicodeWidthStr::width(row.as_str()) <= 20,
                "{row}"
            );
            assert!(!row.starts_with(' '), "{row}");
        }
        assert_eq!(rows[0][0].style, Style::new());
        assert_eq!(rows.last().unwrap().last().unwrap().style, dim);
    }
}
