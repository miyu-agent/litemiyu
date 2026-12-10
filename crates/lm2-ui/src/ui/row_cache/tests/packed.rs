//! 排好的行存成一整块以后（`ui/rows/laid.rs`，帮手六十五）：照界面那样一帧帧排（流式的回答一段段到、流完、换宽、换缩进、
//! 悬停在 `<details>` 上、展开收起），每一帧缓存里排出来的行和不经缓存现排的 `Row`：画进缓冲逐格一样，每一格点中的东西、
//! 链接一样，从头选到尾复制出来的字和照原来的行算的一样（照原来 `selected_text` 的做法在测试里另算一遍）。字里有中文、
//! 表情、组合字符，放在开头、中间、结尾。

use std::cell::RefCell;
use std::collections::HashSet;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::super::{Plan, RowCache, Rows, build};
use crate::body_view::{BodyView, slice};
use crate::config::Config;
use crate::core::{Block, EndReason, Push, Update};
use crate::transcript::Transcript;
use crate::ui::rows::{Row, Target};
use crate::ui::test_support::{Fixture, fresh_rows};

const REPLY: &str = "👩‍💻开头就是表情。\n\n## 标题 e\u{301}\n\n第一段，说一说做了什么、为什么这样做 🎉 中间。\n\n```rust\nfn main() {\n    println!(\"你好\");\n}\n```\n\n\
| 名字 | 数 |\n|---|---:|\n| 甲 | 1 |\n| b🙂 | 22 |\n\n- 一\n- 二\n\n<details>\n<summary>更多</summary>\n\n里面的字\n\n</details>\n\n\
<details open>\n<summary>再多</summary>\n\n- 列表里\n\n</details>\n\n看 https://example.com/路径 这一页，[链接](https://例子.cn/x) 也是。\n\n最后一段结尾是组合字符 a\u{308}";

fn apply(t: &mut Transcript, pushes: Vec<Push>) {
    let texts = Config::builtin().expect("出厂的配置读得懂").text().clone();
    for p in pushes {
        t.update(Update::Push(p), &texts);
    }
}

