//! MD-1：全屏界面（链接只画标题）和 shell 集成（画地址）用的是同一份缓存（`/tui` 两边切）：按条记着的行、回答排好的行、
//! 还在流的回答记着的前一截，两种排法交替着排，谁都不拿错对方排好的。

use std::cell::RefCell;

use super::super::{Plan, RowCache, build};
use crate::transcript::{Kind, Transcript};
use crate::ui::rows::{Ctx, entry_parts, entry_rows};
use crate::ui::test_support::Fixture;

const REPLY: &str = "第一段 [文档😀](https://a.example/doc) 写完了。\n\n第二段 [说明](https://a.example/two)。\n\n第三段还在写😀";

fn has_address(text: &str) -> bool {
    text.contains("<https://a.example/doc>")
}

fn reply() -> Transcript {
    let mut t = Transcript::default();
    t.note(Kind::Reply, REPLY.into());
    t
}

/// 全屏界面、shell 集成各一份排的条件（同一份缓存）。
fn both(f: &Fixture) -> [(Ctx<'_>, bool); 2] {
    let full = f.ctx();
    let mut shell = f.ctx();
    shell.addresses = true;
    [(full, false), (shell, true)]
}

#[test]
fn rows_kept_per_entry_are_not_shared_between_the_two() {
    let f = Fixture::new();
    let t = reply();
    let cache = RefCell::new(RowCache::default());
    let ctxs = both(&f);
    for round in 0..3 {
        for (ctx, want) in &ctxs {
            let rows = build(&t, ctx, &cache, Plan::all());
            let text: String = rows.iter().map(|r| r.plain().to_string()).collect();
            assert_eq!(has_address(&text), *want, "第 {round} 轮：{text}");
            assert!(text.contains("文档😀"), "{text}");
        }
    }
}

#[test]
fn laid_out_replies_are_not_shared_between_the_two() {
    let f = Fixture::new();
    let t = reply();
    let ctxs = both(&f);
    for round in 0..3 {
        for (ctx, want) in &ctxs {
            let text: String = entry_rows(0, &t.entries[0], ctx)
                .iter()
                .map(|r| r.plain.clone())
                .collect();
            assert_eq!(has_address(&text), *want, "第 {round} 轮：{text}");
        }
    }
}

#[test]
fn a_reply_being_written_keeps_its_settled_part_apart() {
    let f = Fixture::new();
    let mut t = reply();
    t.entries[0].live = true;
    let ctxs = both(&f);
    for round in 0..3 {
        for (ctx, want) in &ctxs {
            let text: String = entry_parts(0, &t.entries[0], ctx)
                .iter()
                .flat_map(|laid| {
                    laid.iter()
                        .map(|r| r.plain().to_string())
                        .collect::<Vec<_>>()
                })
                .collect();
            assert_eq!(has_address(&text), *want, "第 {round} 轮：{text}");
        }
    }
}
