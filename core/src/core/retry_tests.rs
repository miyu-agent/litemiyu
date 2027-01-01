//! 请求出错以后自动重试：什么错重试、等多久、日志和请求里留下什么、等的时候被打断、又说了话、到点了。
use super::*;

/// 这样的回应每次都给，直到回合结束。
pub fn always(bytes: Vec<u8>) -> Fake {
    serve(move |_, _| Canned::whole(bytes.clone()))
}

pub fn status(code: u16, head: &str, body: &str) -> Vec<u8> {
    format!("HTTP/1.1 {code} X\r\n{head}Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}

/// 没有收尾就断的 200 回应。
pub fn cut_off(events: &[&str]) -> Vec<u8> {
    let mut v = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
    events.iter().for_each(|e| v.extend_from_slice(format!("data: {e}\n\n").as_bytes()));
    v
}

/// 只有思考，带着用量。
pub const THINK: &str = r#"{"choices":[{"delta":{"reasoning_content":"想到一半，结尾是表情😀"}}],"usage":{"prompt_tokens":7,"completion_tokens":3}}"#;
const BUSY: &str = r#"{"error":{"message":"忙不过来😀","type":"x"}}"#;

pub fn retries(seen: &[String]) -> Vec<&str> {
    seen.iter().filter_map(|l| l.strip_prefix("0 retry ")).collect()
}

/// 说一句话，跑到回合结束。
pub fn turn(r: &mut Rig, s: SessionId, text: &str) {
    let n = r.turns_ended() + 1;
    r.core.prompt(s, text, &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == n);
}

#[test]
fn a_busy_server_is_tried_again_with_growing_waits_until_the_tries_run_out() {
    let fake = always(status(503, "", BUSY));
    let mut r = rig("s-retry-busy", &fake, false);
    r.core.second_ms = SECOND_MS;
    let s = r.new_session();
    let t0 = fmt::mono_ms();
    turn(&mut r, s, "在吗，结尾是中文");
    assert!(fmt::mono_ms() - t0 >= 663 * SECOND_MS, "1+2+4+8+16+32 秒，再十个 60 秒");
    let mut want: Vec<String> = [1, 2, 4, 8, 16, 32, 60, 60, 60, 60, 60, 60, 60, 60, 60, 60].iter().enumerate().map(|(i, w)| format!("0 retry {}/16 {} \"HTTP 503: 忙不过来😀\"", i + 1, w * SECOND_MS)).collect();
    want.push("0 end EndTurn \"HTTP 503: 忙不过来😀\"".into());
    assert_eq!(r.seen, want);
    // 日志里只有最后那一次的错；十七次请求逐字节一样。
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "end"]);
    assert_eq!((field(&lines[1], &["reason"]), field(&lines[1], &["error"])), ("error".into(), "HTTP 503: 忙不过来😀".into()));
    let bodies = fake.bodies();
    assert_eq!(bodies.len(), 17);
    assert!(bodies.iter().all(|b| *b == bodies[0]));
    // 下一回合从头数起。
    r.seen.clear();
    turn(&mut r, s, "再来");
    assert!(r.seen[0].starts_with("0 retry 1/16 "), "{}", r.seen[0]);
}

/// 几个会话一起被限流：各自按自己是第几个少等一点，不在同一刻再发。头一个不变，隔八个又一样，不到一毫秒的舍去；对面写明了等多久的谁都不加。
#[test]
fn sessions_do_not_try_again_at_the_same_moment() {
    for (head, want) in [("", [[16, 32, 32], [12, 26, 26], [8, 18, 18], [16, 32, 32]]), ("Retry-After: 3\r\n", [[48; 3]; 4])] {
        let fake = always(status(429, head, BUSY));
        let mut r = rig("s-retry-apart", &fake, false);
        r.core.second_ms = 16;
        opt::RETRIES.set(3);
        opt::RETRY_WAIT_MAX_S.set(2);
        let all: Vec<SessionId> = (0..9).map(|_| r.new_session()).collect();
        for (k, want) in [0, 3, 7, 8].into_iter().zip(want) {
            r.seen.clear();
            turn(&mut r, all[k], "在吗，结尾是表情😀");
            let got: Vec<u64> = r.seen.iter().filter(|l| l.contains(" retry ")).map(|l| l.split(' ').nth(3).unwrap().parse().unwrap()).collect();
            assert_eq!(got, want, "{k} {head}");
        }
    }
}

