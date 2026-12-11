//! 供应商自己列出、目录里这一家没收、别家收了的模型（CM-1，2026-12-11）：换到它以后照别家的资料看得了图，图照原样发给它，
//! 不当成看不了图。项目主人经 opencode-go 用 `gemini-4-hydrogen` 发图时遇到的样子：这里的 `ogo` 只收了 `gemini-x-argon`，
//! 原厂 google 收了 `gemini-x-hydrogen`，照字节排在前面的 `aaa-relay` 也收了它、只收文字。

use std::collections::BTreeMap;

use serde_json::json;

use super::{Editor, prompt};
use crate::cli::{Home, serve, stream};
use crate::replies::says;

const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGBgAAAABQABh6FO1AAAAABJRU5ErkJggg==";

const CATALOG: &str = r#"{
  "aaa-relay": {"id": "aaa-relay", "name": "AAA", "npm": "@ai-sdk/openai-compatible", "api": "https://aaa.invalid/v1", "env": [], "models": {
    "gemini-x-hydrogen": {"family": "gemini", "modalities": {"input": ["text"]}, "limit": {"context": 200000, "output": 8000}}
  }},
  "google": {"id": "google", "name": "Google", "npm": "@ai-sdk/google", "env": [], "models": {
    "gemini-x-hydrogen": {"family": "gemini", "modalities": {"input": ["text", "image"]}, "limit": {"context": 1048576, "output": 65536}}
  }},
  "ogo": {"id": "ogo", "name": "OGo", "npm": "@ai-sdk/openai-compatible", "api": "https://ogo.invalid/v1", "env": [], "models": {
    "gemini-x-argon": {"family": "gemini", "modalities": {"input": ["text", "image"]}, "limit": {"context": 1000000, "output": 65536}}
  }}
}"#;

#[test]
fn a_listed_model_its_provider_lacks_in_the_catalog_still_gets_the_picture_本家目录没有也能发图() {
    let server = serve(vec![stream(says(&["看到了"]))]);
    let home = Home::new(None);
    home.write_config(&format!(
        "[providers.ogo]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [models]\nchat = \"ogo/gemini-x-argon\"\n",
        server.base_url
    ));
    // 这一家的 `/models` 报了两个（存下的列表，同配置界面、`/model` 拉到以后存的），缓存里照这一刻的配置和列表备好目录。
    let paths = lm2_core::setup::Paths::under(&home.data);
    let listed = ["gemini-x-argon", "gemini-x-hydrogen"];
    let lists_dir = paths.model_cache().join("providers");
    std::fs::create_dir_all(&lists_dir).expect("建得了");
    let ids: Vec<String> = listed
        .iter()
        .map(|n| format!(r#"{{"id":"{n}"}}"#))
        .collect();
    std::fs::write(
        lists_dir.join("ogo.json"),
        format!(
            r#"{{"fetched":"2026-12-11T00:00:00Z","models":[{}]}}"#,
            ids.join(",")
        ),
    )
    .expect("写得进");
    let doc = lm2_core::setup::config(&paths)
        .expect("读得了")
        .expect("有配置");
    let lists: BTreeMap<String, Vec<String>> = BTreeMap::from([(
        "ogo".to_owned(),
        listed.iter().map(|n| (*n).to_owned()).collect(),
    )]);
    let want = lm2_core::catalog::Want::from_config(&paths, &doc, &lists);
    lm2_core::catalog::take_in(
        &paths.cache,
        "http://127.0.0.1:9/api.json",
        &mut CATALOG.as_bytes(),
        &want,
    )
    .expect("备得好目录");

    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request(
        "session/set_config_option",
        json!({"sessionId": session, "configId": "model", "value": "ogo/gemini-x-hydrogen"}),
    );
    let set = editor.answer(id);
    assert_eq!(
        set["result"]["configOptions"][0]["currentValue"], "ogo/gemini-x-hydrogen",
        "列得出、换得上：{set}"
    );
    let mut picture = prompt(&session, "图里是什么");
    picture["prompt"]
        .as_array_mut()
        .expect("是一串")
        .push(json!({"type": "image", "mimeType": "image/png", "data": PIXEL}));
    let id = editor.request("session/prompt", picture);
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let talks = server.talks();
    assert_eq!(talks.len(), 1, "{talks:?}");
    assert!(
        talks[0].contains(r#""model":"gemini-x-hydrogen""#),
        "{}",
        talks[0]
    );
    assert!(
        talks[0].contains("image_url") && !talks[0].contains("cannot view images"),
        "图照原样发给它：{}",
        talks[0]
    );
    assert_eq!(editor.close(), Some(0));
}
