//! 手动加的模型（MM-1，2026-12-04）：报得出列表的那一家，标了 `added = true` 的照样列（在报上来的前面、能删），只写了资料的照
//! LM-50 不列；按 `n` 加的写上 `added`，改它的资料不弄丢 `added`。

use crate::term::event::KeyCode;

use super::{Scratch, open, press, typed, written};
use crate::compat::config::Value;

const CONFIG: &str = "[providers.fake]\nbase_url = \"http://127.0.0.1:9/v1\"\nkey = { secret = \"fake\" }\n\n\
                      [providers.fake.models.\"中转😀\"]\nadded = true\nwindow = 32000\n\n\
                      [providers.fake.models.\"written-only\"]\nwindow = 64000\n\n[models]\nchat = \"fake/only-listed\"\n";

fn names(settings: &crate::settings::Settings) -> Vec<String> {
    let models = settings.models.as_ref().expect("开着供应商和模型那一页");
    models
        .data
        .provider("fake")
        .expect("配了这一家")
        .models
        .iter()
        .map(|m| m.name.clone())
        .collect()
}

#[test]
fn a_model_added_by_hand_is_listed_with_what_the_provider_reports() {
    let scratch = Scratch::new("added");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), CONFIG).unwrap();
    let lists = paths.model_cache().join("providers");
    std::fs::create_dir_all(&lists).unwrap();
    std::fs::write(
        lists.join("fake.json"),
        r#"{"fetched":"2026-12-04T00:00:00.000Z","models":[{"id":"only-listed"},{"id":"m2"}]}"#,
    )
    .unwrap();
    let mut settings = open(paths.clone());
    assert_eq!(
        names(&settings),
        ["中转😀", "only-listed", "m2"],
        "手动加的在前，只写了资料的不列"
    );
    {
        let models = settings.models.as_ref().unwrap();
        let (_, mine) = models.data.model("fake/中转😀").unwrap();
        assert!(mine.custom(), "手动加的能删");
        assert_eq!(mine.window(), Some(32000), "资料照配置写的");
    }
    // 按 `n` 再加一个：写上 `added`，加完就列出来。
    press(&mut settings, KeyCode::Char('n'));
    press(&mut settings, KeyCode::Enter);
    typed(&mut settings, "new-one");
    press(&mut settings, KeyCode::Enter);
    press(&mut settings, KeyCode::Char('s'));
    assert_eq!(
        written(&paths).get("providers.fake.models.new-one.added"),
        Some(&Value::Bool(true)),
        "{:?}",
        written(&paths)
    );
    assert!(names(&settings).contains(&"new-one".to_string()));
}

#[test]
fn a_model_the_provider_also_reports_is_listed_once() {
    let scratch = Scratch::new("added-twice");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), CONFIG).unwrap();
    let lists = paths.model_cache().join("providers");
    std::fs::create_dir_all(&lists).unwrap();
    std::fs::write(
        lists.join("fake.json"),
        r#"{"fetched":"2026-12-04T00:00:00.000Z","models":[{"id":"only-listed"},{"id":"中转😀"}]}"#,
    )
    .unwrap();
    let settings = open(paths.clone());
    assert_eq!(
        names(&settings),
        ["only-listed", "中转😀"],
        "只列一次，照列表的"
    );
    assert_eq!(
        written(&paths).get("providers.fake.models.\"中转😀\".added"),
        Some(&Value::Bool(true)),
        "标记留着：{:?}",
        written(&paths)
    );
}
