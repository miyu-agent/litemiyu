use super::*;
use crate::core::api::Api;
use crate::testkit::legal;

/// 一次回答里收到的：几种片段各自接起来，和怎么收的尾。
#[derive(Debug, Default, PartialEq, Clone)]
pub struct Got {
    pub said: String,
    pub thought: String,
    /// 编号、名字、参数的原文；报给界面的那几截接起来。
    pub calls: Vec<(String, String, String, String)>,
    pub kept: String,
    pub from: u8,
    pub summary: bool,
    pub end: (bool, bool, bool),
    pub why: (String, String, &'static str, u16),
    pub usage: Option<[u64; 4]>,
    pub code: u16,
}

fn hear(api: Api, lines: &[&str], size: usize) -> Got {
    let (mut reply, mut sse, mut got) = (Reply::default(), Sse::new(api, 1), Got::default());
    let all: String = lines.iter().map(|l| format!("event: x\ndata: {l}\n\n")).collect();
    for b in all.as_bytes().chunks(size) {
        sse.feed(&mut reply, b, &mut String::new(), &mut |r, p| match p {
            Piece::Text { raw, text } => {
                assert!(legal(&format!("\"{raw}\"")), "{raw}");
                got.said += text;
            }
            Piece::Thought { raw, text } => {
                assert!(legal(&format!("\"{raw}\"")), "{raw}");
                got.thought += text;
            }
            Piece::Kept(raw) => got.kept += raw,
            Piece::Summary => assert!(got.thought.is_empty() && !core::mem::replace(&mut got.summary, true)),
            Piece::Call { index, delta, .. } => {
                got.calls.resize(r.calls.len(), Default::default());
                got.calls[index].3 += delta;
            }
        });
    }
    got.calls.resize(reply.calls.len(), Default::default());
    for (c, to) in reply.calls.iter().zip(&mut got.calls) {
        (to.0, to.1, to.2) = (c.given.clone(), c.name.clone(), String::from_utf8(c.args.clone()).unwrap());
    }
    assert_eq!(got.summary, reply.summary);
    got.code = reply.code;
    (got.from, got.end) = (reply.from, (reply.finished, reply.done, reply.full));
    got.usage = reply.usage_known.then_some([reply.input, reply.output, reply.cache_read, reply.cache_write]);
    got.why = (reply.error, reply.said, reply.fault.0, reply.fault.1);
    let end = kept_end(reply.half).strip_suffix("]}").unwrap_or("");
    assert!(legal(&format!("[{}{end}]", got.kept)), "{}{end}", got.kept);
    got
}

fn heard(lines: &[&str]) -> Got {
    heard_by(Api::Responses, lines)
}

/// 照各种块长喂都一样。
pub fn heard_by(api: Api, lines: &[&str]) -> Got {
    let got = hear(api, lines, usize::MAX);
    for size in [1, 2, 3, 5, 7, 16, 61, 500] {
        assert_eq!(hear(api, lines, size), got, "块长 {size}");
    }
    got
}

pub fn call(id: &str, name: &str, args: &str, shown: &str) -> (String, String, String, String) {
    (id.into(), name.into(), args.into(), shown.into())
}

const DONE_OK: &str = r#"{"type":"response.completed","response":{"id":"resp","status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":"全部再来一次"}]},{"type":"function_call","call_id":"c","name":"shell","arguments":"{}"},{"type":"reasoning","encrypted_content":"再来一次"}],"usage":{"input_tokens":500,"input_tokens_details":{"cached_tokens":400,"cache_write_tokens":60},"output_tokens":120,"output_tokens_details":{"reasoning_tokens":100}}}}"#;

/// 平常的一条：两段摘要、过渡的一句、一个调用；收尾里全部的项再来一次，不看。
#[test]
fn a_reply_with_thoughts_a_word_and_a_call() {
    let got = heard(&[
        r#"{"type":"response.created","response":{"status":"in_progress","tools":[{"type":"function","name":"shell"}],"output":[]}}"#,
        r#"{"type":"response.output_item.added","output_index":0,"item":{"id":"rs_1","type":"reasoning","summary":[],"encrypted_content":"还不全"}}"#,
        r#"{"type":"response.reasoning_summary_text.delta","item_id":"rs_1","summary_index":0,"delta":"**看目录**\n\n想看\ud83d"}"#,
        r#"{"type":"response.reasoning_summary_text.delta","item_id":"rs_1","summary_index":0,"delta":"\ude00目录。"}"#,
        r#"{"type":"response.reasoning_summary_text.done","item_id":"rs_1","summary_index":0,"text":"不看这个"}"#,
        r#"{"type":"response.reasoning_summary_text.delta","item_id":"rs_1","summary_index":1,"delta":"**先读 src**"}"#,
        r#"{"type":"response.output_item.done","output_index":0,"item":{"id":"rs_1","type":"reasoning","summary":[{"type":"summary_text","text":"不看"}],"encrypted_content":"gAAA+/=1"}}"#,
        r#"{"type":"response.output_item.added","output_index":1,"item":{"id":"msg_1","type":"message","phase":"commentary","content":[]}}"#,
        r#"{"type":"response.output_text.delta","delta":"先看一眼","logprobs":[]}"#,
        r#"{"type":"response.output_text.delta","delta":"😀"}"#,
        r#"{"type":"response.output_text.done","text":"不看"}"#,
        r#"{"type":"response.output_item.done","item":{"id":"msg_1","type":"message","phase":"commentary","content":[{"type":"output_text","text":"不看"}]}}"#,
        r#"{"type":"response.output_item.added","item":{"id":"fc_1","type":"function_call","arguments":"","call_id":"call_1","name":"shell"}}"#,
        r#"{"type":"response.function_call_arguments.delta","delta":"command\":\"ls\"}"}"#,
        r#"{"type":"response.output_item.done","item":{"arguments":"{\"command\":\"ls 目录😀\"}","type":"function_call","name":"shell","id":"fc_1","call_id":"call_1"}}"#,
        DONE_OK,
    ]);
    assert_eq!(got, Got {
        said: "先看一眼😀".into(),
        thought: "**看目录**\n\n想看😀目录。\n\n**先读 src**".into(),
        calls: vec![call("call_1", "shell", r#"{\"command\":\"ls 目录😀\"}"#, r#"{"command":"ls 目录😀"}"#)],
        kept: r#"{"encrypted_content":"gAAA+/=1","id":"rs_1","reasoning":50},{"phase":"commentary","text":16}"#.into(),
        from: MARKED,
        summary: true,
        end: (true, true, false),
        usage: Some([500, 120, 400, 60]),
        ..Got::default()
    });
    assert_eq!((got.said.len(), got.thought.len()), (16, 50));
}

/// 一个字都没有流过来、只在收尾给整段的；`type` 排在最后的；一项里两段字的。
#[test]
fn whole_items_count_when_nothing_was_streamed() {
    let got = heard(&[
        r#"{"item":{"id":"rs_3","summary":[{"text":"一段","type":"summary_text"},{"text":"两段😀","type":"summary_text"}],"encrypted_content":"密","type":"reasoning"},"type":"response.output_item.done"}"#,
        r#"{"item":{"id":"msg_3","content":[{"text":"整段","type":"output_text"},{"type":"output_text","text":"给的"}],"type":"message"},"type":"response.output_item.done"}"#,
        r#"{"item":{"call_id":"call_c","name":"view","arguments":"{\"path\":\"b\"}","type":"function_call"},"type":"response.output_item.done"}"#,
        r#"{"item":{"call_id":"call_d","name":"view","arguments":"{\"path\":\"b\"}","type":"function_call"},"type":"response.output_item.done"}"#,
        r#"{"response":{"status":"completed","usage":{"input_tokens":10,"output_tokens":5}},"type":"response.completed"}"#,
    ]);
    assert_eq!((got.said.as_str(), got.thought.as_str(), got.summary), ("整段给的", "一段\n\n两段😀", true));
    let args = (r#"{\"path\":\"b\"}"#, r#"{"path":"b"}"#);
    assert_eq!(got.calls, [call("call_c", "view", args.0, args.1), call("call_d", "view", args.0, args.1)]);
    assert_eq!((got.usage, got.end), (Some([10, 5, 0, 0]), (true, true, false)));
    // 没有见过开头、`type` 又排在密文后面的，不知道该不该收：不带，字照留。是摘要还是记着。
    assert_eq!((got.kept.as_str(), got.from), (r#"{"text":12}"#, MARKED));
}

/// 坏的转义、控制字、落单的代理，落在哪一样里、怎么切块，记下来的都合法（见 [`hear`]），和界面上看到的字一样；一段占多长照改好的数。
#[test]
fn what_is_kept_is_valid_json_whatever_the_provider_wrote() {
    for (bad, seen) in [(r"\q", "q"), (r"\u00zz", r"\u00zz"), ("\u{1}", "\u{1}"), ("\t", "\t"), (r"\ud83d", "\u{FFFD}"), (r"\ude00", "\u{FFFD}")] {
        let delta = |event: &str, s: &str| format!(r#"{{"type":"response.{event}.delta","summary_index":0,"delta":"{s}"}}"#);
        let lines = [
            delta("reasoning_summary_text", &format!("想{bad}中文😀")),
            delta("reasoning_summary_text", &format!("末尾{bad}")),
            format!(r#"{{"type":"response.output_item.done","item":{{"id":"rs{bad}","type":"reasoning","summary":[],"encrypted_content":"密{bad}文"}}}}"#),
            delta("output_text", &format!("甲{bad}")),
            delta("output_text", "乙😀"),
            delta("output_text", bad),
            r#"{"type":"response.output_item.done","item":{"id":"msg","type":"message","content":[]}}"#.into(),
            format!(r#"{{"type":"response.output_item.done","item":{{"type":"function_call","name":"shell","call_id":"c","arguments":"{{\"command\":\"中文{bad}😀\"}}"}}}}"#),
            DONE_OK.into(),
        ];
        let got = heard(&lines.each_ref().map(String::as_str));
        assert_eq!((got.thought.as_str(), got.said.as_str()), (format!("想{seen}中文😀末尾{seen}").as_str(), format!("甲{seen}乙😀{seen}").as_str()), "{bad:?}");
        let kept = format!("[{}]", got.kept);
        let of = |i: &str, k: &str| json::get(&kept, &[i, k]).unwrap();
        assert_eq!([of("0", "reasoning"), of("1", "text")].map(|n| n.as_u64().unwrap() as usize), [got.thought.len(), got.said.len()], "{bad:?} {kept}");
        assert_eq!([of("0", "id"), of("0", "encrypted_content")].map(|v| {
            let mut s = String::new();
            v.unescape_into(&mut s);
            s
        }), [format!("rs{seen}"), format!("密{seen}文")], "{bad:?} {kept}");
    }
}

/// 只有密文、没有摘要的思考；两项思考；拒答当成字；不认识的几项不管。
#[test]
fn sealed_only_two_items_refusals_and_unknown_items() {
    let sealed = |id: &str, seal: &str| [
        format!(r#"{{"type":"response.output_item.added","item":{{"id":"{id}","type":"reasoning","summary":[]}}}}"#),
        format!(r#"{{"type":"response.output_item.done","item":{{"id":"{id}","type":"reasoning","summary":[],"encrypted_content":"{seal}"}}}}"#),
    ];
    let ([a, b], [c, d]) = (sealed("rs_1", "甲/="), sealed("rs_2", "乙\\/\\u4e2d"));
    let got = heard(&[
        &a, &b, &c, &d,
        r#"{"type":"response.output_item.added","item":{"id":"ws_1","type":"web_search_call","status":"in_progress"}}"#,
        r#"{"type":"response.web_search_call.searching","item_id":"ws_1"}"#,
        r#"{"type":"response.output_item.done","item":{"id":"ws_1","type":"web_search_call","action":{"type":"search","query":"天气"},"name":"不算","arguments":"不算"}}"#,
        r#"{"type":"response.output_item.added","item":{"id":"msg","type":"message","content":[]}}"#,
        r#"{"type":"response.refusal.delta","delta":"I can’t help"}"#,
        r#"{"type":"response.output_item.done","item":{"id":"msg","type":"message","content":[{"type":"refusal","refusal":"I can’t help"}]}}"#,
        r#"{"type":"response.completed","response":{"error":null,"incomplete_details":null,"usage":null}}"#,
    ]);
    assert_eq!((got.said.as_str(), got.thought.as_str(), got.calls.len(), got.usage), ("I can’t help", "", 0, None));
    assert_eq!(got.kept, r#"{"encrypted_content":"甲/=","id":"rs_1","reasoning":0},{"encrypted_content":"乙\/\u4e2d","id":"rs_2","reasoning":0},{"text":14}"#);
    assert_eq!(got.end, (true, true, false));

    // 两项思考中间空一行；是不是摘要照头一项。
    let got = heard(&[
        r#"{"type":"response.reasoning_summary_text.delta","summary_index":0,"delta":"甲"}"#,
        r#"{"type":"response.output_item.done","item":{"id":"rs_1","type":"reasoning","summary":[],"encrypted_content":"密"}}"#,
        r#"{"type":"response.reasoning_text.delta","delta":"乙"}"#,
        r#"{"type":"response.output_item.done","item":{"id":"rs_2","type":"reasoning","summary":[],"encrypted_content":"密"}}"#,
    ]);
    assert!(got.summary);
    let raw = r#"{"type":"response.reasoning_text.delta","delta":"**乙**"}"#;
    let whole = r#"{"type":"response.output_item.done","item":{"id":"rs_2","type":"reasoning","summary":[],"content":[{"type":"reasoning_text","text":"**乙**"}]}}"#;
    assert!(!heard(&[raw]).summary && heard(&[whole]) == Got { kept: heard(&[whole]).kept, ..heard(&[raw]) });
    // 几项都是收尾时才整段给的，和一截一截来的一样，中间空一行；只有密文的一项不空。
    let item = |id: &str, said: &str| format!(r#"{{"type":"response.output_item.done","item":{{"id":"{id}","type":"reasoning",{said},"encrypted_content":"密"}}}}"#);
    for (key, kind) in [("summary", "summary_text"), ("content", "reasoning_text")] {
        let part = |t: &str| format!(r#""{key}":[{{"type":"{kind}","text":"{t}"}}]"#);
        let lines = [item("rs_1", &part("甲")), item("rs_2", r#""summary":[]"#), item("rs_3", &part("**乙😀**"))];
        let got = heard(&lines.each_ref().map(|l| &**l));
        let kept = r#"{"encrypted_content":"密","id":"rs_1","reasoning":3},{"encrypted_content":"密","id":"rs_2","reasoning":0},{"encrypted_content":"密","id":"rs_3","reasoning":13}"#;
        assert_eq!((got.thought.as_str(), got.kept.as_str()), ("甲\n\n**乙😀**", kept), "{key}");
    }
    // 回答开始以后才到的不进日志，也就不说它是摘要。
    let late = [r#"{"type":"response.output_text.delta","delta":"答😀"}"#, r#"{"type":"response.reasoning_summary_text.delta","summary_index":0,"delta":"**晚到的**"}"#];
    assert!(!heard(&late).summary);
    assert_eq!((got.thought.as_str(), got.kept.as_str()), ("甲\n\n乙", r#"{"encrypted_content":"密","id":"rs_1","reasoning":3},{"encrypted_content":"密","id":"rs_2","reasoning":5}"#));
}

/// 思考停在半个表情上，回答先开始了，这一项的收尾才到：补出来的字进了日志，也算进它的长度，不然对不上，这条思考就带不回去了。回答开始以后
/// 才到的思考停在半个上的，不进日志，不算。
#[test]
fn half_a_character_left_when_the_reply_begins_is_counted() {
    let done = r#"{"type":"response.output_item.done","item":{"id":"rs_1","type":"reasoning","summary":[],"encrypted_content":"密"}}"#;
    let think = |t: &str| format!(r#"{{"type":"response.reasoning_summary_text.delta","summary_index":0,"delta":"{t}"}}"#);
    let said = |t: &str| format!(r#"{{"type":"response.output_text.delta","delta":"{t}"}}"#);
    let half = think(r"想\ud83d");
    // 空白不算开始：后一半接得上。
    for (lines, thought, n) in [
        ([&*half, &said("答😀"), &said("。"), done], "想\u{fffd}", 6),
        ([&half, &said(r" \n"), &think(r"\ude00"), done], "想😀", 7),
        ([&think("想"), &said("答"), &half, done], "想想\u{fffd}", 3),
    ] {
        let got = heard(&lines);
        assert_eq!((got.thought.as_str(), got.kept), (thought, format!(r#"{{"encrypted_content":"密","id":"rs_1","reasoning":{n}}}"#)), "{lines:?}");
    }
}

/// 几种没说完的。
#[test]
fn cut_short_refused_and_failed_replies() {
    let said = r#"{"type":"response.output_text.delta","delta":"很长的一段"}"#;
    let end = |reason: &str| format!(r#"{{"type":"response.incomplete","response":{{"status":"incomplete","incomplete_details":{{"reason":"{reason}"}},"usage":{{"input_tokens":10,"output_tokens":4096}}}}}}"#);
    let got = heard(&[said, &end("max_output_tokens")]);
    assert_eq!((got.end, got.why.2, got.usage), ((true, true, true), "", Some([10, 4096, 0, 0])));
    let got = heard(&[said, &end("content_filter")]);
    assert_eq!((got.end.2, got.why.2, got.why.3), (false, POLICY, 400));
    let got = heard(&[said, &end("别的")]);
    assert_eq!((got.end.2, got.why.2, got.why.3), (false, CUT_SHORT, 0));

    let got = heard(&[said, r#"{"type":"response.failed","response":{"id":"r","status":"failed","error":{"code":"server_error","message":"服务器出错了"}}}"#, said]);
    assert_eq!((got.said.as_str(), got.why.0.as_str(), got.end), ("很长的一段", "服务器出错了", (false, true, false)));
    let got = heard(&[said, r#"{"type":"error","code":"rate_limit_exceeded","message":"Rate limit reached","param":null}"#, said]);
    assert_eq!((got.said.as_str(), got.end), ("很长的一段", (false, true, false)));
    assert!(got.why.0.contains("Rate limit reached"), "{:?}", got.why);
    let got = heard(&[r#"{"type":"error","error":{"type":"invalid_request_error","message":"不行"}}"#]);
    assert_eq!(got.why.0, "不行");

    // 断在一半：没有收尾；坏掉的一行。
    let got = heard(&[said]);
    assert_eq!((got.end, got.why.0.as_str()), ((false, false, false), ""));
    let got = heard(&[said, r#"{"type":"response.output_text.delta",oops}"#, DONE_OK]);
    assert_eq!((got.said.as_str(), got.why.0.as_str()), ("很长的一段", "part of the reply was not valid JSON"));
}

/// 结尾的几项：强度、要不要思考。不会思考的模型带前两样，对方整个请求都不收。
#[test]
fn the_tail_asks_for_thoughts_only_when_the_model_thinks() {
    let of = |effort: &str, thinks: bool| {
        let mut v = Vec::new();
        tail(effort, thinks, 0, "会话", &mut v);
        String::from_utf8(v).unwrap()
    };
    let (sealed, id) = (r#","include":["reasoning.encrypted_content"]"#, r#","prompt_cache_key":"会话""#);
    assert_eq!(of("", false), id);
    assert_eq!(of("", true), format!(r#","reasoning":{{"summary":"auto"}}{sealed}{id}"#));
    assert_eq!(of("high", false), format!(r#","reasoning":{{"effort":"high","summary":"auto"}}{sealed}{id}"#));
    for off in ["off", "none"] {
        assert_eq!(of(off, true), format!(r#","reasoning":{{"effort":"none"}}{id}"#));
    }
}
