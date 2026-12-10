//! 新旧对拍（2026-12-01 帮手一百一十八）：同一份目录、同一批查询，新的（一遍流式抽、答案落盘、照盘上的答）和旧的（`oracle.rs`：
//! 原文、名字索引、每查一次扫一遍）交出的资料一字不差（整个 [`Info`]，连对上的是哪一条），列一家的模型、每一家、认一家也一样。
//!
//! 语料：裁过的真目录、几份手写的（同名几家、认出的那一家在前缀那一层、同一家同一个名字写两遍、单段通用名、坏格、控制字符）。
//! 真目录（6.9 MB，不进仓库）和 `bench/catalog.py` 造的同样规模的那一份，照环境变量 `LM2_CATALOG_SNAPSHOT`（几个路径用 `:` 隔开）
//! 给的跑，没给的跳过；那一遍很慢（旧的每查一次扫一遍索引），要编 release 跑。

use super::oracle::Old;
use super::tests::{TRIMMED, seed, want};
use super::*;

/// 每个模型名造几种问法。
fn variants(name: &str, full: bool) -> Vec<String> {
    let mut out = vec![name.to_owned(), format!("{name}-preview")];
    if full {
        out.push(name.to_uppercase());
        out.push(name.replace('-', " "));
        out.push(format!("{name}-xxxx"));
        out.push(format!("厂/{name}"));
        out.push(name.rsplit('/').next().unwrap_or(name).to_owned());
    }
    out
}

/// 一个查询的有主的样子：配好的一家、模型名、手写的供应商目录、手写的模型目录、地址。
type Owned = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// 对拍一份目录：交回比了多少条、不一样的那几条（逐条写清）。
fn compare(name: &str, text: &str, full: bool) -> (usize, Vec<String>) {
    let Some(old) = Old::new(name, text) else {
        return (0, Vec::new());
    };
    let (providers, models) = old.indexed();
    let apis: std::collections::HashMap<String, Option<String>> =
        old.vendors().into_iter().map(|v| (v.id, v.api)).collect();
    let mut owned: Vec<Owned> = Vec::new();
    for (provider, model) in &models {
        for asked in variants(model, full) {
            owned.push((provider.clone(), asked.clone(), None, None, None));
            owned.push((
                "newapi".into(),
                asked.clone(),
                None,
                None,
                Some("https://relay.example.invalid/v1".into()),
            ));
            if full {
                if let Some(Some(api)) = apis.get(provider) {
                    owned.push(("relay".into(), asked.clone(), None, None, Some(api.clone())));
                }
                owned.push((
                    "mine".into(),
                    asked.clone(),
                    Some(provider.clone()),
                    None,
                    None,
                ));
            }
        }
        owned.push((
            "x".into(),
            "y".into(),
            None,
            Some(format!("{provider}/{model}")),
            None,
        ));
        owned.push((
            "x".into(),
            "y".into(),
            None,
            Some(format!("{provider}/nope")),
            None,
        ));
    }
    owned.sort();
    owned.dedup();
    let queries: Vec<Query<'_>> = owned
        .iter()
        .map(|(p, m, pc, mc, b)| Query {
            provider: p,
            model: m,
            provider_catalog: pc.as_deref(),
            model_catalog: mc.as_deref(),
            base_url: b.as_deref(),
        })
        .collect();
    let ids: Vec<&str> = providers.iter().map(String::as_str).collect();
    let cache = seed(name, text, &want(&queries, &ids));
    let mut differ = Vec::new();
    let mut count = 0;
    reading(&cache, || {
        for q in &queries {
            count += 1;
            let new = match status(&cache, q) {
                Status::Known(info) => info,
                Status::Missing => {
                    differ.push(format!("新的答不了：{q:?}"));
                    continue;
                }
            };
            let was = old.lookup(q);
            if new != was {
                differ.push(format!("{q:?}\n  新：{new:?}\n  旧：{was:?}"));
            }
            if q.model_catalog.is_none() {
                count += 1;
                let (n, o) = (provider_models(&cache, q), old.provider_models(q));
                if n != o {
                    differ.push(format!("列模型 {q:?}：新 {n:?} 旧 {o:?}"));
                }
            }
        }
        for id in &providers {
            count += 2;
            if models_of(&cache, id) != old.models_of(id) {
                differ.push(format!("一家的模型：{id}"));
            }
            if recognize(&cache, id, None, None) != old.recognize(id, None, None) {
                differ.push(format!("认一家：{id}"));
            }
        }
    });
    count += 1;
    if vendors(&cache) != Some(old.vendors()) {
        differ.push("每一家".to_owned());
    }
    let _ = std::fs::remove_dir_all(&cache);
    (count, differ)
}

