//! 温度、输出上限、思考强度进不进请求、写在哪（同发行版 2026.11.2，帮手三十三 2026-11-26 照 `h35/cmp/cfgcheck.py` 和
//! `h33/cmp/temp.py` 对出来的）：输出上限三种接口都写模型的最大输出、和这一次压到的取小的（CT-9l 起；以前 OpenAI Chat、
//! Responses 只写压到的）；Anthropic 没有的另写保守值；温度照配置带，Anthropic 开着思考的不带；隔离式的摘要请求也带温度、思考强度。

use std::path::{Path, PathBuf};

use lm2_net::Body as _;

use super::Body;
use crate::drivers::Driver;
use crate::record;
use crate::setup::{Model, Paths};
use crate::store;
use crate::turn::Conn;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/limits"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn model(driver: Driver, more: impl FnOnce(&mut Model)) -> Model {
    let mut m = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        driver: Some(driver),
        ..Model::default()
    };
    more(&mut m);
    m
}

/// 一句话的会话，编一次平常的请求，交回整个请求体。
fn body_of(name: &str, m: &Model, cap: Option<u64>) -> String {
    let root = scratch(name);
    let paths = Paths::under(&root);
    let conn = Conn::new(&paths, m).expect("备得好");
    conn.set_cap(cap);
    let s = store::create(&paths.data, "s1", Path::new("/w"), "p/m").expect("建得了");
    s.append(&record::user("一", None)).expect("写得进");
    let mut body = Body::new(&conn, &s, s.len());
    let len = body.len().expect("数得出");
    let mut out = Vec::new();
    body.write_to(&mut out).expect("编得出");
    assert_eq!(out.len() as u64, len, "先报的长度和写出去的一样");
    String::from_utf8(out).expect("utf8")
}

fn three_levels(m: &mut Model) {
    m.reasoning = Some(vec!["low".into(), "medium".into(), "high".into()]);
    m.effort = Some("medium".into());
}

