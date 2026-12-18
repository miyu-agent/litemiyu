//! 一般的设置（`_litemiyu/settings/*`）、提示词（`_litemiyu/prompt/*`）（原来是端到端测试 `tests/pty/acp/ext_settings.rs`，帮手五写，
//! 帮手十一挪过来）。

use super::{Home, Talk, refused};
use crate::json::{Value, json};

/// 约定第 1 版列的键，照这个先后（终端设置界面的登记先后）。确认时限 `permission.confirm.timeout` 随主线 RM-1 去掉了。
const KEYS: [&str; 8] = [
    "ui.language",
    "sessions.default",
    "jobs.max_running",
    "compaction.line",
    "compaction.prepare",
    "profile.name",
    "profile.preferred_reply_language",
    "profile.about",
];

/// 带手写注释、别的键的配置。
const CONFIG: &str = "# 手写的注释：留着\n[ui]\nlanguage = \"zh\"\n\n[tui]\nkeys = \"arrows\"\n";

/// 设置项里键是 `key` 的那一项。
fn item<'a>(listed: &'a Value, key: &str) -> &'a Value {
    listed["items"]
        .as_array()
        .and_then(|all| all.iter().find(|i| i["key"] == key))
        .unwrap_or_else(|| panic!("有 {key}：{listed}"))
}

#[test]
fn settings_list_has_the_eight_keys_with_the_settings_page_words() {
    let home = Home::new("settings-list");
    home.write_config(CONFIG);
    let mut talk = Talk::start(&home);
    let listed = talk.ok("_litemiyu/settings/list", json!({}));
    assert_eq!(listed["broken"], Value::Null, "{listed}");
    let mut keys: Vec<&str> = listed["items"]
        .as_array()
        .expect("是数组")
        .iter()
        .filter_map(|i| i["key"].as_str())
        .collect();
    keys.sort_unstable();
    let mut wanted = KEYS.to_vec();
    wanted.sort_unstable();
    assert_eq!(keys, wanted, "终端专有的 tui.* 不列");
    let line = item(&listed, "compaction.line");
    assert_eq!(line["label"], "压缩触发线");
    assert_eq!(line["help"], "上下文用到窗口的百分之几时自动压缩。");
    assert_eq!(line["group"], "compaction");
    assert_eq!(line["groupLabel"], "压缩");
    assert_eq!(line["kind"], "int");
    assert_eq!(
        (line["min"].clone(), line["max"].clone()),
        (json!(20), json!(95))
    );
    assert_eq!(line["value"], 85);
    assert_eq!(line["default"], 85);
    assert_eq!(line["isDefault"], true);
    let language = item(&listed, "ui.language");
    assert_eq!(language["kind"], "choice");
    assert_eq!(language["value"], "zh");
    assert_eq!(language["isDefault"], false, "配置里写了");
    assert_eq!(
        language["choices"],
        json!([
            {"value": "auto", "label": "跟随系统"},
            {"value": "zh", "label": "中文"},
            {"value": "en", "label": "English"}
        ])
    );
    let preset = item(&listed, "sessions.default");
    assert_eq!(preset["kind"], "choice");
    assert_eq!(preset["value"], "full");
    assert_eq!(
        preset["choices"],
        json!([{"value": "full", "label": "全部功能"}, {"value": "bare", "label": "无功能"}]),
        "选项是现有的预设，名字同终端"
    );
    let jobs = item(&listed, "jobs.max_running");
    assert_eq!(jobs["kind"], "duration");
    assert_eq!(jobs["value"], "30m");
    assert_eq!(
        (jobs["min"].clone(), jobs["max"].clone()),
        (json!(60), json!(7200))
    );
    assert_eq!(item(&listed, "compaction.prepare")["kind"], "bool");
    let name = item(&listed, "profile.name");
    assert_eq!(
        (name["kind"].clone(), name["maxLength"].clone()),
        (json!("text"), json!(64))
    );
    assert_eq!(name["value"], Value::Null, "没有默认值、没写的是 null");
    let about = item(&listed, "profile.about");
    assert_eq!(about["kind"], "multiline");
    assert_eq!(about["maxLength"], 2000);
    talk.finish();
}

