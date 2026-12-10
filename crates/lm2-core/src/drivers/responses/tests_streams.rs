//! Responses 的流：旧程序的样本流（`docs/designs/samples/drivers/openai-responses/streams/`，拷在 `streams/` 里），结果照旧程序
//! 那一份 `.txt` 记的。

use super::stream;
use crate::drivers::anthropic::testing::read;
use crate::openai::Reply;
use crate::record::Usage;

fn ok(sse: &str) -> (Reply, Vec<String>) {
    let (got, seen) = read(stream, sse);
    match got {
        Ok(r) => (r, seen),
        Err(e) => panic!("该读得完：{}", e.1),
    }
}

fn failed(sse: &str) -> (Reply, String, Vec<String>) {
    let (got, seen) = read(stream, sse);
    match got {
        Ok(r) => panic!("该出错，读完了：{}", r.finish),
        Err(e) => {
            let (reply, why) = *e;
            (reply, why, seen)
        }
    }
}

fn usage(input: u64, output: u64, cache_read: u64) -> Usage {
    Usage {
        input,
        output,
        cache_read,
        cache_write: 0,
    }
}

fn calls(r: &Reply) -> Vec<(&str, &str, &str)> {
    r.calls
        .iter()
        .map(|c| (c.id.as_str(), c.name.as_str(), c.arguments.as_str()))
        .collect()
}

#[test]
fn the_end_to_end_stream_says_hello_with_its_usage() {
    let (r, seen) = ok(include_str!(
        "../../../../lm2/tests/pty/support/drivers/openai-responses/streams/text.sse"
    ));
    assert_eq!(r.text, "你好！");
    assert_eq!(seen, ["text 你好", "text ！"]);
    // `input_tokens` 含命中的。
    assert_eq!(r.usage, usage(2000, 3, 1920));
    assert_eq!(r.finish, "completed");
    assert!(r.kept.is_empty() && r.calls.is_empty());
    let (same, _) = ok(include_str!("streams/text.sse"));
    assert_eq!((same.text, same.usage), (r.text, r.usage));
}

