//! 联网的：取目录（`_litemiyu/providers/catalog`）、照目录加一家、重新拉模型列表（`refresh`）、测试连接（`test`）。目录、供应商都是
//! 本机的假服务器（目录经 `models.catalog.url` 指过去），不连外网（原来是端到端测试 `tests/pty/acp/ext_net.rs`，帮手五写，帮手十一
//! 挪过来）。

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use lm2_core::turn::Cancel;
use lm2_testkit::{Piece, Reply, Server};

use super::{FAKE_KEY, Home, Talk, aside, model_ids, refused, served_listing, wait_listing};
use crate::json::{Value, json};

/// 裁过的真目录（端到端测试的零件，`settings` 的测试也用它）。
const TRIMMED: &str = crate::settings::CATALOG_TEXT;

/// 测试里允许取目录（[`super::ENV`] 默认关着）。
pub(super) const UPDATE: [(&str, &str); 1] = [("LITEMIYU_CATALOG_UPDATE", "true")];

/// 本机的假目录服务器：什么请求都回 `body`（JSON），数着来了几次。交回地址和次数（同端到端测试 `catalog.rs` 的 `serve_catalog`）。
pub(super) fn serve_catalog(body: &'static str) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("绑得上本机回环");
    let port = listener.local_addr().expect("有地址").port();
    let count = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&count);
    std::thread::Builder::new()
        .spawn(move || {
            for socket in listener.incoming() {
                let Ok(mut socket) = socket else {
                    return;
                };
                let mut got = Vec::new();
                let mut chunk = [0u8; 4096];
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => got.extend_from_slice(&chunk[..n]),
                    }
                }
                counted.fetch_add(1, Ordering::SeqCst);
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                if socket.write_all(reply.as_bytes()).is_err() {}
            }
        })
        .expect("起得了线程");
    (format!("http://127.0.0.1:{port}/api.json"), count)
}

/// 说一句话，分几段到（同端到端测试 `replies.rs` 的 `says`）。
fn says(pieces: &[&str]) -> String {
    let mut events: Vec<String> = pieces
        .iter()
        .map(|piece| {
            let delta = json!({"choices": [{"index": 0, "delta": {"content": piece}, "finish_reason": null}]});
            delta.to_string()
        })
        .collect();
    events.push(r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":120,"completion_tokens":12,"total_tokens":132}}"#.into());
    events
        .iter()
        .map(|e| format!("data: {e}\n\n"))
        .collect::<String>()
        + "data: [DONE]\n\n"
}

/// 只有一家的目录：编号 `fakevendor`，地址是本机的假供应商 `base_url`，OpenAI 兼容。
fn one_vendor(base_url: &str) -> &'static str {
    let text = format!(
        r#"{{"fakevendor":{{"id":"fakevendor","name":"假供应商","api":"{base_url}","npm":"@ai-sdk/openai-compatible","env":["FAKE_VENDOR_KEY"],"models":{{"m1":{{"id":"m1","name":"模型一","tool_call":true,"limit":{{"context":128000,"output":8000}},"modalities":{{"input":["text","image"],"output":["text"]}}}}}}}}}}"#
    );
    Box::leak(text.into_boxed_str())
}

/// 目录地址写进配置（界面语言中文）。
pub(super) fn catalog_config(url: &str) -> String {
    format!("[ui]\nlanguage = \"zh\"\n\n[models.catalog]\nurl = \"{url}\"\n")
}

/// 列表里编号是 `id` 的那一家。
fn vendor<'a>(list: &'a Value, id: &str) -> Option<&'a Value> {
    list.as_array()?.iter().find(|v| v["id"] == id)
}

#[test]
fn the_catalog_is_fetched_once_when_missing_and_again_when_asked() {
    let (url, count) = serve_catalog(TRIMMED);
    let home = Home::new("catalog");
    home.write_config(&catalog_config(&url));
    let mut talk = Talk::start_with(&home, &UPDATE);
    let got = talk.ok("_litemiyu/providers/catalog", json!({"refresh": false}));
    assert_eq!(got["available"], true, "{got}");
    assert_eq!(got["error"], Value::Null);
    let deepseek = vendor(&got["featured"], "deepseek").expect("常用的里有 DeepSeek");
    assert_eq!(deepseek["name"], "DeepSeek");
    assert_eq!(deepseek["supported"], true);
    assert_eq!(deepseek["env"], json!(["DEEPSEEK_API_KEY"]));
    let all = got["all"].as_array().expect("是数组").len();
    assert!(
        all > got["featured"].as_array().expect("是数组").len(),
        "全目录比常用的多"
    );
    assert_eq!(count.load(Ordering::SeqCst), 1);
    // 本地有了：不再取。
    let again = talk.ok("_litemiyu/providers/catalog", json!({}));
    assert_eq!(again["available"], true);
    assert_eq!(count.load(Ordering::SeqCst), 1, "本地有目录的不取");
    talk.ok("_litemiyu/providers/catalog", json!({"refresh": true}));
    assert_eq!(count.load(Ordering::SeqCst), 2, "要刷新的再取");
    talk.finish();
}

