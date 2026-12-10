//! 排好的一块行（`laid.rs`）：装进去以后画出来的样子、点中的东西、复制的字、链接、收起的块和原来的行每一样都一样；画进
//! 缓冲和 `Buffer::set_line` 逐格一样；悬停变亮、两块接起来和照原来的行做的一样；正文上选中复制、点中、点链接也一样。
//! 字里放中文、表情、组合字符（开头、中间、结尾）。

use std::rc::Rc;

use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::Laid;
use crate::ui::rows::{CopyBlock, Row, Target};

fn row(spans: Vec<Span<'static>>, plain: &str) -> Row {
    Row {
        line: Line::from(spans),
        target: None,
        shade: false,
        plain: plain.to_string(),
        copy_blocks: Vec::new(),
        content_x: 4,
        joined: false,
        links: Vec::new(),
        copy: true,
        blank: None,
    }
}

/// 各种样子的行：多字节的字放开头、中间、结尾，空片段，复制用的字不是末尾一截的，链接，收起的块，点中的东西，铺底色，
/// 整行的样子和对齐。
fn sample() -> Vec<Row> {
    let red = Style::new().fg(Color::Red);
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let mut rows = Vec::new();
    // 中文打头、表情在中间、组合字符结尾。
    rows.push(row(
        vec![
            Span::raw("  "),
            Span::raw(""),
            Span::styled("中文开头", red),
            Span::styled("👩‍💻 中间", bold),
            Span::raw("e\u{301}"),
        ],
        "中文开头👩‍💻 中间e\u{301}",
    ));
    // 空行。
    rows.push(row(vec![Span::raw("  "), Span::raw("  ")], ""));
    // 一个片段都没有。
    rows.push(row(Vec::new(), ""));
    // 复制用的字不是画出来的字的末尾一截。
    let mut odd = row(
        vec![Span::raw("  "), Span::styled("画的字", red)],
        "复制的字🙂",
    );
    odd.target = Some(Target::Step(3, 1));
    odd.blank = Some(Target::Segment(3));
    odd.shade = true;
    rows.push(odd);
    // 链接、收起的块、折下来的、不复制的。
    let mut linked = row(
        vec![
            Span::raw("  "),
            Span::raw("看 "),
            Span::styled("例子", bold),
            Span::raw(" 尾巴😀"),
        ],
        "看 例子 尾巴😀",
    );
    linked.links = vec![(2, 6, "https://例子.cn/路径".into()), (7, 9, "b".into())];
    let text: std::sync::Arc<str> = std::sync::Arc::from("整块原文：第一行\n第二行🎉");
    linked.copy_blocks = vec![CopyBlock {
        id: (1, 0),
        cols: (0, 3),
        text: text.clone(),
    }];
    linked.joined = true;
    linked.copy = false;
    linked.target = Some(Target::Details(2, 0));
    rows.push(linked);
    // 同一块收起的原文跨折行共享。
    let mut next = row(vec![Span::raw("  "), Span::raw("…续")], "…续");
    next.copy_blocks = vec![CopyBlock {
        id: (1, 0),
        cols: (0, 2),
        text,
    }];
    next.target = Some(Target::Details(2, 0));
    rows.push(next);
    // 整行的样子、对齐。
    let mut styled = row(vec![Span::raw("右边"), Span::styled("末尾é", red)], "末尾é");
    styled.line.style = Style::new().bg(Color::Blue);
    styled.line.alignment = Some(Alignment::Right);
    styled.target = Some(Target::Entry(7));
    rows.push(styled);
    rows
}

/// 每一样都一样（收起的块比到原文和是不是同一份）。
fn assert_same(got: &Row, want: &Row, what: &str) {
    assert_eq!(got.line, want.line, "{what}：画出来的样子");
    assert_eq!(got.target, want.target, "{what}：点中的东西");
    assert_eq!(got.blank, want.blank, "{what}：空白处点中的东西");
    assert_eq!(got.shade, want.shade, "{what}：底色");
    assert_eq!(got.plain, want.plain, "{what}：复制的字");
    assert_eq!(got.content_x, want.content_x, "{what}：内容起列");
    assert_eq!(got.joined, want.joined, "{what}：接上一行");
    assert_eq!(got.copy, want.copy, "{what}：带不带");
    assert_eq!(got.links, want.links, "{what}：链接");
    assert_eq!(
        got.copy_blocks.len(),
        want.copy_blocks.len(),
        "{what}：收起的块"
    );
    for (a, b) in got.copy_blocks.iter().zip(&want.copy_blocks) {
        assert_eq!(
            (a.id, a.cols, &*a.text),
            (b.id, b.cols, &*b.text),
            "{what}：收起的块"
        );
        assert!(
            std::sync::Arc::ptr_eq(&a.text, &b.text),
            "{what}：原文共享同一份"
        );
    }
}

