use super::*;
use crate::core::api::enc::{Enc, LIT};
use crate::core::log::Measure;
use crate::testkit::legal;

fn how(api: Api, who: &str) -> How {
    How { api, who: Some(format!("\"{who}/").into()), commentary: false, unsealed: false }
}

fn wire(line: &str, who: &str) -> (String, Meta) {
    wire_by(Api::Responses, line, who)
}

/// 一行数一遍、写一遍，照几种块长、几种发送缓冲的大小：写出来的都一样，长度和数的一样。
fn wire_by(api: Api, line: &str, who: &str) -> (String, Meta) {
    wire_as(&how(api, who), line)
}

fn wire_as(how: &How, line: &str) -> (String, Meta) {
    let src = line.as_bytes();
    let mut first: Option<(Vec<u8>, Meta)> = None;
    for (block, room) in [(src.len(), 1 << 16), (1, LIT + 1), (2, LIT + 30), (3, 4096), (7, LIT + 2), (61, LIT + 200), (4096, 8192)] {
        let mut count = Row::count(how);
        src.chunks(block).for_each(|b| _ = count.encode(b, &mut Vec::new()));
        assert_eq!(count.st, DONE, "{line}");
        let m = count.meta;
        let (mut all, mut out) = (Vec::new(), Vec::with_capacity(room));
        let mut row = Row::write(how.api, m.flags);
        let (room, mut st, mut at, mut len, mut reads) = (out.capacity(), RUN, 0, 0, 0);
        while st == RUN {
            (at, len, st) = row.encode(&src[at as usize..(at as usize + block).min(src.len())], &mut out);
            assert_eq!(out.capacity(), room, "发送缓冲不许变长");
            if http::room(&out) <= LIT {
                all.append(&mut out);
            }
            reads += 1;
            assert!(reads < 1000 + 8 * src.len(), "走不完：{line}");
        }
        all.append(&mut out);
        assert_eq!((st, all.len() as u32, len), (DONE, m.enc, m.enc), "块长 {block}：{line}\n{}", String::from_utf8_lossy(&all));
        let got = (all, m);
        assert_eq!(first.get_or_insert_with(|| got.clone()), &got, "块长 {block}、缓冲 {room}：{line}");
    }
    let (out, m) = first.unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(json::valid(&format!("[{out}]")), "{out}");
    (out, m)
}

