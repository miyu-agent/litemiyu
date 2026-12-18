//! 加、改、删供应商（`_litemiyu/providers/add`、`update`、`remove`）。加、改完以后拉一次这一家的模型列表（本机的假供应商）；
//! 取消停得下来（原来是端到端测试 `tests/pty/acp/ext_add.rs`，帮手五写，帮手十一挪过来）。

use std::time::{Duration, Instant};

use lm2_core::turn::Cancel;
use lm2_testkit::{Piece, Reply, Server};

use super::{
    FAKE_KEY, Home, Talk, aside, model_ids, provider, refused, served_listing, two_providers,
    wait_listing,
};
use crate::json::{Value, json};

/// 供应商对象里去掉 `modelsError`（和 `providers/list` 里的那一家比）。
fn without_error(mut added: Value) -> Value {
    added.as_object_mut().expect("是对象").remove("modelsError");
    added
}

#[test]
fn a_custom_provider_is_added_its_key_stored_and_its_models_listed() {
    let server = served_listing(r#"{"data":[{"id":"m1"},{"id":"模型二"}]}"#, vec![]);
    let home = Home::new("custom");
    home.write_config("# 手写的注释：留着\n[ui]\nlanguage = \"zh\"\n");
    let mut talk = Talk::start(&home);
    let added = talk.ok(
        "_litemiyu/providers/add",
        json!({"custom": {"id": "local", "name": "本地服务🐱", "baseUrl": server.base_url,
                          "driver": "openai-chat", "key": FAKE_KEY}}),
    );
    assert_eq!(added["id"], "local", "{added}");
    assert_eq!(added["name"], "本地服务🐱");
    assert_eq!(added["key"], "secret");
    assert_eq!(added["usable"], true);
    assert_eq!(added["modelsError"], Value::Null, "{added}");
    let mut ids = model_ids(&added);
    ids.sort_unstable();
    assert_eq!(ids, ["m1", "模型二"], "照供应商列出来的：{added}");
    assert!(added["modelsFetchedAt"].is_string(), "{added}");
    let listing = server
        .received()
        .into_iter()
        .find(|r| r.method == "GET" && r.path.ends_with("/models"))
        .expect("拉了一次模型列表");
    assert_eq!(
        listing.header("authorization"),
        Some(format!("Bearer {FAKE_KEY}").as_str()),
        "拉列表用的是存下的密钥"
    );
    let text = home.config_text();
    assert!(text.starts_with("# 手写的注释：留着\n"), "{text}");
    assert!(text.contains("language = \"zh\""), "{text}");
    assert!(text.contains("[providers.local]"), "{text}");
    assert!(
        text.contains("key = { secret = \"local\" }"),
        "配置里只写引用：{text}"
    );
    assert!(!text.contains(FAKE_KEY), "明文不进配置");
    assert!(home.secrets_text().contains(FAKE_KEY), "密钥进了密钥文件");
    // 终端设置页那一套读出来是同一个结果。
    let listed = talk.ok("_litemiyu/providers/list", json!({}));
    assert_eq!(provider(&listed, "local"), &without_error(added));
    talk.finish();
}

#[test]
fn a_custom_provider_without_an_id_gets_one_and_an_env_key_is_referenced() {
    let server = served_listing(r#"{"data":[{"id":"m1"}]}"#, vec![]);
    let home = Home::new("custom-id");
    let mut talk = Talk::start(&home);
    let added = talk.ok(
        "_litemiyu/providers/add",
        json!({"custom": {"name": "Relay", "baseUrl": server.base_url, "keyEnv": "LITEMIYU_TEST_KEY"}}),
    );
    assert_eq!(added["id"], "relay", "编号照显示名起：{added}");
    assert_eq!(added["key"], "env");
    assert!(
        home.config_text()
            .contains("key = { env = \"LITEMIYU_TEST_KEY\" }")
    );
    // 再加一个同名的：编号错开。
    let again = talk.ok(
        "_litemiyu/providers/add",
        json!({"custom": {"name": "Relay", "baseUrl": server.base_url}}),
    );
    assert_eq!(again["id"], "relay-2", "{again}");
    assert_eq!(again["key"], "none");
    // 显示名里没有一个字母、数字的（中文、表情）：编号写 `custom`，不写成一串 `-`。
    let chinese = talk.ok(
        "_litemiyu/providers/add",
        json!({"custom": {"name": "本机假供应商🐱", "baseUrl": server.base_url}}),
    );
    assert_eq!(chinese["id"], "custom", "{chinese}");
    assert_eq!(chinese["name"], "本机假供应商🐱");
    talk.finish();
}

#[test]
fn adding_refuses_what_the_settings_page_refuses_and_writes_nothing() {
    let home = Home::new("add-refused");
    let config = two_providers("http://127.0.0.1:9/v1");
    home.write_config(&config);
    let mut talk = Talk::start(&home);
    let cases = [
        (
            json!({"custom": {"id": "fake", "baseUrl": "http://127.0.0.1:9/v1"}}),
            "id",
            "id_taken",
        ),
        (
            json!({"custom": {"id": "Bad ID", "baseUrl": "http://127.0.0.1:9/v1"}}),
            "id",
            "bad_id",
        ),
        (
            json!({"custom": {"id": "x1", "baseUrl": "不是地址"}}),
            "baseUrl",
            "bad_url",
        ),
        (
            json!({"custom": {"id": "x2", "baseUrl": "http://127.0.0.1:9/v1", "keyEnv": "sk-看起来像密钥"}}),
            "keyEnv",
            "env_like_key",
        ),
        (
            json!({"custom": {"id": "x3", "baseUrl": "http://127.0.0.1:9/v1", "key": "a", "keyEnv": "B"}}),
            "keyEnv",
            "bad_value",
        ),
        (
            json!({"custom": {"id": "x4", "baseUrl": "http://127.0.0.1:9/v1", "driver": "nobody"}}),
            "driver",
            "bad_value",
        ),
        (
            json!({"catalog": "nobody", "key": "k"}),
            "catalog",
            "unknown_provider",
        ),
        (json!({}), "catalog", "bad_value"),
    ];
    for (params, field, reason) in cases {
        let answer = talk.call("_litemiyu/providers/add", params.clone());
        refused(&answer, field, reason);
    }
    assert_eq!(home.config_text(), config, "都没收：配置一个字没动");
    assert_eq!(home.secrets_text(), "", "密钥文件也没动");
    talk.finish();
}

#[test]
fn a_provider_whose_models_cannot_be_listed_is_still_added() {
    let home = Home::new("unlisted");
    let mut talk = Talk::start(&home);
    let added = talk.ok(
        "_litemiyu/providers/add",
        json!({"custom": {"id": "gone", "baseUrl": "http://127.0.0.1:9/v1", "key": FAKE_KEY}}),
    );
    assert_eq!(added["id"], "gone");
    assert!(
        added["modelsError"].as_str().is_some_and(|e| !e.is_empty()),
        "说清没拉成：{added}"
    );
    assert!(home.config_text().contains("[providers.gone]"));
    talk.finish();
}

#[test]
fn updating_changes_only_the_given_fields() {
    let server = served_listing(r#"{"data":[{"id":"m2"}]}"#, vec![]);
    let home = Home::new("update");
    home.write_config(&two_providers(&server.base_url));
    home.write_secrets(&format!("mine = \"{FAKE_KEY}\"\n"));
    let mut talk = Talk::start(&home);
    let changed = talk.ok(
        "_litemiyu/providers/update",
        json!({"id": "mine", "name": "新名字✨", "driver": "openai-chat"}),
    );
    assert_eq!(changed["name"], "新名字✨", "{changed}");
    assert_eq!(changed["driver"], "openai-chat");
    let text = home.config_text();
    assert!(text.contains("name = \"新名字✨\""), "{text}");
    assert!(
        text.contains("key = { secret = \"mine\" }"),
        "没给的不动：{text}"
    );
    // 新的 key：存成新的一条，引用换过去。
    let new_key = format!("{FAKE_KEY}-新");
    let changed = talk.ok(
        "_litemiyu/providers/update",
        json!({"id": "mine", "key": new_key, "name": null}),
    );
    assert_eq!(changed["key"], "secret");
    assert_eq!(changed["name"], "mine", "名字恢复成不写，照编号显示");
    let text = home.config_text();
    assert!(text.contains("key = { secret = \"mine-2\" }"), "{text}");
    assert!(!text.contains("新名字"), "{text}");
    assert!(home.secrets_text().contains(&new_key));
    // key 给 null：去掉引用。
    let changed = talk.ok(
        "_litemiyu/providers/update",
        json!({"id": "mine", "key": null}),
    );
    assert_eq!(changed["key"], "none", "{changed}");
    let answer = talk.call(
        "_litemiyu/providers/update",
        json!({"id": "nobody", "name": "x"}),
    );
    refused(&answer, "id", "unknown_provider");
    talk.finish();
}

#[test]
fn removing_drops_the_provider_and_forgets_a_key_nobody_else_uses() {
    let home = Home::new("remove");
    let config = format!(
        "{}\n[providers.twin]\nbase_url = \"http://127.0.0.1:9/v1\"\nkey = {{ secret = \"mine\" }}\n\n\
         [providers.solo]\nbase_url = \"http://127.0.0.1:9/v1\"\nkey = {{ secret = \"solo\" }}\n",
        two_providers("http://127.0.0.1:9/v1")
    );
    home.write_config(&config);
    home.write_secrets(&format!(
        "mine = \"{FAKE_KEY}\"\nsolo = \"{FAKE_KEY}-solo\"\n"
    ));
    let mut talk = Talk::start(&home);
    assert_eq!(
        talk.ok(
            "_litemiyu/providers/remove",
            json!({"id": "solo", "forgetKey": true})
        ),
        json!({})
    );
    assert!(!home.secrets_text().contains("solo"), "没人再用的密钥删了");
    // twin 还在用 mine：删 mine 这一家，密钥留着。
    talk.ok(
        "_litemiyu/providers/remove",
        json!({"id": "mine", "forgetKey": true}),
    );
    assert!(home.secrets_text().contains("mine ="), "别家还在用的不删");
    let text = home.config_text();
    assert!(
        !text.contains("[providers.mine]") && !text.contains("[providers.solo]"),
        "{text}"
    );
    assert!(
        text.contains("[providers.twin]") && text.contains("# 用户自己写的注释，要留着"),
        "{text}"
    );
    let listed = talk.ok("_litemiyu/providers/list", json!({}));
    let ids: Vec<&str> = listed["providers"]
        .as_array()
        .expect("是数组")
        .iter()
        .filter_map(|p| p["id"].as_str())
        .collect();
    assert_eq!(ids, ["fake", "twin"]);
    let answer = talk.call("_litemiyu/providers/remove", json!({"id": "solo"}));
    refused(&answer, "id", "unknown_provider");
    talk.finish();
}

/// 2026-12-03 帮手十四（手机上实测到的）：应用的假配置（`tools/fake-config.sh`）给模型写了清单里没有的 `name`，删掉这一家以后
/// 配置里留着 `[providers.fake.models."m2"] name = …`，核心照样当这一家在。删了要一行不留，点名要它的模型的要拒。（原来约定里
/// 写明默认模型还指着它、核心不替你改；2026-12-10 项目主人改了，DP-1：指着它的默认模型一并清掉，`cleared.rs` 细测。）
#[test]
fn removing_leaves_nothing_of_the_provider_behind() {
    let home = Home::new("remove-unlisted");
    home.write_config(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n\
         key = { secret = \"fake-model\" }\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\nreasoning = [\"low\", \"high\"]\n\n\
         [providers.fake.models.\"m2\"]\nname = \"模型二🙂\"\nwindow = 1500\n\n\
         [models]\nchat = \"fake/m1\"\n\n[models.catalog]\nurl = \"http://127.0.0.1:9/api.json\"\n",
    );
    home.write_secrets(&format!("fake-model = \"{FAKE_KEY}\"\n"));
    let mut talk = Talk::start(&home);
    let answer = talk.ok(
        "_litemiyu/providers/remove",
        json!({"id": "fake", "forgetKey": true}),
    );
    assert_eq!(answer, json!({"cleared": ["models.chat"]}));
    let text = home.config_text();
    assert!(
        !text.contains("providers.fake") && !text.contains("模型二"),
        "{text}"
    );
    let doc = lm2_core::toml::parse(&text).expect("读得懂");
    assert!(!lm2_core::setup::usable::listed(&doc, "fake"), "{text}");
    let listed = talk.ok("_litemiyu/providers/list", json!({}));
    assert_eq!(listed["providers"], json!([]), "{listed}");
    assert_eq!(
        listed["chat"],
        Value::Null,
        "DP-1：指着它的默认模型一并清掉"
    );
    for wanted in ["fake/m1", "fake/m2"] {
        assert!(
            lm2_core::setup::model(&home.paths(), Some(wanted)).is_err(),
            "点名要删掉的那一家的模型要拒：{wanted}"
        );
    }
    talk.finish();
}

/// 原来的端到端测试 `listing_models_runs_off_the_main_thread_and_stops_when_cancelled`：「放到别的线程、`$/cancel_request` 照编号
/// 叫停」是 Android 才编的薄壳（`lm2` 的 `cli/acp/ext.rs`）的事，在模拟器的走查里守着；这里守门面那一半：拉列表时别的请求照样
/// 办得了（门面不拿全局的锁），叫停了就停、回 `-32800`，写进配置的不撤回。
#[test]
fn listing_models_does_not_hold_up_other_requests_and_stops_when_cancelled() {
    // 列模型的请求接下以后一直不回：拉列表要等满 10 秒。
    let stalled = Server::start_listing(Vec::new(), Reply::stream(vec![Piece::Stall]));
    let home = Home::new("add-cancel");
    let mut talk = Talk::start(&home);
    let started = Instant::now();
    let cancel = Cancel::new();
    let params = json!({"custom": {"id": "slow", "baseUrl": stalled.base_url, "key": FAKE_KEY}});
    let adding = aside(talk.remote(), "_litemiyu/providers/add", params, &cancel);
    wait_listing(&stalled);
    // 拉着列表的时候，别的请求照样当场回。
    let prompt = talk.ok("_litemiyu/prompt/get", json!({}));
    assert_eq!(prompt["builtin"], true);
    cancel.cancel();
    let answer = adding.join().expect("加的那一头没崩");
    talk.heard.push(answer.to_string());
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "取消了就停，不等满 10 秒"
    );
    // 约定：取消了的回 `-32800`（请求被取消），不带 `data.reason`；已经写进配置的不撤回。
    assert_eq!(answer["error"]["code"], -32800, "{answer}");
    assert!(answer["error"]["data"]["reason"].is_null(), "{answer}");
    assert!(
        home.config_text().contains("[providers.slow]"),
        "写进配置的不撤回"
    );
    talk.finish();
}