/// 原来的 `selected_text`，照 `Row` 算（选 `(a, b)` 这一段）。
fn old_selected(rows: &[Row], (start, end): ((usize, u16), (usize, u16))) -> String {
    let mut lines: Vec<(String, usize)> = Vec::new();
    let mut copied = HashSet::new();
    for r in start.0..=end.0 {
        let Some(row) = rows.get(r).filter(|row| row.copy) else {
            continue;
        };
        let from = if r == start.0 { start.1 } else { 0 };
        let to = if r == end.0 { end.1 + 1 } else { u16::MAX };
        let from = from.saturating_sub(row.content_x);
        let to = to.saturating_sub(row.content_x);
        let mut piece = String::new();
        let mut protected = 0;
        let mut at = from;
        for block in &row.copy_blocks {
            let (s, e) = block.cols;
            if from >= e || to <= s {
                continue;
            }
            piece.push_str(&slice(&row.plain, at, s.max(at)));
            if copied.insert(block.id) {
                piece.push_str(&block.text);
                protected = piece.len();
            }
            at = e.min(to);
        }
        piece.push_str(&slice(&row.plain, at, to));
        match lines.last_mut() {
            Some((last, end)) if row.joined => {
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

/// 原来的 `target_at`、`link_at`，照 `Row` 算。
fn old_target(row: &Row, col: u16) -> Option<Target> {
    let text = u16::try_from(unicode_width::UnicodeWidthStr::width(row.plain.trim_end()))
        .unwrap_or(u16::MAX);
    let blank = row.plain.trim().is_empty() || col >= row.content_x.saturating_add(text);
    match row.blank {
        Some(target) if blank => Some(target),
        _ => row.target,
    }
}

fn old_link(row: &Row, col: u16) -> Option<String> {
    let x = col.checked_sub(row.content_x)?;
    row.links
        .iter()
        .find(|(from, to, _)| (*from..*to).contains(&x))
        .map(|(_, _, url)| url.clone())
}

/// 一帧：缓存里排的和现排的，画、点、链接、复制都一样。
fn check(
    t: &Transcript,
    live: &Fixture,
    whole: &Fixture,
    cache: &RefCell<RowCache>,
    frame: (u16, &str, Option<Target>),
) {
    let (width, indent, hover) = frame;
    let mut ctx = live.ctx();
    (ctx.width, ctx.indent, ctx.hover) = (width, indent.to_string(), hover);
    let mut fresh_ctx = whole.ctx();
    (fresh_ctx.width, fresh_ctx.indent, fresh_ctx.hover) = (width, indent.to_string(), hover);
    let rows: Rows = build(t, &ctx, cache, Plan::all());
    let fresh = fresh_rows(&t.entries, &fresh_ctx);
    assert_eq!(rows.len(), fresh.len(), "{frame:?} 行数");
    let cols = width + 8;
    let height = u16::try_from(fresh.len()).unwrap();
    let area = Rect::new(0, 0, cols, height.max(1));
    let (mut got, mut want) = (Buffer::empty(area), Buffer::empty(area));
    for (i, row) in rows.iter().enumerate() {
        let y = u16::try_from(i).unwrap();
        row.draw(&mut got, 0, y, cols);
        want.set_line(0, y, &fresh[i].line, cols);
    }
    assert_eq!(got, want, "{frame:?} 画出来的");
    let mut view = BodyView::default();
    view.rows = rows;
    view.area = area;
    for (r, row) in fresh.iter().enumerate() {
        for col in 0..cols {
            assert_eq!(
                view.target_at(r, col),
                old_target(row, col),
                "{frame:?} 第 {r} 行第 {col} 列点中的"
            );
            assert_eq!(
                view.link_at((r, col)),
                old_link(row, col),
                "{frame:?} 第 {r} 行第 {col} 列的链接"
            );
        }
    }
    let last = fresh.len().saturating_sub(1);
    for select in [
        ((0, 0), (last, cols)),
        ((0, 3), (last / 2, 5)),
        ((last / 3, 7), (last, 2)),
    ] {
        view.select = Some(select);
        assert_eq!(
            view.selected_text(),
            old_selected(&fresh, select),
            "{frame:?} 选 {select:?} 复制的字"
        );
        for (r, row) in fresh.iter().enumerate() {
            let (a, b) = select;
            let want = (r >= a.0 && r <= b.0).then(|| {
                let from = if r == a.0 { a.1 } else { 0 }.max(row.content_x);
                let to = if r == b.0 { b.1 + 1 } else { area.width };
                (from, to)
            });
            assert_eq!(
                view.selected_cols(r),
                want.filter(|(f, t)| f < t),
                "{frame:?} 第 {r} 行选中的列"
            );
        }
    }
}

#[test]
fn packed_rows_draw_click_and_copy_like_the_rows_every_frame() {
    let (live, whole) = (Fixture::new(), Fixture::new());
    let cache = RefCell::new(RowCache::default());
    let mut t = Transcript::default();
    for seq in 1..=2u64 {
        apply(
            &mut t,
            vec![
                Push::Said {
                    seq,
                    text: format!("🙂第 {seq} 问，结尾e\u{301}"),
                },
                Push::TurnStarted(seq, Some(seq)),
                Push::BlockStart {
                    index: 0,
                    block: Block::Text,
                },
            ],
        );
        // 一段段到：每一帧照流式那样只排后面那一截。
        let mut at = 0;
        let mut frame = 0usize;
        while at < REPLY.len() {
            let mut end = (at + 5 + frame % 13).min(REPLY.len());
            while !REPLY.is_char_boundary(end) {
                end += 1;
            }
            apply(
                &mut t,
                vec![Push::Delta {
                    index: 0,
                    text: REPLY[at..end].into(),
                }],
            );
            at = end;
            let i = t.entries.len() - 1;
            let hover = (frame % 7 == 3).then_some(Target::Details(i, 0));
            let width = if frame % 11 == 5 { 30 } else { 48 };
            check(&t, &live, &whole, &cache, (width, "", hover));
            frame += 1;
        }
        apply(&mut t, vec![Push::TurnEnded(EndReason::Completed)]);
    }
    let reply = t
        .entries
        .iter()
        .rposition(|e| e.kind == crate::transcript::Kind::Reply)
        .unwrap();
    // 流完以后：换宽、换缩进、悬停在别的 `<details>` 上、展开收起。
    let frames: Vec<(u16, &str, Option<Target>)> = vec![
        (48, "", None),
        (48, "", Some(Target::Details(reply, 0))),
        (48, "", Some(Target::Details(reply, 1))),
        (30, "", None),
        (30, "  ", Some(Target::Details(reply, 0))),
        (64, "  ", None),
    ];
    for frame in &frames {
        check(&t, &live, &whole, &cache, *frame);
    }
    t.entries[reply].details.push(0);
    for frame in &frames {
        check(&t, &live, &whole, &cache, *frame);
    }
    t.entries[reply].details.clear();
    check(&t, &live, &whole, &cache, (48, "", None));
}