/// 旧版写下的一条：思考、说一句、思考、调用，密文各是各的。
#[test]
fn a_reply_with_sealed_thoughts_goes_back_item_by_item() {
    let line = r#"{"k":"assistant","reasoning":"先想😀再想\n","text":"看一眼\ud83d\ude00好了","calls":[{"id":"call_1","name":"shell","args":"{\"command\":\"ls 目录😀\"}"},{"id":"call_2","name":"view","args":"{}"}],"kept":{"family":"openai-responses","items":[{"reasoning":10,"id":"rs_1","encrypted_content":"gAAA+/=1"},{"text":13,"phase":"commentary"},{"call":0},{"reasoning":7,"id":"rs_2","encrypted_content":"gAAA2"},{"text":6},{"call":1}]},"usage":{"input":1},"model":"openai/gpt-5.6","at":3}"#;
    let calls = r#"{"type":"function_call","call_id":"call_1","name":"shell","arguments":"{\"command\":\"ls 目录😀\"}"},{"type":"function_call","call_id":"call_2","name":"view","arguments":"{}"}"#;
    let (got, m) = wire(line, "openai");
    assert_eq!(
        got,
        String::from(r#"{"type":"reasoning","id":"rs_1","summary":[{"type":"summary_text","text":"先想😀"}],"encrypted_content":"gAAA+/=1"},"#)
            + r#"{"role":"assistant","phase":"commentary","content":"看一眼\ud83d\ude00"},"#
            + r#"{"type":"reasoning","id":"rs_2","summary":[{"type":"summary_text","text":"再想\n"}],"encrypted_content":"gAAA2"},"#
            + r#"{"role":"assistant","content":"好了"},"#
            + calls
    );
    assert_eq!((m.n, m.flags), (2, OWN | log::THOUGHT | log::INKED));

    // 换了一家、别的接口记的、回答的长度对不上的：只带字和调用。
    let plain = format!(r#"{{"role":"assistant","content":"看一眼\ud83d\ude00好了"}},{calls}"#);
    for (from, to) in [
        ("openai/gpt", "openai2/gpt"), ("openai/gpt", "x"), ("openai-responses", "openai-chat"), ("openai-responses", "openai-responses2"),
        (r#""text":6"#, r#""text":99999999999999999999"#), (r#""items""#, r#""blocks""#),
    ] {
        assert!(line.contains(from));
        let (got, m) = wire(&line.replace(from, to), "openai");
        assert_eq!((got.as_str(), m.flags & OWN), (plain.as_str(), log::KEPT), "{from} 换成 {to}");
    }
    // 是这一家的，思考的长度对不上、缺编号或者密文，或者它说过不认：思考都不带，每一段话还是带着自己的 `phase`。
    let phased = [r#"{"role":"assistant","phase":"commentary","content":"看一眼\ud83d\ude00"},{"role":"assistant","content":"好了"},"#, calls].concat();
    for (from, to) in [(r#""reasoning":7"#, r#""reasoning":8"#), (r#""id":"rs_2","#, ""), (r#""rs_2""#, r#""""#), (r#","encrypted_content":"gAAA2""#, ""), ("gAAA2", "")] {
        assert!(line.contains(from));
        let (got, m) = wire(&line.replace(from, to), "openai");
        assert_eq!((got.as_str(), m.flags & OWN), (phased.as_str(), log::KEPT), "{from} 换成 {to}");
    }
    let refused = How { unsealed: true, ..how(Api::Responses, "openai") };
    let (bald, m) = wire_as(&refused, line);
    assert_eq!((bald.as_str(), m.n, m.flags & OWN), (phased.as_str(), 2, log::KEPT));
    // 不是这一家写的，照旧接成一段。
    assert_eq!(wire_as(&refused, &line.replace("openai/gpt", "x")).0, plain);
    // 真有的字比各段说的多：断在半句，那半句接在最后。
    let short = line.replace(r#""text":6"#, r#""text":3"#);
    let halves = r#"{"role":"assistant","content":"好"},{"role":"assistant","content":"了"},"#;
    assert_eq!(wire(&short, "openai").0, got.replace(r#"{"role":"assistant","content":"好了"},"#, halves));
    // 外面改成断在一个字中间的：那个字写完，出来的比数的短，还是合法的。差的由拼请求的一方补空格。
    let short = line.replace(r#""text":6"#, r#""text":5"#);
    let mut count = Row::count(&how(Api::Responses, "openai"));
    count.encode(short.as_bytes(), &mut Vec::new());
    let (mut row, mut out) = (Row::write(Api::Responses, count.meta.flags), Vec::with_capacity(1 << 16));
    let (mut at, mut st) = (0, RUN);
    while st == RUN {
        (at, _, st) = row.encode(&short.as_bytes()[at as usize..], &mut out);
    }
    assert!(out == got.as_bytes() && count.meta.enc as usize > out.len());
}

/// `kept` 里没有那个数组的（别的程序写的、写坏的）：和没有 `kept` 一样，不当成断在半句的。
#[test]
fn a_kept_without_its_list_is_ignored() {
    for (api, who, want) in [
        (Api::Responses, "openai", r#"{"role":"assistant","content":"好😀"}"#),
        (Api::Anthropic, "anthropic", r#"{"type":"text","text":"好😀"}"#),
    ] {
        for more in ["", r#","items":7"#, r#","blocks":"x""#, r#","list":[{"text":7}]"#] {
            let line = format!(r#"{{"k":"assistant","reasoning":"想😀","text":"好😀","kept":{{"family":"{0}"{more}}},"model":"{who}/m","at":3}}"#, if who == "openai" { "openai-responses" } else { who });
            let (got, m) = wire_by(api, &line, who);
            assert_eq!((got.as_str(), m.flags & OWN), (want, log::KEPT), "{line}");
        }
    }
}

/// 断在思考那里的：思考后面没有东西，对方整个请求都不收，只去掉那一项，前面的照带。没有字、没有调用的，整条不发。
#[test]
fn a_thought_with_nothing_after_it_is_not_sent() {
    let kept = |items: &str| format!(r#""kept":{{"family":"openai-responses","items":[{items}]}},"model":"openai/m","at":3}}"#);
    let sealed = |n: usize| format!(r#"{{"reasoning":{n},"id":"rs_1","encrypted_content":"密"}}"#);
    let line = format!(r#"{{"k":"assistant","reasoning":"想","{}"#, &kept(&sealed(3))[1..]);
    let (got, m) = wire(&line, "openai");
    assert_eq!((got.as_str(), m.enc, m.flags), ("", 0, NO_TEXT | log::THOUGHT | log::KEPT));
    // 说过一句又去想的：只留那一句。
    let line = format!(r#"{{"k":"assistant","text":"好😀",{}"#, kept(&(r#"{"text":7},"#.to_owned() + &sealed(0))));
    assert_eq!(wire(&line, "openai").0, r#"{"role":"assistant","content":"好😀"}"#);
    // 前面想过的照带：回答开始以后才想的，日志里没有它的字。
    let line = format!(r#"{{"k":"assistant","reasoning":"想😀","text":"好😀",{}"#, kept(&[sealed(7), r#"{"text":7}"#.into(), sealed(0).replace("rs_1", "rs_2")].join(",")));
    let first = r#"{"type":"reasoning","id":"rs_1","summary":[{"type":"summary_text","text":"想😀"}],"encrypted_content":"密"},"#;
    assert_eq!(wire(&line, "openai").0, format!(r#"{first}{{"role":"assistant","content":"好😀"}}"#));
    // 后面有调用的照带。
    let line = format!(r#"{{"k":"assistant","calls":[{{"id":"c","name":"view","args":"{{}}"}}],{}"#, kept(&sealed(0)));
    assert_eq!(wire(&line, "openai").0, r#"{"type":"reasoning","id":"rs_1","summary":[],"encrypted_content":"密"},{"type":"function_call","call_id":"c","name":"view","arguments":"{}"}"#);
}

/// 外面改写过的行：每一项都算一个调用，缺的补空的；键的先后随便，重名的认头一个。
#[test]
fn rewritten_lines_are_still_one_valid_message() {
    for (calls, n) in [(r#"[7,[],{"args":"{}","name":"view","id":"c"}]"#, 3), (r#"["甲,]}",null,{"id":7,"name":"view"},true]"#, 4), ("[ ]", 0), (r#"{"甲":{}}"#, 0), ("7", 0)] {
        let line = format!(r#"{{"calls":{calls},"at":3,"text":"头一个，结尾是中文","k":"assistant","text":"后一个"}}"#);
        let (got, m) = wire(&line, "openai");
        assert_eq!((m.n, got.matches(r#"{"type":"function_call","call_id":"#).count()), (n, n as usize), "{line}\n{got}");
        assert!(got.starts_with(r#"{"role":"assistant","content":"头一个，结尾是中文"}"#), "{got}");
    }
    assert_eq!(wire(r#"{"k":"assistant","calls":[7]}"#, "x").0, r#"{"type":"function_call","call_id":"","name":"","arguments":"{}"}"#);
}

struct Rnd(u64);

impl Rnd {
    fn n(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    /// JSON 字符串里面的一段原文。
    fn text(&mut self) -> String {
        const P: [&str; 11] = ["中文", "😀", "a", " ", r"\n", r#"\""#, r"\\", r"\u4e2d", r"\u00e9", r"\ud83d\ude00", "é"];
        // 偶尔有一个落单的代理：这一整行就是坏行。
        (0..self.n(9)).map(|_| if self.n(300) == 0 { r"\ud83d" } else { P[self.n(P.len())] }).collect()
    }
}

/// 随机的一行，要写出来的由造它的这边直接拼：`kept` 有几十项的也有。
#[test]
fn what_is_counted_is_what_is_written_for_any_kept() {
    let mut r = Rnd(0x9E37_79B9_7F4A_7C15);
    let size = |raw: &str| {
        let mut s = String::new();
        json::unescape(raw, &mut s);
        s.len()
    };
    let (mut carried, mut far, mut bad, mut cut, mut split) = (0, 0, 0, 0, 0);
    for _ in 0..400 {
        let (mut text, mut thought, mut items, mut want) = (String::new(), String::new(), Vec::new(), Vec::new());
        // 要写的思考各占多长（字的是 `None`）；日志里有、`kept` 没有说到、或者对方认不出的思考占多长。
        let (mut held, mut gone): (Vec<Option<usize>>, usize) = (Vec::new(), 0);
        let most = [3, 8, 60][r.n(3)];
        for i in 0..r.n(most) {
            let raw = r.text();
            match r.n(5) {
                0 | 1 => {
                    let (id, seal) = (format!("rs_{i}"), format!("gAAA{}", "x+/=".repeat(r.n(30))));
                    let n = size(&raw);
                    thought += &raw;
                    let bad = r.n(60) == 0;
                    items.push(match r.n(2) {
                        _ if bad => format!(r#"{{"reasoning":{n},"id":"{id}"}}"#),
                        0 => format!(r#"{{"reasoning":{n},"id":"{id}","encrypted_content":"{seal}"}}"#),
                        _ => format!(r#"{{"encrypted_content":"{seal}","id":"{id}","reasoning":{n}}}"#),
                    });
                    if bad {
                        gone += n;
                        continue;
                    }
                    let summary = if n > 0 { format!(r#"{{"type":"summary_text","text":"{raw}"}}"#) } else { String::new() };
                    want.push(format!(r#"{{"type":"reasoning","id":"{id}","summary":[{summary}],"encrypted_content":"{seal}"}}"#));
                    held.push(Some(n));
                }
                2 | 3 => {
                    let n = size(&raw);
                    text += &raw;
                    let phase = r.n(2) == 0;
                    items.push(if phase { format!(r#"{{"text":{n},"phase":"commentary"}}"#) } else { format!(r#"{{"text":{n}}}"#) });
                    if n > 0 {
                        want.push(if phase {
                            format!(r#"{{"role":"assistant","phase":"commentary","content":"{raw}"}}"#)
                        } else {
                            format!(r#"{{"role":"assistant","content":"{raw}"}}"#)
                        });
                        held.push(None);
                    }
                }
                _ => items.push(format!(r#"{{"call":{i}}}"#)),
            }
        }
        let mut calls = Vec::new();
        for i in 0..r.n(4) {
            let args = json_string(&format!(r#"{{"command":"{}"}}"#, r.text().repeat([1, 1, 200][r.n(3)])));
            calls.push((format!(r#"{{"id":"call_{i}","name":"shell","args":{args}}}"#), format!(r#"{{"type":"function_call","call_id":"call_{i}","name":"shell","arguments":{args}}}"#)));
        }
        // 断在半项思考、半句话里的：`kept` 没有说到它。
        if r.n(8) == 0 {
            let raw = r.text();
            gone += size(&raw);
            thought += &raw;
        }
        if r.n(3) == 0 {
            let raw = r.text();
            text += &raw;
            if !raw.is_empty() {
                want.push(format!(r#"{{"role":"assistant","content":"{raw}"}}"#));
                held.push(None);
            }
        }
        // 后面什么都没有的思考不带，前面的照带。有不带的，剩下的在日志里从哪里起就说不准了，除非它们没有字。
        while calls.is_empty() && let Some(Some(n)) = held.last() {
            gone += n;
            held.pop();
            want.pop();
            cut += 1;
        }
        let who = ["openai", "openai", "openai", "meta"][r.n(4)];
        let own = who == "openai" && !want.is_empty() && (gone == 0 || held.iter().all(|h| h.unwrap_or(0) == 0));
        // 思考都不带的：是这一家的，每一段话照旧分开；别家的接成一整段。
        let mut bald: Vec<String> = want.iter().filter(|w| !w.starts_with(r#"{"type":"reasoning""#)).cloned().collect();
        if who != "openai" {
            bald = if text.is_empty() { Vec::new() } else { vec![format!(r#"{{"role":"assistant","content":"{text}"}}"#)] };
        }
        let said = bald.len();
        bald.extend(calls.iter().map(|c| c.1.clone()));
        want.extend(calls.iter().map(|c| c.1.clone()));
        if !own {
            want = bald.clone();
        }
        let mut line = String::from(r#"{"k":"assistant""#);
        if !thought.is_empty() {
            line += &format!(r#","reasoning":"{thought}""#);
        }
        if !text.is_empty() {
            line += &format!(r#","text":"{text}""#);
        }
        if !calls.is_empty() {
            line += &format!(r#","calls":[{}]"#, calls.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(","));
        }
        line += &format!(r#","kept":{{"family":"openai-responses","items":[{}]}},"usage":{{"input":1}},"model":"{who}/m","at":3}}"#, items.join(","));
        if !legal(&line) {
            let mut count = Row::count(&how(Api::Responses, "openai"));
            line.as_bytes().chunks(1 + r.n(99)).for_each(|b| _ = count.encode(b, &mut Vec::new()));
            assert_eq!(count.st, BAD, "{line}");
            bad += 1;
            continue;
        }
        let (got, m) = wire(&line, "openai");
        assert_eq!((got, m.flags & OWN == OWN, m.n as usize), (want.join(","), own, calls.len()), "{line}");
        // 对方说过不认的，和思考带不回去的写成一样。
        let (got, n) = wire_as(&How { unsealed: true, ..how(Api::Responses, "openai") }, &line);
        assert_eq!((got, n.flags & OWN, n.n), (bald.join(","), log::KEPT, m.n), "{line}");
        split += (!own && said > 1) as usize;
        // 要写明「这是过渡的一句」的那一家：后面跟着调用的，每一段都有 `phase`；没有调用的一个字节都不变。
        let mark = How { commentary: true, ..how(Api::Responses, "openai") };
        let noted = |w: &String| match w.strip_prefix(r#"{"role":"assistant","content":"#) {
            Some(text) if !calls.is_empty() => format!(r#"{{"role":"assistant","phase":"commentary","content":{text}"#),
            _ => w.clone(),
        };
        let marked = want.iter().map(noted).collect::<Vec<_>>().join(",");
        let (got, n) = wire_as(&mark, &line);
        assert_eq!((got, n.flags & !NOTE, n.flags & NOTE == 0), (marked, m.flags, calls.is_empty()), "{line}");
        // 界面用的几样和 chat 数的一样：换了接口重数的时候，几个部件在哪不再记一遍。
        let mut chat = Enc::meter(false);
        chat.start(log::ASSISTANT);
        chat.feed(line.as_bytes());
        let chat = chat.end().unwrap();
        let seen = |m: &Meta| (m.n, m.flags & (NO_TEXT | log::THOUGHT | log::INKED), m.parts.clone());
        assert_eq!(seen(&m), seen(&chat), "{line}");
        far += !m.parts.is_empty() as usize;
        carried += own as usize;
    }
    assert!((100..380).contains(&carried) && far > 10 && bad > 10 && cut > 10 && split > 10, "{carried} {far} {bad} {cut} {split}");
}

fn json_string(s: &str) -> String {
    let mut v = Vec::new();
    json::esc(s, &mut v);
    String::from_utf8(v).unwrap()
}

/// 从哪里切开都一样；和解出来的一样长。
#[test]
fn units_are_the_length_of_the_decoded_text() {
    let mut r = Rnd(77);
    for _ in 0..300 {
        let raw = r.text() + ["", r"\ud83d"][r.n(2)] + &r.text();
        let mut want = String::new();
        json::unescape(&raw, &mut want);
        let cut = r.n(raw.len() + 1);
        let mut u = Units::default();
        [&raw.as_bytes()[..cut], &raw.as_bytes()[cut..]].iter().for_each(|b| u.feed(b));
        assert_eq!(u.n as usize, want.len(), "{raw} 切在 {cut}");
    }
}

/// 一条回答在 Anthropic 那里的几块。
fn blocks(line: &str, who: &str) -> (String, Meta) {
    let (out, m) = wire_by(Api::Anthropic, line, who);
    assert!(legal(&format!("[{out}]")), "{out}");
    (out, m)
}

/// 旧版写下的一条：两块思考、一块被遮住的，两段字，两个调用。一块不多、一块不少，签名盖着的一个字节都不差；参数拆成对象；编号里不许用的字节换掉。
#[test]
fn a_reply_with_signed_thoughts_goes_back_block_by_block() {
    let line = r#"{"k":"assistant","reasoning":"先想😀\n再想\ud83d\ude00","text":"看一眼😀好了","calls":[{"id":"functions.shell:0","name":"shell","args":"{\"command\":\"ls \\\"目录😀\\\"\\n\", \"n\":[1,{}]}"},{"id":"call_2","name":"view","args":"{}"}],"kept":{"family":"anthropic","blocks":[{"reasoning":11,"signature":"sig+/=1"},{"redacted":"密\/😀"},{"reasoning":10,"signature":"s2"},{"text":13},{"text":6},{"call":0},{"call":1}]},"usage":{"input":1},"model":"anthropic/claude","at":3}"#;
    let [first, dark, second] = [
        r#"{"type":"thinking","thinking":"先想😀\n","signature":"sig+/=1"},"#, r#"{"type":"redacted_thinking","data":"密\/😀"},"#,
        r#"{"type":"thinking","thinking":"再想\ud83d\ude00","signature":"s2"},"#,
    ];
    let text = |s: &str| format!(r#"{{"type":"text","text":"{s}"}},"#);
    let shell = r#"{"type":"tool_use","id":"functionsushell60","name":"shell","input":{"command":"ls \"目录😀\"\n", "n":[1,{}]}},"#;
    let view = r#"{"type":"tool_use","id":"call_2","name":"view","input":{}}"#;
    let (got, m) = blocks(line, "anthropic");
    assert_eq!(got, [first, dark, second, &text("看一眼😀"), &text("好了"), shell, view].concat());
    assert_eq!((m.n, m.flags), (2, OWN | log::THOUGHT | log::INKED));
    // 思考排在字、调用后面的，照原来的先后。同一家换了型号的照带：别的型号写的思考对方自己会丢。
    for (from, to, want) in [
        (r#"{"reasoning":10,"signature":"s2"},{"text":13},{"text":6},{"call":0}"#, r#"{"text":13},{"call":0},{"reasoning":10,"signature":"s2"},{"text":6}"#, [first, dark, &text("看一眼😀"), shell, second, &text("好了"), view].concat()),
        (r#"{"call":0},{"call":1}"#, r#"{"call":0},{"text":0},{"call":1}"#, got.clone()),
        ("anthropic/claude", "anthropic/别的型号😀", got.clone()),
        // 没有说到的半句话排在最后。
        (r#"{"text":13},{"text":6},{"call":0},{"call":1}"#, r#"{"call":0},{"call":1},{"text":13}"#, [first, dark, second, shell, view, ",", &text("看一眼😀"), text("好了").trim_end_matches(',')].concat()),
    ] {
        assert!(line.contains(from), "{from}");
        let (got, m) = blocks(&line.replacen(from, to, 1), "anthropic");
        assert_eq!((got, m.flags & OWN), (want, OWN), "{from} 换成 {to}");
    }
    // 换了一家、别的接口记的、长度对不上、有一块缺签名、调用对不上、字和调用排在 `kept` 后面的：思考一块都不带。
    let plain = [&text("看一眼😀好了"), shell, view].concat();
    for (from, to) in [
        ("anthropic/claude", "openai/gpt"), (r#""anthropic","blocks""#, r#""openai-responses","items""#), (r#""blocks""#, r#""items""#),
        (r#""reasoning":10"#, r#""reasoning":9"#), (r#""reasoning":10"#, r#""reasoning":11"#), (r#""text":6"#, r#""text":7"#),
        (r#""signature":"s2""#, r#""signature":"""#), (r#","signature":"s2""#, ""),
        (r#",{"call":1}"#, ""), (r#",{"call":0},{"call":1}"#, ""), (r#"{"call":1}"#, r#"{"call":0}"#), (r#"{"call":1}"#, r#"{"call":1},{"call":2}"#),
        (r#""k":"assistant","reasoning""#, r#""k":"assistant","kept":{"family":"anthropic","blocks":[{"reasoning":21,"signature":"s"},{"text":19},{"call":0},{"call":1}]},"reasoning""#),
    ] {
        assert!(line.contains(from), "{from}");
        let (got, m) = blocks(&line.replacen(from, to, 1), "anthropic");
        assert_eq!((&got, m.flags & OWN == OWN), (&plain, false), "{from} 换成 {to}");
    }
}

/// 对方把每一步的说明写成夹在调用中间的思考（官方文档 progress-updates 的样子），有的在回答开始以后才来：一块一块都在原来的位置。
#[test]
fn thoughts_between_calls_go_back_where_they_stood() {
    let blocks_of = |kept: &str, calls: &str| blocks(&format!(r#"{{"k":"assistant","reasoning":"先想\n再看乙😀","text":"我看看"{calls},"kept":{{"family":"anthropic","blocks":[{kept}]}},"model":"a/m","at":3}}"#), "a");
    let calls = r#","calls":[{"id":"x","name":"view","args":"{}"},{"id":"y","name":"view","args":"{\"path\":\"乙\"}"}]"#;
    let think = |s: &str, sign: &str| format!(r#"{{"type":"thinking","thinking":"{s}","signature":"{sign}"}}"#);
    let (said, x, y) = (r#"{"type":"text","text":"我看看"}"#, r#"{"type":"tool_use","id":"x","name":"view","input":{}}"#, r#"{"type":"tool_use","id":"y","name":"view","input":{"path":"乙"}}"#);
    let (a, b, late) = (r#"{"signature":"甲","reasoning":7,"raw":8}"#, r#"{"signature":"乙","reasoning":13,"raw":13}"#, r#"{"thinking":"最后看\"丙\"","signature":"丙","reasoning":0,"raw":0}"#);
    let (ta, tb, tl) = (think(r"先想\n", "甲"), think("再看乙😀", "乙"), think(r#"最后看\"丙\""#, "丙"));
    let all = |v: &[&str]| v.join(",");
    for (items, calls, want) in [
        (all(&[a, r#"{"call":0}"#, b, r#"{"text":9}"#, late, r#"{"call":1}"#]), calls, all(&[&ta, x, &tb, said, &tl, y])),
        // 排在最后、没有东西跟着的不带。
        (all(&[a, r#"{"text":9}"#, r#"{"call":0}"#, r#"{"call":1}"#, b]), calls, all(&[&ta, said, x, y])),
        (all(&[a, r#"{"text":9}"#, b, late]), "", all(&[&ta, said])),
        // 断了的回答不留调用：没有了的调用前面的照带，后面的盖着它，不带。字都在。
        (all(&[a, r#"{"text":6}"#, r#"{"call":0}"#, b, r#"{"text":3}"#]), "", all(&[&ta, r#"{"type":"text","text":"我看"}"#, r#"{"type":"text","text":"看"}"#])),
        (all(&[a, r#"{"call":0}"#, b]), "", all(&[&ta, said])),
        // 没留下的一块空白、没有签名的一块后面也一样。
        (all(&[a, r#"{"text":0}"#, b, r#"{"text":9}"#, r#"{"call":0}"#, r#"{"call":1}"#]), calls, all(&[&ta, said, x, y])),
        (all(&[a, r#"{"text":9}"#, r#"{"thinking":"没有签名"}"#, r#"{"call":0}"#, b, r#"{"call":1}"#]), calls, all(&[&ta, said, x, y])),
        // 断在一段思考、一句话的中间：没有哪一项说到它。
        (all(&[a]), "", all(&[&ta, said])),
        (all(&[a, r#"{"text":6}"#]), "", all(&[&ta, r#"{"type":"text","text":"我看"}"#, r#"{"type":"text","text":"看"}"#])),
    ] {
        let (got, m) = blocks_of(&items, calls);
        assert_eq!((got, m.flags & OWN), (want, OWN), "{items}");
    }
    // 有不带的一项，而要带的没有记原文多长（旧版不记）：都不带。
    let bare = |s: &str| s.replace(r#","raw":8"#, "").replace(r#","raw":13"#, "");
    assert_eq!(blocks_of(&bare(&all(&[a, r#"{"text":9}"#, b])), "").0, said);
    assert_eq!(blocks_of(&bare(&all(&[a, b, r#"{"text":9}"#])), "").0, all(&[&ta, &tb, said]));
}

/// 没有字、只有签名的思考照样带回去；字全是空白的不写，也不影响思考。
#[test]
fn an_empty_thought_goes_back_with_its_signature() {
    let line = r#"{"k":"assistant","text":" \n\t","calls":[{"id":"t","name":"view","args":""}],"kept":{"family":"anthropic","blocks":[{"signature":"签😀","reasoning":0},{"text":3},{"call":0}]},"model":"anthropic/m","at":3}"#;
    let (got, m) = blocks(line, "anthropic");
    assert_eq!(got, r#"{"type":"thinking","thinking":"","signature":"签😀"},{"type":"tool_use","id":"t","name":"view","input":{}}"#);
    assert_eq!(m.flags, OWN);
    // 换了一家以后也不写空白的那一块。
    assert_eq!(blocks(line, "别家").0, r#"{"type":"tool_use","id":"t","name":"view","input":{}}"#);
}

/// 参数在日志里是一个字符串：不是一个对象的写 `{}`；写得不严、但是执行过的，补成真的 JSON，意思不变。
#[test]
fn arguments_become_an_object() {
    let sent = |args: &str| {
        let line = format!(r#"{{"k":"assistant","calls":[{{"args":"{args}","id":"c","name":"shell"}}],"at":3}}"#);
        let (got, _) = blocks(&line, "x");
        got.strip_prefix(r#"{"type":"tool_use","id":"c","name":"shell","input":"#).unwrap().strip_suffix('}').unwrap().to_owned()
    };
    for bad in ["", "  ", "[1]", r#"\"字\""#, "7", r#"{\"a\":1"#, r#"{\"a\":1} 2"#, r#"{\"a\":NaN}"#, r#"{\"a\":\"\\u12\"}"#, r#"{\"a\":\"C:\\users😀\"}"#, r#"{\"a\":\"\\ud83d\"}"#, r#"{\"a\":[\"\\ude00😀\"]}"#, r"{\u4e2d:1}"] {
        assert_eq!(sent(bad), "{}", "{bad}");
    }
    // 坏在键里的一样；一样的字写对了的照旧。
    for (key, good) in [(r"\\u001:Fa", false), (r"中\\u12", false), (r"\\ud83d", false), (r"\\ude00😀", false), (r"\\ud83d\\u4e2d", false), (r"\\ud83d\\ude00", true), (r"\\u4e2d😀", true), (r#"\\n\\\""#, true)] {
        let args = format!(r#"{{\"b\":{{\"{key}\":1}},\"c\":\"尾\"}}"#);
        assert_eq!(sent(&args), if good { args.replace(r#"\""#, "\"").replace(r"\\", r"\") } else { "{}".into() }, "{key}");
    }
    // 数字：照 JSON 的写法。后面跟着什么都一样，字符串里的不算。
    for (n, good) in [("0", true), ("-0", true), ("10", true), ("-1.50", true), ("0.0e0", true), ("1E+09", true), ("2e-7", true), ("01", false), ("-01", false), ("00", false), ("1.", false), ("1.e5", false), ("-", false), ("-.5", false), ("1e", false), ("1e+", false), ("1.5.", false), ("1e5e", false), ("1-2", false), ("1e5.0", false), ("0-", false)] {
        for args in [format!(r#"{{\"01.\":{n}}}"#), format!(r#"{{\"a\":[true,{n},\"01\"]}}"#), format!(r#"{{\"a\":{n} ,\"b\":\"1.，结尾是中文\"}}"#)] {
            assert_eq!(sent(&args), if good { args.replace('\\', "") } else { "{}".into() }, "{args}");
        }
    }
    for (args, want) in [
        (r#" {\"a\":\"中\\\"文\\\\\"}"#, r#" {"a":"中\"文\\"}"#),
        // 原文里多转义的：ASCII 的解开，别的照样写成转义。
        (r#"\u007b\u0022a\u0022:\"\u4e2d\ud83d\ude00\u00e9\u007F\"}"#, "{\"a\":\"\\u4e2d\\ud83d\\ude00\\u00e9\x7f\"}"),
        (r#"{\n\t\"a\":\"\\n\\ud83d\\ude00\/\"\r\n}"#, "{\n\t\"a\":\"\\n\\ud83d\\ude00/\"\r\n}"),
        // 字符串里直接换行、`\d` 这种没有的转义。
        (r#"{\"a\":\"一\n二\t😀\b\f\u0001\"}"#, r#"{"a":"一\n二\t😀\b\f\u0001"}"#),
        (r#"{\"a\":\"\\d\\中\\\n\\\u4e2d\\\\d😀\"}"#, r#"{"a":"\\d\\中\\\n\\\u4e2d\\d😀"}"#),
    ] {
        assert_eq!(sent(args), want, "{args}");
    }
    // 一行几个调用，各看各的：前面一个写坏了，后面的照旧。
    let call = |args: &str| format!(r#"{{"args":"{args}","id":"c","name":"shell"}}"#);
    for bad in ["01", "1.", "1e+", r#"\"\\u12\""#, r#"{\"a\":1"#, r#"{\"\\ud83d\":1}"#] {
        let (got, _) = blocks(&format!(r#"{{"k":"assistant","calls":[{},{}],"at":3}}"#, call(bad), call(r#"{\"a\":10,\"b\":\"尾\"}"#)), "x");
        assert_eq!(got.matches(r#""input":{}"#).count(), 1, "{bad}: {got}");
        assert!(got.ends_with(r#""input":{"a":10,"b":"尾"}}"#), "{bad}: {got}");
    }
}

/// 编号：同一个字节总换成同一个；只差一个不许用的字节的，换完还是不一样。
#[test]
fn ids_are_tamed_without_running_into_each_other() {
    let to = |id: &str| {
        let mut out = Vec::new();
        super::anthropic::tame(format!("\"{id}\"").as_bytes(), true, true, &mut out);
        let s = String::from_utf8(out).unwrap();
        let s = s.strip_prefix('"').unwrap().strip_suffix('"').unwrap().to_owned();
        assert!(s.len() == id.len() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'), "{s}");
        s
    };
    assert_eq!(to("toolu_01-aZ9"), "toolu_01-aZ9");
    let ids = ["调用一", "调用二", "调用三", "a.b", "a:b", "a/b", "a b", "a|b", r#"a\"b"#, r"a\\b", "😀1", "😁1"];
    let all: std::collections::HashSet<String> = ids.iter().map(|id| to(id)).collect();
    assert_eq!(all.len(), ids.len(), "{all:?}");
}

/// 随机的一行，要写出来的由造它的这边直接拼。
#[test]
fn what_is_counted_is_what_is_written_for_any_blocks() {
    let mut r = Rnd(0x1234_5678_9ABC_DEF1);
    let plain = |raw: &str| {
        let mut s = String::new();
        json::unescape(raw, &mut s);
        s
    };
    let (mut carried, mut between, mut left) = (0, 0, 0);
    for i in 0..600 {
        let (mut text, mut thought, mut kept, mut want, mut wait) = (String::new(), String::new(), Vec::new(), Vec::new(), Vec::new());
        let (mut calls, mut hole, mut good) = (Vec::new(), false, true);
        // 断了的回答：调用都没有留下，最后还有没说到的半句。旧版不记原文多长。
        let (torn, told) = (r.n(3) == 0, r.n(4) > 0);
        let (mut some, mut lost) = (false, false);
        for i in 0..r.n([3, 8, 40][i % 3]) {
            let (raw, n) = (r.text(), r.n(20));
            let long = plain(&raw).len();
            match n {
                0..=8 => {
                    let raw_len = if told { format!(r#","raw":{}"#, raw.len()) } else { String::new() };
                    let sign = format!("签{i}+/=");
                    let (item, block) = match n {
                        0 => (format!(r#"{{"redacted":"{i}密{raw}"}}"#), format!(r#"{{"type":"redacted_thinking","data":"{i}密{raw}"}}"#)),
                        1 => (format!(r#"{{"thinking":"{raw}","signature":"{sign}","reasoning":0,"raw":0}}"#), format!(r#"{{"type":"thinking","thinking":"{raw}","signature":"{sign}"}}"#)),
                        _ => {
                            thought += &raw;
                            (if n % 2 == 0 { format!(r#"{{"reasoning":{long},"signature":"{sign}"{raw_len}}}"#) } else { format!(r#"{{"signature":"{sign}","reasoning":{long}{raw_len}}}"#) }, format!(r#"{{"type":"thinking","thinking":"{raw}","signature":"{sign}"}}"#))
                        }
                    };
                    kept.push(item);
                    // 不占 `reasoning` 的（加密的、字写在自己这一项里的、空的）丢了，不碍着别的。
                    let inked = n > 1 && long > 0;
                    if hole { lost |= inked } else { wait.push((block, inked)) }
                }
                9..=13 if long > 0 && !plain(&raw).trim().is_empty() => {
                    text += &raw;
                    kept.push(format!(r#"{{"text":{long}}}"#));
                    want.append(&mut wait);
                    want.push((format!(r#"{{"type":"text","text":"{raw}"}}"#), false));
                }
                14..=17 => {
                    kept.push(format!(r#"{{"call":{}}}"#, calls.len()));
                    let args = format!(r#"{{"command":"{}"}}"#, raw.repeat([1, 1, 200][r.n(3)]));
                    let k = calls.len();
                    let block = format!(r#"{{"type":"tool_use","id":"owDu{k}","name":"shell","input":{}}}"#, if legal(&args) { &args } else { "{}" });
                    calls.push((format!(r#"{{"id":"调.{k}","name":"shell","args":{}}}"#, json_string(&args)), block.clone()));
                    if torn {
                        hole = true;
                    } else {
                        want.append(&mut wait);
                        want.push((block, false));
                    }
                }
                18 => {
                    kept.push(r#"{"text":0}"#.into());
                    hole = true;
                }
                _ => {}
            }
        }
        if torn {
            calls.clear();
            let (a, b) = (r.text(), r.text() + "尾");
            thought += &a;
            lost |= !a.is_empty();
            if r.n(2) == 0 {
                text += &b;
                want.append(&mut wait);
                want.push((format!(r#"{{"type":"text","text":"{b}"}}"#), false));
            }
        }
        lost |= wait.iter().any(|w| w.1);
        some |= want.iter().any(|w| w.1);
        good &= told || !(lost && some);
        let who = ["anthropic", "anthropic", "anthropic", "x"][r.n(4)];
        let own = good && who == "anthropic" && !want.is_empty();
        let think = |w: &&(String, bool)| w.0.contains(r#"thinking","#);
        between += (own && want.iter().skip_while(think).any(|w| think(&&w.clone()))) as usize;
        left += (own && lost) as usize;
        let want = if own {
            want.iter().map(|w| w.0.clone()).collect::<Vec<_>>()
        } else {
            let said = (!text.is_empty()).then(|| format!(r#"{{"type":"text","text":"{text}"}}"#));
            said.into_iter().chain(calls.iter().map(|c| c.1.clone())).collect()
        };
        let mut line = String::from(r#"{"k":"assistant""#);
        for (k, v) in [("reasoning", &thought), ("text", &text)] {
            if !v.is_empty() {
                line += &format!(r#","{k}":"{v}""#);
            }
        }
        if !calls.is_empty() {
            line += &format!(r#","calls":[{}]"#, calls.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(","));
        }
        line += &format!(r#","kept":{{"family":"anthropic","blocks":[{}]}},"usage":{{"input":1}},"model":"{who}/m","at":3}}"#, kept.join(","));
        if !legal(&line) {
            continue; // 坏行，上面那条测过了
        }
        let (got, m) = blocks(&line, "anthropic");
        assert_eq!((got, m.n as usize), (want.join(","), calls.len()), "{line}");
        carried += own as usize;
    }
    assert!((150..580).contains(&carried) && between > 60 && left > 30, "{carried} {between} {left}");
}
