//! 目录怎么读、怎么查（从 litemiyu `lm-kernel/src/models/catalog/tests.rs`、`effort/tests.rs` 搬来，期望不改）：真目录裁出来的
//! 一份读得进、坏的模型跳过、不认识的格不理、`limit.input` 比 `context` 小的取小的。
//!
//! 2026-12-01 帮手一百一十八：缓存里不再有原文和名字索引。备缓存一律走取到以后的那一段（[`take_in`]，盘上留下的和真取一次一样）：
//! 查一个模型先照它备好（`want` 里带上它），再查；看「读进了哪几家、哪些模型」照清单和落了盘的那几家的资料看。期望不改。

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// 裁出来的真目录（从 litemiyu `lm-kernel/testdata/models/` 原样拷来）。
pub(super) const TRIMMED: &str = include_str!("testdata/models-dev-trimmed.json");

/// 测试用的缓存目录：`target/lm2-test/catalog/<名字>-<序号>`，先清空（同一个名字调几次各是各的）。
pub(super) fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/catalog"
    ))
    .join(format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("models")).expect("建得了");
    dir
}

/// 要这几个模型、这几家（编号一样就认出它）的 `Want`。
pub(super) fn want(queries: &[Query<'_>], providers: &[&str]) -> Want {
    let mut want = Want {
        models: queries.iter().map(Asked::of).collect(),
        providers: providers
            .iter()
            .map(|p| Asking {
                provider: (*p).to_owned(),
                base_url: None,
                catalog: None,
            })
            .collect(),
        extra: Vec::new(),
    };
    want.tidy();
    want
}

/// 缓存里照 `want` 备好正文 `text`（读不懂的什么都不写），交回缓存目录。
pub(super) fn seed(name: &str, text: &str, want: &Want) -> PathBuf {
    let cache = scratch(name);
    let _ = take_in(
        &cache,
        "http://test.invalid/api.json",
        &mut text.as_bytes(),
        want,
    );
    cache
}

/// 查一个模型：照它备好正文 `text` 再查（同「本地没有，取一次，再查」）。
pub(super) fn look(text: &str, q: &Query<'_>) -> Option<Info> {
    let cache = seed("look", text, &want(std::slice::from_ref(q), &[]));
    let found = status(&cache, q);
    let _ = std::fs::remove_dir_all(&cache);
    match found {
        Status::Known(info) => info,
        Status::Missing => None,
    }
}

/// 目录里那一家的那一条（手写指定那一层：只认一模一样的）。
pub(super) fn entry(text: &str, provider: &str, model: &str) -> Option<Info> {
    let written = format!("{provider}/{model}");
    look(
        text,
        &Query {
            provider: "anyone",
            model: "anything",
            model_catalog: Some(&written),
            ..Query::default()
        },
    )
}

/// 读进了哪几家（照清单的先后）、哪些模型（供应商，模型名；照每一家的先后）：每一家都要，落盘以后看。
pub(super) fn indexed(text: &str) -> (Vec<String>, Vec<(String, String)>) {
    let cache = seed("indexed", text, &Want::default());
    let providers: Vec<String> = local::Local::open(&dir(&cache))
        .map(|l| l.rows.iter().map(|r| r.id.clone()).collect())
        .unwrap_or_default();
    let ids: Vec<&str> = providers.iter().map(String::as_str).collect();
    let cache = seed("indexed-all", text, &want(&[], &ids));
    let local = local::Local::open(&dir(&cache)).expect("读得了");
    let mut models = Vec::new();
    for id in &providers {
        let block = local.block(id).expect("落了盘");
        models.extend(block.names().map(|(n, _)| (id.clone(), n.to_owned())));
    }
    (providers, models)
}

fn strings(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_owned()).collect()
}

