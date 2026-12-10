//! Chat 的流里工具调用照 `index` 查找（2026-11-28 帮手八十八，LM-34）：`index` 不当位置用；同一个 `index` 来了 `id` 不一样的
//! 是新的一次；没有 `index` 的照 `id`、再照最近的那一次认；名字到了才算开始、照名字到的先后排；一直没有名字的不交；条数有上限。
//! 这几条照旧程序 `openai_chat/decode.rs` 的 `slot`。

use super::{MOST_CALLS, Piece, Reply, stream};

/// 几段 `tool_calls`（每段一个 JSON 数组的原文），后面接 `finish_reason` 和 `[DONE]`。
fn sse(pieces: &[&str]) -> String {
    let mut s: String = pieces
        .iter()
        .map(|p| format!("data: {{\"choices\":[{{\"delta\":{{\"tool_calls\":{p}}}}}]}}\n\n"))
        .collect();
    s.push_str(
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n",
    );
    s
}

fn read(sse: &str) -> (Reply, Vec<String>) {
    let mut seen = Vec::new();
    let reply = stream(&mut sse.as_bytes(), &mut |p| {
        seen.push(match p {
            Piece::Call { index, name } => format!("call {index} {name}"),
            Piece::CallArgs { index, text } => format!("args {index} {text}"),
            Piece::Text(t) => format!("text {t}"),
            Piece::Reasoning(t) => format!("reasoning {t}"),
        });
    })
    .map_err(|e| e.1)
    .expect("读得懂");
    (reply, seen)
}

fn calls(r: &Reply) -> Vec<(&str, &str, &str)> {
    r.calls
        .iter()
        .map(|c| (c.id.as_str(), c.name.as_str(), c.arguments.as_str()))
        .collect()
}

