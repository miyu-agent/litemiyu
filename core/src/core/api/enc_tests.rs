use super::*;
use crate::net::http;
use crate::base::json::Raw;
use crate::core::api::chat::*;

/// 一行数一遍，再照几种块长、几种发送缓冲的大小各写一遍：写出来的都一样，长度和数的一样。
fn wire(line: &str, vision: bool) -> (String, Meta) {
    // 图写成的文字在索引里不算数，读日志的时候另认（`Log::walk`）。
    let kind = if line.starts_with(r#"{"k":"described""#) { log::SIGHT } else { log::kind_of(line.as_bytes()) };
    let src = line.as_bytes();
    let mut first: Option<(Vec<u8>, Option<Meta>)> = None;
    for (block, room) in [(src.len().max(1), 1 << 16), (1, LIT + 2), (2, LIT + 30), (3, 4096), (7, LIT + 2), (61, LIT + 200), (4096, 8192)] {
        let mut meter = Enc::meter(vision);
        meter.start(kind);
        src.chunks(block).for_each(|b| meter.feed(b));
        let m = meter.end();
        let mut all = Vec::new();
        // `end` 不经这里写：拼请求的一方照 `n` 出那句固定的话。
        if let Some(m) = m.as_ref().filter(|_| kind != log::END) {
            let mut enc = Enc::new(kind, vision, false, m.flags);
            let mut out = Vec::with_capacity(room);
            let (room, mut reads) = (out.capacity(), 0);
            while !enc.done() {
                let at = (enc.pos() as usize).min(src.len());
                enc.encode(&src[at..(at + block).min(src.len())], &mut out);
                assert_eq!(out.capacity(), room, "发送缓冲不许变长");
                if http::room(&out) <= LIT {
                    all.append(&mut out);
                }
                reads += 1;
                assert!(reads < 100_000 + 4 * src.len(), "走不完：{line}");
            }
            all.append(&mut out);
            assert_eq!((all.len() as u32, enc.len()), (m.enc, m.enc), "块长 {block}：{line}");
        }
        let got = (all, m);
        assert_eq!(first.get_or_insert_with(|| got.clone()), &got, "块长 {block}、缓冲 {room}：{line}");
    }
    let (out, m) = first.unwrap();
    (String::from_utf8(out).unwrap(), m.unwrap_or_default())
}

/// 图写成的文字：两头套上标签，名字原样写在开头的那个里，末尾一定有一个换行。缺了哪一格、写坏了的，读得出多少算多少。
#[test]
fn the_words_for_a_picture_are_wrapped_in_tags() {
    let row = |rest: &str| format!(r#"{{"k":"described","blob":"ab",{rest},"usage":{{"input":1,"output":2,"text":"不是它"}},"at":1}}"#);
    let long = r#"字\n\\\"\ud83d\ude00"#.repeat(700);
    for (line, want) in [
        (row(r#""name":"图\\片 \"2\"😀","model":"b/乙","text":"一只猫""#), r#"<image-description name=\"图\\片 \"2\"😀\">\n一只猫\n</image-description>\n"#.to_owned()),
        (row(&format!(r#""name":"{long}","text":"{long}\n""#)), format!(r#"<image-description name=\"{long}\">\n{long}\n</image-description>\n"#)),
        (row(r#""model":"x/y","text":"旧版写的，结尾是反斜杠和 n：\\n""#), r"<image-description>\n旧版写的，结尾是反斜杠和 n：\\n\n</image-description>\n".into()),
        (row(r#""text":"先写字","name":"后写名字","text":"又一遍""#), r"<image-description>\n先写字\n</image-description>\n".into()),
        (row(r#""name":["不是字"],"text":"字""#), r"<image-description>\n字\n</image-description>\n".into()),
        (row(r#""model":"m","text":{"a":"b"}"#), String::new()),
        (r#"{"k":"described"}"#.into(), String::new()),
    ] {
        for vision in [false, true] {
            let (sent, m) = wire(&line, vision);
            assert_eq!((sent.as_str(), m.flags, m.n), (want.as_str(), if want.is_empty() { 0 } else { NL }, 0), "{line}");
        }
    }
}

/// 改成一块一块编以前的写法（整行在内存里，先切出几段再接起来），留在这里当对照。回答的消息里它定死先出回答、
/// 再出思考、调用；现在照行里的先后出，别的一个字节不差。
/// 外面改写过的行：`calls` 数组里的每一项都算一个调用，不是对象的也算（请求里各出一个空的调用）；`calls` 不是数组
/// 就没有调用。索引里记的个数和请求里出的个数一样，界面照索引里的数画步骤。
#[test]
fn every_item_of_calls_is_a_call_whatever_it_is() {
    let obj = r#"{"id":"甲","name":"shell","args":"{\"command\":\"ls 目录😀\"}"}"#;
    for (calls, want) in [
        (format!("[7,[],{obj}]"), 3),
        (format!(r#"[{obj},"字符串，结尾是宽字符，",null,{obj},true]"#), 5),
        (format!("[[{obj}],{{}}]"), 2),
        (format!(r#"{{"甲":{obj}}}"#), 0),
        ("7".to_string(), 0),
    ] {
        let line = format!(r#"{{"k":"assistant","text":"说一句，结尾是中文","calls":{calls},"at":3000}}"#);
        let (sent, m) = wire(&line, false);
        assert_eq!((m.n, sent.matches(r#","type":"function","function":{"name":"#).count()), (want, want as usize), "{line}\n{sent}");
    }
}

fn old_encode(kind: u8, line: &str, vision: bool) -> (String, Meta) {
    let mut m = Meta::default();
    let mut out = String::new();
    let Some(root) = json::root(line) else { return (out, m) };
    let ends_nl = |raw: &str| raw.ends_with('n') && raw[..raw.len() - 1].bytes().rev().take_while(|&c| c == b'\\').count() % 2 == 1;
    let lit = |b: &[u8]| core::str::from_utf8(b).unwrap().to_string();
    match kind {
        log::USER => {
            let mut last = "";
            root.fields(&mut |k, v| {
                if let ("context" | "text", Some(inner)) = (k, v.as_str_raw()) {
                    if !inner.is_empty() {
                        out.push_str(inner);
                        last = inner;
                    }
                }
            });
            if ends_nl(last) {
                m.flags |= NL;
            }
        }
        log::END => {
            let reason = json::get(line, &["reason"]).and_then(Raw::as_str_raw).unwrap_or("");
            if let Some(i) = prompt::ENDINGS.lines().position(|e| e == reason) {
                (m.n, m.flags, m.enc) = (i as u16 + 1, NL, prompt::ended(i).len() as u32);
            }
            return (out, m);
        }
        log::ASSISTANT => {
            let (mut text, mut reasoning, mut calls) = (None, None, None);
            root.fields(&mut |k, v| match k {
                "text" => text = Some(v),
                "reasoning" => reasoning = Some(v),
                "calls" => calls = Some(v),
                _ => {}
            });
            out += "{\"role\":\"assistant\",\"content\":";
            out += text.map_or("null", |t| t.0);
            if let Some(r) = reasoning {
                out += &lit(REASONING_KEY);
                out += r.0;
            }
            if let Some(c) = calls {
                out += &lit(CALLS_OPEN);
                c.each(&mut |call| {
                    let (mut id, mut name, mut args) = (None, None, None);
                    call.fields(&mut |k, v| match k {
                        "id" => id = Some(v),
                        "name" => name = Some(v),
                        "args" => args = Some(v),
                        _ => {}
                    });
                    if m.n > 0 {
                        out.push(',');
                    }
                    out += &lit(CALL_ID);
                    out += id.map_or("\"\"", |v| v.0);
                    out += &lit(CALL_NAME);
                    out += name.map_or("\"\"", |v| v.0);
                    out += &lit(CALL_ARGS);
                    out += args.map_or("\"{}\"", |v| v.0);
                    out += &lit(CALL_CLOSE);
                    m.n += 1;
                });
                out.push(']');
            }
            out.push('}');
        }
        log::TOOL => {
            let (mut id, mut output, mut images) = (None, "", 0u32);
            root.fields(&mut |k, v| match k {
                "id" => id = Some(v),
                "output" => output = v.as_str_raw().unwrap_or(""),
                "images" => v.each(&mut |_| images += 1),
                _ => {}
            });
            out += "{\"role\":\"tool\",\"tool_call_id\":";
            out += id.map_or("\"\"", |v| v.0);
            out += ",\"content\":\"";
            if images > 0 {
                m.flags |= HAS_IMG;
            }
            out += output;
            if images > 0 && !vision {
                let mut nl = output.is_empty() || ends_nl(output);
                for _ in 0..images {
                    if !nl {
                        out += "\\n";
                    }
                    out += prompt::IMAGE_OMITTED_RAW;
                    nl = false;
                }
            } else if output.is_empty() {
                out += if images > 0 { prompt::ATTACHMENTS_ONLY_RAW } else { prompt::NO_OUTPUT_RAW };
            }
            out += "\"}";
        }
        _ => {}
    }
    m.enc = out.len() as u32;
    (out, m)
}

#[test]
fn every_line_encodes_as_it_did_when_whole_lines_were_read() {
    // 长的值：比哪一种块长、哪一种发送缓冲都长，里面多字节的字、转义、成对的代理轮着落在块的边界上。
    let long = r#"中文\"引号\"和\\反斜杠\\，表情\ud83d\ude00😀，换行\n"#.repeat(40);
    let args = r#"{\"command\":\"echo 中文😀 \\\"引号\\\" \\\\ \ud83d\ude00\"}"#.repeat(30);
    let lines = [
        // 自己写的几种样子：只有回答、思考在回答前面、只有思考和调用、什么字都没有。
        format!(r#"{{"k":"assistant","text":"{long}","usage":{{"input":1}},"model":"m","ms":1,"at":2}}"#),
        format!(r#"{{"k":"assistant","reasoning":"{long}想","text":"答{long}","calls":[{{"id":"c1","name":"shell","args":"{args}"}},{{"id":"c2","name":"view","args":"{{}}"}}],"usage":{{"input":1,"output":2}},"model":"m","first":3,"ms":4,"at":5}}"#),
        format!(r#"{{"k":"assistant","reasoning":"{long}","calls":[{{"id":"c1","name":"shell","args":"{args}"}}],"usage":{{"input":1}},"at":5}}"#),
        r#"{"k":"assistant","reasoning":"想","text":"答","at":5}"#.to_string(),
        r#"{"k":"assistant","usage":{"input":1},"model":"m","ms":1,"at":2}"#.to_string(),
        // 只有空白的字（照 `char::is_whitespace`：原文的、转义的、全角的都算）、空的思考；空白后面跟着一个字的。
        format!(r#"{{"k":"assistant","reasoning":"","text":"\n\n \t\r\f\u3000\u00a0　 \u2028{}","calls":[{{"id":"c1","name":"shell","args":"{{}}"}}],"at":2}}"#, " ".repeat(9000)),
        format!(r#"{{"k":"assistant","text":"{} \n中文😀","at":2}}"#, " ".repeat(9000)),
        r#"{"k":"assistant","reasoning":" ","text":"\u0008","at":2}"#.to_string(),
        r#"{"k":"assistant","text":"\ud83d\ude00","at":2}"#.to_string(),
        format!(r#"{{"k":"user","context":"<env/>\n","text":"{long}","at":1}}"#),
        format!(r#"{{"k":"user","text":"{long}结尾是中文","at":1}}"#),
        format!(r#"{{"k":"tool","id":"c1","name":"shell","ok":true,"output":"{long}","at":1}}"#),
        format!(r#"{{"k":"tool","id":"c1","name":"view","ok":true,"output":"{long}字","images":[{{"path":"/a.png","type":"image/png","size":3}},{{"path":"/b.png"}},{{}}],"at":1}}"#),
        r#"{"k":"tool","id":"c1","name":"view","ok":true,"output":"","images":[{"path":"/a.png"}],"at":1}"#.to_string(),
        r#"{"k":"tool","id":"c1","name":"shell","ok":false,"output":"","at":1}"#.to_string(),
        // 被打断的（旧版每一行都写这一格）。
        r#"{"k":"tool","id":"c1","name":"shell","ok":false,"output":"打断了，\"cancelled\":true😀","cancelled":true,"at":1}"#.to_string(),
        r#"{"k":"tool","id":"c1","name":"shell","ok":false,"cancelled":false,"output":"\"cancelled\":true😀","at":1}"#.to_string(),
        r#"{"k":"tool","id":"c1","name":"shell","ok":false,"output":{"cancelled":true},"at":1}"#.to_string(),
        r#"{"k":"tool","id":"c1","name":"shell","ok":true,"output":"起来了","job":"j1","title":"看着😀","at":1}"#.to_string(),
        r#"{"k":"tool","id":"c1","name":"shell","ok":true,"job":"j65535","output":"起来了"}"#.to_string(),
        r#"{"k":"tool","id":"w1","name":"schedule_wakeup","ok":true,"output":"Next😀","woke":"t1","at":1}"#.to_string(),
        r#"{"k":"tool","id":"w1","name":"schedule_wakeup","ok":true,"output":"Wakeup cancelled.","woke":"","at":1}"#.to_string(),
        r#"{"k":"user","text":"<scheduled-task>","woke":"t12","at":1}"#.to_string(),
        r#"{"k":"user","text":"<scheduled-task>😀","woke":"t3","reason":"stopped","at":1}"#.to_string(),
        // 开循环的那一句算人说的，`typed` 在前在后都一样；后面的每一次照到点的。
        r#"{"k":"user","context":"<env/>\n","text":"<loop-wakeup>\n看😀\n</loop-wakeup>\n","typed":"/loop 看😀","woke":"t12","pace":"dynamic","at":1}"#.to_string(),
        r#"{"k":"user","text":"<loop-wakeup>","woke":"t12","pace":"dynamic","shown":"看","typed":"/loop 看","at":1}"#.to_string(),
        r#"{"k":"user","text":"<loop-wakeup>","woke":"t12","pace":"dynamic","at":1}"#.to_string(),
        r#"{"k":"user","text":"<scheduled-task>","woke":"t3","reason":"aborted","pace":"loop","at":1}"#.to_string(),
        r#"{"k":"tool","id":"c1","name":"shell","ok":true,"output":"起来了","job":"j65537"}"#.to_string(),
        r#"{"k":"tool","id":"c1","name":"shell","ok":true,"output":"起来了","job":"别的写法，很长很长很长"}"#.to_string(),
        r#"{"k":"user","text":"<command-ended>","job":"j12","title":"看着😀","reason":"exited","exit":0,"ms":1}"#.to_string(),
        // 自己开了一回合的回报带着事实：两样都记，哪个写在前面都行。
        r#"{"k":"user","context":"You run in TestHost 1.\n<env time=\"\" cwd=\"/中文😀\"/>\n","text":"<command-ended>","job":"j1023"}"#.to_string(),
        r#"{"k":"user","context":"Need the result of a subagent? 😀\n\nBefore doing a job by hand: 看\n","text":"<command-ended>","job":"j1023"}"#.to_string(),
        r#"{"k":"user","job":"j3","text":"<command-ended>","context":"<model name=\"模型\"/>"}"#.to_string(),
        r#"{"k":"user","context":"<session id=\"1\"/>","text":"<command-ended>","job":"j1024"}"#.to_string(),
        r#"{"k":"end","reason":"error","error":"HTTP 500: 坏了😀","at":1}"#.to_string(),
        r#"{"k":"end","reason":"interrupted_and_more","at":1}"#.to_string(),
        r#"{"k":"end","at":1}"#.to_string(),
        r#"{"k":"model","upto":3,"text":"别的种类"}"#.to_string(),
        // 外面改写过的：键的先后不一样、缺这缺那、值不是该有的类型、到处是空白。
        format!(r#"{{"k":"assistant","calls":[{{"args":"{args}","name":"shell","id":"c1"}},{{"name":"view"}},{{"id":"c3","extra":[1,{{"id":"不是它"}}]}},7,[],{{"args":{{"a":[1,2]}},"id":"c6"}}],"reasoning":"{long}","text":"答{long}"}}"#),
        format!(r#"{{"k":"assistant","text":"答{long}","calls":[{{"name":"shell","args":"{args}","id":"c1"}}],"reasoning":"后想"}}"#),
        format!(r#"{{"k":"assistant","calls":[{{"id":"c1","name":"shell","args":"{args}"}}],"text":"答","model":"m"}}"#),
        r#"{"k":"assistant","calls":{"id":"不是数组"},"text":null,"reasoning":12.5e3}"#.to_string(),
        r#"{"k":"assistant","calls":[]}"#.to_string(),
        "{\"k\":\"assistant\" ,\n \"reasoning\" : \"想\" , \"text\" :\t\"答\" , \"calls\" : [ { \"id\" : \"a\" , \"name\" : \"x\" , \"args\" : \"{}\" } , { } ] }".to_string(),
        format!(r#"{{"k":"tool","images":[1,2],"output":"{long}","name":"view","id":"c9"}}"#),
        r#"{"k":"tool","output":{"不是":"字符串"},"id":["怪"]}"#.to_string(),
        r#"{"k":"tool","name":"shell"}"#.to_string(),
        r#"{"k":"user","text":["不是字符串"],"context":"","at":1}"#.to_string(),
        r#"{"k":"user","text":"结尾像换行其实不是\\n","at":1}"#.to_string(),
        r#"{"k":"user","text":"结尾是换行\\\n","at":1}"#.to_string(),
        r#"{"k":"user","context":"You run in 目录。","text":"看甲\n乙😀","pasted":[{"from":3,"to":10,"label":"[已粘贴 % 行]"}],"at":1}"#.to_string(),
    ];
    let mut lines = lines.to_vec();
    // 想拿一份真的会话日志来比：YUJIAN_TEST_LOG 指着它（日志里是别人的对话，不放进仓库）。
    if let Some(path) = std::env::var_os("YUJIAN_TEST_LOG") {
        lines.extend(std::fs::read_to_string(path).unwrap().lines().map(str::to_owned));
    }
    // 一条消息最外层的键和值（原文），照出现的先后。
    let keys = |msg: &str| {
        let mut all = Vec::new();
        json::root(msg).unwrap_or_else(|| panic!("{msg}")).fields(&mut |k, v| all.push((k.to_owned(), v.0.to_owned())));
        all
    };
    for line in &lines {
        assert!(json::valid(line), "{line}");
        let kind = log::kind_of(line.as_bytes());
        for vision in [false, true] {
            let (want, mut m) = old_encode(kind, line, vision);
            let (got, real) = wire(line, vision);
            if kind != log::ASSISTANT {
                // 工具结果另记四位，原来没有：没成功、是不是被打断的、是不是命令、是不是启动了后台命令。后台命令和定时的编号、动没动定时也是后来加的。
                if let Some(id) = json::get(line, &["woke"]) {
                    let n: Option<u16> = id.0.strip_prefix("\"t").and_then(|n| n.strip_suffix('"')?.parse().ok());
                    m.n = n.and_then(|n| n.checked_mul(if kind == log::USER { 64 } else { 1 })).unwrap_or(0);
                    m.flags |= if json::get(line, &["typed"]).is_some() { log::TYPED | log::LOOP } else if kind == log::USER { log::WOKE | log::GONE * json::get(line, &["reason"]).is_some() as u8 } else { log::TIMED };
                }
                m.flags |= log::TYPED * json::get(line, &["typed"]).is_some() as u8;
                if let Some(id) = json::get(line, &["job"]) {
                    let n: Option<u16> = id.0.strip_prefix("\"j").and_then(|n| n.strip_suffix('"')?.parse().ok());
                    m.n = n.and_then(|n| n.checked_mul(if kind == log::USER { 64 } else { 1 })).unwrap_or(0);
                    m.flags |= if kind == log::USER { log::WOKE | log::JOB } else { 0 };
                }
                if kind == log::USER {
                    // 环境事实有哪几样，也是。
                    let context = json::get(line, &["context"]).map(|c| { let mut s = String::new(); c.unescape_into(&mut s); s });
                    prompt::seen(&context.unwrap_or_default(), &mut |i, _| m.n |= 1 << (i % prompt::FACTS));
                    m.n |= log::PASTED * json::get(line, &["pasted"]).is_some() as u16 | log::PICTURED * json::get(line, &["images"]).is_some() as u16;
                }
                if kind == log::TOOL {
                    m.flags |= log::JOB * json::get(line, &["job"]).is_some() as u8;
                    let is = |k: &str, v: &str| json::get(line, &[k]).map(|r| r.0 == v);
                    m.flags |= log::CANCELLED * is("cancelled", "true").unwrap_or(false) as u8;
                    m.flags |= log::FAILED * !is("ok", "true").unwrap_or(true) as u8 | log::COMMAND * is("name", "\"shell\"").unwrap_or(false) as u8;
                }
                assert_eq!((got.as_str(), real), (want.as_str(), m), "{line}");
                continue;
            }
            // 回答的消息：和原来比只有最外层几个键的先后不一样。原来定死是回答、思考、调用；现在照行里的先后
            // （行里没有回答的，补的 `"content":null` 在最前面）。把两边的键排个序，逐字节相同。
            let (mut new, mut old) = (keys(&got), keys(&want));
            let mut order = vec!["role"];
            let mut seen = Vec::new();
            json::root(line).unwrap().fields(&mut |k, _| {
                let to = [("text", "content"), ("reasoning", "reasoning_content"), ("calls", "tool_calls")].iter().find(|p| p.0 == k);
                if let Some(to) = to.filter(|to| !seen.contains(&to.1)) {
                    seen.push(to.1);
                }
            });
            if !seen.contains(&"content") {
                order.push("content");
            }
            order.extend(seen);
            assert_eq!(new.iter().map(|k| k.0.as_str()).collect::<Vec<_>>(), order, "{line}");
            new.sort();
            old.sort();
            assert_eq!((new, got.len()), (old, want.len()), "{line}");
            // 这个记号是现在才记的，原来没有。
            m.flags |= real.flags & (NO_TEXT | log::THOUGHT | log::INKED);
            // 几个部件在哪也是：0 是思考末尾的引号，k 是第 k 个调用的开头。
            m.parts = real.parts.clone();
            assert!(m.parts.iter().all(|&(at, part)| line.as_bytes()[at as usize] == if part == 0 { b'"' } else { b'{' }), "{line}");
            assert_eq!(real, m, "{line}");
            assert_eq!(real.flags & NO_TEXT != 0, json::get(line, &["text"]).is_none(), "{line}");
            // 有思考、有字：和整行解出来再看的一样。
            let text = |k: &str| {
                let mut s = String::new();
                json::get(line, &[k]).is_some_and(|v| v.unescape_into(&mut s)).then_some(s)
            };
            assert_eq!(real.flags & log::THOUGHT != 0, text("reasoning").is_some_and(|s| !s.is_empty()), "{line}");
            assert_eq!(real.flags & log::INKED != 0, text("text").is_some_and(|s| !s.trim().is_empty()), "{line}");
        }
    }
    // 自己写的行：没有同时带思考和回答的，整条和原来逐字节相同；同时带的，只是这两个键换了位置。
    for i in [0, 2, 4] {
        assert_eq!(wire(&lines[i], false).0, old_encode(log::ASSISTANT, &lines[i], false).0, "第 {i} 条");
    }
    assert_eq!(wire(&lines[3], false).0, r#"{"role":"assistant","reasoning_content":"想","content":"答"}"#);
    assert_eq!(old_encode(log::ASSISTANT, &lines[3], false).0, r#"{"role":"assistant","content":"答","reasoning_content":"想"}"#);
    // 重名的键认头一个（原来认最后一个；自己写的行里没有重名的）。
    assert_eq!(
        wire(r#"{"k":"assistant","text":"甲","text":"乙","calls":[{"id":"a","id":"b","name":"x","args":"{}","args":"[]"}],"calls":[]}"#, false).0,
        r#"{"role":"assistant","content":"甲","tool_calls":[{"id":"a","type":"function","function":{"name":"x","arguments":"{}"}}]}"#
    );
    assert_eq!(wire(r#"{"k":"tool","id":"a","output":"甲","id":"b","output":"乙"}"#, false).0, r#"{"role":"tool","tool_call_id":"a","content":"甲"}"#);
}

#[test]
fn records_encode_as_they_always_did() {
    let mut v = Vec::new();
    log::user(&mut v, "<env/>\n", "第1轮：\"好\"", "");
    let (s, m) = wire(core::str::from_utf8(&v).unwrap(), false);
    assert_eq!(s, r#"<env/>\n第1轮：\"好\""#);
    assert_eq!(m.flags & NL, 0);
    log::user(&mut v, "", "结尾是换行😀\n", "");
    let (s, m) = wire(core::str::from_utf8(&v).unwrap(), false);
    assert_eq!(s, r"结尾是换行😀\n");
    assert_eq!(m.flags & NL, NL);

    let (s, m) = wire(
        r#"{"k":"assistant","reasoning":"想\n一想","calls":[{"id":"call_1","name":"shell","args":"{\"command\":\"ls\"}"}],"usage":{"input":1},"model":"m","ms":1,"at":2}"#,
        false,
    );
    assert_eq!(
        s,
        r#"{"role":"assistant","content":null,"reasoning_content":"想\n一想","tool_calls":[{"id":"call_1","type":"function","function":{"name":"shell","arguments":"{\"command\":\"ls\"}"}}]}"#
    );
    assert_eq!(m.n, 1);
    let (s, m) = wire(r#"{"k":"assistant","text":"好的","calls":[{"id":"a","name":"x","args":"{}"},{"id":"b","name":"y","args":"{}"}]}"#, false);
    assert_eq!(
        s,
        r#"{"role":"assistant","content":"好的","tool_calls":[{"id":"a","type":"function","function":{"name":"x","arguments":"{}"}},{"id":"b","type":"function","function":{"name":"y","arguments":"{}"}}]}"#
    );
    assert_eq!(m.n, 2);
    assert_eq!(wire(r#"{"k":"assistant","text":"好的😀","at":1}"#, false).0, r#"{"role":"assistant","content":"好的😀"}"#);

    assert_eq!(
        wire(r#"{"k":"tool","id":"call_1","name":"shell","ok":true,"output":"a\tb\n","at":1}"#, false).0,
        r#"{"role":"tool","tool_call_id":"call_1","content":"a\tb\n"}"#
    );
    assert_eq!(wire(r#"{"k":"tool","id":"c","name":"shell","ok":true,"output":""}"#, false).0, r#"{"role":"tool","tool_call_id":"c","content":"(no output)"}"#);
    let img = r#"{"k":"tool","id":"c","name":"view","ok":true,"output":"","images":[{"path":"/a.png","type":"image/png","size":3}]}"#;
    let (s, m) = wire(img, true);
    assert_eq!(s, r#"{"role":"tool","tool_call_id":"c","content":"The tool returned only images or files, in the next message.\n"}"#);
    assert_eq!(m.flags, HAS_IMG);
    assert_eq!(wire(img, false).0, r#"{"role":"tool","tool_call_id":"c","content":"An image was attached here, but this model cannot view images."}"#);
    let both = r#"{"k":"tool","id":"c","name":"view","ok":true,"output":"字","images":[{"path":"/a.png"},{"path":"/b.png"}]}"#;
    assert_eq!(
        wire(both, false).0,
        r#"{"role":"tool","tool_call_id":"c","content":"字\nAn image was attached here, but this model cannot view images.\nAn image was attached here, but this model cannot view images."}"#
    );

    let (_, m) = wire(r#"{"k":"end","reason":"interrupted","at":1}"#, false);
    assert_eq!((m.n, m.flags, m.enc as usize), (1, NL, prompt::ended(0).len()));
    let (_, m) = wire(r#"{"k":"end","reason":"completed","at":1}"#, false);
    assert_eq!(m, Meta::default());
    // 读不懂的行数不出来（建索引时到它为止）。
    assert_eq!(wire("{\"k\":\"user\",\"text\":\"半", false).1, Meta::default());
}

/// 思考写回它来的那一格；认不得的来路不带回。
#[test]
fn the_thought_goes_back_the_way_it_came() {
    let line = |kept: &str| format!(r#"{{"k":"assistant","reasoning":"想，结尾是中文😀","text":"答","calls":[{{"id":"c","name":"shell","args":"{{}}"}}]{kept},"usage":{{"input":1}},"at":1}}"#);
    for (kept, want) in [
        ("".to_owned(), "\"reasoning_content\":\"想，结尾是中文😀\","),
        (format!(",\"kept\":{}", KEPT[0]), "\"reasoning_content\":\"想，结尾是中文😀\","),
        (format!(",\"kept\":{}", KEPT[1]), "\"reasoning\":\"想，结尾是中文😀\","),
        (format!(",\"kept\":{}", KEPT[2]), ""),
        (r#","kept":{"family":"anthropic","blocks":[{"type":"thinking","signature":"很长很长很长很长很长很长很长很长很长"}]}"#.to_owned(), ""),
    ] {
        let (got, m) = wire(&line(&kept), false);
        assert_eq!(got, format!(r#"{{"role":"assistant",{want}"content":"答","tool_calls":[{{"id":"c","type":"function","function":{{"name":"shell","arguments":"{{}}"}}}}]}}"#), "{kept}");
        assert!(m.flags & log::THOUGHT != 0, "界面照样有这段思考");
    }
    // 排在前面的（外面改写过的行）、没有思考的。
    assert_eq!(wire(&format!(r#"{{"k":"assistant","kept":{},"text":"答","reasoning":"想"}}"#, KEPT[1]), false).0, r#"{"role":"assistant","content":"答","reasoning":"想"}"#);
    assert_eq!(wire(&format!(r#"{{"k":"assistant","kept":{},"text":"答"}}"#, KEPT[2]), false).0, r#"{"role":"assistant","content":"答"}"#);
}
