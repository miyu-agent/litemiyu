//! 拉到了一家的模型列表以后照新的列表再看一次目录（CM-1，2026-12-11）：进页那一趟取目录时还不知道供应商会列出哪些模型，新列出来
//! 的模型本地没有答案（第 3、4 层只算要的那几个），补取一次以后资料才照别家借得上；同样的列表再来一次不再取。

use std::sync::atomic::Ordering;

use super::tests::{Scratch, fetched, serve, settings};

/// 认出的那一家（`ogo`）只收了 `gemini-x-argon`，原厂 google 收了看得了图的 `gemini-x-hydrogen`。
const CATALOG: &str = r#"{
  "google": {"id": "google", "name": "Google", "npm": "@ai-sdk/google", "env": [], "models": {
    "gemini-x-hydrogen": {"family": "gemini", "modalities": {"input": ["text", "image"]}, "limit": {"context": 1048576, "output": 65536}}
  }},
  "ogo": {"id": "ogo", "name": "OGo", "npm": "@ai-sdk/openai-compatible", "api": "https://ogo.invalid/v1", "env": [], "models": {
    "gemini-x-argon": {"family": "gemini", "modalities": {"input": ["text", "image"]}, "limit": {"context": 1000000, "output": 65536}}
  }}
}"#;

#[test]
#[optimize(size)]
fn a_list_that_names_new_models_fetches_what_they_lack_once_列表到了补取一次() {
    let scratch = Scratch::new("listed");
    let paths = scratch.paths();
    let (url, count) = serve(CATALOG);
    std::fs::write(
        paths.config_file(),
        format!(
            "[ui]\nlanguage = \"zh\"\n\n[providers.ogo]\nkey = {{ secret = \"ogo\" }}\n\n\
             [models]\nchat = \"ogo/gemini-x-argon\"\n\n[models.catalog]\nurl = \"{url}\"\n"
        ),
    )
    .unwrap();
    let mut settings = settings(&paths);
    settings.show_models();
    fetched(&mut settings);
    assert_eq!(count.load(Ordering::SeqCst), 1, "进页取了一次");
    let names = vec![
        "gemini-x-argon".to_owned(),
        "gemini-x-hydrogen😀".to_owned(),
        "gemini-x-hydrogen".to_owned(),
    ];
    settings.list_got("ogo", names.clone());
    settings.poll_catalog();
    fetched(&mut settings);
    assert_eq!(
        count.load(Ordering::SeqCst),
        2,
        "新列出来的模型没有答案：补取一次"
    );
    let sees = |settings: &crate::settings::Settings, name: &str| {
        let models = settings.models.as_ref().expect("开着供应商和模型那一页");
        let model = models
            .data
            .provider("ogo")
            .expect("配了这一家")
            .models
            .iter()
            .find(|m| m.name == name)
            .unwrap_or_else(|| panic!("列了 {name}"))
            .clone();
        (model.sees(), model.window())
    };
    assert_eq!(
        sees(&settings, "gemini-x-hydrogen"),
        (true, Some(1_048_576)),
        "照原厂借的"
    );
    assert_eq!(
        sees(&settings, "gemini-x-hydrogen😀"),
        (false, None),
        "哪家都没有的照旧"
    );
    settings.list_got("ogo", names);
    settings.poll_catalog();
    fetched(&mut settings);
    assert_eq!(
        count.load(Ordering::SeqCst),
        2,
        "同样的列表再来一次：都有答案了，不再取"
    );
}