/// 一个 `index` 只读出一次调用（交回的、交给界面的都是第 0 次）。
fn one_call_at(index: u64) {
    let one = format!(
        r#"[{{"index":{index},"id":"a","type":"function","function":{{"name":"read","arguments":""}}}}]"#
    );
    let more =
        format!(r#"[{{"index":{index},"function":{{"arguments":"{{\"path\":\"笔记📝.md\"}}"}}}}]"#);
    let (r, seen) = read(&sse(&[&one, &more]));
    assert_eq!(
        calls(&r),
        [("a", "read", r#"{"path":"笔记📝.md"}"#)],
        "index {index}"
    );
    assert_eq!(seen, ["call 0 read", r#"args 0 {"path":"笔记📝.md"}"#]);
}

#[test]
fn the_largest_index_is_only_a_label_not_a_position() {
    one_call_at(u64::MAX);
}

#[test]
fn an_index_of_2_to_the_40_allocates_nothing_for_it() {
    one_call_at(1 << 40);
}

#[test]
fn an_index_of_a_million_is_one_call_not_a_million() {
    one_call_at(1_000_000);
}

#[test]
fn calls_on_the_same_index_with_other_ids_are_separate_calls() {
    let (r, seen) = read(&sse(&[
        r#"[{"index":0,"id":"call_a","function":{"name":"read","arguments":"{\"path\":\"甲.md\"}"}}]"#,
        r#"[{"index":0,"id":"call_b","function":{"name":"shell","arguments":""}}]"#,
        // 没写 `id` 的照同一个 `index` 最近的那一次认。
        r#"[{"index":0,"function":{"arguments":"{\"command\":\"echo 你好🙂\"}"}}]"#,
    ]));
    assert_eq!(
        calls(&r),
        [
            ("call_a", "read", r#"{"path":"甲.md"}"#),
            ("call_b", "shell", r#"{"command":"echo 你好🙂"}"#)
        ]
    );
    assert_eq!(
        seen,
        [
            "call 0 read",
            r#"args 0 {"path":"甲.md"}"#,
            "call 1 shell",
            r#"args 1 {"command":"echo 你好🙂"}"#
        ]
    );
}

#[test]
fn an_id_and_a_name_sent_again_in_every_piece_are_taken_once() {
    let (r, _) = read(&sse(&[
        r#"[{"index":0,"id":"call_1","function":{"name":"read","arguments":"{\"path\":"}}]"#,
        r#"[{"index":0,"id":"call_1","function":{"name":"read","arguments":"\"说明🌸.md\"}"}}]"#,
    ]));
    assert_eq!(calls(&r), [("call_1", "read", r#"{"path":"说明🌸.md"}"#)]);
}

#[test]
fn without_an_index_a_piece_goes_by_id_then_to_the_latest_call() {
    let (r, _) = read(&sse(&[
        r#"[{"id":"x","function":{"name":"read","arguments":""}}]"#,
        r#"[{"id":"y","function":{"name":"shell","arguments":""}}]"#,
        r#"[{"id":"x","function":{"arguments":"{\"path\":\"中文.md\"}"}}]"#,
        r#"[{"function":{"arguments":"{\"command\":\"ls 🍵\"}"}}]"#,
    ]));
    assert_eq!(
        calls(&r),
        [
            ("x", "read", r#"{"path":"中文.md"}"#),
            ("y", "shell", r#"{"command":"ls 🍵"}"#)
        ]
    );
}

#[test]
fn out_of_order_and_gapped_indexes_keep_the_order_names_came_in() {
    let (r, seen) = read(&sse(&[
        // 兼容层照内容块的编号写成 2、1：没有空档的空调用，先到名字的排在前面。
        r#"[{"index":2,"id":"b","function":{"name":"shell","arguments":"{\"command\":"}}]"#,
        r#"[{"index":1,"id":"a","function":{"name":"read","arguments":""}}]"#,
        r#"[{"index":1,"function":{"arguments":"{\"path\":\"日记😀.md\"}"}}]"#,
        r#"[{"index":2,"function":{"arguments":"\"pwd\"}"}}]"#,
    ]));
    assert_eq!(
        calls(&r),
        [
            ("b", "shell", r#"{"command":"pwd"}"#),
            ("a", "read", r#"{"path":"日记😀.md"}"#)
        ]
    );
    assert_eq!(
        seen,
        [
            r#"call 0 shell"#,
            r#"args 0 {"command":"#,
            "call 1 read",
            r#"args 1 {"path":"日记😀.md"}"#,
            r#"args 0 "pwd"}"#
        ]
    );
}

#[test]
fn arguments_before_the_name_wait_and_a_call_that_never_gets_a_name_is_dropped() {
    let (r, seen) = read(&sse(&[
        r#"[{"index":0,"id":"a","function":{"arguments":"{\"path\":"}}]"#,
        r#"[{"index":5,"id":"z","function":{"arguments":"{\"没有名字\":\"🙈\"}"}}]"#,
        r#"[{"index":0,"function":{"name":"read","arguments":"\"早到的字.md\"}"}}]"#,
    ]));
    assert_eq!(calls(&r), [("a", "read", r#"{"path":"早到的字.md"}"#)]);
    assert_eq!(seen, ["call 0 read", r#"args 0 {"path":"早到的字.md"}"#]);
}

#[test]
fn calls_past_the_limit_are_not_taken() {
    let mut pieces: Vec<String> = (0..MOST_CALLS + 44)
        .map(|i| {
            format!(
                r#"[{{"index":{i},"id":"c{i}","function":{{"name":"read","arguments":"{{}}"}}}}]"#
            )
        })
        .collect();
    // 没有 `index`、没有 `id` 的一片：属于最近那一次没认的调用，一样不认，不接到第 256 次上。
    pieces.push(r#"[{"function":{"arguments":"多出来的字🙃"}}]"#.into());
    let refs: Vec<&str> = pieces.iter().map(String::as_str).collect();
    let (r, seen) = read(&sse(&refs));
    assert_eq!(r.calls.len(), MOST_CALLS);
    assert!(r.calls.iter().all(|c| c.arguments == "{}"));
    assert_eq!(r.calls[MOST_CALLS - 1].id, format!("c{}", MOST_CALLS - 1));
    assert_eq!(seen.len(), 2 * MOST_CALLS);
}

/// 每一段思考都带着一个空的 `content`（2026-12-03 项目主人用的中转站这样回，原样抄的形状）：空的不算正文，不交给界面。
/// 交了的话界面当成「开始说正文了」，每一段思考各成一条「Thought for 1s」（一句「你好」画出十来条）。
#[test]
fn an_empty_content_beside_reasoning_is_not_text() {
    let sse = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"\",\"role\":\"assistant\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"\",\"reasoning_content\":\"用户说\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"\",\"reasoning_content\":\"你好😀\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"你好\",\"role\":\"assistant\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"！😊\",\"role\":\"assistant\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"\",\"role\":\"assistant\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let (reply, seen) = read(sse);
    assert_eq!(
        seen,
        [
            "reasoning 用户说",
            "reasoning 你好😀",
            "text 你好",
            "text ！😊"
        ],
        "空的 content 一段都不交"
    );
    assert_eq!(reply.text, "你好！😊");
    assert_eq!(reply.reasoning, "用户说你好😀");
}
