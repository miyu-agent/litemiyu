//! `phone/waits.rs` 的测试：会话正忙的时候说的话，插进去、等着、收回、不等命令，和它们到了哪里的通知。属于 head 层。

use super::*;

/// 想、答、准备步骤，都到一半停住；「跑」是一条等 `go` 的命令，「三条」后面还有两条；别的答「好😀」。
fn talk(req: &[u8], n: usize) -> Reply {
    let all = String::from_utf8_lossy(req);
    let last = &all[all.rfind("\"role\":\"").unwrap()..];
    let said = |s: &str| last.contains(s);
    let gate = r#"{"command":"until [ -e go ]; do sleep 0.02; done; echo 完了😀","description":"等"}"#;
    match () {
        _ if last.starts_with("\"role\":\"tool\"") => costs("做完了😀", 1000),
        // 前一句还没有答的，两句在同一条里。
        _ if said("坏") => Reply::whole(b"HTTP/1.1 401 X\r\nContent-Length: 2\r\n\r\nno".to_vec()),
        _ if said("插一句") => model(req, n + 9),
        _ if said("慢慢想") => half(r#"{"reasoning_content":"想到一半😀"}"#),
        _ if said("慢慢说") || said("command-ended") => half(r#"{"content":"说到一半😀"}"#),
        _ if said("准备") => half(r#"{"tool_calls":[{"index":0,"id":"c0","function":{"name":"shell","arguments":"{\"comm"}}]}"#),
        _ if said("三条") => runs(&[("shell", gate), ("shell", r#"{"command":"echo 二","description":"二"}"#), ("shell", r#"{"command":"echo 三","description":"三"}"#)]),
        _ if said("跑") => runs(&[("shell", gate)]),
        _ if said("限流") => Reply::whole(b"HTTP/1.1 429 X\r\nContent-Length: 2\r\nRetry-After: 9\r\n\r\nno".to_vec()),
        _ => model(req, n + 9),
    }
}

/// 说到一半的都停在那里，到 `go` 放行为止。
fn stuck() -> (Fake, Arc<AtomicBool>) {
    let go = Arc::new(AtomicBool::new(false));
    let held = go.clone();
    (serve_held(move || wait("放行", || held.load(Ordering::Relaxed)), talk), go)
}

/// 用量、后台命令的列表什么时候来和这里无关，不看。
fn main_ones(all: Vec<String>) -> Vec<String> {
    all.into_iter().map(|l| tidy(&l)).filter(|l| !l.contains("\"usage_update\"") && !l.starts_with("_litemiyu/session/jobs ")).collect()
}

fn gone(which: &str, turn: u32) -> String {
    let which: Vec<_> = which.split(' ').map(quoted).collect();
    let how = if turn > 0 { format!("\"delivered\",\"turn\":{turn}") } else { "\"returned\"".into() };
    format!("_litemiyu/session/said {{\"messages\":[{}],\"state\":{how}}}", which.join(","))
}

fn opened(turn: u32) -> String {
    format!("_litemiyu/session/woke {{\"state\":\"started\",\"turn\":{turn},\"causes\":[{{\"kind\":\"user\",\"job\":\"\",\"title\":\"\",\"line\":\"\"}}]}}")
}

fn closed(turn: u32) -> String {
    format!("_litemiyu/session/woke {{\"state\":\"ended\",\"turn\":{turn},\"stopReason\":\"end_turn\"}}")
}

fn answer(n: u64, how: &str, turn: u32) -> String {
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{n},\"result\":{{\"stopReason\":\"{how}\",\"_meta\":{{\"litemiyu\":{{\"turn\":{turn}}}}}}}}}")
}

fn good() -> String {
    chunk("agent_message_chunk", "好😀")
}

impl Editor {
    /// 正忙的时候说一句，`more` 是另外几格；只要回答，以前来的不能有对话里的。
    #[track_caller]
    fn put_in(&mut self, id: &str, said: &str, more: &str) -> String {
        let (all, answer) = self.asks("_litemiyu/session/say", &format!("{{\"sessionId\":{id},\"prompt\":[{}]{more}}}", text(said)));
        assert_eq!(all.into_iter().filter(|l| !l.contains("\"usage_update\"")).collect::<Vec<_>>(), [""; 0]);
        answer
    }

    /// 说一句，等到 `mark`。
    #[track_caller]
    fn begin(&mut self, id: &str, said: &str, mark: &str) -> u64 {
        let n = self.say(id, said);
        self.through(mark);
        n
    }

    fn stop(&mut self, id: &str) {
        self.send(format!("{{\"method\":\"session/cancel\",\"params\":{{\"sessionId\":{id}}}}}\n").as_bytes());
    }

    fn free(&self) {
        std::fs::write(self.dir.join("work/go"), "").unwrap();
    }
}

const SENT: &str = "{\"message\":\"m1\",\"state\":\"sent\"}";
const WAITS: &str = "{\"message\":\"m1\",\"state\":\"waiting\"}";

/// 正在想、在答、在准备步骤的：停在那里，带着新说的一句在同一轮里接着来。重新载入以后也在那个位置。
#[test]
fn what_is_said_while_it_thinks_or_answers_cuts_in() {
    let (fake, go) = stuck();
    for (said, mark, kind) in [("慢慢想", "想到一半", "agent_thought_chunk"), ("慢慢说", "说到一半", "agent_message_chunk"), ("准备", "\"pending\"", "")] {
        let mut e = Editor::phone("phone-cut-in", &fake, "");
        let id = e.open();
        let n = e.begin(&id, said, mark);
        assert_eq!(e.put_in(&id, "插一句「😀", ""), SENT);
        let mut all = main_ones(e.through(&format!("\"id\":{n},")));
        if kind.is_empty() {
            assert!(all.remove(0).ends_with("\"preparing\":false,\"discarded\":true}}}"), "没有准备完的一步先收回");
        }
        assert_eq!(all, [gone("m1", 1), good(), answer(n, "end_turn", 1)], "{said}");
        let last = fake.texts().pop().unwrap();
        assert!(last.contains("插一句「😀") && (said != "慢慢说" || last.contains("说到一半")), "{last}");
        let (_, all, _) = e.reload(&id);
        let mine: Vec<_> = all.iter().filter(|l| l.contains("user_message_chunk")).map(|l| tidy(l)).collect();
        assert_eq!(mine, [said, "插一句「😀"].map(|s| meta(&chunk("user_message_chunk", s), "\"turn\":1")));
    }
    go.store(true, Ordering::Relaxed);
}

/// 跑着命令的：命令不停，几句连同一张图等到这一次的几条都跑完，接成一条，跟着结果一起走。
#[test]
fn what_is_said_while_commands_run_goes_with_their_results() {
    let (fake, _) = stuck();
    for (said, runs) in [("跑", 1), ("三条", 3)] {
        let mut e = Editor::phone("phone-with-results", &fake, "");
        let id = e.open();
        let n = e.begin(&id, said, "\"in_progress\"");
        assert_eq!(e.put_in(&id, "第二句", ""), WAITS);
        let two = format!("{{\"sessionId\":{id},\"prompt\":[{},{}]}}", text("第三句"), image(&raw(&png(3, 2, 60))));
        assert_eq!(e.asks("_litemiyu/session/say", &two).1, "{\"message\":\"m2\",\"state\":\"waiting\"}");
        e.free();
        let all = main_ones(e.through(&format!("\"id\":{n},")));
        assert_eq!(all.iter().filter(|l| l.contains("\"completed\"")).count(), runs);
        assert!(all[all.len() - 4].contains("\"completed\""), "{all:?}");
        assert_eq!(all[all.len() - 3..], [gone("m1 m2", 1), good(), answer(n, "end_turn", 1)]);
        let last = fake.bodies().pop().unwrap();
        let (done, mine) = (last.find("完了😀\\n").unwrap(), last.find("第二句\\n\\n第三句\\n[图片 1]").unwrap());
        assert!(done < mine && last.contains("data:image/png;base64,"), "{last}");
    }
}

/// 不等命令：命令停下，这一轮照中断回答，等着的和这一句另开一轮，它的开始、结束报得出来。没有写话的只发等着的；什么都没有的不做。
#[test]
fn what_cannot_wait_stops_the_command_and_opens_a_turn() {
    let (fake, go) = stuck();
    for with in [true, false] {
        let mut e = Editor::phone("phone-now", &fake, "");
        let id = e.open();
        let n = e.begin(&id, "跑", "\"in_progress\"");
        let now = |e: &mut Editor| e.on(&id, "session/say", ",\"now\":true");
        assert_eq!(now(&mut e), "{\"message\":null,\"state\":\"none\"}");
        assert_eq!(e.put_in(&id, "第二句", ""), WAITS);
        if with {
            assert_eq!(e.put_in(&id, "第三句", ",\"now\":true"), "{\"message\":\"m2\",\"state\":\"sent\"}");
        } else {
            assert_eq!(now(&mut e), "{\"message\":null,\"state\":\"sent\"}");
        }
        let all = main_ones(e.through("\"state\":\"ended\""));
        assert!(all[0].contains("\"status\":\"failed\"") && !e.dir.join("work/go").exists(), "{all:?}");
        assert_eq!(all[1..], [answer(n, "cancelled", 1), opened(5), gone(if with { "m1 m2" } else { "m1" }, 5), good(), closed(5)]);
        assert!(fake.texts().last().unwrap().contains(if with { "第二句\\n\\n第三句" } else { "第二句" }));
        // 明细各是各的一轮；分段载入的，停下的那一步写着原来那一轮。
        let (mut e, _, _) = e.reload(&id);
        let load = format!("{},\"_meta\":{{\"litemiyu\":{{\"replay\":{{\"turns\":1}}}}}}}}", e.of(&id).strip_suffix('}').unwrap());
        e.asks("session/load", &load);
        e.begin(&id, "跑", "\"in_progress\"");
        assert_eq!(e.put_in(&id, "再来", ",\"now\":true"), SENT);
        let all = e.through("\"state\":\"ended\"");
        let turn = |mark: &str| at(all.iter().find(|l| l.contains(mark)).unwrap(), &["params", "update", "_meta", "litemiyu", "turn"]).to_owned();
        assert_eq!([turn("\"failed\""), turn("好😀")], ["8", "12"], "{all:?}");
    }
    // 正在答的，和平常的一句一样：不中断这一轮。
    let mut e = Editor::phone("phone-now", &fake, "");
    let id = e.open();
    let n = e.begin(&id, "慢慢说", "说到一半");
    assert_eq!(e.on(&id, "session/say", ",\"now\":true"), "{\"message\":null,\"state\":\"none\"}");
    assert_eq!(e.put_in(&id, "插一句", ",\"now\":true"), SENT);
    assert_eq!(main_ones(e.through(&format!("\"id\":{n},"))), [gone("m1", 1), good(), answer(n, "end_turn", 1)]);
    go.store(true, Ordering::Relaxed);
}

/// 不等了，另开的一轮当场失败（配置刚刚坏了）：停下的一轮照中断回答，带自己的轮号；失败的是新的一轮，它的开始、消息的去向、结束都报。
#[test]
fn a_turn_that_fails_at_once_does_not_answer_for_the_one_before() {
    let (fake, _) = stuck();
    for how in ["命令", "记忆", "后台"] {
        let dir = test_dir("phone-now-fails");
        settle_in(&dir, &fake.url(), "");
        app(&dir);
        if how == "记忆" {
            std::fs::write(dir.join("slow"), "").unwrap();
        }
        let mut e = Editor::again(&dir);
        let id = e.open();
        let n = e.say(&id, if how == "后台" { "后台做" } else { "跑" });
        match how {
            "命令" => drop(e.through("\"in_progress\"")),
            // 读得久了的才算在等。
            "记忆" => std::thread::sleep(Duration::from_millis(400)),
            _ => drop(e.through(&format!("\"id\":{n},"))),
        }
        if how != "后台" {
            assert_eq!(e.put_in(&id, "第二句", ""), WAITS);
        }
        let at = dir.join("home/config/config.toml");
        let was = std::fs::read_to_string(&at).unwrap();
        std::fs::write(&at, was.replace("[models]", "key = { env = \"NOPE\" }\n[models]")).unwrap();
        // 说一句，配置就重新读了。
        let next = match how {
            "后台" => e.asks("session/prompt", &format!("{{\"sessionId\":{id},\"prompt\":[{}]}}", text("再说"))).1,
            _ => e.put_in(&id, "第三句", ""),
        };
        assert!(next.contains("NOPE"), "{next}");
        if how == "后台" {
            e.free();
        } else {
            assert_eq!(e.on(&id, "session/say", ",\"now\":true"), "{\"message\":null,\"state\":\"sent\"}");
        }
        let all = main_ones(e.through("NOPE"));
        let failed = |l: &str| l.contains("\"ended\"") && l.contains("\"stopReason\":\"error\"");
        match how {
            "命令" => {
                assert!(all.len() == 5 && failed(&all[4]) && all[4].contains("\"turn\":5"), "{all:?}");
                assert_eq!(all[1..4], [answer(n, "cancelled", 1), opened(5), gone("m1", 5)]);
            }
            // 开这一轮的就是等着回答的那一句。
            "记忆" => assert!(all.len() == 2 && all[0] == gone("m1", 1) && all[1].contains(&format!("\"id\":{n},")) && all[1].contains("\"turn\":1"), "{all:?}"),
            _ => assert!(all.len() == 2 && all[0].contains("\"started\"") && failed(&all[1]), "{all:?}"),
        }
        let _ = std::fs::remove_file(dir.join("slow"));
    }
}

/// 等着的收得回来，别的照走；发出去了的、没有这一条的收不回来。
#[test]
fn one_that_waits_can_be_taken_back() {
    let (fake, _) = stuck();
    let mut e = Editor::phone("phone-unsay", &fake, "");
    let id = e.open();
    let n = e.begin(&id, "跑", "\"in_progress\"");
    for (i, said) in ["甲", "乙", "丙"].iter().enumerate() {
        assert_eq!(e.put_in(&id, said, ""), format!("{{\"message\":\"m{}\",\"state\":\"waiting\"}}", i + 1));
    }
    let unsay = |e: &mut Editor, which: &str| e.on(&id, "session/unsay", which);
    let late = "-32600 \"这条消息已不在等待发送\" {\"reason\":\"not_waiting\"}";
    assert_eq!(unsay(&mut e, ",\"message\":\"m2\""), "{}");
    for which in ["m2", "m4", "m0", "2", "m", "m😀", "m99999999999999999999999", ""] {
        assert_eq!(unsay(&mut e, &format!(",\"message\":\"{which}\"")), late, "{which}");
    }
    for bad in ["", ",\"message\":1", ",\"message\":null"] {
        assert_eq!(unsay(&mut e, bad), "-32602 \"「message」的值无效\" {\"field\":\"message\",\"reason\":\"bad_value\"}");
    }
    e.free();
    let all = main_ones(e.through(&format!("\"id\":{n},")));
    assert_eq!(all[1..], [gone("m1 m3", 1), good(), answer(n, "end_turn", 1)]);
    assert!(fake.texts().last().unwrap().contains("甲\\n\\n丙"));
    assert_eq!(unsay(&mut e, ",\"message\":\"m1\""), late);
    // 都收回去了：命令完了照平常往下走。
    std::fs::remove_file(e.dir.join("work/go")).unwrap();
    let n = e.begin(&id, "跑", "\"in_progress\"");
    assert_eq!(e.put_in(&id, "丁", ""), "{\"message\":\"m4\",\"state\":\"waiting\"}");
    assert_eq!(unsay(&mut e, ",\"message\":\"m4\""), "{}");
    e.free();
    let all = main_ones(e.through(&format!("\"id\":{n},")));
    assert_eq!((all.len(), &*all[1]), (3, &*chunk("agent_message_chunk", "做完了😀")), "{all:?}");
}

/// 停下、全部停下、关掉会话、退出的时候还等着的，退回来，排在这一轮的回答前面。
#[test]
fn those_that_were_not_sent_are_given_back() {
    let (fake, _) = stuck();
    for how in ["停下", "全部停下", "关掉", "退出"] {
        let mut e = Editor::phone("phone-back", &fake, "");
        let id = e.open();
        let n = e.begin(&id, "跑", "\"in_progress\"");
        for said in ["甲", "乙"] {
            e.put_in(&id, said, "");
        }
        match how {
            "停下" => e.stop(&id),
            "全部停下" => _ = e.ask("_litemiyu/session/stop_all", &format!("{{\"sessionId\":{id}}}")),
            "关掉" => _ = e.ask("session/close", &format!("{{\"sessionId\":{id}}}")),
            _ => e.to = None,
        }
        let all = main_ones(e.through(&format!("\"id\":{n},")));
        assert_eq!(all[all.len() - 2..], [gone("m1 m2", 0), answer(n, "cancelled", 1)], "{how}");
        if how == "停下" {
            // 停下以后说的不带着它们。
            e.through("usage_update");
            e.turn(&id, "你好");
            let last = fake.texts().pop().unwrap();
            assert!(!last.contains("甲") && last.contains("你好"), "{last}");
        }
    }
}

/// 出了错的：写进去以后才错的，是这一轮的错；正等着重试的，不等了马上带着它再发。
#[test]
fn an_error_says_where_the_words_went() {
    let (fake, go) = stuck();
    let mut e = Editor::phone("phone-say-error", &fake, "");
    let id = e.open();
    let n = e.begin(&id, "限流", "\"state\":\"waiting\"");
    assert_eq!(e.put_in(&id, "插一句", ""), SENT);
    let all = main_ones(e.through(&format!("\"id\":{n},")));
    assert_eq!(all, [gone("m1", 1), "_litemiyu/session/retry {\"state\":\"resumed\"}".into(), good(), answer(n, "end_turn", 1)]);
    let n = e.begin(&id, "慢慢说", "说到一半");
    assert_eq!(e.put_in(&id, "坏", ""), "{\"message\":\"m2\",\"state\":\"sent\"}");
    let all = main_ones(e.through(&format!("\"id\":{n},")));
    assert_eq!((all.len(), &all[0]), (2, &gone("m2", 5)));
    assert!(all[1].contains("\"error\"") && all[1].contains("\"class\":\"auth\",\"_meta\":{\"litemiyu\":{\"turn\":5}}"), "{all:?}");
    go.store(true, Ordering::Relaxed);
}

/// `/compact` 在等摘要的时候说的：压完了、没有压成，都由它开一轮；停下的退回来。
#[test]
fn what_is_said_while_the_context_is_compacted_opens_a_turn_after_it() {
    for how in ["压完", "没有压成", "停下"] {
        let go = Arc::new(AtomicBool::new(false));
        let held = go.clone();
        let fake = serve(move |req, n| {
            if String::from_utf8_lossy(req).contains("<summary>") {
                wait("放行", || held.load(Ordering::Relaxed));
                if how == "没有压成" {
                    return Reply::whole(b"HTTP/1.1 401 X\r\nContent-Length: 2\r\n\r\nno".to_vec());
                }
            }
            model(req, n + 9)
        });
        let mut e = Editor::phone("phone-say-compact", &fake, "[compaction]\ntail_tokens = 1\n");
        let id = e.open();
        e.turn(&id, "你好");
        e.turn(&id, "再说");
        let n = e.begin(&id, "/compact 只留结论", "\"in_progress\"");
        for (said, state) in [("甲", WAITS), ("乙", "{\"message\":\"m2\",\"state\":\"waiting\"}")] {
            assert_eq!(e.asks("_litemiyu/session/say", &format!("{{\"sessionId\":{id},\"prompt\":[{}]}}", text(said))).1, state);
        }
        if how == "停下" {
            e.stop(&id);
        } else {
            go.store(true, Ordering::Relaxed);
        }
        let all = main_ones(e.through(&format!("\"id\":{n},")));
        assert_eq!(all[all.len() - 2] == gone("m1 m2", 0), how == "停下", "{all:?}");
        if how != "停下" {
            let all = main_ones(e.through("\"state\":\"ended\""));
            let turn: u32 = at(all[0].split_once(' ').unwrap().1, &["turn"]).parse().unwrap();
            assert_eq!(all, [opened(turn), gone("m1 m2", turn), good(), closed(turn)], "{how}");
        }
        go.store(true, Ordering::Relaxed);
    }
}

/// 一轮正好结束的时候说的，都有着落：赶上了的在这一轮里；回答说完了、还在写进硬盘的，另开一轮；没有赶上的说会话空着，由那一头另发一句。
#[test]
fn what_is_said_as_the_turn_ends_is_never_lost() {
    let (fake, go) = stuck();
    let mut e = Editor::phone("phone-say-end", &fake, "");
    let id = e.open();
    let mut met = [0; 3];
    for i in 0..60 {
        let n = e.begin(&id, "慢慢说", "说到一半");
        // 放行以后约四十毫秒，说完了的那一段才到（两次小的写，TCP 等着合并）：在这前后说，每一次差一点。
        go.store(true, Ordering::Relaxed);
        std::thread::sleep(Duration::from_micros(34_000 + i % 30 * 500));
        let m = e.ask("_litemiyu/session/say", &format!("{{\"sessionId\":{id},\"prompt\":[{}]}}", text("插一句")));
        let (first, second) = (format!("\"id\":{n},"), format!("\"id\":{m},"));
        let mut all = Vec::new();
        let count = |all: &[String], mark: &str| all.iter().filter(|l| l.contains(mark)).count();
        while count(&all, &first) == 0 || count(&all, &second) == 0 || count(&all, "\"message\":\"m") > count(&all, "\"delivered\"") || count(&all, "\"started\"") > count(&all, "\"ended\"") {
            all.push(e.any());
        }
        let place = |mark: &str| all.iter().position(|l| l.contains(mark));
        let told = &all[place(&second).unwrap()];
        assert_eq!(stops(&all[place(&first).unwrap()]), "\"end_turn\"", "{all:?}");
        let turn = |mark: &str| place(mark).map(|i| at(&all[i], &["params", "turn"]).to_owned());
        let how = match (place("\"delivered\""), place("\"started\"")) {
            (None, None) => {
                assert!(told.contains("\"reason\":\"idle\""), "{all:?}");
                0
            }
            (Some(at), None) => {
                assert!(place(&second).unwrap() < at && at < place(&first).unwrap(), "{all:?}");
                1
            }
            (at, open) => {
                assert!(place(&first) < open && open < at && turn("\"started\"") == turn("\"delivered\""), "{all:?}");
                2
            }
        };
        met[how] += 1;
        go.store(false, Ordering::Relaxed);
    }
    println!("空着 {}，这一轮里 {}，另开一轮 {}", met[0], met[1], met[2]);
    go.store(true, Ordering::Relaxed);
    let (_, all, _) = e.reload(&id);
    assert_eq!(all.iter().filter(|l| l.contains("user_message_chunk") && l.contains("插一句")).count(), met[1] + met[2]);
}

/// 核心自己开的一轮里也插得进去，用不着等它完；这时另有一句 `session/prompt` 排着的，照旧等它完了再开自己的一轮。
#[test]
fn a_turn_of_its_own_is_cut_into_as_well() {
    let (fake, go) = stuck();
    let mut e = Editor::phone("phone-say-own", &fake, "");
    let id = e.open();
    e.turn(&id, "后台做");
    e.free();
    e.through("说到一半");
    let n = e.say(&id, "排着的");
    assert_eq!(e.put_in(&id, "插一句", ""), SENT);
    let all = main_ones(e.through(&format!("\"id\":{n},")));
    assert_eq!(all, [gone("m1", 6), good(), closed(6), good(), answer(n, "end_turn", 11)]);
    go.store(true, Ordering::Relaxed);
}

/// 全部停下时另外还给人的循环，不算在后来说的话头上：说的话写进了对话，就报写进了对话。停和说在同一批里来的、
/// 停完由别的会话的来信开了一轮以后说的，都一样。
#[test]
fn a_loop_given_back_is_not_taken_for_what_is_said_later() {
    for how in ["同一批", "停完再说", "来信以后"] {
        let go = Arc::new(AtomicBool::new(false));
        let held = go.clone();
        let fake = serve_held(move || wait("放行", || held.load(Ordering::Relaxed)), |req, n| {
            let all = String::from_utf8_lossy(req);
            let last = &all[all.rfind("\"role\":\"").unwrap()..];
            match last.split_once("寄给") {
                Some((_, to)) if !last.starts_with("\"role\":\"tool\"") => {
                    runs(&[("shell", &format!("{{\"command\":{},\"description\":\"寄\"}}", quoted(&format!("{}tool send_message {} '来信：慢慢说'", crate::testkit::TOOL, &to[..8]))))])
                }
                _ => talk(req, n),
            }
        });
        let mut e = Editor::phone("phone-say-loop", &fake, "");
        let (id, other) = (e.open(), e.open());
        let n = e.begin(&id, "跑", "\"in_progress\"");
        assert!(e.on(&id, "session/loop/start", ",\"words\":\"5m 说好\"").contains("\"started\""));
        let say = |n: u64, more: &str| format!("{{\"jsonrpc\":\"2.0\",\"id\":{n},\"method\":\"_litemiyu/session/say\",\"params\":{{\"sessionId\":{id},\"prompt\":[{}]{more}}}}}\n", text("插一句"));
        if how == "同一批" {
            e.n += 2;
            e.send(format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"method\":\"_litemiyu/session/stop_all\",\"params\":{{\"sessionId\":{id}}}}}\n{}", e.n - 1, say(e.n, ",\"now\":true")).as_bytes());
            let all = main_ones(e.through("\"state\":\"ended\""));
            let at = all.iter().position(|l| *l == answer(n, "cancelled", 1)).unwrap();
            assert_eq!(all[at + 1..], [opened(5), gone("m1", 5), good(), closed(5)], "{all:?}");
            assert!(!all.iter().any(|l| l.contains("\"returned\"")), "{all:?}");
        } else {
            assert!(e.on(&id, "session/stop_all", "").contains("\"loop\":true"));
            let turn = if how == "来信以后" {
                e.say(&other, &format!("寄给{}", &id.trim_matches('"')[28..]));
                let all = e.through("说到一半");
                at(all.iter().find(|l| l.contains("\"started\"")).unwrap(), &["params", "turn"]).parse().unwrap()
            } else {
                e.say(&id, "慢慢说");
                e.through("说到一半");
                5
            };
            e.send(say(99, "").as_bytes());
            let all = main_ones(e.through("session/said"));
            assert_eq!(all.last(), Some(&gone("m1", turn)), "{all:?}");
        }
        wait(how, || fake.texts().iter().any(|t| t.contains("插一句")));
        go.store(true, Ordering::Relaxed);
    }
}

/// 报过写进了对话，硬盘却没有写进去的：再报一次退回来，那一轮的回答没有轮号。
#[test]
fn what_could_not_be_written_after_all_is_given_back() {
    let (fake, go) = stuck();
    let mut e = Editor::phone("phone-say-lost", &fake, "");
    let id = e.open();
    let n = e.begin(&id, "慢慢说", "说到一半");
    for name in ["m1", "m2"] {
        e.put_in(&id, "慢慢说😀", "");
        assert_eq!(main_ones(e.through("session/said")), [gone(name, 1)]);
        e.through("说到一半");
    }
    // 会话的目录换成一个文件，什么都写不进去了。等它先写好：忙的机器上，目录这时可能还没有建。
    let dir = e.dir.join(format!("home/data/sessions/{}", id.trim_matches('"')));
    wait("写进硬盘", || std::fs::read_to_string(dir.join("log.jsonl")).is_ok_and(|t| t.matches("慢慢说😀").count() == 2));
    std::fs::rename(&dir, e.dir.join("挪走的")).unwrap();
    std::fs::write(&dir, "").unwrap();
    e.stop(&id);
    let all = main_ones(e.through(&format!("\"id\":{n},")));
    assert_eq!(all[all.len() - 2], gone("m1 m2", 0));
    assert!(all.last().unwrap().contains("\"error\"") && !all.last().unwrap().contains("\"turn\""), "{all:?}");
    go.store(true, Ordering::Relaxed);
}

/// 记忆还没有读完的时候说的：和开这一轮的一句一起走。停下的，头一句写下，还在等的退回来；不等了的，不带记忆马上开始，还是头一句的那一轮。
#[test]
fn what_is_said_while_the_memory_is_read_goes_with_the_first() {
    let (fake, _) = stuck();
    for how in ["等", "停下", "不等", "循环停下", "循环不等"] {
        let dir = test_dir("phone-say-slow");
        settle_in(&dir, &fake.url(), "");
        app(&dir);
        std::fs::write(dir.join("slow"), "").unwrap();
        let mut e = Editor::again(&dir);
        let id = e.open();
        let n = e.say(&id, "头一句");
        // 读得久了的才算在等。
        std::thread::sleep(Duration::from_millis(400));
        if how.starts_with("循环") {
            assert!(e.on(&id, "session/loop/start", ",\"words\":\"5m 说好\"").contains("\"started\""));
        }
        let now = how.ends_with("不等");
        assert_eq!(e.put_in(&id, "第二句", if now { ",\"now\":true" } else { "" }), if now { SENT } else { WAITS });
        if how.ends_with("停下") {
            e.stop(&id);
        } else if how == "等" {
            std::fs::remove_file(dir.join("slow")).unwrap();
        }
        let all = main_ones(e.through(&format!("\"id\":{n},")));
        let (both, one, lost) = ("头一句\n\n第二句", "头一句", format!("{{\"jsonrpc\":\"2.0\",\"id\":{n},\"result\":{{\"stopReason\":\"cancelled\"}}}}"));
        // 循环排在前面：它先写下，这一句在它后面的一轮里。
        let (want, wrote, turn) = match how {
            "停下" => (vec![gone("m1", 0), answer(n, "cancelled", 1)], one, 1),
            "循环停下" => (vec![gone("m1", 0), lost], "", 0),
            "循环不等" => (vec![gone("m1", 3), good(), answer(n, "end_turn", 3)], both, 3),
            _ => (vec![gone("m1", 1), good(), answer(n, "end_turn", 1)], both, 1),
        };
        assert_eq!(all, want, "{how}");
        let _ = std::fs::remove_file(dir.join("slow"));
        let (_, all, _) = e.reload(&id);
        let mine: Vec<_> = all.iter().filter(|l| l.contains("user_message_chunk") && !l.contains("说好")).map(|l| tidy(l)).collect();
        assert_eq!(mine, if turn > 0 { vec![meta(&chunk("user_message_chunk", wrote), &format!("\"turn\":{turn}"))] } else { vec![] }, "{how}");
    }
}

/// 压缩完成以后由等着的几句开的一轮，记忆还没有读完就停下、关掉的：开这一轮的已经写进了对话，后来又说的才退回来。
#[test]
fn what_opened_a_turn_is_not_given_back_when_the_memory_is_still_read() {
    for how in ["停下", "关掉"] {
        let go = Arc::new(AtomicBool::new(false));
        let held = go.clone();
        let fake = serve(move |req, n| {
            if String::from_utf8_lossy(req).contains("<summary>") {
                wait("放行", || held.load(Ordering::Relaxed));
            }
            model(req, n + 9)
        });
        let mut e = Editor::phone("phone-say-opened", &fake, "[compaction]\ntail_tokens = 1\n");
        let id = e.open();
        e.turn(&id, "你好");
        e.turn(&id, "再说");
        // 重开以后要再读一次记忆，这一次读不完。
        std::fs::write(e.dir.join("slow"), "").unwrap();
        let (mut e, ..) = e.reload(&id);
        let n = e.begin(&id, "/compact 只留结论", "\"in_progress\"");
        let say = |e: &mut Editor, said: &str| e.asks("_litemiyu/session/say", &format!("{{\"sessionId\":{id},\"prompt\":[{}]}}", text(said))).1;
        say(&mut e, "甲😀");
        say(&mut e, "乙");
        go.store(true, Ordering::Relaxed);
        e.through(&format!("\"id\":{n},"));
        // 读得久了的才算在等。
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(say(&mut e, "丙"), "{\"message\":\"m3\",\"state\":\"waiting\"}", "{how}");
        let all = if how == "停下" {
            e.stop(&id);
            e.through("\"delivered\"")
        } else {
            let n = e.ask("session/close", &e.of(&id));
            e.through(&format!("\"id\":{n},"))
        };
        let all: Vec<_> = main_ones(all).into_iter().filter(|l| l.starts_with("_litemiyu/session/said ")).collect();
        let _ = std::fs::remove_file(e.dir.join("slow"));
        let (_, old, _) = e.reload(&id);
        let last = old.iter().rfind(|l| l.contains("user_message_chunk")).unwrap();
        let turn = at(last, &["params", "update", "_meta", "litemiyu", "turn"]).parse().unwrap();
        assert_eq!(all, [gone("m3", 0), gone("m1 m2", turn)], "{how}");
        assert_eq!(tidy(last), meta(&chunk("user_message_chunk", "甲😀\n\n乙"), &format!("\"turn\":{turn}")), "{how}");
    }
}

/// 办不了的都说为什么，正在进行的一轮不受影响。
#[test]
fn what_cannot_be_said_now_is_refused() {
    let (fake, _) = stuck();
    let mut e = Editor::phone("phone-say-refused", &fake, "");
    let id = e.open();
    let idle = "-32600 \"此会话没有正在进行的一轮\" {\"reason\":\"idle\"}";
    assert_eq!(e.put_in(&id, "空着", ""), idle);
    assert_eq!(e.on(&id, "session/say", ",\"now\":true"), idle);
    assert_eq!(e.on("\"没有\"", "session/say", ""), "-32002 \"会话不存在\" {\"sessionId\":\"没有\"}");
    let n = e.begin(&id, "跑", "\"in_progress\"");
    let empty = "-32602 \"消息为空\" {\"field\":\"prompt\",\"reason\":\"bad_value\"}";
    assert_eq!((e.put_in(&id, " \n", ""), e.on(&id, "session/say", "")), (empty.into(), empty.into()));
    assert_eq!(e.put_in(&id, "话", ",\"now\":1"), "-32602 \"「now」的值无效\" {\"field\":\"now\",\"reason\":\"bad_value\"}");
    for command in ["/clear", " /compact 只留结论", "/loop 5m 说好"] {
        assert_eq!(e.put_in(&id, command, ""), "-32600 \"上一条消息尚未处理完毕\" {\"reason\":\"command\"}");
    }
    let bad = format!("{{\"sessionId\":{id},\"prompt\":[{},{}]}}", text("看"), image("aGk="));
    assert!(e.asks("_litemiyu/session/say", &bad).1.starts_with("-32603 \"图片格式不受支持"));
    // 配置里的密钥刚刚没有了：正在进行的不停，照 `session/prompt` 那样说少了什么。
    let at = e.dir.join("home/config/config.toml");
    let was = std::fs::read_to_string(&at).unwrap();
    // 写好了整个换上，和配置程序一样：程序答完还要再读一遍，正好读到写了一半的，后面就发不出去。
    let put = |text: &str| {
        std::fs::write(at.with_extension("new"), text).unwrap();
        std::fs::rename(at.with_extension("new"), &at).unwrap();
    };
    put(&was.replace("chat = \"p/m\"", ""));
    let told = e.put_in(&id, "话", "");
    put(&was);
    assert!(told.contains("未设置") || told == WAITS, "{told}");
    e.free();
    let all = main_ones(e.through(&format!("\"id\":{n},")));
    assert!(all.last().unwrap().contains("\"end_turn\""), "{all:?}");
    // 没有要另外那些的，没有这个方法。
    let mut e = Editor::new("acp-say", &fake, "");
    let id = e.open();
    let (_, line) = e.call("_litemiyu/session/say", &format!("{{\"sessionId\":{id},\"prompt\":[{}]}}", text("话")));
    assert_eq!(code(&line), "-32601");
}
