//! 回答进行中换了模型、思考程度以后插的话，Anthropic、Responses 两种接口下（2026-11-28 帮手六十四；`switch_midturn.rs` 是 OpenAI
//! Chat 的那四条，帮手四十九写的）。同样的按键拿发行版 2026.11.3 跑过，两种接口下发出去的请求体和新版逐字节一样；
//! 这里只断言模型、思考程度和最后一句的字：
//!
//! - 这一轮说完了才听到的那一句：交给换过的模型，前面带模型那一行（另成一块文字，接起来和 OpenAI Chat 的那一句一样）。
//! - 这一轮里还有下一次请求、在那一次里就听到的：照换之前的模型发、不带那一行。
//! - 换了模型以后由后台命令的回报叫醒的一轮：回报前面带模型那一行。
//! - 带过以后再说的一句不再带。
//!
//! 回答都先想一段（带签名、加密的内容），回传时照各家的写法带上。不靠真的时间，同 `switch_midturn.rs`（2026-11-30 帮手九十四）。

use lm2_testkit::{Piece, Reply};

use crate::support::{Session, served_replies};
use crate::switch_midturn::{Hold, WAITS_FOR_GO, go, pick_high, pick_model, without_new_env};
use crate::wire_replies::{Call, anthropic, responses};

/// 一种接口：配置里的写法、回答的写法。
#[derive(Clone, Copy)]
struct Wire {
    driver: &'static str,
    reply: fn(&str, &str, &str, Option<Call<'_>>) -> String,
    /// 回答里「说完」那一段的头一个字（停在它以前）。
    end: &'static str,
    /// 回答里「开始调用」那一段的头一个字。
    call: &'static str,
}

const ANTHROPIC: Wire = Wire {
    driver: "anthropic",
    reply: anthropic,
    end: "event: message_delta",
    call: "\"type\":\"tool_use\"",
};

const RESPONSES: Wire = Wire {
    driver: "openai-responses",
    reply: responses,
    end: "event: response.completed",
    call: "\"type\":\"function_call\"",
};

const THINK: &str = "想一想：先答这一句 😀。";

impl Wire {
    fn says(self, text: &str) -> String {
        (self.reply)(THINK, "c2ln+/0=", text, None)
    }

    fn calls(self, text: &str, name: &str, args: &str) -> String {
        (self.reply)(THINK, "c2ln+/0=", text, Some(("id_1", name, args)))
    }

    fn plain(self, text: &str) -> Reply {
        Reply::stream(vec![Piece::Bytes(self.says(text).into_bytes())])
    }

