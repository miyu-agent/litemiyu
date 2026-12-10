//! 流里写成 `null` 的格当没写（清单乙 1，2026-11-28 帮手八十一）：经 LiteLLM 这类代理的流常把空的格写成 `null`，旧程序用 serde 的
//! `Option` 读，当没写；这里三种接口读流、读用量的每一格都写成 `null` 读一遍，照常读完、和不写这一格的
//! 一样。另有超了上限的流照旧程序的原话报（清单戊 2）。

use crate::drivers::anthropic::testing::{Decoder, read};
use crate::openai::Reply;

fn sse(events: &[&str]) -> String {
    events.iter().map(|e| format!("data: {e}\n\n")).collect()
}

fn ok(stream: Decoder, events: &[&str]) -> (Reply, Vec<String>) {
    let (got, seen) = read(stream, &sse(events));
    match got {
        Ok(r) => (r, seen),
        Err(e) => panic!("该读得完：{}", e.1),
    }
}

fn calls(r: &Reply) -> Vec<(&str, &str, &str)> {
    r.calls
        .iter()
        .map(|c| (c.id.as_str(), c.name.as_str(), c.arguments.as_str()))
        .collect()
}

/// OpenAI Chat：`choices`、`delta`、`tool_calls`、调用的 `index`、`id`、`function`、`name`、`arguments`，用量的
/// `prompt_tokens`、`completion_tokens`、`prompt_cache_hit_tokens`、`cached_tokens` 写成 `null`。
#[test]
fn openai_chat_reads_null_fields_as_absent() {
    let (r, seen) = ok(
        crate::openai::stream,
        &[
            r#"{"choices":null,"usage":null}"#,
            r#"{"choices":[{"index":0,"delta":null,"finish_reason":null}]}"#,
            r#"{"choices":[{"index":0,"delta":{"role":"assistant","content":"你好🙂","tool_calls":null},"finish_reason":null}]}"#,
            r#"{"choices":[{"index":0,"delta":{"content":null,"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"read","arguments":null}}]}}]}"#,
            r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":null,"function":{"name":null,"arguments":"{\"path\":\"中文.md\"}"}}]}}]}"#,
            r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":null,"id":null,"function":null}]}}]}"#,
            r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":null,"completion_tokens":null,"prompt_cache_hit_tokens":null,"prompt_tokens_details":{"cached_tokens":null}}}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":3,"prompt_tokens_details":{"cached_tokens":null}}}"#,
            "[DONE]",
        ],
    );
    assert_eq!(r.text, "你好🙂");
    assert_eq!(seen[0], "text 你好🙂");
    assert_eq!(seen[1], "call 0 read");
    assert_eq!(calls(&r)[0], ("call_1", "read", r#"{"path":"中文.md"}"#));
    assert_eq!(r.finish, "tool_calls");
    assert_eq!(
        (r.usage.input, r.usage.output, r.usage.cache_read),
        (12, 3, 0)
    );
}

/// Anthropic：`message`、`message.usage`、`content_block`、两种 `delta`、`usage`，块里的 `text`、`thinking`，增量的 `text`、
/// `thinking`、`partial_json` 写成 `null`；整段写成 `null` 的不理（同旧程序）。
#[test]
fn anthropic_reads_null_fields_as_absent() {
    let (r, seen) = ok(
        crate::drivers::anthropic::stream,
        &[
            r#"{"type":"message_start","message":null}"#,
            r#"{"type":"message_start","message":{"usage":null}}"#,
            "null",
            r#"{"type":"content_block_start","index":0,"content_block":null}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"不该出现"}}"#,
            r#"{"type":"content_block_start","index":1,"content_block":{"type":"thinking","thinking":null,"signature":null}}"#,
            r#"{"type":"content_block_delta","index":1,"delta":{"type":"thinking_delta","thinking":null}}"#,
            r#"{"type":"content_block_delta","index":1,"delta":{"type":"thinking_delta","thinking":"想一想🤔"}}"#,
            r#"{"type":"content_block_start","index":2,"content_block":{"type":"text","text":null}}"#,
            r#"{"type":"content_block_delta","index":2,"delta":null}"#,
            r#"{"type":"content_block_delta","index":2,"delta":{"type":"text_delta","text":null}}"#,
            r#"{"type":"content_block_delta","index":2,"delta":{"type":"text_delta","text":"答：好"}}"#,
            r#"{"type":"content_block_start","index":3,"content_block":{"type":"tool_use","id":"toolu_1","name":"read","input":{}}}"#,
            r#"{"type":"content_block_delta","index":3,"delta":{"type":"input_json_delta","partial_json":null}}"#,
            r#"{"type":"content_block_delta","index":3,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"a\"}"}}"#,
            r#"{"type":"message_delta","delta":null,"usage":null}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":7,"input_tokens":5,"cache_read_input_tokens":null}}"#,
            r#"{"type":"message_stop"}"#,
        ],
    );
    assert_eq!(r.reasoning, "想一想🤔");
    assert_eq!(r.text, "答：好");
    assert_eq!(calls(&r), [("toolu_1", "read", r#"{"path":"a"}"#)]);
    assert!(!seen.iter().any(|s| s.contains("不该出现")), "{seen:?}");
    assert_eq!(r.usage.output, 7);
}

/// Responses：`item`（开、完两种）、三种增量的 `delta`、`response`、`response.usage` 写成 `null`；`incomplete_details.reason`
/// 写成 `null` 的照旧程序算 `unknown`。
#[test]
fn responses_reads_null_fields_as_absent() {
    let (r, seen) = ok(
        crate::drivers::responses::stream,
        &[
            "null",
            r#"{"type":"response.output_item.added","output_index":0,"item":null}"#,
            r#"{"type":"response.output_item.added","output_index":1,"item":{"type":"reasoning","id":"rs_1"}}"#,
            r#"{"type":"response.reasoning_summary_text.delta","output_index":1,"summary_index":0,"delta":null}"#,
            r#"{"type":"response.reasoning_summary_text.delta","output_index":1,"summary_index":0,"delta":"想🤔"}"#,
            r#"{"type":"response.output_item.added","output_index":2,"item":{"type":"message","id":"msg_1"}}"#,
            r#"{"type":"response.output_text.delta","output_index":2,"delta":null}"#,
            r#"{"type":"response.output_text.delta","output_index":2,"delta":"你好，世界"}"#,
            r#"{"type":"response.output_item.done","output_index":2,"item":null}"#,
            r#"{"type":"response.output_item.added","output_index":3,"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"read"}}"#,
            r#"{"type":"response.function_call_arguments.delta","output_index":3,"delta":null}"#,
            r#"{"type":"response.function_call_arguments.delta","output_index":3,"delta":"{\"path\":\"文件\"}"}"#,
            r#"{"type":"response.completed","response":{"usage":null}}"#,
        ],
    );
    assert_eq!(r.reasoning, "想🤔");
    assert_eq!(r.text, "你好，世界");
    assert_eq!(calls(&r), [("call_1", "read", r#"{"path":"文件"}"#)]);
    assert_eq!(r.finish, "completed");
    assert_eq!(
        seen.last().map(String::as_str),
        Some(r#"args 0 {"path":"文件"}"#)
    );
    let (r, _) = ok(
        crate::drivers::responses::stream,
        &[r#"{"type":"response.completed","response":null}"#],
    );
    assert_eq!(r.finish, "completed");
    let (r, _) = ok(
        crate::drivers::responses::stream,
        &[r#"{"type":"response.incomplete","response":{"incomplete_details":{"reason":null}}}"#],
    );
    assert_eq!(r.finish, "error: incomplete: unknown");
}

/// 一个事件过了上限（16 MiB）的照旧程序的原话报，不是「读回答时出错」（清单戊 2）。
#[test]
fn an_event_over_the_limit_is_reported_in_the_old_wording() {
    let mut text = String::from("data: {\"choices\":[{\"delta\":{\"content\":\"");
    text.push_str(&"字".repeat((lm2_net::EVENT_LIMIT / 3) + 10));
    for stream in [
        crate::openai::stream as Decoder,
        crate::drivers::anthropic::stream,
        crate::drivers::responses::stream,
    ] {
        let (got, _) = read(stream, &text);
        let why = got.err().expect("超了上限").1;
        assert_eq!(why, "流里一条事件超过 16 MiB，不再往下读");
    }
}