#[test]
fn chat_sends_the_temperature_and_the_models_max_output() {
    let m = model(Driver::Chat, |m| {
        m.temperature = Some(0.5);
        m.max_output = Some(4000);
        three_levels(m);
    });
    // 模型的最大输出写成 `max_tokens`，接在温度前面（CT-9l）。
    let body = body_of("chat", &m, None);
    assert!(
        body.ends_with(r#""include_usage":true},"max_tokens":4000,"temperature":0.5,"reasoning_effort":"medium"}"#),
        "{body}"
    );
    // 这一次压了的和最大输出取小的（同 Anthropic）。
    let body = body_of("chat-cap", &m, Some(6000));
    assert!(
        body.ends_with(r#""include_usage":true},"max_tokens":4000,"temperature":0.5,"reasoning_effort":"medium"}"#),
        "{body}"
    );
    assert!(body_of("chat-cap2", &m, Some(3000)).contains(r#","max_tokens":3000,"#));
    // 没写最大输出（配置、目录都没有）的只写压到的；都没有的不写。
    let bare = model(Driver::Chat, |_| {});
    assert!(
        body_of("chat-bare-cap", &bare, Some(6000))
            .ends_with(r#""include_usage":true},"max_tokens":6000}"#)
    );
    // 没写温度的不带；整数的温度照最短的写法。
    let plain = model(Driver::Chat, |_| {});
    assert!(body_of("chat-plain", &plain, None).ends_with(r#""include_usage":true}}"#));
    let one = model(Driver::Chat, |m| m.temperature = Some(1.0));
    assert!(body_of("chat-one", &one, None).ends_with(r#","temperature":1}"#));
}

/// OpenAI 官方的 Chat 接口认 `max_completion_tokens`（会思考的模型收到 `max_tokens` 报错），别家兼容接口照 `max_tokens`（CT-9l）。
#[test]
fn chat_to_openai_itself_names_the_limit_max_completion_tokens() {
    let official = model(Driver::Chat, |m| {
        m.base_url = "https://api.openai.com/v1".into();
        m.max_output = Some(128_000);
    });
    let body = body_of("chat-openai", &official, None);
    assert!(
        body.ends_with(r#""include_usage":true},"max_completion_tokens":128000}"#),
        "{body}"
    );
    assert!(!body.contains("max_tokens"), "{body}");
    let deepseek = model(Driver::Chat, |m| {
        m.base_url = "https://api.deepseek.com".into();
        m.max_output = Some(393_216);
    });
    assert!(
        body_of("chat-deepseek", &deepseek, None)
            .ends_with(r#""include_usage":true},"max_tokens":393216}"#)
    );
}

#[test]
fn anthropic_writes_the_max_output_and_drops_the_temperature_while_thinking() {
    let m = model(Driver::Anthropic, |m| {
        m.temperature = Some(0.5);
        m.max_output = Some(4000);
    });
    let body = body_of("anthropic", &m, None);
    assert!(
        body.starts_with(r#"{"model":"m","max_tokens":4000,"#),
        "{body}"
    );
    assert!(
        body.ends_with(r#"],"stream":true,"temperature":0.5}"#),
        "{body}"
    );
    // 压到的比最大输出小的照压到的，大的照最大输出。
    assert!(body_of("anthropic-cap", &m, Some(3000)).contains(r#""max_tokens":3000,"#));
    assert!(body_of("anthropic-cap2", &m, Some(9000)).contains(r#""max_tokens":4000,"#));
    // 开着思考（档位）的不带温度；`off` 的带，接在思考的开关前面。
    let thinking = model(Driver::Anthropic, |m| {
        m.temperature = Some(0.5);
        three_levels(m);
    });
    let body = body_of("anthropic-thinking", &thinking, None);
    assert!(!body.contains("temperature"), "{body}");
    assert!(body.contains(r#""max_tokens":8192,"#), "{body}");
    let off = model(Driver::Anthropic, |m| {
        m.temperature = Some(0.5);
        m.reasoning = Some(vec!["off".into(), "low".into()]);
        m.effort = Some("off".into());
    });
    assert!(
        body_of("anthropic-off", &off, None)
            .ends_with(r#""stream":true,"temperature":0.5,"thinking":{"type":"disabled"}}"#)
    );
}

#[test]
fn responses_sends_the_temperature_and_the_models_max_output() {
    let m = model(Driver::Responses, |m| {
        m.temperature = Some(0.25);
        m.max_output = Some(3000);
    });
    let body = body_of("responses", &m, None);
    assert!(
        body.ends_with(
            r#""store":false,"stream":true,"max_output_tokens":3000,"temperature":0.25}"#
        ),
        "{body}"
    );
    // 压到的比最大输出大的照最大输出，小的照压到的（CT-9l，同 Anthropic）。
    assert!(
        body_of("responses-cap", &m, Some(5000))
            .ends_with(r#""stream":true,"max_output_tokens":3000,"temperature":0.25}"#)
    );
    assert!(body_of("responses-cap2", &m, Some(2000)).contains(r#""max_output_tokens":2000,"#));
}

/// Responses 的会思考的模型（配置写了思考档位）没定强度也要加密的思考（施工 PH-1，同 Miyu ME-2 路由那一条）：只接 `include`；
/// 定了档位、`off` 的照旧；没写档位的模型什么都不加。
#[test]
fn responses_asks_a_thinking_model_for_its_encrypted_thinking_without_an_effort() {
    let levels = |effort: Option<&str>| {
        model(Driver::Responses, |m| {
            m.reasoning = Some(vec!["off".into(), "low".into(), "high".into()]);
            m.effort = effort.map(str::to_owned);
        })
    };
    let body = body_of("responses-thinks", &levels(None), None);
    assert!(
        body.ends_with(r#""store":false,"stream":true,"include":["reasoning.encrypted_content"]}"#),
        "{body}"
    );
    assert!(!body.contains(r#""reasoning":"#), "{body}");
    assert!(
        body_of("responses-thinks-high", &levels(Some("high")), None).ends_with(
            r#""stream":true,"reasoning":{"effort":"high","summary":"auto"},"include":["reasoning.encrypted_content"]}"#
        )
    );
    assert!(
        body_of("responses-thinks-off", &levels(Some("off")), None)
            .ends_with(r#""stream":true,"reasoning":{"effort":"none"}}"#)
    );
    let plain = body_of("responses-plain", &model(Driver::Responses, |_| {}), None);
    assert!(
        plain.ends_with(r#""store":false,"stream":true}"#),
        "{plain}"
    );
}

/// 隔离式的摘要请求（OpenAI Chat 另写开头、结尾的那一份）也带温度、思考强度，不写输出上限。
#[test]
fn the_isolated_summary_request_carries_the_temperature_and_effort() {
    let root = scratch("isolated");
    let paths = Paths::under(&root);
    let m = model(Driver::Chat, |m| {
        m.temperature = Some(0.5);
        m.max_output = Some(4000);
        three_levels(m);
    });
    let conn = Conn::new(&paths, &m).expect("备得好");
    let s = store::create(&paths.data, "s1", Path::new("/w"), "p/m").expect("建得了");
    s.append(&record::user("一", None)).expect("写得进");
    let mut body = Body::summary(&conn, &s, s.len(), "summarize", true);
    let len = body.len().expect("数得出");
    let mut out = Vec::new();
    body.write_to(&mut out).expect("编得出");
    assert_eq!(out.len() as u64, len);
    let text = String::from_utf8(out).expect("utf8");
    assert!(
        text.ends_with(r#"],"stream":true,"stream_options":{"include_usage":true},"max_tokens":4000,"temperature":0.5,"reasoning_effort":"medium"}"#),
        "{text}"
    );
}

/// 无功能的会话（一件工具都没有）里模型硬调过工具：之后的请求带一个空的 `tools`，没调过的不带（同旧程序
/// `openai_chat/wire.rs` 的 `listed`，帮手四十五）。
#[test]
fn a_bare_session_with_calls_in_its_history_sends_an_empty_tools_list() {
    use lm2_net::Body as _;
    let root = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/body"
    ))
    .join("bare-called");
    let _ = std::fs::remove_dir_all(&root);
    let paths = crate::setup::Paths::under(&root);
    let model = crate::setup::Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        key: None,
        ..crate::setup::Model::default()
    };
    let mut conn = crate::turn::Conn::new(&paths, &model).expect("备得好");
    conn.set_preset(crate::presets::Chosen::Bare);
    let s =
        crate::store::create(&paths.data, "s1", std::path::Path::new("/w"), "p/m").expect("建得了");
    let whole = |s: &crate::store::Session| {
        let mut body = super::Body::new(&conn, s, s.len());
        let len = body.len().expect("数得出");
        let mut out = Vec::new();
        body.write_to(&mut out).expect("编得出");
        assert_eq!(out.len() as u64, len, "先报的长度和写出去的一样");
        String::from_utf8(out).expect("utf8")
    };
    s.append(&crate::record::user("一", None)).expect("写得进");
    assert!(!whole(&s).contains("\"tools\""), "没调过的不带");
    let reply = crate::openai::Reply {
        calls: vec![crate::openai::Call {
            id: "c1".into(),
            name: "shell".into(),
            arguments: "{}".into(),
        }],
        ..crate::openai::Reply::default()
    };
    s.append(&crate::record::assistant(&reply, "p/m"))
        .expect("写得进");
    s.append(&crate::record::tool(
        "c1",
        "shell",
        false,
        "There is no tool named \"shell\".\n",
    ))
    .expect("写得进");
    let text = whole(&s);
    assert!(
        text.contains(r#"}],"tools":[],"stream":true"#),
        "调过的带一个空的：{text}"
    );
}

/// 施工 PH-3：请求头里 `{max_output}` 照这一次请求写了的输出上限（Anthropic 一定写、压了的写压到的），没写的照模型资料；
/// `{context_window}` 照这时的窗口，`{model}` 照请求体里的模型名；都没有的没有。
#[test]
fn the_header_values_follow_what_the_request_writes() {
    let sent = |name: &str, m: &Model, cap: Option<u64>| {
        let root = scratch(name);
        let conn = Conn::new(&Paths::under(&root), m).expect("备得好");
        conn.set_cap(cap);
        let got = conn.sent();
        (got.model.to_owned(), got.context_window, got.max_output)
    };
    let anthropic = model(Driver::Anthropic, |m| {
        m.max_output = Some(4000);
        m.window = Some(64_000);
    });
    assert_eq!(
        sent("sent-a", &anthropic, None),
        ("m".to_owned(), Some(64_000), Some(4000))
    );
    assert_eq!(
        sent("sent-a-cap", &anthropic, Some(1000)),
        ("m".to_owned(), Some(64_000), Some(1000)),
        "压了的照写进请求的"
    );
    let chat = model(Driver::Chat, |m| m.max_output = Some(4000));
    assert_eq!(
        sent("sent-c", &chat, None),
        ("m".to_owned(), None, Some(4000)),
        "请求里写的模型资料"
    );
    assert_eq!(
        sent("sent-c-cap", &chat, Some(6000)),
        ("m".to_owned(), None, Some(4000)),
        "请求里写的是和最大输出取小的（CT-9l）"
    );
    assert_eq!(
        sent("sent-none", &model(Driver::Chat, |_| {}), None),
        ("m".to_owned(), None, None)
    );
}