#[test]
fn packed_rows_keep_every_field_of_the_rows() {
    let rows = sample();
    let laid = Laid::pack(&rows);
    assert_eq!(laid.len(), rows.len());
    assert!(laid.get(rows.len()).is_none());
    for (k, want) in rows.iter().enumerate() {
        let got = laid.get(k).unwrap();
        assert_same(&got.to_row(), want, &format!("第 {k} 行"));
        assert_eq!(got.plain(), want.plain);
        let links: Vec<(u16, u16, String)> =
            got.links().map(|(a, b, u)| (a, b, u.to_string())).collect();
        assert_eq!(links, want.links);
    }
    assert_eq!(laid.iter().count(), rows.len());
    let empty = Laid::pack(&[]);
    assert!(empty.is_empty() && empty.get(0).is_none());
}

#[test]
fn drawing_a_packed_row_writes_the_same_cells_as_set_line() {
    let rows = sample();
    let laid = Laid::pack(&rows);
    // 宽的、窄的（截在宽字、表情、组合字符那里）、从中间起画的。
    for (x, width) in [(0, 40), (0, 7), (0, 3), (3, 9), (1, 1), (0, 0)] {
        let area = Rect::new(0, 0, 40, u16::try_from(rows.len()).unwrap());
        let mut want = Buffer::empty(area);
        let mut got = Buffer::empty(area);
        for (k, row) in rows.iter().enumerate() {
            let y = u16::try_from(k).unwrap();
            want.set_line(x, y, &row.line, width);
            laid.get(k).unwrap().draw(&mut got, x, y, width);
        }
        assert_eq!(got, want, "从第 {x} 列起画 {width} 列");
    }
}

#[test]
fn lighting_and_joining_packed_rows_match_doing_it_on_the_rows() {
    let rows = sample();
    let laid = Laid::pack(&rows);
    let hover = Target::Details(2, 0);
    assert!(laid.any_target(hover) && !laid.any_target(Target::Details(9, 0)));
    let lit = laid.lit(hover);
    for (k, row) in rows.iter().enumerate() {
        let mut want = row.clone();
        if want.target == Some(hover) {
            super::super::light(&mut want);
        }
        assert_same(
            &lit.get(k).unwrap().to_row(),
            &want,
            &format!("变亮的第 {k} 行"),
        );
        assert_same(
            &laid.get(k).unwrap().to_row(),
            row,
            &format!("原来那一份第 {k} 行没被改"),
        );
    }
    // 接起来：几种切法都和整份装的一样，再接一次也一样。
    for cut in 0..=rows.len() {
        let joined = Laid::join(&Laid::pack(&rows[..cut]), &Laid::pack(&rows[cut..]));
        assert_eq!(joined.len(), rows.len());
        // 接出来的和一口气装的每一样都一样，连样子表的先后（帮手一百一十六：流完的回答沿用接起来的那一份）。
        assert_eq!(format!("{joined:?}"), format!("{laid:?}"), "切在 {cut}");
        for (k, row) in rows.iter().enumerate() {
            assert_same(
                &joined.get(k).unwrap().to_row(),
                row,
                &format!("切在 {cut} 接起来的第 {k} 行"),
            );
        }
    }
    let twice = Laid::join(&laid, &laid);
    for (k, row) in rows.iter().chain(&rows).enumerate() {
        assert_same(
            &twice.get(k).unwrap().to_row(),
            row,
            &format!("接两份的第 {k} 行"),
        );
    }
}