#[test]
fn settings_set_writes_one_item_and_keeps_the_rest_of_the_file() {
    let home = Home::new("settings-set");
    home.write_config(CONFIG);
    let mut talk = Talk::start(&home);
    let set = talk.ok(
        "_litemiyu/settings/set",
        json!({"key": "compaction.line", "value": 80}),
    );
    assert_eq!(set["key"], "compaction.line", "回的是改完的那一项：{set}");
    assert_eq!(set["value"], 80);
    assert_eq!(set["isDefault"], false);
    let text = home.config_text();
    assert!(text.contains("line = 80"), "{text}");
    assert!(text.starts_with("# 手写的注释：留着\n"), "{text}");
    assert!(text.contains("keys = \"arrows\""), "终端的键还在：{text}");
    let about = "写代码的人，喜欢简洁的回答 😀";
    let set = talk.ok(
        "_litemiyu/settings/set",
        json!({"key": "profile.about", "value": about}),
    );
    assert_eq!(set["value"], about);
    let set = talk.ok(
        "_litemiyu/settings/set",
        json!({"key": "jobs.max_running", "value": "45m"}),
    );
    assert_eq!(set["value"], "45m");
    let set = talk.ok(
        "_litemiyu/settings/set",
        json!({"key": "compaction.prepare", "value": false}),
    );
    assert_eq!(set["value"], false);
    let set = talk.ok(
        "_litemiyu/settings/set",
        json!({"key": "sessions.default", "value": "bare"}),
    );
    assert_eq!(set["value"], "bare");
    // 给 null 的恢复默认：键从文件里去掉。
    let set = talk.ok(
        "_litemiyu/settings/set",
        json!({"key": "compaction.line", "value": null}),
    );
    assert_eq!(
        (set["value"].clone(), set["isDefault"].clone()),
        (json!(85), json!(true))
    );
    assert!(!home.config_text().contains("line = 80"));
    let listed = talk.ok("_litemiyu/settings/list", json!({}));
    assert_eq!(item(&listed, "profile.about")["value"], about);
    talk.finish();
}

#[test]
fn settings_set_refuses_what_the_settings_page_refuses() {
    let home = Home::new("settings-refused");
    home.write_config(CONFIG);
    let mut talk = Talk::start(&home);
    for (key, value) in [
        ("compaction.line", json!(99)),
        ("compaction.line", json!("八十")),
        ("ui.language", json!("fr")),
        ("sessions.default", json!("没有这个预设")),
        ("jobs.max_running", json!("3h")),
        ("profile.name", json!("名".repeat(65))),
        ("compaction.prepare", json!(1)),
    ] {
        let answer = talk.call(
            "_litemiyu/settings/set",
            json!({"key": key, "value": value}),
        );
        refused(&answer, "value", "bad_value");
    }
    for key in ["tui.keys", "providers.fake.base_url", "nothing"] {
        let answer = talk.call("_litemiyu/settings/set", json!({"key": key, "value": "x"}));
        refused(&answer, "key", "unknown_key");
    }
    assert_eq!(home.config_text(), CONFIG, "都没收：文件一个字没动");
    talk.finish();
}

#[test]
fn a_broken_config_refuses_every_write_and_stays_as_it_was() {
    let home = Home::new("settings-broken");
    let broken = "# 坏了\n[ui\nlanguage = \"zh\"\n";
    home.write_config(broken);
    let mut talk = Talk::start(&home);
    let listed = talk.ok("_litemiyu/settings/list", json!({}));
    assert!(
        listed["broken"].as_str().is_some_and(|b| !b.is_empty()),
        "{listed}"
    );
    let answer = talk.call(
        "_litemiyu/settings/set",
        json!({"key": "compaction.line", "value": 80}),
    );
    refused(&answer, "config", "config_broken");
    assert_eq!(home.config_text(), broken);
    talk.finish();
}

#[test]
fn the_prompt_is_read_written_and_reset() {
    let home = Home::new("prompt");
    let mut talk = Talk::start(&home);
    let now = talk.ok("_litemiyu/prompt/get", json!({}));
    assert_eq!(now["builtin"], true, "{now}");
    let text = "你是我的助手，回答要短。\n结尾带个表情 🐱";
    let set = talk.ok("_litemiyu/prompt/set", json!({"text": text}));
    assert_eq!(set, json!({"text": text, "builtin": false}));
    let file = home.file("prompt.md");
    assert_eq!(
        std::fs::read_to_string(&file).expect("存下了").trim_end(),
        text
    );
    assert_eq!(
        talk.ok("_litemiyu/prompt/get", json!({})),
        json!({"text": text, "builtin": false})
    );
    let reset = talk.ok("_litemiyu/prompt/set", json!({"reset": true}));
    assert_eq!(reset["builtin"], true, "{reset}");
    assert!(!file.exists(), "恢复成内置的：文件去掉");
    let answer = talk.call("_litemiyu/prompt/set", json!({}));
    refused(&answer, "text", "bad_value");
    talk.finish();
}