#[test]
fn what_is_tried_again_and_how_often() {
    let raw = |s: &str| s.as_bytes().to_vec();
    let mut cases: Vec<(Vec<u8>, usize, &str)> = Vec::new();
    for code in [408, 409, 429, 500, 502, 503, 529, 599] {
        cases.push((status(code, "", ""), 16, ""));
    }
    for code in [301, 400, 401, 402, 403, 404, 413, 422, 600] {
        cases.push((status(code, "", ""), 0, ""));
    }
    let over = "the reply ended before it was finished";
    let broken = "the provider's response has a bad chunk size";
    cases.extend([
        // 断了：回应还没来、来了一半、流没说完。
        (raw("HTTP/1.1 200 OK\r\nContent-Le"), 16, "connection closed before the response"),
        (raw("HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\ndata: "), 16, "connection closed in the middle of the response"),
        (cut_off(&[]), 16, over),
        // 流里报的错：带着数字的 `code` 照状态码分，没有的、不是状态码的当成断了。
        (cut_off(&[r#"{"error":{"message":"断了😀"}}"#]), 16, "断了😀"),
        (cut_off(&[r#"{"error":{"message":"断了😀","code":503}}"#]), 16, "断了😀"),
        (cut_off(&[r#"{"error":{"code":401,"message":"密钥不对"}}"#]), 0, "密钥不对"),
        (cut_off(&[r#"{"error":{"message":"断了😀","code":1302}}"#]), 16, "断了😀"),
        (cut_off(&[r#"{"error":{"message":"密钥不对😀","code":"401"}}"#]), 0, "密钥不对😀"),
        // 格式不对、是空的。
        (raw("220 mail.example.com ESMTP\r\n\r\n"), 5, "the provider's response is not HTTP"),
        (raw("HTTP/1.1 200 OK\r\nContent-Length: 多少\r\n\r\n"), 5, "the provider's response has a bad Content-Length"),
        (raw("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n"), 5, broken),
        (raw("HTTP/1.1 401 X\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n"), 0, broken),
        (sse(&[r#"{"choices":[{"delta":{"content":""},"finish_reason":"stop"}]}"#, "[DONE]"]), 5, "the reply was empty"),
        (sse(&["[DONE]"]), 5, "the reply was empty"),
    ]);
    for (bytes, most, why) in cases {
        let what = String::from_utf8_lossy(&bytes).into_owned();
        let fake = always(bytes);
        let mut r = rig("s-retry-kinds", &fake, false);
        r.core.second_ms = 0;
        let s = r.new_session();
        turn(&mut r, s, "说");
        assert_eq!((retries(&r.seen).len(), fake.bodies().len()), (most, most + 1), "{what}");
        assert!(retries(&r.seen).iter().all(|l| l.contains(&format!("/{most} "))), "{what}");
        assert!(r.seen.last().unwrap().contains(why), "{what}：{:?}", r.seen.last());
        // 是空的，重发以前说一声。
        let log: &[&str] = if why == "the reply was empty" { &["user", "user", "end"] } else { &["user", "end"] };
        assert_eq!(kinds(&r.log_lines(s)), log, "{what}");
    }
    // 连不上、找不到这个名字；网址写错的不重试。
    for (url, most, why) in [
        ("http://127.0.0.1:1/v1".to_owned(), 16, "cannot connect to the provider: Connection refused"),
        (format!("http://{}.invalid/v1", "a".repeat(64)), 16, "cannot resolve "),
        if cfg!(feature = "tls") { ("https://127.0.0.1:1/v1".to_owned(), 16, "cannot connect to the provider: Connection refused") } else { ("https://127.0.0.1/v1".to_owned(), 0, "this build has no https support; the url must start with http://") },
        ("127.0.0.1".to_owned(), 0, "the url must start with http:// or https://"),
    ] {
        let mut r = rig("s-retry-connect", &Fake { port: 1, ..Default::default() }, false);
        r.core.second_ms = 0;
        r.core.conf.route_mut().url = url;
        let s = r.new_session();
        turn(&mut r, s, "说");
        assert_eq!(retries(&r.seen).len(), most, "{why}");
        assert!(r.seen.last().unwrap().contains(why), "{:?}", r.seen.last());
    }
}

#[test]
fn a_reply_that_comes_through_starts_the_count_over() {
    let args = shell_args("echo 好", "");
    let fake = serve(move |_, n| {
        Canned::whole(match n {
            2 => call_reply(&[("c1", "shell", &args)]),
            4 => text_reply("说完了😀"),
            _ => status(500, "", ""),
        })
    });
    let mut r = rig("s-retry-reset", &fake, false);
    r.core.second_ms = 1;
    let s = r.new_session();
    turn(&mut r, s, "跑一条");
    assert_eq!(retries(&r.seen), ["1/16 1 \"HTTP 500\"", "2/16 2 \"HTTP 500\"", "1/16 1 \"HTTP 500\""]);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "tool", "assistant", "end"]);
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    assert!(r.core.retrying(s).is_none());
}

#[test]
fn a_reply_cut_half_way_is_kept_and_continued() {
    let call = r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"shell","arguments":"{\"command\":\"touch ran\"}"}}]}}]}"#;
    // 有字的、想过才有字的、有字还有一个调用的。
    for (events, half) in [(&[HALF_TEXT][..], r#""content":"说到一半😀""#), (&[THINK, HALF_TEXT], r#""reasoning_content":"想到一半，结尾是表情😀","content":"说到一半😀""#), (&[HALF_TEXT, call], r#""content":"说到一半😀""#)] {
        let broken = cut_off(events);
        // 断一次，再连着两次根本没回答，然后好了。
        let fake = serve(move |_, n| Canned::whole(match n {
            0 => broken.clone(),
            1 | 2 => status(503, "", ""),
            _ => text_reply("接着说完了😀"),
        }));
        let mut r = rig("s-retry-half", &fake, false);
        r.core.second_ms = 1;
        let s = r.new_session();
        turn(&mut r, s, "讲个故事");
        assert_eq!(retries(&r.seen), ["1/16 1 \"the reply ended before it was finished\"", "2/16 2 \"HTTP 503\"", "3/16 4 \"HTTP 503\""]);
        // 那一句只写一次，不报给头；没收全的调用没有跑。
        let lines = r.log_lines(s);
        assert_eq!(kinds(&lines), ["user", "assistant", "user", "assistant", "end"]);
        assert_eq!((field(&lines[2], &["text"]), field(&lines[2], &["cut"])), (prompt::REPLY_CUT.into(), "true".into()));
        assert!(!r.seen.iter().any(|l| l.contains("0 user")) && !r.dir.join("work/ran").exists());
        assert_eq!(r.core.log(s).entries()[2].flags & (log::CUT | log::WOKE), log::CUT);
        let bodies = fake.bodies();
        assert_eq!(field(&bodies[1], &["messages", "2", "content"]), prompt::REPLY_CUT);
        assert!(bodies[1].contains(half) && !bodies[1].contains("tool_calls\":[{\"id"), "{}", bodies[1]);
        assert!(bodies[2] == bodies[1] && bodies[3] == bodies[1]);
        // 断掉那次报过的用量报一次。
        assert_eq!(r.seen.iter().filter(|l| l.contains(" meta 供应商/模型 7 3 0")).count(), (events[0] == THINK) as usize);
        // 重开一样：不用补结束的记录。
        let id = r.core.id(s).to_owned();
        let conf = Conf { data: r.dir.join("data"), ..Conf::default() };
        r.core = Core::with(conf);
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        assert_eq!(r.log_lines(s), lines);
    }
}

/// 断在只有思考的（连着一个没收全的调用、几个空白的也是）：不叫它接着说，重试的请求和头一次一字不差；半截思考在日志里、界面上都有。
/// 以后的请求、重开会话以后的请求，前面的消息和当时发过的一字不差。
#[test]
fn a_thought_cut_off_before_any_words_is_asked_again_word_for_word() {
    let call = r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"shell","arguments":"{\"command\":\"touch ran"}}]}}]}"#;
    let blank = r#"{"choices":[{"delta":{"content":"\n "}}]}"#;
    let args = shell_args("echo 好😀", "");
    let messages = |body: &str| body[..body.find("],\"tools\":").unwrap()].to_owned();
    for events in [&[THINK][..], &[THINK, call], &[THINK, blank]] {
        let (broken, args) = (cut_off(events), args.clone());
        // 断一次，没有回答一次，再断一次，然后要跑一条命令；命令的结果发出去又断一次，然后说完。
        let fake = serve(move |_, n| Canned::whole(match n {
            0 | 2 | 4 => broken.clone(),
            1 => status(503, "", ""),
            3 => call_reply(&[("c1", "shell", &args)]),
            _ => text_reply("说完了，结尾是表情😀"),
        }));
        let mut r = rig("s-retry-thought", &fake, false);
        r.core.second_ms = 1;
        let s = r.new_session();
        turn(&mut r, s, "算一道题");
        assert_eq!(retries(&r.seen).len(), 4);
        let lines = r.log_lines(s);
        assert_eq!(kinds(&lines), ["user", "assistant", "assistant", "assistant", "tool", "assistant", "assistant", "end"]);
        assert!([1, 2, 5].iter().all(|&i| field(&lines[i], &["reasoning"]) == "想到一半，结尾是表情😀"));
        assert!(!r.dir.join("work/ran").exists() && r.seen.iter().any(|l| l.contains(" thought \"想到一半")));
        let bodies = fake.bodies();
        assert!(bodies[..4].iter().all(|b| *b == bodies[0]) && bodies[4] == bodies[5] && bodies.len() == 6, "{bodies:#?}");
        assert!(bodies[4].starts_with(&messages(&bodies[0])) && !bodies[4].contains("想到一半") && !bodies[4].contains("reply-cut"));
        // 接着说一句；重开以后照同一份日志再说一句。
        turn(&mut r, s, "再来，结尾是中文");
        let id = r.core.id(s).to_owned();
        let conf = Conf { route: Route::to(fake.url(), "供应商/模型", "high", "").into(), data: r.dir.join("data"), ..Conf::default() };
        r.core = Core::with(conf);
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        turn(&mut r, s, "重开以后");
        let bodies = fake.bodies();
        assert_eq!(bodies.len(), 8);
        for w in bodies[4..].windows(2) {
            assert!(w[1].starts_with(&messages(&w[0])), "{}\n{}", w[0], w[1]);
        }
        assert!(!bodies[7].contains("想到一半") && bodies[7].contains("重开以后"));
    }
}

/// 掐断旧的回答、重发当场就没成（断网了），旧连接在同一批里还有一件事没轮到：它不是这次请求的，等着的重试照旧。
#[test]
fn a_leftover_event_of_the_dropped_reply_does_not_undo_the_wait() {
    let fake = serve(|_, n| Canned { parts: vec![if n == 0 { cut_off(&[HALF_TEXT]) } else { text_reply("后来好了😀") }], gap_ms: 0, hold: n == 0 });
    let mut r = rig("s-retry-leftover", &fake, false);
    r.core.second_ms = 1;
    let s = r.new_session();
    r.core.prompt(s, "讲个故事", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" text ")));
    r.core.prompt(s, "换一个，结尾是中文", &mut r.lp);
    // 去不了的地址：连接当场出错。
    let good = core::mem::replace(&mut r.core.conf.route_mut().url, "http://255.255.255.255:9/v1".into());
    round(&mut r, s, &[K_KICK, K_NET]);
    assert_eq!(retries(&r.seen), [format!("1/16 1 \"cannot connect to the provider: {}\"", crate::base::fsx::unreachable())]);
    assert!(r.core.busy(s) && r.core.retrying(s).is_some());
    r.core.conf.route_mut().url = good;
    r.pump(ended);
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "user", "assistant", "end"]);
}

