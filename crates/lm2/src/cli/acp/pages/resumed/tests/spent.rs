//! 撤回不退钱：用量明细的账（`_meta.litemiyu.session`）撤回以后照日志重记时，撤掉的几轮花掉的照样算，和 `usage_update` 的
//! `cost.amount`（核心的 `price::bill`，同终端底栏、`session_usage`）是同一个数；token 的累计也照算（同终端底栏、侧边栏：撤回不减）。
//! 原来重记时跳过撤掉的行，撤回以后同一条通知里两个花费不一样。

use std::sync::Arc;

use lm2_core::openai::Reply;
use lm2_core::price::bill::{self, Prices};
use lm2_core::price::{Price, Rates};
use lm2_core::record::{self, Usage};
use lm2_core::setup::Paths;
use lm2_core::store::{self, Log};
use lm2_ui::json::Value;

use super::super::super::super::replay::resume::{self, Replayer};
use super::super::fresh_book;
use super::{MODEL, Wire, ctx, scratch};

fn answer(text: &str, input: u64, cache_read: u64, output: u64) -> Vec<u8> {
    let reply = Reply {
        text: text.to_owned(),
        usage: Usage {
            input,
            output,
            cache_read,
            cache_write: 0,
        },
        ..Reply::default()
    };
    record::assistant(&reply, MODEL)
}

fn price() -> Price {
    Price::of(
        Rates {
            input: Some(2.0),
            output: Some(8.0),
            cache_read: Some(0.2),
            cache_write: None,
        },
        "USD",
    )
}

/// 照撤回以后的做法（`undo.rs` 的 `recount`：只记账、不报）从头读一遍日志，交回账里会话的那一格。
fn recounted(root: &std::path::Path, log: &Log) -> Value {
    let wire = Wire::default();
    let ctx = ctx(&wire);
    let paths = Paths::under(root);
    let limits = (Some(20_000), Some(17_000));
    let book = fresh_book(&ctx, Some(price()), limits, MODEL, Some(&paths));
    let mut rep = Replayer::new(&ctx, "s1", (root, root), None, 0);
    resume::whole(&mut rep, log, false, book.as_ref());
    book.expect("读得了终端的字").into_inner().session()
}

/// 核心的那一份账（`usage_update` 的 `cost.amount` 照它）写成的字。
fn billed(root: &std::path::Path, log: &Log) -> Option<String> {
    let mut prices = Prices::new(Paths::under(root)).known(MODEL, Some(price()));
    bill::tree(root, log, &mut prices).written()
}

#[test]
fn an_undone_turn_still_counts_in_the_usage_details() {
    let root = scratch("spent");
    let session = store::create(&root, "s1", &root, MODEL).expect("建得了");
    let log = Arc::clone(session.log());
    let put = |line: Vec<u8>| log.append(&line).expect("写得进");
    put(record::user("第一句🙂", None));
    put(answer("好的🙂", 1037, 0, 53));
    put(record::end("completed", None));
    let undone = put(record::user("第二句🫐，要撤掉", None));
    put(answer("收到第二句🫐", 2037, 400, 103));
    put(record::spent(
        &Usage {
            input: 900,
            output: 30,
            cache_read: 0,
            cache_write: 0,
        },
        MODEL,
    ));
    let last = put(record::end("completed", None));
    let before = recounted(&root, &log);
    assert_eq!(before["cost"].as_str(), Some("$0.00872"), "{before}");
    assert_eq!(billed(&root, &log).as_deref(), Some("$0.00872"));
    // 撤掉第二轮（同 `undo.rs`：记一条 `revert`，拼请求时跳过那几行）。
    put(record::revert(undone as u64 + 1, &[(undone, last + 1)]));
    log.skip(undone, last + 1);
    let after = recounted(&root, &log);
    assert_eq!(
        billed(&root, &log).as_deref(),
        Some("$0.00872"),
        "核心的账不看撤回"
    );
    for key in [
        "cost",
        "total",
        "input",
        "output",
        "cacheRead",
        "cacheWrite",
    ] {
        assert_eq!(
            after[key], before[key],
            "撤回以后「{key}」同撤回以前：{after}"
        );
    }
    drop(session);
    std::fs::remove_dir_all(&root).ok();
}
