//! 被忽略的配置项（`_litemiyu/settings/list` 的 `ignored`，帮手一百一十四）：字、先后同终端设置主菜单最下面那几行
//! （`settings/extras.rs` 的 `ignored_lines`，同一份规矩）；没有的是空表；整份读不懂的不列（另有 `broken`）。

use super::*;

#[test]
fn settings_list_carries_the_ignored_lines_of_the_settings_menu() {
    let home = Home::new("ignored");
    home.write_config(
        "[ui]\nlanguage = \"zh\"\nnope = 1\n\n[providers.typo]\nbase_url = \"http://x\"\nlocal = \"yes\"\n\n\
         [sessions]\ndefault = \"不见了🐚\"\n",
    );
    let mut talk = Talk::start(&home);
    let listed = talk.ok("_litemiyu/settings/list", json!({}));
    assert_eq!(
        listed["ignored"],
        json!([
            "config.toml 中的配置项 ui.nope 无效，已忽略（没有这个配置项）",
            "config.toml 中的配置项 providers.typo.local 无效，已忽略（值的类型或取值不符合要求）",
            "config.toml 中的配置项 sessions.default 无效，已忽略（没有名为「不见了🐚」的预设）",
        ]),
        "{listed}"
    );
    home.write_config("[ui]\nlanguage = \"en\"\n");
    let clean = talk.ok("_litemiyu/settings/list", json!({}));
    assert_eq!(clean["ignored"], json!([]), "{clean}");
    home.write_config("[ui\nnope = 1\n");
    let broken = talk.ok("_litemiyu/settings/list", json!({}));
    assert_eq!(broken["ignored"], json!([]), "整份读不懂的不列：{broken}");
    assert!(broken["broken"].is_string(), "{broken}");
}
