//! `session_usage` 报的上下文估数照旧程序内核的数法（2026-11-28 帮手四十九）：一条回答里每次调用另算上它的编号（旧程序记成调用
//! 的私有数据 `{"id":"…"}`，`lm-kernel/src/kernel/estimate.rs` 的 `blocks_of` 把它算进去）。这一步以前少算了这一截，帮手四十二对着
//! 发行版量到差 4。
//!
//! 连着调两次：第二次报的比第一次多的，正好是这中间多出来的两条消息（第一次的结果、第二次的调用）照旧程序的数法算的数。

use crate::cli::{Home, Input, serve, stream};
use crate::replies::{runs, says};
use crate::wire_replies;

/// 报的估数（`Context: about N tokens.`）。
fn reported(content: &str) -> u64 {
    let line = content
        .lines()
        .find(|l| l.starts_with("Context: "))
        .expect("有上下文那一行");
    line.split_whitespace()
        .find_map(|w| w.parse().ok())
        .expect("有数")
}

#[test]
fn the_context_estimate_counts_each_call_id_like_the_old_kernel() {
    let server = serve(vec![
        stream(runs("session_usage", "{}")),
        stream(runs("session_usage", "{}")),
        stream(says(&["好"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let out = home.run(&["ask", "--yes", "看看用量"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let last: serde_json::Value =
        serde_json::from_str(server.talks().last().expect("有请求")).expect("是 JSON");
    let tools: Vec<&str> = last["messages"]
        .as_array()
        .expect("有消息")
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(tools.len(), 2, "{tools:?}");
    // 第一次的结果：照字节算；第二次的调用：名字、参数、编号那一段（`{"id":"call_1"}`）加起来算，各向上取整。CT-3 起调的是
    // `shell`，参数是跑命令的那一份。
    let result = (tools[0].len() as u64).div_ceil(4);
    let call = ("shell".len()
        + crate::replies::tool_shell("session_usage", "{}").len()
        + r#"{"id":"call_1"}"#.len()) as u64;
    assert_eq!(
        reported(tools[1]) - reported(tools[0]),
        result + call.div_ceil(4),
        "{tools:?}"
    );
}

/// 思考的字和私有数据照旧程序内核的数法算（2026-11-28 帮手六十四）：Anthropic 思考块的签名记成 `{"signature":"…"}`，Responses
/// 加密的思考记成 `{"id":"…","encrypted_content":"…"}`，连同思考的字、调用的编号一起算进这一条回答。原来这两种接口带着签名、
/// 加密内容的回答编成 OpenAI Chat 时不写思考，思考的字、签名、加密的内容一个字节都没算。思考里有中文、表情。
fn thinking_counted(
    driver: &str,
    reply: fn(&str, &str, &str, Option<wire_replies::Call<'_>>) -> String,
) -> (u64, u64) {
    let (think, secret) = ("先想一想：看看用量 😀。", "c2lnbmF0dXJl+/0123456789==");
    // CT-3：在 `shell` 里经命令调。
    let usage = crate::replies::tool_shell("session_usage", "{}");
    let server = serve(vec![
        stream(reply(
            think,
            secret,
            "看一下",
            Some(("id_1", "shell", &usage)),
        )),
        stream(reply(
            think,
            secret,
            "再看一下",
            Some(("id_2", "shell", &usage)),
        )),
        stream(reply("", "", "好", None)),
    ]);
    let home = Home::new(None);
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"{driver}\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nreasoning = [\"low\", \"high\"]\neffort = \"high\"\n\n[models]\nchat = \"fake/m1\"\n",
        server.base_url
    ));
    let out = home.run(&["ask", "--yes", "看看用量"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let last: serde_json::Value =
        serde_json::from_str(server.talks().last().expect("有请求")).expect("是 JSON");
    let mut outputs = Vec::new();
    usage_outputs(&last, &mut outputs);
    assert_eq!(outputs.len(), 2, "{last}");
    let result = (outputs[0].len() as u64).div_ceil(4);
    let grew = reported(&outputs[1]) - reported(&outputs[0]);
    let words = think.len() + "再看一下".len() + "shell".len() + usage.len();
    let private = if driver == "anthropic" {
        format!(r#"{{"id":"id_2"}}{{"signature":"{secret}"}}"#)
    } else {
        format!(r#"{{"call_id":"id_2"}}{{"id":"rs_1","encrypted_content":"{secret}"}}"#)
    };
    (grew, result + ((words + private.len()) as u64).div_ceil(4))
}

/// 请求里所有 `session_usage` 的结果（以「Usage so far」开头的字符串），照先后。
fn usage_outputs(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::String(s) if s.starts_with("Usage so far") => out.push(s.clone()),
        serde_json::Value::Array(items) => items.iter().for_each(|v| usage_outputs(v, out)),
        serde_json::Value::Object(map) => map.values().for_each(|v| usage_outputs(v, out)),
        _ => {}
    }
}

#[test]
fn anthropic_signatures_and_thinking_are_counted_like_the_old_kernel() {
    let (grew, expected) = thinking_counted("anthropic", wire_replies::anthropic);
    assert_eq!(grew, expected);
}

#[test]
fn responses_encrypted_reasoning_and_thinking_are_counted_like_the_old_kernel() {
    let (grew, expected) = thinking_counted("openai-responses", wire_replies::responses);
    assert_eq!(grew, expected);
}
