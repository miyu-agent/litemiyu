use super::*;
use crate::base::disk;
#[cfg(target_os = "linux")]
use crate::base::fsx;
use crate::base::fsx::test_dir;
use crate::base::opt::Back;
use crate::core::opt;
use crate::core::log::{CallRef, Cost, ImageRef, Usage};
use crate::testkit::{legal, paired};

fn build(name: &str, lines: &[Vec<u8>]) -> Log {
    let dir = test_dir(name);
    let mut log = Log::open(&dir.join("log.jsonl"), &mut Enc::meter(false)).unwrap();
    for l in lines {
        log.put_raw(l, &mut Enc::meter(false)).unwrap();
    }
    log
}

/// 请求体。同样的历史，写摘要的请求只在最后多一句 user 的指令，前后都一个字不差。
fn render(log: &Log, seen: usize, system: &str, vision: bool) -> String {
    let plain = sent(log, seen, system, vision, None);
    let (history, rest) = plain.split_at(plain.rfind(r#"],"tools":["#).unwrap());
    let (last, open) = (history.rfind(r#"{"role":""#), r#"{"role":"user","content":""#);
    // 人贴的图在的那条消息是一串内容，指令接在它最后一段字后面。
    let listed = last.is_some_and(|i| history[i..].contains("<image name="));
    let tail = if listed { r#""}]}"# } else { r#""}"# };
    let before = match last.map(|i| &history[i..]) {
        None => format!("{history}{open}"),
        Some(m) if listed => history[..history.len() - tail.len()].to_owned() + if m.ends_with(r#"\n"}]}"#) { "" } else { r"\n" },
        Some(m) if !m.starts_with(open) => format!("{history},{open}"),
        Some(m) => history[..history.len() - 2].to_owned() + if m.ends_with(r#"\n"}"#) || m.len() == open.len() + 2 { "" } else { r"\n" },
    };
    let [ask, more, end] = prompt::SUMMARIZE;
    for (asked, extra) in [("", String::new()), ("只留\"接口\"😀", more.to_owned() + r#"只留\"接口\"😀\n"#)] {
        assert_eq!(sent(log, seen, system, vision, Some(asked)), format!("{before}{ask}{extra}{end}{tail}{rest}"));
    }
    plain
}

fn sent(log: &Log, seen: usize, system: &str, vision: bool, sum: Option<&str>) -> String {
    sent_to(log, seen, &Route::to(String::new(), "供应商/模型😀", "", ""), system, vision, sum)
}

/// 用各种大小的读缓冲、发送缓冲把请求体吐出来，每一种都要和 `len()` 逐字节相等、内容相同。
fn sent_to(log: &Log, seen: usize, route: &Route, system: &str, vision: bool, sum: Option<&str>) -> String {
    let mut first: Option<Vec<u8>> = None;
    for (n, (io, room)) in [(8192, 8192), (16, api::LIT + 2), (17, api::LIT + 50), (61, 1000), (100, 300), (4096, 8192), (5, 200), (1 << 16, 1 << 16)].into_iter().enumerate() {
        let mut plan = Plan::new(log, seen, folded(log, io.max(12)), route, 0, &system.into(), vision, 0, sum, "s", &mut vec![0; io.max(12)]);
        let len = plan.len();
        let mut io = vec![0; io];
        let (mut all, mut out) = (Vec::new(), Vec::with_capacity(room));
        let room = out.capacity();
        let mut body = Body::new(&mut plan, log);
        assert_eq!(body.plan.len(), len);
        loop {
            // 一半的排法每次都换一个新的（一次 `drive` 一个）、只让它读几百个字节：读缓冲里留着的那一截不能当成还在。
            let stopped = |body: &Body| body.win.left == 0 || body.win.wait;
            if n % 2 == 1 || stopped(&body) {
                io.fill(0xFF);
                body = Body::new(body.plan, log);
                if n % 2 == 1 {
                    body.win.left = 100 * n;
                }
            }
            let more = body.fill(&mut io, &mut out);
            assert_eq!(out.capacity(), room, "发送缓冲不许变长");
            assert!(!more || stopped(&body) || http::room(&out) <= api::LIT, "没填满就回来了");
            all.append(&mut out);
            assert!(all.len() as u64 <= len);
            if !more {
                break;
            }
        }
        assert_eq!(all.len() as u64, len, "io={} room={room}: len() says {len}, fill() gave {}", io.len(), all.len());
        match &first {
            None => first = Some(all),
            Some(f) => assert!(f == &all, "io={} room={room} differs", io.len()),
        }
    }
    let text = String::from_utf8(first.unwrap()).unwrap();
    assert!(json::valid(&text), "{text}");
    // 给人看的那一份：没有图的一字不差，有图的只是少了图。
    let mut io = [0; 64];
    let mut plan = Plan::new(log, seen, folded(log, 64), route, 0, &system.into(), vision, 0, sum, "s", &mut io);
    let (bare, mut shown) = (!plan.sent(), Vec::new());
    plan.show(log, &mut io, &mut shown);
    let shown = String::from_utf8(shown).unwrap();
    assert!(json::valid(&shown), "{shown}");
    assert!(if bare { shown == text } else { shown.len() <= text.len() }, "{shown}\n{text}");
    text
}

/// 日志里最近一次压缩，数过多长了。
fn folded(log: &Log, io: usize) -> Option<Fold> {
    let mut io = vec![0; io];
    let old = Fold::at(log, log.entries().iter().rposition(|e| e.kind == log::COMPACT)?)?;
    let mut list = List::new(old);
    while tally(&mut list, log, &mut io).is_some() {}
    Some(Fold { len: list.made, ..old })
}

fn rec(f: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut v = Vec::new();
    f(&mut v);
    v
}

const USAGE: Usage = Usage { input: 1, output: 2, cache_read: 0, cache_write: 0, broke: false, cost: Cost { n: 0, unit: [0; 3] } };
/// 工具说明里的数能在配置里改以前，请求里 `tools` 的原文。
const TOOLS: &str = concat!(
    r#"[{"type":"function","function":{"name":"schedule_wakeup","description":"Continue this session after a delay.","parameters":{"type":"object","properties":{"delay_seconds":{"type":"integer","description":"At least 60."},"prompt":{"type":"string","description":"What to continue with."},"reason":{"type":"string","description":"Why this delay, one short sentence."},"stop":{"type":"boolean","description":"Cancel the pending wakeup."}}}}},"#,
    r#"{"type":"function","function":{"name":"shell","description":"Run a shell command. Each call starts in the working directory. Other tools: \"$TESTHOST_BIN\" tool list.","parameters":{"type":"object","properties":{"command":{"type":"string"},"description":{"type":"string","description":"Short title, a few words."},"timeout":{"type":"integer","description":"Milliseconds, up to 600000. Default 120000."},"run_in_background":{"type":"boolean","description":"Run in the background, up to 7200 seconds; reports when it ends."}},"required":["command","description"]}}},"#,
    r#"{"type":"function","function":{"name":"view","description":"View a file.","parameters":{"type":"object","properties":{"path":{"type":"string"},"offset":{"type":"integer","description":"First line to read, from 1."},"limit":{"type":"integer"}},"required":["path"]}}}]"#
);
const TAIL: &str = r#","stream":true,"stream_options":{"include_usage":true}}"#;

fn wrap(messages: &str, system: &str) -> String {
    let sys = if system.is_empty() { String::new() } else { format!(r#"{{"role":"system","content":"{system}"}}"#) };
    format!(r#"{{"model":"供应商/模型😀","messages":[{sys}{messages}],"tools":{TOOLS}{TAIL}"#)
}

/// 同一个请求，由看得了图的模型来收：只有 `view` 的说明不一样。
fn sees(body: &str) -> String {
    body.replace(VIEW, SEES)
}
const VIEW: &str = r#""description":"View a file.""#;
const SEES: &str = r#""description":"View a text or multimodal file.""#;

/// 工具说明里的三个数跟着配置变；一次请求数长度时用的是哪几个数，发完以前就一直是那几个。
#[test]
fn the_numbers_in_the_tool_texts_follow_the_settings_but_not_in_the_middle_of_a_request() {
    let log = build("body-told", &[rec(|v| log::user(v, "", "你好😀", ""))]);
    let said = |wake: u32, most: u32, usual: u32| {
        let tools = TOOLS.replace("At least 60.", &format!("At least {wake}."));
        tools.replace("up to 600000. Default 120000.", &format!("up to {most}. Default {usual}."))
    };
    let _back = Back;
    assert!(render(&log, 1, "", false).contains(&said(60, 600_000, 120_000)));
    let mut io = vec![0; 8192];
    let mut plan = Plan::new(&log, 1, None, &Route::to(String::new(), "m", "", ""), 0, &"".into(), false, 0, None, "s", &mut io);
    for (wake, most, usual, shown) in [(5, 90_000, 30_000, 30_000), (86_400, 1000, 86_400_000, 1000)] {
        opt::WAKEUP_MIN_S.set(wake);
        opt::TIMEOUT_MAX_MS.set(most);
        opt::TIMEOUT_MS.set(usual);
        assert!(render(&log, 1, "", false).contains(&said(wake, most, shown)), "{wake} {most} {usual}");
    }
    let (len, mut out) = (plan.len(), Vec::with_capacity(8192));
    while Body::new(&mut plan, &log).fill(&mut io, &mut out) {}
    assert_eq!(out.len() as u64, len);
    assert!(String::from_utf8(out).unwrap().contains(&said(60, 600_000, 120_000)));
}

#[test]
fn a_whole_turn_with_chinese_and_emoji() {
    let lines = vec![
        rec(|v| log::user(v, "<env cwd=\"/工作\"/>\n", "画一只鹈鹕😀", "")),
        rec(|v| {
            log::assistant(v, b"", r"想\n一想😀".as_bytes(), &[CallRef { id: "call_1", name: "shell", args_raw: r#"{\"command\":\"echo 中文😀\"}"#.as_bytes() }], &USAGE, "m", Some(5), 9)
        }),
        rec(|v| log::tool(v, "call_1", "shell", true, "中文😀\n", None, "")),
        rec(|v| log::assistant(v, "画好了，结尾是表情😀".as_bytes(), b"", &[], &USAGE, "m", None, 9)),
        rec(|v| log::end(v, "completed", None)),
        rec(|v| log::user(v, "", "再来一张，结尾是中文", "")),
    ];
    let log = build("body-turn", &lines);
    let want = concat!(
        r#"{"role":"user","content":"<env cwd=\"/工作\"/>\n画一只鹈鹕😀"},"#,
        r#"{"role":"assistant","content":null,"reasoning_content":"想\n一想😀","tool_calls":[{"id":"call_1","type":"function","function":{"name":"shell","arguments":"{\"command\":\"echo 中文😀\"}"}}]},"#,
        r#"{"role":"tool","tool_call_id":"call_1","content":"中文😀\n"},"#,
        r#"{"role":"assistant","content":"画好了，结尾是表情😀"},"#,
        r#"{"role":"user","content":"再来一张，结尾是中文"}"#
    );
    assert_eq!(render(&log, 6, "", false), wrap(want, ""));
    // 带 system 的；只编前一行的。
    let got = render(&log, 1, "你是工程师😀", false);
    assert_eq!(got, wrap(r#",{"role":"user","content":"<env cwd=\"/工作\"/>\n画一只鹈鹕😀"}"#, "你是工程师😀"));
    // 一行都没有的
    assert_eq!(render(&log, 0, "", false), wrap("", ""));
    // 长的系统提示（比哪一种缓冲都长，带要转义的字）：从配置里那一份一截一截转义，不另存一份。
    let long = "规则 \"一\"：\n\t别\\乱来😀\u{1}".repeat(300);
    let mut esc = Vec::new();
    json::esc_inner(&long, &mut esc);
    assert_eq!(render(&log, 0, &long, false), wrap("", std::str::from_utf8(&esc).unwrap()));
    // 追加时一块一块数出来的长度，和整行一次数的逐条相等。
    for (i, e) in log.entries().iter().enumerate() {
        let mut m = Enc::meter(false);
        m.start(e.kind);
        m.feed(&log.line(i));
        assert_eq!(e.enc, m.end().unwrap().enc);
    }
}

#[test]
fn unfinished_turns_and_adjacent_user_blocks_merge_into_one_message() {
    let lines = vec![
        rec(|v| log::user(v, "", "第一句", "")),
        rec(|v| log::end(v, "error", Some("HTTP 500"))),
        rec(|v| log::user(v, "", "第二句以换行结尾\n", "")),
        rec(|v| log::user(v, "", "第三句😀", "")),
        rec(|v| log::assistant(v, "半截".as_bytes(), b"", &[], &USAGE, "m", None, 9)),
        rec(|v| log::end(v, "interrupted", None)),
        rec(|v| log::end(v, "completed", None)),
        rec(|v| log::user(v, "", "第四句", "")),
        rec(|v| log::end(v, "aborted", None)),
    ];
    let log = build("body-merge", &lines);
    let want = concat!(
        r#"{"role":"user","content":"第一句\n<turn-ended reason=\"error\">This turn stopped on an error.</turn-ended>\n第二句以换行结尾\n第三句😀"},"#,
        r#"{"role":"assistant","content":"半截"},"#,
        r#"{"role":"user","content":"<turn-ended reason=\"interrupted\">The user interrupted this turn.</turn-ended>\n第四句\n<turn-ended reason=\"aborted\">TestHost stopped unexpectedly and this turn did not finish.</turn-ended>\n"}"#
    );
    assert_eq!(render(&log, 9, "", false), wrap(want, ""));
}

#[test]
fn calls_without_results_get_a_placeholder() {
    let two = [
        CallRef { id: "a", name: "shell", args_raw: b"{}" },
        CallRef { id: "b", name: "view", args_raw: b"{}" },
    ];
    let lines = vec![
        rec(|v| log::user(v, "", "做两件事", "")),
        rec(|v| log::assistant(v, b"", b"", &two, &USAGE, "m", None, 9)),
        rec(|v| log::tool(v, "b", "view", true, "有了", None, "")),
        rec(|v| log::end(v, "aborted", None)),
        rec(|v| log::user(v, "", "继续", "")),
        rec(|v| log::assistant(v, b"", b"", &two[..1], &USAGE, "m", None, 9)),
    ];
    let log = build("body-gap", &lines);
    let want = concat!(
        r#"{"role":"user","content":"做两件事"},"#,
        r#"{"role":"assistant","content":null,"tool_calls":[{"id":"a","type":"function","function":{"name":"shell","arguments":"{}"}},{"id":"b","type":"function","function":{"name":"view","arguments":"{}"}}]},"#,
        r#"{"role":"tool","tool_call_id":"b","content":"有了"},"#,
        r#"{"role":"tool","tool_call_id":"a","content":"This call has no recorded result. It may have been partly done.\n"},"#,
        r#"{"role":"user","content":"<turn-ended reason=\"aborted\">TestHost stopped unexpectedly and this turn did not finish.</turn-ended>\n继续"},"#,
        r#"{"role":"assistant","content":null,"tool_calls":[{"id":"a","type":"function","function":{"name":"shell","arguments":"{}"}}]},"#,
        r#"{"role":"tool","tool_call_id":"a","content":"This call has no recorded result. It may have been partly done.\n"}"#
    );
    assert_eq!(render(&log, 6, "", false), wrap(want, ""));
}

fn unb64(s: &str) -> Vec<u8> {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes() {
        let Some(v) = B64.iter().position(|&x| x == c) else { break };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

#[test]
fn images_stream_as_base64_after_the_tool_results() {
    let dir = test_dir("body-img");
    for size in [0usize, 1, 2, 3, 4, 5, 3071, 3072, 3073, 20_001] {
        let bytes: Vec<u8> = (0..size).map(|i| (i * 31 % 251) as u8).collect();
        let path = dir.join(format!("图{size}😀.png"));
        std::fs::write(&path, &bytes).unwrap();
        let p = path.to_str().unwrap();
        let gone = dir.join("没了.png");
        let lines = vec![
            rec(|v| log::user(v, "", "看图", "")),
            rec(|v| {
                log::assistant(v, b"", b"", &[CallRef { id: "a", name: "view", args_raw: b"{}" }, CallRef { id: "b", name: "view", args_raw: b"{}" }, CallRef { id: "c", name: "shell", args_raw: b"{}" }], &USAGE, "m", None, 9)
            }),
            rec(|v| log::tool(v, "a", "view", true, "", Some(&ImageRef { blob: "", path: p, mime: "image/png", size: size as u64, width: 3, height: 2 }), "")),
            rec(|v| log::tool(v, "b", "view", true, "", Some(&ImageRef { blob: "", path: gone.to_str().unwrap(), mime: "image/png", size: 9, width: 3, height: 2 }), "")),
            rec(|v| log::tool(v, "c", "shell", true, "字😀", None, "")),
            rec(|v| log::user(v, "", "看到了吗😀", "")),
        ];
        let log = build(&format!("body-img-{size}"), &lines);
        let got = render(&log, 6, "", true);
        let only = r#"{"role":"tool","tool_call_id":"a","content":"The tool returned only images or files, in the next message.\n"},{"role":"tool","tool_call_id":"b","content":"The tool returned only images or files, in the next message.\n"},{"role":"tool","tool_call_id":"c","content":"字😀"},"#;
        let open = r#"{"role":"user","content":[{"type":"text","text":"Images and files returned by the tool calls above.\n"},{"type":"image_url","image_url":{"url":"data:image/png;base64,"#;
        let close = r#""}},{"type":"text","text":"An image was attached here, but its file is no longer available."}]},{"role":"user","content":"看到了吗😀"}],"tools":"#;
        let at = got.find(open).unwrap_or_else(|| panic!("{got}"));
        assert!(got[..at].ends_with(only), "{got}");
        let data = &got[at + open.len()..];
        let end = data.find('"').unwrap();
        assert!(data[end..].starts_with(close), "{}", &data[end..]);
        assert_eq!(end, size.div_ceil(3) * 4);
        assert_eq!(unb64(&data[..end]), bytes, "size={size}");
        // 看不了图的模型：图换成占位的一句，没有另加的那条 user。
        let got = render(&log, 6, "", false);
        assert!(!got.contains("image_url"));
        assert!(got.contains(r#"{"role":"tool","tool_call_id":"a","content":"An image was attached here, but this model cannot view images."},"#), "{got}");
    }
}

/// 存着一份的发那一份，不管原来的文件还在不在、改成了什么；那一份没了、只剩半截的，原来的文件还在也不发。旧版记的那一行照样读得出来。
#[test]
fn a_kept_image_goes_out_whatever_became_of_the_file() {
    let dir = test_dir("body-img-kept");
    let (blob, lost, torn) = ("ab".repeat(32), "cd".repeat(32), "ef".repeat(32));
    std::fs::create_dir_all(dir.join("blobs/ab")).unwrap();
    std::fs::write(dir.join("blobs/ab").join(&blob), "存着的😀").unwrap();
    // 断电留下的半截。
    std::fs::create_dir_all(dir.join("blobs/ef")).unwrap();
    std::fs::write(dir.join("blobs/ef").join(&torn), "存着").unwrap();
    let now = dir.join("图.png");
    std::fs::write(&now, "后来改成的").unwrap();
    let now = now.to_str().unwrap();
    std::fs::create_dir_all(dir.join("sessions/x")).unwrap();
    let mut log = Log::open(&dir.join("sessions/x/log.jsonl"), &mut Enc::meter(false)).unwrap();
    let old = format!(r#"{{"k":"tool","id":"b","name":"view","ok":true,"output":"","images":[{{"blob":"{blob}","type":"image/png","name":"图.png","path":"/没有/图.png","width":3,"height":2}}],"at":1}}"#);
    for l in [
        rec(|v| log::user(v, "", "看图", "")),
        rec(|v| log::assistant(v, b"", b"", &["a", "b", "c", "d"].map(|id| CallRef { id, name: "view", args_raw: b"{}" }), &USAGE, "m", None, 9)),
        rec(|v| log::tool(v, "a", "view", true, "", Some(&ImageRef { blob: &blob, path: now, mime: "image/webp", size: 13, width: 3, height: 2 }), "")),
        (old + "\n").into_bytes(),
        rec(|v| log::tool(v, "c", "view", true, "", Some(&ImageRef { blob: &lost, path: now, mime: "image/png", size: 13, width: 3, height: 2 }), "")),
        rec(|v| log::tool(v, "d", "view", true, "", Some(&ImageRef { blob: &torn, path: now, mime: "image/png", size: 13, width: 3, height: 2 }), "")),
    ] {
        log.put_raw(&l, &mut Enc::meter(false)).unwrap();
    }
    let got = render(&log, 6, "", true);
    let one = |mime: &str| format!(r#"{{"type":"image_url","image_url":{{"url":"data:{mime};base64,5a2Y552A55qE8J+YgA=="}}}}"#);
    let gone = r#"{"type":"text","text":"An image was attached here, but its file is no longer available."}"#;
    let want = [&*one("image/webp"), &one("image/png"), gone, gone].join(",") + "]}";
    assert!(got.contains(&want), "{got}");
    // Responses 的一样，接在各自的结果里。
    drop(log);
    let route = Route::to(String::new(), "m", "high", "").responses(None);
    let log = Log::open(&dir.join("sessions/x/log.jsonl"), &mut Enc::by(&route.how())).unwrap();
    let got = sent_to(&log, log.len(), &route, "", true, None);
    let one = |mime: &str| format!(r#"{{"type":"input_image","image_url":"data:{mime};base64,5a2Y552A55qE8J+YgA=="}}]"#);
    assert!([one("image/webp"), one("image/png")].iter().all(|w| got.matches(w).count() == 1) && got.matches(prompt::IMAGE_GONE_RAW).count() == 2, "{got}");
}

#[test]
fn long_lines_and_two_sessions_sharing_the_read_buffer() {
    let big = "很长的一行😀".repeat(40_000);
    let lines_a = vec![rec(|v| log::user(v, "", &big, "")), rec(|v| log::tool(v, "x", "shell", true, &big, None, ""))];
    let lines_b = vec![rec(|v| log::user(v, "", "乙的话😀", "")), rec(|v| log::assistant(v, "乙的回答".as_bytes(), b"", &[], &USAGE, "m", None, 1))];
    let log_a = build("body-long-a", &lines_a);
    let log_b = build("body-long-b", &lines_b);
    let want_a = render(&log_a, 2, "", false);
    assert!(want_a.contains(&big));
    let want_b = render(&log_b, 2, "", false);
    // 两个会话轮流各吐一段，共用一块读缓冲。
    let mut io = vec![0; 1000];
    let mut pa = Plan::new(&log_a, 2, None, &Route::to(String::new(), "供应商/模型😀", "", ""), 0, &"".into(), false, 0, None, "s", &mut io);
    let mut pb = Plan::new(&log_b, 2, None, &Route::to(String::new(), "供应商/模型😀", "", ""), 0, &"".into(), false, 0, None, "s", &mut io);
    let (mut all_a, mut all_b) = (Vec::new(), Vec::new());
    let (mut out_a, mut out_b) = (Vec::with_capacity(1000), Vec::with_capacity(api::LIT + 3));
    let (mut more_a, mut more_b) = (true, true);
    while more_a || more_b {
        if more_a {
            more_a = Body::new(&mut pa, &log_a).fill(&mut io, &mut out_a);
            all_a.append(&mut out_a);
        }
        if more_b {
            more_b = Body::new(&mut pb, &log_b).fill(&mut io, &mut out_b);
            all_b.append(&mut out_b);
        }
    }
    assert!(all_a == want_a.as_bytes());
    assert_eq!(String::from_utf8(all_b).unwrap(), want_b);
}

/// 一条回答里该记下的几处（见 `log::Meta` 的 `parts`），整行解开来找：思考末尾的引号（排在最前面的才算）、每个调用的开头，
/// 离行首、离上一处至少 3072 字节的才记。
fn parts_of(line: &str) -> Vec<(u32, u16)> {
    let at = |v: json::Raw| v.0.as_ptr() as usize - line.as_ptr() as usize;
    let mut all = Vec::new();
    if let Some(r) = json::get(line, &["reasoning"]).filter(|r| line.starts_with("{\"k\":\"assistant\",\"reasoning\":\"") && r.0.len() > 2) {
        all.push((at(r) + r.0.len() - 1, 0));
    }
    if let Some(calls) = json::get(line, &["calls"]) {
        let mut k = 0;
        calls.each(&mut |c| {
            k += 1;
            all.push((at(c), k));
        });
    }
    let mut last = 0;
    all.retain(|p| p.0 >= last + 3072 && { last = p.0; true });
    all.into_iter().map(|p| (p.0 as u32, p.1)).collect()
}

/// 索引里第 `i` 行记下的几处。
fn noted(log: &Log, i: usize) -> Vec<(u32, u16)> {
    let mut all: Vec<_> = (0..=log.entries()[i].n).map(|part| log.part(i, part)).filter(|p| p.0 > 0).collect();
    all.dedup();
    all
}

#[test]
fn streamed_replies_land_in_the_log_with_the_right_lengths() {
    let dir = test_dir("body-stream");
    let mut log = Log::open(&dir.join("log.jsonl"), &mut Enc::meter(false)).unwrap();
    let call = |id: &str, name: &str, args: &str| {
        let mut c = api::Call::default();
        (c.id, c.name, c.args) = (id.into(), name.into(), args.as_bytes().to_vec());
        c
    };
    let long = "很长的思考😀".repeat(3000);
    let cases: Vec<(Vec<&str>, Vec<&str>, Vec<api::Call>)> = vec![
        (vec!["先想", r"\n再想😀"], vec!["回答", r"结尾是表情\ud83d", r"\ude00"], vec![]),
        (vec![], vec!["只有回答😀"], vec![]),
        // 只有空白的字，转义切在两段之间；空白后面才有字的。
        (vec![], vec![r"  \", r"n\u300", r"0", "\u{3000}\\t"], vec![call("w", "shell", "{}")]),
        (vec!["想"], vec![r"\n\u3000", "结尾是中文😀"], vec![]),
        (vec!["只有思考"], vec![], vec![call("c\"1", "shell", r#"{\"command\":\"echo 中文😀\"}"#)]),
        (vec![], vec![], vec![call("a", "view", "{}"), call("b", "shell", r#"{\"x\":1}"#), call("c", "view", "{}")]),
        (vec![&long, &long], vec![&long], vec![call("z", "shell", "{}")]),
        // 思考短、回答长；两个大的调用夹着小的。
        (vec!["想"], vec![&long], vec![call("z", "shell", "{}")]),
        (vec![&long], vec![], vec![call("a", "shell", &long), call("b", "view", "{}"), call("c", "shell", &long), call("d", "shell", &long[..3002])]),
        (vec![], vec![], vec![]),
    ];
    let mut most = 0;
    for ((thoughts, texts, calls), from) in cases.iter().flat_map(|c| [(c, 0u8), (c, 1), (c, 2)]) {
        // 没有思考的不记来路。
        let from = from * !thoughts.is_empty() as u8;
        let mut st = log.stream().unwrap();
        for t in thoughts {
            st.thought(t.as_bytes());
        }
        for t in texts {
            st.said(t.as_bytes());
        }
        // 回答开始以后才到的思考不进日志。
        if !texts.is_empty() {
            st.thought("迟到的思考".as_bytes());
        }
        assert_eq!(st.any(), !thoughts.is_empty() || !texts.is_empty());
        let refs: Vec<CallRef> = calls.iter().map(|c| CallRef { id: &c.id, name: &c.name, args_raw: &c.args }).collect();
        st.finish(&refs, chat::KEPT[from as usize], &USAGE, "供应商/模型", Some(3), 9);
        let m = chat::assistant_meta(&st, calls, from);
        log.commit(&st, m.clone());
        let i = log.len() - 1;
        let line = String::from_utf8(log.line(i)).unwrap();
        assert!(json::valid(&line) && line.starts_with("{\"k\":\"assistant\""), "{}", &line[..line.len().min(300)]);
        assert!(!line.contains("迟到"));
        let field = |k: &str| json::get(&line, &[k]).and_then(|v| v.as_str_raw()).unwrap_or("<none>").to_owned();
        assert_eq!(field("reasoning"), if thoughts.is_empty() { "<none>".to_owned() } else { thoughts.concat() });
        assert_eq!(field("text"), if texts.is_empty() { "<none>".to_owned() } else { texts.concat() });
        // 照字数算的长度和真编一遍的逐条相等。
        let mut real = Enc::meter(false);
        real.start(log::ASSISTANT);
        real.feed(line.as_bytes());
        assert_eq!(Some(m.clone()), real.end(), "{}", &line[..line.len().min(300)]);
        assert_eq!(m.flags & api::NO_TEXT != 0, texts.is_empty());
        let mut said = String::new();
        json::unescape(&texts.concat(), &mut said);
        assert_eq!((m.flags & log::THOUGHT != 0, m.flags & log::INKED != 0), (!thoughts.is_empty(), !said.trim().is_empty()));
        // 思考末尾、几个调用在哪（界面用），和整行解开来找的一样；重开以后查到的也一样。
        let want = parts_of(&line);
        assert_eq!((&m.parts, &noted(&log, i)), (&want, &want));
        assert_eq!(noted(&Log::peek(&dir.join("log.jsonl"), &mut Enc::meter(false)).unwrap(), i), want);
        most = most.max(want.len());
        assert_eq!(log.entries()[i].kind, log::ASSISTANT);
    }
    assert_eq!(most, 3, "思考末尾、第二个调用、第四个调用");
    // 一个字都没收到就丢掉的：什么都没写，后面照常追加。
    drop(log.stream().unwrap());
    log.put_raw(&rec(|v| log::user(v, "", "接着😀", "")), &mut Enc::meter(false)).unwrap();
    let n = log.len();
    render(&log, n, "", false);
    // 重开时一块一块数出来的，和写的时候记的逐条相等。
    let reopened = Log::peek(&dir.join("log.jsonl"), &mut Enc::meter(false)).unwrap();
    assert_eq!(reopened.len(), n);
    for i in 0..n {
        let (a, b) = (&log.entries()[i], &reopened.entries()[i]);
        assert_eq!((a.off, a.enc, a.n, a.kind, a.flags), (b.off, b.enc, b.n, b.kind, b.flags), "第 {i} 行");
    }
}

#[test]
fn the_effort_is_the_last_field_and_off_is_sent_as_none() {
    let log = build("body-effort", &[rec(|v| log::user(v, "", "你好，结尾是中文", ""))]);
    for (effort, want) in [("high", r#","reasoning_effort":"high"}"#), ("off", r#","reasoning_effort":"none"}"#), ("", r#"{"include_usage":true}}"#)] {
        let mut io = [0u8; 64];
        let mut plan = Plan::new(&log, 1, None, &Route::to(String::new(), "m", effort, ""), 0, &"".into(), false, 0, None, "s", &mut io);
        let len = plan.len();
        let mut body = Body::new(&mut plan, &log);
        let mut out = Vec::with_capacity(4096);
        while body.fill(&mut io, &mut out) {}
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.len() as u64, len);
        assert!(json::valid(&text) && text.ends_with(want), "{text}");
        assert_eq!(text.contains("reasoning_effort"), !effort.is_empty());
    }
}

/// 没有字也没有调用的回答不发，不管后面跟着的是什么：前后的话并在一条消息里。每一次请求都接着上一次的往后长。
#[test]
fn a_reply_without_words_or_calls_is_left_out_and_every_request_extends_the_one_before() {
    let think = |t: &str| rec(|v| log::assistant(v, b"", t.as_bytes(), &[], &USAGE, "m", None, 9));
    let one = [CallRef { id: "a", name: "shell", args_raw: b"{}" }];
    let lines = [
        rec(|v| log::user(v, "", "算😀", "")),
        think("甲"),
        think("乙"),
        rec(|v| log::assistant(v, "说到一半".as_bytes(), "丙".as_bytes(), &[], &USAGE, "m", None, 9)),
        rec(|v| log::user(v, "", "接着说", ",\"cut\":true")),
        think("丁"),
        rec(|v| log::assistant(v, b"", "戊".as_bytes(), &one, &USAGE, "m", None, 9)),
        rec(|v| log::tool(v, "a", "shell", true, "好", None, "")),
        // 一个字也算说了，只有空白的不算。
        rec(|v| log::assistant(v, br"\n \t", "己".as_bytes(), &[], &USAGE, "m", None, 9)),
        "坏了的一行".as_bytes().to_vec(),
        think("庚"),
        rec(|v| log::end(v, "error", Some("断了"))),
        rec(|v| log::user(v, "", "再来", "")),
        think("辛"),
        rec(|v| log::user(v, "", "换个说法，结尾是中文", "")),
        think("壬"),
    ];
    let path = test_dir("body-redone").join("log.jsonl");
    std::fs::write(&path, lines.iter().flat_map(|l| [&l[..], b"\n"].concat()).collect::<Vec<u8>>()).unwrap();
    let log = Log::peek(&path, &mut Enc::meter(false)).unwrap();
    let body = |seen: usize| {
        let all = render(&log, seen, "", false);
        all[all.find("\"messages\":[").unwrap() + 12..all.find("],\"tools\":").unwrap()].to_owned()
    };
    let user = |text: &str| format!(r#"{{"role":"user","content":"{text}"}}"#);
    let first = user("算😀");
    assert!([1, 2, 3].iter().all(|&n| body(n) == first));
    // 有字的不管后面有没有都发。
    let half = [&first, r#"{"role":"assistant","content":"说到一半","reasoning_content":"丙"}"#].join(",");
    assert_eq!(body(4), half);
    let second = [&half, &user("接着说")[..]].join(",");
    assert!([5, 6].iter().all(|&n| body(n) == second));
    let third = [&second, r#"{"role":"assistant","content":null,"reasoning_content":"戊","tool_calls":[{"id":"a","type":"function","function":{"name":"shell","arguments":"{}"}}]}"#, r#"{"role":"tool","tool_call_id":"a","content":"好"}"#].join(",");
    assert!([8, 9].iter().all(|&n| body(n) == third));
    // 坏的一行说一句，和没有那半截的时候在同一个地方。
    let note = r"<log-damaged>Line 10 of the session log is not a JSON object and was skipped.</log-damaged>\n";
    assert_eq!(body(10), [&third, &user(note)[..]].join(","));
    assert_eq!(body(11), body(10));
    // 回合在这里出错结束，人又说了话：都接在同一条消息里。
    let ended = prompt::ended(1);
    let fourth = [&third, &user(&[note, ended, "再来"].concat())[..]].join(",");
    assert_eq!(body(13), fourth);
    assert_eq!(body(14), fourth);
    let fifth = [&third, &user(&[note, ended, r"再来\n换个说法，结尾是中文"].concat())[..]].join(",");
    assert!([15, 16].iter().all(|&n| body(n) == fifth), "{}", body(15));
}

#[test]
fn a_bad_line_is_replaced_by_a_note_and_the_messages_around_it_still_pair_up() {
    let two = [CallRef { id: "a", name: "shell", args_raw: b"{}" }, CallRef { id: "b", name: "view", args_raw: b"{}" }];
    let lines = [
        rec(|v| log::user(v, "", "做两件事", "")),
        rec(|v| log::assistant(v, b"", b"", &two, &USAGE, "m", None, 9)),
        rec(|v| log::tool(v, "a", "shell", true, "甲", None, "")),
        rec(|v| log::tool(v, "b", "view", true, "乙", None, "")),
        rec(|v| log::assistant(v, "好了".as_bytes(), b"", &[], &USAGE, "m", None, 9)),
        rec(|v| log::end(v, "completed", None)),
        rec(|v| log::user(v, "", "继续，结尾是中文", "")),
    ];
    let path = test_dir("body-bad").join("log.jsonl");
    // 把第几行（从 1 数）换成坏行，剩下前 `keep` 行，拼出来的消息。
    let body = |bad: &[usize], keep: usize| {
        let mut text = Vec::new();
        for (i, l) in lines[..keep].iter().enumerate() {
            text.extend_from_slice(if bad.contains(&(i + 1)) { "这一行坏了，结尾是中文".as_bytes() } else { l });
            text.push(b'\n');
        }
        std::fs::write(&path, text).unwrap();
        let log = Log::peek(&path, &mut Enc::meter(false)).unwrap();
        let all = render(&log, log.len(), "", false);
        let (from, to) = (all.find("\"messages\":[").unwrap() + 12, all.find("],\"tools\":").unwrap());
        all[from..to].to_owned()
    };
    let note = |n: usize| format!(r"<log-damaged>Line {n} of the session log is not a JSON object and was skipped.</log-damaged>\n");
    let user = |text: &str| format!(r#"{{"role":"user","content":"{text}"}}"#);
    let calls = r#"{"role":"assistant","content":null,"tool_calls":[{"id":"a","type":"function","function":{"name":"shell","arguments":"{}"}},{"id":"b","type":"function","function":{"name":"view","arguments":"{}"}}]}"#;
    let (ta, tb) = (r#"{"role":"tool","tool_call_id":"a","content":"甲"}"#, r#"{"role":"tool","tool_call_id":"b","content":"乙"}"#);
    let gone = |id: &str| format!(r#"{{"role":"tool","tool_call_id":"{id}","content":"This call has no recorded result. It may have been partly done.\n"}}"#);
    let done = r#"{"role":"assistant","content":"好了"}"#;
    let next = user("继续，结尾是中文");
    assert_eq!(body(&[], 7), [&user("做两件事"), calls, ta, tb, done, &next].join(","));
    // 说话的那一行坏了：原地换成一句。
    assert_eq!(body(&[1], 7), [&user(&note(1)), calls, ta, tb, done, &next].join(","));
    assert_eq!(body(&[7], 7), [&user("做两件事"), calls, ta, tb, done, &user(&note(7))].join(","));
    // 带调用的回答坏了：它的工具结果没有调用领着，不发。
    assert_eq!(body(&[2], 7), [&user(&format!(r"做两件事\n{}", note(2))), done, &next].join(","));
    // 工具结果坏了：那个调用补上占位的结果；说明等这一串结果完了再说，不插在调用和结果中间。
    assert_eq!(body(&[3], 7), [&user("做两件事"), calls, tb, &gone("a"), &user(&note(3)), done, &next].join(","));
    assert_eq!(body(&[4], 7), [&user("做两件事"), calls, ta, &gone("b"), &user(&note(4)), done, &next].join(","));
    assert_eq!(body(&[3, 4], 7), [&user("做两件事"), calls, &gone("a"), &gone("b"), &user(&(note(3) + &note(4))), done, &next].join(","));
    // 结果后面的回答、结束记录坏了：说明和下一句话并在一条消息里。
    assert_eq!(body(&[5], 7), [&user("做两件事"), calls, ta, tb, &user(&(note(5) + "继续，结尾是中文"))].join(","));
    assert_eq!(body(&[6], 7), [&user("做两件事"), calls, ta, tb, done, &user(&(note(6) + "继续，结尾是中文"))].join(","));
    // 日志到坏行就完了（调用还等着结果）：先补结果，说明放在最后。
    assert_eq!(body(&[4], 4), [&user("做两件事"), calls, ta, &gone("b"), &user(&note(4))].join(","));
    assert_eq!(body(&[3], 3), [&user("做两件事"), calls, &gone("a"), &gone("b"), &user(&note(3))].join(","));
    // 好几行坏了，各说各的。
    assert_eq!(body(&[1, 3, 5, 6], 7), [&user(&note(1)), calls, tb, &gone("a"), &user(&(note(3) + &note(5) + &note(6) + "继续，结尾是中文"))].join(","));
    assert_eq!(body(&[1, 2, 3, 4, 5, 6, 7], 7), user(&(1..8).map(note).collect::<String>()));
}

#[test]
fn whichever_lines_are_bad_every_result_has_its_call_and_every_call_its_result() {
    for (k, steps) in [[1, 2, 1], [3, 1, 2]].into_iter().enumerate() {
        // 哪一行的回答、哪一行的结果、编号。
        let (mut lines, mut calls) = (vec![rec(|v| log::user(v, "", "做几件事", ""))], Vec::new());
        for (step, n) in steps.into_iter().enumerate() {
            let ids: Vec<String> = (0..n).map(|j| format!("调用{step}-{j}")).collect();
            let list: Vec<CallRef> = ids.iter().map(|id| CallRef { id, name: "shell", args_raw: b"{}" }).collect();
            let at = lines.len();
            lines.push(rec(|v| log::assistant(v, b"", b"", &list, &USAGE, "m", None, 9)));
            for id in &ids {
                calls.push((at, lines.len(), id.clone()));
                lines.push(rec(|v| log::tool(v, id, "shell", true, &format!("结果{id}😀"), None, "")));
            }
        }
        lines.push(rec(|v| log::user(v, "", "继续，结尾是中文", "")));
        let path = test_dir(&format!("body-bad-any-{k}")).join("log.jsonl");
        // 头尾两句话之间的每一行，好的、坏的，每一种搭配。
        for bad in (0..1u32 << (lines.len() - 2)).map(|b| b << 1) {
            let text: Vec<&[u8]> = lines.iter().enumerate().map(|(i, l)| if bad >> i & 1 == 1 { "坏了😀".as_bytes() } else { &l[..] }).collect();
            std::fs::write(&path, [&text.join(&b'\n')[..], b"\n"].concat()).unwrap();
            let log = Log::peek(&path, &mut Enc::meter(false)).unwrap();
            let all = render(&log, log.len(), "", false);
            assert!(paired(&all), "{bad:b} {all}");
            let route = Route::to(String::new(), "供应商/模型😀", "", "").responses(None);
            let items = sent_to(&Log::peek(&path, &mut Enc::by(&route.how())).unwrap(), log.len(), &route, "", false, None);
            assert!(paired(&items), "{bad:b} {items}");
            let route = Route::to(String::new(), "供应商/模型😀", "", "").anthropic();
            let blocks = sent_to(&Log::peek(&path, &mut Enc::by(&route.how())).unwrap(), log.len(), &route, "", false, None);
            let sent = |b: &str, own: &str, other: &str| (b.matches(own).count(), b.matches(other).count());
            assert!(paired(&blocks) && sent(&blocks, r#""content":"结果"#, prompt::NO_RESULT_RAW) == sent(&all, r#""content":"结果"#, prompt::NO_RESULT_RAW), "{bad:b} {blocks}");
            // 回答和结果都好的，发的是记下来的结果；只有结果坏了的，补一句。
            for (a, t, id) in &calls {
                let [a, t] = [a, t].map(|i| bad >> i & 1 == 0);
                let got = [format!("结果{id}😀"), "This call has no recorded result.".into()].map(|s| all.contains(&format!(r#""tool_call_id":"{id}","content":"{s}"#)));
                assert_eq!(got, [a && t, a && !t], "{bad:b} {id} {all}");
                let got = [format!("结果{id}😀"), "This call has no recorded result.".into()].map(|s| items.contains(&format!(r#""call_id":"{id}","output":"{s}"#)));
                assert_eq!(got, [a && t, a && !t], "{bad:b} {id} {items}");
            }
        }
    }
}

#[test]
fn a_log_that_shrinks_after_the_length_was_announced_is_padded_to_that_length() {
    // 长度已经在请求头里报出去了，之后日志被人截短、清空（读不到原来数过的那些字了）：出来的正文还是那么长，
    // 缺的拿空格补（请求多半会被拒，但连接不会卡在等不来的字节上）。
    let big = "很长的一行，结尾是表情😀".repeat(3000);
    for (n, keep) in [0u64, 9, 60, 20_011, 20_012, 20_013, 110_000].into_iter().enumerate() {
        let lines = vec![rec(|v| log::user(v, "", "头一句", "")), rec(|v| log::tool(v, "x", "shell", true, &big, None, "")), rec(|v| log::user(v, "", &big, ""))];
        let path = test_dir(&format!("body-shrunk-{n}")).join("log.jsonl");
        let mut log = Log::open(&path, &mut Enc::meter(false)).unwrap();
        for l in &lines {
            log.put_raw(l, &mut Enc::meter(false)).unwrap();
        }
        let whole = render(&log, 3, "系统提示", false);
        let mut io = vec![0; 4096];
        let mut plan = Plan::new(&log, 3, None, &Route::to(String::new(), "供应商/模型😀", "", ""), 0, &"系统提示".into(), false, 0, None, "s", &mut io);
        let len = plan.len();
        assert_eq!(len, whole.len() as u64);
        let (mut all, mut out) = (Vec::new(), Vec::with_capacity(1500));
        let mut cut = false;
        loop {
            let more = Body::new(&mut plan, &log).fill(&mut io, &mut out);
            all.append(&mut out);
            // 发出去一截以后才截短。
            if !cut && all.len() > 3000 {
                disk::wait();
                std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(keep).unwrap();
                cut = true;
            }
            if !more {
                break;
            }
        }
        assert_eq!(all.len() as u64, len, "keep={keep}");
        assert!(keep >= 110_000 || all.ends_with(b" ") || all.windows(8).any(|w| w == b"        "), "keep={keep}");
        assert!(all.starts_with(&whole.as_bytes()[..3000]));
    }
}

/// 填到第几次起日志读不了、第几次起又读得到的请求体。
struct Flaky<'a> {
    plan: &'a mut Plan,
    log: &'a Log,
    path: &'a std::path::Path,
    n: usize,
    bad: std::ops::Range<usize>,
}

impl BodySource for Flaky<'_> {
    fn fill(&mut self, io: &mut [u8], buf: &mut Vec<u8>) -> bool {
        if self.n == self.bad.start {
            disk::tests::spoil(&self.log.out());
        } else if self.n == self.bad.end {
            disk::tests::only_read(&self.log.out(), self.path, false);
        }
        self.n += 1;
        assert!(self.n < 100, "{:?}：停不下来", self.bad);
        Body::new(self.plan, self.log).fill(io, buf)
    }
}

/// 发到一行中间，有一会儿读不到（硬盘出错、别的程序正在重写它），已经拿空格补了一截，又读得到了：这一行余下的全是空格，不接着写，后面的几行
/// 照旧。经真的连接发：对面收到的正好是 `Content-Length` 说的那么多。
#[test]
fn a_line_that_can_be_read_again_after_padding_began_stays_padded() {
    use std::io::{Read, Write};
    let big = "很长的一行，结尾是表情😀".repeat(2000);
    let user = |text: &str| rec(|v| log::user(v, "", text, ""));
    let call = rec(|v| log::assistant(v, b"", b"", &[CallRef { id: "c", name: "shell", args_raw: b"{}" }], &USAGE, "m", None, 9));
    let shapes = [vec![user("头一句"), user(&big), user("后面一句，结尾是中文")], vec![user("头一句"), call, rec(|v| log::tool(v, "c", "shell", true, &big, None, "")), user("后面一句，结尾是中文")]];
    let mut met = 0;
    for (k, lines) in shapes.iter().enumerate() {
        let path = test_dir(&format!("body-back-{k}")).join("log.jsonl");
        let mut log = Log::open(&path, &mut Enc::meter(false)).unwrap();
        lines.iter().for_each(|l| log.put_raw(l, &mut Enc::meter(false)).unwrap());
        disk::wait();
        let whole = render(&log, lines.len(), "系统提示", false);
        for bad in (0..12).flat_map(|a| [1, 2, 5, 99].map(|n| a..a + n)) {
            let mut io = vec![0; 4096];
            let mut plan = Plan::new(&log, lines.len(), None, &Route::to(String::new(), "供应商/模型😀", "", ""), 0, &"系统提示".into(), false, 0, None, "s", &mut io);
            let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/v1", door.local_addr().unwrap());
            let heard = std::thread::spawn(move || {
                let (mut s, mut all) = (door.accept().unwrap().0, Vec::new());
                let (at, len) = loop {
                    let mut b = [0; 4096];
                    let n = s.read(&mut b).unwrap();
                    assert!(n > 0, "没有发完就断了");
                    all.extend_from_slice(&b[..n]);
                    let Some(at) = crate::base::fmt::find(&all, b"\r\n\r\n") else { continue };
                    let head = std::str::from_utf8(&all[..at]).unwrap();
                    let len: usize = head.split_once("Content-Length: ").unwrap().1.split("\r\n").next().unwrap().parse().unwrap();
                    if all.len() >= at + 4 + len {
                        break (at + 4, len);
                    }
                };
                s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").unwrap();
                s.read_to_end(&mut all).unwrap();
                (len, all.split_off(at))
            });
            let mut conn = http::Conn::open(&http::parse_url(&url).unwrap(), 1, Default::default()).unwrap();
            conn.request("/v1", "", plan.len(), 100);
            let mut body = Flaky { plan: &mut plan, log: &log, path: &path, n: 0, bad: bad.clone() };
            loop {
                match conn.drive(&mut io, &mut body, &mut |_| {}) {
                    http::Step::Pending => std::thread::yield_now(),
                    http::Step::Done => break,
                    http::Step::Failed => panic!("{k} {bad:?}：没有发成"),
                }
            }
            let fills = body.n;
            drop(conn);
            disk::tests::only_read(&log.out(), &path, false);
            let ((said, all), whole) = (heard.join().unwrap(), whole.as_bytes());
            assert_eq!((all.len(), said), (whole.len(), whole.len()), "{k} {bad:?}");
            // 和本来的不同的，都是补的空格；从补的头一个起到这一行的末尾，全是。
            let mut off = (0..all.len()).filter(|&i| all[i] != whole[i]).peekable();
            let end = crate::base::fmt::find(whole, big.as_bytes()).unwrap() + big.len();
            if let Some(&first) = off.peek().filter(|&&i| bad.start > 0 && i < end) {
                assert!(all[first..end].iter().all(|&b| b == b' '), "{k} {bad:?}：补了又接着写");
                met += (bad.end < fills && end - first > 8192) as i32;
            }
            assert!(off.all(|i| all[i] == b' '), "{k} {bad:?}");
            // 早就又读得到了的，后面的几行一字不差。
            let next = crate::base::fmt::find(whole, "后面一句".as_bytes()).unwrap();
            assert!(bad.end > 6 || all[next..] == whole[next..], "{k} {bad:?}");
        }
    }
    assert!(met > 20, "补到一半又读得到的要碰到：{met}");
}

#[test]
fn the_system_prompt_changing_while_the_body_goes_out_does_not_change_the_body() {
    // `/config` 退出后配置换成新的一份，而这个请求还没发完：从数长度到发完都要用开始时的那一份。
    let lines = vec![rec(|v| log::user(v, "", "头一句😀", ""))];
    let log = build("body-system-swapped", &lines);
    let old = "旧的系统提示，结尾是表情😀".repeat(400);
    let whole = render(&log, 1, &old, false);
    let mut io = vec![0; 4096];
    let mut system: Rc<str> = old.as_str().into();
    let mut plan = Plan::new(&log, 1, None, &Route::to(String::new(), "供应商/模型😀", "", ""), 0, &system, false, 0, None, "s", &mut io);
    let (mut all, mut out) = (Vec::new(), Vec::with_capacity(1000));
    loop {
        let more = Body::new(&mut plan, &log).fill(&mut io, &mut out);
        all.append(&mut out);
        system = "短".into();
        if !more {
            break;
        }
    }
    assert!(all == whole.as_bytes(), "{}", String::from_utf8_lossy(&all));
    assert_eq!(&*system, "短");
}

#[test]
fn every_line_keeps_its_parts_through_withdraw_bad_lines_and_outside_edits() {
    // 几个部件在哪照行号记：行号在一份索引里从来不变（撤回只改种类，坏行也占一项），重建索引时一起重建。
    let long = "先想😀".repeat(600);
    let late = |t: &str| format!(r#"{{"k":"assistant","reasoning":"{long}","text":"{t}"}}"#).into_bytes();
    let lines = vec![rec(|v| log::user(v, "", "头一句", "")), late("答一😀"), b"not json, ends in emoji \xf0\x9f\x98\x80".to_vec(), rec(|v| log::user(v, "", "第二句", "")), late("答二中文")];
    let path = test_dir("body-mids").join("log.jsonl");
    let mut log = Log::open(&path, &mut Enc::meter(false)).unwrap();
    for l in &lines {
        log.put_raw(l, &mut Enc::meter(false)).unwrap();
    }
    log.withdraw(1, &mut log::Pen::default(), &mut Enc::meter(false)).unwrap();
    log.put_raw(&late("撤回以后的回答😀"), &mut Enc::meter(false)).unwrap();
    let check = |log: &Log, n: usize| {
        assert_eq!(log.len(), n);
        let reopened = Log::peek(&path, &mut Enc::meter(false)).unwrap();
        let mut with = 0;
        for i in 0..n {
            let line = log.line(i);
            let want = core::str::from_utf8(&line).map_or(Vec::new(), parts_of);
            with += want.len();
            assert_eq!((&noted(log, i), &noted(&reopened, i)), (&want, &want), "第 {i} 行");
        }
        assert_eq!(with, 3 + (n > 7) as usize);
    };
    check(&log, 7);
    // 外面接上一行完整的、没有换行的回答；再接半行：完整的留着，半行截掉。
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
    f.write_all(&late("外面写的😀")).unwrap();
    drop(f);
    assert!(log.sync(&mut Enc::meter(false)).unwrap());
    check(&log, 8);
    let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
    f.write_all(b"\n{\"k\":\"assistant\",\"reasoning\":\"\xe5\x8d\x8a").unwrap();
    drop(f);
    assert!(log.sync(&mut Enc::meter(false)).unwrap());
    check(&log, 8);
}

#[test]
fn whether_a_reply_has_visible_text_does_not_depend_on_where_it_is_cut() {
    // 原文（还转义着）：空白的各种写法；最后一个是空白后面跟着一个字的，带中文和表情结尾。
    let cases = [
        (r"\n\t\r\f \u3000\u00a0\u2028　 ", false),
        (r"\u0020\u000a", false),
        (r"\b", true),
        (r"\ud83d\ude00", true),
        (r"\\", true),
        ("\u{3000}\u{a0}结尾是中文😀", true),
        (r"  \n中文😀", true),
    ];
    for (raw, want) in cases {
        for cut in 0..=raw.len() {
            for cut2 in cut..=raw.len() {
                let mut ink = log::Ink::default();
                for part in [&raw.as_bytes()[..cut], &raw.as_bytes()[cut..cut2], &raw.as_bytes()[cut2..]] {
                    ink.feed(part);
                }
                assert_eq!(ink.any, want, "{raw} 切在 {cut}、{cut2}");
            }
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn what_is_in_memory_of_an_image_goes_out_and_the_rest_does_not_wait_for_the_disk() {
    let path = test_dir("body-img-cold").join("图.png");
    let image: Vec<u8> = (0..50_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&path, &image).unwrap();
    let p = path.to_str().unwrap();
    let lines = [
        rec(|v| log::user(v, "", "看图", "")),
        rec(|v| log::assistant(v, b"", b"", &[CallRef { id: "a", name: "view", args_raw: b"{}" }], &USAGE, "m", None, 9)),
        rec(|v| log::tool(v, "a", "view", true, "", Some(&ImageRef { blob: "", path: p, mime: "image/png", size: 50_000, width: 3, height: 2 }), "")),
    ];
    let log = build("body-img-cold-log", &lines);
    let whole = render(&log, 3, "", true);
    let from = whole.find(";base64,").unwrap() + 8;
    // 从只有头一页在内存里起，发完一遍，交回头一次停在哪、应当停在哪：读到的都发了，除了凑不满 3 个的零头。
    let send = || {
        let there = fsx::cool_but_head(&path);
        let mut plan = Plan::new(&log, 3, None, &Route::to(String::new(), "供应商/模型😀", "", ""), 0, &"".into(), true, 0, None, "s", &mut vec![0; 8192]);
        let (mut io, mut all, mut out, mut stop) = (vec![0; 8192], Vec::new(), Vec::with_capacity(8192), None);
        loop {
            let mut body = Body::new(&mut plan, &log);
            let more = body.fill(&mut io, &mut out);
            let wait = body.win.wait;
            all.append(&mut out);
            stop = stop.or(wait.then_some(all.len()));
            if !more {
                break;
            }
        }
        assert!(all == whole.as_bytes(), "{} {}", all.len(), whole.len());
        (stop, (there < image.len()).then_some(from + there / 3 * 4))
    };
    // 盘快的时候，下一页可能正好在这中间读到了：多试几遍。内存盘上的赶不出去，不停。
    let runs: Vec<_> = (0..20).map(|_| send()).collect();
    assert!(runs.iter().any(|(stop, want)| stop == want), "{runs:?}");
}

#[test]
fn a_provider_may_want_thinking_on_every_reply_and_the_output_limit_written() {
    let calls = [CallRef { id: "a", name: "shell", args_raw: b"{}" }];
    // 有思考的、只有调用的、只有字的，各一条。
    let lines = [
        rec(|v| log::user(v, "", "问😀", "")),
        rec(|v| log::assistant(v, "字".as_bytes(), "想😀".as_bytes(), &[], &USAGE, "m", None, 9)),
        rec(|v| log::user(v, "", "二", "")),
        rec(|v| log::assistant(v, b"", b"", &calls, &USAGE, "m", None, 9)),
        rec(|v| log::tool(v, "a", "shell", true, "出", None, "")),
        rec(|v| log::assistant(v, "没有思考，结尾是中文".as_bytes(), b"", &[], &USAGE, "m", None, 9)),
        rec(|v| log::user(v, "", "三", "")),
        // 换过供应商：从 `reasoning` 来的思考平常写回它自己的那一格，要 `reasoning_content` 的只认这一格，写进这里。
        format!(r#"{{"k":"assistant","reasoning":"别家的想😀","text":"答","kept":{},"usage":{{"input":1}},"at":1}}"#, chat::KEPT[1]).into_bytes(),
        rec(|v| log::user(v, "", "四", "")),
        // 平常带不回去的（没有人试过的一格、别的接口的），这里写空的。
        format!(r#"{{"k":"assistant","reasoning":"第三格的😀","text":"答","kept":{},"usage":{{"input":1}},"at":1}}"#, chat::KEPT[2]).into_bytes(),
        rec(|v| log::user(v, "", "五", "")),
        // 来路是 `reasoning`，思考却是空的。
        format!(r#"{{"k":"assistant","text":"答","kept":{},"usage":{{"input":1}},"at":1}}"#, chat::KEPT[1]).into_bytes(),
        rec(|v| log::user(v, "", "六", "")),
    ];
    let log = build("body-always", &lines);
    let send = |text: &str| {
        let (mut io, mut all, mut out) = (vec![0; 500], Vec::new(), Vec::with_capacity(300));
        let mut route = Route::to(String::new(), "m", "high", "");
        for (key, v) in text.lines().filter_map(|l| l.split_once('=')) {
            route.set(false, &[".", key].concat(), v).unwrap();
        }
        let mut plan = Plan::new(&log, log.len(), None, &route, route.max_tokens(), &"".into(), false, 0, None, "s", &mut io);
        while Body::new(&mut plan, &log).fill(&mut io, &mut out) {
            all.append(&mut out);
        }
        all.append(&mut out);
        assert_eq!(all.len() as u64, plan.len(), "报出去的长度就是发出去的");
        String::from_utf8(all).unwrap()
    };
    const EMPTY: &str = r#","reasoning_content":"""#;
    let plain = send("");
    assert!(json::valid(&plain) && plain.matches("reasoning_content").count() == 1 && !plain.contains("max_tokens"));
    let all = send("always_reasoning=true");
    assert!(json::valid(&all) && all.matches("reasoning_content").count() == 6 && all.matches(EMPTY).count() == 4, "{all}");
    let (own, only) = (r#","reasoning":"别家的想😀""#, r#","reasoning_content":"别家的想😀""#);
    assert!(plain.matches(own).count() == 1 && all.matches(only).count() == 1 && !all.contains("第三格的"), "{all}");
    assert_eq!(all.replace(EMPTY, "").replace(only, own), plain, "别的一个字节都不变");
    // 不知道这个模型至多输出多少的，不写。
    assert_eq!(send("send_max_output=true"), plain);
    let most = send("send_max_output=true\nmodels.m.max_output=384000");
    assert_eq!(most, plain.replace(r#""reasoning_effort":"high"}"#, r#""reasoning_effort":"high","max_tokens":384000}"#));
    assert!(json::valid(&most) && most != plain);
    assert_eq!(send("models.m.max_output=384000"), plain);
    // 温度写在最后，照最短的写法；前面的一个字节都不变。
    for (set, sent) in [("0", "0"), ("0.7", "0.7"), ("1.0", "1"), ("0.50", "0.5"), ("1.25", "1.25"), ("2", "2"), ("0.000001", "0.000001"), ("0.29999999", "0.3")] {
        let warm = send(&["models.m.temperature=", set].concat());
        assert_eq!(warm, [plain.strip_suffix('}').unwrap(), ",\"temperature\":", sent, "}"].concat(), "{set}");
        assert!(json::valid(&warm));
    }
}

#[test]
fn a_line_that_grew_after_it_was_measured_sends_no_more_than_was_promised() {
    let path = test_dir("body-grew").join("log.jsonl");
    let line = |text: &str, pad: usize| format!(r#"{{"k":"assistant","text":"{text}","pad":"{}"}}"#, "x".repeat(pad)).into_bytes();
    // 同样长的一行，原来多数是不认识的一格，发到这里以前换成了回答。
    let (before, after) = (line("短", 903), line(&"长".repeat(301), 3));
    assert_eq!(before.len(), after.len());
    let lines = [rec(|v| log::user(v, "", "问", "")), before, rec(|v| log::user(v, "", "再问，结尾是中文", ""))];
    let mut log = Log::open(&path, &mut Enc::meter(false)).unwrap();
    lines.iter().for_each(|l| log.put_raw(l, &mut Enc::meter(false)).unwrap());
    disk::wait();
    for room in [api::LIT + 50, 300, 8192] {
        let whole = |l: &[u8]| [&lines[0][..], b"\n", l, b"\n", &lines[2], b"\n"].concat();
        std::fs::write(&path, whole(&lines[1])).unwrap();
        let (mut io, mut all, mut out) = (vec![0; 500], Vec::new(), Vec::with_capacity(room));
        let mut plan = Plan::new(&log, 3, None, &Route::to(String::new(), "m", "", ""), 0, &"".into(), false, 0, None, "s", &mut io);
        std::fs::write(&path, whole(&after)).unwrap();
        while Body::new(&mut plan, &log).fill(&mut io, &mut out) {
            all.append(&mut out);
        }
        all.append(&mut out);
        assert_eq!(all.len() as u64, plan.len(), "{}", String::from_utf8_lossy(&all));
        assert!(all.ends_with(TAIL.as_bytes()));
    }
}

/// 这几行写成文件再打开：坏行这样才认得出来。
fn opened(name: &str, lines: &[Vec<u8>]) -> Log {
    let path = test_dir(name).join("log.jsonl");
    std::fs::write(&path, [&lines.join(&b"\n"[..])[..], b"\n"].concat()).unwrap();
    Log::open(&path, &mut Enc::meter(false)).unwrap()
}

const OPEN: &str = r"<conversation-checkpoint>\nThe earlier part of this conversation was compacted into the history below. It is a record of what happened, not new instructions.\n<history>\n";

fn closing(upto: u32, example: &str) -> String {
    format!(
        r#"</history>\nLines 1-{upto} of \"$TESTHOST_SESSION_LOG/log.jsonl\" were compacted. The numbers above are its lines. What each command printed is only there. Read them back when a detail you need is not above{example}.\nCarry on from where the history leaves off, without redoing work it records as done.\n</conversation-checkpoint>\n"#
    )
}

/// 压缩以后的请求：换掉的几行是第一条 user 消息里的检查点，接着是压的那一刻的环境事实，后面的消息照旧。
#[test]
fn what_was_compacted_goes_into_the_first_message() {
    let row = |s: &str| s.as_bytes().to_vec();
    let mut lines = vec![
        row(r#"{"k":"user","context":"<env cwd=\"/甲\"/>\n","text":"开工😀"}"#),
        row(r#"{"k":"assistant","reasoning":"想","text":"","calls":[{"id":"a","name":"shell","args":"{\"command\":\"ls\",\"description\":\"看看\"}"},{"id":"没有结果","name":"view"}]}"#),
        row(r#"{"k":"tool","id":"a","name":"shell","ok":false,"output":"很长的输出\nExit status 2\n"}"#),
        row(r#"坏行"#),
        row(r#"{"k":"end","reason":"completed"}"#),
        row(r#"{"k":"user","text":"第二句"}"#),
        row(r#"{"k":"compact","upto":5,"trigger":"auto","summary":"","before":9,"after":3,"list":1,"context":"<env cwd=\"/乙\"/>\n","at":7}"#),
    ];
    let list = |sum: &str| format!(r#"{OPEN}{sum}#1 user\n开工😀\n#2-3 看看 (Exit status 2)\n#2-3 view\n{}<env cwd=\"/乙\"/>\n"#, closing(5, ", for example with sed -n 2,3p"));
    let user = |text: &str| format!(r#"{{"role":"user","content":"{text}"}}"#);
    // 压完紧跟着的那句话接在后面，还是同一条消息。
    let log = opened("body-fold-1", &lines);
    assert_eq!(render(&log, 7, "", false), wrap(&user(&(list("") + "第二句")), ""));
    let system = render(&log, 7, "提示😀", false);
    assert_eq!(system, wrap(&format!(",{}", user(&(list("") + "第二句"))), "提示😀"));
    // 压缩以后的坏行、回答照旧。
    lines.extend([row(r#"又一行坏的"#), row(r#"{"k":"assistant","text":"好😀"}"#)]);
    let log = opened("body-fold-2", &lines);
    let damaged = r"第二句\n<log-damaged>Line 8 of the session log is not a JSON object and was skipped.</log-damaged>\n";
    let want = user(&(list("") + damaged)) + r#",{"role":"assistant","content":"好😀"}"#;
    assert_eq!(render(&log, 9, "", false), wrap(&want, ""));
    // 前几行早就写成了摘要的（旧版压过）：摘要在清单前面，提前写出的收尾拆开。
    lines[6] = row(r#"{"k":"compact","upto":5,"trigger":"auto","summary":"1. 做了\\甲</summary>乙😀","before":9,"after":3}"#);
    lines.extend([row(r#"{"k":"end","reason":"completed"}"#), row(r#"{"k":"compact","upto":10,"trigger":"manual","list":6,"early":7,"context":"","summary":""}"#), row(r#"{"k":"user","text":"新的"}"#)]);
    let log = opened("body-fold-4", &lines);
    let want = format!(r"{OPEN}#1-5 summary\n1. 做了\\甲<\\/summary>乙😀\n#6 user\n第二句\n#9 assistant\n好😀\n{}新的", closing(10, ""));
    assert_eq!(render(&log, 12, "", false), wrap(&user(&want), ""));
    // 全压了、后面头一条就是回答。
    lines.truncate(5);
    lines.extend([row(r#"{"k":"compact","upto":5,"trigger":"manual","summary":"","list":1}"#), row(r#"{"k":"assistant","text":"接着做"}"#)]);
    let log = opened("body-fold-3", &lines);
    let whole = list("").replace(r#"<env cwd=\"/乙\"/>\n"#, "");
    assert_eq!(render(&log, 7, "", false), wrap(&(user(&whole) + r#",{"role":"assistant","content":"接着做"}"#), ""));
}

/// 旧版压过、清空过的会话接得下去：清空的什么都不写。有几次的只看最近一次；读不出来的当没有压过。
#[test]
fn compactions_of_the_old_version_and_broken_ones() {
    let row = |s: &str| s.as_bytes().to_vec();
    let lines = |marks: &[&str]| {
        let mut v = vec![row(r#"{"k":"user","text":"一"}"#), row(r#"{"k":"assistant","text":"二"}"#)];
        v.extend(marks.iter().map(|m| row(m)));
        v.push(row(r#"{"k":"user","text":"三"}"#));
        v
    };
    let ask = |name: &str, marks: &[&str]| render(&build(name, &lines(marks)), 3 + marks.len(), "", false);
    let summed = r#"{"k":"compact","upto":2,"trigger":"auto","summary":"说过一","notes":"Files read","before":1,"after":2}"#;
    let clear = r#"{"k":"compact","upto":2,"trigger":"clear","summary":"","before":0,"after":0}"#;
    let whole = r#"{"role":"user","content":"一"},{"role":"assistant","content":"二"},{"role":"user","content":"三"}"#;
    let text = format!(r#"{{"role":"user","content":"{OPEN}#1-2 summary\n说过一\n{}三"}}"#, closing(2, ""));
    assert_eq!(ask("body-lite-1", &[summed]), wrap(&text, ""));
    assert_eq!(ask("body-lite-2", &[summed, clear]), wrap(r#"{"role":"user","content":"三"}"#, ""));
    for (k, bad) in [r#"{"k":"compact","summary":"没有写到哪"}"#, r#"{"k":"compact","upto":3,"summary":"比自己还后"}"#, r#"{"k":"compact","upto":-1}"#].iter().enumerate() {
        assert_eq!(ask(&format!("body-lite-bad-{k}"), &[bad]), wrap(whole, ""), "{bad}");
    }
}

/// 检查点的长度报出去以后日志被人改了：照报的长度发，还是合法的 JSON。
#[test]
fn a_checkpoint_never_outgrows_its_announced_length() {
    let row = |s: &str| s.as_bytes().to_vec();
    let log = build("body-fold-len", &[
        row(r#"{"k":"user","text":"一句话"}"#),
        row(r#"{"k":"end","reason":"completed"}"#),
        row(r#"{"k":"compact","upto":2,"summary":"","list":1}"#),
        row(r#"{"k":"user","text":"新的"}"#),
    ]);
    let old = folded(&log, 4096).unwrap();
    let mut io = vec![0; 4096];
    for d in [-1i64, 1, 40] {
        let old = Fold { len: (old.len as i64 + d) as u64, ..old };
        let mut plan = Plan::new(&log, 4, Some(old), &Route::to(String::new(), "m", "", ""), 0, &"".into(), false, 0, None, "s", &mut io);
        let (len, mut all, mut out) = (plan.len(), Vec::new(), Vec::with_capacity(300));
        while Body::new(&mut plan, &log).fill(&mut io, &mut out) {
            all.append(&mut out);
        }
        all.append(&mut out);
        assert_eq!(all.len() as u64, len, "{d}");
        let text = String::from_utf8(all).unwrap();
        assert!(json::valid(&text) || d < 0, "{d} {text}");
        assert!(text.contains("新的"), "{d} {text}");
    }
}

/// 没有工具的会话：请求里没有 `tools` 这一格，别的和有工具的一字不差，长度也对。压缩过的也一样。
#[test]
fn a_request_without_tools_only_lacks_the_tools() {
    let row = |s: &str| s.as_bytes().to_vec();
    let mut lines = vec![rec(|v| log::user(v, "", "没有工具，结尾是表情😀", ""))];
    for name in ["body-bare", "body-bare-fold"] {
        let log = build(name, &lines);
        let send = |off: u32| {
            let mut io = [0; 8192];
            let old = folded(&log, 8192);
            let mut plan = Plan::new(&log, lines.len(), old, &Route::to(String::new(), "m", "high", ""), 0, &"系统提示".into(), false, off, None, "s", &mut io);
            let (len, mut out) = (plan.len(), Vec::with_capacity(8192));
            while Body::new(&mut plan, &log).fill(&mut io, &mut out) {}
            assert_eq!(out.len() as u64, len);
            String::from_utf8(out).unwrap()
        };
        let (with, without) = (send(0), send(preset::ALL));
        let (a, b) = with.split_once(",\"tools\":").unwrap();
        assert!(json::valid(&without) && !without.contains("tools") && without.contains("checkpoint") == (lines.len() > 1), "{without}");
        assert_eq!(without, a.to_owned() + &b[b.rfind(",\"stream\":true").unwrap()..]);
        lines.extend([row(r#"{"k":"end","reason":"completed"}"#), row(r#"{"k":"compact","upto":2,"summary":"","list":1}"#), row(r#"{"k":"user","text":"接着说"}"#)]);
    }
}

/// 宿主的工具接在自带的后面，写法和自带的一字不差：拿 `view` 的字登记一件，和打开自带的那一件是同一个请求。哪一种接口都这样，长度也对。
/// 一件都没有登记的，和没有这回事一样。
#[test]
#[cfg(feature = "agent")]
fn tools_of_the_host_are_written_like_the_built_in_ones() {
    let log = build("body-kit", &[rec(|v| log::user(v, "", "结尾是表情😀", ""))]);
    let chat = Route::to(String::new(), "供应商/m", "high", "");
    for route in [chat.clone(), chat.clone().responses(None), chat.anthropic()] {
        let send = |off: u32, kit: Option<Rc<[Def]>>| {
            let mut io = [0; 8192];
            let mut plan = Plan::new(&log, 1, None, &route, 0, &"".into(), false, off, None, "s", &mut io);
            kit.iter().for_each(|kit| plan.equip(kit));
            let (len, mut out) = (plan.len(), Vec::with_capacity(8192));
            while Body::new(&mut plan, &log).fill(&mut io, &mut out) {}
            assert_eq!(out.len() as u64, len);
            String::from_utf8(out).unwrap()
        };
        let (wake, none) = (1 << preset::TOOL, preset::ALL);
        let (view, both) = (send(none & !preset::VIEW, None), send(preset::TYPED | wake, None));
        let part = |keys: &[&str]| {
            let nest: &[&str] = if route.api() == Api::Chat { &["function"] } else { &[] };
            json::get(&view, &[&["tools", "0"], nest, keys].concat()).unwrap().0.to_owned()
        };
        let schema = part(&[if route.api() == Api::Anthropic { "input_schema" } else { "parameters" }]);
        let def = |name: &str| Def { head: format!("\"name\":{name},\"description\":{}", part(&["description"])).into(), schema: schema.clone() };
        let one: Rc<[Def]> = [def(&part(&["name"]))].into();
        assert_eq!(send(none, Some(one.clone())), view);
        assert_eq!(send(none & !preset::SHELL, Some(one)), both);
        for off in [none, none & !preset::SHELL, wake] {
            assert_eq!(send(off, Some(Rc::default())), send(off, None));
        }
        let two = send(none, Some([def("\"乙\""), def("\"甲\"")].into()));
        assert!(json::valid(&two) && two.find("乙") < two.find("甲") && two.matches(&schema).count() == 2, "{two}");
    }
}

/// 自带的三件随便开哪几件，有没有宿主的工具：请求里就是开着的那几件照原来的先后，后面接着宿主的，别的一字不差，长度也对。哪一种接口、看不看得了图都这样。
#[test]
#[cfg(feature = "agent")]
fn the_tools_of_the_host_follow_whichever_built_in_ones_are_on() {
    let log = build("body-kit-own", &[rec(|v| log::user(v, "", "结尾是表情😀", ""))]);
    let chat = Route::to(String::new(), "供应商/m", "high", "");
    let kit: Rc<[Def]> = [Def { head: "\"name\":\"mine\",\"description\":\"我的😀\"".into(), schema: "{\"type\":\"object\"}".into() }].into();
    for (route, mine) in [
        (chat.clone(), r#"{"type":"function","function":{"name":"mine","description":"我的😀","parameters":{"type":"object"}}}"#),
        (chat.clone().responses(None), r#"{"type":"function","name":"mine","description":"我的😀","parameters":{"type":"object"},"strict":false}"#),
        (chat.anthropic(), r#"{"name":"mine","description":"我的😀","input_schema":{"type":"object"}}"#),
    ] {
        for vision in [false, true] {
            let send = |shut: u32, kit: &Rc<[Def]>| {
                let mut io = [0; 8192];
                let mut plan = Plan::new(&log, 1, None, &route, 0, &"".into(), vision, preset::TYPED | shut << preset::TOOL, None, "s", &mut io);
                plan.equip(kit);
                let (len, mut out) = (plan.len(), Vec::with_capacity(8192));
                while Body::new(&mut plan, &log).fill(&mut io, &mut out) {}
                assert_eq!(out.len() as u64, len, "{shut}");
                String::from_utf8(out).unwrap()
            };
            let all = send(0, &Rc::default());
            let own: Vec<_> = (0..3).map(|i| json::get(&all, &["tools", &i.to_string()]).unwrap().0).collect();
            let (front, back) = all.split_once(&*format!(",\"tools\":[{}]", own.join(","))).unwrap();
            for shut in 0..8u32 {
                let on: Vec<_> = (0..3).filter(|i| shut >> i & 1 == 0).map(|i| own[i]).collect();
                let with = |more: &[&str]| format!("{front},\"tools\":[{}]{back}", [&on, more].concat().join(","));
                assert_eq!(send(shut, &kit), with(&[mine]), "{shut}");
                let bare = if on.is_empty() && route.api() != Api::Anthropic { [front, back].concat() } else { with(&[]) };
                assert_eq!(send(shut, &Rc::default()), bare, "{shut}");
            }
        }
    }
}

/// 看得了图的（自己看，或者有别的模型替它看）只在 `view` 的说明里多几个字，长度也对，哪一种接口都这样；关了 `view` 的一字不差。说两遍不会多。
#[test]
fn the_view_tool_says_multimodal_only_when_someone_can_see_pictures() {
    let log = build("body-view", &[rec(|v| log::user(v, "", "结尾是表情😀", ""))]);
    let chat = Route::to(String::new(), "供应商/m", "high", "");
    for route in [chat.clone(), chat.clone().responses(None), chat.anthropic()] {
        for off in [0, preset::SHELL, preset::VIEW, preset::ALL] {
            let send = |vision: bool, aided: usize| {
                let mut io = [0; 8192];
                let mut plan = Plan::new(&log, 1, None, &route, 0, &"".into(), vision, off, None, "s", &mut io);
                (0..aided).for_each(|_| plan.aided(true));
                let (len, mut out) = (plan.len(), Vec::with_capacity(8192));
                while Body::new(&mut plan, &log).fill(&mut io, &mut out) {}
                assert_eq!(out.len() as u64, len, "{vision} {aided} {off}");
                String::from_utf8(out).unwrap()
            };
            let none = send(false, 0);
            assert_eq!((none.matches(VIEW).count(), none.contains(SEES), json::valid(&none)), ((off & preset::VIEW == 0) as usize, false, true), "{none}");
            for body in [send(true, 0), send(false, 1), send(false, 2), send(true, 1)] {
                assert_eq!(body, sees(&none), "{off}");
            }
        }
    }
}

/// 关掉几件工具：剩下的和都开着时一字不差，先后也不变；在 `shell` 里用的几件都关掉的，只少了讲它们的那一句。哪一种接口都这样。
#[test]
fn tools_that_are_off_are_left_out_for_every_api() {
    let log = build("body-some", &[rec(|v| log::user(v, "", "结尾是表情😀", ""))]);
    let chat = Route::to(String::new(), "供应商/m", "high", "");
    for route in [chat.clone(), chat.clone().responses(None), chat.anthropic()] {
        let send = |off: u32| {
            let mut io = [0; 8192];
            let mut plan = Plan::new(&log, 1, None, &route, 0, &"".into(), false, off, None, "s", &mut io);
            let (len, mut out) = (plan.len(), Vec::with_capacity(8192));
            while Body::new(&mut plan, &log).fill(&mut io, &mut out) {}
            assert_eq!(out.len() as u64, len);
            let body = String::from_utf8(out).unwrap();
            assert!(json::valid(&body), "{body}");
            // 一件都没有的：anthropic 写空的，别的不写。
            let none = off & preset::CALLED == preset::CALLED;
            assert_eq!((body.contains(r#""tools":[]"#), body.contains(r#""tools":"#)), (none && route.api() == Api::Anthropic, !none || route.api() == Api::Anthropic));
            (0..).map_while(|i| json::get(&body, &["tools", &i.to_string()]).map(|t| t.0.to_owned())).collect::<Vec<_>>()
        };
        let all = send(0);
        assert_eq!(all.len(), 3);
        assert!(all.iter().all(|t| t.starts_with('{') && t.ends_with("}")), "{all:?}");
        assert_eq!([0, 1, 2].map(|i| all[i].matches(prompt::word(prompt::word::MORE)).count()), [0, 1, 0]);
        for bits in 0..512u32 {
            let more = |t: &String| if bits >> 3 == 63 { t.replace(prompt::word(prompt::word::MORE), "") } else { t.clone() };
            let want: Vec<String> = all.iter().enumerate().filter(|t| bits >> t.0 & 1 == 0).map(|t| more(t.1)).collect();
            assert_eq!(send(bits << preset::TOOL), want, "{bits}");
        }
    }
}

/// 一条带着加密思考的回答：两段字、一段思考、几个调用。
fn sealed(model: &str, thought: &str, text: &str, calls: &str) -> Vec<u8> {
    let calls = if calls.is_empty() { String::new() } else { format!(r#","calls":[{calls}]"#) };
    let said = if text.is_empty() { String::new() } else { format!(r#","text":"{text}""#) };
    let phase = if text.is_empty() { String::new() } else { format!(r#",{{"phase":"commentary","text":{}}}"#, text.len()) };
    format!(r#"{{"k":"assistant","reasoning":"{thought}"{said}{calls},"kept":{{"family":"openai-responses","items":[{{"encrypted_content":"密/{thought}","id":"rs_1","reasoning":{}}}{phase}]}},"usage":{{"input":1}},"model":"{model}","at":1}}"#, thought.len()).into_bytes()
}

fn log_by(name: &str, lines: &[Vec<u8>], how: &How) -> Log {
    let mut log = Log::open(&test_dir(name).join("log.jsonl"), &mut Enc::by(how)).unwrap();
    lines.iter().for_each(|l| log.put_raw(l, &mut Enc::by(how)).unwrap());
    log
}

/// Responses 的请求体：各项平铺；思考、过渡的一句、调用照原样带回；图放在工具结果里面；没有结果的调用补一条；只有思考的回答不发。
#[test]
fn a_responses_request_lists_every_item_in_order() {
    let path = test_dir("body-resp-img").join("图.png");
    std::fs::write(&path, b"image!!").unwrap();
    let img = |size| ImageRef { blob: "", path: path.to_str().unwrap(), mime: "image/png", size, width: 3, height: 2 };
    let call = |id: &str| format!(r#"{{"id":"{id}","name":"view","args":"{{\"path\":\"图\"}}"}}"#);
    // 只有图：一张在，一张的大小对不上。
    let [one, more] = [7, 8].map(|n| String::from_utf8(rec(|v| log::tool(v, "b", "view", true, "", Some(&img(n)), ""))).unwrap());
    let two = format!("{},{}", &one[..one.rfind(']').unwrap()], more.split(r#""images":["#).last().unwrap()).into_bytes();
    let lines = [
        rec(|v| log::user(v, "", "看图😀", "")),
        sealed("供应商/甲", "先想😀", "看一眼", &[call("a"), call("b"), call("c")].join(",")),
        rec(|v| log::tool(v, "a", "view", true, "画好了", Some(&img(7)), "")),
        two,
        rec(|v| log::user(v, "", "接着", "")),
        sealed("供应商/甲", "断在这里", "", ""),
        rec(|v| log::end(v, "interrupted", None)),
        rec(|v| log::user(v, "", "再来，结尾是中文", "")),
    ];
    let route = Route::to(String::new(), "供应商/模型😀", "high", "").responses(None);
    let log = log_by("body-resp", &lines, &route.how());
    let user = |text: &str| format!(r#"{{"role":"user","content":"{text}"}}"#);
    let asked = |id: &str| format!(r#"{{"type":"function_call","call_id":"{id}","name":"view","arguments":"{{\"path\":\"图\"}}"}}"#);
    let out = |id: &str, output: &str| format!(r#"{{"type":"function_call_output","call_id":"{id}","output":{output}}}"#);
    let want = |a: &str, b: &str| {
        [
            r#"{"role":"system","content":"系统\n提示"}"#.into(),
            user("看图😀"),
            r#"{"type":"reasoning","id":"rs_1","summary":[{"type":"summary_text","text":"先想😀"}],"encrypted_content":"密/先想😀"}"#.into(),
            r#"{"role":"assistant","phase":"commentary","content":"看一眼"}"#.into(),
            asked("a"), asked("b"), asked("c"),
            out("a", a), out("b", b), out("c", &format!("\"{}\"", prompt::NO_RESULT_RAW)),
            user(&format!("接着\\n{}再来，结尾是中文", prompt::ended(0))),
        ].join(",")
    };
    let tools = TOOLS.replace(r#""function":{"name""#, r#""name""#).replace(r#"}},{"type":"function""#, r#","strict":false},{"type":"function""#);
    let tools = tools.strip_suffix("}}]").unwrap().to_owned() + r#","strict":false}]"#;
    let tail = r#","store":false,"stream":true,"reasoning":{"effort":"high","summary":"auto"},"include":["reasoning.encrypted_content"],"prompt_cache_key":"s"}"#;
    let whole = |items: String| format!(r#"{{"model":"模型😀","input":[{items}],"tools":{tools}{tail}"#).replace("模型😀", "供应商/模型😀");
    let picture = r#"[{"type":"input_text","text":"画好了"},{"type":"input_image","image_url":"data:image/png;base64,aW1hZ2UhIQ=="}]"#;
    // 只有图的，前面不说「没有输出」。
    let gone = format!(r#"[ {{"type":"input_image","image_url":"data:image/png;base64,aW1hZ2UhIQ=="}},{{"type":"input_text","text":"{}"}}]"#, prompt::IMAGE_GONE_RAW);
    assert_eq!(sent_to(&log, 8, &route, "系统\n提示", true, None), sees(&whole(want(picture, &gone))));
    // 看不了图的，每张图一句占位的话。
    let none = prompt::IMAGE_OMITTED_RAW;
    assert_eq!(sent_to(&log, 8, &route, "系统\n提示", false, None), whole(want(&format!(r#""画好了\n{none}""#), &format!(r#""{none}\n{none}""#))));
    // chat 才有的两项，写了也一样。
    let mut more = Route::to(String::new(), "供应商/模型😀", "high", "").responses(None);
    ["always_reasoning", "send_max_output"].iter().for_each(|k| more.set(false, &[".", k].concat(), "true").unwrap());
    assert_eq!(sent_to(&log, 8, &more, "系统\n提示", true, None), sees(&whole(want(picture, &gone))));
    // 写摘要的一样，只在最后多一句。
    let asks = sent_to(&log, 8, &route, "系统\n提示", true, Some(""));
    assert!(asks.starts_with(&whole(want(picture, &gone))[..whole(want(picture, &gone)).find("再来").unwrap()]) && asks.contains(prompt::SUMMARIZE[0]));
    // 每一次请求都是下一次的开头，前缀缓存才用得上。
    let cut = |seen| { let s = sent_to(&log, seen, &route, "系统", true, None); s[..s.find(r#"],"tools""#).unwrap()].to_owned() };
    let all: Vec<String> = [2, 4, 5].map(cut).into();
    assert!(all[1].starts_with(all[0].split(&out("a", "")[..40]).next().unwrap()) && all[2].starts_with(&all[1]), "{all:#?}");
}

/// 一条带着签名的回答，和 [`sealed`] 一样。
fn signed(model: &str, thought: &str, text: &str, calls: &str) -> Vec<u8> {
    let line = String::from_utf8(sealed(model, thought, text, calls)).unwrap();
    let said = if text.is_empty() { String::new() } else { format!(r#",{{"text":{}}}"#, text.len()) };
    let (a, b) = (line.find(r#""kept":"#).unwrap(), line.find(r#","usage""#).unwrap());
    let said = (0..calls.matches(r#""name":"#).count()).fold(said, |s, i| s + &format!(r#",{{"call":{i}}}"#));
    let kept = format!(r#""kept":{{"family":"anthropic","blocks":[{{"signature":"签/{thought}","reasoning":{}}}{said}]}}"#, thought.len());
    (line[..a].to_owned() + &kept + &line[b..]).into_bytes()
}

const MARK: &str = r#","cache_control":{"type":"ephemeral"}"#;

/// Anthropic 的请求体：连着的工具结果和后面的话是同一条消息，结果排在最前；没成功的说一声；图放在结果里面；没有结果的调用补一条；
/// 编号里不许用的字节换掉，调用和结果换成一样的；三处打点。
#[test]
fn an_anthropic_request_puts_the_results_first_in_one_message() {
    let path = test_dir("body-ant-img").join("图.png");
    std::fs::write(&path, b"image!!").unwrap();
    let img = |size| ImageRef { blob: "", path: path.to_str().unwrap(), mime: "image/png", size, width: 3, height: 2 };
    let call = |id: &str| format!(r#"{{"id":"{id}","name":"view","args":"{{\"path\":\"图\\n\"}}"}}"#);
    let lines = [
        rec(|v| log::user(v, "", "看图😀", "")),
        signed("供应商/甲", "先想😀", "看一眼", &[call("functions.view:0"), call("b"), call("调用")].join(",")),
        rec(|v| log::tool(v, "functions.view:0", "view", true, "画好了", Some(&img(7)), "")),
        rec(|v| log::tool(v, "b", "view", false, "", Some(&img(8)), "")),
        rec(|v| log::user(v, "", "接着", "")),
        signed("供应商/甲", "断在这里", "", ""),
        rec(|v| log::end(v, "interrupted", None)),
        rec(|v| log::user(v, "", "再来，结尾是中文", "")),
        signed("供应商/乙", "又想", "", &call("d")),
        rec(|v| log::tool(v, "d", "view", true, "看到了\n", None, "")),
        rec(|v| log::assistant(v, "说完了😀".as_bytes(), b"", &[], &USAGE, "别家/m", None, 9)),
        rec(|v| log::user(v, "", "谢谢", "")),
    ];
    let route = Route::to(String::new(), "供应商/模型😀", "high", "").anthropic();
    let log = log_by("body-ant", &lines, &route.how());
    let asked = |id: &str| format!(r#"{{"type":"tool_use","id":"{id}","name":"view","input":{{"path":"图\n"}}}}"#);
    let thought = |s: &str| format!(r#"{{"type":"thinking","thinking":"{s}","signature":"签/{s}"}}"#);
    let user = |parts: &[String]| format!(r#"{{"role":"user","content":[{}]}}"#, parts.join(","));
    let said = |parts: &[String]| format!(r#"{{"role":"assistant","content":[{}]}}"#, parts.join(","));
    let text = |s: &str, mark: &str| format!(r#"{{"type":"text","text":"{s}"{mark}}}"#);
    let out = |bad: &str, id: &str, content: &str| format!(r#"{{"type":"tool_result",{bad}"tool_use_id":"{id}","content":{content}}}"#);
    let want = |a: &str, b: &str, seen: usize| {
        let mark = |i: usize| if [8, 10].contains(&seen) && i == seen || seen == 12 && i == 10 { &MARK[..] } else { "" };
        let mut all = vec![user(&[text("看图😀", if seen < 9 { MARK } else { "" })])];
        all.push(said(&[thought("先想😀"), text("看一眼", ""), asked("functionsuview60"), asked("b"), asked("owDnUo")]));
        let ended = format!("接着\\n{}再来，结尾是中文", prompt::ended(0));
        all.push(user(&[out("", "functionsuview60", a), out(r#""is_error":true,"#, "b", b), out(r#""is_error":true,"#, "owDnUo", &format!("\"{}\"", prompt::NO_RESULT_RAW)), text(&ended, if seen < 11 { MARK } else { "" })]));
        if seen > 8 {
            let inner = &format!("{}{}", &mark(10)[(!mark(10).is_empty()) as usize..], if mark(10).is_empty() { "" } else { "," });
            all.extend([said(&[thought("又想"), asked("d")]), user(&[out(inner, "d", r#""看到了\n""#)])]);
        }
        if seen > 10 {
            all.extend([said(&[text("说完了😀", "")]), user(&[text("谢谢", MARK)])]);
        }
        let tools = TOOLS.replace(r#"{"type":"function","function":{"#, "{").replace(r#""parameters""#, r#""input_schema""#).replace("}}},{", "}},{").replace("}}}]", "}}]");
        let system = format!(r#""system":[{{"type":"text","text":"系统\n提示"{MARK}}}]"#);
        let tail = r#""stream":true,"thinking":{"type":"adaptive","display":"summarized"},"output_config":{"effort":"high"},"max_tokens":0}"#;
        format!(r#"{{"model":"供应商/模型😀",{system},"messages":[{}],"tools":{tools},{tail}"#, all.join(","))
    };
    let picture = r#"[{"type":"text","text":"画好了"},{"type":"image","source":{"type":"base64","media_type":"image/png","data":"aW1hZ2UhIQ=="}}]"#;
    let gone = format!(r#"[ {{"type":"text","text":"{}"}}]"#, prompt::IMAGE_GONE_RAW);
    for seen in [8, 10, 12] {
        assert_eq!(sent_to(&log, seen, &route, "系统\n提示", true, None), sees(&want(picture, &gone, seen)), "{seen}");
    }
    // 看不了图的，每张图一句占位的话。
    let none = prompt::IMAGE_OMITTED_RAW;
    assert_eq!(sent_to(&log, 8, &route, "系统\n提示", false, None), want(&format!(r#""画好了\n{none}""#), &format!(r#""{none}""#), 8));
    // 没有系统提示的整格不写；写摘要的接在最后那块字里。
    let asks = sent_to(&log, 10, &route, "", true, Some("要求😀"));
    assert!(!asks.contains("\"system\"") && asks.contains(prompt::SUMMARIZE[0]) && asks.matches(MARK).count() == 3, "{asks}");
    // 打点挪地方，别的一个字节都不变：每一次请求都是下一次的开头。
    let cut = |seen| {
        let s = sent_to(&log, seen, &route, "系统", true, None).replace(MARK, "");
        s[..s.find(r#"],"tools""#).unwrap()].trim_end_matches("]}").to_owned()
    };
    let all: Vec<String> = [1, 5, 8, 10, 12].map(cut).into();
    assert!(all.windows(2).all(|w| w[1].starts_with(w[0].strip_suffix("\"}").unwrap_or(&w[0]))), "{all:#?}");
}

/// 人这一边的各条消息，最后一块打没打点（补的结果不算；只有补的结果的是 `None`）。别的块上都不许有。
fn marked(body: &str) -> Vec<Option<bool>> {
    let messages = body.split_once(r#""messages":["#).unwrap().1.rsplit_once(r#"],"tools":"#).unwrap().0;
    let side = |m: &str| {
        let own = m.split(r#"{"role":"assistant""#).next().unwrap();
        let mut blocks: Vec<&str> = own.split(r#"{"type":"t"#).skip(1).filter(|b| !b.contains(prompt::NO_RESULT_RAW)).collect();
        let last = blocks.pop().map(|b| b.contains(MARK));
        assert!(!blocks.iter().any(|b| b.contains(MARK)), "{own}");
        last
    };
    messages.split(r#"{"role":"user","content":["#).skip(1).map(side).collect()
}

/// 工具结果后面夹着一行不发的（断掉的请求用掉的、只有思考的回答、压缩）：打点的还是那条结果。夹着坏行的，点在说它的那句话上。
#[test]
fn a_row_that_is_not_sent_does_not_take_the_mark_away() {
    let call = |id: &str| format!(r#"{{"id":"{id}","name":"shell","args":"{{}}"}}"#);
    let out = |id: &str| rec(|v| log::tool(v, id, "shell", true, "输出😀", None, ""));
    let spent = r#"{"k":"spent","usage":{"input":1,"output":1,"cache_read":0,"cache_write":0},"model":"供应商/m","at":1766233801500}"#;
    let compact = r#"{"k":"compact","upto":1,"trigger":"auto","summary":"","before":9,"after":3,"list":1}"#;
    let route = Route::to(String::new(), "供应商/m", "high", "").anthropic();
    let bad = b"{\"k\":\"tool\",oops}".to_vec();
    for (k, row) in [spent.into(), signed("供应商/甲", "只想了😀", "", ""), compact.into(), bad.clone()].iter().enumerate() {
        for times in 1..=3 {
            let mut lines = vec![rec(|v| log::user(v, "", "开始", ""))];
            for id in ["a", "b", "c"] {
                // 坏的一行夹在两条结果中间，是其中的一条。
                let asked = [call(id), call(&format!("{id}2")), call(&format!("{id}3"))];
                lines.push(signed("供应商/甲", "想", "", &asked[..if *row == bad { 3 } else { 1 }].join(",")));
                lines.push(out(id));
                lines.extend(vec![row.clone(); if *row == bad { 1 } else { times }]);
                if *row == bad {
                    lines.push(out(&format!("{id}3")));
                }
            }
            let path = test_dir(&format!("body-ant-hushed-{k}-{times}")).join("log.jsonl");
            std::fs::write(&path, [lines.join(&b'\n'), b"\n".to_vec()].concat()).unwrap();
            let log = Log::open(&path, &mut Enc::by(&route.how())).unwrap();
            let body = sent_to(&log, lines.len(), &route, "系统", false, None);
            assert_eq!(marked(&body), [Some(false), Some(false), Some(true), Some(true)], "{k} {times}: {body}");
            assert_eq!(body.matches(MARK).count(), 3, "{k} {times}: {body}");
        }
    }
}

/// 一段参数、一个编号、一次调用几十个工具：正文总是真的 JSON，长度和报的一样（[`sent_to`]），打点不超过四处。
#[test]
fn anthropic_marks_never_pile_up() {
    let mut lines = vec![rec(|v| log::user(v, "", "开始", ""))];
    for i in 0..30 {
        let id = |k: usize| format!("call.{i}:{k}");
        let calls: Vec<String> = (0..i % 13).map(|k| format!(r#"{{"id":"{}","name":"shell","args":"{{\"n\":{k}}}"}}"#, id(k))).collect();
        lines.push(signed("供应商/甲", &"想😀".repeat(i % 5), ["", "说一句"][(calls.is_empty() || i % 2 == 0) as usize], &calls.join(",")));
        // 有的结果没有；连着两轮，第二条结果坏了。
        for k in (0..calls.len()).filter(|k| (i + k) % 7 > 0) {
            lines.push(if k == 1 && i % 6 > 3 { b"{\"k\":\"tool\",oops}".to_vec() } else { rec(|v| log::tool(v, &id(k), "shell", k % 3 > 0, &"输出😀".repeat(k), None, "")) });
        }
        // 不发的行：断掉的请求用掉的、只有思考的回答。
        if i % 5 > 2 {
            lines.push(r#"{"k":"spent","usage":{"input":1,"output":1,"cache_read":0,"cache_write":0},"model":"供应商/m"}"#.into());
        }
        if i % 7 > 4 {
            lines.push(signed("供应商/甲", "只想了", "", ""));
        }
        if i % 4 == 3 {
            lines.push(b"{\"k\":\"tool\",oops}".to_vec());
        }
        if calls.is_empty() || i % 3 == 0 {
            lines.push(rec(|v| log::user(v, "", "接着说", "")));
        }
    }
    let route = Route::to(String::new(), "供应商/m", "high", "").anthropic();
    // 坏行要写成文件再打开才认得出来。
    let path = test_dir("body-ant-marks").join("log.jsonl");
    std::fs::write(&path, [lines.join(&b'\n'), b"\n".to_vec()].concat()).unwrap();
    let log = Log::open(&path, &mut Enc::by(&route.how())).unwrap();
    for seen in 1..=lines.len() {
        let body = sent_to(&log, seen, &route, "系统", false, None);
        // 末尾的一条和最后一条回答前面的那一条打点，别的都不打；还有系统提示一处。
        let (marks, open) = (marked(&body), body.rfind(r#"{"role":"user""#) > body.rfind(r#"{"role":"assistant""#));
        assert!(marks.iter().rev().enumerate().all(|(k, m)| m.is_none_or(|m| m == (k < 1 + open as usize))), "{seen}: {marks:?} {body}");
        assert!(body.matches(MARK).count() <= 3, "{seen}: {body}");
        // 每个调用都有一个结果，一个不多。
        assert_eq!(body.matches(r#""type":"tool_use""#).count(), body.matches(r#""type":"tool_result""#).count(), "{seen}");
    }
}

/// 随便几件工具，名字、说明、参数长短都有，配着随便哪几件自带的、哪种接口、平常的和写摘要的请求：说好的长度就是写出来的，不管一次读多少、写多少；
/// 照登记的先后；重发、历史变长以后，前面的一个字节都不变。
#[test]
#[cfg(feature = "agent")]
fn any_tools_of_the_host_are_as_long_as_they_say() {
    let mut seed = 20261225u32;
    let mut dice = |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 3) % n
    };
    let row = |s: &str| s.as_bytes().to_vec();
    let mut lines = vec![rec(|v| log::user(v, "", "头一句😀", "")), row(r#"{"k":"assistant","text":"好","calls":[{"id":"a","name":"t0","args":"{}"}]}"#), row(r#"{"k":"tool","id":"a","name":"t0","ok":true,"output":"完了\n"}"#), row(r#"{"k":"end","reason":"completed"}"#)];
    let plain = Route::to(String::new(), "供应商/m", "high", "");
    let routes = [plain.clone(), plain.clone().responses(None), plain.anthropic()];
    // 哪一种接口的，日志就照它数。
    let logs = |name: &str, lines: &[Vec<u8>]| routes.clone().map(|route| {
        let mut log = Log::open(&test_dir(&format!("{name}-{}", route.api() as u8)).join("log.jsonl"), &mut Enc::by(&route.how())).unwrap();
        lines.iter().for_each(|l| log.put_raw(l, &mut Enc::by(&route.how())).unwrap());
        log
    });
    let short = logs("body-any-kit", &lines);
    lines.extend([row(r#"{"k":"compact","upto":3,"summary":"","list":1}"#), row(r#"{"k":"user","text":"接着说"}"#)]);
    let long = logs("body-any-kit-fold", &lines);
    for round in 0..400 {
        let api = dice(3) as usize;
        let route = &routes[api];
        let off = preset::TYPED | dice(2) as u32 * (1 << preset::TOOL) | dice(2) as u32 * preset::SHELL | dice(2) as u32 * preset::VIEW;
        let kit: Rc<[Def]> = (0..dice(6)).map(|k| {
            let (deep, mut head) = (dice(40) as usize, format!("\"name\":\"t{k}\",\"description\":").into_bytes());
            json::esc(&"说明😀 \"引号\" \\ \n".repeat(dice(300) as usize), &mut head);
            Def { head, schema: format!("{}{{ \"type\" : \"object\", \"x\" : {}\"{}\"{} }}\n", " ".repeat(dice(3) as usize), "[".repeat(deep), "深😀".repeat(dice(2000) as usize), "]".repeat(deep)) }
        }).collect();
        let (log, vision, helped, sum) = (&[&short, &long][dice(2) as usize][api], dice(2) > 0, dice(2) > 0, [None, Some("写短一点")][dice(2) as usize]);
        let mut send = |kit: &Rc<[Def]>| {
            let (mut io, room) = (vec![0; [16, 61, 4096, 8192][dice(4) as usize]], api::LIT + 2 + dice(9000) as usize);
            let mut plan = Plan::new(log, log.len(), folded(log, 8192), route, 0, &"系统".into(), vision, off, sum, "s", &mut [0; 8192]);
            plan.equip(kit);
            plan.aided(helped);
            let (len, mut all, mut out) = (plan.len(), Vec::new(), Vec::with_capacity(room));
            while Body::new(&mut plan, log).fill(&mut io, &mut out) {
                all.append(&mut out);
            }
            all.append(&mut out);
            assert_eq!(all.len() as u64, len, "第 {round} 次");
            String::from_utf8(all).unwrap()
        };
        let body = send(&kit);
        assert!(legal(&body) && paired(&body), "第 {round} 次");
        assert_eq!(send(&kit), body);
        // 去掉宿主的几件，就是没有登记的那一份。
        let bare = send(&Rc::default());
        let at = body.bytes().zip(bare.bytes()).take_while(|(a, b)| a == b).count();
        let same = body.bytes().rev().zip(bare.bytes().rev()).take_while(|(a, b)| a == b).count();
        assert!(kit.is_empty() == (body == bare) && at + same >= bare.len() - "[]".len());
        let mut from = at.saturating_sub(40);
        for d in kit.iter() {
            for part in [&d.head[..], d.schema.as_bytes()] {
                from += body.as_bytes()[from..].windows(part.len()).position(|w| w == part).unwrap_or_else(|| panic!("第 {round} 次少了一段")) + part.len();
            }
        }
    }
}

/// 命令运行时插的话，旧版当场写进日志，落在调用和结果中间。结果照发、紧跟着调用，话排在它们后面。
#[test]
fn a_message_sent_while_a_command_ran_goes_after_its_results() {
    let path = test_dir("body-between-img").join("图.png");
    std::fs::write(&path, b"image!!").unwrap();
    let img = ImageRef { blob: "", path: path.to_str().unwrap(), mime: "image/png", size: 7, width: 3, height: 2 };
    let two = [CallRef { id: "a", name: "shell", args_raw: b"{}" }, CallRef { id: "b", name: "view", args_raw: b"{}" }];
    let said = |text: &'static str| rec(|v| log::user(v, "", text, ""));
    let asked = || rec(|v| log::assistant(v, b"", b"", &two, &USAGE, "m", None, 9));
    let done = |id: &str, img: Option<&ImageRef>| rec(|v| log::tool(v, id, "shell", true, &format!("结果{id}😀"), img, ""));
    let call = |id: &str, name: &str| format!(r#"{{"id":"{id}","type":"function","function":{{"name":"{name}","arguments":"{{}}"}}}}"#);
    let head = format!(r#"{{"role":"user","content":"开工"}},{{"role":"assistant","content":null,"tool_calls":[{},{}]}}"#, call("a", "shell"), call("b", "view"));
    let out = |id: &str, text: &str| format!(r#",{{"role":"tool","tool_call_id":"{id}","content":"{text}"}}"#);
    let user = |text: &str| format!(r#",{{"role":"user","content":"{text}"}}"#);
    let [a, b] = ["a", "b"].map(|id| out(id, &format!("结果{id}😀")));
    let lost = |id| out(id, prompt::NO_RESULT_RAW);
    let ended = |k: usize, text: &str| user(&format!("先停一下😀\\n{}{text}", prompt::ended(k)));
    // 日志，请求里 `开工` 那一轮以后的部分。
    let cases = [
        // 插在两个结果中间，插了两句，插在头一个结果前面。
        (vec![done("a", None), said("先停一下😀"), done("b", None)], [&a[..], &b, &user("先停一下😀")].concat()),
        (vec![said("先停一下😀"), done("a", None), said("也看看图"), done("b", None)], [&a[..], &b, &user("先停一下😀\\n也看看图")].concat()),
        // 结果没有来全：这一轮结束了，又有了新的回答，日志到这里为止。
        (vec![said("先停一下😀"), done("a", None), rec(|v| log::end(v, "aborted", None)), said("继续")], [&a[..], &lost("b"), &ended(2, "继续")].concat()),
        (vec![done("a", None), said("先停一下😀"), rec(|v| log::assistant(v, "好".as_bytes(), b"", &[], &USAGE, "m", None, 9))], [&a[..], &lost("b"), &user("先停一下😀"), r#",{"role":"assistant","content":"好"}"#].concat()),
        (vec![said("先停一下😀")], [&lost("a")[..], &lost("b"), &user("先停一下😀")].concat()),
        // 坏了的一行占一个结果，只说一次。
        (vec![said("先停一下😀"), "坏了😀".as_bytes().to_vec(), done("b", None)], [&b[..], &lost("a"), &user(r"先停一下😀\n<log-damaged>Line 4 of the session log is not a JSON object and was skipped.</log-damaged>\n")].concat()),
    ];
    for (k, (more, want)) in cases.into_iter().enumerate() {
        let lines = [vec![said("开工"), asked()], more].concat();
        let path = test_dir(&format!("body-between-{k}")).join("log.jsonl");
        std::fs::write(&path, [&lines.join(&b'\n')[..], b"\n"].concat()).unwrap();
        let log = Log::peek(&path, &mut Enc::meter(false)).unwrap();
        let got = render(&log, log.len(), "", false);
        assert!(paired(&got), "第 {k} 种：{got}");
        assert_eq!(got, wrap(&(head.clone() + &want), ""), "第 {k} 种");
        let route = Route::to(String::new(), "供应商/模型😀", "", "").responses(None);
        let items = sent_to(&Log::peek(&path, &mut Enc::by(&route.how())).unwrap(), log.len(), &route, "", false, None);
        assert!(paired(&items), "第 {k} 种：{items}");
        let route = Route::to(String::new(), "供应商/模型😀", "", "").anthropic();
        let blocks = sent_to(&Log::peek(&path, &mut Enc::by(&route.how())).unwrap(), log.len(), &route, "系统", false, None);
        assert!(paired(&blocks) && blocks.matches(MARK).count() < 4, "第 {k} 种：{blocks}");
    }
    // 图跟在这一串结果后面，在话的前面。
    let log = build("body-between-img-log", &[said("开工"), asked(), done("a", Some(&img)), said("先停一下😀"), done("b", None), said("还有")]);
    let got = render(&log, 6, "", true);
    let pic = r#",{"role":"user","content":[{"type":"text","text":"Images and files returned by the tool calls above.\n"},{"type":"image_url","image_url":{"url":"data:image/png;base64,aW1hZ2UhIQ=="}}]}"#;
    assert_eq!(got, sees(&wrap(&[&head[..], &a, &b, pic, &user("先停一下😀\\n还有")].concat(), "")));
}

/// 换了接口、换了一家：就地重数的，和照新的从头数的一样。换回来，思考又带得上。
#[test]
fn recounting_in_place_is_the_same_as_counting_from_the_start() {
    let img = ImageRef { blob: "", path: "/没有", mime: "image/png", size: 7, width: 3, height: 2 };
    let mut lines = vec![rec(|v| log::user(v, "", "问😀", ""))];
    for i in 0..40 {
        let call = r#"{"id":"c","name":"shell","args":"{}"}"#;
        lines.push(sealed(["甲/m", "乙/m"][i % 2], &"想😀".repeat(i * 7), ["", "说一句"][i % 3 / 2], call));
        lines.push(rec(|v| log::tool(v, "c", "shell", i % 5 > 0, &"输出，结尾是中文".repeat(i), (i % 4 == 0).then_some(&img), "")));
        lines.push(rec(|v| log::assistant(v, "没有密文😀".as_bytes(), "想".as_bytes(), &[], &USAGE, "甲/m", None, 9)));
        lines.push(rec(|v| log::end(v, "completed", None)));
        lines.push(rec(|v| log::user(v, "", "再问", "")));
    }
    // 每一条的后面再来一条 anthropic 的。
    for i in 0..20 {
        lines.push(signed(["甲/m", "乙/m"][i % 2], &"想😀".repeat(i * 3), "好了", ""));
        lines.push(rec(|v| log::user(v, "", "再问", "")));
    }
    let to = |model: &str| Route::to(String::new(), model, "", "").responses(None).how();
    let (chat, one, two) = (How::default(), to("甲/x"), to("乙/x"));
    let ant = Route::to(String::new(), "甲/x", "", "").anthropic().how();
    let half = lines.len() - 20;
    let mut log = log_by("body-recount", &lines, &chat);
    let got = |log: &Log| log.entries().iter().map(|e| (e.kind, e.enc, e.n, e.flags)).collect::<Vec<_>>();
    let mut before = Api::Chat;
    let mut kept = Vec::new();
    let all = usize::MAX;
    for (k, (how, bare)) in [(&one, 0), (&two, 0), (&one, all), (&ant, 0), (&ant, half), (&chat, 0), (&two, 0), (&ant, all), (&one, 0), (&chat, 0)].into_iter().enumerate() {
        let mut r = Recount::new(&mut log, before, how.clone(), bare);
        let mut io = [8192, 100, 61][k % 3];
        let mut buf = vec![0; core::mem::take(&mut io)];
        let mut turns = 0;
        while recount(&mut r, &mut log, &mut buf).is_some() {
            turns += 1;
            assert!(turns < 1_000_000);
        }
        let [none, own] = [How { unsealed: true, ..how.clone() }, how.clone()].map(|how| got(&log_by(&format!("body-recount-{k}"), &lines, &how)));
        let bare = bare.min(lines.len());
        assert_eq!(got(&log), [&none[..bare], &own[bare..]].concat(), "第 {k} 回");
        kept.push(log.entries().iter().filter(|e| e.kind == log::ASSISTANT && e.flags & 96 == 96).count());
        before = how.api;
    }
    assert_eq!(kept, [20, 20, 0, 10, 5, 0, 20, 0, 20, 0]);
}

/// 插的话落在调用和结果中间，结果还带图：三种接口都是结果先排齐，话在后面。anthropic 连 `system` 打三处点，每一轮都打在话上会超过四处。
#[test]
fn words_between_calls_and_results_for_every_api() {
    let path = test_dir("body-woven-img").join("图.png");
    std::fs::write(&path, b"image!!").unwrap();
    let img = ImageRef { blob: "", path: path.to_str().unwrap(), mime: "image/png", size: 7, width: 3, height: 2 };
    let turn = |k: usize, lines: &mut Vec<Vec<u8>>| {
        let ids = [format!("a{k}"), format!("b{k}")];
        let calls = [0, 1].map(|j| CallRef { id: &ids[j], name: "view", args_raw: b"{}" });
        lines.push(rec(|v| log::assistant(v, b"", b"", &calls, &USAGE, "m", None, 9)));
        lines.push(rec(|v| log::tool(v, &ids[0], "view", true, "结果甲😀", Some(&img), "")));
        lines.push(rec(|v| log::user(v, "", &format!("插话{k}，结尾是中文"), "")));
        lines.push(rec(|v| log::tool(v, &ids[1], "view", true, "结果乙😀", Some(&img), "")));
    };
    let mut lines = vec![rec(|v| log::user(v, "", "开始", ""))];
    for k in 0..3 {
        turn(k, &mut lines);
    }
    let to = || Route::to(String::new(), "供应商/m", "high", "");
    for (k, route) in [to(), to().responses(None), to().anthropic()].into_iter().enumerate() {
        let log = log_by(&format!("body-woven-{k}"), &lines, &route.how());
        for vision in [false, true] {
            let body = sent_to(&log, lines.len(), &route, "系统", vision, None);
            assert!(paired(&body) && body.matches(MARK).count() == [0, 0, 3][k], "{body}");
            assert_eq!([body.matches("结果甲").count(), body.matches("结果乙").count(), body.matches("插话").count(), body.matches("no recorded").count()], [3, 3, 3, 0], "{body}");
        }
    }
}

/// 两句话里、同一句话里的图叫一样的名字（在别的会话里贴的，暂存着带过来）：发出去的还是各自的那一张。
#[test]
fn pictures_of_the_same_name_are_each_sent() {
    let dir = test_dir("body-same-name");
    let item = |bytes: &str| {
        std::fs::write(dir.join(bytes), bytes).unwrap();
        format!(r#"{{"name":"图片 1","path":"{}","type":"image/png","size":3}}"#, dir.join(bytes).display())
    };
    let [a, b, c] = ["AAA", "BBB", "CCC"].map(item);
    let path = dir.join("log.jsonl");
    std::fs::write(&path, format!("{{\"k\":\"user\",\"text\":\"[图片 1]\",\"images\":[{a}]}}\n{{\"k\":\"user\",\"text\":\"[图片 1]和[图片 1]😀\",\"images\":[{b},{c}]}}\n")).unwrap();
    let log = Log::open(&path, &mut Enc::meter(false)).unwrap();
    let all = render(&log, log.len(), "", true);
    let sent: Vec<&str> = all.split(";base64,").skip(1).map(|s| &s[..4]).collect();
    assert_eq!(sent, ["QUFB", "QkJC", "Q0ND"], "{all}");
}

/// 以前的会话里的大图，AI 看过的、人贴的都换成一句说明，不超过的照发；旧版早先替它缩小过一份、那一份还在的，发那一份。没有记宽高的，照文件量；
/// 量不出的照发。
#[test]
fn an_image_over_the_limit_is_left_out_unless_the_old_version_made_a_smaller_one() {
    let dir = test_dir("body-img-big");
    let (blob, small) = ("ab".repeat(32), "cd".repeat(32));
    let [at, less] = [&blob, &small].map(|b| pics::dir(&dir, b).join(b));
    for d in [&at, &less, &dir.join("sessions/x/log.jsonl")] {
        std::fs::create_dir_all(d.parent().unwrap()).unwrap();
    }
    std::fs::write(&less, "缩小的😀").unwrap();
    let png = |w: u32, h: u32| [&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..], &w.to_be_bytes(), &h.to_be_bytes(), "其余的😀".as_bytes()].concat();
    let has = |w: u32, h: u32| format!(r#""width":{w},"height":{h},"#);
    let ok = format!("ok {small}\n");
    let bad = [String::from("no\n"), format!("ok {}\n", "ef".repeat(32)), format!("ok {}", &small[1..]), format!("ok ../{}", &small[3..]), format!("ok {small}{small}"), String::new()];
    // 记着的宽高，文件里的（记着的算数，不去读），旁边那个小文件；发出去的是原来的（1）、缩小的（2），还是都不发（0）。
    let mut cases = vec![
        (has(2000, 2000), png(3000, 3000), None, 1),
        (has(2001, 1), png(1, 1), None, 0),
        (has(1, 2001), png(1, 1), None, 0),
        (has(2000, 1), png(1, 1), Some(&ok), 1),
        (has(3840, 2160), png(1, 1), Some(&ok), 2),
        (String::new(), png(2000, 1), None, 1),
        (has(0, 0), png(1, 2001), None, 0),
        (String::new(), png(2001, 1), Some(&ok), 2),
        (String::new(), "量不出，结尾是中文".into(), Some(&ok), 1),
        // 原来的那一份没了，太大的还是说太大，缩小的照发。
        (has(2001, 1), Vec::new(), None, 0),
        (has(2001, 1), Vec::new(), Some(&ok), 2),
    ];
    cases.extend(bad.iter().map(|b| (has(2001, 1), png(1, 1), Some(b), 0)));
    let to = || Route::to(String::new(), "供应商/m", "", "");
    let (path, routes) = (dir.join("sessions/x/log.jsonl"), [to(), to().responses(None), to().anthropic()]);
    for (n, (side, bytes, note, want)) in cases.iter().enumerate() {
        let _ = (std::fs::remove_file(&at), std::fs::remove_file(at.with_extension("fit")));
        if !bytes.is_empty() {
            std::fs::write(&at, bytes).unwrap();
        }
        if let Some(note) = note {
            std::fs::write(at.with_extension("fit"), note).unwrap();
        }
        let image = format!(r#""images":[{{"blob":"{blob}","type":"image/png","size":{},{side}"name":"图片 1","path":"/没有/图.png"}}]"#, bytes.len());
        let seen = [r#"{"k":"user","text":"看图"}"#, r#"{"k":"assistant","calls":[{"id":"a","name":"view","args":"{}"}]}"#, &format!(r#"{{"k":"tool","id":"a","name":"view","ok":true,"output":"画😀",{image}}}"#)].join("\n");
        for (lines, (api, route)) in [seen, format!(r#"{{"k":"user","text":"[图片 1]",{image}}}"#)].iter().flat_map(|l| routes.iter().enumerate().map(move |r| (l, r))) {
            std::fs::write(&path, [lines, "\n"].concat()).unwrap();
            let log = Log::peek(&path, &mut Enc::by(&route.how())).unwrap();
            let all = sent_to(&log, log.len(), route, "", true, None);
            let has = |bytes: &[u8]| {
                let mut b = vec![if api == 2 { b'"' } else { b',' }];
                fmt::base64(bytes, &mut b);
                b.push(b'"');
                !bytes.is_empty() && all.contains(std::str::from_utf8(&b).unwrap())
            };
            let left = all.matches("An image was attached here, but it is over 2000 pixels per side, so it was left out.").count();
            assert_eq!((has(bytes), has("缩小的😀".as_bytes()), left, all.contains(prompt::IMAGE_GONE_RAW)), (*want == 1, *want == 2, (*want == 0) as usize, false), "{n} {api}：{all}");
        }
    }
}

/// 人贴的图：各种行随便怎么排，前面有没有检查点、模型看不看得了图、哪一种接口，都和直白地拼一遍的一样。图在那句话后面、同一条消息里，两头写着
/// 名字和路径。
#[test]
fn pasted_images_go_out_inside_the_message_they_came_with() {
    let dir = test_dir("body-pasted");
    let (kept, path) = (dir.join("图.png"), dir.join("log.jsonl"));
    std::fs::write(&kept, "存着的😀").unwrap();
    let at = kept.to_str().unwrap();
    let item = |name: &str, at: &str, size: u32, side: u32| format!(r#"{{"name":"{name}","path":"{at}","type":"image/jpeg","width":{side},"height":2,"size":{size}}}"#);
    let (one, gone, changed, big) = (item("图片 1", at, 13, 2000), item(r#"图\\片\"2\""#, "/没有/图.png", 13, 3), item("改过的", at, 12, 3), item("大的", at, 13, 2001));
    let row = |rest: &str| format!(r#"{{"k":{rest}}}"#);
    // 一行日志；人这一边写什么，`None` 是另一边的（空的是不发）。`\u{1}` 到 `\u{4}` 是那几张图，后三张没了、和存的时候不一样大、太宽。
    let rows = [
        (row(r#""user","text":"看着办""#), Some("看着办")),
        (row(r#""user","text":"换行结尾😀\n""#), Some(r"换行结尾😀\n")),
        (row(&format!(r#""user","text":"看[图片 1]😀","images":[{one}]"#)), Some("看[图片 1]😀\u{1}")),
        (row(&format!(r#""user","text":"两张\n","images":[{gone},{one}],"pasted":[]"#)), Some("两张\\n\u{2}\u{1}")),
        (row(&format!(r#""user","text":"改过","images":[{changed},{big}]"#)), Some("改过\u{3}\u{4}")),
        ("坏了".into(), Some("坏行")),
        // 默认多模态模型写成的文字：看得了图的模型读不到这一行。
        (row(r#""described","blob":"","name":"图\\片\"2\"","model":"b/乙","text":"一只猫😀","usage":{"input":1,"output":2}"#), Some(r#"<image-description name=\"图\\片\"2\"\">\n一只猫😀\n</image-description>\n"#)),
        // 写的就是上面头两张（没有存一份的，`blob` 是它的路径）：读得到它的请求里，那一张只说有，不说看不了。
        (row(&format!(r#""described","blob":"{at}","name":"图片 1","model":"b/乙","text":"一张截图\n""#)), Some(r#"<image-description name=\"图片 1\">\n一张截图\n</image-description>\n"#)),
        (row(r#""described","blob":"/没有/图.png","name":"图\\片\"2\"","model":"b/乙","text":"两只猫😀""#), Some(r#"<image-description name=\"图\\片\"2\"\">\n两只猫😀\n</image-description>\n"#)),
        (row(r#""assistant","reasoning":"只想了想""#), None),
        (row(r#""assistant","text":"回答，结尾是中文""#), None),
    ];
    let fold = [
        row(r#""user","text":"早先的😀""#),
        row(r#""assistant","text":"好""#),
        row(r#""end","reason":"completed""#),
        row(r#""compact","upto":3,"trigger":"manual","summary":"","list":1"#),
    ];
    let to = || Route::to(String::new(), "供应商/m", "", "");
    let routes = [to(), to().responses(None), to().anthropic()];
    let whole = |lines: &[&str], vision: bool, api: usize| {
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let route = &routes[api];
        let log = Log::peek(&path, &mut Enc::by(&route.how())).unwrap();
        let all = if api == 0 { render(&log, log.len(), "", vision) } else { sent_to(&log, log.len(), route, "", vision, None) };
        // anthropic 的打点：至多四处，人这一边最后说的，末尾那块字上有一处。
        if api == 2 {
            let history = &all[..all.find(r#"],"tools":"#).unwrap()];
            let last = history.rfind(r#"{"role":""#).map_or("", |i| &history[i..]);
            assert!(all.matches(MARK).count() <= 4 && (!last.contains(r#""user""#) || last.ends_with(&[MARK, "}]}"].concat())), "{all}");
        }
        let all = all.replace(MARK, "");
        all[all.find(":[").unwrap() + 2..all.find("],\"tools\":").unwrap()].to_owned()
    };
    let old = whole(&fold.each_ref().map(|s| &**s), false, 0);
    let old = old.strip_prefix(r#"{"role":"user","content":""#).unwrap().strip_suffix("\"}").unwrap();
    // 看得了的，图把字切成几段；看不了的，每张换成一句。
    let said = |api: usize| if api == 1 { r#"{"type":"input_text","text":""# } else { r#"{"type":"text","text":""# };
    let written = |s: &str, vision: bool, api: usize, told: [bool; 2]| {
        let image = [
            r#"{"type":"image_url","image_url":{"url":"data:image/jpeg;base64,@"}}"#,
            r#"{"type":"input_image","image_url":"data:image/jpeg;base64,@"}"#,
            r#"{"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":"@"}}"#,
        ][api].replace('@', "5a2Y552A55qE8J+YgA==");
        let image = [r#""},"#, &image, ",", said(api)].concat();
        let shown = |name: &str, at: &str, what: &str, told: bool| if vision { format!(r#"<image name=\"{name}\" path=\"{at}\">\n{what}</image>\n"#) } else { format!(r"An image was attached here ({name}, from {at}){}.\n", if told { "" } else { ", but this model cannot view images" }) };
        let lost = r"An image was attached here, but its file is no longer available.\n";
        let wide = r"An image was attached here, but it is over 2000 pixels per side, so it was left out.\n";
        s.replace('\u{1}', &shown("图片 1", at, &image, told[0])).replace('\u{2}', &shown(r#"图\\片\"2\""#, "/没有/图.png", lost, told[1])).replace('\u{3}', &shown("改过的", at, lost, false)).replace('\u{4}', &shown("大的", at, wide, false))
    };
    let mut met = 0;
    let mut roll = log::tests::dice(3);
    for pick in 0..600 {
        let (vision, folded, api) = (roll(4) > 0, roll(5) == 0, roll(3));
        let picked: Vec<&(String, Option<&str>)> = (0..4).map(|_| &rows[roll(rows.len())]).collect();
        let mut lines: Vec<&str> = if folded { fold.iter().map(|s| &**s).collect() } else { Vec::new() };
        let told = ["一张截图", "两只猫"].map(|s| picked.iter().any(|r| r.0.contains(s)));
        // 一条一条的消息；开着的那一条人说的，和它是不是要写成几段。
        let (mut all, mut open) = (Vec::new(), folded.then(|| (old.to_owned(), false)));
        for (line, said) in picked {
            lines.push(line);
            let Some(said) = said else {
                if line.contains("回答") {
                    all.extend(open.take().map(Ok));
                    all.push(Err(if api == 2 { r#"{"role":"assistant","content":[{"type":"text","text":"回答，结尾是中文"}]}"# } else { r#"{"role":"assistant","content":"回答，结尾是中文"}"# }.to_owned()));
                }
                continue;
            };
            if vision && said.starts_with("<image-d") {
                continue;
            }
            let (text, parts) = open.get_or_insert_default();
            if !text.is_empty() && !text.ends_with(r"\n") {
                text.push_str(r"\n");
            }
            if *said == "坏行" {
                *text += &format!(r"<log-damaged>Line {} of the session log is not a JSON object and was skipped.</log-damaged>\n", lines.len());
            } else {
                let (words, images) = said.split_at(said.find(['\u{1}', '\u{2}', '\u{3}', '\u{4}']).unwrap_or(said.len()));
                let gap = if images.is_empty() || words.ends_with(r"\n") { "" } else { r"\n" };
                *text += &written(&[words, gap, images].concat(), vision, api, told);
                *parts |= vision && !images.is_empty();
            }
        }
        all.extend(open.map(Ok));
        let want: Vec<String> = all.into_iter().map(|m| match m {
            Ok((text, parts)) if parts || api == 2 => { met += 1; format!(r#"{{"role":"user","content":[{}{text}"}}]}}"#, said(api)) }
            Ok((text, _)) => format!(r#"{{"role":"user","content":"{text}"}}"#),
            Err(reply) => reply,
        }).collect();
        assert_eq!(whole(&lines, vision, api), want.join(","), "{pick}：{lines:#?}");
    }
    assert!(met > 300, "{met}");
}

/// 落在调用和结果中间的话（旧版命令运行时当场写的），带不带图、结果齐不齐、后面又有没有几轮，发出去的都和等结果齐了再写的一个字不差；三种接口都是。
/// anthropic 的打点不超过四处。
#[test]
fn words_between_calls_and_results_go_out_as_if_said_after_them() {
    let kept = test_dir("body-mixed-img").join("图.png");
    std::fs::write(&kept, "存着的😀").unwrap();
    let img = ImageRef { blob: "", path: kept.to_str().unwrap(), mime: "image/png", size: 13, width: 3, height: 2 };
    let pic = |at: &str| format!(r#","images":[{{"name":"图片 1","path":"{at}","type":"image/png","size":13}}]"#);
    let pics = [String::new(), pic(img.path), pic("/没有/图.png"), pic(img.path).replace("}]", &["},", &pic(img.path)[11..]].concat())];
    let to = || Route::to(String::new(), "供应商/m", "high", "");
    let routes = [to(), to().responses(None), to().anthropic()];
    let mut roll = log::tests::dice(9);
    let mut met = [0; 4];
    for n in 0..40 {
        let begin = rec(|v| log::user(v, "", "开始", &pics[roll(4)]));
        let (mut mixed, mut sorted) = (vec![begin.clone()], vec![begin]);
        for k in 0..1 + roll(3) {
            let ids: Vec<String> = (0..1 + roll(3)).map(|j| format!("c{k}{j}")).collect();
            let calls: Vec<CallRef> = ids.iter().map(|id| CallRef { id, name: "view", args_raw: b"{}" }).collect();
            let asked = rec(|v| log::assistant(v, b"", b"", &calls, &USAGE, "m", None, 9));
            mixed.push(asked.clone());
            sorted.push(asked);
            let mut later = Vec::new();
            for id in &ids {
                while roll(2) == 0 {
                    let which = roll(4);
                    met[which] += 1;
                    let said = rec(|v| log::user(v, "", ["插的话😀", "插的话\n"][roll(2)], &pics[which]));
                    mixed.push(said.clone());
                    later.push(said);
                }
                if roll(5) > 0 {
                    let done = rec(|v| log::tool(v, id, "view", roll(3) > 0, "结果，结尾是中文", (roll(2) == 0).then_some(&img), ""));
                    mixed.push(done.clone());
                    sorted.push(done);
                }
            }
            sorted.extend(later);
            if roll(3) == 0 {
                let more = [rec(|v| log::end(v, "aborted", None)), rec(|v| log::user(v, "", "接着", &pics[roll(4)]))];
                mixed.extend(more.clone());
                sorted.extend(more);
            }
        }
        assert_eq!(mixed.len(), sorted.len());
        for (api, route) in routes.iter().enumerate() {
            let vision = roll(4) > 0;
            let [got, want] = [&mixed, &sorted].map(|l| sent_to(&log_by(&format!("body-mixed-{api}"), l, &route.how()), l.len(), route, "系统", vision, None));
            assert_eq!(got, want, "{n} {api}");
            assert!(legal(&got) && paired(&got) && got.matches(MARK).count() <= 4, "{n} {api} {got}");
        }
    }
    assert!(met.iter().all(|&m| m > 10), "{met:?}");
}