#[test]
fn one_failure_counts_once_even_when_the_error_and_the_hang_up_come_together() {
    let said = cut_off(&[HALF_TEXT, r#"{"error":{"message":"上游断了😀"}}"#]);
    let fake = serve(move |_, n| if n == 0 { Canned::whole(said.clone()) } else { Canned::whole(text_reply("好")) });
    let mut r = rig("s-retry-once", &fake, false);
    r.core.second_ms = 1;
    let s = r.new_session();
    turn(&mut r, s, "说");
    assert_eq!(retries(&r.seen), ["1/16 1 \"上游断了😀\""]);
    r.idle_for(50);
    assert_eq!(fake.bodies().len(), 2);
}

#[test]
fn a_try_that_goes_early_leaves_no_timer_behind_for_the_next_wait() {
    // 同一批事件里先出错、定下了等多久，排在后面的那一下又把它叫醒了：这一次提前发，原来定的那个到点不能再算一次。
    let (came, mut last) = (std::sync::Arc::new(std::sync::Mutex::new(Vec::new())), 0);
    let at = came.clone();
    let fake = serve(move |_, n| {
        at.lock().unwrap().push(fmt::mono_ms());
        Canned::whole(if n < 2 { status(503, "", "") } else { text_reply("好") })
    });
    let mut r = rig("s-retry-stale", &fake, false);
    r.core.second_ms = 300;
    let s = r.new_session();
    r.core.prompt(s, "说", &mut r.lp);
    r.pump(|seen| retries(seen).len() == 1);
    round(&mut r, s, &[K_KICK]);
    r.pump(|seen| retries(seen).len() == 2);
    r.pump(ended);
    let gaps: Vec<u64> = came.lock().unwrap().iter().map(|&t| t - core::mem::replace(&mut last, t)).collect();
    assert!(gaps[2] >= 599, "第二次要等满两秒（600 毫秒）：{gaps:?}");
    assert_eq!(fake.bodies().len(), 3);
}

/// 跑到等着重试（一秒算十秒那么久，测试里等不到）。
fn waiting(r: &mut Rig, s: SessionId, text: &str) {
    r.core.second_ms = 10_000;
    r.core.prompt(s, text, &mut r.lp);
    r.pump(|seen| seen.last().is_some_and(|l| l.contains(" retry ")));
    assert!(r.core.busy(s));
}

#[test]
fn an_interrupt_during_the_wait_stops_at_once_and_leaves_what_a_plain_interrupt_leaves() {
    for half in [false, true] {
        let first = if half { cut_off(&[HALF_TEXT]) } else { status(503, "", "") };
        let fake = serve(move |_, n| Canned::whole(if n == 0 { first.clone() } else { text_reply("好") }));
        let mut r = rig("s-retry-cancel", &fake, false);
        let s = r.new_session();
        waiting(&mut r, s, "说，结尾是中文");
        r.stops_at_once(s);
        assert_eq!(kinds(&r.log_lines(s)), if half { &["user", "assistant", "end"][..] } else { &["user", "end"] });
        assert!(r.core.retrying(s).is_none());
        // 什么都还没回答的，那一句可以撤回来。
        assert_eq!(r.core.withdraw(s, &mut r.lp).map(|w| w.flat()), (!half).then(|| "说，结尾是中文".to_owned()));
        // 重试的那个定时器没有留下：再说一句只有一次请求。
        r.core.second_ms = 1;
        turn(&mut r, s, "再说");
        assert_eq!(fake.bodies().len(), 2);
        assert!(!fake.bodies()[1].contains("<reply-cut>"));
    }
}

#[test]
fn words_during_the_wait_go_out_at_once_without_the_note_to_continue() {
    for half in [false, true] {
        let first = if half { cut_off(&[HALF_TEXT]) } else { status(503, "", "") };
        let fake = serve(move |_, n| Canned::whole(match n {
            0 => first.clone(),
            1 => status(503, "", ""),
            _ => text_reply("好"),
        }));
        let mut r = rig("s-retry-words", &fake, false);
        let s = r.new_session();
        waiting(&mut r, s, "说");
        assert_eq!(r.waiting(s), "", "不是在等命令");
        let t0 = fmt::mono_ms();
        r.core.prompt(s, "换个说法，结尾是表情😀", &mut r.lp);
        r.pump(|seen| retries(seen).len() == 2);
        assert!(fmt::mono_ms() - t0 < 8000, "这一次本来要等十秒");
        // 接着数，不从头来。
        assert!(retries(&r.seen)[1].starts_with("2/16 20000 "));
        assert_eq!(labels(&r.seen).iter().filter(|l| l.contains(" user ")).collect::<Vec<_>>(), [&"0 user \"换个说法，结尾是表情😀\""]);
        let kinds = kinds(&r.log_lines(s));
        assert_eq!(kinds, if half { &["user", "assistant", "user"][..] } else { &["user", "user"] });
        let body = &fake.bodies()[1];
        assert!(body.contains("换个说法，结尾是表情😀") && !body.contains("<reply-cut>"));
    }
}

#[test]
fn words_and_an_interrupt_that_come_together_with_the_error_are_not_put_off_by_the_wait() {
    // 同一批事件里人的话（打断）先排着、错后到：定下要等多久的时候，不把马上要办的那一下推迟。
    for cancel in [false, true] {
        let half = cut_off(&[HALF_TEXT]);
        let (go, held) = gate();
        let fake = serve_held(held, move |_, n| if n == 0 { Canned { parts: vec![half.clone(), b"\n".to_vec()], gap_ms: 0, hold: false } } else { Canned::whole(text_reply("好")) });
        let mut r = rig("s-retry-together", &fake, false);
        r.core.second_ms = 10_000;
        let s = r.new_session();
        r.core.prompt(s, "说", &mut r.lp);
        r.pump(|seen| seen.iter().any(|l| l.contains(" text ")));
        if cancel {
            r.core.cancel(s, &mut r.lp);
        } else {
            r.core.prompt(s, "换个说法，结尾是表情😀", &mut r.lp);
        }
        drop(go);
        drive_net(&mut r, s);
        assert_eq!(retries(&r.seen).len(), 1);
        let t0 = fmt::mono_ms();
        r.pump(ended);
        assert!(fmt::mono_ms() - t0 < 8000, "这一次本来要等十秒");
        assert_eq!(r.seen.last().unwrap(), if cancel { "0 end Cancelled -" } else { "0 end EndTurn -" });
        assert_eq!(fake.bodies().len(), 2 - cancel as usize);
    }
}

#[test]
fn a_due_wakeup_waits_for_the_next_try() {
    let broken = cut_off(&[HALF_TEXT]);
    let fake = serve(move |_, n| Canned::whole(if n == 0 { broken.clone() } else { text_reply("好") }));
    let mut r = rig("s-retry-wake", &fake, false);
    r.core.second_ms = 400;
    let s = r.new_session();
    let t0 = fmt::mono_ms();
    r.core.prompt(s, "说", &mut r.lp);
    r.pump(|seen| retries(seen).len() == 1);
    r.core.sessions[0].wake = Some(Wake { id: 1, given: 0, at: 0, prompt: "到点".into(), pace: Pace::Once, why: String::new() });
    round(&mut r, s, &[K_WAKE]);
    r.pump(ended);
    assert!(fmt::mono_ms() - t0 >= 400);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "user", "user", "assistant", "end"]);
    assert_eq!((field(&lines[2], &["text"]), field(&lines[3], &["text"])), (prompt::REPLY_CUT.into(), task("t1", "到点")));
    assert_eq!(fake.bodies().len(), 2);
}

