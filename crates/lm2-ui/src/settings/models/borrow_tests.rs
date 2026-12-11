//! 认出的那一家在目录里没有这个模型、别家有（CM-1，2026-12-11）：配置界面列的资料（看图、窗口）照会话用的同一套四层借别家的，
//! 不再当成只收文字。项目主人经 opencode-go 用 `gemini-4-hydrogen` 发图，手机上说「当前模型不支持图片输入」：opencode-go 的
//! `/models` 列出了它，目录里 opencode-go 那一家没收，google 等几家收了。这里的目录是照那个样子写的小目录。

use lm2_core::setup::Paths;

use super::super::nav::Use;
use super::super::pick::{Choice, Item, Pick};
use super::{Scratch, open};

/// 认出的那一家（`ogo`）只收了 `gemini-x-argon`；`gemini-x-hydrogen` 原厂 google 看得了图，照字节排在前面的 `aaa-relay`
/// 只收文字（冲突）；`google/gemini-x-hydrogen` 只有网关 `mmm-gw` 这样写；`plain-9b` 没有原厂，两家冲突。
const CATALOG: &str = r#"{
  "aaa-relay": {"id": "aaa-relay", "name": "AAA", "npm": "@ai-sdk/openai-compatible", "api": "https://aaa.invalid/v1", "env": [], "models": {
    "gemini-x-hydrogen": {"family": "gemini", "modalities": {"input": ["text"]}, "limit": {"context": 200000, "output": 8000}, "cost": {"input": 9, "output": 9}},
    "plain-9b": {"modalities": {"input": ["text", "image"]}, "limit": {"context": 32000, "output": 4000}, "cost": {"input": 1, "output": 1}}
  }},
  "google": {"id": "google", "name": "Google", "npm": "@ai-sdk/google", "env": [], "models": {
    "gemini-x-hydrogen": {"family": "gemini", "modalities": {"input": ["text", "image", "pdf"]}, "limit": {"context": 1048576, "output": 65536}, "cost": {"input": 2, "output": 12}}
  }},
  "mmm-gw": {"id": "mmm-gw", "name": "MMM", "npm": "@ai-sdk/openai-compatible", "api": "https://mmm.invalid/v1", "env": [], "models": {
    "google/gemini-x-hydrogen": {"family": "gemini", "modalities": {"input": ["text", "image"]}, "limit": {"context": 900000, "output": 8000}}
  }},
  "ogo": {"id": "ogo", "name": "OGo", "npm": "@ai-sdk/openai-compatible", "api": "https://ogo.invalid/v1", "env": [], "models": {
    "gemini-x-argon": {"family": "gemini", "modalities": {"input": ["text", "image"]}, "limit": {"context": 1000000, "output": 65536}, "cost": {"input": 1, "output": 2}}
  }},
  "zzz-relay": {"id": "zzz-relay", "name": "ZZZ", "npm": "@ai-sdk/openai-compatible", "api": "https://zzz.invalid/v1", "env": [], "models": {
    "plain-9b": {"modalities": {"input": ["text"]}, "limit": {"context": 64000, "output": 4000}}
  }}
}"#;

/// `ogo` 这一家照编号认出目录里的 `ogo`，`/models` 报了 `listed` 这几个；缓存里照这一刻的配置和列表备好目录（同真取一次）。
fn listed(scratch: &Scratch, listed: &[&str]) -> Paths {
    let paths = scratch.paths();
    std::fs::write(
        paths.config_file(),
        "[providers.ogo]\nkey = { secret = \"ogo\" }\n\n[models]\nchat = \"ogo/gemini-x-argon\"\n",
    )
    .unwrap();
    let names: Vec<String> = listed.iter().map(|n| (*n).to_owned()).collect();
    crate::compat::providers::lists::store(&paths, "ogo", &names).unwrap();
    let doc = lm2_core::setup::config(&paths).unwrap().unwrap();
    let lists = crate::compat::providers::lists::stored(&paths);
    let want = lm2_core::catalog::Want::from_config(&paths, &doc, &lists);
    lm2_core::catalog::take_in(
        &paths.cache,
        "http://test.invalid/api.json",
        &mut CATALOG.as_bytes(),
        &want,
    )
    .unwrap();
    paths
}

