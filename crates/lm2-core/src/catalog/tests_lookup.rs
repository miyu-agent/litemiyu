//! 查在用的模型（[`lookup`]、[`status`]）：认出来的资料对；本地答不了的是「本地没有」；落了盘的那几样读回来一样；换了一代以后照新的。

use super::tests::{TRIMMED, entry, look, scratch, seed, want};
use super::*;

fn q<'a>(provider: &'a str, model: &'a str, base_url: Option<&'a str>) -> Query<'a> {
    Query {
        provider,
        model,
        base_url,
        ..Query::default()
    }
}

/// 认出的那一家的模型：资料、对上的条目、那一家的包名和地址。
#[test]
fn a_model_of_a_recognized_provider_comes_with_its_provider_s_fields() {
    let info = look(TRIMMED, &q("deepseek", "deepseek-flash", None)).expect("有");
    assert_eq!(info.window, Some(1_000_000));
    assert_eq!(
        info.matched,
        Matched {
            provider: "deepseek".to_owned(),
            model: "deepseek-flash".to_owned(),
            layer: 2,
            price: true,
        }
    );
    assert_eq!(info.api.as_deref(), Some("https://api.deepseek.com"));
    assert_eq!(info.npm.as_deref(), Some("@ai-sdk/openai-compatible"));
    assert!(info.price.is_some());
    // 供应商写了 `catalog` 的照它认；模型写了 `catalog` 的照它对。
    let written = Query {
        provider_catalog: Some("opencode-go"),
        ..q("mine", "minimax-m3", None)
    };
    assert_eq!(
        look(TRIMMED, &written).map(|i| i.matched.provider),
        Some("opencode-go".to_owned())
    );
    let hand = Query {
        model_catalog: Some("deepseek/nope"),
        ..q("deepseek", "deepseek-flash", None)
    };
    assert_eq!(look(TRIMMED, &hand), None, "手写指定的不存在，不往下猜");
}

/// 第 3 层照字节序挑的那一家：资料照借，价格不借；原厂的照借。包名、地址照对上的那一家。
#[test]
fn a_byte_order_pick_lends_no_price() {
    let relay = Some("https://relay.example.invalid/v1");
    let above = look(TRIMMED, &q("newapi", "deepseek-v4.1-flash", relay)).expect("有");
    assert_eq!(
        (
            above.matched.provider.as_str(),
            above.matched.layer,
            above.matched.price
        ),
        ("above", 3, false)
    );
    assert_eq!(above.price, None);
    assert_eq!(above.api.as_deref(), Some("https://api.above.dev/v1"));
    assert!(above.window.is_some(), "别的照借");
    let sonnet = look(TRIMMED, &q("newapi", "claude-sonnet-4-5", relay)).expect("有");
    assert_eq!(sonnet.matched.provider, "anthropic");
    assert!(sonnet.price.is_some(), "原厂的价格照借");
    assert_eq!(sonnet.api, None, "目录里 anthropic 没写地址");
    assert_eq!(
        look(TRIMMED, &q("newapi", "custom-7b", relay)),
        None,
        "认不出"
    );
}

/// 本地答得了的照答；没要过的（取的那一遍没算它）是「本地没有」；认出那一家的资料没有了的也是。换了一代以后照新的。
#[test]
fn what_was_not_asked_for_is_missing_until_fetched() {
    let text =
        r#"{"p": {"models": {"m": {"limit": {"context": 1000}}}}, "z": {"models": {"zz-9": {}}}}"#;
    let asked = q("p", "m", None);
    let cache = seed("missing", text, &want(&[asked], &[]));
    assert_eq!(
        lookup(&cache, &asked).and_then(|i| i.window),
        Some(1000),
        "第 2 层照落盘的那一家"
    );
    assert_eq!(
        status(&cache, &q("p", "other-1", None)),
        Status::Missing,
        "认出的那一家里没有、取的时候没算它的第 3、4 层"
    );
    assert_eq!(
        status(&cache, &q("nobody", "zz-9", None)),
        Status::Missing,
        "认不出、没算过"
    );
    assert_eq!(
        status(&cache, &q("z", "zz-9", None)),
        Status::Missing,
        "认得出、它的资料没落盘"
    );
    let want2 = want(
        &[
            asked,
            q("nobody", "zz-9", None),
            q("p", "nothing-like-it", None),
        ],
        &[],
    );
    assert!(missing(&cache, &want2));
    take_in(&cache, "u", &mut text.as_bytes(), &want2).expect("读得进");
    assert!(!missing(&cache, &want2));
    assert_eq!(
        lookup(&cache, &q("nobody", "zz-9", None)).map(|i| i.matched),
        Some(Matched {
            provider: "z".to_owned(),
            model: "zz-9".to_owned(),
            layer: 3,
            price: false,
        })
    );
    assert_eq!(
        status(&cache, &q("p", "nothing-like-it", None)),
        Status::Known(None),
        "没对上的也记下"
    );
    // 换了一代：照新的。
    let fresh = r#"{"p": {"models": {"m": {"limit": {"context": 22222}}}}}"#;
    let before = generation(&cache);
    take_in(&cache, "u", &mut fresh.as_bytes(), &want(&[asked], &[])).expect("读得进");
    assert_ne!(generation(&cache), before);
    assert_eq!(lookup(&cache, &asked).and_then(|i| i.window), Some(22222));
    // 认出的那一家的资料没有了：本地没有。
    let block = dir(&cache).join(local::block_file("p"));
    std::fs::remove_file(&block).expect("删得掉");
    assert_eq!(status(&cache, &asked), Status::Missing);
}

