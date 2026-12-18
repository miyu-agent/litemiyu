//! 删一家供应商、一个模型删干净（2026-12-03 帮手十四，从 `tests.rs` 分出来：那一份到了 500 行）。

use crate::term::event::KeyCode;

use super::{OLD, Popup, Scratch, config, open, popup, press};

/// 清单里没有的键（手写的、别的工具写的 `name`、写错类型的值）也是这一家的：删了以后配置里一行都不留，核心也不再当它在。
/// 2026-12-03 帮手十四：手机应用删供应商时实测留下 `[providers.fake.models."m2"] name = …`，终端走的是同一个删法。
#[test]
fn deleting_takes_the_keys_the_list_does_not_know_too() {
    let scratch = Scratch::new("delete-unlisted");
    let paths = scratch.paths();
    let written = OLD.replace(
        "[providers.relay.models.\"m-old\"]\nwindow = 64000\n",
        "[providers.relay.models.\"m-old\"]\nwindow = 64000\nname = \"旧模型🙂\"\n\n\
         [providers.relay.models.\"m-typo\"]\nwindow = \"很大\"\n\n\
         [providers.relay.models.\"m-empty\"]\n",
    );
    let written = written.replace("catalog = \"relay\"\n", "catalog = \"relay\"\nweird = 1\n");
    std::fs::write(paths.config_file(), &written).unwrap();
    let mut settings = open(paths.clone());
    press(&mut settings, KeyCode::Char('j'));
    press(&mut settings, KeyCode::Char('d'));
    assert!(matches!(popup(&settings), Some(Popup::Confirm(_))), "先问");
    press(&mut settings, KeyCode::Char('h'));
    press(&mut settings, KeyCode::Enter);
    let text = config(&paths);
    assert!(
        !text.contains("relay\"]") && !text.contains("[providers.relay"),
        "{text}"
    );
    for gone in ["旧模型", "很大", "weird", "m-empty"] {
        assert!(!text.contains(gone), "{gone}：{text}");
    }
    let doc = lm2_core::toml::parse(&text).unwrap();
    assert!(!lm2_core::setup::usable::listed(&doc, "relay"), "{text}");
    assert!(
        text.contains("[providers.deepseek]") && text.contains("[pools.daily]"),
        "{text}"
    );
}

/// 删一个自己加的模型也一样：那一张表下面不认识的键一起删。
#[test]
fn deleting_a_model_takes_the_keys_the_list_does_not_know_too() {
    let scratch = Scratch::new("delete-model-unlisted");
    let paths = scratch.paths();
    let written = OLD.replace("window = 64000\n", "window = 64000\nname = \"旧模型🙂\"\n");
    std::fs::write(paths.config_file(), &written).unwrap();
    let mut settings = open(paths.clone());
    press(&mut settings, KeyCode::Char('j'));
    press(&mut settings, KeyCode::Char('l'));
    press(&mut settings, KeyCode::Char('d'));
    let Some(Popup::Confirm(confirm)) = popup(&settings) else {
        panic!("先问");
    };
    assert!(confirm.title.contains("m-old"), "{}", confirm.title);
    press(&mut settings, KeyCode::Char('h'));
    press(&mut settings, KeyCode::Enter);
    let text = config(&paths);
    assert!(
        !text.contains("[providers.relay.models") && !text.contains("旧模型"),
        "{text}"
    );
    let doc = lm2_core::toml::parse(&text).unwrap();
    assert!(
        lm2_core::models::written_models(&doc, "relay").is_empty(),
        "{text}"
    );
    assert!(text.contains("[providers.relay]"), "{text}");
}