#[test]
fn a_summary_in_parts_then_a_call_with_its_whole_arguments() {
    let (r, seen) = ok(include_str!("streams/reasoning-summary.sse"));
    assert_eq!(r.reasoning, "**看目录**\n\n用户想看目录。\n\n**先读 src**");
    assert_eq!(
        seen,
        [
            "reasoning **看目录**\n\n用户想看",
            "reasoning 目录。",
            "reasoning \n\n",
            "reasoning **先读 src**",
            "call 0 read",
            r#"args 0 {"path":"src"}"#,
        ]
    );
    assert_eq!(calls(&r), [("call_abc", "read", r#"{"path":"src"}"#)]);
    assert_eq!(
        String::from_utf8(r.kept).expect("UTF-8"),
        r#"{"family":"openai-responses","items":[{"reasoning":52,"id":"rs_1","encrypted_content":"gAAAAABencrypted1"},{"call":0}]}"#
    );
    assert_eq!(r.usage, usage(500, 120, 0));
}

#[test]
fn encrypted_thinking_without_words_is_kept() {
    let (r, seen) = ok(include_str!("streams/reasoning-encrypted-only.sse"));
    assert_eq!((r.reasoning.as_str(), r.text.as_str()), ("", "42"));
    assert_eq!(seen, ["text 42"]);
    assert_eq!(
        String::from_utf8(r.kept).expect("UTF-8"),
        r#"{"family":"openai-responses","items":[{"reasoning":0,"id":"rs_2","encrypted_content":"gAAAAABencrypted2"},{"text":2}]}"#
    );
}

#[test]
fn items_that_only_come_whole_are_filled_in() {
    let (r, seen) = ok(include_str!("streams/done-only.sse"));
    assert_eq!(r.reasoning, "一段\n\n两段");
    assert_eq!(r.text, "整段给的");
    assert_eq!(calls(&r), [("call_c", "read", r#"{"path":"b"}"#)]);
    assert_eq!(
        seen,
        [
            "reasoning 一段\n\n两段",
            "text 整段给的",
            "call 0 read",
            r#"args 0 {"path":"b"}"#,
        ]
    );
    // 思考没有加密内容：没有要留的。
    assert!(r.kept.is_empty());
    assert_eq!(r.usage, usage(10, 5, 0));
}

#[test]
fn arguments_come_from_the_whole_not_the_pieces() {
    // 流过来的增量丢了开头的 `{"`：照整段的。
    let (r, seen) = ok(include_str!("streams/arguments-dropped.sse"));
    assert_eq!(calls(&r), [("call_9", "read", r#"{"path":"a.txt"}"#)]);
    assert_eq!(seen, ["call 0 read", r#"args 0 {"path":"a.txt"}"#]);
    let (r, seen) = ok(include_str!("streams/function-calls.sse"));
    assert_eq!(
        calls(&r),
        [
            ("call_a", "read", r#"{"path":"a.txt"}"#),
            ("call_b", "shell", r#"{"command":"ls"}"#)
        ]
    );
    assert_eq!(seen[..2], ["call 0 read", "call 1 shell"]);
    assert_eq!(r.usage, usage(30, 40, 0));
}

#[test]
fn refusals_unknown_items_and_the_output_limit() {
    let (r, _) = ok(include_str!("streams/refusal.sse"));
    assert_eq!(r.text, "I can’t help with that.");
    // 不认的项、没开的项、不认的事件不理；说完以后的不理。
    let (r, _) = ok(include_str!("streams/unknown-item.sse"));
    assert_eq!(r.text, "查到了");
    assert_eq!(r.usage, usage(10, 3, 0));
    let (r, _) = ok(include_str!("streams/incomplete-max-tokens.sse"));
    assert_eq!(
        (r.text.as_str(), r.finish.as_str()),
        ("很长的一段", "max_output_tokens")
    );
    assert_eq!(r.usage, usage(10, 4096, 0));
    let (r, _) = ok(include_str!("streams/incomplete-content-filter.sse"));
    assert_eq!(
        (r.text.as_str(), r.finish.as_str()),
        ("我", "error: incomplete: content_filter")
    );
}

#[test]
fn a_cut_stream_hands_back_what_it_got() {
    let (r, why, _) = failed(include_str!("streams/no-completed.sse"));
    assert_eq!(
        (r.text.as_str(), why.as_str()),
        ("好", "流断了：没等到 response.completed")
    );
    let (r, why, _) = failed(include_str!("streams/cut-off.sse"));
    assert_eq!(r.text, "断在");
    // 断在半段 JSON 上（读不懂的那一段后面流就完了）：同发行版（旧程序 `decode.rs` 的 `Retryable`、「流断在半段 JSON 上」），
    // 阶段 3 照它改（原来写的是读不懂的那一句）。
    assert!(why.starts_with("流断在半段 JSON 上"), "{why}");
    let (_, why, _) = failed(include_str!("streams/bad-json.sse"));
    assert!(why.starts_with("流里有一段不是 JSON："), "{why}");
    // 断在调用中间：调用交回，参数还没交（照旧程序，收全了才交）。
    let full = include_str!("streams/arguments-dropped.sse");
    let cut = &full[..full
        .find("response.function_call_arguments.done")
        .expect("有")];
    let (r, _, seen) = failed(cut);
    assert_eq!(calls(&r), [("call_9", "read", "")]);
    assert_eq!(seen, ["call 0 read"]);
}

#[test]
fn errors_in_the_stream_are_classified_like_the_old_program() {
    let (r, why, _) = failed(include_str!("streams/failed.sse"));
    assert_eq!(why, "The server had an error processing your request.");
    assert_eq!(r.text, "说到");
    let (_, why, _) = failed(include_str!("streams/error-event.sse"));
    assert_eq!(why, "Rate limit reached. Please try again in 1.5s");
    let quota = "data: {\"type\":\"error\",\"code\":\"insufficient_quota\",\"message\":\"You exceeded your current quota\"}\n\n";
    let (r, _) = ok(quota);
    assert_eq!(r.finish, "error: You exceeded your current quota");
}

#[test]
fn a_second_item_on_the_same_index_with_another_id_is_a_new_item() {
    let sse = [
        r#"{"type":"response.output_item.added","output_index":0,"item":{"id":"fc_1","type":"function_call","call_id":"call_1","name":"read"}}"#,
        r#"{"type":"response.output_item.added","output_index":0,"item":{"id":"fc_2","type":"function_call","call_id":"call_2","name":"shell"}}"#,
        r#"{"type":"response.function_call_arguments.delta","output_index":0,"delta":"{\"command\":\"ls\"}"}"#,
        r#"{"type":"response.completed","response":{"usage":{"input_tokens":1,"output_tokens":1}}}"#,
    ]
    .map(|d| format!("data: {d}\n\n"))
    .concat();
    let (r, seen) = ok(&sse);
    assert_eq!(
        calls(&r),
        [
            ("call_1", "read", ""),
            ("call_2", "shell", r#"{"command":"ls"}"#)
        ]
    );
    assert_eq!(
        seen,
        ["call 0 read", "call 1 shell", r#"args 1 {"command":"ls"}"#]
    );
}

/// 一次回答里的工具调用有上限（2026-11-28 帮手八十八，LM-34，同 Chat 的 `openai::MOST_CALLS`）：再多的项当不认的。
#[test]
fn function_calls_past_the_limit_are_not_taken() {
    let most = crate::openai::MOST_CALLS;
    let mut sse = Vec::new();
    for i in 0..most + 10 {
        sse.push(format!(
            r#"{{"type":"response.output_item.added","output_index":{i},"item":{{"id":"fc_{i}","type":"function_call","call_id":"call_{i}","name":"read"}}}}"#
        ));
        sse.push(format!(
            r#"{{"type":"response.function_call_arguments.delta","output_index":{i},"delta":"{{\"path\":\"第{i}个🙂\"}}"}}"#
        ));
    }
    sse.push(r#"{"type":"response.completed","response":{"usage":{"input_tokens":1,"output_tokens":1}}}"#.to_owned());
    let sse: String = sse.iter().map(|d| format!("data: {d}\n\n")).collect();
    let (r, seen) = ok(&sse);
    assert_eq!(r.calls.len(), most);
    let last = calls(&r)[most - 1];
    assert_eq!(last.0, format!("call_{}", most - 1));
    assert_eq!(last.2, format!(r#"{{"path":"第{}个🙂"}}"#, most - 1));
    assert_eq!(seen.len(), 2 * most);
}