/// 等着重试的时候后台命令结束了、别的会话来信了、子代理做完了：不提前发，跟着下一次走。
#[test]
fn a_report_waits_for_the_next_try() {
    let broken = cut_off(&[HALF_TEXT]);
    let fake = serve(move |_, n| Canned::whole(if n == 0 { broken.clone() } else { text_reply("好") }));
    let mut r = rig("s-retry-report", &fake, false);
    let s = r.new_session();
    waiting(&mut r, s, "说");
    super::jobs::spawn(&mut r, s, "echo 结尾是表情😀");
    r.spin(|core, _| core.jobs.is_empty());
    r.letter(s, "来信😀");
    r.worked(s, "报告，结尾是中文");
    r.idle_for(50);
    assert_eq!(fake.bodies().len(), 1);
    round(&mut r, s, &[K_KICK]);
    r.pump(ended);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "user", "user", "user", "user", "assistant", "end"]);
    assert!(field(&lines[2], &["text"]) == prompt::REPLY_CUT && field(&lines[3], &["text"]).contains("\n结尾是表情😀\n</command-ended>"), "{lines:#?}");
    assert_eq!(field(&lines[4], &["text"]), super::mail::wrapped("bbccddee", "来信😀"));
    assert!(field(&lines[5], &["text"]).contains("\n报告，结尾是中文\n</subagent-report>"), "{lines:#?}");
    assert_eq!(fake.bodies().len(), 2);
}

