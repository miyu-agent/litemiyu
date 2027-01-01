use super::*;
use crate::core::api::Enc;
use crate::testkit::legal;

fn feed(lines: &[&str]) -> (Reply, Vec<String>) {
    let (r, seen, _, _) = feed_raw(lines);
    (r, seen)
}

/// 把一串 SSE 的行照 `size` 个字节一块喂进去（0 是一行一块）；交回收到的片段、接起来的回答和思考的原文。
fn feed_blocks(lines: &[&str], size: usize) -> (Reply, Vec<String>, String, String) {
    let mut reply = Reply::default();
    let mut seen = Vec::new();
    let (mut said, mut thought) = (String::new(), String::new());
    let mut tmp = String::new();
    let mut sse = Sse::default();
    let all = lines.join("\n") + "\n";
    let blocks: Vec<&[u8]> = if size == 0 { all.as_bytes().split_inclusive(|&c| c == b'\n').collect() } else { all.as_bytes().chunks(size).collect() };
    for b in blocks {
        sse.feed(&mut reply, b, &mut tmp, &mut |r, p| {
            seen.push(match p {
                Piece::Text { raw, text } => {
                    said.push_str(raw);
                    format!("T:{text}")
                }
                Piece::Thought { raw, text } => {
                    thought.push_str(raw);
                    format!("R:{text}")
                }
                Piece::Call { index, first, delta } => format!("C{index}:{}:{first}:{delta}", r.calls[index].name),
                Piece::Kept(raw) => format!("K:{raw}"),
                Piece::Summary => "S".into(),
            })
        });
        // 真跑的时候一块不超过读缓冲（8 kB）：解转义的缓冲、攒短东西的缓冲都不许跟着一行变长。
        assert!(size == 0 || size > 8192 || (tmp.capacity() <= 16 * 1024 && sse.small.capacity() <= 4096), "块长 {size}：{}", tmp.capacity());
    }
    (reply, seen, said, thought)
}

/// 挨着的同一种片段并成一个：块怎么切，并出来的都一样。
fn merged(seen: &[String]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for p in seen {
        // 调用的片段照「C下标:名字:」认是不是同一个，后面是「是不是头一次:参数」。
        let (head, tail) = if p.starts_with('C') { p.split_at(p.match_indices(':').nth(1).unwrap().0 + 1) } else { p.split_at(2) };
        let tail = tail.strip_prefix("true:").or(tail.strip_prefix("false:")).unwrap_or(tail);
        match all.last_mut().filter(|l| l.starts_with(head) && !tail.is_empty() || p.ends_with(":false:")) {
            Some(l) => l.push_str(tail),
            None => all.push(p.clone()),
        }
    }
    all
}

/// 一行一块喂，另外照各种块长再喂一遍：回答的结果要一样，片段并起来也要一样。交回一行一块的那一遍。
fn feed_raw(lines: &[&str]) -> (Reply, Vec<String>, String, String) {
    let (reply, seen, said, thought) = feed_blocks(lines, 0);
    let state = |r: &Reply| {
        let calls: Vec<_> = r.calls.iter().map(|c| (c.id.clone(), c.name.clone(), c.args.clone(), c.shape)).collect();
        (calls, r.input, r.output, r.cache_read, r.cache_write, r.usage_known, (r.finished, r.done, r.full, r.fault, r.broken), r.from, r.error.clone())
    };
    for size in [1, 2, 3, 4, 5, 6, 7, 11, 13, 16, 17, 64, 1000, 8192] {
        let (r2, seen2, said2, thought2) = feed_blocks(lines, size);
        assert_eq!((state(&r2), &said2, &thought2), (state(&reply), &said, &thought), "块长 {size}");
        assert_eq!(merged(&seen2), merged(&seen), "块长 {size}");
    }
    (reply, seen, said, thought)
}

#[test]
fn sse_lines_become_pieces_and_a_reply() {
    let (r, seen, said, thought) = feed_raw(&[
        ": keep-alive",
        "",
        r#"data: {"choices":[{"delta":{"role":"assistant","content":"","reasoning_content":"先想\n"}}]}"#,
        r#"data: {"choices":[{"delta":{"content":"你好\ud83d"}}]}"#,
        r#"data: {"choices":[{"delta":{"content":"\ude00"}}]}"#,
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"shell","arguments":""}}]}}]}"#,
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"command\":"}}]}}]}"#,
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"echo 中文😀\"}"}},{"index":1,"id":"call_2","function":{"name":"view","arguments":"{}"}}]}}]}"#,
        r#"data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
        r#"data: {"choices":[],"usage":{"prompt_tokens":100,"completion_tokens":20,"prompt_tokens_details":{"cached_tokens":64}}}"#,
        "data: [DONE]",
    ]);
    assert_eq!(
        seen,
        ["R:先想\n", "T:你好", "T:😀", "C0:shell:true:", "C0:shell:false:{\"command\":", "C0:shell:false:\"echo 中文😀\"}", "C1:view:true:", "C1:view:false:{}"]
    );
    // 拆在两段里的代理对，凑齐了才交，是一个表情。
    assert_eq!(said, "你好😀");
    assert_eq!(thought, "先想\\n");
    assert_eq!(r.calls.len(), 2);
    assert_eq!(r.calls[0].id, "call_1");
    assert_eq!(r.calls[0].args, r#"{\"command\":\"echo 中文😀\"}"#.as_bytes());
    assert!(r.finished && r.usage_known);
    assert_eq!((r.input, r.output, r.cache_read, r.cache_write), (100, 20, 64, 0));
}

