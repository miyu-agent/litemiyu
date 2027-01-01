//! `acp/phone.rs` 的测试：把手机应用要的那一份起成 `mi acp`，像应用那样和它说话。属于 head 层。

use super::*;

const PRICED: &str = "[providers.p.models.m]\nwindow = 200000\nprice.input = 2.5\nprice.output = 10\n";
/// 放到后台的一条命令，工作目录里有了 `go` 就结束。
const BACK: &str = r#"{"command":"until [ -e go ]; do sleep 0.02; done; echo 完了","description":"等一等😀","run_in_background":true}"#;

/// 要跑的是电脑上的那一份，见 [`the_desktop_does_the_same_for_those_who_ask`]。
const DESK: &str = "YUJIAN_TEST_DESK";

/// `dir` 里起来的是手机应用要的那一份；照 [`DESK`]，或者是电脑上的，旁边有配置程序，握手时说要另外的那些。
fn app(dir: &Path) {
    if std::env::var_os(DESK).is_some() { configurator(dir, "") } else { std::fs::write(dir.join("phone"), "").unwrap() }
}

/// 这里的每一条，电脑上的图形界面也一样：同样的话、同样的数、同样的代号。另起一份测试程序再跑一遍，每一条都像电脑上那样起。
#[test]
fn the_desktop_does_the_same_for_those_who_ask() {
    if std::env::var_os(DESK).is_some() {
        return;
    }
    let out = Command::new(std::env::current_exe().unwrap()).args(["head::acp::tests::phone::", "--test-threads=4"]).env(DESK, "1").output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    let ran = said.lines().filter(|l| l.ends_with("... ok")).count();
    assert!(out.status.success() && ran > 40, "{said}");
}

impl Editor {
    /// 同 [`Editor::new`]，起来的是手机应用要的那一份。
    #[track_caller]
    fn phone(name: &str, fake: &Fake, more: &str) -> Editor {
        let dir = test_dir(name);
        settle_in(&dir, &fake.url(), more);
        app(&dir);
        Editor::again(&dir)
    }

    /// 下一行，不管它是什么；配置项、命令的清单什么时候来说不准，不要。
    #[track_caller]
    fn any(&self) -> String {
        loop {
            let line = self.line();
            if !line.contains("\"config_option_update\"") && !line.contains("\"available_commands_update\"") {
                return line;
            }
        }
    }

    /// 到头一行含 `mark` 的为止，它也在里面。
    #[track_caller]
    pub fn through(&self, mark: &str) -> Vec<String> {
        let mut all = Vec::new();
        while !all.last().is_some_and(|l: &String| l.contains(mark)) {
            all.push(self.any());
        }
        all
    }

    /// 说一句，到这一轮的明细为止，每一行都 [`tidy`] 过。
    #[track_caller]
    fn turn(&mut self, id: &str, text: &str) -> Vec<String> {
        self.say(id, text);
        self.through("\"turn\":{\"parts\"").iter().map(|l| tidy(l)).collect()
    }

    /// 重新开一个程序，载入会话 `id`：重放的，和回答。
    #[track_caller]
    fn reload(mut self, id: &str) -> (Editor, Vec<String>, String) {
        let dir = self.dir.clone();
        // 等它把日志写完。
        self.to = None;
        self.left();
        let mut e = Editor::again(&dir);
        let n = e.ask("session/load", &e.of(id));
        let mut all = e.through(&format!("\"id\":{n},"));
        let last = all.pop().unwrap();
        (e, all, last)
    }

    /// 手上的收尾写完以后，连着两段 `secs` 秒一次都不醒。忙的机器上收尾慢，所以多等几段；隔几秒就醒一次的，不会连着两段都是零。
    #[track_caller]
    fn rests(&self, secs: u64) {
        let mut was = self.wakes();
        let mut all = Vec::new();
        while !all.ends_with(&[0, 0]) {
            assert!(all.len() < 8, "每 {secs} 秒醒的次数：{all:?}");
            std::thread::sleep(Duration::from_secs(secs));
            let now = self.wakes();
            all.push(now - was);
            was = now;
        }
    }

    /// 眼下醒过几次。
    fn wakes(&self) -> u64 {
        crate::testkit::peek::wakes(self.child.id())
    }
}

/// 每次不一样的换成一样的：时刻、多久、会话编号、起后台命令时说的那些。交回的是更新那一格，别的通知是方法名和参数，回答是整行。
fn tidy(line: &str) -> String {
    let id = at(line, &["params", "sessionId"]);
    let (method, update) = (at(line, &["method"]).trim_matches('"'), at(line, &["params", "update"]));
    let mut s = if !update.is_empty() { update.to_owned() } else if method.is_empty() { line.to_owned() } else { format!("{method} {}", at(line, &["params"])).replace(&format!("\"sessionId\":{id},"), "") };
    for key in ["ranAt", "ranMs", "startedAt", "endedAt", "tookMs", "seconds"] {
        let key = format!("\"{key}\":");
        let mut from = 0;
        while let Some(i) = s[from..].find(&key).map(|i| from + i + key.len()) {
            let n = s[i..].find([',', '}']).unwrap();
            if &s[i..i + n] != "null" {
                s.replace_range(i..i + n, "0");
            }
            from = i;
        }
    }
    // 明细里头一段是几点，第三段是用时。
    if let Some(i) = s.find("\"turn\":{\"parts\":[\"").map(|i| i + 17).filter(|&i| s.as_bytes()[i + 3] == b':') {
        s.replace_range(i + 1..i + 6, "_");
        let took = i + s[i..].match_indices("\",\"").nth(1).unwrap().0 + 3;
        let n = s[took..].find('"').unwrap();
        s.replace_range(took..took + n, "_");
    }
    if let Some(i) = s.find("Started j") {
        let n = s[i..].find("\"}").unwrap();
        s.replace_range(i..i + n, "后台");
    }
    s
}

