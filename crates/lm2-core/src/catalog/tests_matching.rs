//! 四层对目录（从 litemiyu `lm-kernel/src/models/matching/tests.rs` 搬来，期望不改）：图纸那张表的每一行，规整，单段通用名，
//! 几家同名先取第 2 层认出的那家、再原厂、再字节序且不借价格。目录是真目录裁出来的一份，原厂的表是出厂的
//! `resources/models/vendors.toml`（旧测试手写的 JSON 和它一样）。旧的照读进内存的目录查；2026-12-01 起照「取的那一遍算好、
//! 落盘的答案」查（`crate::catalog::tests::look`）。

use super::*;
use crate::catalog::tests::{TRIMMED, look, seed, want};
use crate::catalog::{Query, local};

/// 对上的样子：（供应商，模型，第几层，借不借价格），对不上的照原样。
#[derive(Debug, PartialEq)]
enum Short {
    M(String, String, u8, bool),
    Nothing,
}

fn matched(provider: &str, model: &str, layer: u8, price: bool) -> Short {
    Short::M(provider.to_owned(), model.to_owned(), layer, price)
}

/// 配好的一家 `id`（地址 `base_url`）的模型 `model`，模型手写指定 `written`。
fn found(
    text: &str,
    id: &str,
    base_url: Option<&str>,
    model: &str,
    written: Option<&str>,
) -> Short {
    let q = Query {
        provider: id,
        model,
        base_url,
        model_catalog: written,
        provider_catalog: None,
    };
    match look(text, &q) {
        Some(info) => Short::M(
            info.matched.provider,
            info.matched.model,
            info.matched.layer,
            info.matched.price,
        ),
        None => Short::Nothing,
    }
}

/// 图纸那张表，一行一个。`newapi` 是自己配的中转，目录里认不出。
#[test]
fn each_row_of_the_example_table() {
    let found = |id, url, model, written| found(TRIMMED, id, url, model, written);
    let relay = Some("https://relay.example.invalid/v1");
    assert_eq!(
        found("opencodego", None, "deepseek-v4.1-flash", None),
        matched("opencode-go", "deepseek-v4.1-flash", 2, true),
        "编号去掉 - 一样"
    );
    assert_eq!(
        found(
            "deepseek",
            Some("https://api.deepseek.com/v1"),
            "deepseek-flash",
            None
        ),
        matched("deepseek", "deepseek-flash", 2, true),
        "编号一样"
    );
    assert_eq!(
        found("newapi", relay, "deepseek-v4.1-flash", None),
        matched("above", "deepseek-v4.1-flash", 3, false),
        "十几家都不是原厂：取编号排第一的，价格不借"
    );
    assert_eq!(
        found("newapi", relay, "claude-sonnet-4-5", None),
        matched("anthropic", "claude-sonnet-4-5", 3, true),
        "原厂列了：不取字节序第一的 aihubmix"
    );
    assert_eq!(
        found("newapi", relay, "deepseek-flash-expire-xxxx", None),
        matched("deepseek", "deepseek-flash", 4, true),
        "前缀，原厂列了"
    );
    assert_eq!(
        found("newapi", relay, "DeepSeek V4 Flash", None),
        matched("deepseek", "deepseek-v4-flash", 4, true),
        "大小写、空格不分"
    );
    assert_eq!(
        found("newapi", relay, "gpt-5-minimal", None),
        matched("openai", "gpt-5", 4, true),
        "gpt-5-mini 不在分隔处断开"
    );
    assert_eq!(
        found("newapi", relay, "custom-7b", None),
        Short::Nothing,
        "custom 是单段通用名"
    );
    assert_eq!(
        found("newapi", relay, "x", Some("deepseek/nope")),
        Short::Nothing,
        "手写指定的不存在，不往下猜"
    );
}

#[test]
fn a_hand_picked_entry_wins_and_may_hold_a_slash() {
    assert_eq!(
        found(
            TRIMMED,
            "newapi",
            None,
            "anything",
            Some("opencode-go/deepseek-v4.1-flash")
        ),
        matched("opencode-go", "deepseek-v4.1-flash", 1, true)
    );
    assert_eq!(
        found(TRIMMED, "x", None, "y", Some("deepinfra/tencent/Hy3")),
        matched("deepinfra", "tencent/Hy3", 1, true),
        "在第一个 / 处切开"
    );
    assert_eq!(
        found(TRIMMED, "x", None, "y", Some("no-slash")),
        Short::Nothing
    );
}

#[test]
fn normalizing_keeps_the_last_part_and_folds_separators() {
    for (name, normal) in [
        ("DeepSeek V4 Flash", "deepseek-v4-flash"),
        ("deepseek-v4.1-flash", "deepseek-v4-1-flash"),
        ("cline-pass/deepseek-v4.1-flash", "deepseek-v4-1-flash"),
        ("  --Qwen__3.5 . Plus--  ", "qwen-3-5-plus"),
        ("a/b/", ""),
        ("", ""),
    ] {
        assert_eq!(normalize(name), normal, "{name:?}");
    }
}