    /// 两个模型，`m1` 有三档思考程度。
    fn config(self, base_url: &str) -> String {
        format!(
            "[providers.fake]\ndriver = \"{}\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
             [providers.fake.models.\"m1\"]\nwindow = 128000\nreasoning = [\"low\", \"medium\", \"high\"]\n\n\
             [providers.fake.models.\"m2\"]\nwindow = 64000\n\n[models]\nchat = \"fake/m1\"\n\n[tui]\nkeys = \"arrows\"\n",
            self.driver
        )
    }
}

/// 一份回答停在 `marker` 所在的那一段以前，等 [`Hold::release_after`]：停着的时候换模型、插话。
fn held(all: &str, marker: &str) -> (Reply, Hold) {
    let at = all.find(marker).expect("有那一段");
    let at = all[..at].rfind("event:").expect("是一段");
    let hold = Hold::new();
    let reply = Reply::stream(vec![
        Piece::Bytes(all.as_bytes()[..at].to_vec()),
        hold.piece(),
        Piece::Bytes(all.as_bytes()[at..].to_vec()),
    ]);
    (reply, hold)
}

/// 最后一条消息里的字接起来（Anthropic 的几块文字、Responses 的几段 `input_text`；工具结果不算）。
fn last_text(message: &serde_json::Value) -> String {
    match &message["content"] {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(parts) => parts
            .iter()
            .filter(|p| matches!(p["type"].as_str(), Some("text" | "input_text")))
            .filter_map(|p| p["text"].as_str())
            .collect(),
        _ => String::new(),
    }
}

/// 对话的几次请求（带 `tools` 的，起标题的不算）：模型、思考程度、最后一条消息的字（跨档另带的环境那一行去掉，
/// [`without_new_env`]）。
fn talks(bodies: Vec<Vec<u8>>) -> Vec<(String, String, String)> {
    let mut talks: Vec<(String, String, String)> = bodies
        .iter()
        .filter_map(|b| serde_json::from_slice::<serde_json::Value>(b).ok())
        .filter(|j| j.get("tools").is_some())
        .map(|j| {
            let list = j.get("messages").or_else(|| j.get("input"));
            let last = list
                .and_then(|m| m.as_array())
                .and_then(|m| m.iter().rev().find(|m| m.get("role").is_some()))
                .map(last_text)
                .unwrap_or_default();
            let effort = j["output_config"]["effort"]
                .as_str()
                .or(j["reasoning"]["effort"].as_str())
                .unwrap_or_default();
            (
                j["model"].as_str().unwrap_or_default().to_owned(),
                effort.to_owned(),
                last,
            )
        })
        .collect();
    without_new_env(&mut talks);
    talks
}

/// 头一句的回答停在说完以前，这时照 `switch` 换了、插一句；这一轮说完了才听到它。
fn said_while_answering(wire: Wire, switch: fn(&Session)) -> Vec<(String, String, String)> {
    let (first, hold) = held(&wire.says("第一句的回答"), wire.end);
    let server = served_replies(vec![
        first,
        wire.plain("第二句的回答"),
        wire.plain("第三句的回答"),
    ]);
    let session = Session::launch(Some(&wire.config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("头一句话");
    session.press_enter();
    session.wait_for("第一句的回答", "第一轮在答");
    switch(&session);
    session.type_text("插的话");
    session.press_enter();
    hold.release_after(&session, "插的话");
    session.wait_done("第二句的回答", "插的话那一轮答完");
    session.type_text("第三句话");
    session.press_enter();
    session.wait_done("第三句的回答", "第三句答完");
    talks(server.received())
}

fn model_switch(wire: Wire) {
    let talks = said_while_answering(wire, pick_model);
    assert_eq!(talks.len(), 3, "{talks:?}");
    assert_eq!(talks[0].0, "m1");
    assert_eq!(
        (talks[1].0.as_str(), talks[1].2.as_str()),
        (
            "m2",
            "<model provider=\"fake\" name=\"m2\" effort=\"default\"/>\n插的话"
        )
    );
    assert_eq!(
        (talks[2].0.as_str(), talks[2].2.as_str()),
        ("m2", "第三句话"),
        "带过以后不再带"
    );
}

fn effort_switch(wire: Wire) {
    let talks = said_while_answering(wire, pick_high);
    assert_eq!(talks.len(), 3, "{talks:?}");
    assert_eq!(
        talks[1],
        (
            "m1".to_owned(),
            "high".to_owned(),
            "<model provider=\"fake\" name=\"m1\" effort=\"high\"/>\n插的话".to_owned()
        )
    );
    assert_eq!(talks[2].2, "第三句话", "带过以后不再带");
}

fn heard_in_the_same_turn(wire: Wire) {
    let first = wire.calls(
        "先说一半",
        "shell",
        r#"{"command":"echo x","description":"Echo"}"#,
    );
    let (first, hold) = held(&first, wire.call);
    let server = served_replies(vec![
        first,
        wire.plain("第二次的回答"),
        wire.plain("第三句的回答"),
    ]);
    let session = Session::launch(Some(&wire.config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("头一句话");
    session.press_enter();
    session.wait_for("先说一半", "第一轮在答");
    pick_model(&session);
    session.type_text("插的话");
    session.press_enter();
    hold.release_after(&session, "插的话");
    session.wait_done("第二次的回答", "这一轮答完");
    session.type_text("第三句话");
    session.press_enter();
    session.wait_done("第三句的回答", "第三句答完");
    let talks = talks(server.received());
    assert_eq!(talks.len(), 3, "{talks:?}");
    assert_eq!(
        (talks[1].0.as_str(), talks[1].2.as_str()),
        ("m1", "插的话"),
        "一轮中间照旧的模型"
    );
    assert_eq!(
        (talks[2].0.as_str(), talks[2].2.as_str()),
        (
            "m2",
            "<model provider=\"fake\" name=\"m2\" effort=\"default\"/>\n第三句话"
        )
    );
}

fn report_after_switch(wire: Wire) {
    let server = served_replies(vec![
        Reply::stream(vec![Piece::Bytes(
            wire.calls(
                "放到后台",
                "shell",
                &serde_json::json!({"command": WAITS_FOR_GO, "run_in_background": true, "description": "Bg"})
                    .to_string(),
            )
            .into_bytes(),
        )]),
        wire.plain("放到后台了"),
        wire.plain("看到回报了"),
    ]);
    let session = Session::launch(Some(&wire.config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("头一句话");
    session.press_enter();
    session.wait_done("放到后台了", "第一轮答完");
    pick_model(&session);
    go(&session);
    session.wait_done("看到回报了", "回报叫醒的一轮");
    let talks = talks(server.received());
    assert_eq!(talks.len(), 3, "{talks:?}");
    assert_eq!(talks[2].0, "m2");
    assert!(
        talks[2]
            .2
            .starts_with("<model provider=\"fake\" name=\"m2\" effort=\"default\"/>\n<command-ended job=\"j1\" title=\"Bg\" reason=\"exited\">\n"),
        "{}",
        talks[2].2
    );
}

#[test]
fn anthropic_words_said_after_a_model_switch_while_answering_carry_the_model_line() {
    model_switch(ANTHROPIC);
}

#[test]
fn anthropic_words_said_after_an_effort_switch_while_answering_carry_the_new_level() {
    effort_switch(ANTHROPIC);
}

#[test]
fn anthropic_words_heard_later_in_the_same_turn_still_go_to_the_old_model() {
    heard_in_the_same_turn(ANTHROPIC);
}

#[test]
fn anthropic_a_report_after_a_model_switch_carries_the_model_line() {
    report_after_switch(ANTHROPIC);
}

#[test]
fn responses_words_said_after_a_model_switch_while_answering_carry_the_model_line() {
    model_switch(RESPONSES);
}

#[test]
fn responses_words_said_after_an_effort_switch_while_answering_carry_the_new_level() {
    effort_switch(RESPONSES);
}

#[test]
fn responses_words_heard_later_in_the_same_turn_still_go_to_the_old_model() {
    heard_in_the_same_turn(RESPONSES);
}

#[test]
fn responses_a_report_after_a_model_switch_carries_the_model_line() {
    report_after_switch(RESPONSES);
}
