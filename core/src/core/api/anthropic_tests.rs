use super::*;
use crate::core::api::responses::tests::{call, heard_by, Got};
use crate::core::api::Api;

fn heard(lines: &[&str]) -> Got {
    heard_by(Api::Anthropic, lines)
}

const START: &str = r#"{"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","content":[],"stop_reason":null,"usage":{"input_tokens":40,"cache_creation_input_tokens":60,"cache_read_input_tokens":400,"output_tokens":1}}}"#;
const STOP: &str = r#"{"type":"message_stop"}"#;

fn over(reason: &str) -> String {
    format!(r#"{{"type":"message_delta","delta":{{"stop_reason":"{reason}","stop_sequence":null}},"usage":{{"output_tokens":89}}}}"#)
}

/// 平常的一条：想、说、调用。空的思考夹在有字的中间；签名原样记下。
#[test]
fn a_reply_with_a_thought_a_word_and_a_call() {
    let got = heard(&[
        START,
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}"#,
        r#"{"type":"ping"}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":""}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"用户想看"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"","estimated_tokens":120}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"\n目录😀"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"EqQB+/=\/😀"}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
        r#"{"type":"content_block_start","index":1,"content_block":{"type":"text","text":"我"}}"#,
        r#"{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"先看\n"}}"#,
        r#"{"type":"content_block_stop","index":1}"#,
        r#"{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_1","name":"shell","input":{}}}"#,
        r#"{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":""}}"#,
        r#"{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"command\""}}"#,
        r#"{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":":\"ls 目录😀\"}"}}"#,
        r#"{"type":"content_block_stop","index":2}"#,
        &over("tool_use"),
        STOP,
    ]);
    assert_eq!(got, Got {
        said: "我先看\n".into(),
        thought: "用户想看\n目录😀".into(),
        calls: vec![call("toolu_1", "shell", r#"{\"command\":\"ls 目录😀\"}"#, r#"{"command":"ls 目录😀"}"#)],
        kept: r#"{"signature":"EqQB+/=\/😀","reasoning":23,"raw":24},{"text":10},{"call":0}"#.into(),
        from: MARKED,
        end: (true, true, false),
        usage: Some([500, 89, 400, 60]),
        ..Got::default()
    });
    assert_eq!((got.said.len(), got.thought.len()), (10, 23));
}

/// 想完了才给字的：思考块一开头就说一声，字还没有。
#[test]
fn a_thought_is_announced_before_its_first_word() {
    for (kind, want) in [("thinking", 1), ("redacted_thinking", 1), ("text", 0), ("server_tool_use", 0)] {
        let (mut reply, mut sse, mut n) = (Reply::default(), Sse::new(Api::Anthropic, 1), 0);
        let start = format!("data: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"{kind}\"}}}}\n\n");
        sse.feed(&mut reply, start.as_bytes(), &mut String::new(), &mut |_, p| n += matches!(p, Piece::Thought { raw: "", text: "" }) as u8);
        assert_eq!(n, want, "{kind}");
    }
}

/// 键照字母排的（`type` 在最后）；两块思考中间不插东西；没有字、只有签名的；被遮住的，里面也会来空的思考；同一块的第二个签名不要。
#[test]
fn thoughts_without_words_keep_their_signatures() {
    let got = heard(&[
        r#"{"content_block":{"data":"密\/+=","type":"redacted_thinking"},"index":0,"type":"content_block_start"}"#,
        r#"{"delta":{"thinking":"","type":"thinking_delta"},"index":0,"type":"content_block_delta"}"#,
        r#"{"index":0,"type":"content_block_stop"}"#,
        r#"{"content_block":{"signature":"","thinking":"","type":"thinking"},"index":1,"type":"content_block_start"}"#,
        r#"{"delta":{"signature":"s1","type":"signature_delta"},"index":1,"type":"content_block_delta"}"#,
        r#"{"delta":{"signature":"再来","type":"signature_delta"},"index":1,"type":"content_block_delta"}"#,
        r#"{"content_block":{"thinking":"甲","type":"thinking"},"index":2,"type":"content_block_start"}"#,
        r#"{"delta":{"signature":"s2","type":"signature_delta"},"index":2,"type":"content_block_delta"}"#,
        r#"{"content_block":{"thinking":"乙😀","type":"thinking"},"index":3,"type":"content_block_start"}"#,
        r#"{"delta":{"signature":"s3","type":"signature_delta"},"index":3,"type":"content_block_delta"}"#,
        r#"{"content_block":{"text":"42","type":"text"},"index":4,"type":"content_block_start"}"#,
        r#"{"delta":{"stop_reason":"end_turn"},"type":"message_delta","usage":{"output_tokens":3}}"#,
    ]);
    assert_eq!((got.thought.as_str(), got.said.as_str(), got.from), ("甲乙😀", "42", MARKED));
    assert_eq!(got.kept, r#"{"redacted":"密\/+="},{"signature":"s1","reasoning":0,"raw":0},{"signature":"s2","reasoning":3,"raw":3},{"signature":"s3","reasoning":7,"raw":7},{"text":2}"#);
    // 没有 `message_stop` 就关了的也算说完；从来没有报过输入的，用量不算数。
    assert_eq!((got.end, got.usage), ((true, false, false), None));
}

/// 思考排在字、调用后面的：照收到的先后记。没有签名的不记；全是空白的一块字不留，记成 0。
#[test]
fn the_order_of_the_blocks_is_kept() {
    let think = |i: u8, sign: bool| {
        let start = format!(r#"{{"type":"content_block_start","index":{i},"content_block":{{"type":"thinking","thinking":"想","signature":""}}}}"#);
        [start, format!(r#"{{"type":"content_block_delta","index":{i},"delta":{{"type":"signature_delta","signature":"{}"}}}}"#, if sign { "签" } else { "" })]
    };
    let ([a, b], [c, d], [e, f]) = (think(0, true), think(2, true), think(4, false));
    let text = r#"{"type":"content_block_start","index":1,"content_block":{"type":"text","text":"\n\n"}}"#;
    let tool = r#"{"type":"content_block_start","index":3,"content_block":{"type":"tool_use","id":"t","name":"view","input":{}}}"#;
    let got = heard(&[&a, &b, text, &c, &d, tool, &e, &f, &over("tool_use")]);
    assert_eq!(got.kept, r#"{"signature":"签","reasoning":3,"raw":3},{"text":0},{"signature":"签","reasoning":3,"raw":3},{"call":0}"#);
    assert_eq!((got.said.as_str(), got.thought.as_str()), ("", "想想想"));
}

/// 回答开始以后才想的，日志里思考那一格已经收口了：字写在 `kept` 的这一项里。几块字各记各的；没有等到签名就换了一块的，那一项先收住。
#[test]
fn thoughts_after_the_first_word_are_kept_whole() {
    let block = |i: u8, body: &str| format!(r#"{{"type":"content_block_start","index":{i},"content_block":{{{body}}}}}"#);
    let delta = |i: u8, body: &str| format!(r#"{{"type":"content_block_delta","index":{i},"delta":{{{body}}}}}"#);
    let stop = |i: u8| format!(r#"{{"type":"content_block_stop","index":{i}}}"#);
    let think = |i: u8, words: &[&str], sign: &str| {
        let mut all = vec![block(i, r#""type":"thinking","thinking":"","signature":"""#)];
        all.extend(words.iter().map(|w| delta(i, &format!(r#""type":"thinking_delta","thinking":"{w}""#))));
        all.extend((!sign.is_empty()).then(|| delta(i, &format!(r#""type":"signature_delta","signature":"{sign}""#))));
        all.push(stop(i));
        all
    };
    let text = |i: u8, s: &str| vec![block(i, r#""type":"text","text":"""#), delta(i, &format!(r#""type":"text_delta","text":"{s}""#)), stop(i)];
    let tool = |i: u8| vec![block(i, r#""type":"tool_use","id":"t","name":"view","input":{}"#), stop(i)];
    let hear = |all: &[Vec<String>], end: &str| heard(&all.concat().iter().map(String::as_str).chain([&*over(end)]).collect::<Vec<_>>());
    let got = hear(&[think(0, &["先想"], "甲"), text(1, r"看一眼\n"), text(2, " \\n"), text(3, "好"), think(4, &["", r"再\t", "想😀"], "乙"), tool(5), think(6, &[], "丙"), tool(7)], "tool_use");
    assert_eq!((got.said.as_str(), got.thought.as_str()), ("看一眼\n好", "先想再\t想😀"));
    assert_eq!(
        got.kept,
        r#"{"signature":"甲","reasoning":6,"raw":6},{"text":10},{"text":0},{"text":3},{"thinking":"再\t想😀","signature":"乙","reasoning":0,"raw":0},{"call":0},{"signature":"丙","reasoning":0,"raw":0},{"call":1}"#
    );
    // 没有签名就完了的：后面来调用、来字、来被遮住的一块，都另起一项。
    let dark = vec![block(3, r#""type":"redacted_thinking","data":"密""#), stop(3)];
    for (next, item) in [(tool(3), r#"{"call":0}"#), (text(3, "尾"), r#"{"text":3}"#), (dark, r#"{"redacted":"密"}"#)] {
        let got = hear(&[think(0, &["想"], "甲"), text(1, "字"), think(2, &["半截"], ""), next], "end_turn");
        assert_eq!(got.kept, format!(r#"{{"signature":"甲","reasoning":3,"raw":3}},{{"text":3}},{{"thinking":"半截"}},{item}"#));
    }
    // 断在这样一项的中间：收得住（`heard` 里看）。表情拆在两个事件里的也接成一个。
    let mut cut = [think(0, &["想"], "甲"), text(1, "字"), think(2, &["半截", r"\ud83d", r"\ude00"], "")].concat();
    cut.pop();
    let got = heard(&cut.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(got.kept, r#"{"signature":"甲","reasoning":3,"raw":3},{"text":3},{"thinking":"半截😀"#);
}

/// 一个表情拆在两个事件里：接成一个。后一半没有来的照落单的记，`kept` 里的长度也照它算，不然下一次对不上。
#[test]
fn half_an_emoji_is_counted_before_the_next_block() {
    let think = |s: &str| format!(r#"{{"type":"content_block_delta","index":0,"delta":{{"type":"thinking_delta","thinking":"{s}"}}}}"#);
    let text = |s: &str| format!(r#"{{"type":"content_block_delta","index":1,"delta":{{"type":"text_delta","text":"{s}"}}}}"#);
    let sign = r#"{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"签"}}"#;
    let tool = r#"{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"t","name":"view","input":{}}}"#;
    for (end, thought, said, n) in [("", "想\u{FFFD}", "字\u{FFFD}", [6, 6]), (r"\ude00", "想😀", "字😀", [7, 7])] {
        let got = heard(&[&think(r"想\ud83d"), &think(end), sign, &text(r"字\ud83d"), &text(end), tool, &over("tool_use")]);
        assert_eq!((got.thought.as_str(), got.said.as_str()), (thought, said));
        assert_eq!(got.kept, format!(r#"{{"signature":"签","reasoning":{},"raw":{}}},{{"text":{}}},{{"call":0}}"#, n[0], n[0], n[1]));
    }
}

/// 几个调用：参数交错着来；编号一样、下标不同的各是各的；同一个下标换了编号的是新的一个；一次给齐的、没有收尾的都收。
#[test]
fn calls_are_told_apart() {
    let start = |i: u8, id: &str| format!(r#"{{"type":"content_block_start","index":{i},"content_block":{{"type":"tool_use","id":"{id}","name":"view","input":{{}}}}}}"#);
    let more = |i: u8, args: &str| format!(r#"{{"type":"content_block_delta","index":{i},"delta":{{"type":"input_json_delta","partial_json":"{args}"}}}}"#);
    let got = heard(&[
        START, &start(0, "a"), &start(1, "b"), &more(0, r#"{\"path\":"#), &more(1, r#"{\"path\":\"乙\"}"#), &more(0, r#"\"甲😀\"}"#),
        &start(2, "c"), &start(2, "d"), &more(2, r#"{}"#), &over("end_turn"), STOP,
    ]);
    let is = |id: &str, args: &str| call(id, "view", args, &args.replace('\\', ""));
    assert_eq!(got.calls, [is("a", r#"{\"path\":\"甲😀\"}"#), is("b", r#"{\"path\":\"乙\"}"#), is("c", ""), is("d", "{}")]);
    assert_eq!((got.kept.as_str(), got.from), (r#"{"call":0},{"call":1},{"call":2},{"call":3}"#, 0));
}

/// 不认识的事件、它自己跑的工具都不管。
#[test]
fn unknown_events_and_blocks_are_skipped() {
    let got = heard(&[
        "null", START, r#"{"type":"something_new","whatever":1,"error":null}"#,
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"server_tool_use","id":"srv","name":"web_search","input":{}}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"query\":\"x\"}"}}"#,
        r#"{"type":"content_block_start","index":1,"content_block":{"type":"web_search_tool_result","tool_use_id":"srv","content":[{"type":"text","text":"不是它说的"}]}}"#,
        r#"{"type":"content_block_start","index":2,"content_block":{"type":"text","text":""}}"#,
        r#"{"type":"content_block_delta","index":2,"delta":{"type":"citations_delta","citation":{"cited_text":"不算","text":"不算"}}}"#,
        r#"{"type":"content_block_delta","index":2,"delta":{"type":"text_delta","text":"查到了😀"}}"#,
        &over("没见过的说法"), STOP,
    ]);
    assert_eq!((got.said.as_str(), got.thought.as_str(), got.calls.len(), got.end), ("查到了😀", "", 0, (true, true, false)));
}

/// 用量：每一样用最后一次报的，三样加起来是输入。
#[test]
fn every_count_is_the_last_one_reported() {
    let start = r#"{"type":"message_start","message":{"usage":{"input_tokens":5,"cache_creation_input_tokens":100,"cache_read_input_tokens":0,"output_tokens":1}}}"#;
    let end = r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"input_tokens":7,"cache_read_input_tokens":4096,"output_tokens":3}}"#;
    assert_eq!(heard(&[start, end, STOP]).usage, Some([7 + 4096 + 100, 3, 4096, 100]));
    // 只在末尾报的。
    assert_eq!(heard(&[r#"{"type":"message_start","message":{}}"#, end]).usage, Some([7 + 4096, 3, 4096, 0]));
}

/// 为什么停：写满了、拒答、窗口满了；流里报的错。
#[test]
fn why_it_stopped() {
    let said = r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"很长的一段"}}"#;
    let got = heard(&[START, said, &over("max_tokens"), STOP]);
    assert_eq!((got.end, got.why.2), ((true, true, true), ""));
    let got = heard(&[START, said, &over("refusal"), STOP]);
    assert_eq!((got.why.2, got.why.3), (POLICY, 400));
    // 拒答的说明很长的留开头一截，停在哪个字、哪个转义的中间都行。
    for (lead, unit, seen) in ["", "a", "aa", "aaa"].iter().flat_map(|a| [(*a, "拒答的原因", "拒答的原因"), (*a, "😀", "😀"), (*a, r"\u62d2", "拒"), (*a, r"\ud83d\ude00", "😀")]) {
        let got = heard(&[START, &format!(r#"{{"type":"message_delta","delta":{{"stop_reason":"refusal","stop_details":{{"type":"refusal","explanation":"{lead}{}"}}}}}}"#, unit.repeat(2000)), STOP]);
        assert!(got.why.1.len() > 600 && got.why.2 == POLICY && format!("{lead}{}", seen.repeat(2000)).starts_with(&got.why.1), "{lead}{unit}：{}", got.why.1);
    }
    let got = heard(&[START, said, &over("model_context_window_exceeded"), STOP]);
    assert_eq!((got.why.2, got.why.3), ("stop_reason: model_context_window_exceeded", 400));
    assert!(crate::core::fault::sort(got.why.3, got.why.2.as_bytes(), false).1);

    let error = |kind: &str, message: &str| format!(r#"{{"type":"error","error":{{"type":"{kind}","message":"{message}"}},"request_id":"req_1"}}"#);
    let got = heard(&[START, said, &error("overloaded_error", "Overloaded"), said]);
    assert_eq!((got.said.as_str(), got.why.0.as_str(), got.code, got.end), ("很长的一段", "Overloaded", 0, (false, true, false)));
    // 说请求不对的，再发也一样。
    let got = heard(&[START, &error("invalid_request_error", "不行😀")]);
    assert_eq!((got.why.0.as_str(), got.code), ("不行😀", 400));

    // 断在思考里、断在半段 JSON：没有签名的不记。
    let got = heard(&[START, r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"想到一","signature":""}}"#]);
    assert_eq!((got.kept.as_str(), got.from, got.end), ("", 0, (false, false, false)));
    let got = heard(&[START, said, r#"{"type":"content_block_delta",oops}"#, said]);
    assert_eq!((got.said.as_str(), got.why.0.as_str()), ("很长的一段", "part of the reply was not valid JSON"));
}

/// 结尾：强度怎么写。最大输出一定有。
#[test]
fn the_tail_says_how_hard_to_think() {
    let to = |model: &str, effort: &str| {
        let mut v = Vec::new();
        tail(model, effort, 32000, &mut v);
        String::from_utf8(v).unwrap()
    };
    let of = |effort: &str| to("claude-opus-5-5", effort);
    assert_eq!(of(""), r#","max_tokens":32000"#);
    assert_eq!(of("high"), r#","thinking":{"type":"adaptive","display":"summarized"},"output_config":{"effort":"high"},"max_tokens":32000"#);
    for off in ["off", "none"] {
        assert_eq!(of(off), r#","thinking":{"type":"disabled"},"max_tokens":32000"#);
    }
    // 4.5 不认 `adaptive`，别的几代都要写：不写的话 4.6 到 4.8 不思考，5 以后的看不到摘要。
    for old in ["claude-opus-4-5", "claude-opus-4-5-20251101", "anthropic/claude-opus-4.5"] {
        assert_eq!(to(old, "medium"), r#","output_config":{"effort":"medium"},"max_tokens":32000"#, "{old}");
    }
    for new in ["claude-opus-4-6", "anthropic/claude-opus-4.8", "claude-sonnet-5", "claude-haiku-5-5", "qwen4-max"] {
        assert_eq!(to(new, "high"), of("high"), "{new}");
    }
}