#[test]
fn an_unreachable_catalog_is_not_an_error() {
    let home = Home::new("catalog-down");
    home.write_config(&catalog_config("http://127.0.0.1:9/api.json"));
    let mut talk = Talk::start_with(&home, &UPDATE);
    let got = talk.ok("_litemiyu/providers/catalog", json!({}));
    assert_eq!(got["available"], false, "{got}");
    assert_eq!(
        (got["featured"].clone(), got["all"].clone()),
        (json!([]), json!([]))
    );
    assert!(
        got["error"].as_str().is_some_and(|e| !e.is_empty()),
        "{got}"
    );
    talk.finish();
}

#[test]
fn a_provider_added_from_the_catalog_takes_its_address_from_the_catalog() {
    let server = served_listing(r#"{"data":[{"id":"m1"},{"id":"m2"}]}"#, vec![]);
    let (url, _) = serve_catalog(one_vendor(&server.base_url));
    let home = Home::new("catalog-add");
    home.write_config(&catalog_config(&url));
    let mut talk = Talk::start_with(&home, &UPDATE);
    let got = talk.ok("_litemiyu/providers/catalog", json!({}));
    assert!(vendor(&got["all"], "fakevendor").is_some(), "{got}");
    // 目录里有、没给 key 的不加。
    let answer = talk.call("_litemiyu/providers/add", json!({"catalog": "fakevendor"}));
    refused(&answer, "key", "need_key");
    let added = talk.ok(
        "_litemiyu/providers/add",
        json!({"catalog": "fakevendor", "key": FAKE_KEY}),
    );
    assert_eq!(added["id"], "fakevendor", "编号照目录的编号：{added}");
    assert_eq!(added["catalog"], "fakevendor");
    assert_eq!(added["baseUrl"], server.base_url.as_str(), "地址照目录推");
    assert_eq!(added["driver"], "openai-chat");
    assert_eq!(added["modelsError"], Value::Null, "{added}");
    let mut ids = model_ids(&added);
    ids.sort_unstable();
    assert_eq!(ids, ["m1", "m2"]);
    let text = home.config_text();
    assert!(text.contains("[providers.fakevendor]"), "{text}");
    assert!(!text.contains("base_url"), "地址照目录推，不写：{text}");
    // 再加一次同一家：编号错开，另写 `catalog`（同设置页）。
    let again = talk.ok(
        "_litemiyu/providers/add",
        json!({"catalog": "fakevendor", "key": FAKE_KEY}),
    );
    assert_eq!(again["id"], "fakevendor-2", "{again}");
    assert!(home.config_text().contains("catalog = \"fakevendor\""));
    talk.finish();
}

#[test]
fn refresh_lists_the_models_again_and_reports_failures() {
    let server = served_listing(r#"{"data":[{"id":"新模型🆕"}]}"#, vec![]);
    let home = Home::new("refresh");
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.down]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n",
        server.base_url
    ));
    let mut talk = Talk::start(&home);
    let got = talk.ok("_litemiyu/providers/refresh", json!({"id": "fake"}));
    assert_eq!(model_ids(&got), ["新模型🆕"], "{got}");
    assert!(got["modelsFetchedAt"].is_string());
    let answer = talk.call("_litemiyu/providers/refresh", json!({"id": "down"}));
    assert_eq!(
        answer["error"]["code"], -32050,
        "联网失败不用 -32000：{answer}"
    );
    assert_eq!(answer["error"]["data"]["reason"], "network");
    let answer = talk.call("_litemiyu/providers/refresh", json!({"id": "nobody"}));
    refused(&answer, "id", "unknown_provider");
    talk.finish();
}

