//! 不走 chat 的会话（`session_tests.rs` 的一个子模块）：思考带回去、换了一家、对方不认、重开。
use super::*;

/// 一条回答：一段加密的思考，说一句，几个调用。空的没有。
pub fn answer(n: usize, thought: &str, seal: &str, text: &str, calls: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut e = Vec::new();
    if !seal.is_empty() {
        e.push(format!(r#"{{"type":"response.reasoning_summary_text.delta","summary_index":0,"delta":{}}}"#, quote(thought)));
        e.push(format!(r#"{{"type":"response.output_item.done","item":{{"id":"rs_{n}","type":"reasoning","summary":[],"encrypted_content":"{seal}"}}}}"#));
    }
    if !text.is_empty() {
        e.push(format!(r#"{{"type":"response.output_text.delta","delta":{}}}"#, quote(text)));
        e.push(format!(r#"{{"type":"response.output_item.done","item":{{"id":"msg_{n}","type":"message","phase":"final_answer","content":[{{"type":"output_text","text":{}}}]}}}}"#, quote(text)));
    }
    for (id, name, args) in calls {
        e.push(format!(r#"{{"type":"response.output_item.added","item":{{"id":"fc","type":"function_call","arguments":"","call_id":"{id}","name":"{name}"}}}}"#));
        e.push(format!(r#"{{"type":"response.output_item.done","item":{{"id":"fc","type":"function_call","arguments":{},"call_id":"{id}","name":"{name}"}}}}"#, quote(args)));
    }
    e.push(r#"{"type":"response.completed","response":{"output":[],"usage":{"input_tokens":100,"output_tokens":20}}}"#.into());
    sse(&e.iter().map(String::as_str).collect::<Vec<_>>())
}

fn refused(status: &str, message: &str) -> Vec<u8> {
    let body = format!(r#"{{"error":{{"message":"{message}","type":"invalid_request_error","code":"x"}}}}"#);
    format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}

/// 状态码带上 `x-should-retry`：说不要再来的是照原样再来，去掉了思考还是要再发一次。
const NO_MORE: &str = "400 X\r\nx-should-retry: false\r\nb:";
const DO_AGAIN: &str = "400 X\r\nx-should-retry: true\r\nb:";

const NOT_MINE: &str = "The encrypted_content for item rs_0 could not be verified. 结尾是中文";

impl Rig {
    fn to(&mut self, fake: &Fake, model: &str, responses: bool) {
        let route = Route::to(fake.url(), model, "high", "sk-测试");
        self.core.conf.route = if responses { route.responses(None) } else { route }.into();
    }

    /// 说一句，等这一回合完。
    pub fn ask(&mut self, s: SessionId, text: &str) -> &str {
        let n = self.ends(s) + 1;
        self.core.prompt(s, text, &mut self.lp);
        let end = format!("{} end ", s.0);
        self.pump(|seen| seen.iter().filter(|l| l.starts_with(&end)).count() == n);
        self.seen.last().unwrap()
    }
}

/// 一次请求里的几项：种类，和认得出是哪一条的字。
fn items(body: &str) -> Vec<String> {
    let mut all = Vec::new();
    for i in 0.. {
        let i = i.to_string();
        if json::get(body, &["input", &i]).is_none() {
            return all;
        }
        let of = |k: &str| json::get(body, &["input", &i, k]).map(|_| field(body, &["input", &i, k]));
        let text = |s: String| spoken(&s).to_owned();
        all.push(match (of("type").as_deref(), of("role")) {
            (Some("reasoning"), _) => format!("思考 {} {}", field(body, &["input", &i, "summary", "0", "text"]), of("encrypted_content").unwrap()),
            (Some("function_call"), _) => format!("调用 {}", of("call_id").unwrap()),
            (Some(_), _) => format!("结果 {} {}", of("call_id").unwrap(), of("output").unwrap()),
            (None, Some(role)) => format!("{} {}", of("phase").map_or(role, |p| format!("回答 {p}")), text(of("content").unwrap())),
            _ => "<别的>".into(),
        });
    }
    all
}

#[test]
fn thoughts_go_back_as_they_came_and_a_reopened_session_asks_the_same() {
    let args = shell_args("echo 输出😀", "");
    let fake = serve(move |_, n| {
        let reply = match n {
            0 => answer(0, "先想😀", "密/+0=", "看一眼，结尾是中文", &[("call_1", "shell", &args), ("call_2", "shell", &args)]),
            1 => answer(1, "再想", "密1", "好了😀", &[]),
            _ => answer(n, "", "", "嗯", &[]),
        };
        Canned::pieces(&reply, 37)
    });
    let mut r = rig("d-turn", &fake, false);
    r.to(&fake, "甲/m", true);
    let s = r.new_session();
    assert_eq!(r.ask(s, "跑个命令😀"), "0 end EndTurn -");
    r.ask(s, "再来");
    let head = |n: usize| String::from_utf8_lossy(&fake.requests.lock().unwrap()[n]).lines().next().unwrap().to_owned();
    assert_eq!(head(0), "POST /v1/responses HTTP/1.1");
    let bodies = fake.bodies();
    assert!(bodies.iter().all(|b| json::valid(b)));
    let want = [
        "user 跑个命令😀", "思考 先想😀 密/+0=", "回答 final_answer 看一眼，结尾是中文", "调用 call_1", "调用 call_2", "结果 call_1 输出😀\n", "结果 call_2 输出😀\n",
        "思考 再想 密1", "回答 final_answer 好了😀", "user 再来",
    ];
    assert_eq!(items(&bodies[0]), want[..1]);
    assert_eq!(items(&bodies[1]), want[..7]);
    assert_eq!(items(&bodies[2]), want);
    // 每一次都是下一次的开头，缓存才用得上；会话编号也是同一个。
    let all: Vec<String> = fake.requests.lock().unwrap().iter().map(|q| body_of(q)).collect();
    let input = |b: &str| b[..b.find(r#"],"tools""#).unwrap()].to_owned();
    assert!(all[1].starts_with(&input(&all[0])) && all[2].starts_with(&input(&all[1])));
    assert!(all.iter().all(|b| b.ends_with(&format!(r#""prompt_cache_key":"{}"}}"#, r.core.id(s)))));
    let line = &r.log_lines(s)[1];
    assert!(line.contains(r#""kept":{"family":"openai-responses","items":[{"encrypted_content":"密/+0=","id":"rs_0","reasoning":10},{"phase":"final_answer","text":27}]}"#), "{line}");
    assert!(line.contains(r#"]},"summarized":true,"usage":{"#), "{line}");

    // 重开以后再问：照日志从头数的，发出去的和一直开着的一样。
    let id = r.core.id(s).to_owned();
    r.ask(s, "三");
    let path = r.dir.join("data/sessions").join(&id).join("log.jsonl");
    let mut rows = r.log_lines(s);
    rows.truncate(rows.len() - 3);
    drop(core::mem::replace(&mut r.core, Core::with(Conf { data: r.dir.join("data"), ..Conf::default() })));
    std::fs::write(&path, rows.join("\n") + "\n").unwrap();
    r.to(&fake, "甲/m", true);
    r.seen.clear();
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.ask(s, "三");
    let all = fake.bodies();
    assert_eq!(items(&all[4]), items(&all[3]));
    assert_eq!(items(&all[4])[..9], want[..9]);
}

/// 对方写的坏转义、落单的代理，记下来以前就改好了：思考照样带得回去，以后的请求都合法（[`Fake::bodies`] 查）。
#[test]
fn bad_escapes_do_not_spoil_a_session_that_sends_thoughts_back() {
    for (bad, seen) in [(r"\q", "q"), ("\u{1}", "\u{1}"), (r"\ud83d", "\u{FFFD}")] {
        let first = [
            format!(r#"{{"type":"response.reasoning_summary_text.delta","summary_index":0,"delta":"想😀{bad}"}}"#),
            r#"{"type":"response.output_item.done","item":{"id":"rs","type":"reasoning","summary":[],"encrypted_content":"密"}}"#.into(),
            format!(r#"{{"type":"response.output_text.delta","delta":"说{bad}"}}"#),
            r#"{"type":"response.output_item.done","item":{"id":"msg","type":"message","phase":"commentary","content":[]}}"#.into(),
            format!(r#"{{"type":"response.output_item.done","item":{{"type":"function_call","name":"shell","call_id":"c1","arguments":"{{\"command\":\"true # 中文{bad}😀\"}}"}}}}"#),
            r#"{"type":"response.completed","response":{"output":[]}}"#.into(),
        ];
        let fake = serve(move |_, n| Canned::whole(if n == 0 { sse(&first.each_ref().map(String::as_str)) } else { answer(n, "", "", "好的", &[]) }));
        let mut r = rig("d-flaw", &fake, false);
        r.to(&fake, "甲/m", true);
        let s = r.new_session();
        r.ask(s, "做");
        assert_eq!(r.ask(s, "再说一句"), "0 end EndTurn -");
        assert!(r.log_lines(s).iter().all(|l| legal(l)), "{bad:?}");
        let bodies = fake.bodies();
        assert_eq!(items(&bodies[2])[..4], ["user 做".into(), format!("思考 想😀{seen} 密"), format!("回答 commentary 说{seen}"), "调用 c1".into()], "{bad:?}");
        assert!(field(&bodies[2], &["input", "3", "arguments"]).contains(&format!("中文{seen}😀")), "{bad:?} {}", bodies[2]);
    }
}

/// 会话自己选过模型的，照它的接口数、照它的接口发，和默认的是哪一种没有关系。
#[test]
fn a_session_with_its_own_model_is_counted_by_its_own_api() {
    let fake = serve(|q, n| Canned::whole(if q.starts_with(b"POST /v1/chat") { text_reply("chat 答") } else { answer(n, "想", &format!("密{n}"), &format!("答{n}😀"), &[]) }));
    let mut r = rig("d-own", &fake, false);
    r.to(&fake, "乙/m", false);
    let (s, other) = (r.new_session(), r.new_session());
    r.ask(s, "一");
    let mine: Rc<Route> = Route::to(fake.url(), "甲/m", "high", "sk-测试").responses(None).into();
    r.core.sessions[s.0 as usize].own = Some(mine);
    r.ask(s, "二");
    r.ask(other, "别的会话");
    r.ask(s, "三");
    r.core.sessions[s.0 as usize].own = None;
    r.ask(s, "四");
    let bodies = fake.bodies();
    assert_eq!(items(&bodies[1]), ["user 一", "assistant chat 答", "user 二"]);
    assert!(items(&bodies[2]).is_empty() && bodies[2].contains("别的会话"));
    assert_eq!(items(&bodies[3]), ["user 一", "assistant chat 答", "user 二", "思考 想 密1", "回答 final_answer 答1😀", "user 三"]);
    assert!(bodies[4].contains(r#"{"role":"assistant","content":"答3😀"}"#) && !bodies[4].contains("密"), "{}", bodies[4]);
}

/// 说了一句就调工具的回答，有一家不收没有 `phase` 的：从别家换过去的补上，后面没有调用的不补。换走以后又和原来一样。
#[test]
fn words_before_a_call_are_marked_for_the_one_that_wants_it() {
    let args = shell_args("echo 甲😀", "");
    let fake = serve(move |_, n| {
        let calls = [("c0", "shell", &args[..])];
        Canned::whole(answer(n, "想", &format!("密{n}"), &format!("说{n}，结尾是中文"), if n == 0 { &calls } else { &[] }))
    });
    let mut r = rig("d-mark", &fake, false);
    r.to(&fake, "甲/m", true);
    let s = r.new_session();
    r.ask(s, "一");
    r.to(&fake, "丙/m", true);
    r.core.conf.route_mut().set(false, ".mark_commentary", "true").unwrap();
    r.ask(s, "二");
    r.to(&fake, "乙/m", true);
    r.ask(s, "三");
    let bodies = fake.bodies();
    let old = |who: &str| ["user 一", &format!("{who} 说0，结尾是中文"), "调用 c0", "结果 c0 甲😀\n", "assistant 说1，结尾是中文", "user 二"].map(String::from);
    assert_eq!(items(&bodies[2]), old("回答 commentary"));
    assert_eq!(items(&bodies[3])[..6], old("assistant"));
}

/// 换了一家，别家的思考不带；换回来又带得上。换到 chat 也一样：那是摘要，不是原样的思考。
#[test]
fn another_provider_gets_the_words_but_not_the_thoughts() {
    let fake = serve(|q, n| {
        let chat = q.starts_with(b"POST /v1/chat");
        Canned::whole(if chat { text_reply("chat 答") } else { answer(n, "想", &format!("密{n}"), &format!("答{n}😀"), &[]) })
    });
    let mut r = rig("d-switch", &fake, false);
    r.to(&fake, "甲/m", true);
    let s = r.new_session();
    r.ask(s, "一");
    r.to(&fake, "乙/m", true);
    r.ask(s, "二");
    r.to(&fake, "甲/别的", true);
    r.ask(s, "三");
    r.to(&fake, "丙/m", false);
    r.ask(s, "四");
    r.to(&fake, "乙/m", true);
    r.ask(s, "五");
    let bodies = fake.bodies();
    assert_eq!(items(&bodies[1]), ["user 一", "assistant 答0😀", "user 二"]);
    assert_eq!(items(&bodies[2]), ["user 一", "思考 想 密0", "回答 final_answer 答0😀", "user 二", "assistant 答1😀", "user 三"]);
    assert_eq!(items(&bodies[4]), ["user 一", "assistant 答0😀", "user 二", "思考 想 密1", "回答 final_answer 答1😀", "user 三", "assistant 答2😀", "user 四", "assistant chat 答", "user 五"]);
    assert!(json::valid(&bodies[3]) && bodies[3].contains(r#"{"role":"assistant","content":"答0😀"}"#) && !bodies[3].contains("密") && !bodies[3].contains("想"), "{}", bodies[3]);
}

/// 对方不认带回去的思考：去掉它们马上再发，不说；一条都没有带了还是不认，就照平常的错报。以后新的思考照样带。
#[test]
fn a_provider_that_refuses_the_thoughts_is_asked_once_more_without_them() {
    let fake = serve(|_, n| {
        Canned::whole(match n {
            1 | 4 | 5 => refused([NO_MORE, "", "", DO_AGAIN, NO_MORE][n - 1], NOT_MINE),
            6 => refused("400", "别的不对"),
            _ => answer(n, "想", &format!("密{n}"), "答", &[]),
        })
    });
    let mut r = rig("d-seal", &fake, false);
    r.to(&fake, "甲/m", true);
    let s = r.new_session();
    r.ask(s, "一");
    assert_eq!(r.ask(s, "二"), "0 end EndTurn -");
    assert!(!r.seen.iter().any(|l| l.contains(" retry ")), "{:?}", r.seen);
    let of = |n: usize| items(&fake.bodies()[n]);
    assert_eq!(of(1), ["user 一", "思考 想 密0", "回答 final_answer 答", "user 二"]);
    // 只去掉思考：话还带着自己的 `phase`。
    assert_eq!(of(2), ["user 一", "回答 final_answer 答", "user 二"]);
    // 去掉的不再带；不认以后新来的照样带。
    r.ask(s, "三");
    assert_eq!(of(3), ["user 一", "回答 final_answer 答", "user 二", "思考 想 密2", "回答 final_answer 答", "user 三"]);
    // 去掉了还是不认：只再发一次。
    assert!(r.ask(s, "四").contains("could not be verified"), "{:?}", r.seen.last());
    assert_eq!(of(4)[5..], ["user 三", "思考 想 密3", "回答 final_answer 答", "user 四"]);
    assert_eq!((fake.bodies().len(), of(5).iter().any(|l| l.starts_with("思考"))), (6, false));
    // 别的 400 不再发。
    assert!(r.ask(s, "五").contains("别的不对"));
    assert_eq!(fake.bodies().len(), 7);
}

/// 中转站每次换一个账号，谁的思考都解不开：一个回合里被退回来两次，剩下的几步都不再带，做得完，不说重试；下一回合再试。重开以后照样不带。
#[test]
fn a_turn_is_finished_even_if_every_thought_is_refused() {
    let fake = serve(|req, n| {
        let body = body_of(req);
        let steps = body.rsplit("\"role\":\"user\"").next().unwrap().matches("function_call_output").count();
        Canned::whole(match (body.contains(r#""type":"reasoning""#), steps) {
            (true, _) => refused("400", NOT_MINE),
            (_, 5) => answer(n, "想😀", &format!("密{n}"), "都做完了", &[]),
            _ => answer(n, "想😀", &format!("密{n}"), "", &[(&format!("c{n}"), "shell", r#"{"command":"echo 好了😀"}"#)]),
        })
    });
    let mut r = rig("d-seal-steps", &fake, false);
    r.to(&fake, "甲/m", true);
    let s = r.new_session();
    // 头一个回合的第一步没有思考可带。
    for (text, asked) in [("一", 6 + 2), ("二", 6 + 2 + 6 + 2)] {
        assert_eq!(r.ask(s, text), "0 end EndTurn -");
        assert_eq!(fake.bodies().len(), asked, "{text}");
    }
    assert!(!r.seen.iter().any(|l| l.contains(" retry ")), "{:?}", r.seen);
    let id = r.core.id(s).to_owned();
    drop(core::mem::replace(&mut r.core, Core::with(Conf { data: r.dir.join("data"), ..Conf::default() })));
    r.to(&fake, "甲/m", true);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.ask(s, "三");
    // 重开以后的第一步什么都不带，一次就收下。
    let first = &fake.bodies()[16];
    assert!(first.contains("三") && !first.contains(r#""type":"reasoning""#), "{first}");
}

/// 每一步的思考都解不开的，后台写的摘要照样写得完：不是每一步都停掉它、从头再要一份。
#[test]
fn a_summary_is_finished_in_the_background_even_if_every_thought_is_refused() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    let (big, small) = (shell_args("printf '%0.s字' $(seq 29000)", ""), shell_args("echo 好了😀", ""));
    let (steps, sums) = (AtomicUsize::new(0), std::sync::Arc::new(AtomicUsize::new(0)));
    let asked = sums.clone();
    let fake = serve(move |req, n| {
        let body = body_of(req);
        if body.contains(r#""type":"reasoning""#) {
            return Canned::whole(refused("400", NOT_MINE));
        }
        if super::auto::is_summary(&body) {
            sums.fetch_add(1, SeqCst);
            let reply = answer(n, "", "", &format!("<summary>\n{}\n</summary>", "摘要，结尾是中文".repeat(9)), &[]);
            // 要写好几步的时间。
            return Canned { parts: reply.chunks(reply.len() / 4 + 1).map(<[u8]>::to_vec).collect(), gap_ms: 50, hold: false };
        }
        let k = steps.fetch_add(1, SeqCst);
        let (id, args) = (format!("c{k}"), if k == 1 { &big } else { &small });
        let done = k == 0 || k > 40 || body.contains("摘要，结尾是中文");
        let reply = answer(n, "想", "密", if done { "答" } else { "" }, &[(&*id, "shell", &**args)][..!done as usize]);
        let used = format!("\"input_tokens\":{}", [100, 3000, 82_000][k.min(2)]);
        Canned { parts: vec![vec![], String::from_utf8(reply).unwrap().replace("\"input_tokens\":100", &used).into_bytes()], gap_ms: 30, hold: false }
    });
    let mut r = rig("d-seal-starve", &fake, false);
    (opt::CONTEXT.set(100_000), opt::LINE.set(80), opt::SPARE_TOKENS.set(4096));
    opt::OUTPUT_CHARS.set(30_000); // 长的那一条要整个留在历史里
    r.to(&fake, "甲/m", true);
    let s = r.new_session();
    r.ask(s, "一");
    assert_eq!(r.ask(s, "二"), "0 end EndTurn -");
    // 第二次被退回来时可能刚要过一份。
    assert!((1..=2).contains(&asked.load(SeqCst)), "要了 {} 份", asked.load(SeqCst));
    assert!(fake.bodies().last().unwrap().contains("摘要，结尾是中文"));
}

/// 供应商要写最大输出的，用这种接口自己的名字写；太长了压小再发，和 chat 一样。
#[test]
fn the_longest_reply_is_asked_for_in_its_own_words() {
    let fake = serve(|_, n| Canned::whole(if n == 0 { refused("400", "input length and `max_tokens` exceed context limit") } else { answer(n, "", "", "好😀", &[]) }));
    let mut r = rig("d-most", &fake, false);
    opt::CONTEXT.set(0);
    r.to(&fake, "m", true);
    for (key, v) in [(".send_max_output", "true"), (".models.m.max_output", "384000")] {
        r.core.conf.route_mut().set(false, key, v).unwrap();
    }
    let s = r.new_session();
    assert_eq!(r.ask(s, "一"), "0 end EndTurn -");
    let most: Vec<_> = fake.bodies().iter().map(|b| field(b, &["max_output_tokens"])).collect();
    assert_eq!(most, ["384000", "96000"]);
}

/// 写摘要的那一次也一样：正等着它，去掉思考再写。
#[test]
fn a_summary_refused_for_its_thoughts_is_written_without_them() {
    let fake = serve(|_, n| {
        Canned::whole(match n {
            3 => refused(NO_MORE, NOT_MINE),
            4 => answer(n, "", "", &format!("<title>题目😀</title>\n<summary>\n{}\n</summary>", "摘要，结尾是中文".repeat(20)), &[]),
            _ => answer(n, "想", "密", &"很长的回答".repeat(3000), &[]),
        })
    });
    let mut r = rig("d-seal-sum", &fake, false);
    r.to(&fake, "甲/m", true);
    let s = r.new_session();
    ["一", "二", "三"].iter().for_each(|t| drop(r.ask(s, t).to_owned()));
    assert!(r.core.compact(s, "写短一点", &mut r.lp));
    r.spin(|core, _| !core.compacting(s));
    disk::wait();
    let bodies = fake.bodies();
    let thoughts = |n: usize| items(&bodies[n]).iter().filter(|l| l.starts_with("思考")).count();
    assert_eq!((bodies.len(), thoughts(3) > 0, thoughts(4)), (5, true, 0));
    assert!(r.log_lines(s).last().unwrap().contains("摘要，结尾是中文"), "{:?}", r.log_lines(s).last());
}

/// 后台写的那一次因为带的思考被拒，对方还说不要再来：主请求没有事，下一次请求再写一份，不当成再写也一样的。
#[test]
fn a_summary_refused_in_the_background_is_written_again() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    let (big, small) = (shell_args("printf '%0.s字' $(seq 29000)", ""), shell_args("echo 好了😀", ""));
    let (steps, sums) = (AtomicUsize::new(0), std::sync::Arc::new(AtomicUsize::new(0)));
    let asked = sums.clone();
    let fake = serve(move |req, n| {
        if super::auto::is_summary(&body_of(req)) {
            let first = sums.fetch_add(1, SeqCst) == 0;
            return Canned::whole(if first { refused(NO_MORE, NOT_MINE) } else { answer(n, "", "", &format!("<summary>\n{}\n</summary>", "摘要，结尾是中文".repeat(9)), &[]) });
        }
        // 用量过了线，还装得下：摘要在后台写，活接着干，一直干到第二份也来要过了。
        let k = steps.fetch_add(1, SeqCst);
        let (id, args) = (format!("c{k}"), if k == 1 { &big } else { &small });
        let done = k == 0 || k > 40 || sums.load(SeqCst) > 1;
        let reply = answer(n, "想", "密", if done { "答" } else { "" }, &[(&*id, "shell", &**args)][..!done as usize]);
        let used = format!("\"input_tokens\":{}", [100, 3000, 82_000][k.min(2)]);
        Canned::whole(String::from_utf8(reply).unwrap().replace("\"input_tokens\":100", &used).into_bytes())
    });
    let mut r = rig("d-seal-back", &fake, false);
    (opt::CONTEXT.set(100_000), opt::LINE.set(80), opt::SPARE_TOKENS.set(4096));
    opt::OUTPUT_CHARS.set(30_000); // 长的那一条要整个留在历史里
    r.to(&fake, "甲/m", true);
    let s = r.new_session();
    r.ask(s, "一");
    assert_eq!(r.ask(s, "二"), "0 end EndTurn -");
    // 当成再写也一样的，会先只留标题地换掉，隔一轮才又去要。
    let bare: Vec<_> = r.log_lines(s).into_iter().filter(|l| l.contains(r#""k":"compact""#) && l.contains(r#""summary":"""#)).collect();
    assert_eq!((asked.load(SeqCst), bare), (2, vec![]));
}

/// 等摘要的时候打断了，那以后它才因为带的思考被拒：不再写，也不自己接着发请求。下一次说话照常。
#[test]
fn an_interrupted_wait_stays_stopped_when_the_summary_is_refused() {
    let gate = std::sync::Arc::new(std::sync::Barrier::new(2));
    let (held, big) = (gate.clone(), shell_args("printf '%0.s字' $(seq 29000)", ""));
    let fake = serve(move |_, n| {
        let used = |reply: Vec<u8>, n: u32| String::from_utf8(reply).unwrap().replace("\"input_tokens\":100", &format!("\"input_tokens\":{n}")).into_bytes();
        Canned::whole(match n {
            0 => answer(n, "想", "密", "答", &[]),
            1 => used(answer(n, "想", "密", "", &[("a", "shell", &big)]), 3000),
            2 => used(answer(n, "想", "密", "", &[("b", "shell", &big)]), 97_500),
            3 => {
                held.wait();
                refused("400", NOT_MINE)
            }
            _ => answer(n, "", "", &format!("<summary>\n{}\n</summary>", "摘要，结尾是中文".repeat(9)), &[]),
        })
    });
    let mut r = rig("d-seal-esc", &fake, false);
    (opt::CONTEXT.set(100_000), opt::LINE.set(80), opt::SPARE_TOKENS.set(4096));
    opt::OUTPUT_CHARS.set(30_000); // 长的那一条要整个留在历史里
    r.to(&fake, "甲/m", true);
    let s = r.new_session();
    r.ask(s, "一");
    r.core.prompt(s, "二", &mut r.lp);
    // 被按住的请求不回话，没有事叫醒循环：自己隔一会儿看一眼。看门的定时每看一眼重来一次，管不了总共多久，另有上限。
    let t0 = fmt::mono_ms();
    while fake.bodies().len() < 4 {
        assert!(fmt::mono_ms() - t0 < 60_000, "卡住了，到这里为止：{:#?}", r.seen);
        r.idle_for(5);
    }
    assert!(r.core.folding(s));
    r.core.cancel(s, &mut r.lp);
    r.spin(|_, seen| seen.last().is_some_and(|l| l.starts_with("0 end Cancelled")));
    gate.wait();
    r.spin(|core, _| core.sessions[0].gist.is_none());
    r.idle_for(50);
    assert_eq!((fake.bodies().len(), r.core.busy(s)), (4, false));
    assert_eq!(r.ask(s, "接着说"), "0 end EndTurn -");
    let body = fake.bodies().pop().unwrap();
    assert!(json::valid(&body) && body.contains("接着说"), "{}", &body[body.len() - 300..]);
}

/// 流里报的错，原因在里面一层：说得出来，照它分要不要再来。
#[test]
fn the_reason_inside_a_failed_response_is_told() {
    let failed = r#"{"type":"response.failed","response":{"id":"r","status":"failed","error":{"code":"insufficient_quota","message":"额度用完了😀"}}}"#;
    let fake = serve(move |_, _| Canned::whole(sse(&[failed])));
    let mut r = rig("d-failed", &fake, false);
    r.to(&fake, "甲/m", true);
    let s = r.new_session();
    assert!(r.ask(s, "一").contains("额度用完了😀"), "{:?}", r.seen.last());
    assert_eq!(fake.bodies().len(), 1);
}

/// 不给流、一次给回整份的：再来还是整份，每次都收钱，只发一次。
#[test]
fn a_whole_reply_instead_of_a_stream_is_not_asked_for_again() {
    let whole = r#"{"id":"resp","object":"response","error":null,"status":"completed","output": [
 {"id":"rs","type":"reasoning","summary":[]}, {"type":"message","content":[{"type":"output_text","text":"整份的回答，rate limit😀"}]}]}"#;
    let fake = serve(move |_, _| Canned::whole(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{whole}", whole.len()).into_bytes()));
    let mut r = rig("d-whole", &fake, false);
    r.to(&fake, "甲/m", true);
    let s = r.new_session();
    assert!(r.ask(s, "一").contains("the provider sent the whole reply at once instead of a stream: "), "{:?}", r.seen.last());
    assert_eq!(fake.bodies().len(), 1);
}

/// 对方说不认的时候人已经按了打断：不再发。
#[test]
fn an_interrupt_stops_the_second_try() {
    let fake = serve(|_, n| Canned::whole(if n == 1 { refused("400", NOT_MINE) } else { answer(n, "想", "密", "答", &[]) }));
    let mut r = rig("d-seal-stop", &fake, false);
    r.to(&fake, "甲/m", true);
    let s = r.new_session();
    r.ask(s, "一");
    r.core.prompt(s, "二", &mut r.lp);
    r.spin(|core, _| matches!(core.sessions[0].st, St::Count(_)));
    r.core.cancel(s, &mut r.lp);
    r.pump(|seen| seen.last().is_some_and(|l| l.starts_with("0 end Cancelled")));
    assert_eq!(fake.bodies().len(), 2);
    // 没数完的，下一次从头数；对方不认过的不再带，不会又被退回来。
    assert_eq!(r.ask(s, "三"), "0 end EndTurn -");
    assert_eq!(items(&fake.bodies()[2])[..2], ["user 一", "回答 final_answer 答"]);
}

/// 很长的会话换了一家：重数的时候说的话排着，打断马上就停。
#[test]
fn a_long_session_can_be_typed_into_and_stopped_while_it_is_recounted() {
    for (name, responses) in [("d-long", true), ("d-long-chat", false)] {
        let fake = serve(|q, n| Canned::whole(if q.starts_with(b"POST /v1/chat") { text_reply("chat 答") } else { answer(n, "想", "密", "答", &[]) }));
        let mut r = rig(name, &fake, false);
        r.to(&fake, "甲/m", true);
        let s = r.new_session();
        r.ask(s, "一");
        // 这些不是换过来的模型报的，照字节数估早就放不下了：不说窗口有多大，才不压。
        opt::CONTEXT.set(0);
        let long = "很长的一段😀".repeat(20_000);
        for i in 0..8 {
            let calls = [log::CallRef { id: "c", name: "shell", args_raw: long.as_bytes() }];
            let mut v = Vec::new();
            log::assistant(&mut v, format!("第{i}句").as_bytes(), b"", &calls, &log::Usage { input: 1, output: 1, ..Default::default() }, "甲/m", None, 1);
            let sess = &mut r.core.sessions[0];
            sess.log.put_raw(&v, &mut api::Enc::by(&sess.how)).unwrap();
        }
        disk::wait();
        r.to(&fake, "乙/m", responses);
        r.core.prompt(s, "二", &mut r.lp);
        let mut turns = 0;
        r.spin(|core, _| {
            turns += matches!(core.sessions[0].st, St::Count(_)) as usize;
            turns == 3
        });
        r.core.cancel(s, &mut r.lp);
        r.spin(|_, seen| seen.last().is_some_and(|l| l.starts_with("0 end Cancelled")));
        assert_eq!(fake.bodies().len(), 1);
        // 接着问，重数的时候又说了一句：两句一起发，长度对得上。
        r.core.prompt(s, "三", &mut r.lp);
        r.spin(|core, _| matches!(core.sessions[0].st, St::Count(_)));
        r.core.prompt(s, "四", &mut r.lp);
        r.pump(|seen| seen.last().is_some_and(|l| l.starts_with("0 end EndTurn")));
        let body = fake.bodies().pop().unwrap();
        assert!(json::valid(&body), "{}", &body[body.len() - 300..]);
        if responses {
            let all = items(&body);
            assert_eq!((all[1].as_str(), all[2].as_str()), ("assistant 答", "assistant 第0句"));
            assert!(all.last().unwrap().ends_with("三\n四"), "{:?}", all.last());
        } else {
            assert!(body.contains(r#"{"role":"assistant","content":"答"},{"role":"assistant","content":"第0句","tool_calls":[{"#) && body.contains(r#"三\n四"}]"#), "{}", &body[..900]);
        }
    }
}

/// 一条回答的密文有几百 kB：先放在没有名字的文件里，写进日志的一个字节不差，不留下文件。
#[test]
fn a_very_long_sealed_thought_is_kept_whole() {
    let seal = "gAAA甲/+=".repeat(30_000);
    let sent = seal.clone();
    let fake = serve(move |_, n| Canned::pieces(&if n == 0 { answer(0, "想", &sent, "答", &[]) } else { answer(n, "", "", "嗯", &[]) }, 5000));
    let mut r = rig("d-seal-long", &fake, false);
    r.to(&fake, "甲/m", true);
    let s = r.new_session();
    let dir = r.dir.join("data/sessions").join(r.core.id(s));
    r.core.prompt(s, "一", &mut r.lp);
    // 会话目录里前后出现过的文件名。
    let mut names = std::collections::BTreeSet::new();
    let mut look = || names.extend(std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.file_name().into_string().unwrap()));
    r.pump(|seen| {
        look();
        seen.last().is_some_and(|l| l.starts_with("0 end"))
    });
    r.ask(s, "二");
    let body = fake.bodies().pop().unwrap();
    assert!(json::valid(&body) && body.contains(&seal));
    assert!(field(&r.log_lines(s)[1], &["kept", "items", "0", "encrypted_content"]) == seal);
    look();
    assert!(names.contains("log.jsonl") && names.iter().all(|n| ["log.jsonl", "meta.json", "meta.json.tmp", "sock"].contains(&n.as_str())), "{names:?}");
}

/// 断在半句话里的、说完一句又去想的：前面的思考照带，只去掉最后没有东西跟着的那一项。重开以后问的一样。
#[test]
fn a_cut_reply_keeps_the_thoughts_before_the_cut() {
    let item = |body: String| format!(r#"{{"type":"response.output_item.done","item":{{{body}}}}}"#);
    let sealed = |n: usize| item(format!(r#""type":"reasoning","id":"rs_{n}","summary":[],"encrypted_content":"密{n}""#));
    let delta = |kind: &str, text: &str| format!(r#"{{"type":"response.{kind}.delta","summary_index":0,"delta":"{text}"}}"#);
    let think = |n: usize| [delta("reasoning_summary_text", r"先\n想😀"), sealed(n)];
    let half = delta("output_text", "说到一半，😀");
    let said = item(r#""type":"message","phase":"commentary","content":[{"type":"output_text","text":"先说一句😀"}]"#.into());
    let [a, b] = think(1);
    for (k, (first, want)) in [
        (vec![a.clone(), b.clone(), half.clone()], vec!["思考 先\n想😀 密1", "assistant 说到一半，😀"]),
        (vec![a.clone(), b.clone(), said.clone(), half], vec!["思考 先\n想😀 密1", "回答 commentary 先说一句😀", "assistant 说到一半，😀"]),
        (vec![a.clone(), b.clone(), said.clone(), sealed(2)], vec!["思考 先\n想😀 密1", "回答 commentary 先说一句😀"]),
        (vec![a, b, said, delta("reasoning_summary_text", "又想，没想完")], vec!["思考 先\n想😀 密1", "回答 commentary 先说一句😀"]),
    ]
    .into_iter()
    .enumerate()
    {
        let fake = serve(move |_, n| Canned::pieces(&if n == 0 { sse(&first.iter().map(String::as_str).collect::<Vec<_>>()) } else { answer(n, "", "", "嗯", &[]) }, 37));
        let mut r = rig(&format!("d-half{k}"), &fake, false);
        r.to(&fake, "甲/m", true);
        let s = r.new_session();
        assert_eq!(r.ask(s, "一"), "0 end EndTurn -");
        let want: Vec<String> = ["user 一"].into_iter().chain(want).map(String::from).chain([format!("user {}", prompt::REPLY_CUT)]).collect();
        assert_eq!(items(&fake.bodies()[1]), want, "第 {k} 种");
        let id = r.core.id(s).to_owned();
        disk::wait();
        drop(core::mem::replace(&mut r.core, Core::with(Conf { data: r.dir.join("data"), ..Conf::default() })));
        r.to(&fake, "甲/m", true);
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        r.ask(s, "二");
        assert_eq!(items(fake.bodies().last().unwrap())[..want.len()], want, "第 {k} 种，重开以后");
    }
}

/// 密文收到一半断了，或者它不是一项思考的（不认识的一项、一段回答带着它）：这一行照样是合法的，说过的话下一次都带着。
#[test]
fn a_seal_cut_short_or_out_of_place_leaves_the_line_readable() {
    let item = |body: &str| format!(r#"{{"type":"response.output_item.done","item":{{{body}}}}}"#);
    let said = item(r#""type":"message","phase":"commentary","content":[{"type":"output_text","text":"先说一句，结尾是中文"}]"#);
    let thought = |n: usize| item(&format!(r#""type":"reasoning","id":"rs_{n}","summary":[],"encrypted_content":"{}""#, "密+/=".repeat(n)));
    let torn = |n: usize| thought(n).chars().take(200 + n).collect::<String>();
    let end = item(r#""type":"message","phase":"final_answer","content":[{"type":"output_text","text":"说完了😀"}]"#);
    let mixed = end.replace(r#""phase""#, r#""encrypted_content":"别的","phase""#);
    let odd = item(r#""type":"compaction","id":"c","encrypted_content":"别的""#);
    let twice = item(r#""type":"reasoning","id":"rs_2","summary":[],"encrypted_content":"甲","encrypted_content":"乙""#);
    let last = r#"{"type":"response.completed","response":{"output":[]}}"#.to_owned();
    for (k, (first, cut)) in [
        (vec![said.clone(), thought(9), torn(900)], true),
        // 密文收全了，断在它后面。
        (vec![said.clone(), thought(9).trim_end_matches('}').to_owned()], true),
        // 前面的一项、断了的半项都有一截已经写进了没有名字的文件。
        (vec![thought(40_000), said.clone(), torn(90_000)], true),
        (vec![said.clone(), odd.clone(), end.clone(), last.clone()], false),
        (vec![said.clone(), odd.clone(), thought(9), end.clone(), last.clone()], false),
        (vec![said.clone(), mixed, last.clone()], false),
        (vec![said.clone(), twice, end, last.clone()], false),
        (vec![said, odd, last], false),
    ]
    .into_iter()
    .enumerate()
    {
        let done = first.iter().any(|l| l.contains("说完了😀"));
        let fake = serve(move |_, n| Canned::pieces(&if n == 0 { sse(&first.iter().map(String::as_str).collect::<Vec<_>>()) } else { answer(n, "", "", "嗯", &[]) }, 5000));
        let mut r = rig(&format!("d-torn{k}"), &fake, false);
        r.to(&fake, "甲/m", true);
        let s = r.new_session();
        assert_eq!(r.ask(s, "一"), "0 end EndTurn -");
        r.ask(s, "二");
        assert!(r.log_lines(s).iter().all(|l| json::valid(l)), "第 {k} 种：{:?}", r.log_lines(s)[1].chars().rev().take(200).collect::<String>());
        let body = fake.bodies().pop().unwrap();
        let sent = items(&body);
        assert!(json::valid(&body) && sent.iter().any(|l| l.contains("先说一句，结尾是中文")), "第 {k} 种：{sent:?}");
        assert_eq!((sent.iter().any(|l| l.contains("说完了😀")), body.contains("<reply-cut>")), (done, cut), "第 {k} 种");
        assert!(!body.contains("别的") && (k != 4 || body.contains(r#""密+/="#)), "第 {k} 种：{sent:?}");
    }
}

/// Anthropic 的一条回答：一段签了名的思考，说一句，几个调用。空的没有；`stop` 是为什么停。
pub fn message(thought: &str, sign: &str, text: &str, calls: &[(&str, &str, &str)], stop: &str) -> Vec<u8> {
    message_of(r#""input_tokens":100"#, thought, sign, text, calls, stop)
}

/// 同上，开头报的输入是 `input`。
fn message_of(input: &str, thought: &str, sign: &str, text: &str, calls: &[(&str, &str, &str)], stop: &str) -> Vec<u8> {
    let mut e = vec![format!(r#"{{"type":"message_start","message":{{"role":"assistant","content":[],"usage":{{{input},"output_tokens":1}}}}}}"#)];
    let mut n = 0;
    let mut block = |start: &str, deltas: &[String]| {
        e.push(format!(r#"{{"type":"content_block_start","index":{n},"content_block":{{{start}}}}}"#));
        e.extend(deltas.iter().map(|d| format!(r#"{{"type":"content_block_delta","index":{n},"delta":{{{d}}}}}"#)));
        e.push(format!(r#"{{"type":"content_block_stop","index":{n}}}"#));
        n += 1;
    };
    if !(thought.is_empty() && sign.is_empty()) {
        let mut all = vec![r#""type":"thinking_delta","thinking":"""#.to_owned(), format!(r#""type":"thinking_delta","thinking":{}"#, quote(thought))];
        if !sign.is_empty() {
            all.push(format!(r#""type":"signature_delta","signature":"{sign}""#));
        }
        block(r#""type":"thinking","thinking":"","signature":"""#, &all);
    }
    if !text.is_empty() {
        block(r#""type":"text","text":"""#, &[format!(r#""type":"text_delta","text":{}"#, quote(text))]);
    }
    for (id, name, args) in calls {
        let (a, b) = args.split_at(args.len().min(5));
        block(&format!(r#""type":"tool_use","id":"{id}","name":"{name}","input":{{}}"#), &[a, b].map(|s| format!(r#""type":"input_json_delta","partial_json":{}"#, quote(s))));
    }
    e.push(format!(r#"{{"type":"message_delta","delta":{{"stop_reason":"{stop}"}},"usage":{{"output_tokens":20}}}}"#));
    e.push(r#"{"type":"message_stop"}"#.into());
    sse(&e.iter().map(String::as_str).collect::<Vec<_>>())
}

impl Rig {
    fn claude(&mut self, fake: &Fake, model: &str) {
        self.core.conf.route = Route::to(fake.url(), model, "high", "sk-测试").anthropic().into();
    }
}

/// 一次 Anthropic 请求里的几条消息，一条一行：谁说的，里面的几块；打了点的后面有个星号。
fn blocks(body: &str) -> Vec<String> {
    assert!(json::valid(body), "{body}");
    let mut all = Vec::new();
    for i in (0..).map(|i: usize| i.to_string()) {
        if json::get(body, &["messages", &i]).is_none() {
            return all;
        }
        let mut line = field(body, &["messages", &i, "role"]);
        for k in (0..).map(|k: usize| k.to_string()).take_while(|k| json::get(body, &["messages", &i, "content", k]).is_some()) {
            let of = |name: &str| field(body, &["messages", &i, "content", &k, name]);
            line += &match of("type").as_str() {
                "thinking" => format!(" 思考({} {})", of("thinking"), of("signature")),
                "text" => format!(" 字({})", spoken(&of("text"))),
                "tool_use" => format!(" 调用({} {})", of("id"), of("input")),
                "tool_result" => format!(" 结果({} {})", of("tool_use_id"), of("content").trim_end()),
                kind => panic!("{kind}"),
            };
            line += if of("cache_control") == r#"{"type":"ephemeral"}"# { "*" } else { "" };
        }
        all.push(line);
    }
    all
}

/// 去掉打点，到消息的末尾为止，不算收口：前一次请求的这一截，总是后一次的开头。
fn prefix(body: &str) -> String {
    let s = body.replace(r#","cache_control":{"type":"ephemeral"}"#, "");
    s[..s.find(r#"],"tools""#).unwrap()].trim_end_matches("]}").to_owned()
}

/// 正在想、还没有字的时候切走又切回来：再说一声开始想了，不然「思考中」要等头一个字。
#[test]
fn a_thought_without_words_yet_is_replayed() {
    let fake = serve(|_, _| {
        stalled(&[r#"{"type":"message_start","message":{"usage":{"input_tokens":3}}}"#, r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}"#])
    });
    let mut r = rig("d-think", &fake, false);
    r.claude(&fake, "甲/m");
    let s = r.new_session();
    r.core.prompt(s, "说😀", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" thought ")));
    let mut again = Vec::new();
    r.core.replay(s, &mut |s, u| note(&mut again, show(s, u)));
    assert_eq!(labels(&again), ["0 thought \"\""]);
    r.core.cancel(s, &mut r.lp);
    r.pump(ended);
}

/// 用着工具说了两句：思考带着签名原样回去，编号里不许用的字换掉、日志里是原来的；工具结果和后面的话在一条里；每一次请求都是下一次的开头；
/// 重开以后问的一样；撤回最后一回合也一样。
#[test]
fn signed_thoughts_go_back_and_every_request_continues_the_last() {
    let args = shell_args("echo 输出😀", "");
    let input = args.replace('\\', "");
    let fake = serve(move |_, n| {
        Canned::pieces(&match n {
            0 => message("先想😀", "签/+0=", "看一眼，结尾是中文", &[("functions.shell:0", "shell", &args), ("call_2", "shell", &args)], "tool_use"),
            1 => message("", "签1", "好了😀", &[], "end_turn"),
            _ => message("", "", "嗯", &[], "end_turn"),
        }, 41)
    });
    let mut r = rig("d-ant", &fake, false);
    r.claude(&fake, "甲/m");
    let s = r.new_session();
    assert_eq!(r.ask(s, "跑个命令😀"), "0 end EndTurn -");
    r.ask(s, "再来");
    r.ask(s, "三");
    let head = String::from_utf8_lossy(&fake.requests.lock().unwrap()[0]).lines().next().unwrap().to_owned();
    assert_eq!(head, "POST /v1/messages HTTP/1.1");
    let called = format!("assistant 思考(先想😀 签/+0=) 字(看一眼，结尾是中文) 调用(functionsushell60 {input}) 调用(call_2 {input})");
    let done = |mark: &str| format!("user 结果(functionsushell60 输出😀) 结果(call_2 输出😀){mark}");
    let bodies = fake.bodies();
    assert_eq!(blocks(&bodies[0]), ["user 字(跑个命令😀)*"]);
    assert_eq!(blocks(&bodies[1]), ["user 字(跑个命令😀)*", &called, &done("*")]);
    assert_eq!(blocks(&bodies[2]), ["user 字(跑个命令😀)", &called, &done("*"), "assistant 思考( 签1) 字(好了😀)", "user 字(再来)*"]);
    assert_eq!(blocks(&bodies[3])[3..], ["assistant 思考( 签1) 字(好了😀)", "user 字(再来)*", "assistant 字(嗯)", "user 字(三)*"]);
    let sent = |n: usize| prefix(&body_of(&fake.requests.lock().unwrap()[n]));
    assert!((0..3).all(|n| sent(n + 1).starts_with(&sent(n))));
    let lines = r.log_lines(s);
    assert!(lines[1].contains(r#""kept":{"family":"anthropic","blocks":[{"signature":"签/+0=","reasoning":10,"raw":10},{"text":27},{"call":0},{"call":1}]}"#) && lines[1].contains(r#""id":"functions.shell:0""#), "{}", lines[1]);
    assert!(!lines[4].contains(r#""reasoning":"""#), "没有字的思考不写：{}", lines[4]);

    // 撤回最后一回合再说，重开以后撤回再说：都和头一次一样。
    assert_eq!(r.core.undo(s, &mut r.lp).unwrap().flat(), "三");
    r.ask(s, "三");
    assert_eq!(r.core.undo(s, &mut r.lp).unwrap().flat(), "三");
    disk::wait();
    let id = r.core.id(s).to_owned();
    drop(core::mem::replace(&mut r.core, Core::with(Conf { data: r.dir.join("data"), ..Conf::default() })));
    r.claude(&fake, "甲/m");
    r.seen.clear();
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.ask(s, "三");
    let bodies = fake.bodies();
    assert_eq!((blocks(&bodies[4]), blocks(&bodies[5])), (blocks(&bodies[3]), blocks(&bodies[3])));
}

/// 对方把每一步的说明写成夹在调用中间的思考（官方文档 progress-updates）：一块不少、照原来的先后带回去，后面的请求、重开以后都一样。说了一句才又想的，
/// 日志里思考那一格早收口了，也带得回去。断在半路的只丢最后没说完的那一块。
#[test]
fn thoughts_between_calls_go_back_where_they_were() {
    let args = |s: &str| shell_args(&format!("echo {s}"), "");
    let steps = {
        let mut all = Vec::new();
        let one = |thought: &str, sign: &str, text: &str, calls: &[(&str, &str, &str)]| String::from_utf8(message(thought, sign, text, calls, "tool_use")).unwrap();
        // 几条拼成一条：头、尾各留一个。
        for (part, more) in [one("先想😀\n", "签a", "", &[("x", "shell", &args("甲"))]), one("再看\"乙\"", "签b", "说一句，结尾是中文", &[]), one("最后看丙😀", "签c", "", &[("y", "shell", &args("乙"))])].into_iter().zip([true, true, false]) {
            let events: Vec<String> = part.split("\n\n").filter(|e| e.contains("content_block") || !more && e.contains("message_")).map(String::from).collect();
            all.extend(events.into_iter().filter(|e| !e.contains("message_start")));
        }
        all.join("\n\n") + "\n\n"
    };
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
    let whole = format!("{head}{}", &steps[steps.find("event:").or(steps.find("data:")).unwrap()..]);
    let torn = format!("{head}{}", &steps[steps.find("event:").or(steps.find("data:")).unwrap()..steps.find("最后看丙").unwrap()]);
    let fake = serve(move |_, n| {
        Canned::pieces(&match n {
            0 => whole.clone().into_bytes(),
            2 => torn.clone().into_bytes(),
            _ => message("嗯", &format!("签{n}"), "好", &[], "end_turn"),
        }, 43)
    });
    let mut r = rig("d-ant-between", &fake, false);
    r.core.second_ms = 1;
    r.claude(&fake, "甲/m");
    let s = r.new_session();
    assert_eq!(r.ask(s, "一"), "0 end EndTurn -");
    let input = |s: &str| args(s).replace('\\', "");
    let first = format!("assistant 思考(先想😀\n 签a) 调用(x {}) 思考(再看\"乙\" 签b) 字(说一句，结尾是中文) 思考(最后看丙😀 签c) 调用(y {})", input("甲"), input("乙"));
    assert_eq!(blocks(&fake.bodies()[1])[1..], [first.clone(), "user 结果(x 甲) 结果(y 乙)*".into()]);
    // 这一条断了：调用不留，它后面的思考盖着它，也不带；前面的照带。
    assert_eq!(r.ask(s, "二"), "0 end EndTurn -");
    let cut = [first, "user 结果(x 甲) 结果(y 乙)".into(), "assistant 思考(嗯 签1) 字(好)".into(), "user 字(二)*".into(), "assistant 思考(先想😀\n 签a) 字(说一句，结尾是中文)".into(), format!("user 字({})*", prompt::REPLY_CUT)];
    let got = blocks(&fake.bodies()[3]);
    assert_eq!(got[1..], cut);
    // 重开以后问的一样。
    let id = r.core.id(s).to_owned();
    r.ask(s, "三");
    assert_eq!(r.core.undo(s, &mut r.lp).unwrap().flat(), "三");
    disk::wait();
    drop(core::mem::replace(&mut r.core, Core::with(Conf { data: r.dir.join("data"), ..Conf::default() })));
    r.claude(&fake, "甲/m");
    r.seen.clear();
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.ask(s, "三");
    let bodies = fake.bodies();
    assert_eq!((blocks(&bodies[5]), bodies.len()), (blocks(&bodies[4]), 6));
    let sent = |n: usize| prefix(&body_of(&fake.requests.lock().unwrap()[n]));
    assert!(sent(1).starts_with(&sent(0)) && sent(2).starts_with(&sent(1)) && sent(4).starts_with(&sent(3)));
}

/// 没有命中的、命中的、写进缓存的各有各的价：发给界面的、记进日志的都照这样算，没有写成回答的那一次也算。
#[test]
fn what_is_written_to_the_cache_is_paid_at_its_own_price() {
    let used = r#""input_tokens":40,"cache_creation_input_tokens":60,"cache_read_input_tokens":400"#;
    let fake = serve(move |_, n| Canned::whole(if n == 0 { message_of(used, "", "", "", &[], "end_turn") } else { message_of(used, "想", "签", "好了😀", &[], "end_turn") }));
    let mut r = rig("d-paid", &fake, false);
    r.core.second_ms = 1;
    r.claude(&fake, "甲/m");
    let prices = &mut r.core.conf.route_mut().prices;
    ["0.000005", "0.000007", "0.000001", "0.000011"].iter().enumerate().for_each(|(i, v)| price::take(prices, i, v).unwrap());
    price::settle(prices, "");
    let s = r.new_session();
    r.ask(s, "做事");
    let paid: Vec<_> = r.log_lines(s).iter().filter(|l| l.contains("\"usage\"")).map(|l| ["k", "usage"].map(|k| field(l, &[k]))).collect();
    let usage = r#"{"input":500,"output":20,"cache_read":400,"cache_write":60,"cost":1400}"#;
    assert_eq!(paid, [["spent", usage], ["assistant", usage]]);
    let told: Vec<_> = r.seen.iter().filter_map(|l| l.split_once(" 花了 ")).map(|x| x.1).collect();
    assert_eq!(told, ["1400 [0, 0, 0]"; 2], "{:#?}", r.seen);
}

/// 三种接口、几家换着用：思考只带回给写它的那一家的那种接口，别的只有字。同一家换了型号的照带。
#[test]
fn three_apis_take_turns_in_one_session() {
    let fake = serve(|q, n| {
        Canned::whole(if q.starts_with(b"POST /v1/chat") {
            text_reply("chat 答")
        } else if q.starts_with(b"POST /v1/responses") {
            answer(n, "想", &format!("密{n}"), &format!("答{n}😀"), &[])
        } else {
            message("想", &format!("签{n}"), &format!("答{n}😀"), &[], "end_turn")
        })
    });
    let mut r = rig("d-three", &fake, false);
    r.claude(&fake, "甲/m");
    let s = r.new_session();
    r.ask(s, "一");
    r.to(&fake, "甲/m", true);
    r.ask(s, "二");
    r.to(&fake, "甲/m", false);
    r.ask(s, "三");
    r.claude(&fake, "甲/别的型号");
    r.ask(s, "四");
    r.claude(&fake, "乙/m");
    r.ask(s, "五");
    r.to(&fake, "甲/m", true);
    r.ask(s, "六");
    let bodies = fake.bodies();
    assert_eq!(items(&bodies[1]), ["user 一", "assistant 答0😀", "user 二"]);
    assert!(bodies[2].contains(r#"{"role":"assistant","content":"答0😀"}"#) && !bodies[2].contains("想") && !bodies[2].contains("签"), "{}", bodies[2]);
    assert_eq!(blocks(&bodies[3]), ["user 字(一)", "assistant 思考(想 签0) 字(答0😀)", "user 字(二)", "assistant 字(答1😀)", "user 字(三)*", "assistant 字(chat 答)", "user 字(四)*"]);
    assert_eq!(blocks(&bodies[4])[1..], ["assistant 字(答0😀)", "user 字(二)", "assistant 字(答1😀)", "user 字(三)", "assistant 字(chat 答)", "user 字(四)*", "assistant 字(答3😀)", "user 字(五)*"]);
    assert_eq!(items(&bodies[5])[1..5], ["assistant 答0😀", "user 二", "思考 想 密1", "回答 final_answer 答1😀"]);
    // 撤回两回合，再换回来说。
    assert_eq!([(); 2].map(|_| r.core.undo(s, &mut r.lp).unwrap().flat()), ["六", "五"]);
    r.claude(&fake, "甲/m");
    r.ask(s, "再");
    let last = blocks(&fake.bodies()[6]);
    assert_eq!(last[..6], ["user 字(一)", "assistant 思考(想 签0) 字(答0😀)", "user 字(二)", "assistant 字(答1😀)", "user 字(三)", "assistant 字(chat 答)"]);
    assert_eq!(last[6..], ["user 字(四)*", "assistant 思考(想 签3) 字(答3😀)", "user 字(再)*"]);
}

/// 压缩换掉了前面的几条，留下的几条里的思考签的是原来的那些：头一次就不带，不等对方退回来。压缩以后新来的照带。重开以后一样。
#[test]
fn thoughts_signed_before_a_compaction_stay_behind() {
    let fake = serve(|_, n| {
        Canned::whole(if n == 3 {
            message("", "", &format!("<title>题目😀</title>\n<summary>\n{}\n</summary>", "摘要，结尾是中文".repeat(20)), &[], "end_turn")
        } else {
            message("想", &format!("签{n}"), &if n < 2 { "很长的回答".repeat(3000) } else { format!("答{n}😀") }, &[], "end_turn")
        })
    });
    let mut r = rig("d-ant-sum", &fake, false);
    r.claude(&fake, "甲/m");
    let s = r.new_session();
    ["一", "二", "三"].iter().for_each(|t| drop(r.ask(s, t).to_owned()));
    let signs = |n: usize| blocks(&fake.bodies()[n]).iter().filter_map(|l| Some(l.split_once("思考(想 ")?.1.split_once(')')?.0.to_owned())).collect::<Vec<_>>();
    assert_eq!(signs(2), ["签0", "签1"]);
    assert!(r.core.compact(s, "写短一点", &mut r.lp));
    r.spin(|core, _| !core.compacting(s));
    disk::wait();
    // 写摘要的那一次，前面的一条都没有变：照带。
    assert!(!signs(3).is_empty());
    let rows = r.log_lines(s);
    assert!(rows.last().unwrap().contains("摘要，结尾是中文"));
    let kept = blocks_after(&rows);
    assert!(kept > 0, "压缩以后留着带思考的回答，才试得到");
    r.ask(s, "四");
    r.ask(s, "五");
    assert_eq!((signs(4), signs(5)), (vec![], vec!["签4".to_owned()]));
    let id = r.core.id(s).to_owned();
    drop(core::mem::replace(&mut r.core, Core::with(Conf { data: r.dir.join("data"), ..Conf::default() })));
    r.claude(&fake, "甲/m");
    r.seen.clear();
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.ask(s, "六");
    assert_eq!(signs(6), ["签4", "签5"]);
    let sent = |n: usize| prefix(&body_of(&fake.requests.lock().unwrap()[n]));
    assert!(sent(5).starts_with(&sent(4)) && sent(6).starts_with(&sent(5)));
    assert_eq!(fake.bodies().len(), 7);
}

/// 压缩以后又撤掉它：前面的几条回来了，它们的思考也跟着带得回去，不等到重开。重开以后问的一样。
#[test]
fn thoughts_come_back_when_the_compaction_is_undone() {
    let fake = serve(|_, n| {
        Canned::whole(if n == 3 {
            message("", "", &format!("<title>题目😀</title>\n<summary>\n{}\n</summary>", "摘要，结尾是中文".repeat(20)), &[], "end_turn")
        } else {
            message("想", &format!("签{n}"), &if n < 2 { "很长的回答".repeat(3000) } else { format!("答{n}😀") }, &[], "end_turn")
        })
    });
    let mut r = rig("d-ant-undo", &fake, false);
    r.claude(&fake, "甲/m");
    let s = r.new_session();
    ["一", "二", "三"].iter().for_each(|t| drop(r.ask(s, t).to_owned()));
    let signs = |n: usize| blocks(&fake.bodies()[n]).iter().filter_map(|l| Some(l.split_once("思考(想 ")?.1.split_once(')')?.0.to_owned())).collect::<Vec<_>>();
    assert!(r.core.compact(s, "写短一点", &mut r.lp));
    r.spin(|core, _| !core.compacting(s));
    disk::wait();
    r.ask(s, "四");
    assert_eq!(signs(4), [""; 0]);
    assert_eq!(r.core.undo(s, &mut r.lp).unwrap().flat(), "四");
    assert!(r.core.undo(s, &mut r.lp).is_some());
    r.ask(s, "五");
    r.ask(s, "六");
    assert_eq!((signs(5), signs(6)), (["签0", "签1", "签2"].map(String::from).to_vec(), ["签0", "签1", "签2", "签5"].map(String::from).to_vec()));
    let id = r.core.id(s).to_owned();
    drop(core::mem::replace(&mut r.core, Core::with(Conf { data: r.dir.join("data"), ..Conf::default() })));
    r.claude(&fake, "甲/m");
    r.seen.clear();
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.ask(s, "七");
    assert_eq!(signs(7), ["签0", "签1", "签2", "签5", "签6"]);
    let sent = |n: usize| prefix(&body_of(&fake.requests.lock().unwrap()[n]));
    assert!(sent(5).starts_with(&sent(2)) && sent(6).starts_with(&sent(5)) && sent(7).starts_with(&sent(6)));
    assert_eq!(fake.bodies().len(), 8);
}

/// 压缩那一行换掉的几行后面，还留着几条带签名的回答。
fn blocks_after(rows: &[String]) -> usize {
    let upto: usize = field(rows.last().unwrap(), &["upto"]).parse().unwrap();
    rows[upto..].iter().filter(|l| l.contains(r#""family":"anthropic""#)).count()
}

/// 对方说签名对不上：同 responses，去掉思考再发一次，一个回合只这样一次。以前的日志里有整块空白的字，照几块带回去被拒的也是。
#[test]
fn a_refused_signature_is_left_out_once() {
    for (name, why) in [
        ("d-ant-seal", "messages.1.content.0: Invalid `signature` in `thinking` block"),
        ("d-ant-blank", "messages: text content blocks must contain non-whitespace text"),
    ] {
        let fake = serve(move |_, n| {
            Canned::whole(match n {
                1 => refused("400", why),
                4 | 5 => refused("400", "messages.5.content.0: `thinking` blocks in the latest assistant message cannot be modified. 结尾是中文"),
                _ => message("想", &format!("签{n}"), "答", &[], "end_turn"),
            })
        });
        let mut r = rig(name, &fake, false);
        r.claude(&fake, "甲/m");
        let s = r.new_session();
        r.ask(s, "一");
        assert_eq!(r.ask(s, "二"), "0 end EndTurn -");
        assert!(!r.seen.iter().any(|l| l.contains(" retry ")), "{:?}", r.seen);
        let of = |n: usize| blocks(&fake.bodies()[n]);
        assert_eq!(of(1), ["user 字(一)*", "assistant 思考(想 签0) 字(答)", "user 字(二)*"]);
        assert_eq!(of(2), ["user 字(一)*", "assistant 字(答)", "user 字(二)*"]);
        // 去掉以后来的照样带。
        r.ask(s, "三");
        assert_eq!((of(3)[1].as_str(), of(3)[3].as_str()), ("assistant 字(答)", "assistant 思考(想 签2) 字(答)"));
        assert!(r.ask(s, "四").contains("cannot be modified"), "{:?}", r.seen.last());
        assert_eq!((of(4)[5].as_str(), of(5)[5].as_str(), fake.bodies().len()), ("assistant 思考(想 签3) 字(答)", "assistant 字(答)", 6));
    }
}

/// 对方不认以前的思考（改过 `prompt.md`、换过密钥）：在日志里记一笔。重开几次都不再带它们，不会每次都先被退回来一次；后来的照样带。
#[test]
fn refused_thoughts_stay_behind_after_a_restart() {
    for (name, responses) in [("d-ant-forget", false), ("d-resp-forget", true)] {
        let args = shell_args("echo 好", "");
        // 第一回合的不认；第二回合里的两条是去掉以后写的，前面什么都没有接上，认。
        let bad = |q: &[u8]| fmt::find(q, "印0".as_bytes()).is_some();
        let fake = serve(move |q, n| {
            let (seal, calls): (_, &[(&str, &str, &str)]) = (format!("印{n}"), if n == 2 { &[("x", "shell", &args)] } else { &[] });
            Canned::whole(match bad(q) {
                true if responses => refused("400", NOT_MINE),
                true => refused("400", "messages.1.content.0: Invalid `signature` in `thinking` block. The block is bound to a different conversation."),
                false if responses => answer(n, "想", &seal, "答", calls),
                false => message("想", &seal, "答", calls, if n == 2 { "tool_use" } else { "end_turn" }),
            })
        });
        let mut r = rig(name, &fake, false);
        let to = |r: &mut Rig| if responses { r.to(&fake, "甲/m", true) } else { r.claude(&fake, "甲/m") };
        to(&mut r);
        let mut s = r.new_session();
        ["一", "二"].iter().for_each(|t| assert_eq!(r.ask(s, t), "0 end EndTurn -", "{name}"));
        assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "end", "user", "spent", "assistant", "tool", "assistant", "end"], "{name}");
        for says in [["三", "四"], ["五", "六"]] {
            let id = r.core.id(s).to_owned();
            disk::wait();
            drop(core::mem::replace(&mut r.core, Core::with(Conf { data: r.dir.join("data"), ..Conf::default() })));
            to(&mut r);
            r.seen.clear();
            s = r.core.load_session(&id, &mut r.lp).unwrap();
            says.iter().for_each(|t| assert_eq!(r.ask(s, t), "0 end EndTurn -", "{name}"));
        }
        let seals = |n: usize| (0..9).filter(|k| fake.bodies()[n].contains(&format!("印{k}"))).collect::<Vec<_>>();
        assert_eq!((0..fake.bodies().len()).map(seals).collect::<Vec<_>>(), [vec![], vec![0], vec![], vec![2], vec![2, 3], vec![2, 3, 4], vec![2, 3, 4, 5], vec![2, 3, 4, 5, 6]], "{name}");
    }
}

/// 对方说不认带回去的思考，可是一条都没有带：去掉也还是一样的请求，当场报错，不再发一次。
#[test]
fn a_refusal_with_no_thoughts_to_leave_behind_is_said_at_once() {
    for (name, responses) in [("d-ant-none", false), ("d-resp-none", true)] {
        let fake = serve(move |_, _| Canned::whole(refused("400", if responses { NOT_MINE } else { "messages.1.content.0: Invalid `signature` in `thinking` block." })));
        let mut r = rig(name, &fake, false);
        if responses { r.to(&fake, "甲/m", true) } else { r.claude(&fake, "甲/m") };
        let s = r.new_session();
        assert!(r.ask(s, "一").contains("HTTP 400"), "{name} {:?}", r.seen.last());
        assert_eq!(fake.bodies().len(), 1, "{name}");
    }
}

/// 重开前后带回去的思考一样。甲：单独 `/compact` 时对方不认以前的思考；乙：不认的那一轮撤回以后又说了几句。假服务器照官方的
/// 规矩验签名：每一条思考都要和写它的时候一样，紧跟着同一条前面的思考。
#[test]
fn thoughts_left_behind_are_the_same_after_a_restart() {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    for (name, alone) in [("d-ant-left-fold", true), ("d-ant-left-undo", false)] {
        // 每一条思考写的时候，它前面最近的是哪一条；编号比 `old` 小的从某一刻起都不认。
        let before = std::sync::Mutex::new(std::collections::HashMap::<usize, Option<usize>>::new());
        let old = std::sync::Arc::new(AtomicUsize::new(0));
        let least = old.clone();
        let signs = |q: &str| q.split("签").skip(1).filter_map(|t| t.split('号').next()?.parse::<usize>().ok()).collect::<Vec<_>>();
        let fake = serve(move |q, n| {
            let q = String::from_utf8_lossy(q);
            let (got, mut before) = (signs(&q), before.lock().unwrap());
            let moved = got.windows(2).any(|w| before.get(&w[1]).is_some_and(|x| *x != Some(w[0])));
            Canned::whole(if moved || got.iter().any(|k| *k < least.load(Relaxed)) {
                refused("400", "messages.1.content.0: Invalid `signature` in `thinking` block. The block is bound to a different conversation.")
            } else if q.contains("写短一点") {
                message("", "", &format!("<title>题目😀</title>\n<summary>\n{}\n</summary>", "摘要，结尾是中文".repeat(20)), &[], "end_turn")
            } else {
                before.insert(n, got.last().copied());
                message("想", &format!("签{n}号"), &if n < 2 { "很长的回答".repeat(3000) } else { format!("答{n}😀") }, &[], "end_turn")
            })
        });
        let mut r = rig(name, &fake, false);
        r.claude(&fake, "甲/m");
        let s = r.new_session();
        let done = "0 end EndTurn -";
        ["一", "二"].iter().for_each(|t| assert_eq!(r.ask(s, t), done, "{name}"));
        old.store(2, Relaxed);
        if alone {
            assert!(r.core.compact(s, "写短一点", &mut r.lp));
            r.spin(|core, _| !core.compacting(s));
        } else {
            assert_eq!(r.ask(s, "三"), done, "{name}");
            assert!(r.core.undo(s, &mut r.lp).is_some());
        }
        ["四", "五", "六"].iter().for_each(|t| assert_eq!(r.ask(s, t), done, "{name}"));
        let (n, id) = (fake.bodies().len(), r.core.id(s).to_owned());
        disk::wait();
        drop(core::mem::replace(&mut r.core, Core::with(Conf { data: r.dir.join("data"), ..Conf::default() })));
        r.claude(&fake, "甲/m");
        r.seen.clear();
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        assert_eq!(r.ask(s, "七"), done, "{name}");
        // 重开以后只请求了一次；前面带着的和上一次一样，只多了上一条回答的。
        let sent = fake.bodies().iter().map(|b| signs(b)).collect::<Vec<_>>();
        let (last, now) = (&sent[n - 1], &sent[n..]);
        assert!(!last.is_empty() && now.len() == 1 && now[0][..now[0].len() - 1] == last[..], "{name} {sent:?} {:?}", kinds(&r.log_lines(s)));
    }
}

/// 单独 `/compact` 时对方不认以前的思考，压完马上退出：重开以后不再带留着的那几条的思考，一次都不被退回来。
#[test]
fn thoughts_refused_while_compacting_stay_behind_after_quitting_at_once() {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    let old = std::sync::Arc::new(AtomicBool::new(false));
    let refuse = old.clone();
    let fake = serve(move |q, n| {
        let q = body_of(q);
        Canned::whole(if refuse.load(Relaxed) && (0..3).any(|k| q.contains(&format!("encrypted_content\":\"密{k}"))) {
            refused("400", NOT_MINE)
        } else if q.contains("写短一点") {
            answer(n, "", "", &format!("<title>题目😀</title>\n<summary>\n{}\n</summary>", "摘要，结尾是中文".repeat(20)), &[])
        } else {
            answer(n, "想", &format!("密{n}"), &if n < 2 { "很长的回答".repeat(3000) } else { format!("答{n}😀") }, &[])
        })
    });
    let mut r = rig("d-seal-quit", &fake, false);
    r.to(&fake, "甲/m", true);
    let s = r.new_session();
    ["一", "二", "三"].iter().for_each(|t| assert_eq!(r.ask(s, t), "0 end EndTurn -"));
    old.store(true, Relaxed);
    assert!(r.core.compact(s, "写短一点", &mut r.lp));
    r.spin(|core, _| !core.compacting(s));
    let id = r.core.id(s).to_owned();
    disk::wait();
    assert_eq!(kinds(&r.log_lines(s)).split_off(8), ["end", "spent", "compact"]);
    drop(core::mem::replace(&mut r.core, Core::with(Conf { data: r.dir.join("data"), ..Conf::default() })));
    r.to(&fake, "甲/m", true);
    r.seen.clear();
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    ["四", "五"].iter().for_each(|t| assert_eq!(r.ask(s, t), "0 end EndTurn -"));
    let bodies = fake.bodies();
    let sent = |n: usize| items(&bodies[n]).into_iter().filter(|l| l.starts_with("思考") || l.contains("答2")).collect::<Vec<_>>();
    assert_eq!((bodies.len(), sent(5).len(), sent(6).len()), (7, 1, 2), "{:?} {:?}", sent(5), sent(6));
}

/// 写满了最大输出：断在思考里的，签没签名都只有思考，不发，两边的话并成一条；断在字里的，字照发，后面是接着说的那一句。请求从来不以思考结尾。
#[test]
fn a_reply_cut_inside_a_thought_leaves_no_half_thought() {
    for (name, sign) in [("d-ant-full", ""), ("d-ant-full-sign", "签0")] {
        let fake = serve(move |_, n| {
            Canned::whole(match n {
                0 => message("想到一半😀", sign, "", &[], "max_tokens"),
                1 => message("想", "签1", "说到一半", &[], "max_tokens"),
                _ => message("", "", "完了", &[], "end_turn"),
            })
        });
        let mut r = rig(name, &fake, false);
        r.claude(&fake, "甲/m");
        let s = r.new_session();
        assert_eq!(r.ask(s, "一"), "0 end EndTurn -");
        let bodies = fake.bodies();
        let first = format!("user 字(一\n{})*", prompt::OUTPUT_LIMIT);
        assert_eq!(blocks(&bodies[1]), [first.as_str()]);
        assert_eq!(blocks(&bodies[2]), [&first, "assistant 思考(想 签1) 字(说到一半)", &format!("user 字({})*", prompt::REPLY_CUT)]);
        assert_eq!(bodies.len(), 3);
    }
}

/// Claude 拒答：说明给人看；说到一半的不算数，以后的请求里没有它，重开也一样。撤回那一句再问，请求里就没有拒答的那一轮了。
#[test]
fn a_refused_reply_is_dropped_and_explained() {
    let refusal = |text: &str, details: &str| {
        let (thought, sign) = if text.is_empty() { ("", "") } else { ("想", "签") };
        message(thought, sign, text, &[], &format!(r#"refusal","stop_details":{details},"stop_sequence":""#))
    };
    let policy = "the reply was stopped by the provider's content policy";
    let long = "说到一半，结尾是表情😀".repeat(400);
    let told = r#"{"type":"refusal","category":"cyber","explanation":"This request \"looks\" risky 😀，密钥是 sk-测试"}"#;
    for (name, text, details, why) in [
        ("d-ant-no", "说到一半，结尾是表情😀", told, format!("{policy}: This request \"looks\" risky 😀，密钥是 ***")),
        ("d-ant-no-long", &*long, r#"{"category":null,"explanation":null,"type":"refusal"}"#, policy.to_owned()),
        ("d-ant-no-null", "", "null", policy.to_owned()),
    ] {
        let first = refusal(text, details);
        let fake = serve(move |_, n| Canned::whole(if n == 1 { first.clone() } else { message("想", &format!("签{n}"), "好", &[], "end_turn") }));
        let mut r = rig(name, &fake, false);
        r.claude(&fake, "甲/m");
        let s = r.new_session();
        r.ask(s, "一");
        assert_eq!(r.ask(s, "二"), format!("0 end EndTurn {why:?}"));
        assert!(!r.seen.iter().any(|l| l.contains(" retry ")), "{:?}", r.seen);
        // 重开以后一样。
        let id = r.core.id(s).to_owned();
        disk::wait();
        drop(core::mem::replace(&mut r.core, Core::with(Conf { data: r.dir.join("data"), ..Conf::default() })));
        r.claude(&fake, "甲/m");
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        r.ask(s, "三");
        let asked = blocks(&fake.bodies()[2]);
        assert_eq!((asked.len(), asked[1].as_str()), (3, "assistant 思考(想 签0) 字(好)"), "{asked:?}");
        assert!(asked[2].starts_with("user 字(二\n<turn-ended") && asked[2].ends_with("三)*"), "{asked:?}");
        // 用掉的照样记着。
        assert_eq!(r.log_lines(s).iter().filter(|l| l.contains("\"usage\"")).count(), 3);
        for back in ["三", "二"] {
            assert_eq!(r.core.undo(s, &mut r.lp).unwrap().flat(), back);
        }
        r.ask(s, "四");
        assert_eq!(blocks(&fake.bodies()[3])[1..], ["assistant 思考(想 签0) 字(好)", "user 字(四)*"]);
    }
}

/// 每一条都写到输出上限的：接着要三次就停，三种接口一样。人说了「继续」又从头数；中间有一条没写满的也从头数。
#[test]
fn replies_that_keep_filling_up_stop_the_turn() {
    let whole = |api: &str, n: usize, full: bool, calls: &[(&str, &str, &str)]| match (api, full) {
        ("anthropic", _) => message("想", &format!("签{n}"), if calls.is_empty() { "半句" } else { "" }, calls, if full { "max_tokens" } else { "tool_use" }),
        ("openai-responses", true) => sse(&[r#"{"type":"response.output_text.delta","delta":"半句"}"#, r#"{"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"},"usage":{"input_tokens":3,"output_tokens":2}}}"#]),
        (_, true) => sse(&[r#"{"choices":[{"delta":{"reasoning_content":"只有思考"},"finish_reason":"length"}]}"#, "[DONE]"]),
        _ => unreachable!(),
    };
    for api in ["openai-chat", "openai-responses", "anthropic"] {
        let args = shell_args("echo 好", "");
        // 停过一次以后说的是「继续」；走 anthropic 的，第 2 条没有写满。
        let mixed = api == "anthropic";
        let fake = serve(move |_, n| Canned::whole(if mixed && n == 2 { whole(api, n, false, &[("x", "shell", &args)]) } else { whole(api, n, true, &[]) }));
        let mut r = rig(&format!("d-full-{api}"), &fake, false);
        match api {
            "anthropic" => r.claude(&fake, "甲/m"),
            "openai-responses" => r.to(&fake, "openai/m", true),
            _ => {}
        }
        let s = r.new_session();
        let end = "0 end EndTurn \"the replies keep hitting the output limit\"";
        assert_eq!(r.ask(s, "一"), end, "{api}");
        let first = if mixed { 7 } else { 4 };
        assert_eq!((fake.bodies().len(), r.seen.iter().any(|l| l.contains(" retry "))), (first, false), "{api}");
        assert_eq!(r.log_lines(s).iter().filter(|l| l.contains("\"cut\":true")).count(), first - 1 - mixed as usize, "{api}");
        assert_eq!((r.ask(s, "继续"), fake.bodies().len()), (end.into(), first + 4), "{api}");
        opt::FULL_REPLIES.set(0);
        assert_eq!((r.ask(s, "继续"), fake.bodies().len()), (end.into(), first + 5), "{api}");
        opt::FULL_REPLIES.set(3);
    }
}

/// 思考藏着不给看，又写满了输出上限：收到的是空的一条。不重试，也不接着要。
#[test]
fn a_reply_filled_up_by_hidden_thoughts_is_not_asked_again() {
    let fake = serve(|_, _| Canned::whole(message("", "签", "", &[], "max_tokens")));
    let mut r = rig("d-ant-room", &fake, false);
    r.claude(&fake, "甲/m");
    let s = r.new_session();
    assert_eq!(r.ask(s, "一"), "0 end EndTurn \"the reply hit the output limit before any text\"");
    assert_eq!((fake.bodies().len(), r.seen.iter().any(|l| l.contains(" retry "))), (1, false));
}

/// 断在签名、密文中间：这一行照样是合法的，说过的话下一次都带着。断在那里的一块不带（半段签名、密文对方不认），前面的照带。收全了签名才断的照带。
#[test]
fn a_reply_cut_inside_a_signature_leaves_the_line_readable() {
    let block = |n: usize, body: &str| format!(r#"{{"type":"content_block_start","index":{n},"content_block":{{{body}}}}}"#);
    let delta = |n: usize, body: &str| format!(r#"{{"type":"content_block_delta","index":{n},"delta":{{{body}}}}}"#);
    let think = |n: usize| [block(n, r#""type":"thinking","thinking":"想""#), delta(n, &format!(r#""type":"signature_delta","signature":"签{n}""#))];
    let said = |n: usize| block(n, r#""type":"text","text":"先说一句，结尾是中文""#);
    let long = "密+/=".repeat(30_000);
    let [a, b] = think(0);
    let whole = "思考(想 签0) 字(先说一句，结尾是中文)";
    let bare = "字(先说一句，结尾是中文)";
    for (k, (first, want)) in [
        (vec![a.clone(), b.clone(), said(1), think(2)[0].clone(), format!(r#"{{"type":"content_block_delta","index":2,"delta":{{"type":"signature_delta","signature":"{long}"#)], whole),
        (vec![a.clone(), b.clone(), said(1), format!(r#"{{"type":"content_block_start","index":2,"content_block":{{"type":"redacted_thinking","data":"{long}"#)], whole),
        (vec![said(0), format!(r#"{{"type":"content_block_start","index":1,"content_block":{{"type":"redacted_thinking","data":"密"#)], bare),
        (vec![a.clone(), b.clone(), said(1)], whole),
        // 只有半段密文的不发：两边的话并成一条。
        (vec![format!(r#"{{"type":"content_block_start","index":0,"content_block":{{"type":"redacted_thinking","data":"密"#)], ""),
        (vec![a, b.trim_end_matches('}').to_owned()], ""),
    ]
    .into_iter()
    .enumerate()
    {
        let fake = serve(move |_, n| Canned::pieces(&if n == 0 { sse(&first.iter().map(String::as_str).collect::<Vec<_>>()) } else { message("", "", "嗯", &[], "end_turn") }, 5000));
        let mut r = rig(&format!("d-ant-torn{k}"), &fake, false);
        r.claude(&fake, "甲/m");
        let s = r.new_session();
        assert_eq!(r.ask(s, "一"), "0 end EndTurn -", "第 {k} 种");
        assert!(r.log_lines(s).iter().all(|l| json::valid(l)), "第 {k} 种：{:?}", r.log_lines(s)[1].chars().rev().take(200).collect::<String>());
        let got = blocks(&fake.bodies()[1]);
        let cut = format!("user 字({})*", prompt::REPLY_CUT);
        assert_eq!(got, if want.is_empty() { vec!["user 字(一)*".to_owned()] } else { vec!["user 字(一)*".into(), format!("assistant {want}"), cut] }, "第 {k} 种 {}", r.log_lines(s)[1].chars().take(300).collect::<String>());
    }
}

/// 不给流、一次给回整份的只发一次；流里报的错照它分要不要再来，请求不对的不再来。
#[test]
fn a_whole_message_or_a_bad_request_is_not_asked_for_again() {
    let whole = r#"{"id":"msg","type":"message","role":"assistant","content": [ {"type":"text","text":"整份的回答，rate limit😀"}],"stop_reason":"end_turn","usage":{"input_tokens":9,"output_tokens":9}}"#;
    let whole = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{whole}", whole.len()).into_bytes();
    let bad = sse(&[r#"{"type":"error","error":{"type":"invalid_request_error","message":"参数不对😀"}}"#]);
    for (name, reply, why) in [("d-ant-whole", whole, "the provider sent the whole reply at once instead of a stream: "), ("d-ant-bad", bad, "参数不对😀")] {
        let fake = serve(move |_, _| Canned::whole(reply.clone()));
        let mut r = rig(name, &fake, false);
        r.claude(&fake, "甲/m");
        let s = r.new_session();
        assert!(r.ask(s, "一").contains(why), "{:?}", r.seen.last());
        assert_eq!(fake.bodies().len(), 1);
    }
}

/// 请求头里写着模型、窗口、最大输出的：照这一次的请求换；不知道的、写不进请求头的，那一条不发，别的照发。三种接口一样。
#[test]
fn a_header_can_tell_the_model_the_window_and_the_longest_reply() {
    let fake = serve(|req, n| match &req[..12] {
        b"POST /v1/res" => Canned::whole(answer(n, "", "", "好😀", &[])),
        b"POST /v1/mes" => Canned::whole(message("", "", "好😀", &[], "end_turn")),
        _ => Canned::whole(sse(&[r#"{"choices":[{"delta":{"content":"好😀"},"finish_reason":"stop"}]}"#, "[DONE]"])),
    });
    let mut r = rig("d-heads", &fake, false);
    opt::CONTEXT.set(0);
    // 模型，窗口，最大输出，请求里写不写它；收到的三条，`=` 是和请求里写的一样。
    for (model, window, most, sends, want) in [
        ("org/m", "0", "0", "false", ["org/m-S", "", ""]),
        ("org/m", "200000", "5000", "false", ["org/m-S", "w=200000 org/m", "5000"]),
        ("org/m", "20000", "384000", "true", ["org/m-S", "w=20000 org/m", "="]),
        ("模型😀", "200000", "5000", "true", ["", "", "="]),
    ] {
        for (driver, key) in [("openai-chat", "max_tokens"), ("openai-responses", "max_output_tokens"), ("anthropic", "max_tokens")] {
            // 它的请求里一定写着最大输出。
            if driver == "anthropic" && sends == "false" {
                continue;
            }
            let heads = r#"["X-M: {model}-{session}", "X-W: w={context_window} {model}", "X-O: {max_output}", "X-Z: 1"]"#;
            let mut text = format!("models.chat = \"p/{model}\"\n[providers.p]\nbase_url = \"{}\"\ndriver = \"{driver}\"\nsend_max_output = {sends}\nheaders = {heads}\n", fake.url());
            for (key, v) in [("window", window), ("max_output", most)].into_iter().filter(|x| x.1 != "0") {
                text += &format!("models.\"{model}\".{key} = {v}\n");
            }
            text += &format!("models.\"{model}\".temperature = 0.7\n");
            std::fs::write(r.dir.join("config.toml"), text).unwrap();
            r.core.conf = Conf { data: r.dir.join("data"), ..Conf::at(&r.dir) };
            assert!(r.core.conf.bad.is_empty(), "{:?}", r.core.conf.bad);
            let s = r.new_session();
            r.ask(s, "一");
            let raw = String::from_utf8(fake.requests.lock().unwrap().last().unwrap().clone()).unwrap();
            let (head, body) = raw.split_once("\r\n\r\n").unwrap();
            let of = |name: &str| head.lines().find_map(|l| l.strip_prefix(name)).unwrap_or("").replace(&r.core.sessions[s.0 as usize].id, "S");
            let sent = json::get(body, &[key]).map(|_| field(body, &[key])).unwrap_or_default();
            assert_eq!(!sent.is_empty(), sends == "true", "{body}");
            assert!(sent.is_empty() || sent.parse::<u32>().unwrap() < 20_000, "窗口剩下多少就写多少：{sent}");
            let want = want.map(|w| if w == "=" { &sent } else { w });
            assert_eq!([of("X-M: "), of("X-W: "), of("X-O: "), of("X-Z: ")], [want[0], want[1], want[2], "1"], "{model} {driver}");
            assert_eq!(json::get(body, &["temperature"]).map(|v| v.0), Some("0.7"), "{body}");
            assert!(!raw.contains(['\0', '\x01', '\x02', '\x03']), "{raw}");
            // 人在会话里设的窗口（`/context`），头里写的也是它。
            r.core.set_window(s, 9000);
            r.ask(s, "二");
            let raw = String::from_utf8(fake.requests.lock().unwrap().last().unwrap().clone()).unwrap();
            assert_eq!(raw.contains(&format!("\r\nX-W: w=9000 {model}\r\n")), model.is_ascii(), "{raw}");
        }
    }
}

/// 走 Responses 的，会话编号另外写在两个头里，和正文里的 `prompt_cache_key` 一样；人写了同名的只发他那一条，正文照旧。换模型、换接口以后跟着变。
#[test]
fn a_responses_request_tells_the_session_in_two_headers() {
    let fake = serve(|req, n| match &req[..12] {
        b"POST /v1/res" => Canned::whole(answer(n, "", "", "好😀", &[])),
        b"POST /v1/mes" => Canned::whole(message("", "", "好😀", &[], "end_turn")),
        _ => Canned::whole(sse(&[r#"{"choices":[{"delta":{"content":"好😀"},"finish_reason":"stop"}]}"#, "[DONE]"])),
    });
    let mut r = rig("d-two-heads", &fake, false);
    let mut text = String::from("models.chat = \"r/m\"\n");
    for (id, driver, headers) in [("r", "openai-responses", ""), ("c", "openai-chat", ""), ("a", "anthropic", ""), ("one", "openai-responses", "\"Session-ID: 1{session}\""), ("two", "openai-responses", "\"THREAD-ID:\", \"session-id: {model}\"")] {
        text += &format!("[providers.{id}]\nbase_url = \"{}\"\ndriver = \"{driver}\"\nheaders = [{headers}]\n", fake.url());
    }
    std::fs::write(r.dir.join("config.toml"), text).unwrap();
    r.core.conf = Conf { data: r.dir.join("data"), ..Conf::at(&r.dir) };
    let s = r.new_session();
    let id = r.core.id(s).to_owned();
    let both = ["session-id: S", "thread-id: S"];
    for (model, want) in [("r/m", &both[..]), ("c/m", &[]), ("a/m", &[]), ("one/m", &["Session-ID: 1S", "thread-id: S"]), ("two/m", &["THREAD-ID: ", "session-id: m"]), ("r/n", &both)] {
        assert_eq!(r.core.set_model(s, model), "");
        r.ask(s, "说");
        let raw = String::from_utf8(fake.requests.lock().unwrap().last().unwrap().clone()).unwrap();
        let (head, body) = raw.split_once("\r\n\r\n").unwrap();
        let ours = |l: &&str| l.split_once(':').is_some_and(|(k, _)| ["session-id", "thread-id"].contains(&k.to_ascii_lowercase().as_str()));
        let got: Vec<String> = head.lines().filter(ours).map(|l| l.replace(&id, "S")).collect();
        assert_eq!(got, want, "{model}");
        let key = json::get(body, &["prompt_cache_key"]).map(|_| field(body, &["prompt_cache_key"]));
        assert_eq!(key, (!["c/m", "a/m"].contains(&model)).then(|| id.clone()), "{model}");
    }
}