#[test]
fn the_trimmed_real_catalog_reads_with_the_broken_model_skipped() {
    let (providers, models) = indexed(TRIMMED);
    assert!(
        !models.iter().any(|(_, m)| m == "deepseek-broken"),
        "窗口写成字的坏模型跳过"
    );
    assert_eq!(providers.len(), 10);
    assert_eq!(models.len(), 22);
    let deepseek = entry(TRIMMED, "deepseek", "deepseek-flash").expect("有");
    assert_eq!(deepseek.npm.as_deref(), Some("@ai-sdk/openai-compatible"));
    assert_eq!(deepseek.api.as_deref(), Some("https://api.deepseek.com"));
    // 用得上的格一格格读对；不认识的（`description` 这些）不理。
    let flash = deepseek;
    assert_eq!(flash.name.as_deref(), Some("DeepSeek V4.1 Flash"));
    assert_eq!(flash.family.as_deref(), Some("deepseek-flash"));
    assert_eq!(flash.tool_call, Some(true));
    assert_eq!(
        flash.inputs.map(|i| i.names().collect::<Vec<_>>()),
        Some(vec!["text", "image"])
    );
    assert!(flash.sees_images());
    assert_eq!(
        (flash.window, flash.max_output),
        (Some(1_000_000), Some(393_216))
    );
    assert_eq!(
        flash.reasoning,
        Some(Reasoning {
            levels: strings(&["low", "high", "max"]),
            toggle: true,
        })
    );
    assert_eq!(flash.status, None);
    assert_eq!(flash.release_date.as_deref(), Some("2026-09-10"));
    assert_eq!(flash.temperature, Some(true));
    let price = flash.price.as_ref().expect("有价");
    assert_eq!(price.rates.input, Some(0.15));
    assert_eq!(price.rates.cache_write, None);
    assert_eq!(price.reasoning, Some(0.6));
    assert_eq!(price.currency, "USD");
    assert_eq!(
        entry(TRIMMED, "deepseek", "deepseek-v4-flash").and_then(|m| m.status),
        Some("deprecated".to_owned())
    );
    // 窗口取 `limit.context` 和 `limit.input` 里小的那个。
    let hy3 = entry(TRIMMED, "deepinfra", "tencent/Hy3").expect("有");
    assert_eq!((hy3.window, hy3.max_output), (Some(192_000), Some(128_000)));
    assert_eq!(hy3.reasoning, None, "空的 reasoning_options 是没有");
    // 分档、超过 20 万的价。
    let sonnet = entry(TRIMMED, "aihubmix", "claude-sonnet-4-5").expect("有");
    let price = sonnet.price.as_ref().expect("有价");
    assert_eq!(price.tiers.len(), 1);
    assert_eq!(price.tiers[0].size, 200_000);
    assert_eq!(price.tiers[0].rates.input, Some(6.6));
    assert_eq!(price.over_200k.and_then(|rates| rates.output), Some(24.75));
}

#[test]
fn the_catalog_finds_names_and_normalized_names_in_byte_order() {
    let (_, models) = indexed(TRIMMED);
    let mut named: Vec<&str> = models
        .iter()
        .filter(|(_, m)| m == "deepseek-v4.1-flash")
        .map(|(p, _)| p.as_str())
        .collect();
    named.sort();
    assert_eq!(named, ["above", "aihubmix", "opencode", "opencode-go"]);
    let normal = models
        .iter()
        .filter(|(_, m)| matching::normalize(m) == "deepseek-v4-1-flash")
        .count();
    assert_eq!(normal, 4);
    let hy3: Vec<&(String, String)> = models
        .iter()
        .filter(|(_, m)| matching::normalize(m) == "hy3")
        .collect();
    assert_eq!(hy3, [&("deepinfra".to_owned(), "tencent/Hy3".to_owned())]);
}

#[test]
fn odd_fields_are_read_the_cautious_way() {
    let text = r#"{
        "p": {"id": "p", "models": {
            "toggle": {"reasoning_options": [{"type": "toggle"}], "modalities": {"input": ["video", "text", "audio", "smell", "pdf"]}},
            "null-level": {"reasoning_options": [{"type": "effort", "values": [null, "low", "high"]}]},
            "off-by-name": {"reasoning_options": [{"type": "effort", "values": ["none", "disabled", "low"]}]},
            "budget-only": {"reasoning_options": [{"type": "budget_tokens", "min": 1024}]},
            "input-only": {"limit": {"input": 5000}},
            "zero": {"limit": {"context": 0, "output": 0}},
            "tiered": {"cost": {"input": 1, "tiers": [{"input": 2, "tier": {"type": "other", "size": 9}}]}},
            "bad-limit": {"limit": {"context": -1}},
            "bad-cost": {"cost": {"input": "cheap"}},
            "bad-tools": {"tool_call": "yes"}
        }},
        "q": {"env": "NOT_A_LIST", "models": {}}
    }"#;
    let (providers, models) = indexed(text);
    assert_eq!(providers, ["p"], "q 自己的格坏了，整家跳过");
    let names: Vec<&str> = models.iter().map(|(_, m)| m.as_str()).collect();
    assert_eq!(
        names,
        [
            "toggle",
            "null-level",
            "off-by-name",
            "budget-only",
            "input-only",
            "zero",
            "tiered"
        ],
        "bad-cost、bad-limit、bad-tools 跳过"
    );
    let model = |name: &str| entry(text, "p", name).expect("有");
    assert_eq!(
        model("toggle").reasoning,
        Some(Reasoning {
            levels: Vec::new(),
            toggle: true
        }),
        "只有开关的：没有档位，开关记下"
    );
    assert_eq!(
        model("off-by-name").reasoning,
        Some(Reasoning {
            levels: strings(&["off", "low"]),
            toggle: false
        }),
        "none、disabled 读成 off，重复的只留第一个"
    );
    assert_eq!(
        model("budget-only").reasoning,
        None,
        "只有思考预算的没有档位"
    );
    assert_eq!(
        model("toggle")
            .inputs
            .map(|i| i.names().collect::<Vec<_>>()),
        Some(vec!["text", "pdf", "audio", "video"]),
        "认得的几种照固定的先后，认不得的不要"
    );
    assert_eq!(
        model("null-level").reasoning.map(|r| r.levels),
        Some(strings(&["low", "high"])),
        "写了 null 的那一级不算，整个模型照读"
    );
    assert_eq!(model("input-only").window, Some(5000));
    assert_eq!(
        (model("zero").window, model("zero").max_output),
        (None, None)
    );
    let tiered = model("tiered").price.expect("有价");
    assert!(tiered.tiers.is_empty(), "不认识的档不理");
    assert_eq!(model("tiered").inputs, None);
    assert!(entry(text, "p", "bad-cost").is_none());
}

