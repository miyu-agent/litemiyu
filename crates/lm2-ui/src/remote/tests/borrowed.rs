//! 手机上列模型（`_litemiyu/providers/refresh`）也照 CM-1 办（2026-12-11 帮手一百四十七）：取目录的那一趟还不知道供应商会列出
//! 哪些模型，新列出来的模型本地没有答案（第 3、4 层只算要的那几个）；拉到列表以后补取一次，资料才照别家借得上（项目主人经
//! opencode-go 用 `gemini-4-hydrogen` 时被告知看不了图）。这里的 `ogo` 只收了 `gemini-x-argon`，原厂 google 收了看得了图的
//! `gemini-x-hydrogen`；同样的列表再列一次不再取。目录、供应商都是本机的假服务。

use std::sync::atomic::Ordering;

use super::net::{UPDATE, catalog_config, serve_catalog};
use super::{Home, Talk, provider, served_listing};
use crate::json::{Value, json};

const CATALOG: &str = r#"{
  "google": {"id": "google", "name": "Google", "npm": "@ai-sdk/google", "env": [], "models": {
    "gemini-x-hydrogen": {"family": "gemini", "modalities": {"input": ["text", "image"]}, "limit": {"context": 1048576, "output": 65536}}
  }},
  "ogo": {"id": "ogo", "name": "OGo", "npm": "@ai-sdk/openai-compatible", "api": "https://ogo.invalid/v1", "env": [], "models": {
    "gemini-x-argon": {"family": "gemini", "modalities": {"input": ["text", "image"]}, "limit": {"context": 1000000, "output": 65536}}
  }}
}"#;

/// 回答里 `ogo` 那一家名叫 `name` 的模型。
fn row(answer: &Value, name: &str) -> Value {
    answer["models"]
        .as_array()
        .and_then(|all| all.iter().find(|m| m["id"] == name).cloned())
        .unwrap_or_else(|| panic!("回答里有 {name}：{answer}"))
}

#[test]
fn refreshing_a_list_that_names_new_models_fetches_what_they_lack_once_列表到了补取一次() {
    let server = served_listing(
        r#"{"data":[{"id":"gemini-x-argon"},{"id":"gemini-x-hydrogen"}]}"#,
        vec![],
    );
    let (url, count) = serve_catalog(CATALOG);
    let home = Home::new("borrowed-refresh");
    home.write_config(&format!(
        "{}\n[providers.ogo]\ncatalog = \"ogo\"\ndriver = \"openai-chat\"\nbase_url = \"{}\"\n\
         key = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n[models]\nchat = \"ogo/gemini-x-argon\"\n",
        catalog_config(&url),
        server.base_url
    ));
    let mut talk = Talk::start_with(&home, &UPDATE);
    talk.ok("_litemiyu/providers/catalog", json!({}));
    assert_eq!(
        count.load(Ordering::SeqCst),
        1,
        "取了一次目录，那时还没有列表"
    );
    let refreshed = talk.ok("_litemiyu/providers/refresh", json!({"id": "ogo"}));
    assert_eq!(
        count.load(Ordering::SeqCst),
        2,
        "新列出来的模型没有答案：补取一次：{refreshed}"
    );
    assert_eq!(
        row(&refreshed, "gemini-x-hydrogen")["images"],
        true,
        "本家目录没收的照 google 的借：{refreshed}"
    );
    assert_eq!(row(&refreshed, "gemini-x-argon")["images"], true);
    let listed = talk.ok("_litemiyu/providers/list", json!({}));
    assert_eq!(
        row(provider(&listed, "ogo"), "gemini-x-hydrogen")["images"],
        true,
        "{listed}"
    );
    talk.ok("_litemiyu/providers/refresh", json!({"id": "ogo"}));
    assert_eq!(count.load(Ordering::SeqCst), 2, "同样的列表再列一次不再取");
    talk.finish();
}