/// 一次发几百条命令一条都不丢。
#[test]
fn a_reply_may_carry_hundreds_of_calls() {
    let lines: Vec<String> = (0..300).map(|i| format!(r#"data: {{"choices":[{{"delta":{{"tool_calls":[{{"index":{i},"id":"call_{i}","function":{{"name":"shell","arguments":"{{}}"}}}}]}}}}]}}"#)).collect();
    let (r, ..) = feed_raw(&lines.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!((r.calls.len(), r.calls.last().map(|c| c.id.as_str())), (300, Some("call_299")));
}

/// 一个事件的 `data:` 行：`key` 里是这几个 UTF-16 单元，落单的代理写成 `\ud83d` 这样（同 `JSON.stringify`）。
fn units_event(key: &str, units: &[u16]) -> String {
    let mut s = String::new();
    for c in char::decode_utf16(units.iter().copied()) {
        match c {
            Ok(c) => {
                let mut v = Vec::new();
                json::esc_inner(c.encode_utf8(&mut [0; 4]), &mut v);
                s.push_str(core::str::from_utf8(&v).unwrap());
            }
            Err(e) => s.push_str(&format!("\\u{:04x}", e.unpaired_surrogate())),
        }
    }
    format!("data: {{\"choices\":[{{\"delta\":{{\"{key}\":\"{s}\"}}}}]}}\n\n")
}

/// 一边收一边照会话那样写日志；每喂一块核对一次：界面收到的字，正好是日志里报了数的那一截原文解出来的，那一截原文是合法的。
struct Both {
    log: log::Log,
    rec: log::Streamed,
    sse: Sse,
    reply: Reply,
    /// 界面收到的回答、思考；日志的原文。
    shown: [String; 2],
    raws: [String; 2],
}

impl Both {
    fn new(name: &str) -> Both {
        let mut log = log::Log::open(&crate::base::fsx::test_dir(name).join("log.jsonl"), &mut Enc::meter(false)).unwrap();
        Both { rec: log.stream().unwrap(), log, sse: Sse::default(), reply: Reply::default(), shown: Default::default(), raws: Default::default() }
    }

    fn feed(&mut self, block: &[u8]) {
        let Both { log, rec, sse, reply, shown, raws } = self;
        sse.feed(reply, block, &mut String::new(), &mut |_, p| {
            let (k, r, t) = match p {
                Piece::Text { raw, text } => (0, raw, text),
                Piece::Thought { raw, text } => (1, raw, text),
                Piece::Call { .. } | Piece::Kept(_) | Piece::Summary => return,
            };
            // 回答开始以后才到的思考日志里不记，界面也不收。
            if k == 1 && rec.text > 0 {
                return;
            }
            if k == 0 { rec.said(r.as_bytes()) } else { rec.thought(r.as_bytes()) }
            shown[k].push_str(t);
            raws[k].push_str(r);
        });
        for k in 0..2 {
            assert_eq!(rec.given(k == 0) as usize, raws[k].len());
            let mut want = String::new();
            json::unescape(&raws[k], &mut want);
            assert_eq!(shown[k], want, "{k}：日志 {:?}", raws[k]);
            assert!(legal(&format!("\"{}\"", raws[k])), "{:?}", raws[k]);
            // 向核心读的（重放、往回滚）也是这一截。
            let mut buf = vec![0; raws[k].len() + 9];
            let n = log.pending(rec, k == 0, 0, &mut buf);
            assert_eq!(core::str::from_utf8(&buf[..n]).unwrap(), raws[k]);
        }
    }
}

#[test]
fn an_emoji_split_between_events_reaches_the_screen_whole() {
    let text = "😀第一段，说明文字🎉👨‍👩‍👧😀😀写得长一点\n\\ \"引号\"，👍🏽é😀结尾是中文，最后是表情🎉".repeat(7);
    let units: Vec<u16> = text.encode_utf16().collect();
    for size in 1..=11 {
        // 一个事件整块喂，和一个字节一个字节、切在转义中间地喂。
        for block in [usize::MAX, 1, 5, 7] {
            let mut b = Both::new("sse-split");
            for key in ["reasoning_content", "content"] {
                for (n, part) in units.chunks(size).enumerate() {
                    units_event(key, part).as_bytes().chunks(block).for_each(|c| b.feed(c));
                    // 除了末尾的前一半代理，到了的都当场交了、写了。
                    let there = &units[..units.len().min((n + 1) * size)];
                    let there = &there[..there.len() - there.last().is_some_and(|u| (0xD800..0xDC00).contains(u)) as usize];
                    assert_eq!(b.shown[(key != "content") as usize], String::from_utf16(there).unwrap());
                }
            }
            b.feed(b"data: [DONE]\n");
            assert_eq!(b.shown, [text.clone(), text.clone()], "{size} 个单元一个事件，一块 {block}");
        }
    }
}

#[test]
fn half_an_emoji_whose_other_half_never_comes_is_shown_as_the_log_has_it() {
    let (t, r) = ("content", "reasoning_content");
    let call = r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c","function":{"name":"shell","arguments":"{}"}}]}}]}"#.to_owned() + "\n";
    let (hi, lo) = (&[0xD83D][..], &[0xDE00][..]);
    let say = |key: &str, u: &[u16]| units_event(key, u);
    let word = |key: &str, s: &str| units_event(key, &s.encode_utf16().collect::<Vec<_>>());
    let done = "data: [DONE]\n".to_owned();
    for (n, (events, text, thought)) in [
        // 回答到这里就完了；完了以前屏上没有那半个。
        (vec![word(t, "答"), say(t, hi), done.clone()], "答\u{FFFD}", ""),
        (vec![word(r, "想"), say(r, hi), done.clone()], "", "想\u{FFFD}"),
        (vec![say(r, hi), say(t, hi), "data: {\"error\":\"断了\"}\n".to_owned()], "\u{FFFD}", "\u{FFFD}"),
        // 思考换成回答：思考在日志里收口了，回答开头的后一半不和它凑。
        (vec![say(r, hi), say(t, lo), word(t, "答")], "\u{FFFD}答", "\u{FFFD}"),
        // 接不上的：后面是平常的字、又一个前一半、空的一段。
        (vec![say(t, hi), word(t, "中文")], "\u{FFFD}中文", ""),
        (vec![say(t, hi), say(t, hi), say(t, lo)], "\u{FFFD}😀", ""),
        (vec![say(t, hi), word(t, ""), say(t, lo)], "😀", ""),
        (vec![say(t, &[0xD83D; 2]), say(t, lo), say(t, lo)], "\u{FFFD}😀\u{FFFD}", ""),
        (vec![say(t, &[0xD83D; 9]), say(t, lo)], "\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}😀", ""),
        // 中间开始写调用、又来了思考：日志里回答是接着的，还是一个表情。回答只来了半个字，还没有开始写，那时到的思考照记。
        (vec![say(t, hi), call.clone(), say(t, lo)], "😀", ""),
        (vec![word(r, "想"), say(t, hi), say(r, lo), say(t, lo)], "😀", "想\u{FFFD}"),
        (vec![say(t, hi), call.clone(), done.clone()], "\u{FFFD}", ""),
        (vec![say(r, hi), call, say(r, lo), done], "", "😀"),
    ]
    .into_iter()
    .enumerate()
    {
        for block in [usize::MAX, 1, 3, 64] {
            let mut b = Both::new("sse-half");
            events.iter().for_each(|e| e.as_bytes().chunks(block).for_each(|c| b.feed(c)));
            assert_eq!((b.shown[0].as_str(), b.shown[1].as_str()), (text, thought), "第 {n} 种，一块 {block}");
        }
    }
}

#[test]
fn what_is_kept_is_valid_json_whatever_the_provider_wrote() {
    // 坏的转义、控制字、落单的代理，落在哪里、怎么切块，留下来的都合法，和界面上看到的字一样。
    let text = |s: &str| {
        let mut out = String::new();
        json::unescape(s, &mut out);
        out
    };
    let same = |raw: &str, src: &str| assert!(legal(&format!("\"{raw}\"")) && text(raw) == text(src), "{src:?} 成了 {raw:?}");
    for bad in [r"\q", r"\x41", r"\u12", r"\u00zz", r"\中", r"\ud83d", r"\ude00", r"\ud83d\n", r"\ud83d\u4e2d", r"\u\ud83d\ude00", r"\u\u\ud83d中", r"\ud83d\u12\u4e2d", "\u{1}", "\t", &r"\u".repeat(7), &r"\u".repeat(2100)] {
        let event = |key: &str, s: &str| format!("data: {{\"choices\":[{{\"delta\":{{\"{key}\":\"{s}\"}}}}]}}\n");
        let call = |s: &str| format!("data: {{\"choices\":[{{\"delta\":{{\"tool_calls\":[{{\"index\":0,\"id\":\"c\",\"function\":{{\"name\":\"shell\",\"arguments\":\"{s}\"}}}}]}}}}]}}\n");
        let parts = [format!("中文{bad}😀"), bad.to_owned(), format!("{bad}{bad}结尾是中文")];
        // 空白扣着的那一截也在里面。
        let blank = format!(" \t{bad}");
        let said = [&blank, &parts[0], &parts[1], &parts[2]].map(String::as_str);
        let args = [r#"{\"command\":\""#, &parts[0], &parts[1], &parts[2], r#"\"}"#];
        let mut all = String::new();
        parts.iter().for_each(|p| all.push_str(&event("reasoning_content", p)));
        said.iter().for_each(|p| all.push_str(&event("content", p)));
        args.iter().for_each(|p| all.push_str(&call(p)));
        all.push_str("data: [DONE]\n");
        for block in [usize::MAX, 1, 2, 3, 5, 7, 11, 64] {
            let mut b = Both::new("sse-flaw");
            all.as_bytes().chunks(block).for_each(|c| b.feed(c));
            same(&b.raws[0], &said.concat());
            same(&b.raws[1], &parts.concat());
            let c = &mut b.reply.calls[0];
            c.settle();
            assert!(!c.bad, "{bad:?}");
            same(core::str::from_utf8(&c.args).unwrap(), &args.concat());
        }
        // 从头到尾只有空白的：由会话记进日志的那一截。
        let mut b = Both::new("sse-flaw-blank");
        b.feed(event("content", " \t\\n").as_bytes());
        same(&b.sse.lead, " \t\\n");
    }
}

#[test]
fn call_arguments_split_inside_an_emoji_are_kept_whole() {
    // 参数还是一段一段接起来，完整、还是一个对象；界面在写的时候收到的那一份会缺这个字，参数到齐时整个重报一次。
    let part = |s: &str| format!(r#"data: {{"choices":[{{"delta":{{"tool_calls":[{{"index":0,"id":"c","function":{{"name":"shell","arguments":"{s}"}}}}]}}}}]}}"#);
    let (r, _) = feed(&[&part(r#"{\"command\":\"echo 中文\ud83d"#), &part(r#"\ude00结尾\"}"#)]);
    let mut args = String::new();
    json::unescape(core::str::from_utf8(&r.calls[0].args).unwrap(), &mut args);
    assert_eq!(args, r#"{"command":"echo 中文😀结尾"}"#);
    assert_eq!(r.calls[0].shape, OBJECT);
}

#[test]
fn the_stream_is_read_the_same_however_it_is_framed_and_cut() {
    // 行尾是 \r\n、`data:` 后面没有空格或者有好几个、注释行、别的字段、空行、不认识的 `data:`：都不碍事。
    let (r, seen, said, thought) = feed_raw(&[
        ": keep-alive\r",
        "\r",
        "event: message\r",
        "id: 7\r",
        "retry: 3000\r",
        "data:{\"choices\":[{\"delta\":{\"reasoning\":\"想，结尾是中文\"}}]}\r",
        "\r",
        ": data: {\"choices\":[{\"delta\":{\"content\":\"注释里的不算\"}}]}\r",
        "data:   {\"choices\":[{\"delta\":{\"content\":\"答\\\\\\\"\\ud83d\\ude00😀\\n结尾是中文\"}}]}  \r",
        "data: 不是 JSON\r",
        "data: [DONE] 不是它\r",
        "datax: {\"choices\":[{\"delta\":{\"content\":\"前缀不对\"}}]}",
        "data: {\"choices\":[{\"delta\":{\"content\":\"第二个 choice 不算\"},\"index\":1},{\"delta\":{\"content\":\"不算\"},\"finish_reason\":\"stop\"}]}",
        "data: {\"choices\":[{\"finish_reason\":null,\"delta\":{\"content\":null,\"reasoning_content\":\"\",\"reasoning\":\"头一个叫法是空的，取这个\"}}]}",
    ]);
    assert_eq!(merged(&seen), ["R:想，结尾是中文", "T:答\\\"😀😀\n结尾是中文第二个 choice 不算", "R:头一个叫法是空的，取这个"]);
    assert_eq!((said.as_str(), thought.as_str()), (r#"答\\\"\ud83d\ude00😀\n结尾是中文第二个 choice 不算"#, "想，结尾是中文头一个叫法是空的，取这个"));
    assert!(!r.finished && !r.done && r.error.is_empty());
    // `[DONE]`：后面带着 \r、空格的也认；没有换行就到头了的由调用方补一个换行。
    for done in ["data: [DONE]", "data:[DONE]\r", "data: [DONE] \r"] {
        let (r, ..) = feed_raw(&[done]);
        assert!(r.finished && r.done, "{done:?}");
    }
    let (r, ..) = feed_raw(&["data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}"]);
    assert!(r.finished && !r.done);
}

#[test]
fn one_huge_event_is_passed_on_in_pieces() {
    // 一个事件里带着 300 kB 的思考、100 kB 的调用参数（有的中转站攒齐了才发）：到一截交一截，哪里都不攒整行。
    let thought = r#"想\"一\"想\\，表情\ud83d\ude00😀，换行\n"#.repeat(300_000 / 50);
    let args = r#"{\"command\":\"echo 中文😀 \\\"引号\\\" \\\\ \ud83d\ude00\"}"#.repeat(100_000 / 60);
    assert!(thought.len() > 300_000 && args.len() > 100_000);
    // 键的先后两种：平常的（下标、编号、名字在参数前面），照字母序的（参数排在最前面）。
    let usual = format!(r#"{{"index":0,"id":"c1","type":"function","function":{{"name":"shell","arguments":"{args}"}}}}"#);
    let sorted = format!(r#"{{"function":{{"arguments":"{args}","name":"shell"}},"id":"c1","index":0,"type":"function"}}"#);
    for call in [usual, sorted] {
        let line = format!(r#"data: {{"choices":[{{"delta":{{"reasoning_content":"{thought}","tool_calls":[{call}]}}}}]}}"#);
        let more = r#"data: {"choices":[{"delta":{"tool_calls":[{"function":{"arguments":" "},"index":0}]}}]}"#;
        let (r, seen, _, got) = feed_raw(&[&line, more]);
        assert_eq!(got, thought);
        assert_eq!((r.calls.len(), r.calls[0].id.as_str(), r.calls[0].name.as_str()), (1, "c1", "shell"));
        assert_eq!(String::from_utf8(r.calls[0].args.clone()).unwrap(), format!("{args} "));
        let (mut plain_thought, mut plain_args) = (String::new(), String::new());
        json::unescape(&thought, &mut plain_thought);
        json::unescape(&args, &mut plain_args);
        assert_eq!(merged(&seen), [format!("R:{plain_thought}"), format!("C0:shell:true:{plain_args} ")]);
    }
}

#[test]
fn a_call_keeps_the_first_id_and_name_it_was_given() {
    // 一个调用项里键的先后不定（有的中转站照字母序出）：下标、编号排在参数后面的，参数照样进对的那个调用。
    let (r, seen, ..) = feed_raw(&[
        r#"data: {"choices":[{"delta":{"tool_calls":[{"function":{"arguments":"{\"a\":","name":"shell"},"id":"call_1","index":0,"type":"function"}]}}]}"#,
        r#"data: {"choices":[{"delta":{"tool_calls":[{"function":{"arguments":"{}","name":"view"},"id":"call_2","index":1,"type":"function"}]}}]}"#,
        r#"data: {"choices":[{"delta":{"tool_calls":[{"function":{"arguments":"1}"},"index":0},{"function":{"arguments":" "},"index":1}]}}]}"#,
    ]);
    assert_eq!(r.calls.iter().map(|c| (c.id.as_str(), c.name.as_str(), c.args.as_slice())).collect::<Vec<_>>(), [("call_1", "shell", &br#"{\"a\":1}"#[..]), ("call_2", "view", b"{} ")]);
    assert_eq!(seen, ["C0:shell:true:", "C0:shell:false:{\"a\":", "C1:view:true:", "C1:view:false:{}", "C0:shell:false:1}", "C1:view:false: "]);

    // 有的供应商在一个调用的每一段里都带全名字、编号：只认头一个不空的，不接起来、不换掉。编号换了的是另一个调用。
    let (r, seen, ..) = feed_raw(&[
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"","function":{"name":"","arguments":""}}]}}]}"#,
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"shell","arguments":"{\"command\":"}}]}}]}"#,
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"shell","arguments":"\"ls\"}"}}]}}]}"#,
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"另一个","function":{"name":"view","arguments":""}}]}}]}"#,
        r#"data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
    ]);
    assert_eq!(r.calls.iter().map(|c| (c.id.as_str(), c.name.as_str(), c.args.as_slice())).collect::<Vec<_>>(), [("call_1", "shell", &br#"{\"command\":\"ls\"}"#[..]), ("另一个", "view", b"")]);
    assert_eq!(seen, ["C0:shell:true:", "C0:shell:false:{\"command\":", "C0:shell:false:\"ls\"}", "C1:view:true:"]);
}

/// 几个调用、各家的写法随便搭配着造出来，再认回来：下标（依次、没有、都是 0、从 1 起、跳号、写成字符串、极大）、编号（各不相同、
/// 没有、空的、重复、太长、混着来）、名字和编号是不是每一段都带、键的先后、参数切成几段、几个调用的几段交错着来。
#[test]
fn calls_are_told_apart_however_they_are_marked() {
    let mut rnd = log::tests::dice(20261222);
    let mut met = [[0; 6]; 7];
    for _ in 0..2000 {
        let (tags, ids, most) = (rnd(7), rnd(6), 1 + rnd(4));
        met[tags][ids] += 1;
        let (id_often, name_often) = (rnd(2) == 0, rnd(2) == 0);
        // 光看下标就分得开；下标、编号合起来在每一段上都分得开的，才能交错着来。
        let told = !matches!(tags, 1 | 2);
        let mixed = (told || ids == 0 && id_often) && rnd(2) == 0;
        let mut want: Vec<(String, String, String)> = Vec::new();
        let mut queues: Vec<Vec<String>> = Vec::new();
        for k in 0..most {
            let tag = match tags {
                0 => format!("{k}"),
                1 => ["", "null"][rnd(2)].into(),
                2 => "0".into(),
                3 => format!("{}", k + 1),
                4 => format!("{}", k * 7 + 2),
                5 => format!("\"{k}\""),
                _ => format!("{}", u64::MAX - k as u64),
            };
            let id = match (ids, rnd(3)) {
                (0, _) | (5, 0) => format!("call_甲{k}"),
                (1, _) => "没有".into(),
                (2, _) | (5, 1) => String::new(),
                (3, _) | (5, _) => "c".into(),
                _ => "长".repeat(30) + &k.to_string(),
            };
            let args = format!(r#"{{"n":{k},"command":"echo 中文😀 \"引号\" \\ {}","a":[{{}}]}}"#, "字".repeat(rnd(4)));
            let chars: Vec<char> = args.chars().collect();
            let mut cuts: Vec<usize> = (0..rnd(4)).map(|_| 1 + rnd(chars.len() - 1)).collect();
            cuts.extend([0, chars.len()]);
            cuts.sort();
            let mut parts: Vec<String> = cuts.windows(2).map(|w| chars[w[0]..w[1]].iter().collect()).collect();
            // 名字先来、参数还没有的一段；参数完了以后又来空的一段。都分不清的写法里这两种没有办法认。
            if told || tags == 1 && matches!(ids, 1 | 2) || ids == 0 {
                parts.insert(0, String::new());
            }
            if told || !name_often || !matches!(ids, 1 | 2 | 5) {
                parts.push(String::new());
            }
            let name = format!("工具{k}");
            let quoted = |s: &str| {
                let mut v = Vec::new();
                json::esc(s, &mut v);
                String::from_utf8(v).unwrap()
            };
            let shuffled = |mut keys: Vec<String>, rnd: &mut dyn FnMut(usize) -> usize| {
                (1..keys.len()).rev().for_each(|i| keys.swap(i, rnd(i + 1)));
                keys.join(",")
            };
            let mut queue: Vec<String> = Vec::new();
            for (n, part) in parts.iter().enumerate() {
                let mut function = vec![format!("\"arguments\":{}", quoted(part))];
                if n == 0 || name_often {
                    function.push(format!("\"name\":{}", quoted(&name)));
                }
                let mut keys = vec![format!("\"function\":{{{}}}", shuffled(function, &mut rnd)), "\"type\":\"function\"".into()];
                if !tag.is_empty() {
                    keys.push(format!("\"index\":{tag}"));
                }
                if id != "没有" && (n == 0 || id_often) {
                    keys.push(format!("\"id\":{}", quoted(&id)));
                }
                queue.push(format!("{{{}}}", shuffled(keys, &mut rnd)));
            }
            queue.reverse();
            queues.push(queue);
            want.push((id, name, args));
        }
        // 一段一段取出来；挨着的几段有时放在同一个数组里。
        let (mut lines, mut item, mut begun) = (Vec::new(), Vec::new(), 0);
        while queues.iter().any(|q| !q.is_empty()) {
            let k = if mixed { rnd((begun + 1).min(most)) } else { queues.iter().position(|q| !q.is_empty()).unwrap() };
            begun = begun.max(k + 1);
            item.extend(queues[k].pop());
            if rnd(3) > 0 {
                lines.push(format!("data: {{\"choices\":[{{\"delta\":{{\"tool_calls\":[{}]}}}}]}}", item.join(",")));
                item.clear();
            }
        }
        lines.push(format!("data: {{\"choices\":[{{\"delta\":{{\"tool_calls\":[{}]}}}}]}}", item.join(",")));
        // 有时先说了话再调用。
        if rnd(2) == 0 {
            lines.insert(0, r#"data: {"choices":[{"delta":{"content":"我来看看"}}]}"#.into());
        }
        let what = format!("下标 {tags}，编号 {ids}：{lines:#?}");
        let (r, seen, ..) = feed_raw(&lines.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(r.calls.len(), most, "{what}");
        for (k, (id, name, args)) in want.iter().enumerate() {
            let c = &r.calls[k];
            let mut got = String::new();
            json::unescape(core::str::from_utf8(&c.args).unwrap(), &mut got);
            assert_eq!((&c.name, &got), (name, args), "{what}");
            // 界面收到的：只报一次开头，参数接起来也一样。
            let mine: Vec<&String> = seen.iter().filter(|s| s.starts_with(&format!("C{k}:"))).collect();
            assert_eq!(mine.iter().filter(|s| s.starts_with(&format!("C{k}:{name}:true:"))).count(), 1, "{what}");
            assert_eq!(mine.iter().map(|s| s.splitn(4, ':').nth(3).unwrap()).collect::<String>(), *args, "{what}");
            // 编号：好的照用，别的换掉；都不空、不重复、不太长。
            let good = !matches!(id.as_str(), "" | "没有") && id.len() <= ID_MAX && want[..k].iter().all(|w| w.0 != *id);
            assert!(if good { c.id == *id } else { c.id == format!("call_0_{}", k + 1) }, "{} {what}", c.id);
        }
    }
    assert!(std::env::var_os("YUJIAN_TEST_SEED").is_some() || met.iter().flatten().all(|&n| n > 0), "有一种搭配没有碰到：{met:?}");
}

/// 同一个调用的续段：编号每一段都换的（没带名字）、参数写完了又来一截空白的（每一段都带名字），都不是新的一个。
#[test]
fn the_rest_of_a_call_is_not_another_one() {
    let item = |id: &str, name: &str, args: &str| format!(r#"data: {{"choices":[{{"delta":{{"tool_calls":[{{"index":0,"id":"{id}","function":{{{name}"arguments":"{args}"}}}}]}}}}]}}"#);
    let named = r#""name":"shell","#;
    let renamed = r#""name":"functions.shell","#;
    for (lines, want) in [
        ([item("a", named, r#"{\"command\":"#), item("a", renamed, r#"\"中"#), item("", r#""name":" shell","#, r#"文😀\"}"#)], r#"{\"command\":\"中文😀\"}"#),
        ([item("a", named, r#"{\"command\":"#), item("b", "", r#"\"中"#), item("c", "", r#"文😀\"}"#)], r#"{\"command\":\"中文😀\"}"#),
        ([item("a", named, r#"{\"command\":"#), item("a", named, r#"\"中文😀\"}"#), item("a", named, r"\n")], r#"{\"command\":\"中文😀\"}\n"#),
    ] {
        let (mut r, _) = feed(&[&lines[0], &lines[1], &lines[2]]);
        r.calls.iter_mut().for_each(Call::settle);
        assert_eq!((r.calls.len(), r.calls[0].id.as_str(), r.calls[0].bad, r.calls[0].args.as_slice()), (1, "a", false, want.as_bytes()), "{lines:?}");
        assert_eq!(r.calls[0].name, "shell");
    }
}

/// 同一个调用整段又给了一遍的，不能当成两个：命令会跑两次。
#[test]
fn a_call_given_twice_is_not_two_calls() {
    for tag in ["\"index\":0,", ""] {
        let line = format!(r#"data: {{"choices":[{{"delta":{{"tool_calls":[{{{tag}"id":"c","function":{{"name":"shell","arguments":"{{\"command\":\"date >> 😀\"}}"}}}}]}}}}]}}"#);
        let (mut r, _) = feed(&[&line, &line]);
        r.calls.iter_mut().for_each(Call::settle);
        assert_eq!((r.calls.len(), r.calls[0].bad), (1, false), "{tag}");
    }
    // 名字、编号不一样的，下标、编号从来没给过的，是两个，哪怕参数一模一样；新的一个头一段可以还没有参数。
    let line = |tag: &str, name: &str, args: &str| format!(r#"data: {{"choices":[{{"delta":{{"tool_calls":[{{{tag}"function":{{"name":"{name}","arguments":"{args}"}}}}]}}}}]}}"#);
    for (tag, (tag2, name)) in [("\"index\":0,", ("\"index\":0,", "shell")), ("\"index\":0,\"id\":\"a\",", ("\"index\":0,\"id\":\"b\",", "view")), ("\"id\":\"a\",", ("\"id\":\"b\",", "view")), ("", ("", "view"))] {
        for last in ["{}", ""] {
            let (r, _) = feed(&[&line(tag, "view", "{}"), &line(tag2, name, last)]);
            assert_eq!(r.calls.iter().map(|c| (c.name.as_str(), c.args.as_slice())).collect::<Vec<_>>(), [("view", &b"{}"[..]), (name, last.as_bytes())], "{tag}");
        }
    }
    // 编号撞上了换出来的那种写法：再换一个。
    let one = |i: usize, id: &str| format!(r#"data: {{"choices":[{{"delta":{{"tool_calls":[{{"index":{i},"id":"{id}","function":{{"name":"view","arguments":"{{}}"}}}}]}}}}]}}"#);
    let (r, _) = feed(&[&one(0, "call_0_2"), &one(1, ""), &one(2, "call_0_3"), &one(3, "call_0_3")]);
    assert_eq!(r.calls.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["call_0_2", "call_0_3", "call_0_4", "call_0_5"]);
}

/// 读不懂的一段：到它为止，前面的字留着，后面的不看。说完了以后才来的不要紧。
#[test]
fn a_line_that_cannot_be_read_ends_the_reply() {
    let say = |s: &str| format!(r#"data: {{"choices":[{{"delta":{{"content":"{s}"}}}}],"usage":{{"prompt_tokens":5}}}}"#).into_bytes();
    let stop = br#"data: {"choices":[{"delta":{},"finish_reason":"stop"}]}"#.to_vec();
    let usage = br#"data: {"choices":[],"usage":{"prompt_tokens":9}}"#.to_vec();
    let call = |args: &[u8]| [br#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c","function":{"name":"shell","arguments":""#, args, br#""}}]}}],"usage":{"prompt_tokens":7}}"#].concat();
    let run = |lines: &[Vec<u8>], size: usize| {
        let (mut r, mut sse, mut tmp, mut said) = (Reply::default(), Sse::default(), String::new(), String::new());
        for b in lines.join(&b"\n\n"[..]).chunks(size) {
            sse.feed(&mut r, b, &mut tmp, &mut |_, p| {
                if let Piece::Text { raw, .. } = p {
                    said.push_str(raw);
                }
            });
        }
        sse.feed(&mut r, b"\n", &mut tmp, &mut |_, _| ());
        (said, r.calls.len(), r.input, r.finished, r.broken, r.error)
    };
    let error = "part of the reply was not valid JSON";
    for size in [1, 2, 7, 64, 9000] {
        for (bad, some) in [
            (br#"data: {"choices":[{"delta":{"content":"\ud83d"}},}"#.to_vec(), "\u{FFFD}"),
            // 不是 UTF-8 的那一截整个不要，它前面、后面的几个字跟着读到了哪算哪。
            (b"data: {\"choices\":[{\"delta\":{\"content\":\"\xff\xfe\"}}]}".to_vec(), ""),
            (br#"data: {"choices":[{"delta":{"content":""#.to_vec(), ""),
            (call(b"{\\\"command\\\":\\\"rm \xff\\\"}"), ""),
            (b"data: {]".to_vec(), ""),
        ] {
            let what = String::from_utf8_lossy(&bad).into_owned();
            assert_eq!(run(&[say("甲😀"), bad.clone(), say("丙"), stop.clone(), b"data: [DONE]".to_vec()], size), (format!("甲😀{some}"), 0, 5, false, true, error.into()), "{what}");
            // 说完了以后才坏的：扣着的那半个字也不要了。
            assert_eq!(run(&[say("甲"), stop.clone(), bad.clone(), usage.clone()], size), ("甲".into(), 0, 9, true, false, String::new()), "{what}");
        }
        // 说完的那一行自己没写完就换行了：不要紧，后面的照样看（用量、`[DONE]`）。
        let torn = br#"data: {"choices":[{"delta":{},"finish_reason":"stop"}"#.to_vec();
        for end in [&b"\n\n"[..], b"\n"] {
            let (mut r, mut sse) = (Reply::default(), Sse::default());
            for b in [&torn[..], end, &usage, end, b"data: [DONE]\n"].concat().chunks(size) {
                sse.feed(&mut r, b, &mut String::new(), &mut |_, _| ());
            }
            assert!(r.done && r.finished && r.input == 9 && r.error.is_empty(), "{size}");
        }
        // `NaN`、`Infinity` 不是 JSON，可是有的 Python 服务会写：不算坏。写了一半的、别的字还是坏的。
        for (n, whole) in [("NaN", true), ("Infinity", true), ("-Infinity", true), ("Nan", false), ("-Inf", false), ("nan", false)] {
            let odd = format!(r#"data: {{"choices":[{{"logprobs":[{n},{{"p":{n}}}],"delta":{{"content":"乙😀"}}}}],"usage":{{"prompt_tokens":{n}}}}}"#).into_bytes();
            let want = if whole { ("甲乙😀丙".to_owned(), 0, 5, true, false, String::new()) } else { ("甲".to_owned(), 0, 5, false, true, error.into()) };
            assert_eq!(run(&[say("甲"), odd, say("丙"), stop.clone()], size), want, "{n}");
        }
        // 断在一行中间：是断了，不是坏了。
        assert_eq!(run(&[say("甲"), r#"data: {"choices":[{"delta":{"content":"乙"#.into()], size), ("甲乙".into(), 0, 5, false, false, String::new()));
    }
}

#[test]
fn why_the_reply_stopped() {
    let stopped = |why: &str| format!(r#"data: {{"choices":[{{"delta":{{"content":"答"}},"finish_reason":{why}}}]}}"#);
    for (why, stop) in [("\"stop\"", (false, "", 0)), ("\"tool_calls\"", (false, "", 0)), ("\"没见过的😀\"", (false, "", 0)), ("\"length\"", (true, "", 0)), ("\"MAX_TOKENS\"", (true, "", 0)), ("\"sensitive\"", (false, "policy", 400)), ("\"network_error\"", (false, "ended", 0)), ("\"model_context_window_exceeded\"", (false, "window", 400))] {
        // 后面又来一遍空的、平常的（用量那一段），不改头一次说的。
        for after in ["\"\"", "null"] {
            let (r, _) = feed(&[&stopped("\"\""), &stopped(why), &stopped(after)]);
            assert!(r.finished && r.full == stop.0 && r.fault.0.contains(stop.1) && r.fault.0.is_empty() == stop.1.is_empty() && r.fault.1 == stop.2, "{why}");
        }
    }
    // 空串、别的 choice 的都不算。
    let (r, _) = feed(&[&stopped("\"\""), &stopped("null"), &stopped("7"), r#"data: {"choices":[{},{"finish_reason":"length"}]}"#]);
    assert!(!r.finished && !r.full && r.fault.0.is_empty());
}

#[test]
fn a_byte_order_mark_does_not_hide_the_first_line() {
    let (_, _, said, _) = feed_raw(&["\u{feff}data: {\"choices\":[{\"delta\":{\"content\":\"头一段😀\"}}]}", "data: [DONE]"]);
    assert_eq!(said, "头一段😀");
}

#[test]
fn call_arguments_are_judged_as_they_arrive() {
    // 参数分几段到（切在转义、成对的代理中间），收齐以后：（是不是坏的，日志里记的原文）。
    let judged = |parts: &[&str]| {
        let lines: Vec<String> = parts
            .iter()
            .enumerate()
            .map(|(n, p)| {
                let name = if n == 0 { "shell" } else { "" };
                format!(r#"data: {{"choices":[{{"delta":{{"tool_calls":[{{"index":0,"id":"c","function":{{"name":"{name}","arguments":"{p}"}}}}]}}}}]}}"#)
            })
            .collect();
        let (mut r, _) = feed(&lines.iter().map(String::as_str).collect::<Vec<_>>());
        r.calls[0].settle();
        (r.calls[0].bad, String::from_utf8(r.calls[0].args.clone()).unwrap())
    };
    let whole = r#"{\"command\":\"echo 中文\ud83d\ude00 \\\"引号\\\"\",\"n\":[1,{\"a\":null}]}"#;
    assert_eq!(judged(&[whole]), (false, whole.to_string()));
    assert_eq!(judged(&[r#"{\"command\":"#, r#"\"echo 中文\ud83d"#, r#"\ude00 \\\"引"#, r#"号\\\"\",\"n\":[1,{\"a\":null}]}"#]), (false, whole.replace(r"\ud83d\ude00", "😀")));
    assert_eq!(judged(&[r" \n{", r"} \t\r\n"]), (false, r" \n{} \t\r\n".to_string()));
    // 什么都没有、只有空白的当成 `{}`。
    assert_eq!(judged(&[""]), (false, "{}".to_string()));
    assert_eq!(judged(&[" ", r"\n\t "]), (false, "{}".to_string()));
    // 不是对象、没写完、后面多了东西的都是坏的。
    for bad in [&[r"[1]"][..], &[r#"\"字符串\""#], &["12"], &["null"], &[r#"{\"a\":"#, "1"], &["{}", " x"], &["{}{", "}"], &["{", r#"\"a\" 1}"#], &["中文"]] {
        assert_eq!(judged(bad), (true, "{}".to_string()), "{bad:?}");
    }
    // `NaN`、`Infinity` 流里别处放过，参数里不行：写进历史的话，以后每次请求都带着一段不是 JSON 的东西。写在字符串里的不算。
    for bad in [&[r#"{\"中文😀\":NaN}"#][..], &[r#"{\"a\":[1,-Inf"#, r#"inity],\"b\":2}"#], &[r#"{\"a\":{\"b\":Infinity}}"#]] {
        assert_eq!(judged(bad), (true, "{}".to_string()), "{bad:?}");
    }
    let words = r#"{\"NaN\":\"-Infinity NaN😀\"}"#;
    assert_eq!(judged(&[words]), (false, words.to_string()));
}

#[test]
fn usage_variants_and_stream_errors() {
    let (r, _) = feed(&[r#"data: {"choices":[{"delta":{},"usage":{"prompt_tokens":7,"completion_tokens":1}}],"usage":{"prompt_tokens":9,"prompt_cache_hit_tokens":3}}"#]);
    assert_eq!((r.input, r.output, r.cache_read), (7, 1, 0));
    let (r, _) = feed(&[r#"data: {"usage":{"prompt_tokens":9,"completion_tokens":2,"prompt_cache_hit_tokens":3}}"#]);
    assert_eq!((r.input, r.output, r.cache_read), (9, 2, 3));
    let (r, _) = feed(&[r#"data: {"usage":{"prompt_tokens":-1}}"#, r#"data: {"usage":null}"#]);
    assert!(!r.usage_known);
    let (r, seen) = feed(&[r#"data: {"error":{"message":"上游坏了😀","code":500}}"#]);
    assert_eq!((r.error.as_str(), r.code), ("上游坏了😀", 500));
    assert!(seen.is_empty() && !r.finished);
    // `code` 排在哪都认，写成字的数也认，嵌在里面的不认；原话太长的留开头，截在一个字的边上。
    let long = "很长的原话😀".repeat(300);
    for (error, code) in [(format!(r#"{{"code":429,"message":"{long}"}}"#), 429), (format!(r#"{{"message":"{long}"}}"#), 0), (format!(r#"{{"code":"429","message":"{long}"}}"#), 429), (format!(r#"{{"inner":{{"code":500}},"message":"{long}"}}"#), 0)] {
        let (r, _) = feed(&[&format!("data: {{\"error\":{error}}}")]);
        assert_eq!(r.code, code, "{error}");
        assert!(r.error.len() > 1900 && long.starts_with(&r.error), "{}", r.error);
    }
    let (_, _, _, thought) = feed_raw(&[r#"data: {"choices":[{"delta":{"reasoning":"甲"}}]}"#, r#"data:{"choices":[{"delta":{"reasoning_text":"乙"}}]}"#]);
    assert_eq!(thought, "甲乙");
}

/// 照会话看得到的比：回答、思考、用量（没有的是 None）、说完了没有、到头了没有、错误原话。
fn verdict(lines: &[&str]) -> (String, String, Option<[u64; 4]>, bool, bool, String) {
    let (r, _, said, thought) = feed_raw(lines);
    (said, thought, r.usage_known.then_some([r.input, r.output, r.cache_read, r.cache_write]), r.finished, r.done, r.error)
}

#[test]
fn a_line_with_an_error_counts_for_nothing_but_the_error() {
    let before = r#"data: {"choices":[{"delta":{"reasoning_content":"想😀","content":"前面的😀"}}],"usage":{"prompt_tokens":5,"completion_tokens":1}}"#;
    let after = r#"data: {"choices":[{"delta":{"content":"后面的行不看"},"finish_reason":"stop"}],"usage":{"prompt_tokens":70}}"#;
    let choice = r#""choices":[{"finish_reason":"error","usage":{"prompt_tokens":90,"completion_tokens":9},"delta":{}}]"#;
    let usage = r#""usage":{"prompt_tokens":80,"completion_tokens":8,"cached_tokens":3}"#;
    let error = r#""error":{"code":502,"message":"上游断了\ud83d\ude00，结尾是中文"}"#;
    // 三样的先后随便怎么排：用量、`finish_reason` 都不认，留着前面那一行的用量；到此为止，后面的行不看。
    for [a, b, c] in [[choice, usage, error], [choice, error, usage], [usage, choice, error], [usage, error, choice], [error, choice, usage], [error, usage, choice]] {
        let line = format!("data: {{\"id\":\"x\",{a},{b},{c}}}");
        let want = ("前面的😀".into(), "想😀".into(), Some([5, 1, 0, 0]), false, true, "上游断了😀，结尾是中文".into());
        assert_eq!(verdict(&[before, &line, after, "data: [DONE]"]), want, "{line}");
        assert_eq!(verdict(&[&line]), (String::new(), String::new(), None, false, true, "上游断了😀，结尾是中文".into()), "{line}");
    }
    // 排在错误后面的字不认；排在前面的已经写进日志、交给界面了，收不回来。
    let said = r#""choices":[{"delta":{"content":"同一行的😀"}}]"#;
    assert_eq!(verdict(&[&format!("data: {{{error},{said}}}")]).0, "");
    assert_eq!(verdict(&[&format!("data: {{{said},{error}}}")]).0, "同一行的😀");
}

#[test]
fn a_last_line_without_a_line_break_counts_like_any_other() {
    // 对方说完就关连接，最后一行后面没有换行：用量、说完了照认；报错的照样只认错误。
    let fine = r#"data: {"choices":[{"delta":{"content":"答😀"},"finish_reason":"stop"}],"usage":{"prompt_tokens":6,"completion_tokens":2}}"#;
    let bad = r#"data: {"choices":[{"delta":{},"finish_reason":"error"}],"usage":{"prompt_tokens":6},"error":{"message":"断了😀"}}"#;
    for size in [1, 2, 3, 7, 64, usize::MAX] {
        for (line, want) in [(fine, (6, 2, true, true, false, "")), (bad, (0, 0, false, false, true, "断了😀"))] {
            let (mut r, mut sse, mut tmp) = (Reply::default(), Sse::default(), String::new());
            for b in line.as_bytes().chunks(size) {
                sse.feed(&mut r, b, &mut tmp, &mut |_, _| ());
            }
            assert_eq!((r.input, r.output, r.usage_known, r.finished, r.done, &r.error[..]), want, "块长 {size}");
        }
    }
}

#[test]
fn an_empty_error_is_no_error() {
    let rest = r#""choices":[{"delta":{"content":"答😀"},"finish_reason":"stop"}],"usage":{"prompt_tokens":6}"#;
    let fine = ("答😀".to_owned(), String::new(), Some([6, 0, 0, 0]), true, false, String::new());
    for empty in ["null", "false", "0", "-0", "0.0", "0e5", r#""""#, "[]", "[ ]", "{}", "{ }"] {
        for line in [format!("data: {{\"error\":{empty},{rest}}}"), format!("data: {{{rest},\"error\":{empty}}}")] {
            assert_eq!(verdict(&[&line]), fine, "{line}");
        }
    }
    // 有东西的都算；没有写原因的，原话就是这个值的原文。
    for (value, said) in [
        ("true", "true"),
        ("7", "7"),
        ("0.5", "0.5"),
        (r#"" ""#, r#"" ""#),
        (r#""忙😀""#, "忙😀"),
        ("[0]", "[0]"),
        (r#"{"message":""}"#, r#"{"message":""}"#),
        (r#"{"message":null}"#, r#"{"message":null}"#),
        (r#"{"message":"忙😀"}"#, "忙😀"),
    ] {
        let line = format!("data: {{{rest},\"error\":{value}}}");
        assert_eq!(verdict(&[&line]), ("答😀".into(), String::new(), None, false, true, said.into()), "{line}");
    }
}

#[test]
fn a_usage_without_a_prompt_count_is_not_a_usage() {
    let before = r#"data: {"usage":{"prompt_tokens":5,"completion_tokens":1,"cached_tokens":2}}"#;
    // choice 里的那一份不成：前面收到的留着；同一行顶层有好的就用顶层的，先后都一样。
    for bad in ["null", "5", r#""字""#, "[]", "{}", "false", r#"[{"prompt_tokens":9}]"#, r#"{"completion_tokens":9}"#, r#"{"x":{"prompt_tokens":9}}"#, r#"{"prompt_tokens":null,"completion_tokens":9}"#, r#"{"prompt_tokens":"9"}"#, r#"{"prompt_tokens":-9}"#, r#"{"prompt_tokens":9.0}"#] {
        let choice = format!(r#""choices":[{{"delta":{{}},"usage":{bad}}}]"#);
        let top = r#""usage":{"prompt_tokens":70,"completion_tokens":7}"#;
        for (line, want) in [
            (format!("data: {{{choice}}}"), [5, 1, 2, 0]),
            (format!("data: {{{choice},\"usage\":{bad}}}"), [5, 1, 2, 0]),
            (format!("data: {{{choice},{top}}}"), [70, 7, 0, 0]),
            (format!("data: {{{top},{choice}}}"), [70, 7, 0, 0]),
        ] {
            assert_eq!(verdict(&[before, &line]).2, Some(want), "{line}");
        }
    }
    // 是 0 的算；两处都好的取 choice 里的，先后都一样。
    let (choice, top) = (r#""choices":[{"usage":{"prompt_tokens":0}}]"#, r#""usage":{"prompt_tokens":70,"completion_tokens":7}"#);
    for line in [format!("data: {{{choice},{top}}}"), format!("data: {{{top},{choice}}}")] {
        assert_eq!(verdict(&[before, &line]).2, Some([0; 4]), "{line}");
    }
}

#[test]
fn only_a_string_counts_as_the_thought() {
    // 几种叫法的思考只认头一个不空的字符串：排在前面的 null、数、空串不算。
    for (delta, want) in [
        (r#""reasoning_content":null,"reasoning":"想一想😀""#, "想一想😀"),
        (r#""reasoning":"想一想😀","reasoning_content":null"#, "想一想😀"),
        (r#""reasoning_content":null,"reasoning_text":"中文""#, "中文"),
        (r#""reasoning":null,"reasoning_content":"中文😀""#, "中文😀"),
        (r#""reasoning_text":7,"reasoning":"后来的""#, "后来的"),
        (r#""reasoning_content":"","reasoning":"真的思考😀""#, "真的思考😀"),
        (r#""reasoning_text":"","reasoning":"","reasoning_content":"中文""#, "中文"),
        (r#""reasoning_content":"头一个","reasoning":"第二个😀""#, "头一个"),
        (r#""reasoning":"第二种😀","reasoning_content":"头一种""#, "第二种😀"),
    ] {
        let line = format!(r#"data: {{"choices":[{{"delta":{{{delta},"content":"答"}}}}]}}"#);
        let (_, _, said, thought) = feed_raw(&[&line]);
        assert_eq!((said.as_str(), thought.as_str()), ("答", want), "{delta}");
    }
}

/// 拒答的话写在 `refusal` 里，当回答：它是给人看的，这条回答也因此不是空的。
#[test]
fn a_refusal_is_what_the_model_says() {
    let line = |delta: &str, end: &str| format!(r#"data: {{"choices":[{{"delta":{{{delta}}},"finish_reason":{end}}}]}}"#);
    let (a, b) = (line(r#""role":"assistant","content":null,"refusal":"这个我帮不了，""#, "null"), line(r#""refusal":"抱歉😀""#, "null"));
    assert_eq!(verdict(&[&a, &b, &line("", r#""stop""#)]), ("这个我帮不了，抱歉😀".into(), String::new(), None, true, false, String::new()));
    // 平常每一段都带着 null 的不算；顶层、别处的同名键不看。
    let c = r#"data: {"refusal":"不看","choices":[{"refusal":"不看","delta":{"content":"答😀","refusal":null}},{"delta":{"refusal":"不看"}}]}"#;
    assert_eq!(verdict(&[c]).0, "答😀");
}
