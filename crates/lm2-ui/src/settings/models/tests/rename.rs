//! 改一家供应商的编号搬干净（2026-12-03 帮手十五）：配置项清单里没有的键、值类型不对的键也是用户写的，跟着搬到新编号下面，
//! 旧编号下面不留下让核心照样当这一家在的格子。

use crate::term::event::KeyCode;

use super::{OLD, Popup, Scratch, config, open, popup, press, text, typed, written};

/// 中转那一家写着清单里没有的键（`weird`、模型的 `name`、`note`）、值类型不对的键（`window = "很大"`），一张表里有注释；
/// 默认用途指着它的两个模型。
fn hand_written() -> String {
    OLD.replace("catalog = \"relay\"\n", "catalog = \"relay\"\nweird = 1\n")
        .replace(
            "[providers.relay.models.\"m-old\"]\nwindow = 64000\n",
            "[providers.relay.models.\"m-old\"]\nwindow = 64000\nname = \"旧模型🙂\"\n\n\
             [providers.relay.models.\"m-typo\"]\n# 手写的备注，留着🙂\nwindow = \"很大\"\nnote = \"慢慢来🐢\"\n",
        )
        .replace(
            "chat = \"deepseek/deepseek-chat\"\n",
            "chat = \"relay/m-old\"\nvision = \"relay/m-typo\"\n",
        )
}

/// 设置页里把第二家（中转）的编号改成 `id`，按 `s` 存。
fn rename_relay(settings: &mut crate::settings::Settings, id: &str) {
    press(settings, KeyCode::Char('j'));
    press(settings, KeyCode::Enter);
    press(settings, KeyCode::Char('k'));
    press(settings, KeyCode::Enter);
    for _ in 0.."relay".len() {
        press(settings, KeyCode::Backspace);
    }
    typed(settings, id);
    press(settings, KeyCode::Enter);
    press(settings, KeyCode::Char('s'));
}

#[test]
fn renaming_moves_the_keys_the_list_does_not_know_too() {
    let scratch = Scratch::new("rename-unlisted");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), hand_written()).unwrap();
    let mut settings = open(paths.clone());
    rename_relay(&mut settings, "station");
    assert!(popup(&settings).is_none(), "{:?}", popup(&settings));
    let text_now = config(&paths);
    let doc = lm2_core::toml::parse(&text_now).unwrap();
    let left: Vec<_> = doc
        .entries
        .iter()
        .filter(|(path, _)| path.len() > 1 && path[0] == "providers" && path[1] == "relay")
        .collect();
    assert!(left.is_empty(), "旧编号下面还剩 {left:?}：{text_now}");
    assert!(
        !lm2_core::setup::usable::listed(&doc, "relay"),
        "{text_now}"
    );
    assert!(
        lm2_core::setup::usable::listed(&doc, "station"),
        "{text_now}"
    );
    use lm2_core::toml::Value as V;
    let at = |path: &[&str]| {
        doc.get(&[&["providers", "station"], path].concat())
            .cloned()
    };
    assert_eq!(at(&["weird"]), Some(V::Int(1)), "{text_now}");
    assert_eq!(at(&["name"]), Some(V::Str("中转".into())), "{text_now}");
    assert_eq!(
        at(&["models", "m-old", "name"]),
        Some(V::Str("旧模型🙂".into()))
    );
    assert_eq!(at(&["models", "m-old", "window"]), Some(V::Int(64000)));
    assert_eq!(
        at(&["models", "m-typo", "window"]),
        Some(V::Str("很大".into()))
    );
    assert_eq!(
        at(&["models", "m-typo", "note"]),
        Some(V::Str("慢慢来🐢".into()))
    );
    let after = written(&paths);
    assert_eq!(after.get("models.chat"), Some(&text("station/m-old")));
    assert_eq!(after.get("models.vision"), Some(&text("station/m-typo")));
    assert!(
        text_now.contains("# 手写的备注，留着🙂"),
        "注释不丢：{text_now}"
    );
    assert!(
        text_now.contains("[providers.deepseek]") && text_now.contains("[pools.daily]"),
        "{text_now}"
    );
}

/// 新编号下面已经写着东西（只有清单里没有的键，设置页列不出来）：不并进去，一个字都不写。
#[test]
fn renaming_onto_an_id_that_has_lines_already_writes_nothing() {
    let scratch = Scratch::new("rename-onto-unlisted");
    let paths = scratch.paths();
    let before = format!(
        "{}\n[providers.station]\nweird = \"别人的🙂\"\n",
        hand_written()
    );
    std::fs::write(paths.config_file(), &before).unwrap();
    let mut settings = open(paths.clone());
    rename_relay(&mut settings, "station");
    let Some(Popup::Form(form)) = popup(&settings) else {
        panic!("存不成窗留着：{:?}", popup(&settings));
    };
    assert!(form.error.is_some(), "窗里说为什么");
    assert_eq!(config(&paths), before, "一个字都不写");
}
