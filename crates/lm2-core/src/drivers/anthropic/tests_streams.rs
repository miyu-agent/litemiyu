//! Anthropic 的流：旧程序的样本流（`docs/designs/samples/drivers/anthropic/streams/`，拷在 `streams/` 里），结果照旧程序那一份
//! `.txt` 记的（字、调用、私有数据、用量、怎么结束的）。

use super::stream;
use super::testing::read;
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

fn usage(input: u64, output: u64, cache_read: u64, cache_write: u64) -> Usage {
    Usage {
        input,
        output,
        cache_read,
        cache_write,
    }
}

#[test]
fn the_end_to_end_stream_says_hello_with_its_usage() {
    let (r, seen) = ok(include_str!(
        "../../../../lm2/tests/pty/support/drivers/anthropic/streams/text.sse"
    ));
    assert_eq!(r.text, "你好！");
    assert_eq!(seen, ["text 你好", "text ！"]);
    // `input_tokens` 是没命中的：总的输入加上读、写缓存。
    assert_eq!(r.usage, usage(25 + 3000 + 1200, 12, 3000, 1200));
    assert_eq!(r.finish, "end_turn");
    assert!(r.kept.is_empty() && r.calls.is_empty() && r.reasoning.is_empty());
    let (same, _) = ok(include_str!("streams/text.sse"));
    assert_eq!((same.text, same.usage), (r.text, r.usage));
}