/// 配置界面列的 `ogo` 每个模型：名字 → （看不看得了图，窗口）。
fn seen(paths: &Paths) -> Vec<(String, bool, Option<u64>)> {
    let settings = open(paths.clone());
    let models = settings.models.as_ref().expect("开着供应商和模型那一页");
    models
        .data
        .provider("ogo")
        .expect("配了这一家")
        .models
        .iter()
        .map(|m| (m.name.clone(), m.sees(), m.window()))
        .collect()
}

fn one(all: &[(String, bool, Option<u64>)], name: &str) -> (bool, Option<u64>) {
    let (_, sees, window) = all
        .iter()
        .find(|(n, _, _)| n == name)
        .unwrap_or_else(|| panic!("列了 {name}：{all:?}"));
    (*sees, *window)
}

/// 本家有的照本家；本家没有、别家有的照别家借（原厂 google 的，不照字节排在前面、只收文字的 `aaa-relay`）；
/// 选看图模型的窗里列得出它。
#[test]
fn a_model_its_own_provider_lacks_borrows_what_it_sees_from_another_本家没有借别家() {
    let scratch = Scratch::new("borrow");
    let paths = listed(&scratch, &["gemini-x-argon", "gemini-x-hydrogen"]);
    let all = seen(&paths);
    assert_eq!(
        one(&all, "gemini-x-argon"),
        (true, Some(1_000_000)),
        "本家有的照本家"
    );
    assert_eq!(
        one(&all, "gemini-x-hydrogen"),
        (true, Some(1_048_576)),
        "本家没有的照原厂 google 的：{all:?}"
    );
    let settings = open(paths.clone());
    let view = &settings.models.as_ref().unwrap().data;
    let items = Pick::open(Use::Vision, view).items(view);
    assert!(
        items.iter().any(
            |i| matches!(i, Item::Choice { reference, tag: Choice::Model(_, true), .. }
            if reference == "ogo/gemini-x-hydrogen")
        ),
        "看图模型列得出它：{items:?}"
    );
}

/// 几家冲突：有原厂的照原厂（上一条）；没有原厂的照编号的字节序取第一家（`aaa-relay` 看得了图、窗口 32000，不照
/// `zzz-relay`），同会话里查的一样。
#[test]
fn without_a_vendor_the_first_provider_by_id_decides_几家冲突照字节序() {
    let scratch = Scratch::new("conflict");
    let paths = listed(&scratch, &["plain-9b"]);
    let all = seen(&paths);
    assert_eq!(one(&all, "plain-9b"), (true, Some(32_000)), "{all:?}");
    let info = lm2_core::catalog::lookup(
        &paths.cache,
        &lm2_core::catalog::Query {
            provider: "ogo",
            model: "plain-9b",
            ..Default::default()
        },
    )
    .expect("会话里查得到");
    assert_eq!(info.matched.provider, "aaa-relay");
    assert_eq!(info.price, None, "照字节序挑的不借价格");
}

/// 带前缀的写法：`google/…` 照一模一样写着它的网关；`gemini/…`、`…-preview` 去掉前缀、后缀以后照原厂；哪家都没有的照只收
/// 文字、没有窗口（同改之前）。
#[test]
fn prefixed_and_suffixed_names_borrow_too_and_unknown_ones_stay_text_带前缀() {
    let scratch = Scratch::new("prefixed");
    let paths = listed(
        &scratch,
        &[
            "google/gemini-x-hydrogen",
            "gemini/gemini-x-hydrogen",
            "gemini-x-hydrogen-preview",
            "nobody-7b",
        ],
    );
    let all = seen(&paths);
    assert_eq!(
        one(&all, "google/gemini-x-hydrogen"),
        (true, Some(900_000)),
        "{all:?}"
    );
    assert_eq!(
        one(&all, "gemini/gemini-x-hydrogen"),
        (true, Some(1_048_576)),
        "{all:?}"
    );
    assert_eq!(
        one(&all, "gemini-x-hydrogen-preview"),
        (true, Some(1_048_576)),
        "{all:?}"
    );
    assert_eq!(one(&all, "nobody-7b"), (false, None), "{all:?}");
}