/// 落了盘的读回来和当场算的一模一样：第 2 层照那一家的资料，第 3、4 层照答案。
#[test]
fn a_stored_answer_reads_back_whole() {
    let relay = Some("https://relay.example.invalid/v1");
    let cases = [
        q("deepseek", "deepseek-flash", None),
        q("aihubmix", "claude-sonnet-4-5", None),
        q("opencode-go", "minimax-m3", None),
        q("deepinfra", "tencent/Hy3", None),
        q("newapi", "deepseek-v4.1-flash", relay),
        q("newapi", "deepseek-flash-expire-xxxx", relay),
    ];
    let cache = seed("whole", TRIMMED, &want(&cases, &[]));
    let old = oracle::Old::new("whole", TRIMMED).expect("旧的读得进");
    for case in &cases {
        assert_eq!(lookup(&cache, case), old.lookup(case), "{case:?}");
    }
    let block =
        std::fs::read_to_string(dir(&cache).join(local::block_file("deepseek"))).expect("有");
    assert!(
        block.lines().all(|l| l.len() < 4096),
        "一个模型一行，几百字节"
    );
}

/// 没有目录的、目录读不懂的：没有。
#[test]
fn no_catalog_means_nothing() {
    assert_eq!(lookup(&scratch("lookup-none"), &q("p", "m", None)), None);
    assert_eq!(
        status(&scratch("lookup-none"), &q("p", "m", None)),
        Status::Missing
    );
    assert_eq!(look("{not json", &q("p", "m", None)), None);
}

/// 一家的资料的文件名：怪字换成 `_`，太长的截短，带编号的散列（两个只差在怪字上的不撞）。
#[test]
fn block_file_names_are_safe_and_short() {
    let a = local::block_file("deepseek");
    assert!(
        a.starts_with("catalog-p-deepseek-") && a.ends_with(".tsv"),
        "{a}"
    );
    let (b, c) = (local::block_file("a/b"), local::block_file("a_b"));
    assert!(b.starts_with("catalog-p-a_b-") && b != c, "{b} {c}");
    let long = local::block_file(&"x".repeat(300));
    assert!(long.len() < 140, "{long}");
}

/// 默认的一档（旧程序不读）：取了档位的那一项写了 `default` 的规整好记下；不是字的不理，不算坏。
#[test]
fn a_default_effort_is_read_where_written() {
    let text = r#"{"p": {"models": {
            "a": {"reasoning_options": [{"type": "toggle"}, {"type": "effort", "values": ["none", "low", "high"], "default": "none"}]},
            "b": {"reasoning_options": [{"type": "effort", "values": ["low"], "default": 3}]},
            "c": {"reasoning_options": [{"type": "effort", "values": ["low"]}]}
        }}}"#;
    assert_eq!(
        entry(text, "p", "a").and_then(|m| m.effort).as_deref(),
        Some("off")
    );
    assert_eq!(entry(text, "p", "b").expect("不算坏").effort, None);
    assert_eq!(entry(text, "p", "c").expect("有").effort, None);
}

fn texts(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_owned()).collect()
}

#[test]
fn the_toggle_counts_only_where_the_profile_can_say_it() {
    let info = |levels: &[&str], toggle: bool| Info {
        reasoning: Some(Reasoning {
            levels: texts(levels),
            toggle,
        }),
        ..Info::default()
    };
    let both = info(&["low", "high", "max"], true);
    assert_eq!(
        levels(&both, true),
        texts(&["off", "low", "high", "max"]),
        "能关的多一档 off，在最前面"
    );
    assert_eq!(
        levels(&both, false),
        texts(&["low", "high", "max"]),
        "档案没写开关的，目录的开关不算"
    );
    assert_eq!(
        levels(&info(&[], true), true),
        texts(&["off", "on"]),
        "只有开关的是 off、on"
    );
    assert!(levels(&info(&[], true), false).is_empty());
    assert_eq!(
        levels(&info(&["off", "low"], true), true),
        texts(&["off", "low"]),
        "已经有 off 的不再加"
    );
    assert_eq!(
        levels(&info(&["off", "low"], false), false),
        texts(&["off", "low"]),
        "目录写 none 的照样能关"
    );
    assert_eq!(levels(&info(&["low"], false), true), texts(&["low"]));
    assert!(
        levels(&Info::default(), true).is_empty(),
        "没有思考强度的一档都没有"
    );
}