/// 几份手写的：同名几家（有原厂、没原厂）、认出的那一家在前缀那一层、同名写两遍、单段通用名、家族落在原厂表的哪一行。
const HANDWRITTEN: &[&str] = &[
    r#"{"a": {"models": {"fast": {}, "fast-2": {}}}, "b": {"models": {"custom": {}}}}"#,
    r#"{"p": {"models": {"m": {"limit": {"context": 1}}, "m": {"limit": {"context": 2}}, "M": {}}}, "q": {"models": {"m": {"family": "qwen3"}}}}"#,
    r#"{"zz": {"api": "https://zz/v1", "models": {"glm-5": {"family": "glm"}, "glm-5-air": {}}},
        "zai": {"models": {"glm-5": {"family": "glm", "cost": {"input": 1}}}},
        "zhipuai": {"models": {"glm-5": {"family": "glm", "cost": {"input": 2}}, "GLM 5": {}}},
        "aa": {"models": {"glm-5": {"family": "kimi"}, "kimi-k3": {"family": "kimi"}}},
        "moonshotai-cn": {"models": {"kimi-k3": {}}},
        "openai": {"models": {"o3-mini": {}, "gpt-5": {"family": "gpt"}}},
        "bad": {"env": null, "models": {"glm-5": {}}}}"#,
    r#"{"r": {"api": "https://same/v1", "models": {"a-1-x": {}}}, "s": {"api": "https://same", "models": {"a-1": {}, "a-1-x-y": {}}},
        "t": {"models": {"a": {}, "a-1-x-y-z": {"family": "deepseek"}}}, "deepseek": {"models": {"a-1-x-y-z": {}}}}"#,
];

#[test]
fn new_and_old_agree_on_the_trimmed_and_handwritten_catalogs() {
    let mut all = Vec::new();
    let mut total = 0;
    for (at, text) in std::iter::once(TRIMMED)
        .chain(HANDWRITTEN.iter().copied())
        .enumerate()
    {
        let (count, differ) = compare(&format!("oracle-{at}"), text, true);
        assert!(count > 0, "第 {at} 份读不进");
        total += count;
        all.extend(differ);
    }
    assert!(
        all.is_empty(),
        "比了 {total} 条，{} 条不一样：\n{}",
        all.len(),
        all.join("\n")
    );
    assert!(total > 1000, "{total}");
}

/// 照 `LM2_CATALOG_SNAPSHOT` 给的几份（真目录、`bench/catalog.py` 造的）对拍，印比了多少条、哪几条不一样。
#[test]
#[ignore = "要给目录的路径，很慢：LM2_CATALOG_SNAPSHOT=… cargo test --release -p lm2-core -- --ignored snapshots"]
fn new_and_old_agree_on_snapshots() {
    let Ok(paths) = std::env::var("LM2_CATALOG_SNAPSHOT") else {
        return;
    };
    let mut all = Vec::new();
    for (at, path) in paths.split(':').enumerate() {
        let text = std::fs::read_to_string(path).expect("读得了");
        let started = std::time::Instant::now();
        let (count, differ) = compare(&format!("snapshot-{at}"), &text, false);
        println!(
            "{path}：比了 {count} 条，{} 条不一样，{:?}",
            differ.len(),
            started.elapsed()
        );
        for d in &differ {
            println!("  {d}");
        }
        all.extend(differ);
    }
    assert!(all.is_empty(), "{} 条不一样", all.len());
}
