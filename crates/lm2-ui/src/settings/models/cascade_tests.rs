//! 删一家供应商、一个模型连带清掉指着它的设置（DP-1，2026-12-10 项目主人：删了一家以后指着它的默认模型还留着，「严重影响
//! 使用」）：默认对话模型、默认多模态模型、模型分级三档里指着它的同一次写里清掉，状态行说清了哪几样；指着别家、别的模型的，
//! 编号只是开头一样的（`relay2`、`m-2`），写成一档（`@flagship`）的都不动；什么都没指着它的照旧说「已保存」。

use crate::term::event::KeyCode;

use super::{Popup, Scratch, open, popup, press, text, written};

const CONFIG: &str = "[providers.relay]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n\n\
                      [providers.relay.models.\"m\"]\nadded = true\nwindow = 64000\n\n\
                      [providers.relay.models.\"m-2\"]\nadded = true\n\n\
                      [providers.relay.models.\"quiet\"]\nadded = true\n\n\
                      [providers.relay2]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n\n\
                      [providers.relay2.models.\"m\"]\nadded = true\n\n\
                      [models]\nchat = \"relay/m\"\nvision = \"relay/m-2\"\nflagship = \"relay2/m\"\n\
                      normal = \"relay/m\"\nlite = \"relay/m-2\"\n";

/// 问删不删的窗：标题、谁在用它那一行。
fn asked(settings: &crate::settings::Settings) -> (String, Vec<String>) {
    let Some(Popup::Confirm(confirm)) = popup(settings) else {
        panic!("先问：{:?}", popup(settings));
    };
    let lines = confirm.lines.iter().map(|(line, _)| line.clone()).collect();
    (confirm.title.clone(), lines)
}

/// 窗里选「删除」。
fn confirm(settings: &mut crate::settings::Settings) {
    press(settings, KeyCode::Char('h'));
    press(settings, KeyCode::Enter);
}

fn said(settings: &crate::settings::Settings) -> Option<&str> {
    settings.status.as_ref().map(|(s, _)| s.as_str())
}

#[test]
fn deleting_a_provider_clears_the_defaults_and_tiers_that_point_at_it() {
    let scratch = Scratch::new("delete-cascade");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), CONFIG).unwrap();
    let mut settings = open(paths.clone());
    press(&mut settings, KeyCode::Char('d'));
    let (title, lines) = asked(&settings);
    confirm(&mut settings);
    let after = written(&paths);
    assert!(
        !after.keys().any(|key| key.starts_with("providers.relay.")),
        "{after:?}"
    );
    for gone in [
        "models.chat",
        "models.vision",
        "models.normal",
        "models.lite",
    ] {
        assert!(
            !after.contains_key(gone),
            "{gone} 指着删掉的那一家，一并清掉：{after:?}"
        );
    }
    assert_eq!(title, "删除供应商 relay？");
    assert_eq!(
        lines,
        ["默认对话模型、默认多模态模型、普通、轻量 正在使用，删除后将一并清空"]
    );
    assert_eq!(
        after.get("models.flagship"),
        Some(&text("relay2/m")),
        "编号只是开头一样的另一家不动"
    );
    assert!(after.contains_key("providers.relay2.models.m.added"));
    assert_eq!(
        said(&settings),
        Some("已删除，并已清空 默认对话模型、默认多模态模型、普通、轻量")
    );
    // 页面上也跟着清了。
    let models = settings.models.as_ref().expect("开着");
    assert_eq!(models.data.chat, None);
    assert_eq!(models.data.vision, None);
    assert_eq!(
        models.data.tiers,
        [Some("relay2/m".to_string()), None, None]
    );
}

#[test]
fn deleting_a_model_clears_only_what_points_at_that_model() {
    let scratch = Scratch::new("delete-model-cascade");
    let paths = scratch.paths();
    let config = CONFIG.replace("chat = \"relay/m\"", "chat = \"@flagship\"");
    std::fs::write(paths.config_file(), &config).unwrap();
    let mut settings = open(paths.clone());
    // relay 的模型栏：m、m-2、quiet。先删没人用的 quiet：照旧，什么都不连带。
    press(&mut settings, KeyCode::Char('l'));
    press(&mut settings, KeyCode::Char('j'));
    press(&mut settings, KeyCode::Char('j'));
    press(&mut settings, KeyCode::Char('d'));
    let (title, lines) = asked(&settings);
    assert_eq!(title, "删除模型 quiet？");
    assert!(lines.is_empty(), "没人用它：{lines:?}");
    confirm(&mut settings);
    let after = written(&paths);
    assert!(
        !after.keys().any(|key| key.contains(".quiet.")),
        "{after:?}"
    );
    assert_eq!(said(&settings), Some("已保存"), "什么都没连带的照旧");
    assert_eq!(after.get("models.vision"), Some(&text("relay/m-2")));
    assert_eq!(after.get("models.normal"), Some(&text("relay/m")));
    // 再删 m：指着 relay/m 的那一档清掉；指着 relay/m-2、relay2/m 的，写成一档的默认对话模型都不动。
    for _ in 0..3 {
        press(&mut settings, KeyCode::Char('k'));
    }
    press(&mut settings, KeyCode::Char('d'));
    let (title, lines) = asked(&settings);
    assert_eq!(title, "删除模型 m？");
    confirm(&mut settings);
    let after = written(&paths);
    assert!(
        !after
            .keys()
            .any(|key| key.starts_with("providers.relay.models.m."))
    );
    assert!(!after.contains_key("models.normal"), "{after:?}");
    assert_eq!(lines, ["普通 正在使用，删除后将一并清空"]);
    assert_eq!(after.get("models.chat"), Some(&text("@flagship")));
    assert_eq!(after.get("models.vision"), Some(&text("relay/m-2")));
    assert_eq!(after.get("models.lite"), Some(&text("relay/m-2")));
    assert_eq!(after.get("models.flagship"), Some(&text("relay2/m")));
    assert!(after.contains_key("providers.relay.models.m-2.added"));
    assert_eq!(said(&settings), Some("已删除，并已清空 普通"));
}

#[test]
fn the_english_words_say_what_was_cleared() {
    let scratch = Scratch::new("delete-cascade-en");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), CONFIG).unwrap();
    let mut settings =
        crate::settings::Settings::at(paths.clone(), "en", crate::settings::Outcome::Quit).unwrap();
    settings.show_models();
    press(&mut settings, KeyCode::Char('j'));
    press(&mut settings, KeyCode::Char('d'));
    let (title, lines) = asked(&settings);
    assert_eq!(title, "Delete provider relay2?");
    confirm(&mut settings);
    assert!(!written(&paths).contains_key("models.flagship"));
    assert_eq!(lines, ["Used by flagship; these will be cleared too"]);
    assert_eq!(said(&settings), Some("Deleted; also cleared flagship"));
}
