//! 回答了提问（蓝图 `tui.md`「确认和提问的抽屉」第 6 条，2026-10-26 项目主人定）：不进时间线，照你说的话的样子画——左边
//! 一根暗色竖线、上下各一行空竖线（同别处来的话）；第一行暗色「你回答了 N 个问题」，下面每一问先是问题的原文（暗色），再是
//! 「→ 回答」（照常的颜色，自己写的话有几行写几行、和第一行的字对齐，补充的话接在后面；DR-2，2026-12-07 项目主人：
//! 「提问，选择了回答之后显示的不是问题和回答」）。哪几行是回答照 `answered_line` 打头的那一截认（`drawer/report.rs`）。

use ratatui::style::Style;
use ratatui::text::Span;

use super::rows::{Ctx, Row};
use crate::input::wrap_words;
use crate::theme;
use crate::transcript::Entry;

/// 排成的行：第一行是那一句「你回答了 N 个问题」，下面一道一行（`app/asking.rs` 的 `write` 写好的字）。
pub fn rows(entry: &Entry, ctx: &Ctx) -> Vec<Row> {
    let bar = Span::styled(ctx.config.layout.user_bar.clone(), theme::dim());
    let mut out = vec![ctx.row(bar.clone(), Vec::new())];
    let lead = crate::drawer::answer_lead(&ctx.config.text().drawer);
    let indent = " ".repeat(unicode_width::UnicodeWidthStr::width(lead.as_str()));
    let mut answering = false;
    for (i, line) in entry.text.trim_matches('\n').split('\n').enumerate() {
        // 几问之间的空行：一根空竖线。
        if line.is_empty() {
            answering = false;
            out.push(ctx.row(bar.clone(), Vec::new()));
            continue;
        }
        // 回答：打头是「→ 」的，和它下面缩进的那几行；别的（头一行、问题）暗色。
        answering = i > 0
            && ((!lead.is_empty() && line.starts_with(lead.as_str()))
                || (answering && !indent.is_empty() && line.starts_with(indent.as_str())));
        let style = if answering {
            Style::new()
        } else {
            theme::dim()
        };
        // 回答折下来的行也和「→」后面的字对齐：打头那一截（「→ 」或者缩进）单拿出来，后面的字照剩下的宽度折。
        let (head, body) = match answering {
            true if line.starts_with(lead.as_str()) => line.split_at(lead.len()),
            true => line.split_at(indent.len()),
            false => ("", line),
        };
        let room = ctx
            .width
            .saturating_sub(u16::try_from(indent.len()).unwrap_or(0))
            .max(1);
        let room = if answering { room } else { ctx.width.max(1) };
        let mut first = true;
        for piece in wrap_words(body, room) {
            let text = body[piece.start..piece.end].trim_end_matches('\n');
            let lead_text = match (answering, first) {
                (false, _) => String::new(),
                (true, true) => head.to_string(),
                (true, false) => indent.clone(),
            };
            let mut row = ctx.row(
                bar.clone(),
                vec![Span::styled(format!("{lead_text}{text}"), style)],
            );
            row.joined = !std::mem::take(&mut first);
            out.push(row);
        }
    }
    out.push(ctx.row(bar, Vec::new()));
    out
}

#[cfg(test)]
mod tests {
    use ratatui::style::Style;

    use super::rows;
    use crate::theme;
    use crate::transcript::{Entry, Kind};
    use crate::ui::test_support::Fixture;

    /// DR-2：每一问是问题的原文（暗色）和下面的「→ 回答」（照常的颜色）；自己写的话分行、和第一行的字对齐；上下各一行空竖线。
    #[test]
    fn answers_show_each_question_and_its_answer() {
        let f = Fixture::new();
        let entry = Entry::new(
            1,
            Kind::Answered,
            "你回答了 2 个问题\n「提问用 ask_user 工具」这条规则要写进长期记忆吗？\n→ 不写\n\n用哪个库？😀\n→ serde、第一行\n  第二行（补充：要快）".into(),
        );
        let got = rows(&entry, &f.ctx());
        let text: Vec<String> = got.iter().map(|r| r.line.to_string()).collect();
        let bar = f.config.layout.user_bar.trim_end();
        assert_eq!(text.first().map(|t| t.trim()), Some(bar), "{text:?}");
        assert_eq!(text.last().map(|t| t.trim()), Some(bar), "{text:?}");
        let at = |needle: &str| {
            text.iter()
                .position(|t| t.contains(needle))
                .unwrap_or_else(|| panic!("没有 {needle}：{text:?}"))
        };
        let style = |row: usize| got[row].line.spans.last().map(|s| s.style);
        assert_eq!(
            style(at("你回答了 2 个问题")),
            Some(theme::dim()),
            "头一行暗色"
        );
        assert_eq!(
            style(at("这条规则要写进长期记忆吗？")),
            Some(theme::dim()),
            "问题暗色"
        );
        assert_eq!(style(at("→ 不写")), Some(Style::new()), "回答照常的颜色");
        let second_question = at("用哪个库？😀");
        assert_eq!(style(second_question), Some(theme::dim()));
        assert_eq!(
            text[second_question - 1].trim(),
            bar,
            "几问之间一根空竖线：{text:?}"
        );
        assert_eq!(style(at("→ serde、第一行")), Some(Style::new()));
        let second = at("第二行（补充：要快）");
        assert_eq!(
            style(second),
            Some(Style::new()),
            "回答的第二行也照常的颜色"
        );
        let lead = text[at("→ serde")].find('→').expect("有箭头");
        let indent = text[second].find('第').expect("有字");
        // 箭头前面那一截一样；第二行在箭头的位置是两个空格（「→ 」占两列），字从这之后起。
        assert_eq!(indent, lead + 2, "第二行和第一行的字对齐：{text:?}");
    }

    /// 回答很长、窗口窄：折下来的行和「→」后面的字对齐，照常的颜色。
    #[test]
    fn a_long_answer_wraps_under_its_first_letter() {
        let f = Fixture::new();
        let entry = Entry::new(
            1,
            Kind::Answered,
            "你回答了 1 个问题\n问题\n→ 一二三四五六七八九十一二三四五六七八九十😀".into(),
        );
        let mut ctx = f.ctx();
        ctx.width = 24;
        let got = rows(&entry, &ctx);
        let text: Vec<String> = got.iter().map(|r| r.line.to_string()).collect();
        let first = text.iter().position(|t| t.contains("→ ")).expect("有回答");
        let lead = text[first].find('→').expect("有箭头");
        let next = &text[first + 1];
        assert!(
            next.trim_end().ends_with("😀") || next.contains('十'),
            "折行了：{text:?}"
        );
        assert_eq!(next.get(..lead), text[first].get(..lead), "{text:?}");
        assert_eq!(
            next.get(lead..lead + 2),
            Some("  "),
            "折下来的行和「→」后面的字对齐：{text:?}"
        );
        assert!(!next[lead + 2..].starts_with(' '), "{text:?}");
        assert_eq!(
            got[first + 1].line.spans.last().map(|s| s.style),
            Some(Style::new())
        );
    }
}