/// 同终端 `/model`：一家的模型列表一分钟最多拉一次（`lists::due`、`REFETCH`）。存下的是一分钟以内拉的、这个进程一分钟里拉过的，
/// 都不联网，照存下的回（2026-12-03 帮手二十八）。
#[test]
fn refresh_lists_a_provider_at_most_once_a_minute() {
    let server = served_listing(r#"{"data":[{"id":"m1"}]}"#, vec![]);
    let home = Home::new("refresh-minute");
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n",
        server.base_url
    ));
    let listings = || {
        server
            .received()
            .iter()
            .filter(|r| r.path.ends_with("/models"))
            .count()
    };
    let mut talk = Talk::start(&home);
    talk.ok("_litemiyu/providers/refresh", json!({"id": "fake"}));
    assert_eq!(listings(), 1);
    let again = talk.ok("_litemiyu/providers/refresh", json!({"id": "fake"}));
    assert_eq!(listings(), 1, "一分钟以内拉过的不再拉");
    assert_eq!(model_ids(&again), ["m1"], "照存下的回：{again}");
    // 存下的那一份改成很久以前的：这个进程一分钟里拉过，照样不拉。
    let stored = home
        .paths()
        .model_cache()
        .join("providers")
        .join("fake.json");
    let text = std::fs::read_to_string(&stored).expect("存下了");
    let key = r#""fetched":""#;
    let start = text.find(key).expect("记着时刻") + key.len();
    let end = start + text[start..].find('"').expect("时刻是字符串");
    std::fs::write(
        &stored,
        format!("{}2020-01-01T00:00:00Z{}", &text[..start], &text[end..]),
    )
    .expect("写得进");
    talk.ok("_litemiyu/providers/refresh", json!({"id": "fake"}));
    assert_eq!(listings(), 1, "这个进程一分钟里拉过");
    // 一分钟以内也照样认没有的那一家。
    let answer = talk.call("_litemiyu/providers/refresh", json!({"id": "nobody"}));
    refused(&answer, "id", "unknown_provider");
    talk.finish();
}

#[test]
fn testing_a_connection_says_whether_it_works() {
    let server = served_listing(r#"{"data":[{"id":"m1"}]}"#, vec![says(&["你好👋"])]);
    let home = Home::new("test");
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.down]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n",
        server.base_url
    ));
    let mut talk = Talk::start(&home);
    let tested = talk.ok("_litemiyu/providers/test", json!({"id": "fake"}));
    assert_eq!(tested["ok"], true, "{tested}");
    assert!(tested["detail"].as_str().is_some_and(|d| !d.is_empty()));
    let tested = talk.ok(
        "_litemiyu/providers/test",
        json!({"id": "fake", "model": "m1"}),
    );
    assert_eq!(
        (tested["ok"].clone(), tested["model"].clone()),
        (json!(true), json!("m1")),
        "{tested}"
    );
    let tested = talk.ok("_litemiyu/providers/test", json!({"id": "down"}));
    assert_eq!(tested["ok"], false, "{tested}");
    assert!(tested["detail"].as_str().is_some_and(|d| !d.is_empty()));
    talk.finish();
}

#[test]
fn a_refresh_that_hangs_stops_when_cancelled() {
    let stalled = Server::start_listing(Vec::new(), Reply::stream(vec![Piece::Stall]));
    let home = Home::new("refresh-cancel");
    home.write_config(&format!(
        "[providers.slow]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\n",
        stalled.base_url
    ));
    let mut talk = Talk::start(&home);
    let started = Instant::now();
    let cancel = Cancel::new();
    let refreshing = aside(
        talk.remote(),
        "_litemiyu/providers/refresh",
        json!({"id": "slow"}),
        &cancel,
    );
    wait_listing(&stalled);
    cancel.cancel();
    let answer = refreshing.join().expect("拉列表的那一头没崩");
    talk.heard.push(answer.to_string());
    assert!(started.elapsed() < Duration::from_secs(10), "取消了就停");
    assert_eq!(
        answer["error"]["code"], -32800,
        "取消了的回「请求被取消」：{answer}"
    );
    assert!(answer["error"]["data"]["reason"].is_null(), "{answer}");
    talk.finish();
}

/// 不点名模型测试连接：通了的回答里 `model` 是核心挑来试的那一个（约定：首次引导拿它设成默认模型），不是 `null`；配置、目录里
/// 都没写模型的，照列出来的挑（同推荐的挑法），挑出来的设得成默认模型（2026-12-03 应用对真核心时查到，帮手十一）。
#[test]
fn a_test_without_a_model_says_which_model_it_tried() {
    let server = served_listing(r#"{"data":[{"id":"模型甲🅰"},{"id":"m2"}]}"#, vec![]);
    let home = Home::new("test-picked");
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n",
        server.base_url
    ));
    let mut talk = Talk::start(&home);
    let tested = talk.ok("_litemiyu/providers/test", json!({"id": "fake"}));
    assert_eq!(tested["ok"], true, "{tested}");
    assert_eq!(
        tested["model"], "模型甲🅰",
        "列出来的第一个（没有目录的资料）：{tested}"
    );
    let chosen = format!("fake/{}", tested["model"].as_str().unwrap_or_default());
    let set = talk.ok("_litemiyu/models/default", json!({"chat": chosen}));
    assert_eq!(set["chat"], chosen.as_str());
    talk.finish();
}
