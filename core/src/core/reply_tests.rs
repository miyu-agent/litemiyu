//! 各家的回答怎么认：几个调用写得不规矩、编号是空的或者重复、怎么停的、流里坏了一段、思考从哪一格来。
use super::retry::{THINK, always, cut_off, retries, turn};
use super::*;

/// 一段一段的 `delta`，说完了，然后 `[DONE]`。
fn deltas(all: &[String], stop: &str) -> Vec<u8> {
    let mut events: Vec<String> = all.iter().map(|d| format!(r#"{{"choices":[{{"delta":{d}}}]}}"#)).collect();
    events.push(format!(r#"{{"choices":[{{"delta":{{}},"finish_reason":{stop}}}],"usage":{{"prompt_tokens":3,"completion_tokens":2}}}}"#));
    events.push("[DONE]".into());
    sse(&events.iter().map(String::as_str).collect::<Vec<_>>())
}

fn calls(items: &str) -> String {
    format!(r#"{{"tool_calls":[{items}]}}"#)
}

/// 一个调用项：`marks` 是下标、编号，后面带着逗号。
fn echo(marks: &str, word: &str) -> String {
    calls(&format!(r#"{{{marks}"type":"function","function":{{"name":"shell","arguments":{}}}}}"#, quote(&shell_args(&format!("echo {word}"), ""))))
}

/// 头一次回这个、后面都说「好了」，说一句话跑到回合结束。
/// 花费照会话现在用的资料算（问出去以后资料才取到的也算得出）；问出去以后换了模型的，照问的那个模型的价。
#[test]
fn a_reply_is_paid_at_the_price_of_the_model_that_was_asked() {
    let route = |model: &str, cell: &str| {
        let mut r = Route::to("http://h".into(), model, "", "");
        price::settle(&mut r.prices, cell);
        r
    };
    let reply = Reply { input: 10, output: 2, cache_read: 4, ..Reply::default() };
    for (asked, now, want) in [
        (route("供/甲", "0 0 5 7 1"), route("供/甲", "0 0 5 7 1"), 48),
        (route("供/甲", ""), route("供/甲", "0 0 5 7 1"), 48),
        (route("供/甲", "0 0 5 7 1"), route("供/甲", "0 0 50 70 10"), 480),
        (route("供/甲", "0 0 5 7 1"), route("供/乙", "0 0 50 70 10"), 48),
        (route("供/甲", ""), route("供/乙", "0 0 50 70 10"), 0),
    ] {
        let u = paid(&reply, &asked, &now);
        assert_eq!((u.input, u.output, u.cache_read, u.cost.n), (10, 2, 4, want), "{} {}", asked.model, now.model);
    }
}

/// 发给界面的和记进日志的是同一个数，回答那一行、没有写成回答的那一行都有。
#[test]
fn what_a_request_cost_is_told_and_written_the_same() {
    let fake = serve(move |_, n| Canned::whole(if n == 0 { deltas(&[], "\"stop\"") } else { text_reply("好了😀") }));
    let mut r = rig("s-reply-paid", &fake, false);
    r.core.second_ms = 1;
    let prices = &mut r.core.conf.route_mut().prices;
    price::take(prices, 4, "CNY").unwrap();
    [(0, "0.000005"), (1, "0.000007"), (2, "0.000001")].iter().for_each(|&(i, v)| price::take(prices, i, v).unwrap());
    price::settle(prices, "");
    let s = r.new_session();
    turn(&mut r, s, "做事");
    let paid: Vec<_> = r.log_lines(s).iter().filter(|l| l.contains("\"usage\"")).map(|l| ["k", "usage"].map(|k| field(l, &[k]))).collect();
    assert_eq!(paid, [
        ["spent", r#"{"input":3,"output":2,"cache_read":0,"cache_write":0,"cost":29,"currency":"CNY"}"#],
        ["assistant", r#"{"input":50,"output":5,"cache_read":40,"cache_write":0,"cost":125,"currency":"CNY"}"#],
    ]);
    let told: Vec<_> = r.seen.iter().filter_map(|l| l.split_once(" 花了 ")).map(|x| x.1).collect();
    assert_eq!(told, ["29 [67, 78, 89]", "125 [67, 78, 89]"], "{:#?}", r.seen);
}

fn once(name: &str, first: Vec<u8>) -> (Rig, SessionId, Fake) {
    let fake = serve(move |_, n| Canned::whole(if n == 0 { first.clone() } else { text_reply("好了，结尾是中文") }));
    let mut r = rig(name, &fake, false);
    r.core.second_ms = 1;
    let s = r.new_session();
    turn(&mut r, s, "做事，结尾是表情😀");
    (r, s, fake)
}

/// 日志里每条工具结果：（编号，输出）。
fn results(r: &Rig, s: SessionId) -> Vec<(String, String)> {
    r.log_lines(s).iter().filter(|l| field(l, &["k"]) == "tool").map(|l| (field(l, &["id"]), field(l, &["output"]))).collect()
}

#[test]
fn parallel_calls_run_however_they_are_numbered() {
    let said = r#"{"content":"我来看看"}"#.to_owned();
    let (a, b) = ("甲😀", "乙，结尾是中文");
    for (what, before, items) in [
        ("没有下标，分两段来，编号是空的", false, [r#""id":"","#, r#""id":"","#]),
        ("没有下标，有编号", false, [r#""id":"c1","#, r#""id":"c2","#]),
        ("都写 0", false, [r#""index":0,"id":"c1","#, r#""index":0,"id":"c2","#]),
        ("都写 0，编号是空的", false, [r#""index":0,"id":"","#, r#""index":0,"id":"","#]),
        ("写成字符串", false, [r#""index":"0","id":"c1","#, r#""index":"1","id":"c2","#]),
        ("从 1 起，前面有字", true, [r#""index":1,"id":"c1","#, r#""index":2,"id":"c2","#]),
        ("从 1 起，前面没有字", false, [r#""index":1,"id":"c1","#, r#""index":2,"id":"c2","#]),
        ("跳号", false, [r#""index":0,"id":"c1","#, r#""index":2,"id":"c2","#]),
        ("极大", false, [r#""index":18446744073709551615,"id":"c1","#, r#""index":18446744073709551614,"id":"c2","#]),
    ] {
        let mut all = vec![echo(items[0], a), echo(items[1], b)];
        if before {
            all.insert(0, said.clone());
        }
        let (r, s, fake) = once("s-reply-index", deltas(&all, "\"tool_calls\""));
        assert_eq!(results(&r, s).iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), [format!("{a}\n"), format!("{b}\n")], "{what}：{:#?}", r.seen);
        assert_eq!(fake.bodies().len(), 2, "{what}");
        assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -", "{what}");
    }
}

#[test]
fn a_call_without_a_usable_id_gets_one() {
    let long = "x".repeat(100);
    let ids = ["", "c", "c", &long, "好的"];
    let all: Vec<String> = ids.iter().enumerate().map(|(i, id)| echo(&format!(r#""index":{i},"id":"{id}","#), &format!("第{i}个"))).collect();
    let (r, s, fake) = once("s-reply-id", deltas(&all, "\"tool_calls\""));
    // 日志里是第 1 行（从 0 数）。对方给的好编号不变。
    let want = ["call_1_1", "c", "call_1_3", "call_1_4", "好的"];
    let body = &fake.bodies()[1];
    for (i, id) in want.iter().enumerate() {
        assert_eq!(field(body, &["messages", "1", "tool_calls", &i.to_string(), "id"]), *id);
        assert_eq!((field(body, &["messages", &(i + 2).to_string(), "tool_call_id"]), field(body, &["messages", &(i + 2).to_string(), "content"])), (id.to_string(), format!("第{i}个\n")));
        // 界面从头到尾看到的是同一个编号。
        let mine = |what: &str| r.seen.iter().filter(|l| l.starts_with(&format!("0 {what} 1/{id} "))).count();
        assert!(mine("call") == 1 && mine("upd") >= 2, "{id}：{:#?}", r.seen);
    }
    assert_eq!(results(&r, s).len(), 5);
}

#[test]
fn how_the_reply_stopped_decides_what_comes_next() {
    let think = r#"{"reasoning_content":"想了想😀"}"#.to_owned();
    let text = r#"{"content":"说到这里"}"#.to_owned();
    let whole = echo(r#""index":0,"id":"c1","#, "跑了 > ran");
    let half = calls(r#"{"index":1,"id":"c2","function":{"name":"shell","arguments":"{\"command\":\"echo 半"}}"#);
    let (cut, limit) = (prompt::REPLY_CUT, prompt::OUTPUT_LIMIT);
    let held = "the reply was stopped by the provider's content policy";
    let long = "the conversation no longer fits in the model's context window: finish_reason: model_context_window_exceeded";
    let over = "the reply ended before it was finished";
    let full = "the reply hit the output limit before any text";
    // （怎么停的，来过什么，回合的错，重试几次，第二次请求末尾是哪一句，日志里依次有什么）。
    let user = "做事，结尾是表情😀";
    for (stop, all, error, tries, tail, log) in [
        ("length", vec![text.clone()], "", 0, cut, "user assistant user assistant end"),
        ("length", vec![think.clone(), text.clone()], "", 0, cut, "user assistant user assistant end"),
        ("length", vec![text.clone(), whole.clone(), half.clone()], "", 0, limit, "user assistant user assistant end"),
        ("length", vec![whole.clone(), half.clone()], "", 0, limit, "user spent user assistant end"),
        ("max_tokens", vec![think.clone()], "", 0, limit, "user assistant user assistant end"),
        // 一个字都没有写出来就满了：再发还是满的，不重试。
        ("length", vec![], full, 0, "", "user spent end"),
        ("content_filter", vec![text.clone()], held, 0, "", "user assistant end"),
        ("sensitive", vec![text.clone(), whole.clone()], held, 0, "", "user assistant end"),
        ("content_filter", vec![], held, 0, "", "user spent end"),
        ("model_context_window_exceeded", vec![text.clone()], long, 0, "", "user assistant end"),
        ("network_error", vec![text.clone()], "", 1, cut, "user assistant user assistant end"),
        ("aborted", vec![whole.clone(), half.clone()], "", 1, user, "user spent assistant end"),
        ("insufficient_system_resource", vec![], "", 1, user, "user spent assistant end"),
        // 没见过的当说完。
        ("eos_😀", vec![text.clone()], "", 0, "", "user assistant end"),
    ] {
        let (mut r, s, fake) = once("s-reply-stop", deltas(&all, &quote(stop)));
        let what = format!("{stop} {all:?}：{:#?}", r.seen);
        assert_eq!(retries(&r.seen).len(), tries, "{what}");
        assert!(retries(&r.seen).iter().all(|l| l.contains("/16 ") && l.contains(over)), "{what}");
        assert_eq!(kinds(&r.log_lines(s)).join(" "), log, "{what}");
        assert_eq!(r.seen.last().unwrap(), &if error.is_empty() { "0 end EndTurn -".to_owned() } else { format!("0 end EndTurn {error:?}") }, "{what}");
        let bodies = fake.bodies();
        assert_eq!(bodies.len(), 1 + !tail.is_empty() as usize, "{what}");
        assert!(tail.is_empty() || last_message(&bodies[1]).1.ends_with(tail), "{what}");
        // 命令一条都没有跑；报过的调用都收了尾。
        assert!(!r.dir.join("work/ran").exists() && results(&r, s).is_empty(), "{what}");
        assert_eq!(r.seen.iter().filter(|l| l.contains(" call 1/")).count(), r.seen.iter().filter(|l| l.contains(" Failed ")).count(), "{what}");
        let lines = r.log_lines(s);
        assert!(!lines.iter().any(|l| l.contains("\"calls\"")), "{what}");
        // 报过的用量日志里一笔不少：重开以后的合计和一直开着的一样。
        let all = |it: &mut dyn Iterator<Item = String>| it.filter_map(|n| n.parse::<u64>().ok()).sum::<u64>();
        let told = all(&mut r.seen.iter().filter_map(|l| Some(l.strip_prefix("0 meta 供应商/模型 ")?.split(' ').next()?.to_owned())));
        assert_eq!(all(&mut lines.iter().map(|l| field(l, &["usage", "input"]))), told, "{what}");
        r.same_reopened(s);
        // 没有价格的，哪一行都不提花费。
        assert!(!lines.iter().any(|l| l.contains("\"cost\"")), "{what}");
        // 只有用量的那一行不算模型做过什么：刚说的话还拿得回来。
        if log == "user spent end" {
            assert_eq!(field(&lines[1], &["model"]), "供应商/模型");
            assert_eq!(r.core.withdraw(s, &mut r.lp).unwrap().flat(), user);
        }
    }
}

/// 说完了却是空的：重试的请求里多一句让它接着说，连着几次也只有一句。官方不要原样重发。一直是空的，刚说的话拿得回来。
#[test]
fn an_empty_reply_is_asked_again_with_a_word() {
    let blank = |stop: &str| deltas(&[], &quote(stop));
    let fake = serve(move |_, n| Canned::whole(if n == 3 { text_reply("有了😀") } else { blank("stop") }));
    let mut r = rig("s-reply-empty", &fake, false);
    r.core.second_ms = 1;
    let s = r.new_session();
    turn(&mut r, s, "做事");
    assert_eq!((retries(&r.seen).len(), r.seen.last().unwrap().as_str()), (3, "0 end EndTurn -"));
    let (bodies, said) = (fake.bodies(), format!("做事\n{}", prompt::REPLY_EMPTY));
    assert!(last_message(&bodies[0]).1.ends_with("做事") && last_message(&bodies[1]).1.ends_with(&said));
    assert_eq!((&bodies[2], &bodies[3]), (&bodies[1], &bodies[1]));
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines).iter().filter(|k| *k != "spent").cloned().collect::<Vec<_>>(), ["user", "user", "assistant", "end"]);
    assert!(lines.iter().filter(|l| l.contains("<reply-empty>")).all(|l| field(l, &["cut"]) == "true"));
    r.same_reopened(s);
    opt::BAD_REPLY_RETRIES.set(2);
    r.seen.clear();
    turn(&mut r, s, "再来");
    assert_eq!((retries(&r.seen).len(), r.seen.last().unwrap().as_str()), (2, "0 end EndTurn \"the reply was empty\""));
    assert!(last_message(&fake.bodies()[6]).1.ends_with(&format!("再来\n{}", prompt::REPLY_EMPTY)));
    r.same_reopened(s);
    assert_eq!(r.core.withdraw(s, &mut r.lp).unwrap().flat(), "再来");
}

/// 最后一条消息：（谁说的，内容）。
fn last_message(body: &str) -> (String, String) {
    let n = (0..).take_while(|i| json::get(body, &["messages", &i.to_string()]).is_some()).count();
    let at = (n - 1).to_string();
    (field(body, &["messages", &at, "role"]), field(body, &["messages", &at, "content"]))
}

#[test]
fn hitting_the_limit_again_and_again_is_not_an_error() {
    let fake = serve(|_, n| {
        let one = |k: usize| deltas(&[format!(r#"{{"content":"第{k}段😀"}}"#)], "\"length\"");
        Canned::whole(if n < 12 { one(n) } else { text_reply("写完了") })
    });
    let mut r = rig("s-reply-limit", &fake, false);
    // 等一秒就算卡住：每一次都是马上再请求，不照重试的间隔等，也不算次数。
    r.core.second_ms = 600_000;
    opt::RETRIES.set(0);
    opt::FULL_REPLIES.set(12);
    let s = r.new_session();
    turn(&mut r, s, "写长一点");
    assert_eq!((fake.bodies().len(), retries(&r.seen).len(), r.seen.last().unwrap().as_str()), (13, 0, "0 end EndTurn -"));
    // 前一次请求的消息整个包在后一次里。
    let bodies = fake.bodies();
    for w in bodies.windows(2) {
        assert!(w[1].starts_with(&w[0][..w[0].find("],\"tools\":").unwrap()]));
    }
}

/// 写到了上限、马上要再请求的那一下人停下了：回合照常停，下一句话照常说；那时说的话排在那一句后面，跟着这次请求走。
#[test]
fn words_and_an_interrupt_right_after_the_limit() {
    for cancel in [false, true] {
        let first = deltas(&[r#"{"content":"半句"}"#.to_owned()], "\"length\"");
        let fake = serve(move |_, n| Canned::whole(if n == 0 { first.clone() } else { text_reply("好") }));
        let mut r = rig("s-reply-words", &fake, false);
        let s = r.new_session();
        r.core.prompt(s, "说", &mut r.lp);
        r.spin(|core, _| matches!(core.sessions[0].st, St::Req(_)));
        drive_net(&mut r, s);
        assert!(matches!(r.core.sessions[0].st, St::Start));
        if cancel {
            r.core.cancel(s, &mut r.lp);
            r.pump(ended);
            assert_eq!(r.seen.last().unwrap(), "0 end Cancelled -");
            assert!(r.core.withdraw(s, &mut r.lp).is_none());
            turn(&mut r, s, "换个话题😀");
        } else {
            r.core.prompt(s, "换个话题😀", &mut r.lp);
            r.pump(ended);
        }
        let bodies = fake.bodies();
        assert_eq!(bodies.len(), 2);
        assert!(last_message(&bodies[1]).1.ends_with("换个话题😀"), "{}", bodies[1]);
    }
}

/// 有的每一段都写一个空的 `finish_reason`：不算说完，中间停多久都等，断了照样重试。
#[test]
fn an_empty_finish_reason_is_not_the_end() {
    let part = |t: &str| format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{t}\"}},\"finish_reason\":\"\"}}]}}\n\n").into_bytes();
    let head = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
    let end = b"data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_vec();
    let parts = vec![[head.clone(), part("前半，")].concat(), [part("后半😀"), end].concat()];
    // 停得比「说完以后等多久」（300 毫秒）长。
    let fake = serve(move |_, _| Canned { parts: parts.clone(), gap_ms: 700, hold: false });
    let mut r = rig("s-reply-blank", &fake, false);
    let s = r.new_session();
    turn(&mut r, s, "说");
    assert_eq!(field(&r.log_lines(s)[1], &["text"]), "前半，后半😀");
    assert_eq!((fake.bodies().len(), r.seen.last().unwrap().as_str()), (1, "0 end EndTurn -"));
    drop(r);
    let (r, _, fake) = once("s-reply-blank2", [head, part("前半，")].concat());
    assert_eq!((retries(&r.seen).len(), fake.bodies().len()), (1, 2));
}

/// 流里坏了一段：不当完整的用，照「不成样子」重来；坏在参数里的，命令不跑。
#[test]
fn a_damaged_reply_is_asked_again() {
    let stop = r#"data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#.as_bytes();
    let said = r#"data: {"choices":[{"delta":{"content":"甲"}}]}"#.as_bytes();
    let args = [&br#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"shell","arguments":"{\"command\":\"touch ran "#[..], b"\xff", br#"\"}"}}]}}]}"#].concat();
    let more = r#"data: {"choices":[{"delta":{"content":"丙"}}]}"#.as_bytes();
    for bad in [&args[..], br#"data: {"choices":[{"delta":{"content"]}"#, b"data: {\"choices\":[{\"delta\":{\"content\":\"\xe4\xb9\"}}]}"] {
        let bytes = [&b"HTTP/1.1 200 OK\r\n\r\n"[..], &[said, bad, more, stop, b"data: [DONE]"].join(&b"\n\n"[..]), b"\n\n"].concat();
        let (r, s, fake) = once("s-reply-bad", bytes.clone());
        assert_eq!(retries(&r.seen), ["1/5 1 \"part of the reply was not valid JSON\""], "{:#?}", r.seen);
        assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "user", "assistant", "end"]);
        assert_eq!(field(&r.log_lines(s)[1], &["text"]), "甲", "坏了的那一段以后的都不要：接着说的时候才接得上");
        assert!(!r.dir.join("work/ran").exists() && last_message(&fake.bodies()[1]).1.ends_with(prompt::REPLY_CUT));
        drop(r);
        // 一直是坏的：五次以后报出来。
        let fake = always(bytes);
        let mut r = rig("s-reply-bad2", &fake, false);
        r.core.second_ms = 0;
        let s = r.new_session();
        turn(&mut r, s, "说");
        assert_eq!((fake.bodies().len(), r.seen.last().unwrap().as_str()), (6, "0 end EndTurn \"part of the reply was not valid JSON\""));
    }
}

/// 思考从哪一格来的就写回哪一格；日志里记着来路，重开以后一样。
#[test]
fn the_thought_goes_back_under_the_name_it_came_with() {
    for (delta, back, kept) in [
        (r#"{"reasoning_content":"想一想😀"}"#, Some("reasoning_content"), ""),
        (r#"{"reasoning":"想一想😀"}"#, Some("reasoning"), "reasoning"),
        (r#"{"reasoning_content":"","reasoning":"想一想😀"}"#, Some("reasoning"), "reasoning"),
        (r#"{"reasoning_text":"想一想😀"}"#, None, "reasoning_text"),
    ] {
        let (mut r, s, fake) = once("s-reply-from", deltas(&[delta.to_owned(), echo(r#""index":0,"id":"c1","#, "好")], "\"tool_calls\""));
        assert!(r.seen.iter().any(|l| l == "0 thought \"想一想😀\""), "{:#?}", r.seen);
        let line = &r.log_lines(s)[1];
        assert_eq!(field(line, &["reasoning"]), "想一想😀");
        assert_eq!(field(line, &["kept", "field"]), if kept.is_empty() { "<none>" } else { kept });
        let id = r.core.id(s).to_owned();
        let conf = Conf { route: Route::to(fake.url(), "供应商/模型", "high", "").into(), data: r.dir.join("data"), ..Conf::default() };
        r.core = Core::with(conf);
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        turn(&mut r, s, "接着说");
        let bodies = fake.bodies();
        assert_eq!(bodies.len(), 3);
        for b in &bodies[1..] {
            for key in ["reasoning_content", "reasoning", "reasoning_text"] {
                assert_eq!(field(b, &["messages", "1", key]), if back == Some(key) { "想一想😀" } else { "<none>" }, "{delta} {key}");
            }
        }
        assert!(bodies[2].starts_with(&bodies[1][..bodies[1].find("],\"tools\":").unwrap()]));
    }
}

/// 只有思考、没有字也没有调用的回答：想到一半打断的、想到一半插了话的、只想不说就停了的。它留在日志里、界面上，不发给模型：
/// `content` 是空的又没有调用，有的接口不收，以后每一句都说不了。前一次请求的消息都原样在后一次里。
#[test]
fn a_reply_of_only_thoughts_never_goes_back() {
    let think = r#"{"reasoning_content":"想到一半，结尾是表情😀"}"#.to_owned();
    let blank = r#"{"content":"\n "}"#.to_owned();
    for how in ["cancel", "words", "stop", "blank"] {
        let hold = matches!(how, "cancel" | "words");
        let first = match how {
            "stop" => deltas(&[think.clone()], "\"stop\""),
            "blank" => deltas(&[think.clone(), blank.clone()], "\"stop\""),
            _ => cut_off(&[THINK]),
        };
        let fake = serve(move |_, n| if n == 0 { Canned { parts: vec![first.clone()], gap_ms: 0, hold } } else { Canned::whole(text_reply("好")) });
        let mut r = rig("s-reply-thought", &fake, false);
        let s = r.new_session();
        r.core.prompt(s, "算一道题", &mut r.lp);
        r.pump(|seen| seen.iter().any(|l| l.contains(" thought ")));
        match how {
            "cancel" => r.core.cancel(s, &mut r.lp),
            "words" => r.core.prompt(s, "换一道，结尾是中文", &mut r.lp),
            _ => {}
        }
        r.pump(ended);
        turn(&mut r, s, "再来一句");
        let lines = r.log_lines(s);
        assert!(lines.iter().any(|l| field(l, &["reasoning"]) == "想到一半，结尾是表情😀"), "{how}: {lines:#?}");
        let bodies = fake.bodies();
        assert_eq!(bodies.len(), if how == "words" { 3 } else { 2 });
        assert!(bodies.iter().all(|b| !b.contains("想到一半") && !b.contains("\"content\":null")), "{how}: {bodies:#?}");
        // 最后一条消息可以接着往后写（前后的话并在一条里），所以去掉它收尾的两个字符再比。
        for w in bodies.windows(2) {
            assert!(w[1].starts_with(&w[0][..w[0].find("\"}],\"tools\":").unwrap()]), "{how}: {w:#?}");
        }
    }
}

/// 到说完还没有名字的调用：当坏的回答，不进日志（空名字有的接口不收），重来；一直这样的有次数上限。
#[test]
fn a_call_that_never_got_a_name_is_asked_again() {
    let nameless = calls(r#"{"index":1,"id":"c2","function":{"arguments":"{}"}}"#);
    let whole = echo(r#""index":0,"id":"c1","#, "跑了 > ran");
    // 写到上限的本来就没写全：调用不要了，接着说。
    let (r, _, fake) = once("s-reply-nameless-full", deltas(&[r#"{"content":"半句😀"}"#.to_owned(), nameless.clone()], "\"length\""));
    assert!(retries(&r.seen).is_empty() && last_message(&fake.bodies()[1]).1 == prompt::OUTPUT_LIMIT, "{:?}", r.seen);
    drop(r);
    let first = deltas(&[r#"{"content":"半句😀"}"#.to_owned(), whole, nameless], "\"tool_calls\"");
    let (r, s, fake) = once("s-reply-nameless", first.clone());
    assert_eq!(retries(&r.seen), ["1/5 1 \"a tool call had no name\""]);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "user", "assistant", "end"]);
    assert_eq!(last_message(&fake.bodies()[1]).1, prompt::REPLY_CUT);
    assert!(!r.dir.join("work/ran").exists() && r.log_lines(s).iter().all(|l| !l.contains("\"c1\"") && !l.contains("\"c2\"")));
    drop(r);
    for first in [first, deltas(&[], "\"stop\"")] {
        let fake = always(first);
        let mut r = rig("s-reply-endless", &fake, false);
        r.core.second_ms = 0;
        let s = r.new_session();
        turn(&mut r, s, "说");
        assert_eq!((retries(&r.seen).len(), fake.bodies().len()), (5, 6));
        assert!(r.seen.last().unwrap().starts_with("0 end EndTurn \""), "{:?}", r.seen.last());
        assert!(fake.bodies().windows(2).all(|w| w[1].starts_with(&w[0][..w[0].find("\"}],\"tools\":").unwrap()])));
    }
}
