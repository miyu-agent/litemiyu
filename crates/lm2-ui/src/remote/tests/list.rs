//! 不联网的「供应商列表」「默认模型」、认不得的方法（原来是端到端测试 `tests/pty/acp/ext.rs`，帮手五写，帮手十一挪过来）。

use super::{FAKE_KEY, Home, Talk, model_ids, provider, refused, two_providers};
use crate::json::{Value, json};

#[test]
fn providers_list_shows_each_provider_its_key_state_and_models() {
    let home = Home::new("list");
    home.write_config(&two_providers("http://127.0.0.1:9/v1"));
    home.write_secrets(&format!("mine = \"{FAKE_KEY}\"\n"));
    let mut talk = Talk::start(&home);
    let listed = talk.ok("_litemiyu/providers/list", json!({}));
    assert_eq!(listed["chat"], "fake/m1", "{listed}");
    assert_eq!(listed["vision"], Value::Null);
    assert_eq!(listed["broken"], Value::Null);
    let fake = provider(&listed, "fake");
    assert_eq!(fake["driver"], "openai-chat");
    assert_eq!(fake["baseUrl"], "http://127.0.0.1:9/v1");
    assert_eq!(
        fake["key"], "env",
        "测试的环境里有 LITEMIYU_TEST_KEY：{fake}"
    );
    assert_eq!(fake["usable"], true);
    assert_eq!(fake["reason"], Value::Null);
    assert_eq!(fake["modelsFetchedAt"], Value::Null, "没拉过列表");
    let mut ids = model_ids(fake);
    ids.sort_unstable();
    assert_eq!(ids, ["m1", "看图"], "配置里写的都列：{fake}");
    let model = |name: &str| {
        fake["models"]
            .as_array()
            .and_then(|all| all.iter().find(|m| m["id"] == name))
            .cloned()
            .unwrap_or_else(|| panic!("有 {name}"))
    };
    assert_eq!(model("m1")["custom"], true, "只在配置里写着的");
    assert_eq!(model("m1")["images"], false);
    assert_eq!(model("看图")["images"], true, "写了能收图");
    assert_eq!(model("m1")["efforts"], json!([]));
    assert_eq!(model("m1")["selectable"], true);
    let mine = provider(&listed, "mine");
    assert_eq!(mine["name"], "我的中转站🚀");
    assert_eq!(mine["key"], "secret", "{mine}");
    assert_eq!(mine["driver"], "anthropic");
    talk.finish();
}

#[test]
fn a_key_that_cannot_be_found_is_missing_and_the_provider_unusable() {
    let home = Home::new("missing");
    home.write_config(&two_providers("http://127.0.0.1:9/v1"));
    let mut talk = Talk::start(&home);
    let listed = talk.ok("_litemiyu/providers/list", json!({}));
    let mine = provider(&listed, "mine");
    assert_eq!(mine["key"], "missing", "密钥文件里没有 mine：{mine}");
    assert_eq!(mine["usable"], false);
    assert!(
        mine["reason"].as_str().is_some_and(|r| !r.is_empty()),
        "{mine}"
    );
    assert_eq!(mine["models"][0]["selectable"], false);
    talk.finish();
}

#[test]
fn a_config_file_that_cannot_be_read_lists_nothing_and_says_why() {
    let home = Home::new("broken-list");
    let broken = "[providers.fake\nbase_url = 1\n";
    home.write_config(broken);
    let mut talk = Talk::start(&home);
    let listed = talk.ok("_litemiyu/providers/list", json!({}));
    assert_eq!(listed["providers"], json!([]), "{listed}");
    assert!(listed["broken"].as_str().is_some_and(|b| !b.is_empty()));
    let answer = talk.call("_litemiyu/models/default", json!({"chat": "fake/m1"}));
    refused(&answer, "config", "config_broken");
    assert_eq!(home.config_text(), broken, "读不懂的配置一个字都不改");
    talk.finish();
}