fn update(kind: &str, more: &str) -> String {
    format!("{{\"sessionUpdate\":\"{kind}\",{more}}}")
}

fn meta(of: &str, more: &str) -> String {
    format!("{},\"_meta\":{{\"litemiyu\":{{{more}}}}}}}", of.strip_suffix('}').unwrap())
}

fn step(id: &str, form: &str, name: &str, title: &str, status: &str, more: &str) -> String {
    let kind = if name == "shell" { "execute" } else { "read" };
    update(form, &format!("\"toolCallId\":\"{id}\",\"title\":\"{title}\",\"name\":\"{name}\",\"kind\":\"{kind}\",\"status\":\"{status}\"{more}"))
}

fn done(id: &str, status: &str, text: &str) -> String {
    let content = if text.is_empty() { String::new() } else { format!(",\"content\":[{{\"type\":\"content\",\"content\":{{\"type\":\"text\",\"text\":{}}}}}]", quoted(text)) };
    update("tool_call_update", &format!("\"toolCallId\":\"{id}\",\"status\":\"{status}\"{content}"))
}

fn think(text: &str) -> String {
    format!(r#"{{"choices":[{{"index":0,"delta":{{"reasoning_content":{}}}}}]}}"#, quoted(text))
}

/// 照说的话办：后台做、看看、想想；工具的结果来了、别的，都答「好😀」，用掉 1000 进、10 出。
fn model(req: &[u8], n: usize) -> Reply {
    let all = String::from_utf8_lossy(req);
    let last = &all[all.rfind("\"role\":\"").unwrap()..];
    if n == 1 && last.contains("看看") {
        Reply::whole(b"HTTP/1.1 500 X\r\nContent-Length: 2\r\nRetry-After-Ms: 1\r\n\r\nno".to_vec())
    } else if last.contains("后台做") {
        runs(&[("shell", BACK)])
    } else if last.contains("看看") {
        runs(&[("shell", r#"{"command":"echo 1; exit 3","description":"看"}"#), ("view", r#"{"path":"/没有"}"#)])
    } else if last.contains("<summary>") {
        costs("<summary>\n做到哪了：全好了😀\n</summary>", 900)
    } else if last.contains("想想") {
        let end = r#"{"choices":[{"index":0,"delta":{"content":"好😀"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1000,"completion_tokens":10}}"#;
        Reply::whole(sse(&[&think("想了想"), end, "[DONE]"]))
    } else {
        costs("好😀", 1000)
    }
}

/// 一轮的明细那一格；`p` 是前面几段以后的。
const TURN: &str = r#""turn":{"parts":["_","p/m","_","1k(C0%)"],"startedAt":0,"model":"p/m","seconds":0,"input":1000,"output":10,"cacheRead":0,"cacheWrite":0}"#;

fn total(n: u64, used: u64, more: &str) -> String {
    let short = if n == 0 { "[]".into() } else { format!("[\"Σ{n}k(C0%)\"]") };
    format!("\"session\":{{\"parts\":{short},\"context\":{{\"used\":{used},\"window\":null,\"default\":null,\"set\":null,\"compactionLine\":null,\"state\":null}},\"total\":{},\"input\":{},\"output\":{},\"cacheRead\":0,\"cacheWrite\":0,{more}}}", n * 1010, n * 1000, n * 10)
}

const NEVER: &str = "\"compactions\":0,\"cacheBreaks\":0";

/// 一轮里另外报的：准备着的步骤、重试的进度、步骤做了多久、轮号、明细；重新载入以后和当时一样，核心自己开的那一轮也是。
#[test]
fn a_turn_says_what_the_app_draws_and_so_does_a_loaded_one() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-turn", &fake, "");
    let id = e.open();
    let used = |n: u64, more: &str| meta(&update("usage_update", &format!("\"used\":{},\"size\":0", if n == 0 { 0 } else { 1010 })), &format!("{}{more}", total(n, if n == 0 { 0 } else { 1010 }, NEVER)));
    assert_eq!(tidy(&e.any()), used(0, ""));
    let good = chunk("agent_message_chunk", "好😀");
    let ends = |n: u64, turn: u64| format!("{{\"jsonrpc\":\"2.0\",\"id\":{n},\"result\":{{\"stopReason\":\"end_turn\",\"_meta\":{{\"litemiyu\":{{\"turn\":{turn}}}}}}}}}");
    let thought = chunk("agent_thought_chunk", "想了想");
    assert_eq!(e.turn(&id, "想想"), [thought.clone(), good.clone(), ends(3, 1), used(1, &format!(",{TURN}"))]);
    // 出了一次错，再试就好了；两个步骤先准备，再一个一个跑。
    let (shell, view) = (r#","rawInput":{"command":"echo 1; exit 3","description":"看"}"#, r#","rawInput":{"path":"/没有"},"locations":[{"path":"/没有"}]"#);
    let ran = |of: String, more: &str| meta(&of, &format!("{more}\"ranAt\":0,\"ranMs\":0"));
    let retry = |more: &str| format!("_litemiyu/session/retry {{\"state\":{more}}}");
    let failed = done("4/c1", "failed", "There is no file or directory at \"/没有\".\n");
    let before = "\"preparing\":true";
    let all = e.turn(&id, "看看");
    assert_eq!(
        all,
        [
            retry("\"waiting\",\"attempt\":1,\"limit\":16,\"waitMs\":1,\"class\":\"retryable\",\"status\":500,\"line\":\"重试 1/16：HTTP 500: no\""),
            retry("\"resumed\""),
            meta(&step("4/c0", "tool_call", "shell", "准备执行命令", "pending", ""), before),
            meta(&step("4/c1", "tool_call", "view", "准备查看", "pending", ""), before),
            meta(&step("4/c0", "tool_call_update", "shell", "执行命令 echo 1; exit 3", "in_progress", shell), "\"preparing\":false"),
            ran(done("4/c0", "failed", "1\nExit status 3\n"), ""),
            meta(&step("4/c1", "tool_call_update", "view", "查看 /没有", "in_progress", view), "\"preparing\":false"),
            ran(failed.clone(), ""),
            good.clone(),
            ends(4, 4),
            used(2, &format!(",{TURN}")),
        ]
    );
    e.turn(&id, "后台做");
    std::fs::write(e.dir.join("work/go"), "").unwrap();
    // 没有人说话，它自己开了一轮：在它的任何更新以前说为什么。
    let mut woke: Vec<_> = e.through("\"turn\":{\"parts\"").iter().map(|l| tidy(l)).collect();
    assert!(woke.remove(0).starts_with("_litemiyu/session/jobs "), "结束了的那一条命令");
    let line = woke[0].split("\"line\":").nth(1).unwrap().split('"').nth(1).unwrap().to_owned();
    assert!(line.starts_with("后台命令完成 · 等一等😀 · "), "{line}");
    let causes = format!("\"causes\":[{{\"kind\":\"command\",\"job\":\"j1\",\"title\":\"等一等😀\",\"line\":\"{line}\"}}]");
    let note = |more: &str| format!("_litemiyu/session/woke {{\"state\":{more}}}");
    assert_eq!(woke, [note(&format!("\"started\",\"turn\":15,{causes}")), good.clone(), note("\"ended\",\"turn\":15,\"stopReason\":\"end_turn\""), used(4, &format!(",{TURN}"))]);
    // 什么都没有发生的时候，一次都不醒。
    e.rests(2);

    let (mut e, all, _) = e.reload(&id);
    let all: Vec<_> = all.iter().map(|l| tidy(l)).collect();
    let said = |text: &str, turn: u64| meta(&chunk("user_message_chunk", text), &format!("\"turn\":{turn}"));
    let ago = meta(&update("usage_update", "\"used\":1010,\"size\":0"), TURN);
    let began = "\"startedAt\":0";
    let times = "\"startedAt\":0,\"endedAt\":0,\"tookMs\":0";
    let ran = |of: String| ran(of, &format!("{times},"));
    let back = format!(",\"rawInput\":{BACK}");
    let want = [
        said("想想", 1),
        meta(&thought, times),
        good.clone(),
        ago.clone(),
        said("看看", 4),
        meta(&step("4/c0", "tool_call", "shell", "执行命令 echo 1; exit 3", "in_progress", shell), began),
        meta(&step("4/c1", "tool_call", "view", "查看 /没有", "in_progress", view), began),
        ran(done("4/c0", "failed", "1\nExit status 3\n")),
        ran(failed),
        good.clone(),
        ago.clone(),
        said("后台做", 10),
        meta(&step("10/c0", "tool_call", "shell", "执行命令 until [ -e go ]; do sleep 0.02; done; echo 完了", "in_progress", &back), began),
        ran(done("10/c0", "completed", "后台")),
        good.clone(),
        ago.clone(),
        meta(&chunk("user_message_chunk", &line), &format!("\"turn\":15,\"woke\":{{{causes}}}")),
        good,
        ago,
    ];
    assert_eq!(all, want);
    // 打开以后另有一条是全的。
    assert_eq!(tidy(&e.any()), meta(&update("usage_update", "\"used\":1010,\"size\":0"), &total(4, 1010, NEVER)));
    // 分段打开的，另外写着轮号，已经带着几格的并进去；用量的那几条不写。
    let paged = |u: &String, turn: u64| match () {
        _ if u.contains("\"usage_update\"") || u.contains("{\"turn\":") => u.clone(),
        _ if u.contains("\"_meta\"") => format!("{},\"turn\":{turn}}}}}}}", &u[..u.len() - 3]),
        _ => meta(u, &format!("\"turn\":{turn}")),
    };
    let turns = |i: usize| [1, 4, 10, 15][(i > 3) as usize + (i > 10) as usize + (i > 15) as usize];
    let want: Vec<_> = want.iter().enumerate().map(|(i, u)| paged(u, turns(i))).collect();
    let (_, line) = e.call("session/close", &e.of(&id));
    assert_eq!(at(&line, &["result"]), "{}");
    let n = e.ask("session/load", &format!("{},\"_meta\":{{\"litemiyu\":{{\"replay\":{{\"turns\":2}}}}}}}}", e.of(&id).strip_suffix('}').unwrap()));
    let mut all = e.through(&format!("\"id\":{n},"));
    let last = all.pop().unwrap();
    assert_eq!(all.iter().map(|l| tidy(l)).collect::<Vec<_>>(), want[11..]);
    let before = at(&last, &["result", "_meta", "litemiyu", "history", "before"]).to_owned();
    e.any();
    let n = e.ask("_litemiyu/session/history", &format!("{{\"sessionId\":{id},\"before\":{before},\"turns\":9}}"));
    let line = e.through(&format!("\"id\":{n},")).pop().unwrap();
    assert_eq!(items(at(&line, &["result", "updates"])).iter().map(|u| tidy(&format!("{{\"params\":{{\"update\":{u}}}}}"))).collect::<Vec<_>>(), want[..11]);
}

/// 压缩、清空：进度带着是谁要的、压掉多少，结果标着是哪一条命令；重新载入以后也有。
#[test]
fn a_compaction_says_how_much_and_who_asked() {
    let fake = serve(|req, n| if String::from_utf8_lossy(req).contains("<summary>") { model(req, n) } else { costs(&"很长的回答。".repeat(2000), 4000) });
    let mut e = Editor::phone("phone-fold", &fake, &[PRICED, "[compaction]\ntail_tokens = 1\n"].concat());
    let id = e.open();
    e.any();
    // 一个命令：到它答完为止说了什么，用量的不要。
    let run = |e: &mut Editor, text: &str| {
        let n = e.say(&id, text);
        let mut all = e.through(&format!("\"id\":{n},"));
        assert_eq!(stops(&all.pop().unwrap()), "\"end_turn\"");
        all.iter().map(|l| tidy(l)).collect::<Vec<_>>()
    };
    let notice = |text: &str, command: &str, how: &str| meta(&chunk("agent_message_chunk", text), &format!("\"notice\":{{\"command\":\"{command}\",\"result\":\"{how}\"}}"));
    assert_eq!(run(&mut e, "/compact"), [notice("没有可压缩的内容", "compact", "nothing_to_compact")]);
    assert_eq!(run(&mut e, "/clear"), [notice("上下文为空", "clear", "nothing_to_clear")]);
    let all = e.turn(&id, "你好");
    let used = all.last().unwrap();
    let session = |u: &str, key: &str| at(u, &["_meta", "litemiyu", "session", key]).to_owned();
    assert_eq!((session(used, "cost"), session(used, "parts")), ("\"$0.0101\"".into(), "[\"Σ4k(C0%)\",\"$0.0101\"]".into()));
    let context = at(used, &["_meta", "litemiyu", "session", "context"]);
    let line: u64 = at(context, &["compactionLine"]).parse().unwrap();
    assert!((50..100).contains(&line) && context.starts_with("{\"used\":4010,\"window\":200000,\"default\":200000,\"set\":null,") && context.ends_with("\"state\":null}"), "{context}");
    let all = run(&mut e, "/compact 只留结论");
    let (folds, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|l| l.contains("compaction_update"));
    let [busy, last] = &rest[..] else { panic!("{rest:?}") };
    assert_eq!(at(busy, &["_meta", "litemiyu", "session", "context", "state"]), "\"compacting\"");
    let what = at(last, &["_meta", "litemiyu", "notice"]);
    let sizes = what.strip_prefix("{\"command\":\"compact\",\"result\":\"compacted\",").and_then(|w| w.strip_suffix('}')).unwrap();
    assert!(sizes.starts_with("\"before\":4") && last.contains("上下文已压缩："), "{last}");
    let which = at(&folds[0], &["compactionId"]).to_owned();
    let fold = |id: &str, status: &str, more: &str| meta(&update("compaction_update", &format!("\"compactionId\":{id},\"status\":\"{status}\"")), &format!("\"trigger\":\"manual\"{more}"));
    let two = |id: &str| [fold(id, "in_progress", ""), fold(id, "completed", &format!(",{sizes},\"prepared\":false"))];
    assert_eq!(folds, two(&which));
    let used = e.through("usage_update").pop().unwrap();
    assert!(used.contains("\"compactions\":1,"), "{used}");
    assert_eq!(run(&mut e, "/clear"), [notice("上下文已清空", "clear", "cleared")]);
    let used = e.through("usage_update").pop().unwrap();
    assert!(used.contains("\"compactions\":2,") && used.contains("\"context\":{\"used\":0,"), "{used}");
    let (_, all, _) = e.reload(&id);
    let all: Vec<_> = all.iter().map(|l| tidy(l)).collect();
    let which = at(&all[3], &["compactionId"]).to_owned();
    assert_eq!((&all[3..5], &all[5..]), (&two(&which)[..], &[last.clone(), notice("上下文已清空", "clear", "cleared")][..]));
}

/// 核心自己开的一轮里说的一句，等那一轮完了自己开一轮，自己答；等着的时候收回来，那一轮不受影响。那一轮出了错，也说是什么错。
#[test]
fn what_is_said_during_a_turn_of_its_own_gets_a_turn_of_its_own() {
    let go = Arc::new(AtomicBool::new(false));
    let held = go.clone();
    let fake = serve_held(move || wait("放行", || held.load(Ordering::Relaxed)), |req, n| {
        let all = String::from_utf8_lossy(req);
        let last = &all[all.rfind("\"role\":\"").unwrap()..];
        match () {
            _ if last.contains("command-ended") && all.contains("出错") => Reply::whole(b"HTTP/1.1 401 X\r\nContent-Length: 2\r\n\r\nno".to_vec()),
            _ if last.contains("command-ended") => half(r#"{"content":"它自己说的"}"#),
            _ => model(req, n + 9),
        }
    });
    for how in ["说一句", "收回来", "出错", "断开"] {
        go.store(false, Ordering::Relaxed);
        let mut e = Editor::phone("phone-own", &fake, "");
        let id = e.open();
        e.any();
        e.turn(&id, &["后台做，", how].concat());
        std::fs::write(e.dir.join("work/go"), "").unwrap();
        assert!(e.any().contains("session/jobs"));
        assert!(e.any().contains("\"state\":\"started\",\"turn\":6,"));
        if how == "出错" {
            let all: Vec<_> = e.through("\"turn\":{\"parts\"").iter().map(|l| tidy(l)).collect();
            assert_eq!(all[0], "_litemiyu/session/woke {\"state\":\"ended\",\"turn\":6,\"stopReason\":\"error\",\"error\":{\"message\":\"密钥无效：HTTP 401: no\",\"data\":{\"class\":\"auth\"}}}");
            assert!(all[1].contains("\"turn\":{\"parts\":[],"), "{all:?}");
            continue;
        }
        assert!(e.any().contains("它自己说的"));
        let n = e.say(&id, "第二句");
        // 一次只排一句。
        let (_, line) = e.call("session/prompt", &format!("{{\"sessionId\":{id},\"prompt\":[{}]}}", text("第三句")));
        assert_eq!(code(&line), "-32600", "{line}");
        if how == "断开" {
            // 那一轮还停在那里：排着的不发，当场退出。
            e.to = None;
            assert_eq!(e.left(), Some(0));
            assert!(e.through(&format!("\"id\":{n},")).pop().unwrap().ends_with("\"result\":{\"stopReason\":\"cancelled\"}}"));
            assert!(!fake.texts().last().unwrap().contains("第二句"));
            continue;
        }
        if how == "收回来" {
            e.send(format!("{{\"method\":\"$/cancel_request\",\"params\":{{\"requestId\":{n}}}}}\n").as_bytes());
            assert!(e.any().ends_with(&format!("\"id\":{n},\"result\":{{\"stopReason\":\"cancelled\"}}}}")));
        }
        go.store(true, Ordering::Relaxed);
        let all: Vec<_> = e.through("\"turn\":{\"parts\"").iter().map(|l| tidy(l)).collect();
        assert_eq!(all[0], "_litemiyu/session/woke {\"state\":\"ended\",\"turn\":6,\"stopReason\":\"end_turn\"}");
        if how == "说一句" {
            let all = e.through("\"turn\":{\"parts\"");
            assert_eq!((tidy(&all[0]), at(&all[1], &["id"]), all.len()), (chunk("agent_message_chunk", "好😀"), &*n.to_string(), 3), "{all:?}");
            assert!(all[1].contains("\"turn\":9}"), "{all:?}");
        }
    }
    go.store(true, Ordering::Relaxed);
}

/// 停下来的一轮：准备着的步骤、等着的重试都有个了结；明细只写已中断。答案里没有这一轮的不写轮号。
#[test]
fn a_stopped_turn_leaves_nothing_open() {
    let fake = serve_held(|| std::thread::sleep(Duration::from_secs(2)), |req, _| {
        let all = String::from_utf8_lossy(req);
        if !all.contains("做") {
            return Reply::whole(b"HTTP/1.1 429 X\r\nContent-Length: 2\r\nRetry-After: 9\r\n\r\nno".to_vec());
        }
        half(r#"{"tool_calls":[{"index":0,"id":"c0","function":{"name":"shell","arguments":"{\"comm"}}]}"#)
    });
    let mut e = Editor::phone("phone-stop", &fake, "");
    let id = e.open();
    e.any();
    for (text, mark) in [("重试", "\"state\":\"waiting\""), ("做", "\"status\":\"pending\"")] {
        e.say(&id, text);
        let first = e.through(mark).pop().unwrap();
        assert!(text == "做" || first.contains("\"class\":\"rate_limited\",\"status\":429,"), "{first}");
        e.send(format!("{{\"method\":\"session/cancel\",\"params\":{{\"sessionId\":{id}}}}}\n").as_bytes());
        let all: Vec<_> = e.through("\"turn\":{\"parts\"").iter().map(|l| tidy(l)).collect();
        let gone = if text == "做" { meta(&done(at(&first, &["params", "update", "toolCallId"]).trim_matches('"'), "failed", ""), "\"preparing\":false,\"discarded\":true") } else { "_litemiyu/session/retry {\"state\":\"gave_up\"}".into() };
        assert_eq!(all[0], gone);
        assert!(all[1].contains("\"stopReason\":\"cancelled\",\"_meta\":{\"litemiyu\":{\"turn\":"), "{all:?}");
        assert!(all[2].contains("\"turn\":{\"parts\":[\"已中断\"],"), "{all:?}");
    }
    let (_, all, _) = e.reload(&id);
    assert_eq!(all.iter().filter(|l| l.contains("\"turn\":{\"parts\":[\"已中断\"],")).count(), 2, "{all:?}");
}

/// 步骤准备到一半断了的，先收回，再说在重试。
#[test]
fn a_step_that_broke_off_is_taken_back() {
    let fake = serve(|req, n| {
        let part = half(r#"{"tool_calls":[{"index":0,"id":"c0","function":{"name":"shell","arguments":"{\"comm"}}]}"#);
        if n == 0 { Reply { parts: part.parts[..1].to_vec(), ..part } } else { model(req, n) }
    });
    let mut e = Editor::phone("phone-broke", &fake, "");
    let id = e.open();
    e.any();
    let all = e.turn(&id, "你好");
    assert!(all[0].contains("\"preparing\":true") && all[1].contains("\"discarded\":true"), "{all:#?}");
    assert!(all[2].contains("\"state\":\"waiting\"") && all[3].contains("\"state\":\"resumed\""), "{all:#?}");
}

/// 自己压的写着是自己压的；停下来等过的、提前写好的分得开。
#[test]
fn a_compaction_of_its_own_says_so() {
    // 过了线、还装得下的先在旁边写，下一句换上；装不下的停下来等。
    for (window, prepared) in [("40000", true), ("20000", false)] {
        let used = if prepared { 33_000 } else { 17_000 };
        let fake = serve(move |req, n| if String::from_utf8_lossy(req).contains("<summary>") { model(req, n) } else { costs(&"很长的回答。".repeat(2000), used) });
        let mut e = Editor::phone("phone-auto", &fake, &["[providers.p.models.m]\nwindow = ", window, "\n[compaction]\ntail_tokens = 1\n"].concat());
        let id = e.open();
        let mut all = Vec::new();
        for text in ["头一句", "第二句", "第三句", "第四句"] {
            all.extend(e.turn(&id, text));
            // 没有事的时候提前写。
            std::thread::sleep(Duration::from_millis(300));
        }
        let folds: Vec<_> = all.iter().filter(|l| l.contains("compaction_update")).collect();
        assert!(folds.iter().all(|l| l.contains("\"trigger\":\"auto\"")), "{folds:#?}");
        assert!(folds.iter().any(|l| l.contains("\"completed\"") && l.contains(&format!("\"prepared\":{prepared}"))), "{window} {folds:#?}");
        assert_eq!(folds.iter().any(|l| l.contains("in_progress")), !prepared, "{folds:#?}");
    }
}

/// 核心自己开的一轮里又有别的回报到了：还是这一轮，不再说一遍。
#[test]
fn a_turn_of_its_own_is_told_once() {
    let go = Arc::new(AtomicBool::new(false));
    let held = go.clone();
    let fake = serve_held(move || wait("放行", || held.load(Ordering::Relaxed)), |req, n| {
        let all = String::from_utf8_lossy(req);
        let last = &all[all.rfind("\"role\":\"").unwrap()..];
        match () {
            _ if last.contains("command-ended") => half(r#"{"content":"它自己说的","tool_calls":[{"index":0,"id":"c9","function":{"name":"shell","arguments":"{\"command\":\"true\"}"}}]}"#),
            _ if last.contains("两条") => runs(&[("shell", BACK), ("shell", &BACK.replace(" go ", " go2 "))]),
            _ => model(req, n + 9),
        }
    });
    let mut e = Editor::phone("phone-once", &fake, "");
    let id = e.open();
    e.any();
    e.turn(&id, "两条");
    std::fs::write(e.dir.join("work/go"), "").unwrap();
    let mut all = e.through("它自己说的");
    std::fs::write(e.dir.join("work/go2"), "").unwrap();
    all.extend(e.through("\"changed\":\"j2\""));
    go.store(true, Ordering::Relaxed);
    all.extend(e.through("\"turn\":{\"parts\""));
    let woke: Vec<_> = all.iter().filter(|l| l.contains("session/woke")).map(|l| tidy(l)).collect();
    assert!(all.iter().filter(|l| l.contains("它自己说的")).count() == 2, "第二条是这一轮里到的：{all:#?}");
    assert!(woke.len() == 2 && woke[0].contains("\"started\"") && woke[1].contains("\"ended\""), "{woke:#?}");
}

/// 出错的一轮：错在回答里带着轮号，明细里没有字；重新载入，那一轮写着是什么错。
#[test]
fn a_failed_turn_has_its_number_and_keeps_its_error() {
    let fake = serve(|_, _| Reply::whole(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 31\r\n\r\n{\"error\":{\"message\":\"bad key\"}}".to_vec()));
    let mut e = Editor::phone("phone-fail", &fake, "");
    let id = e.open();
    e.any();
    let all = e.turn(&id, "你好");
    assert_eq!(at(&all[0], &["error", "data"]), "{\"class\":\"auth\",\"_meta\":{\"litemiyu\":{\"turn\":1}}}");
    let turn = |u: &str| at(u, &["_meta", "litemiyu", "turn"]).to_owned();
    assert!(turn(&all[1]).starts_with("{\"parts\":[],"));
    let (_, all, _) = e.reload(&id);
    let last = turn(&tidy(all.last().unwrap()));
    assert!(last.starts_with("{\"parts\":[],") && last.ends_with("\"error\":{\"message\":\"密钥无效：HTTP 401: bad key\",\"data\":{\"class\":\"auth\"}}}"), "{last}");
}

/// 图重放成它在哪，一张一块；字里原来填着的名字不在了。少了设置的、配置写错的，说的是缺什么，不叫人去运行手机上没有的程序。
#[test]
fn pictures_come_back_as_links_and_what_is_missing_is_named() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-pic", &fake, "不对的 = 1\n");
    let id = e.open();
    let (odd, used) = (tidy(&e.any()), e.any());
    assert!(odd.starts_with("_litemiyu/session/notice {\"key\":\"core/config/ignored\",\"text\":\"") && odd.contains("不对的") && used.contains("usage_update"), "{odd} {used}");
    let shot = png(3, 2, 200);
    let n = e.ask("session/prompt", &format!("{{\"sessionId\":{id},\"prompt\":[{},{}]}}", text("看这张"), image(&raw(&shot))));
    e.through(&format!("\"id\":{n},"));
    let (mut e, all, _) = e.reload(&id);
    assert_eq!(tidy(&all[0]), meta(&chunk("user_message_chunk", "看这张"), "\"turn\":1"));
    let link = at(&all[1], &["params", "update", "content"]);
    let path = at(link, &["uri"]).trim_matches('"').strip_prefix("file://").unwrap();
    assert_eq!(std::fs::read(path).unwrap(), shot);
    assert!(link.starts_with("{\"type\":\"resource_link\",") && link.ends_with(",\"mimeType\":\"image/png\",\"size\":200}") && all[1].ends_with(",\"_meta\":{\"litemiyu\":{\"turn\":1}}}}}"), "{link}");
    for (config, want) in [("models.chat = \"p/m\"\n", "未设置供应商 p 的接口地址"), ("", "未设置模型")] {
        std::fs::write(e.dir.join("home/config/config.toml"), config).unwrap();
        let id = if config.is_empty() { e.open() } else { id.clone() };
        let n = e.say(&id, "再来");
        let line = e.through(&format!("\"id\":{n},")).pop().unwrap();
        assert_eq!((at(&line, &["error", "message"]), at(&line, &["error", "data", "class"])), (&*quoted(want), "\"no_model\""));
    }
}

/// 别处来的几种话各写成正文里的那一行；连着的几条并成一条，一轮里半路上到的另有记号。没有结束的一轮算被打断。
#[test]
fn everything_that_starts_a_turn_is_told_apart() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-why", &fake, "");
    let id = e.open();
    e.any();
    e.turn(&id, "你好");
    let peer = "0198c9a0-0000-7000-8000-00aabbccddee";
    let row = |text: &str, more: &str| format!("{{\"k\":\"user\",\"text\":{},{more},\"at\":9000}}\n", quoted(text));
    let answer = "{\"k\":\"assistant\",\"text\":\"好\",\"at\":9001}\n";
    let end = "{\"k\":\"end\",\"reason\":\"completed\",\"at\":9002}\n";
    let timer = |id: &str, said: &str, more: &str| row(&format!("<scheduled-task id=\"{id}\">\n{said}\n</scheduled-task>\n"), &format!("\"woke\":\"{id}\"{more}"));
    let rows = [
        timer("t1", "看看\n进度😀", ""),
        row("<session-message from=\"bbccddee\">\n在吗\n</session-message>\n", &format!("\"from\":\"{peer}\",\"title\":\"改「接口」\"")),
        answer.into(),
        row("<subagent-message job=\"j3\" title=\"查测试\">\n有个问题\n</subagent-message>\n", &format!("\"from\":\"{peer}\",\"title\":\"查测试\"")),
        answer.into(),
        end.into(),
        row("<subagent-report>\n查完了\n</subagent-report>\n", "\"job\":\"j3\",\"title\":\"查测试\",\"report\":\"done\",\"agent\":true,\"session\":\"子\",\"ms\":81234"),
        answer.into(),
        end.into(),
        // 退出以后接着做的是同一轮，明细只在最后写一次。
        "{\"k\":\"user\",\"text\":\"长的\",\"at\":9000}\n".into(),
        answer.into(),
        "{\"k\":\"end\",\"reason\":\"restarted\",\"at\":9001}\n".into(),
        "{\"k\":\"user\",\"text\":\"接着做\",\"at\":9001}\n".into(),
        answer.into(),
        end.into(),
        timer("t2", "再看", ",\"pace\":\"fixed\""),
    ];
    e.to = None;
    e.left();
    let log = e.dir.join("home/data/sessions").join(id.trim_matches('"')).join("log.jsonl");
    let first = std::fs::read_to_string(&log).unwrap().lines().count();
    std::fs::OpenOptions::new().append(true).open(&log).unwrap().write_all(rows.concat().as_bytes()).unwrap();
    let (_, all, _) = e.reload(&id);
    let user: Vec<_> = all.iter().filter(|l| l.contains("user_message_chunk")).skip(1).map(|l| tidy(l)).collect();
    let cause = |kind: &str, job: &str, title: &str, line: &str, more: &str| format!("{{\"kind\":\"{kind}\",\"job\":\"{job}\",\"title\":{},\"line\":{}{more}}}", quoted(title), quoted(line));
    let (sent, line) = (format!(",\"session\":\"{peer}\""), |of: &str| at(of, &["_meta", "litemiyu", "woke", "causes"]).to_owned());
    let told: Vec<_> = user.iter().map(|u| (line(u), u.contains("\"inTurn\":true"), at(u, &["_meta", "litemiyu", "turn"]).parse::<usize>().unwrap() - first)).collect();
    let want = [
        (format!("[{},{}]", cause("timer", "t1", "看看 进度😀", "定时触发 · 看看 进度😀", ""), cause("session", "", "改「接口」", "会话 bbccddee 发来：在吗", &sent)), false, 1),
        (format!("[{}]", cause("message", "j3", "查测试", "子代理 j3 发来：有个问题", "")), true, 1),
        (format!("[{}]", cause("agent", "j3", "查测试", "子代理完成 · 查测试 · 1m 21s", "")), false, 7),
        (String::new(), false, 10),
        (String::new(), false, 10),
        (format!("[{}]", cause("timer", "t2", "再看", "循环 · 再看", "")), false, 16),
    ];
    assert_eq!(told, want);
    assert_eq!(all.iter().filter(|l| l.contains("\"turn\":{\"parts\"")).count(), 5);
    assert!(all.last().unwrap().contains("\"turn\":{\"parts\":[\"已中断\"],\"startedAt\""), "{all:?}");
}

#[path = "phone/looping_tests.rs"]
mod looping;
#[path = "phone/agents_tests.rs"]
mod agents;
#[path = "phone/presets_tests.rs"]
mod presets;
#[path = "phone/session_tests.rs"]
mod session;
#[path = "phone/shelf_tests.rs"]
mod shelf;

/// 换了模型，窗口、占用当场照新的报；换成同一个、只换强度的不报。同一个程序里再载入几次，每次都报会话的累计，和上一次一样也报。
#[test]
fn the_usage_follows_the_model_and_every_load() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-usage", &fake, "[providers.p.models.m]\nwindow = 200000\nreasoning = [\"low\", \"high\"]\n[providers.p.models.n]\nwindow = 80000\nadded = true\n");
    let id = e.open();
    e.turn(&id, "你好😀");
    let set = |e: &mut Editor, what: &str, value: &str| {
        let (before, answer) = e.asks("session/set_config_option", &format!("{{\"sessionId\":{id},\"configId\":\"{what}\",\"value\":\"{value}\"}}"));
        assert!(before.is_empty() && answer.contains("configOptions"), "{before:?} {answer}");
    };
    let told = |e: &Editor| {
        let line = e.any();
        let of = |key: &[&str]| at(&line, &[&["params", "update"], key].concat()).to_owned();
        assert_eq!(of(&["sessionUpdate"]), "\"usage_update\"", "{line}");
        let own = |key: &[&str]| of(&[&["_meta", "litemiyu", "session"], key].concat());
        assert_eq!((own(&["context", "window"]), own(&["total"])), (of(&["size"]), "1010".into()), "{line}");
        of(&["size"])
    };
    for (model, window) in [("p/n", "80000"), ("p/m", "200000"), ("p/n", "80000")] {
        set(&mut e, "model", model);
        assert_eq!(told(&e), window);
    }
    // 后面紧跟着的就是下一句的回答，中间没有别的。
    set(&mut e, "model", "p/n");
    set(&mut e, "model", "p/n");
    set(&mut e, "model", "p/m");
    assert_eq!(told(&e), "200000");
    set(&mut e, "effort", "high");
    set(&mut e, "effort", "low");
    for _ in 0..3 {
        let n = e.ask("session/load", &e.of(&id));
        e.through(&format!("\"id\":{n},"));
        assert_eq!(told(&e), "200000");
    }
}
#[path = "phone/waits_tests.rs"]
mod waits;