#[test]
fn a_catalog_that_is_not_a_table_of_providers_is_unreadable() {
    for text in [
        "",
        "[]",
        "{\"p\": 1",
        "not json",
        "{\"p\": {}} x",
        "\u{feff}{}",
    ] {
        let mut src = text.as_bytes();
        let taken = take::pass(&mut lm2_json::Reader::new(&mut src), &Want::default());
        assert!(taken.is_err(), "读不了：{text:?}");
        assert_eq!(entry(text, "p", "m"), None);
    }
    let mut src = &b"{}"[..];
    let taken = take::pass(&mut lm2_json::Reader::new(&mut src), &Want::default());
    assert_eq!(
        taken.ok().map(|t| t.rows.len()),
        Some(0),
        "空的也读得进，一家都没有"
    );
    let cache = scratch("empty");
    assert!(
        take_in(&cache, "u", &mut &b"{}"[..], &Want::default()).is_err(),
        "一家供应商都没有的当不是目录"
    );
    assert_eq!(entry("{}", "p", "m"), None, "一家供应商都没有的当没有目录");
}

/// 模型自己的包名、交错思考：`provider.npm`、`interleaved` 写成 `{"field": …}` 的取字段名，`true` 和别的写法当没写。
/// 和旧程序不一样的一处：模型没写包名的，[`Info::npm`] 照那一家的（旧的资料里是空的，合资料时才补）。
#[test]
fn a_model_carries_its_own_package_and_interleaved_field() {
    let model = |provider: &str, name: &str| entry(TRIMMED, provider, name).expect("有");
    assert_eq!(
        model("opencode-go", "minimax-m3").npm.as_deref(),
        Some("@ai-sdk/anthropic")
    );
    assert_eq!(
        model("opencode-go", "gpt-5.6-luna").npm.as_deref(),
        Some("@ai-sdk/openai")
    );
    assert_eq!(
        model("opencode", "gemini-3-pro").npm.as_deref(),
        Some("@ai-sdk/google")
    );
    let flash = model("opencode-go", "deepseek-v4.1-flash");
    assert_eq!(
        flash.npm.as_deref(),
        Some("@ai-sdk/openai-compatible"),
        "没写的照这一家的"
    );
    assert_eq!(flash.interleaved.as_deref(), Some("reasoning_content"));
    assert_eq!(model("opencode-go", "minimax-m3").interleaved, None);
    assert_eq!(
        model("aihubmix", "claude-sonnet-4-5").interleaved,
        None,
        "写成 true 的说不出字段"
    );
    let odd = r#"{"p": {"models": {
            "details": {"interleaved": {"field": "reasoning_details"}},
            "number": {"interleaved": {"field": 3}},
            "no-npm": {"provider": {"api": "https://x.invalid"}}
        }}}"#;
    assert_eq!(indexed(odd).1.len(), 3, "一个都没跳过");
    assert_eq!(
        entry(odd, "p", "details")
            .and_then(|m| m.interleaved)
            .as_deref(),
        Some("reasoning_details")
    );
    assert_eq!(entry(odd, "p", "number").expect("有").interleaved, None);
    assert_eq!(entry(odd, "p", "no-npm").expect("有").npm, None);
}

#[test]
fn inputs_are_switches() {
    let inputs = Inputs::of(["video", "text", "smell", "image"]);
    assert_eq!(
        inputs.names().collect::<Vec<_>>(),
        ["text", "image", "video"]
    );
    assert!(inputs.has("image") && !inputs.has("pdf") && !inputs.has("smell"));
    assert!(Inputs::of([]).is_empty());
}

