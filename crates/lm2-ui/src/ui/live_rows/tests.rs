//! 还在流的回答（`live_rows.rs`）：每一帧按条缓存排出来的行和整份重排的一模一样（行的字和样子、点中的东西、复制的字、
//! 链接、折行），一条占几块时照条目找行（从第几行起、到第几行）照旧；流完以后记着的前一截放掉。

use std::cell::RefCell;

use crate::config::Config;
use crate::core::{Block, EndReason, Push, Update};
use crate::transcript::Transcript;
use crate::ui::row_cache::{Plan, RowCache, build};
use crate::ui::rows::{Row, Target};
use crate::ui::test_support::{Fixture, fresh_rows};

const REPLY: &str = "## 标题\n\n第一段，说一说做了什么、为什么这样做。\n\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n\n\
| 名字 | 数 |\n|---|---:|\n| a | 1 |\n| b | 22 |\n\n- 一\n- 二\n\n<details>\n<summary>更多</summary>\n\n里面的字\n\n</details>\n\n\
看 https://example.com/x 这一页。\n\n最后一段。\n\n";

fn apply(t: &mut Transcript, pushes: Vec<Push>) {
    let texts = Config::builtin().expect("出厂的配置读得懂").text().clone();
    for p in pushes {
        t.update(Update::Push(p), &texts);
    }
}

/// 一行的每一样都一样。
fn same(a: &Row, b: &Row) -> bool {
    a.line == b.line
        && a.target == b.target
        && a.shade == b.shade
        && a.plain == b.plain
        && a.content_x == b.content_x
        && a.joined == b.joined
        && a.links == b.links
        && a.copy == b.copy
        && a.blank == b.blank
        && a.copy_blocks.len() == b.copy_blocks.len()
}

fn check(
    t: &Transcript,
    live: &Fixture,
    whole: &Fixture,
    cache: &RefCell<RowCache>,
    hover: Option<Target>,
    width: u16,
) {
    let mut ctx = live.ctx();
    ctx.hover = hover;
    ctx.width = width;
    let mut fresh_ctx = whole.ctx();
    fresh_ctx.hover = hover;
    fresh_ctx.width = width;
    let rows = build(t, &ctx, cache, Plan::all());
    let fresh = fresh_rows(&t.entries, &fresh_ctx);
    assert_eq!(rows.len(), fresh.len());
    for (k, (a, b)) in rows.iter().zip(&fresh).enumerate() {
        assert!(same(&a.to_row(), b), "第 {k} 行不一样：\n{a:?}\n{b:?}");
    }
    // 回答占的那几行（一条可能是几块）。
    let reply = t.entries.last().expect("有回答");
    // 刚开头的几个字（`## `）还排不出一行。
    let (Some(start), Some(end)) = (rows.start_of(reply.id), rows.end_of(reply.id)) else {
        return;
    };
    assert_eq!(end, rows.len(), "回答排在最后");
    assert_eq!(rows.entry_at(end - 1), Some(reply.id));
    assert_eq!(
        rows.entry_before(end - 1),
        rows.entry_before(start),
        "前面那一条不是它自己"
    );
}

#[test]
fn a_streaming_reply_draws_what_a_fresh_build_draws_every_frame() {
    let (live, whole) = (Fixture::new(), Fixture::new());
    let cache = RefCell::new(RowCache::default());
    let mut t = Transcript::default();
    apply(
        &mut t,
        vec![
            Push::Said {
                seq: 1,
                text: "说说".into(),
            },
            Push::TurnStarted(1, Some(1)),
            Push::BlockStart {
                index: 0,
                block: Block::Text,
            },
        ],
    );
    let text = REPLY.repeat(3);
    let mut at = 0;
    let mut frame = 0usize;
    while at < text.len() {
        let mut end = (at + 3 + frame % 9).min(text.len());
        while !text.is_char_boundary(end) {
            end += 1;
        }
        apply(
            &mut t,
            vec![Push::Delta {
                index: 0,
                text: text[at..end].into(),
            }],
        );
        at = end;
        let i = t.entries.len() - 1;
        // 有几帧悬在 `<details>` 上、有几帧换了宽。
        let hover = (frame % 17 == 5).then_some(Target::Details(i, 0));
        let width = if frame % 23 == 11 { 40 } else { 60 };
        check(&t, &live, &whole, &cache, hover, width);
        frame += 1;
    }
    assert!(t.entries.last().is_some_and(|e| e.live));
    assert_eq!(live.md().borrow().live_len(), 1, "流着时记着前一截");
    apply(&mut t, vec![Push::TurnEnded(EndReason::Completed)]);
    // 收尾行接在回答后面：比到回答为止。
    let reply = t
        .entries
        .iter()
        .rposition(|e| e.kind == crate::transcript::Kind::Reply)
        .expect("有回答");
    assert!(!t.entries[reply].live, "这一轮完了就不是在流的了");
    let rows = build(&t, &live.ctx(), &cache, Plan::all());
    let fresh = fresh_rows(&t.entries, &whole.ctx());
    assert_eq!(rows.len(), fresh.len());
    assert!(rows.iter().zip(&fresh).all(|(a, b)| same(&a.to_row(), b)));
    assert_eq!(live.md().borrow().live_len(), 0, "流完了放掉");
}