#[test]
fn selecting_clicking_and_links_on_packed_rows_match_the_rows() {
    use crate::body_view::BodyView;
    use crate::ui::row_cache::Rows;
    let rows = sample();
    let view = |rows: Rows| {
        let mut v = BodyView::default();
        v.rows = rows;
        v.area = Rect::new(0, 0, 40, 10);
        v
    };
    let packed = view(Rows::from(rows.clone()));
    // 一行一块装（每块各自的起止）也一样。
    let mut one_by_one = Rows::default();
    for row in &rows {
        one_by_one.push(Rc::new(Laid::pack(std::slice::from_ref(row))));
    }
    let split = view(one_by_one);
    for v in [&packed, &split] {
        for (r, want) in rows.iter().enumerate() {
            let got = v.rows.get(r).unwrap().to_row();
            assert_same(&got, want, &format!("第 {r} 行"));
        }
        for (r, row) in rows.iter().enumerate() {
            for col in 0..20u16 {
                let want_target = {
                    let text =
                        u16::try_from(unicode_width::UnicodeWidthStr::width(row.plain.trim_end()))
                            .unwrap();
                    let blank =
                        row.plain.trim().is_empty() || col >= row.content_x.saturating_add(text);
                    match row.blank {
                        Some(t) if blank => Some(t),
                        _ => row.target,
                    }
                };
                assert_eq!(
                    v.target_at(r, col),
                    want_target,
                    "第 {r} 行第 {col} 列点中的"
                );
                let want_link = col.checked_sub(row.content_x).and_then(|x| {
                    row.links
                        .iter()
                        .find(|(a, b, _)| (*a..*b).contains(&x))
                        .map(|l| l.2.clone())
                });
                assert_eq!(v.link_at((r, col)), want_link, "第 {r} 行第 {col} 列的链接");
            }
        }
    }
    // 选中复制：从第 0 行第 5 列到最后一行，两种装法拷出来的字一样，也和照原来的行算的一样。
    let mut a = view(Rows::from(rows.clone()));
    let mut b = view(Rows::default());
    for row in &rows {
        b.rows.push(Rc::new(Laid::pack(std::slice::from_ref(row))));
    }
    let last = u16::try_from(rows.len() - 1).map(usize::from).unwrap();
    a.select = Some(((0, 5), (last, 30)));
    b.select = Some(((0, 5), (last, 30)));
    let text = a.selected_text();
    assert_eq!(text, b.selected_text());
    // 从第 5 列起选：内容从第 4 列起，「中」占第 4、5 两列，选不全的宽字不带。
    assert!(
        text.starts_with("文开头") && text.contains("整块原文"),
        "{text:?}"
    );
    for r in 0..rows.len() {
        assert_eq!(a.selected_cols(r), b.selected_cols(r));
    }
}

/// Markdown 的行直接装（`rows.rs` 的 `md_laid`，不先造 `Row`）和一行行照原来的做法造好再装的一样：不悬停、悬停在这一篇的
/// 两个 `<details>` 标题上、悬停在别的一篇上；带缩进的、不带的；宽的、窄的。
#[test]
fn markdown_rows_packed_directly_match_the_rows() {
    use crate::markdown;
    use crate::ui::test_support::Fixture;
    let text = "👩‍💻开头。\n\n## 标题 e\u{301}\n\n- 一\n  - 二 🎉\n\n> 引用里\n\n```rust\nfn main() {}\n```\n\n| 甲 | 乙 |\n|---|---:|\n| 1 | 22 |\n\n<details>\n<summary>更多</summary>\n\n里面\n\n</details>\n\n<details open>\n<summary>再多</summary>\n\n看 https://例子.cn/x 和 [链接](https://e.x/y)\n\n</details>\n\n结尾 a\u{308}";
    let f = Fixture::new();
    let index = 3;
    for (width, indent) in [(48u16, ""), (20, "  ")] {
        for hover in [
            None,
            Some(Target::Details(index, 0)),
            Some(Target::Details(index, 1)),
            Some(Target::Details(9, 0)),
        ] {
            let mut ctx = f.ctx();
            (ctx.width, ctx.indent, ctx.hover) = (width, indent.to_string(), hover);
            let kit = markdown::Kit {
                languages: ctx.config.languages(),
                scripts: ctx.config.scripts(),
                labels: &ctx.config.text().markdown,
                tab: ctx.config.layout.tab,
                addresses: ctx.addresses,
            };
            let lines = markdown::render(text, width, &kit, &[]);
            for lit in [false, true] {
                let got = super::super::md_laid(index, lines.clone(), &ctx, lit);
                let want: Vec<Row> = lines
                    .iter()
                    .cloned()
                    .map(|line| match lit {
                        true => super::super::details_row(index, line, &ctx),
                        false => super::super::target_row(index, line, &ctx),
                    })
                    .collect();
                assert_eq!(got.len(), want.len());
                for (k, want) in want.iter().enumerate() {
                    let what =
                        format!("宽 {width} 缩进 {indent:?} 悬停 {hover:?} 变亮 {lit} 第 {k} 行");
                    assert_same(&got.get(k).unwrap().to_row(), want, &what);
                }
            }
        }
    }
}