#[test]
fn the_wait_the_server_asks_for_is_kept_unless_it_is_too_long() {
    for (head, wait) in [
        ("Retry-After: 7\r\n", Ok(70)),
        ("retry-after:120 \r\n", Ok(1200)),
        ("Retry-After: 1.5\r\n", Ok(20)),
        ("retry-after-ms: 1500\r\nRetry-After: 9\r\n", Ok(15)),
        ("Retry-After: 9\r\nRetry-After-Ms: 1500\r\n", Ok(15)),
        // 要等很久的不重试，说清楚要等多久。
        ("Retry-After: 121\r\n", Err("3 min")),
        ("Retry-After: 300\r\n", Err("5 min")),
        ("Retry-After: 59321\r\n", Err("17 h")),
        ("Retry-After: 99999999999999999999999\r\n", Err("1193047 h")),
        ("Retry-After: Wed, 21 Oct 2026 07:28:00 GMT\r\n", Ok(10)),
        ("Retry-After: 0\r\n", Ok(10)),
    ] {
        let first = status(429, head, r#"{"message":"慢一点"}"#);
        let fake = serve(move |_, n| Canned::whole(if n == 0 { first.clone() } else { text_reply("好") }));
        let mut r = rig("s-retry-after", &fake, false);
        r.core.second_ms = 10;
        let s = r.new_session();
        turn(&mut r, s, "说");
        let want: Vec<String> = wait.iter().map(|w| format!("1/16 {w} \"HTTP 429: 慢一点\"")).collect();
        assert_eq!(retries(&r.seen), want, "{head}");
        let end = wait.map_or_else(|w| format!("0 end EndTurn \"HTTP 429: 慢一点 (asked to wait {w})\""), |_| "0 end EndTurn -".into());
        assert_eq!(*r.seen.last().unwrap(), end, "{head}");
    }
}

/// 再来也没用的只发一次；对话太长的说清楚；原话里说了要等多久的照它等。
#[test]
fn what_the_server_says_decides_whether_to_try_again() {
    let long = |why: &str| format!("the conversation no longer fits in the model's context window: {why}");
    let error = |body: &str| cut_off(&[&format!(r#"{{"error":{body}}}"#)]);
    for (first, wait, why) in [
        (status(429, "", r#"{"error":{"message":"You exceeded your current quota","code":"insufficient_quota"}}"#), None, "HTTP 429: You exceeded your current quota".to_owned()),
        (status(429, "", r#"{"error":{"message":"没有钱了","type":"insufficient_quota"}}"#), None, "HTTP 429: 没有钱了".into()),
        (status(429, "", r#"{"error":{"message":"上游错","metadata":{"raw":"{\"message\":\"没有钱了\",\"code\":\"insufficient_quota\"}"}}}"#), None, "HTTP 429: 上游错: 没有钱了".into()),
        (status(429, "", r#"{"error":{"message":"Rate limit reached"}}"#), Some(10), "HTTP 429: Rate limit reached".into()),
        (status(429, "", r#"{"error":{"message":"Rate limit reached. Please try again in 1.5s."}}"#), Some(20), "HTTP 429: Rate limit reached. Please try again in 1.5s.".into()),
        (status(429, "", "slow down, try again in 2s"), Some(20), "HTTP 429: slow down, try again in 2s".into()),
        (status(429, "Retry-After: 3\r\n", "try again in 9s"), Some(30), "HTTP 429: try again in 9s".into()),
        // 对方说不要再来的，写着要等多久也不来；说可以再来的见下面。
        (status(429, "Retry-After: 3\r\nX-Should-Retry: false\r\n", "慢一点😀"), None, "HTTP 429: 慢一点😀".into()),
        (status(503, "x-should-retry:False \r\n", ""), None, "HTTP 503".into()),
        (status(503, "x-should-retry: true\r\n", ""), Some(10), "HTTP 503".into()),
        // 说可以再来的，平常不重试的 4xx 也再来；密钥不对、额度用完的不来。
        (status(422, "", "上游忙😀"), None, "HTTP 422: 上游忙😀".into()),
        (status(422, "x-should-retry: true\r\n", "上游忙😀"), Some(10), "HTTP 422: 上游忙😀".into()),
        (status(401, "x-should-retry: true\r\n", "密钥不对"), None, "HTTP 401: 密钥不对".into()),
        (status(400, "x-should-retry: true\r\n", "insufficient balance 😀"), None, "HTTP 400: insufficient balance 😀".into()),
        // 不再来的，要等很久也告诉人多久（中转站的额度用完了就是这样回的）；不久的不说。
        (status(429, "Retry-After: 30\r\nx-should-retry: false\r\n", "到此为止😀"), None, "HTTP 429: 到此为止😀".into()),
        (status(429, "Retry-After: 65652\r\nx-should-retry: false\r\n", "额度用完了😀"), None, "HTTP 429: 额度用完了😀 (asked to wait 19 h)".into()),
        (status(429, "", r#"{"type":"error","error":{"type":"rate_limit_error","message":"到顶了😀","details":{"error_code":"enforced_spend_limit_reached"}}}"#), None, "HTTP 429: 到顶了😀".into()),
        (status(308, "Location: https://a.test/v1/chat/completions\r\n", ""), None, "HTTP 308: redirected to https://a.test/v1/chat/completions".into()),
        (status(302, "Location: /rate-limit\r\n", ""), None, "HTTP 302: redirected to /rate-limit".into()),
        (status(307, "Location: https://用户:口令@a/v1\r\n", "去 https://用户:口令@a/v1"), None, "HTTP 307".into()),
        (status(400, "", r#"{"error":{"message":"maximum context length is 8192 tokens"}}"#), None, long("HTTP 400: maximum context length is 8192 tokens")),
        (status(413, "", ""), None, long("HTTP 413")),
        // 流里报的一样分；原话没说清、`code` 说清了的也认。
        (error(r#"{"message":"太多了😀","code":"context_length_exceeded"}"#), None, long("太多了😀")),
        (error(r#"{"message":"Insufficient Balance"}"#), None, "Insufficient Balance".into()),
        (error(r#"{"message":"慢","code":"429"}"#), Some(10), "慢".into()),
        (error(r#"{"message":"Slow down, try again in 500ms"}"#), Some(5), "Slow down, try again in 500ms".into()),
    ] {
        let fake = serve(move |_, n| Canned::whole(if n == 0 { first.clone() } else { text_reply("好") }));
        let mut r = rig("s-retry-says", &fake, false);
        r.core.second_ms = 10;
        let s = r.new_session();
        turn(&mut r, s, "说");
        assert_eq!(retries(&r.seen), wait.iter().map(|w| format!("1/16 {w} {why:?}")).collect::<Vec<_>>(), "{why}");
        assert_eq!(*r.seen.last().unwrap(), if wait.is_some() { "0 end EndTurn -".into() } else { format!("0 end EndTurn {why:?}") });
        assert_eq!(fake.bodies().len(), 1 + wait.is_some() as usize, "{why}");
    }
}

/// 不是一条流的正文，从哪里断成两次收到都一样（后一截正好以 `:` 开头的不是注释）。
#[test]
fn a_reply_that_is_not_a_stream_may_arrive_in_pieces() {
    let body = r#"{"error":{"message":"Insufficient Balance"}}"#;
    for (at, _) in body.match_indices(':') {
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", body.len(), &body[..at]);
        let fake = serve(move |_, _| Canned { parts: vec![head.clone().into_bytes(), body[at..].into()], gap_ms: 30, hold: false });
        let mut r = rig("s-retry-pieces", &fake, false);
        let s = r.new_session();
        turn(&mut r, s, "说");
        assert_eq!(*r.seen.last().unwrap(), "0 end EndTurn \"the reply was not a stream: Insufficient Balance\"", "{at}");
    }
}

/// 对方把密钥抄回来的，屏幕上、日志里都没有它，截断处剩下的前半个也没有；随手写的短密钥不藏。
#[test]
fn the_key_is_never_shown_in_an_error() {
    let key = "sk-Abc123中文0123456789";
    let page = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes();
    let pad = "长".repeat(677);
    for (first, key, why) in [
        (status(401, "", &format!(r#"{{"error":{{"message":"bad key {key}😀, {key}"}}}}"#)), key, "HTTP 401: bad key ***😀, ***".to_owned()),
        (status(401, "", &format!("{pad}{key}")), key, format!("HTTP 401: {pad}***")),
        (cut_off(&[&format!(r#"{{"error":{{"message":"{}"}}}}"#, key.to_uppercase())]), key, "***".into()),
        (page(&format!(r#"{{"headers":{{"Authorization":"Bearer {key}"}}}}"#)), key, r#"the reply was not a stream: {"headers":{"Authorization":"Bearer ***"}}"#.into()),
        // 转义过几个字的、只抄了后半的。
        (page(r#"{"auth":"Bearer sk-Abc123\/De456789\u002bF0123456"}"#), "sk-Abc123/De456789+F0123456", r#"the reply was not a stream: {"auth":"Bearer ***\***\u002b***"}"#.into()),
        (status(401, "", "key ending with 中文0123456789"), key, "HTTP 401: key ending with ***".into()),
        // 对不上的那个字和密钥里的头一个字节一样：不切在字的中间。
        (status(401, "", "bad sk-Abc123中旬"), key, "HTTP 401: bad ***旬".into()),
        // 我们自己写的话里碰巧有密钥里的词，不动。
        (status(400, "", "context window: conversation 太长"), "conversation-finished-provider", format!("{TOO_LONG}HTTP 400: context window: *** 太长")),
        (cut_off(&[r#"{"choices":[{"delta":{"content":"半句😀"}}]}"#]), "conversation-finished-provider", "the reply ended before it was finished".into()),
        (cut_off(&[r#"{"choices":[{"delta":{"content":"半句😀"},"finish_reason":"content_filter"}]}"#]), "conversation-finished-provider", "the reply was stopped by the provider's content policy".into()),
        (status(401, "", "ollama 没有启动"), "ollama", "HTTP 401: ollama 没有启动".into()),
        (status(401, "", "没有密钥"), "", "HTTP 401: 没有密钥".into()),
    ] {
        let fake = always(first);
        let mut r = rig("s-retry-key", &fake, false);
        r.core.second_ms = 1;
        r.core.conf.route = Route::to(fake.url(), "供应商/模型", "high", key).into();
        let s = r.new_session();
        turn(&mut r, s, "说");
        assert_eq!(*r.seen.last().unwrap(), format!("0 end EndTurn {why:?}"));
        assert!(key.len() < 8 || !(r.seen.concat() + &r.log_lines(s).concat()).contains("sk-Abc12"), "{why}");
    }
}

/// 状态是 200，回来的不是一条流；是一条流，出的错写在别处：都说得出对方的原话，再照原话分。
#[test]
fn a_reply_that_is_not_what_was_asked_for_is_told_in_its_own_words() {
    let page = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes();
    let not = |why: &str| format!("the reply was not a stream: {why}");
    let at_once = |why: &str| format!("the provider sent the whole reply at once instead of a stream: {why}");
    let whole = r#"{"id":"x","choices":[{"message":{"content":"整份的回答😀"},"finish_reason":"stop"}]}"#;
    let over = "the reply ended before it was finished";
    let said = |last: &str| cut_off(&[HALF_TEXT, last]);
    // 前面几段再长，留着的也是最近那一段。
    let long = format!(r#"{{"id":"{}","choices":[{{"delta":{{"role":"assistant"}}}}]}}"#, "长".repeat(900));
    let mut event = said(r#"{"message":"上游拒绝了","type":"x"}"#);
    let at = event.windows(5).rposition(|w| w == b"data:").unwrap();
    event.splice(at..at, *b"event: error\n");
    for (first, tries, why) in [
        // 整份的回答再来一次还是整份的，每次都收钱；模型写的字不拿来分是哪一种错。
        (page(whole), 0, at_once(whole)),
        (page(r#"{"choices":[{"message":{"content":"说的是 context window 和 rate limit"}}]}"#), 0, at_once(r#"{"choices":[{"message":{"content":"说的是 context window 和 rate limit"}}]}"#)),
        (page("{\n  \"error\": {\n    \"message\": \"模型不存在\"\n  }\n}\n"), 1, not("模型不存在")),
        (page(r#"{"error":{"message":"Insufficient Balance"}}"#), 0, not("Insufficient Balance")),
        (page(r#"{"error":{"message":"maximum context length: 太长了😀"}}"#), 0, format!("{TOO_LONG}maximum context length: 太长了😀")),
        (page("<html><title>请先登录😀</title></html>"), 1, not("请先登录😀")),
        (page("<html></html>"), 1, "the reply was not a stream".into()),
        (page(""), 1, over.into()),
        (page(&format!("{whole}\n")), 0, at_once(whole)),
        (page(r#"{"choices": [ {"message": {"content": "整份的回答"}}]}"#), 0, at_once(r#"{"choices": [ {"message": {"content": "整份的回答"}}]}"#)),
        (page(r#"{"choices":[],"error":{"message":"忙不过来"}}"#), 1, not("忙不过来")),
        (page("<?xml version=\"1.0\"?><Error><Message>桶不存在</Message></Error>"), 1, not("<?xml version=\"1.0\"?><Error><Message>桶不存在</Message></Error>")),
        // 只有注释、`data:` 写了一半的，是一条流断了。
        (page(": keep-alive\n\n: keep-alive\n\n"), 1, over.into()),
        (page("data: "), 1, over.into()),
        // 出的错写在别处。
        (event, 1, "上游拒绝了".into()),
        (cut_off(&[&long, r#"{"message":"上游关了"}"#]), 1, "上游关了".into()),
        (said(r#"{"choices":[{"delta":{},"error":{"message":"余额查不到","code":502},"finish_reason":"error"}]}"#), 1, "余额查不到".into()),
        (sse(&[r#"{"code":1302,"msg":"并发太高"}"#, "[DONE]"]), 1, "并发太高".into()),
        (said(r#"{"message":"insufficient_quota"}"#), 0, "insufficient_quota".into()),
        // 每一段都带着的客套话不是原因。
        (said(r#"{"code":0,"msg":"success","choices":[{"delta":{"content":"半句"}}]}"#), 1, over.into()),
        (said(r#"{"message":"","choices":[{"delta":{"content":"半句"}}]}"#), 1, over.into()),
        (cut_off(&[r#"{"code":0,"message":"Success","choices":[{"delta":{"role":"assistant","content":""}}]}"#]), 1, over.into()),
        (cut_off(&[r#"{"code":200,"msg":"success","choices":[{"delta":{"role":"assistant"}}]}"#]), 1, over.into()),
        (cut_off(&[r#"{"code":0,"message":"Success","choices":[],"usage":{"prompt_tokens":5}}"#]), 1, over.into()),
        (cut_off(&[r#"{"id":"x","object":"ping"}"#]), 1, over.into()),
        // 人说的话抄了回来的，不拿来分是哪一种错。
        (status(422, "", r#"{"detail":[{"msg":"Field required","input":"rate limit, context window"}]}"#), 0, "HTTP 422: Field required".into()),
        (status(422, "", r#"{"input":"try again in 5 minutes, rate limit"}"#), 0, r#"HTTP 422: {"input":"try again in 5 minutes, rate limit"}"#.into()),
    ] {
        let what = String::from_utf8_lossy(&first).into_owned();
        let fake = serve(move |_, n| Canned::whole(if n == 0 { first.clone() } else { text_reply("好") }));
        let mut r = rig("s-retry-words", &fake, false);
        r.core.second_ms = 1;
        let s = r.new_session();
        turn(&mut r, s, "说");
        assert_eq!(retries(&r.seen), vec![format!("1/16 1 {why:?}"); tries], "{what}");
        assert_eq!(*r.seen.last().unwrap(), if tries > 0 { "0 end EndTurn -".into() } else { format!("0 end EndTurn {why:?}") }, "{what}");
    }
}

#[test]
fn the_numbers_can_be_set() {
    let fake = always(status(503, "Retry-After: 3\r\n", ""));
    let mut r = rig("s-retry-set", &fake, false);
    r.core.second_ms = 1;
    for (o, v) in [(opt::RETRIES, 3), (opt::RETRY_AFTER_MAX_S, 3)] {
        o.set(v);
    }
    let s = r.new_session();
    turn(&mut r, s, "说");
    assert_eq!(retries(&r.seen), ["1/3 3 \"HTTP 503\"", "2/3 3 \"HTTP 503\"", "3/3 3 \"HTTP 503\""]);
    opt::RETRY_AFTER_MAX_S.set(2);
    r.seen.clear();
    turn(&mut r, s, "说");
    assert_eq!(r.seen, ["0 end EndTurn \"HTTP 503 (asked to wait 1 min)\""]);
    drop(r);

    let fake = always(sse(&["[DONE]"]));
    let mut r = rig("s-retry-set2", &fake, false);
    r.core.second_ms = 1;
    opt::BAD_REPLY_RETRIES.set(4);
    opt::RETRY_WAIT_MAX_S.set(3);
    let s = r.new_session();
    turn(&mut r, s, "说");
    assert_eq!(retries(&r.seen), [1, 2, 3, 3].iter().enumerate().map(|(i, w)| format!("{}/4 {w} \"the reply was empty\"", i + 1)).collect::<Vec<_>>());
}

#[test]
fn the_two_kinds_of_errors_share_one_count() {
    let fake = serve(|_, n| Canned::whole(if n < 5 { status(503, "", "") } else { sse(&["[DONE]"]) }));
    let mut r = rig("s-retry-share", &fake, false);
    r.core.second_ms = 0;
    let s = r.new_session();
    turn(&mut r, s, "说");
    assert_eq!((retries(&r.seen).len(), r.seen.last().unwrap().as_str()), (5, "0 end EndTurn \"the reply was empty\""));
}

#[test]
fn the_head_can_ask_what_is_being_retried() {
    let (go, held) = gate();
    let fake = serve_held(held, |_, n| {
        let whole = text_reply("好😀");
        let head = whole.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let cut = whole.windows(13).position(|w| w == b"finish_reason").unwrap();
        if n == 0 { Canned::whole(status(503, "", BUSY)) } else { Canned { parts: vec![whole[..head].to_vec(), whole[head..cut].to_vec(), whole[cut..].to_vec()], gap_ms: 0, hold: false } }
    });
    let mut r = rig("s-retry-ask", &fake, false);
    r.core.second_ms = 1;
    let (s, other) = (r.new_session(), r.new_session());
    assert!(r.core.retrying(s).is_none());
    r.core.prompt(s, "说", &mut r.lp);
    // 等的时候、发了还没开始回答的时候都有；开始出字就没有了。别的会话一直没有。
    r.spin(|core, _| core.retrying(s) == Some((1, 16, "HTTP 503: 忙不过来😀")) && matches!(core.sessions[0].st, St::Start));
    r.spin(|core, _| matches!(core.sessions[0].st, St::Req(_)) && core.retrying(s).is_some());
    assert!(r.core.retrying(other).is_none());
    go.send(()).unwrap();
    r.spin(|_, seen| seen.iter().any(|l| l.contains(" text ")));
    assert!(matches!(r.core.sessions[0].st, St::Req(_)) && r.core.retrying(s).is_none());
    drop(go);
    r.pump(ended);
}

#[test]
fn a_program_that_goes_away_during_the_wait_leaves_an_ordinary_unfinished_turn() {
    let fake = always(cut_off(&[HALF_TEXT]));
    let mut r = rig("s-retry-gone", &fake, false);
    let s = r.new_session();
    waiting(&mut r, s, "说");
    let id = r.core.id(s).to_owned();
    let conf = Conf { data: r.dir.join("data"), ..Conf::default() };
    r.core = Core::with(conf);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "end"]);
    assert_eq!(field(&lines[2], &["reason"]), "aborted");
}

#[test]
fn a_log_changed_during_the_wait_is_read_again() {
    let broken = cut_off(&[HALF_TEXT]);
    let fake = serve(move |_, n| Canned::whole(if n == 0 { broken.clone() } else { text_reply("好") }));
    let mut r = rig("s-retry-outside", &fake, false);
    r.core.second_ms = 300;
    let s = r.new_session();
    r.core.prompt(s, "原来的话", &mut r.lp);
    r.pump(|seen| retries(seen).len() == 1);
    // 外面把那半截删了、把话改了：重试的请求照现在的文件，没有半截就不说接着说。
    let path = r.dir.join("data/sessions").join(r.core.id(s)).join("log.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.lines().next().unwrap().replace("原来的话", "改过的话，长一些") + "\n").unwrap();
    r.pump(ended);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "end"]);
    let body = &fake.bodies()[1];
    assert!(body.contains("改过的话，长一些") && !body.contains("<reply-cut>") && !body.contains("原来的话"));
}

#[test]
fn a_session_waiting_does_not_hold_the_others() {
    let fake = serve(|req, _| Canned::whole(if body_of(req).contains("会忙的") { status(503, "", "") } else { text_reply("好") }));
    let mut r = rig("s-retry-two", &fake, false);
    let (a, b) = (r.new_session(), r.new_session());
    waiting(&mut r, a, "会忙的");
    r.core.prompt(b, "不忙的", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l == "1 end EndTurn -"));
    assert!(r.core.busy(a) && !r.core.busy(b));
    assert_eq!(retries(&r.seen).len(), 1);
}