#[test]
fn default_models_are_read_set_and_cleared() {
    let home = Home::new("defaults");
    home.write_config(&two_providers("http://127.0.0.1:9/v1"));
    home.write_secrets(&format!("mine = \"{FAKE_KEY}\"\n"));
    let mut talk = Talk::start(&home);
    let now = talk.ok("_litemiyu/models/default", json!({}));
    assert_eq!(now, json!({"chat": "fake/m1", "vision": null}));
    let set = talk.ok(
        "_litemiyu/models/default",
        json!({"chat": "mine/m2", "vision": "fake/看图"}),
    );
    assert_eq!(set, json!({"chat": "mine/m2", "vision": "fake/看图"}));
    let text = home.config_text();
    assert!(text.contains("chat = \"mine/m2\""), "{text}");
    assert!(
        text.contains("# 用户自己写的注释，要留着"),
        "注释还在：{text}"
    );
    assert!(text.contains("language = \"zh\""), "别的键还在：{text}");
    // 看图的只能选能收图的（同终端选看图模型的窗只列能看图的）。
    let answer = talk.call("_litemiyu/models/default", json!({"vision": "fake/m1"}));
    refused(&answer, "vision", "bad_value");
    // 列表里没有的模型不收。
    let answer = talk.call("_litemiyu/models/default", json!({"chat": "fake/nobody"}));
    refused(&answer, "chat", "bad_value");
    // 省掉的不动，给 null 的清掉。
    let cleared = talk.ok("_litemiyu/models/default", json!({"vision": null}));
    assert_eq!(cleared, json!({"chat": "mine/m2", "vision": null}));
    assert!(
        !home.config_text().contains("vision"),
        "{}",
        home.config_text()
    );
    // 列表照新的写。
    let listed = talk.ok("_litemiyu/providers/list", json!({}));
    assert_eq!(listed["chat"], "mine/m2");
    talk.finish();
}

#[test]
fn unknown_extension_methods_are_not_found() {
    let home = Home::new("unknown");
    let mut talk = Talk::start(&home);
    let answer = talk.call("_litemiyu/nothing/here", json!({}));
    assert_eq!(answer["error"]["code"], -32601, "{answer}");
    assert_eq!(super::wire::kind("nothing/here"), None, "薄壳也认不得");
    talk.finish();
}

/// 主线 RM-1 以后写着 `driver = "acp"` 的一家（以前的「把别的 agent 当模型」，同主线端到端测试 `retired_agent.rs` 那样写的）：
/// 照常列、用不了，原因是终端配置界面主菜单最下面那一句（不再支持、已停用、怎么办），不是「缺少 Base URL」；别的供应商照常。
#[test]
fn an_acp_provider_is_listed_as_retired_with_the_terminal_reason() {
    let home = Home::new("retired");
    let acp = "[providers.claude]\nname = \"Claude 🐚\"\ndriver = \"acp\"\ncommand = [\"npx\", \"代理😀\"]\n\
               args = [\"--flag\"]\n\n[providers.claude.models.\"default\"]\n";
    home.write_config(&format!(
        "{}\n{acp}",
        two_providers("http://127.0.0.1:9/v1")
    ));
    let mut talk = Talk::start(&home);
    let listed = talk.ok("_litemiyu/providers/list", json!({}));
    assert_eq!(listed["broken"], Value::Null, "{listed}");
    let claude = provider(&listed, "claude");
    assert_eq!(claude["name"], "Claude 🐚");
    assert_eq!(claude["usable"], false, "{claude}");
    assert_eq!(
        claude["reason"],
        "这个版本不再支持 driver = \"acp\"（把别的 agent 当作模型），这个供应商已停用。请改用普通的供应商；如果想继续使用那个 \
         agent，可以通过提供兼容接口的网关，把它作为普通供应商接入"
    );
    assert!(
        claude["models"]
            .as_array()
            .is_none_or(|m| m.iter().all(|m| m["selectable"] == false)),
        "{claude}"
    );
    assert_eq!(provider(&listed, "fake")["usable"], true, "别的照常");
    talk.finish();
}
