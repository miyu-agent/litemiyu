//! 前面的段放掉以后条目挪了位置（审计 L-3）：行里不带位置的回答照旧用记着的，不整条重排；带位置的（`<details>`）照新位置
//! 重排，点中的东西跟着对。

use std::cell::RefCell;

use super::super::{Plan, RowCache, build};
use super::sample;
use crate::transcript::Kind;
use crate::ui::rows::Target;
use crate::ui::test_support::{Fixture, fresh_rows};

#[test]
fn a_reply_without_targets_is_not_laid_out_again_when_it_moves_up() {
    // 数重排了几条：别的测试让共用的代数加一时会整份重排（FL-1），定住它。
    let _held = crate::theme::hold_generation();
    let f = Fixture::new();
    let mut t = sample();
    let long: String = (0..200)
        .map(|k| format!("第{k}段，很长的回答😀\n\n"))
        .collect();
    t.note(Kind::Reply, format!("😀开头{long}结尾是中文😀"));
    let id = t.entries.last().unwrap().id;
    let ctx = f.ctx();
    let cache = RefCell::new(RowCache::default());
    build(&t, &ctx, &cache, Plan::all());
    assert!(cache.borrow().fresh(id), "头一帧排它");
    // 放掉前面一段（`transcript/pieces.rs` 的 `shed`）：前面几条拿走，这一条的下标往前挪。
    t.entries.drain(0..2);
    let cached = build(&t, &ctx, &cache, Plan::all());
    assert!(!cache.borrow().fresh(id), "挪了位置：用记着的，不重排");
    let fresh = fresh_rows(&t.entries, &ctx);
    assert_eq!(cached.len(), fresh.len());
    let got: Vec<String> = cached.iter().map(|r| r.line().to_string()).collect();
    let want: Vec<String> = fresh.iter().map(|r| r.line.to_string()).collect();
    assert_eq!(got, want, "和整份重排的一字不差");
    let targets: Vec<Option<Target>> = cached.iter().map(|r| r.target()).collect();
    assert_eq!(targets, fresh.iter().map(|r| r.target).collect::<Vec<_>>());
}

#[test]
fn a_reply_with_details_is_laid_out_again_at_its_new_place() {
    let f = Fixture::new();
    let mut t = sample();
    t.note(
        Kind::Reply,
        "前面😀\n\n<details>\n<summary>点开看😀</summary>\n\n里面的字\n\n</details>\n\n结尾是中文😀".into(),
    );
    let id = t.entries.last().unwrap().id;
    let ctx = f.ctx();
    let cache = RefCell::new(RowCache::default());
    build(&t, &ctx, &cache, Plan::all());
    t.entries.drain(0..2);
    let cached = build(&t, &ctx, &cache, Plan::all());
    assert!(cache.borrow().fresh(id), "行里带着位置：照新位置重排");
    let fresh = fresh_rows(&t.entries, &ctx);
    let targets: Vec<Option<Target>> = cached.iter().map(|r| r.target()).collect();
    assert!(
        targets
            .iter()
            .any(|t| matches!(t, Some(Target::Details(_, _))))
    );
    assert_eq!(targets, fresh.iter().map(|r| r.target).collect::<Vec<_>>());
}
