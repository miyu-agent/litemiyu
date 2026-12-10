//! 流完了的回答：Markdown 缓存记的是做好了的正文的行，和按条记着的共用一份（`md_cache.rs`，帮手五十八）。每一帧排出来的
//! 行和不经任何缓存现排的（解析 Markdown、一行一行做成正文的行，原来 `reply_rows` 的做法）一模一样：缓存命中、换宽度、
//! 悬停在 `<details>` 上（这一篇的、别的一篇的）、展开收起、换缩进；复制的字（每一行的内容、带不带、接不接上一行、链接）
//! 也一样。悬停不在这一篇上时交的就是缓存里那一份，不另拷。

use std::cell::RefCell;
use std::rc::Rc;

use super::super::{Plan, RowCache, build};
use crate::config::Config;
use crate::core::{Block, EndReason, Push, Update};
use crate::markdown;
use crate::transcript::{Kind, Transcript};
use crate::ui::rows::{Ctx, Row, Target, details_row, entry_rows, shown};
use crate::ui::test_support::Fixture;

const REPLY: &str = "## 标题\n\n第一段，说一说做了什么、为什么这样做。\n\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n\n\
| 名字 | 数 |\n|---|---:|\n| a | 1 |\n| b | 22 |\n\n- 一\n- 二\n\n<details>\n<summary>更多</summary>\n\n里面的字\n\n</details>\n\n\
<details open>\n<summary>再多</summary>\n\n- 列表里\n\n</details>\n\n看 https://example.com/x 这一页。\n\n最后一段。\n\n";

fn apply(t: &mut Transcript, pushes: Vec<Push>) {
    let texts = Config::builtin().expect("出厂的配置读得懂").text().clone();
    for p in pushes {
        t.update(Update::Push(p), &texts);
    }
}

/// 一问一答，答的是 `reply`。
fn turn(t: &mut Transcript, seq: u64, reply: &str) {
    apply(
        t,
        vec![
            Push::Said {
                seq,
                text: format!("第 {seq} 问"),
            },
            Push::TurnStarted(seq, Some(seq)),
            Push::BlockStart {
                index: 0,
                block: Block::Text,
            },
            Push::Delta {
                index: 0,
                text: reply.into(),
            },
            Push::TurnEnded(EndReason::Completed),
        ],
    );
}

/// 不经任何缓存现排：回答照原来的做法解析、一行一行做成正文的行，别的照 `entry_rows`（用一份新的缓存）。
fn uncached(t: &Transcript, ctx: &Ctx) -> Vec<Row> {
    let mut rows = Vec::new();
    for (i, entry) in t.entries.iter().enumerate().filter(|(_, e)| shown(e)) {
        if !rows.is_empty() {
            rows.push(ctx.row(ctx.blank_slot(), Vec::new()));
        }
        if entry.kind == Kind::Reply && entry.segment.is_none() && !entry.live {
            let kit = markdown::Kit {
                languages: ctx.config.languages(),
                scripts: ctx.config.scripts(),
                labels: &ctx.config.text().markdown,
                tab: ctx.config.layout.tab,
                addresses: ctx.addresses,
            };
            let text = entry.text.trim_matches('\n');
            let lines = markdown::render(text, ctx.width, &kit, &entry.details);
            rows.extend(lines.into_iter().map(|line| details_row(i, line, ctx)));
        } else {
            rows.extend(entry_rows(i, entry, ctx));
        }
    }
    rows
}

/// 一行的每一样都一样（画出来的字和样子、点中的东西、复制的字和带不带、接不接上一行、链接）。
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

#[test]
fn finished_replies_share_the_cached_rows_and_draw_the_same_every_frame() {
    // 比两帧交出的是不是同一份：别的测试让共用的代数加一时会整份重排（FL-1），定住它。
    let _held = crate::theme::hold_generation();
    let fixture = Fixture::new();
    let fresh = Fixture::new();
    let cache = RefCell::new(RowCache::default());
    let mut t = Transcript::default();
    for seq in 1..=4 {
        turn(&mut t, seq, &REPLY.replace("标题", &format!("第 {seq} 篇")));
    }
    let replies: Vec<usize> = (0..t.entries.len())
        .filter(|&i| t.entries[i].kind == Kind::Reply)
        .collect();
    assert_eq!(replies.len(), 4);
    let (a, b) = (replies[1], replies[3]);
    // 一帧：宽度、缩进、悬停；排完和现排的逐行比。
    let frames: Vec<(u16, &str, Option<Target>)> = vec![
        (60, "", None),
        (60, "", None),
        (60, "", Some(Target::Details(a, 0))),
        (60, "", Some(Target::Details(a, 1))),
        (60, "", Some(Target::Details(b, 0))),
        (60, "", None),
        (40, "", None),
        (40, "", Some(Target::Details(a, 0))),
        (60, "", None),
        (60, "  ", None),
        (60, "  ", Some(Target::Details(b, 1))),
        (60, "", None),
    ];
    let check = |t: &Transcript, round: &str| {
        for (k, (width, indent, hover)) in frames.iter().enumerate() {
            let mut ctx = fixture.ctx();
            (ctx.width, ctx.indent, ctx.hover) = (*width, (*indent).to_string(), *hover);
            let mut want_ctx = fresh.ctx();
            (want_ctx.width, want_ctx.indent, want_ctx.hover) =
                (*width, (*indent).to_string(), *hover);
            let rows = build(t, &ctx, &cache, Plan::all());
            let want = uncached(t, &want_ctx);
            assert_eq!(rows.len(), want.len(), "{round} 第 {k} 帧行数");
            for (n, (x, y)) in rows.iter().zip(&want).enumerate() {
                assert!(
                    same(&x.to_row(), y),
                    "{round} 第 {k} 帧第 {n} 行不一样：\n{x:?}\n{y:?}"
                );
            }
        }
    };
    check(&t, "起初");
    // 展开、收起：点过的 `<details>` 变了，照新的排。
    t.entries[a].details.push(0);
    check(&t, "展开第一个");
    t.entries[a].details.push(1);
    check(&t, "收起写了 open 的那个");
    t.entries[a].details.clear();
    check(&t, "都复原");
    // 没悬停在这一篇上：交的就是缓存里那一份（两次排拿到同一份行，不是又拷了一份）。
    let ctx = fixture.ctx();
    let entry = &t.entries[b];
    let one = crate::ui::rows::entry_parts(b, entry, &ctx);
    let two = crate::ui::rows::entry_parts(b, entry, &ctx);
    assert!(Rc::ptr_eq(&one[0], &two[0]), "同一份");
    let mut hovered = fixture.ctx();
    hovered.hover = Some(Target::Details(b, 0));
    let lit = crate::ui::rows::entry_parts(b, entry, &hovered);
    assert!(!Rc::ptr_eq(&one[0], &lit[0]), "悬停的那一篇拷一份改样子");
    let three = crate::ui::rows::entry_parts(b, entry, &ctx);
    assert!(Rc::ptr_eq(&one[0], &three[0]), "缓存里那一份没被改");
}