/// 一家在目录里是哪一家：手写的、编号、去掉分隔的编号、地址，先对上的算。
#[test]
fn a_provider_is_recognized_in_order() {
    let cache = seed("recognize", TRIMMED, &want(&[], &[]));
    let local = local::Local::open(&crate::catalog::dir(&cache)).expect("读得了");
    let how = |id: &str, url: Option<&str>, written: Option<&str>| {
        local
            .recognize(id, url, written)
            .map(|(row, how)| (row.id.clone(), how))
    };
    let at = |provider: &str, how: How| Some((provider.to_owned(), how));
    assert_eq!(
        how("dev", None, Some("deepseek")),
        at("deepseek", How::Config)
    );
    assert_eq!(
        how("deepseek", None, Some("nope")),
        None,
        "手写的目录里没有：当认不出"
    );
    assert_eq!(how("DeepSeek", None, None), at("deepseek", How::Id));
    assert_eq!(
        how("open.code_go", None, None),
        at("opencode-go", How::SimilarId)
    );
    assert_eq!(
        how("relay", Some("HTTPS://API.DEEPSEEK.COM/v1/"), None),
        at("deepseek", How::Url),
        "去掉 /v1 和末尾的 /，协议和主机名不分大小写"
    );
    assert_eq!(
        how("relay", Some("https://api.deepseek.com/beta"), None),
        None
    );
    assert_eq!(how("relay", None, None), None);
    assert_eq!(
        how("relay", Some("https://api.302.ai"), None),
        at("302ai", How::Url),
        "目录那一边也照同样的写法比（它的地址带 /v1）"
    );
}

/// 几家同名：第 2 层认出的那一家先于原厂，原厂先于字节序。
#[test]
fn the_recognized_provider_comes_before_the_vendor() {
    let pick = |recognized: &str, model: &str| found(TRIMMED, recognized, None, model, None);
    // opencode 认出来了，模型名没列一模一样的：前缀那一层先取它，价格照它的（它是你用的那一家）。
    assert_eq!(
        pick("opencode", "deepseek-v4.1-flash-preview"),
        matched("opencode", "deepseek-v4.1-flash", 4, true)
    );
    // 认出的那一家没列它：原厂。
    assert_eq!(
        pick("302ai", "claude-sonnet-4-5"),
        matched("anthropic", "claude-sonnet-4-5", 3, true)
    );
    // 第 2 层也认规整以后一样的名字。
    assert_eq!(
        pick("deepseek", "DeepSeek-Flash"),
        matched("deepseek", "deepseek-flash", 2, true)
    );
}

#[test]
fn a_one_word_name_without_digits_only_matches_exactly() {
    let text = r#"{"a": {"models": {"fast": {}, "fast-2": {}}}, "b": {"models": {"custom": {}}}}"#;
    let find = |model: &str| found(text, "nobody", None, model, None);
    assert_eq!(
        find("Custom"),
        matched("b", "custom", 4, false),
        "正好相等的算"
    );
    assert_eq!(find("fast-coder"), Short::Nothing);
    assert_eq!(
        find("fast-2-turbo"),
        matched("a", "fast-2", 4, false),
        "有数字的不算通用名"
    );
}

#[test]
fn the_vendor_table_reads_and_strips_trailing_digits() {
    let table = Vendors::shipped();
    assert_eq!(table.of(Some("qwen3"), "x"), ["alibaba", "alibaba-cn"]);
    assert_eq!(table.of(None, "o3-mini"), ["openai"]);
    assert_eq!(table.of(Some("claude-sonnet"), "x"), ["anthropic"]);
    assert!(table.of(Some("hy"), "x").is_empty());
    let error = Vendors::parse("gpt = \"openai\"\n").expect_err("读不进");
    assert!(
        error.starts_with("models/vendors.toml not readable: "),
        "{error}"
    );
}

/// 出厂的认原厂的表读得进来（从 `lm-engine/src/models/tests.rs` 搬来）。
#[test]
fn the_shipped_vendor_table_reads() {
    let table = Vendors::parse(VENDORS).expect("读得进来");
    let ids: usize = table.0.iter().map(|(_, ids)| ids.len()).sum();
    assert!(ids >= 10, "{table:?}");
    assert!(Vendors::parse("gpt = 1\n").is_err());
}

/// 同一家同一个名字写了两遍的：留后写的（旧的读进表时后写的盖掉先写的）。
#[test]
fn a_name_written_twice_keeps_the_later_one() {
    let text =
        r#"{"p": {"models": {"m": {"limit": {"context": 1}}, "m": {"limit": {"context": 2}}}}}"#;
    let q = Query {
        provider: "p",
        model: "m",
        ..Default::default()
    };
    assert_eq!(look(text, &q).and_then(|i| i.window), Some(2));
    // 第 3 层、手写指定的也一样。
    let other = Query {
        provider: "nobody",
        ..q
    };
    assert_eq!(look(text, &other).and_then(|i| i.window), Some(2));
    let hand = Query {
        model_catalog: Some("p/m"),
        ..other
    };
    assert_eq!(look(text, &hand).and_then(|i| i.window), Some(2));
}