/// 旧的「写得一样的价格、思考强度共用一份」守的是内存里的存法；不靠存法的那一半照搬：读不懂的跳过，读出来的对。
#[test]
fn prices_and_reasoning_read_and_bad_ones_skip_the_model() {
    let cost = r#"{"input": 1, "output": 2}"#;
    let effort = r#"[{"type": "effort", "values": ["low", "high"]}]"#;
    let text = format!(
        r#"{{"p": {{"models": {{
            "a": {{"cost": {cost}, "reasoning_options": {effort}}},
            "b": {{"cost": {cost}, "reasoning_options": {effort}}},
            "c": {{"cost": {{"input": 3}}, "reasoning_options": [{{"type": "toggle"}}]}},
            "d": {{"cost": {{"input": "much"}}}},
            "e": {{"reasoning_options": "fast"}}
        }}}}}}"#
    );
    let names: Vec<String> = indexed(&text).1.into_iter().map(|(_, m)| m).collect();
    assert_eq!(names, ["a", "b", "c"], "d、e 跳过");
    let (a, b, c) = (
        entry(&text, "p", "a").expect("有"),
        entry(&text, "p", "b").expect("有"),
        entry(&text, "p", "c").expect("有"),
    );
    assert_eq!(a.price, b.price);
    assert_ne!(a.price, c.price);
    assert_eq!(c.price.as_ref().and_then(|p| p.rates.input), Some(3.0));
    assert_eq!(
        a.reasoning.as_ref().map(|r| r.levels.clone()),
        Some(strings(&["low", "high"]))
    );
    let rc = c.reasoning.expect("有开关");
    assert!(rc.toggle && rc.levels.is_empty());
}

/// 一家的模型照名字的字节排（旧的模型表是排好的一排；这里是 [`provider_models`] 列出来的）。
#[test]
fn a_provider_s_models_are_listed_by_name() {
    let text = r#"{"p": {"models": {"b-2": {}, "a-1": {}, "B-0": {}}}}"#;
    let cache = seed("sorted", text, &want(&[], &["p"]));
    let q = Query {
        provider: "p",
        ..Query::default()
    };
    assert_eq!(provider_models(&cache, &q), ["B-0", "a-1", "b-2"]);
    let nobody = Query {
        provider: "nobody",
        ..Query::default()
    };
    assert!(
        provider_models(&cache, &nobody).is_empty(),
        "认不出的是空的"
    );
    assert!(
        provider_models(&scratch("sorted-none"), &q).is_empty(),
        "没有目录"
    );
    assert_eq!(
        provider_models_known(&scratch("sorted-none"), &q),
        None,
        "没有目录：本地答不了"
    );
}

/// 目录是从网上取来的外来数据：编号、模型名里有控制字符的跳过；显示名、地址这些给人看的字里的控制字符去掉，别的字照留。
#[test]
fn control_characters_from_the_network_never_reach_the_screen() {
    let text = r#"{
        "bad\u001b[2J": {"models": {"m": {}}},
        "ok": {
            "name": "Good\u001b]0;title\u0007 Name",
            "env": ["OK_API_KEY\n"],
            "api": "https://api.example.com/v1\r",
            "doc": "https://example.com/\u0000doc",
            "npm": "@ai-sdk/openai-compatible\t",
            "models": {
                "line\nbreak": {},
                "fine/模型 \"x\"": {
                    "name": "名字\u001b[31m红\u009b",
                    "family": "fam\b",
                    "status": "beta\u001b",
                    "release_date": "2026-01-01\u007f"
                }
            }
        }
    }"#;
    let cache = seed("controls", text, &Want::default());
    let local = local::Local::open(&dir(&cache)).expect("读得了");
    let names: Vec<(String, String)> = local
        .rows
        .iter()
        .map(|r| (r.id.clone(), r.name.clone()))
        .collect();
    assert_eq!(names, [("ok".to_owned(), "Good]0;title Name".to_owned())]);
    assert_eq!(
        indexed(text).1,
        [("ok".to_owned(), "fine/模型 \"x\"".to_owned())]
    );
    let model = entry(text, "ok", "fine/模型 \"x\"").expect("怪字（不是控制字符）照留");
    assert_eq!(model.api.as_deref(), Some("https://api.example.com/v1"));
    assert_eq!(model.npm.as_deref(), Some("@ai-sdk/openai-compatible"));
    assert_eq!(model.name.as_deref(), Some("名字[31m红"));
    assert_eq!(model.family.as_deref(), Some("fam"));
    assert_eq!(model.status.as_deref(), Some("beta"));
    assert_eq!(model.release_date.as_deref(), Some("2026-01-01"));
}

#[test]
fn none_and_disabled_read_as_off_and_repeats_are_dropped() {
    assert_eq!(entry::normalize("none"), "off");
    assert_eq!(entry::normalize("disabled"), "off");
    assert_eq!(entry::normalize("minimal"), "minimal");
    assert_eq!(
        entry::effort_levels(&strings(&["none", "low", "disabled", "low", "high"])),
        strings(&["off", "low", "high"])
    );
}