/// 给人看的话的语言照这一刻配置里的 `ui.language`（2026-12-03 帮手十一：原来照程序起来时认的那一种，改了语言要重开核心才换；
/// 起来时配置读不懂的一直是英文）。配置读不懂、认不出语言的，照程序起来时认的那一种（手机应用经 `LANG` 交来的系统语言）。
#[test]
fn the_words_follow_the_language_chosen_in_the_config_now() {
    let home = Home::new("language");
    home.write_config("[ui]\nlanguage = \"en\"\n");
    let mut talk = Talk::start(&home);
    talk.language = "zh";
    let listed = talk.ok("_litemiyu/settings/list", json!({}));
    assert_eq!(
        item(&listed, "compaction.line")["label"],
        "Compaction line",
        "{listed}"
    );
    // 「界面语言」的说明换成手机上的说法（终端的说法讲 LC_ALL、LANG，手机用户用不上；2026-12-03 帮手十四）。
    assert_eq!(
        item(&listed, "ui.language")["help"],
        "The language of the interface. When \"Follow the system\" is selected, the phone's language is used. \
         Changes take effect within a few seconds; while a reply, a loop or a background task is running, a few lines \
         change after it ends."
    );
    talk.ok(
        "_litemiyu/settings/set",
        json!({"key": "ui.language", "value": "zh"}),
    );
    let listed = talk.ok("_litemiyu/settings/list", json!({}));
    assert_eq!(
        item(&listed, "compaction.line")["label"],
        "压缩触发线",
        "改了当场换"
    );
    assert_eq!(
        item(&listed, "ui.language")["help"],
        "界面文字使用的语言。选择「跟随系统」时使用手机的语言。改了以后几秒内换好；有一轮对话、循环或后台任务在进行时，\
         有几句要等它们结束才换。"
    );
    assert_eq!(
        item(&listed, "compaction.line")["help"],
        "上下文用到窗口的百分之几时自动压缩。",
        "别的项照设置界面的说明"
    );
    // 读不懂的配置：照程序起来时认的那一种说。
    let broken = "# 坏了😵\n[ui\nlanguage = \"zh\"\n";
    home.write_config(broken);
    let listed = talk.ok("_litemiyu/settings/list", json!({}));
    let said = listed["broken"].as_str().unwrap_or_default().to_string();
    assert!(
        said.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
        "中文：{said}"
    );
    let providers = talk.ok("_litemiyu/providers/list", json!({}));
    assert_eq!(providers["broken"], said.as_str(), "两处一样");
    talk.language = "en";
    let listed = talk.ok("_litemiyu/settings/list", json!({}));
    let said = listed["broken"].as_str().unwrap_or_default();
    assert!(said.is_ascii() && !said.is_empty(), "英文：{said}");
    talk.finish();
}

/// 主线 RM-1 去掉了确认时限：旧配置里还写着 `permission.confirm.timeout` 的照常列（不算读不懂），不列它、也没有「权限」那一组
/// （同终端设置页的通用页，`compat/settings/schema.rs` 的 `PAGES`）；改它照别的不认识的键回 `unknown_key`，文件一个字不动。
#[test]
fn the_removed_confirm_timeout_is_neither_listed_nor_written() {
    let home = Home::new("settings-confirm-gone");
    let old = "# 旧配置😀\n[permission.confirm]\ntimeout = 60\n\n[profile]\nname = \"小林🐚\"\n";
    home.write_config(old);
    let mut talk = Talk::start(&home);
    let listed = talk.ok("_litemiyu/settings/list", json!({}));
    assert_eq!(listed["broken"], Value::Null, "照常读得懂：{listed}");
    let items = listed["items"].as_array().expect("是数组");
    let keys: Vec<&str> = items.iter().filter_map(|i| i["key"].as_str()).collect();
    assert_eq!(keys.len(), KEYS.len(), "{keys:?}");
    assert!(!keys.contains(&"permission.confirm.timeout"), "{keys:?}");
    let mut groups: Vec<&str> = items.iter().filter_map(|i| i["group"].as_str()).collect();
    groups.sort_unstable();
    groups.dedup();
    assert_eq!(
        groups,
        [
            "compaction",
            "display",
            "new_session",
            "profile",
            "sessions"
        ],
        "没有「权限」那一组"
    );
    assert_eq!(
        item(&listed, "profile.name")["value"],
        "小林🐚",
        "别的项照常读"
    );
    let answer = talk.call(
        "_litemiyu/settings/set",
        json!({"key": "permission.confirm.timeout", "value": 30}),
    );
    refused(&answer, "key", "unknown_key");
    assert_eq!(home.config_text(), old, "没收：文件一个字没动");
    talk.finish();
}