#[test]
fn thinking_with_its_signature_text_and_a_call_in_pieces() {
    let (r, seen) = ok(include_str!("streams/thinking-signature.sse"));
    assert_eq!(r.reasoning, "用户想看目录。");
    assert_eq!(r.text, "我先看一下目录。");
    assert_eq!(r.calls.len(), 1);
    assert_eq!(
        (
            r.calls[0].id.as_str(),
            r.calls[0].name.as_str(),
            r.calls[0].arguments.as_str()
        ),
        ("toolu_01ABC", "read", r#"{"path":"src"}"#)
    );
    assert_eq!(
        seen,
        [
            "reasoning 用户想看",
            "reasoning 目录。",
            "text 我先看一下目录。",
            "call 0 read",
            r#"args 0 {"path""#,
            r#"args 0 :"src"}"#,
        ]
    );
    assert_eq!(
        String::from_utf8(r.kept).expect("UTF-8"),
        r#"{"family":"anthropic","blocks":[{"reasoning":21,"signature":"EqQBCgIYAhIM1gbcDa9GJwZA2b3hGgxBdjrkzLoky3dl1pkiMOYds"},{"text":24},{"call":0}]}"#
    );
    assert_eq!(r.usage, usage(40, 89, 0, 0));
    assert_eq!(r.finish, "tool_use");
}

#[test]
fn thinking_without_words_and_redacted_thinking_are_kept() {
    let (r, _) = ok(include_str!("streams/thinking-omitted.sse"));
    assert_eq!((r.reasoning.as_str(), r.text.as_str()), ("", "42"));
    assert_eq!(
        String::from_utf8(r.kept).expect("UTF-8"),
        r#"{"family":"anthropic","blocks":[{"reasoning":0,"signature":"EqQBCgIYAhIMomitted"},{"text":2}]}"#
    );
    let (r, seen) = ok(include_str!("streams/redacted-thinking.sse"));
    assert_eq!(r.text, "好的。");
    assert_eq!(seen, ["text 好的", "text 。"]);
    assert_eq!(
        String::from_utf8(r.kept).expect("UTF-8"),
        r#"{"family":"anthropic","blocks":[{"redacted":"EmwKAhgBEgy3va3pzix/LafPsn4aDFIT2Xlxh0L5L8rLVyIwxtE3rAFBa8cr3qpP"},{"text":9}]}"#
    );
    assert_eq!(r.usage, usage(12, 20, 0, 0));
}

#[test]
fn arguments_of_two_calls_arrive_interleaved() {
    let (r, seen) = ok(include_str!("streams/tool-use-fragments.sse"));
    let calls: Vec<_> = r
        .calls
        .iter()
        .map(|c| (c.id.as_str(), c.name.as_str(), c.arguments.as_str()))
        .collect();
    assert_eq!(
        calls,
        [
            ("toolu_01A", "read", r#"{"path":"a.txt"}"#),
            ("toolu_01B", "shell", r#"{"command":"ls"}"#)
        ]
    );
    assert_eq!(
        seen,
        [
            "call 0 read",
            "call 1 shell",
            r#"args 0 {"path":"#,
            r#"args 1 {"command":"ls"}"#,
            r#"args 0 "a.txt"}"#,
        ]
    );
    // 没有思考：没有要留的。
    assert!(r.kept.is_empty());
    assert_eq!(r.usage, usage(30, 40, 0, 0));
}

#[test]
fn usage_in_the_delta_overrides_the_start() {
    let (r, _) = ok(include_str!("streams/usage-in-delta.sse"));
    assert_eq!(r.usage, usage(7 + 4096 + 100, 3, 4096, 100));
}

#[test]
fn pings_unknown_events_and_server_tools_are_ignored() {
    for sse in [
        include_str!("streams/ping-and-unknown.sse"),
        include_str!("streams/server-tool-ignored.sse"),
        include_str!("streams/stop-without-message-stop.sse"),
    ] {
        let (r, _) = ok(sse);
        assert!(!r.text.is_empty() && r.calls.is_empty(), "{}", r.text);
        assert_eq!(r.finish, "end_turn");
    }
    let (r, _) = ok(include_str!("streams/server-tool-ignored.sse"));
    assert_eq!(r.text, "查到了");
}

#[test]
fn the_output_limit_and_the_window_end_normally_a_refusal_does_not() {
    let (r, _) = ok(include_str!("streams/max-tokens.sse"));
    assert_eq!(
        (r.text.as_str(), r.finish.as_str()),
        ("很长的一段", "max_tokens")
    );
    assert_eq!(r.usage, usage(9, 8192, 0, 0));
    let (r, _) = ok(include_str!("streams/window-exceeded.sse"));
    assert_eq!(r.finish, "model_context_window_exceeded");
    let (r, _) = ok(include_str!("streams/refusal.sse"));
    assert_eq!(
        (r.text.as_str(), r.finish.as_str()),
        ("我", "error: stop_reason: refusal")
    );
}

#[test]
fn a_cut_stream_hands_back_what_it_got() {
    let (r, why, seen) = failed(include_str!("streams/cut-in-thinking.sse"));
    assert_eq!(r.reasoning, "想到一半");
    assert_eq!(seen, ["reasoning 想到一半"]);
    assert_eq!(why, "流断了：没等到 stop_reason，也没等到 message_stop");
    assert_eq!(r.usage, usage(3, 1, 0, 0));
    // 断在半段 JSON 上、流里有一段不是 JSON。
    let (r, why, _) = failed(include_str!("streams/cut-off.sse"));
    assert_eq!(r.text, "断在");
    // 断在半段 JSON 上（读不懂的那一段后面流就完了）：同发行版（旧程序 `decode.rs` 的 `Retryable`、「流断在半段 JSON 上」），
    // 阶段 3 照它改（原来写的是读不懂的那一句）。
    assert!(why.starts_with("流断在半段 JSON 上"), "{why}");
    let (_, why, _) = failed(include_str!("streams/bad-json.sse"));
    assert!(why.starts_with("流里有一段不是 JSON："), "{why}");
    // 连接断在一块中间：已经到的调用连同参数交回。
    let full = include_str!("streams/tool-use-fragments.sse");
    let cut = &full[..full.find("content_block_stop").expect("有")];
    let (r, _, _) = failed(cut);
    assert_eq!(r.calls.len(), 2);
    assert_eq!(r.calls[1].arguments, r#"{"command":"ls"}"#);
}

#[test]
fn an_overloaded_error_is_tried_again_and_a_bad_request_is_not() {
    let (r, why, _) = failed(include_str!("streams/stream-error.sse"));
    assert_eq!(why, "Overloaded");
    // 报错以后的不理。
    assert_eq!(r.text, "说到");
    let bad = "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"invalid_request_error\",\"message\":\"prompt is too long\"}}\n\n";
    let (r, _) = ok(bad);
    assert_eq!(r.finish, "error: prompt is too long");
}

#[test]
fn a_second_call_on_the_same_index_with_another_id_is_a_new_call() {
    let sse = [
        r#"{"type":"message_start","message":{"usage":{"input_tokens":1}}}"#,
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_A","name":"read","input":{}}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{}"}}"#,
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_A","name":"again","input":{}}}"#,
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_B","name":"shell","input":{}}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"command\":\"ls\"}"}}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"}}"#,
    ]
    .map(|d| format!("data: {d}\n\n"))
    .concat();
    let (r, _) = ok(&sse);
    let calls: Vec<_> = r
        .calls
        .iter()
        .map(|c| (c.id.as_str(), c.name.as_str(), c.arguments.as_str()))
        .collect();
    assert_eq!(
        calls,
        [
            ("toolu_A", "read", "{}"),
            ("toolu_B", "shell", r#"{"command":"ls"}"#)
        ]
    );
}

/// 一次回答里的工具调用有上限（2026-11-28 帮手八十八，LM-34，同 Chat 的 `openai::MOST_CALLS`）：再多的块当不认的，增量不理。
#[test]
fn tool_uses_past_the_limit_are_not_taken() {
    let most = crate::openai::MOST_CALLS;
    let mut sse =
        vec![r#"{"type":"message_start","message":{"usage":{"input_tokens":1}}}"#.to_owned()];
    for i in 0..most + 10 {
        sse.push(format!(
            r#"{{"type":"content_block_start","index":{i},"content_block":{{"type":"tool_use","id":"toolu_{i}","name":"read","input":{{}}}}}}"#
        ));
        sse.push(format!(
            r#"{{"type":"content_block_delta","index":{i},"delta":{{"type":"input_json_delta","partial_json":"{{\"path\":\"第{i}个🙂\"}}"}}}}"#
        ));
    }
    sse.push(r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"}}"#.to_owned());
    let sse: String = sse.iter().map(|d| format!("data: {d}\n\n")).collect();
    let (r, seen) = ok(&sse);
    assert_eq!(r.calls.len(), most);
    let last = &r.calls[most - 1];
    assert_eq!(last.id, format!("toolu_{}", most - 1));
    assert_eq!(
        last.arguments,
        format!(r#"{{"path":"第{}个🙂"}}"#, most - 1)
    );
    assert_eq!(seen.len(), 2 * most);
}
