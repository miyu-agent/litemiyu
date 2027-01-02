use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use super::*;
use crate::base::fsx::test_dir;
use crate::base::opt::Back;
use crate::testkit::{BASH, CLOCK, Fake, Reply as Canned, body_of, legal, serve, serve_held, sse, wait_for};

#[path = "active_tests.rs"]
mod active;
#[path = "aide_tests.rs"]
mod aide;
#[path = "bang_tests.rs"]
mod bang;
#[path = "blind_tests.rs"]
mod blind;
#[path = "compact_tests.rs"]
mod compact;
#[path = "driver_tests.rs"]
mod driver;
#[path = "erase_tests.rs"]
mod erase;
#[path = "fold_tests.rs"]
mod auto;
#[path = "fork_tests.rs"]
mod fork;
#[path = "handover_tests.rs"]
mod handover;
#[path = "jobs_tests.rs"]
mod jobs;
#[path = "kids_tests.rs"]
mod kids;
#[path = "loop_tests.rs"]
mod loops;
#[path = "mail_tests.rs"]
mod mail;
#[path = "wake_tests.rs"]
mod wake;
#[path = "watch_tests.rs"]
mod watch;
#[path = "wait_tests.rs"]
mod wait;
#[path = "known_tests.rs"]
mod known;
#[path = "memo_tests.rs"]
mod memo;
#[path = "meta_tests.rs"]
mod meta;
#[path = "keep_tests.rs"]
mod keep;
#[path = "place_tests.rs"]
mod place;
#[path = "names_tests.rs"]
mod names;
#[path = "trust_tests.rs"]
mod trust;
#[path = "old_tests.rs"]
mod old;
#[path = "pick_tests.rs"]
mod pick;
#[path = "preset_tests.rs"]
mod presets;
#[path = "reply_tests.rs"]
mod reply;
#[path = "resume_tests.rs"]
mod resume;
#[path = "retry_tests.rs"]
mod retry;
#[path = "sight_tests.rs"]
mod sight;
#[path = "spill_tests.rs"]
mod spill;
#[path = "undo_tests.rs"]
mod undo;

/// 交回来的几条接成一句再比：测试里多半只有一条，或者都是话。
trait Flat {
    fn one(self) -> Said;
    fn flat(self) -> String;
}

impl Flat for Vec<Said> {
    fn one(self) -> Said {
        joined(self)
    }

    fn flat(self) -> String {
        self.one().text
    }
}

const WATCHDOG: u32 = 0x7F00_0001;

struct Rig {
    core: Core,
    lp: Loop,
    seen: Vec<String>,
    dir: PathBuf,
    _back: Back,
    _one: MutexGuard<'static, ()>,
}

fn show(s: SessionId, u: &Update) -> String {
    let o = |v: &Option<&str>| v.map_or(String::from("-"), |t| format!("{t:?}"));
    let body = match u {
        Update::UserMessageChunk { text } => format!("user {text:?}"),
        Update::AgentMessageChunk { text } => format!("text {text:?}"),
        Update::AgentThoughtChunk { text } => format!("thought {text:?}"),
        Update::ToolCall { id, name, title, kind, raw_input } => format!("call {id} {name} {title:?} {kind:?} {raw_input:?}"),
        Update::ToolCallUpdate { id, status, title, raw_input, delta, text } => {
            format!("upd {id} {status:?} title={} raw={} delta={} text={}", o(title), o(raw_input), o(delta), o(text))
        }
        Update::Summary => "summary".into(),
        Update::UsageUpdate { used, size } => format!("usage {used}/{size}"),
        Update::Compacted { line, before, after } => format!("compacted {line} {before} {after}"),
        Update::JobUpdate { job, over } => format!("job j{job} {over}"),
        Update::TurnEnd { stop, error } => format!("end {stop:?} {}", o(error)),
        Update::TurnMeta { model, usage: u, .. } => {
            let cost = if u.cost.n > 0 { format!(" 花了 {} {:?}", u.cost.n, u.cost.unit) } else { String::new() };
            format!("meta {model} {} {} {}{cost}", u.input, u.output, u.cache_read)
        }
        Update::Retry { attempt, limit, wait_ms, message } => format!("retry {attempt}/{limit} {wait_ms} {message:?}"),
        Update::Unseen { message } => format!("unseen {message:?}"),
    };
    format!("{} {body}", s.0)
}

/// 记下一条更新。回答、思考、调用参数是到一截报一截的，一截多长跟着网络上怎么分块走：挨着的同一种并成一条再比。
fn note(seen: &mut Vec<String>, line: String) {
    // 能并的那几种：引号里面的内容从哪到哪。
    let span = |x: &str| {
        let chunk = [" text \"", " thought \""].iter().find_map(|k| x.find(k).filter(|&at| x[..at].bytes().all(|c| c.is_ascii_digit())).map(|at| (at + k.len(), x.len() - 1)));
        const DELTA: &str = " InProgress title=- raw=- delta=\"";
        let delta = x.find(DELTA).filter(|_| x.ends_with("\" text=-")).map(|at| (at + DELTA.len(), x.len() - 8));
        chunk.or(delta)
    };
    if let (Some(last), Some(b)) = (seen.last_mut(), span(&line)) {
        if let Some(a) = span(last).filter(|a| last[..a.0] == line[..b.0]) {
            let tail = last[a.1..].to_owned();
            last.truncate(a.1);
            last.push_str(&line[b.0..b.1]);
            last.push_str(&tail);
            return;
        }
    }
    seen.push(line);
}

/// 照 `dir` 里的文件重新读一遍配置，同 [`Core::reload`]。
fn read_again(core: &mut Core, dir: &Path) {
    let c = super::conf::read(&mut || Conf::place(dir), String::new(), Some(&mut core.conf.writing), &mut |_, _, _| Err(crate::base::opt::Why::Unknown));
    core.renew(Conf { data: dir.join("data"), ..c });
}

fn rig(name: &str, fake: &Fake, vision: bool) -> Rig {
    let one = ev::ONE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = test_dir(name);
    let conf = Conf { route: Route::to(fake.url(), "供应商/模型", "high", "sk-测试").into(), data: dir.join("data"), ..Conf::default() };
    opt::VISION.set(vision as u32);
    // 比平常的测试写得出来的都长：放不下的会先压。
    opt::CONTEXT.set(100_000);
    // 假服务报的用量是随手写的：要自动压缩的测试自己定这条线。
    (opt::LINE.set(0), opt::SPARE_TOKENS.set(0), opt::HISTORY.set(0));
    // 测试里的会话都很短，省下几成没有意义：能短就压。要测它的自己写。
    opt::LEAST.set(0);
    opt::DONE_WAIT_MS.set(300);
    let mut lp = Loop::new();
    assert!(lp.signals(&[sys::SIGCHLD]));
    std::fs::create_dir_all(dir.join("work")).unwrap();
    Rig { core: Core::with(conf), lp, seen: Vec::new(), dir, _back: Back, _one: one }
}

impl Rig {
    fn new_session(&mut self) -> SessionId {
        let cwd = self.dir.join("work");
        self.core.new_session(&cwd).unwrap()
    }

    /// 等着送的几句，中间隔一个空行。
    fn waiting(&self, s: SessionId) -> String {
        self.core.waiting(s).iter().map(|w| &*w.text).collect::<Vec<_>>().join("\n\n")
    }

    /// 转事件循环，直到 `done` 说够了。十五秒没完算卡住。
    fn pump(&mut self, mut done: impl FnMut(&[String]) -> bool) {
        self.spin(|_, seen| done(seen));
        // 说够了的时候最后几行、`meta.json` 可能还没写完，测试接下来要看文件。
        disk::wait();
    }

    /// 同 [`Rig::pump`]，不等写盘线程：测试把它弄停了的时候用。
    fn spin(&mut self, mut done: impl FnMut(&Core, &[String]) -> bool) {
        self.lp.timer(60_000, WATCHDOG);
        let mut events = Vec::new();
        while !done(&self.core, &self.seen) {
            events.clear();
            self.lp.wait(&mut events);
            // 接信号的管道整个进程只有一根：别的测试起的进程退出、写盘线程办完了事，也会叫醒这个循环；信号打断的那一下没有事件。
            // 数叫醒次数的都不算。
            self.lp.wakes -= events.iter().all(|e| e.token & KIND == ev::SIGNAL) as u64;
            for &e in &events {
                assert!(e.token != WATCHDOG, "卡住了，到这里为止：{:#?}", self.seen);
                let seen = &mut self.seen;
                self.core.on_event(e, &mut self.lp, &mut |s, u| note(seen, show(s, u)));
            }
        }
        self.lp.timer_del(WATCHDOG);
    }

    /// 打断当场就停，不等网络，也不等时间：晚一毫秒的那一下轮到的时候，已经停了。停的时候自己卡住的，那一下跟着晚，比先后看不出来：
    /// 另有一个宽的上限。
    fn stops_at_once(&mut self, s: SessionId) {
        let (n, t0) = (self.turns_ended() + 1, fmt::mono_ms());
        self.core.cancel(s, &mut self.lp);
        self.lp.timer(1, TICK);
        let mut events = Vec::new();
        while self.lp.armed(TICK) {
            events.clear();
            self.lp.wait(&mut events);
            events.iter().for_each(|&e| self.core.on_event(e, &mut self.lp, &mut |s, u| note(&mut self.seen, show(s, u))));
        }
        assert_eq!((self.turns_ended(), self.seen.last().unwrap()), (n, &format!("{} end Cancelled -", s.0)));
        assert!(fmt::mono_ms() - t0 < 2000);
        disk::wait();
    }

    fn ends(&self, s: SessionId) -> usize {
        let p = format!("{} end ", s.0);
        self.seen.iter().filter(|l| l.starts_with(&p)).count()
    }

    fn log_lines(&self, s: SessionId) -> Vec<String> {
        let log = self.core.log(s);
        (0..log.len()).map(|i| String::from_utf8_lossy(&log.line(i)).into_owned()).collect()
    }
}

fn field(line: &str, path: &[&str]) -> String {
    let mut out = String::new();
    match json::get(line, path) {
        Some(v) if v.0.starts_with('"') => {
            v.unescape_into(&mut out);
        }
        Some(v) => out.push_str(v.0),
        None => out.push_str("<none>"),
    }
    out
}

fn kinds(lines: &[String]) -> Vec<String> {
    lines.iter().map(|l| field(l, &["k"])).collect()
}

fn text_reply(text: &str) -> Vec<u8> {
    let delta = format!(r#"{{"choices":[{{"delta":{{"content":{}}}}}]}}"#, quote(text));
    sse(&[&delta, r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#, r#"{"choices":[],"usage":{"prompt_tokens":50,"completion_tokens":5,"prompt_cache_hit_tokens":40}}"#, "[DONE]"])
}

/// 同 [`text_reply`]，答以前想了很久。压缩时思考不留：几句短话的会话，没有这个就压不短，不会压。
fn pondered(text: &str) -> Vec<u8> {
    let thought = format!(r#"{{"choices":[{{"delta":{{"reasoning_content":"{}"}}}}]}}"#, "想一想😀".repeat(300));
    let (head, body) = (sse(&[&thought]), String::from_utf8(text_reply(text)).unwrap());
    let head = String::from_utf8(head).unwrap();
    (head.strip_suffix("0\r\n\r\n").unwrap().to_owned() + body.split_once("\r\n\r\n").unwrap().1).into_bytes()
}

fn quote(s: &str) -> String {
    let mut v = Vec::new();
    json::esc(s, &mut v);
    String::from_utf8(v).unwrap()
}

/// 一次带调用的回答：参数分三段流过来。
fn call_reply(calls: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut events = vec![r#"{"choices":[{"delta":{"role":"assistant","reasoning_content":"先想想😀"}}]}"#.to_owned()];
    for (i, (id, name, args)) in calls.iter().enumerate() {
        events.push(format!(r#"{{"choices":[{{"delta":{{"tool_calls":[{{"index":{i},"id":"{id}","type":"function","function":{{"name":"{name}","arguments":""}}}}]}}}}]}}"#));
        let cut = args.char_indices().nth(args.chars().count() / 2).map_or(0, |c| c.0);
        for part in [&args[..cut], &args[cut..]] {
            events.push(format!(r#"{{"choices":[{{"delta":{{"tool_calls":[{{"index":{i},"function":{{"arguments":{}}}}}]}}}}]}}"#, quote(part)));
        }
    }
    events.push(r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":100,"completion_tokens":20}}"#.into());
    events.push("[DONE]".into());
    sse(&events.iter().map(String::as_str).collect::<Vec<_>>())
}

/// 一条 user 消息里人说的话：去掉前面的几样事实和教学。
fn spoken(said: &str) -> &str {
    let said = said.rsplit("\"/>\n").next().unwrap();
    said.rsplit(" --help`.\n").next().unwrap()
}

/// 不留在硬盘上的会话告诉 AI 的那个文件里有什么。照路径开不了的，从手里的那一份读。
fn kept(path: &str) -> String {
    if let Some(file) = fsx::held(path.as_ref()).filter(|_| fsx::sealed(path)) {
        return std::io::read_to_string(fsx::ByPlace(file, 0)).unwrap();
    }
    std::fs::read_to_string(path).unwrap()
}

fn shell_args(command: &str, extra: &str) -> String {
    format!(r#"{{"command":{},"description":"跑一下😀"{extra}}}"#, quote(command))
}

/// 会话的目录中途没有了：发现的那一条不运行，同一条回答里后面的也不运行（后台的也是），目录只新建、不往里写；模型知道以后再调就运行。
#[test]
fn commands_wait_until_the_model_knows_that_the_directory_was_gone() {
    let args = ["echo 前 >> 甲", "rm -rf ../别处", "echo 后 >> 甲; cat 甲"].map(|c| shell_args(c, ""));
    let bg = shell_args("echo 后台 >> 甲", ",\"run_in_background\":true");
    let fake = serve(move |_, n| {
        Canned::whole(match n {
            0 => call_reply(&[("z", "shell", "[1]"), ("a", "shell", &args[0]), ("b", "shell", &args[1]), ("c", "shell", &bg)]),
            1 => call_reply(&[("d", "shell", &args[2])]),
            _ => text_reply("好了，结尾是表情😀"),
        })
    });
    let mut r = rig("s-gone", &fake, false);
    let s = r.new_session();
    let (work, other) = (r.dir.join("work"), r.dir.join("别处"));
    std::fs::create_dir_all(&other).unwrap();
    std::fs::remove_dir_all(&work).unwrap();
    r.core.prompt(s, "跑几条😀", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.starts_with("0 end")));
    let said: Vec<String> = r.log_lines(s).iter().filter(|l| l.starts_with(r#"{"k":"tool""#)).map(|l| field(l, &["output"])).collect();
    // 参数写坏了的照样说参数，不去新建。
    assert!(said[0].contains("not a JSON object"), "{}", said[0]);
    let said = &said[1..];
    assert_eq!((said.len(), &said[1], &said[2]), (4, &said[0], &said[0]));
    assert!(said[0].starts_with(&format!("Not run: the working directory {} no longer exists.", work.display())), "{}", said[0]);
    assert!(said[3].starts_with("后\n"), "{}", said[3]);
    assert!(other.is_dir() && !r.core.busy(s));
}

#[test]
fn a_turn_with_a_tool_call_emits_updates_and_writes_the_log() {
    let args = shell_args("printf '中文输出😀\\n'; echo $TESTHOST_EFFORT >&2", "");
    let a2 = args.clone();
    let fake = serve(move |_, n| Canned::pieces(&if n == 0 { call_reply(&[("call_1", "shell", &a2)]) } else { text_reply("好了，结尾是表情😀") }, 37));
    let mut r = rig("s-tool", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "跑个命令😀", &mut r.lp);
    assert!(r.core.busy(s));
    r.pump(|seen| seen.iter().any(|l| l.starts_with("0 end")));
    assert!(!r.core.busy(s));
    let want = vec![
        "0 thought \"先想想😀\"".to_owned(),
        "0 call 1/call_1 shell \"\" Execute \"\"".to_owned(),
        format!("0 upd 1/call_1 InProgress title=- raw=- delta={args:?} text=-"),
        "0 meta 供应商/模型 100 20 0".to_owned(),
        "0 usage 120/100000".to_owned(),
        format!("0 upd 1/call_1 InProgress title=\"跑一下😀\" raw={args:?} delta=- text=-"),
        "0 upd 1/call_1 InProgress title=- raw=- delta=- text=\"中文输出😀\\nhigh\\n\"".to_owned(),
        "0 upd 1/call_1 Completed title=- raw=- delta=- text=\"中文输出😀\\nhigh\\n\"".to_owned(),
        "0 text \"好了，结尾是表情😀\"".to_owned(),
        "0 meta 供应商/模型 50 5 40".to_owned(),
        "0 usage 55/100000".to_owned(),
        "0 end EndTurn -".to_owned(),
    ];
    // 命令的两次输出可能分两段读到：把连着的输出增量并起来再比。
    let mut got: Vec<String> = Vec::new();
    for l in &r.seen {
        let is_delta = |x: &str| x.starts_with("0 upd 1/call_1 InProgress title=- raw=- delta=- text=");
        if is_delta(l) && got.last().is_some_and(|p| is_delta(p)) {
            let prev = got.pop().unwrap();
            got.push(format!("{}{}", &prev[..prev.len() - 1], &l[l.find("text=\"").unwrap() + 6..]));
        } else {
            got.push(l.clone());
        }
    }
    assert_eq!(got, want);

    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "tool", "assistant", "end"]);
    assert!(lines.iter().all(|l| l.starts_with("{\"k\":\"") && json::valid(l)));
    let ctx = field(&lines[0], &["context"]);
    assert!(ctx.starts_with("The local machine runs ") && ctx.contains("\nYou run in TestHost ") && ctx.contains("<model provider=\"供应商\" name=\"模型\" effort=\"high\"/>\n"), "{ctx}");
    assert!(ctx.contains(&format!("cwd=\"{}\"/>\n<session id=\"{}\"/>\n", r.dir.join("work").display(), r.core.id(s))));
    assert_eq!(field(&lines[0], &["text"]), "跑个命令😀");
    assert_eq!(field(&lines[1], &["reasoning"]), "先想想😀");
    assert_eq!(field(&lines[1], &["calls", "0", "args"]), args);
    assert_eq!(field(&lines[1], &["usage", "input"]), "100");
    assert_eq!(field(&lines[1], &["model"]), "供应商/模型");
    assert_eq!((field(&lines[2], &["id"]), field(&lines[2], &["ok"]), field(&lines[2], &["output"])), ("call_1".into(), "true".into(), "中文输出😀\nhigh\n".into()));
    assert_eq!(field(&lines[3], &["text"]), "好了，结尾是表情😀");
    assert_eq!(field(&lines[3], &["usage", "cache_read"]), "40");
    assert_eq!(field(&lines[4], &["reason"]), "completed");

    // 发出去的两个请求：头、长度、内容。
    let reqs = fake.requests.lock().unwrap().clone();
    assert_eq!(reqs.len(), 2);
    let head = String::from_utf8_lossy(&reqs[0][..reqs[0].windows(4).position(|w| w == b"\r\n\r\n").unwrap()]).into_owned();
    assert!(head.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
    for h in ["Content-Type: application/json", "Accept: text/event-stream", "Authorization: Bearer sk-测试", concat!("User-Agent: testhost/", env!("CARGO_PKG_VERSION"))] {
        assert!(head.contains(&format!("\r\n{h}\r\n")), "{head}");
    }
    let bodies = fake.bodies();
    assert!(bodies.iter().all(|b| json::valid(b)));
    assert_eq!(field(&bodies[0], &["model"]), "供应商/模型");
    assert_eq!(field(&body_of(&reqs[0]), &["messages", "0", "content"]), format!("{ctx}跑个命令😀"));
    assert!(json::get(&bodies[0], &["messages", "1"]).is_none());
    assert_eq!(field(&bodies[0], &["stream"]), "true");
    // 思考强度写在请求体的最后；命令的环境里也有。
    assert!(bodies.iter().all(|b| b.ends_with(r#","stream":true,"stream_options":{"include_usage":true},"reasoning_effort":"high"}"#)), "{}", bodies[0]);
    assert_eq!(field(&bodies[1], &["messages", "1", "tool_calls", "0", "function", "arguments"]), args);
    assert_eq!(field(&bodies[1], &["messages", "1", "reasoning_content"]), "先想想😀");
    assert_eq!(field(&bodies[1], &["messages", "2", "content"]), "中文输出😀\nhigh\n");
    assert_eq!(field(&bodies[1], &["messages", "2", "tool_call_id"]), "call_1");
    // meta.json
    let meta = std::fs::read_to_string(r.dir.join("data/sessions").join(r.core.id(s)).join("meta.json")).unwrap();
    assert_eq!((field(&meta, &["turns"]), field(&meta, &["preview"])), ("1".into(), "跑个命令😀".into()));
}

#[test]
fn two_sessions_run_at_the_same_time() {
    // 甲跑一条要半秒的命令，乙只是说话；乙不等甲。甲的命令开始了（它要等自己的记录写进文件），乙那边才回话。
    static STARTED: AtomicBool = AtomicBool::new(false);
    let args = shell_args("sleep 0.5; echo 甲的输出", "");
    let fake = serve(move |req, _| {
        let body = String::from_utf8_lossy(req).into_owned();
        if body.contains("我是乙") {
            while !STARTED.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Canned { parts: text_reply("乙的回答😀").chunks(20).map(<[u8]>::to_vec).collect(), gap_ms: 2, hold: false }
        } else if body.contains("\"role\":\"tool\"") {
            Canned::whole(text_reply("甲做完了"))
        } else {
            Canned::whole(call_reply(&[("c1", "shell", &args)]))
        }
    });
    let mut r = rig("s-two", &fake, false);
    let (a, b) = (r.new_session(), r.new_session());
    r.core.prompt(a, "我是甲", &mut r.lp);
    r.core.prompt(b, "我是乙", &mut r.lp);
    r.pump(|seen| {
        STARTED.fetch_or(seen.iter().any(|l| l.contains("0 upd 1/c1 InProgress title=\"跑一下😀\"")), Ordering::SeqCst);
        seen.iter().filter(|l| l.contains(" end ")).count() == 2
    });
    let at = |needle: &str| r.seen.iter().position(|l| l.contains(needle)).unwrap_or_else(|| panic!("没有 {needle}: {:#?}", r.seen));
    // 乙的回合在甲的命令还跑着的时候就走完了。
    assert!(at("0 upd 1/c1 InProgress title=\"跑一下😀\"") < at("1 end EndTurn"));
    assert!(at("1 end EndTurn") < at("0 upd 1/c1 Completed"));
    assert!(at("0 upd 1/c1 Completed") < at("0 end EndTurn"));
    assert_eq!(kinds(&r.log_lines(a)), ["user", "assistant", "tool", "assistant", "end"]);
    assert_eq!(kinds(&r.log_lines(b)), ["user", "assistant", "end"]);
    assert_eq!(field(&r.log_lines(a)[2], &["output"]), "甲的输出\n");
    assert_eq!(field(&r.log_lines(b)[1], &["text"]), "乙的回答😀");
    assert_ne!(r.core.id(a), r.core.id(b));
}

#[test]
fn cancel_while_the_reply_is_streaming() {
    let fake = serve(|_, n| {
        if n == 0 {
            // 说了半句就停住不动。
            let mut resp = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
            resp.extend_from_slice("data: {\"choices\":[{\"delta\":{\"content\":\"说到一半😀\"}}]}\n\n".as_bytes());
            Canned { parts: vec![resp], gap_ms: 0, hold: true }
        } else {
            Canned::whole(text_reply("接着说"))
        }
    });
    let mut r = rig("s-cancel-req", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "讲个故事", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text ")));
    // 话刚说出口就打断：打断在先，这句话不发，留着等头取走。
    r.core.prompt(s, "这句没送出去，结尾是中文", &mut r.lp);
    r.core.cancel(s, &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" end ")));
    assert_eq!(r.seen, ["0 text \"说到一半😀\"", "0 end Cancelled -"]);
    assert!(!r.core.busy(s));
    assert_eq!(r.core.take_back(s).flat(), "这句没送出去，结尾是中文");
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "end"]);
    assert_eq!(field(&lines[1], &["text"]), "说到一半😀");
    assert_eq!(field(&lines[2], &["reason"]), "interrupted");
    // 下一句话前面带着「上一回合被打断」的那一句，并在同一条 user 里。
    r.core.prompt(s, "继续😀", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    let body = fake.bodies()[1].clone();
    assert_eq!(field(&body, &["messages", "1", "content"]), "说到一半😀");
    assert_eq!(field(&body, &["messages", "2", "content"]), "<turn-ended reason=\"interrupted\">The user interrupted this turn.</turn-ended>\n继续😀");
    assert!(json::get(&body, &["messages", "3"]).is_none());
    // 没开回合时打断：什么都不发生。
    r.core.cancel(s, &mut r.lp);
    assert!(!r.core.busy(s));
}

#[test]
fn a_turn_cancelled_before_the_model_did_anything_can_be_withdrawn() {
    let fake = serve(|_, n| match n {
        // 头一次什么都不回，停住不动。
        0 => Canned { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true },
        2 => {
            let mut resp = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
            resp.extend_from_slice("data: {\"choices\":[{\"delta\":{\"content\":\"说到一半\"}}]}\n\n".as_bytes());
            Canned { parts: vec![resp], gap_ms: 0, hold: true }
        }
        _ => Canned::whole(text_reply("好的，结尾是中文")),
    });
    let mut r = rig("s-withdraw", &fake, false);
    let s = r.new_session();
    let meta_path = r.dir.join("data/sessions").join(r.core.id(s)).join("meta.json");
    assert!(r.core.withdraw(s, &mut r.lp).is_none(), "空会话没有可撤的");
    r.core.prompt(s, "说错了的一句\n第二行，结尾是中文", &mut r.lp);
    assert!(r.core.withdraw(s, &mut r.lp).is_none(), "回合还在跑的不撤");
    // 请求到了对面、对面只回了响应头：一个字都还没来。
    r.pump(|_| !fake.requests.lock().unwrap().is_empty());
    r.core.cancel(s, &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" end ")));
    assert_eq!(r.seen, ["0 end Cancelled -"]);
    assert_eq!(r.core.withdraw(s, &mut r.lp).map(|w| w.flat()).as_deref(), Some("说错了的一句\n第二行，结尾是中文"));
    assert!(r.core.withdraw(s, &mut r.lp).is_none(), "撤过了");
    disk::wait();
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "end", "withdraw"]);
    assert_eq!(lines[2], r#"{"k":"withdraw","skip":[[0,2]]}"#);
    let meta = std::fs::read_to_string(&meta_path).unwrap();
    assert_eq!((field(&meta, &["turns"]), field(&meta, &["preview"])), ("0".into(), "".into()));

    // 下一句：请求里没有被撤的那一句，也没有「被打断」的那一句；事实重新带上（原来带着它的那一句撤了）。
    r.core.prompt(s, "重新说，结尾是中文", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    let body = fake.bodies()[1].clone();
    let said = field(&body, &["messages", "0", "content"]);
    assert!(said.starts_with("The local machine runs ") && said.ends_with(" --help`.\n重新说，结尾是中文") && !said.contains("说错了") && !said.contains("turn-ended"), "{said}");
    assert!(json::get(&body, &["messages", "1"]).is_none());
    assert!(r.core.withdraw(s, &mut r.lp).is_none(), "走完的回合不撤");

    // 模型已经说了半句才打断的：不撤。
    r.core.prompt(s, "第三句", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("说到一半")));
    r.core.cancel(s, &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 3);
    assert!(r.core.withdraw(s, &mut r.lp).is_none());
    assert_eq!(kinds(&r.log_lines(s)), ["user", "end", "withdraw", "user", "assistant", "end", "user", "assistant", "end"]);

    // 外面把一句话的 `text` 改成了不是字符串的东西：这一句不撤，日志不动。
    let path = r.dir.join("data/sessions").join(r.core.id(s)).join("log.jsonl");
    let before = std::fs::read_to_string(&path).unwrap();
    for odd in [r#"{"k":"user","text":["不是字符串"]}"#, r#"{"k":"user","text":null}"#, r#"{"k":"user"}"#] {
        let whole = format!("{before}{odd}\n{{\"k\":\"end\",\"reason\":\"interrupted\"}}\n");
        std::fs::write(&path, &whole).unwrap();
        assert!(r.core.withdraw(s, &mut r.lp).is_none(), "{odd}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), whole, "{odd}");
    }
    std::fs::write(&path, &before).unwrap();

    // 这个会话还开着的时候，另一个进程（这里是另一个 Core）打不开它；日志一个字节都不动。
    let id = r.core.id(s).to_owned();
    let conf = Conf { route: Route::to(fake.url(), "供应商/模型", "high", "").into(), data: r.dir.join("data"), ..Conf::default() };
    let mut again = Core::with(conf);
    let disk = std::fs::read(r.dir.join("data/sessions").join(&id).join("log.jsonl")).unwrap();
    assert_eq!(again.load_session(&id, &mut Loop::new()).err(), Some("the session is open in another window"));
    assert_eq!(std::fs::read(r.dir.join("data/sessions").join(&id).join("log.jsonl")).unwrap(), disk);
    assert_eq!(meta::listed(&mut again).iter().map(meta::row).collect::<Vec<_>>(), [(&*id, "重新说，结尾是中文", false)], "列出会话不用打开它");
    // 原来的进程退出以后重开：被撤的两行照旧不算，也不给它补「没走完」的结束记录。
    drop(r);
    let s2 = again.load_session(&id, &mut Loop::new()).unwrap();
    let kinds2: Vec<u8> = again.log(s2).entries().iter().map(|e| e.kind).collect();
    assert_eq!(kinds2, [log::OTHER, log::OTHER, log::OTHER, log::USER, log::ASSISTANT, log::END, log::USER, log::ASSISTANT, log::END]);
}

#[test]
fn cancel_while_a_command_is_running() {
    let first = shell_args("echo 开始; sleep 300", "");
    let second = shell_args("echo 不该跑 > ran.txt", "");
    let fake = serve(move |_, _| Canned::whole(call_reply(&[("c1", "shell", &first), ("c2", "shell", &second)])));
    let mut r = rig("s-cancel-tool", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "跑两条", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text=\"开始\\n\"")));
    let t0 = fmt::mono_ms();
    r.core.cancel(s, &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" end ")));
    assert!(fmt::mono_ms() - t0 < 20_000, "等了那条命令");
    let tail: Vec<&str> = r.seen.iter().rev().take(3).rev().map(String::as_str).collect();
    assert_eq!(
        tail,
        [
            "0 upd 1/c1 Failed title=- raw=- delta=- text=\"The user interrupted the turn while the call was running. It may have been partly done.\\n\"",
            "0 upd 1/c2 Failed title=- raw=- delta=- text=\"The user interrupted the turn before the call ran.\\n\"",
            "0 end Cancelled -",
        ]
    );
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "tool", "tool", "end"]);
    assert_eq!(field(&lines[2], &["ok"]), "false");
    assert_eq!(field(&lines[3], &["output"]), "The user interrupted the turn before the call ran.\n");
    assert_eq!(field(&lines[4], &["reason"]), "interrupted");
    assert!(!r.dir.join("work/ran.txt").exists());
    assert_eq!(fake.requests.lock().unwrap().len(), 1);
}

#[test]
fn replay_gives_the_recent_output_of_a_running_command() {
    // 先是一长串没有换行的汉字（比补的那一截长，切口会落在字的中间），再是几行。
    // 前面还有一个跑完了的调用：参数是从日志里照「第几个调用」读回来的，不能读成它的。
    let first = shell_args("true # \"引号\" 和 \\ 反斜杠", "");
    let cmd = shell_args("printf '字%.0s' $(seq 1 3000); echo; echo 第一行; echo 最后一行，结尾是中文; sleep 300 # 😀", "");
    let want = cmd.clone();
    let fake = serve(move |_, _| Canned::whole(call_reply(&[("c0", "shell", &first), ("c1", "shell", &cmd)])));
    let mut r = rig("s-replay-tool", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "跑一条", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("结尾是中文\\n\"")));
    let mut got: Vec<(bool, String)> = Vec::new();
    let mut raw = String::new();
    r.core.replay(s, &mut |_, u| match u {
        Update::ToolCallUpdate { id: "1/c1", status: ToolStatus::InProgress, title, text, delta: None, raw_input } => {
            raw.push_str(raw_input.unwrap_or(""));
            got.push((title.is_some(), text.unwrap_or("").to_owned()))
        }
        _ => panic!("不该有别的更新"),
    });
    assert_eq!(got.len(), 2);
    assert_eq!(got[0], (true, String::new()));
    assert_eq!(raw, want);
    let tail = &got[1].1;
    assert!(!got[1].0 && tail.ends_with("字\n第一行\n最后一行，结尾是中文\n"), "{tail}");
    assert!(tail.len() <= 4096 && tail.len() > 4090 && tail.starts_with('字'), "{}", tail.len());
    // 核心没有为这个多留东西：给模型看的还是原来的头尾。
    r.core.cancel(s, &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" end ")));
    // 空闲的会话没有可补的。
    r.core.replay(s, &mut |_, _| panic!("不该有更新"));
}

#[test]
fn a_long_command_replayed_while_it_is_written_keeps_no_buffer() {
    // 切回一个正写着长命令的会话：整条补报一遍，补完了不留着那么大的一块。短的那一块照旧留着，下一段接着用。
    for n in [100, 9_000] {
        let half = format!("{{\"command\":\"cat > 长文件 <<'E'\\n{}", "写到一半😀".repeat(n));
        let piece = format!(r#"{{"choices":[{{"delta":{{"tool_calls":[{{"index":0,"id":"c1","type":"function","function":{{"name":"shell","arguments":{}}}}}]}}}}]}}"#, quote(&half));
        let fake = serve(move |_, _| stalled(&[&piece]));
        let mut r = rig(&format!("s-replay-long-{n}"), &fake, false);
        let s = r.new_session();
        r.core.prompt(s, "写", &mut r.lp);
        r.pump(|seen| seen.iter().any(|l| l.contains("1/c1")));
        r.core.tmp = String::new();
        for _ in 0..2 {
            let mut got = String::new();
            r.core.replay(s, &mut |_, u| match u {
                Update::ToolCall { id: "1/c1", raw_input, .. } => got.push_str(raw_input),
                _ => panic!("不该有别的更新"),
            });
            assert_eq!(got, half);
            let kept = r.core.tmp.capacity();
            assert!(if n == 100 { kept >= half.len() } else { kept <= IO }, "{n}：留着 {kept}");
        }
        // 接着收的、停下来的照旧。
        r.core.cancel(s, &mut r.lp);
        r.pump(ended);
    }
}

#[test]
fn half_an_emoji_at_the_end_is_neither_shown_nor_counted_until_the_rest_comes() {
    // 供应商把一个表情的两个代理项拆在两个事件里，停在中间：报出去的、重放的、报的字数都不带那半个。
    let fake = serve(|_, _| {
        stalled(&[r#"{"choices":[{"delta":{"reasoning_content":"想😀一\ud83d"}}]}"#, r#"{"choices":[{"delta":{"content":"说到😀一半\ud83d"}}]}"#])
    });
    let mut r = rig("s-half", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "说", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("一半")));
    let want = ["0 thought \"想😀一\u{FFFD}\"", "0 text \"说到😀一半\""];
    assert_eq!(labels(&r.seen), want);
    assert_eq!(r.core.pending_len(s, true) as usize, "说到😀一半".len());
    let mut again = Vec::new();
    r.core.replay(s, &mut |s, u| note(&mut again, show(s, u)));
    assert_eq!(labels(&again), want);
    r.core.cancel(s, &mut r.lp);
    r.pump(ended);
    // 日志里也没有：半个代理写进去，有的服务以后每次请求都拒。
    let line = &r.log_lines(s)[1];
    assert!(line.contains("\"reasoning\":\"想😀一\u{FFFD}\",\"text\":\"说到😀一半\""), "{line}");
}

#[test]
fn bad_escapes_from_the_provider_do_not_spoil_the_session() {
    // 认不得的转义、不是十六进制的 `\u`、没有转义的控制字、落单的代理，坏在回答、思考、调用的参数里：写进日志以前就改好了，以后的请求都合法。
    for (bad, seen) in [(r"\q", "q"), (r"\u00zz", r"\\u00zz"), ("\u{1}", r"\u0001"), (r"\ud83d", "\u{FFFD}")] {
        let say = |key: &str, s: &str| format!(r#"{{"choices":[{{"delta":{{"{key}":"{s}"}}}}]}}"#);
        let args = format!(r##"{{\"command\":\"true # 中文{bad}😀\"}}"##);
        let first = [
            say("reasoning_content", &format!("想{bad}中文😀")),
            say("content", &format!("甲{bad}")),
            say("content", "乙😀"),
            format!(r#"{{"choices":[{{"delta":{{"tool_calls":[{{"index":0,"id":"c1","function":{{"name":"shell","arguments":"{args}"}}}}]}}}}]}}"#),
            "[DONE]".into(),
        ];
        let fake = serve(move |_, n| Canned::whole(if n == 0 { sse(&first.each_ref().map(String::as_str)) } else { text_reply("好的") }));
        let mut r = rig("s-flaw", &fake, false);
        let s = r.new_session();
        for (k, words) in ["做", "再说一句"].into_iter().enumerate() {
            r.core.prompt(s, words, &mut r.lp);
            r.pump(|seen| seen.iter().filter(|l| l.starts_with("0 end EndTurn")).count() > k);
        }
        assert!(r.log_lines(s).iter().all(|l| legal(l)), "{bad:?}");
        let bodies = fake.bodies();
        assert_eq!(bodies.len(), 3, "{bad:?}");
        for body in &bodies[1..] {
            for part in [format!("想{seen}中文😀"), format!("甲{seen}乙😀"), format!("true # 中文{seen}😀")] {
                assert!(body.contains(&part), "{bad:?} {part}：{body}");
            }
        }
    }
}

#[test]
fn a_session_spoilt_by_an_older_version_goes_on() {
    // 以前的版本把坏的转义原样写进了日志：那一行算坏行，不发，说一句；别的照常。它带着的调用没有了，那几个结果也不发，不然照样被拒。
    let fake = serve(|_, _| Canned::whole(text_reply("好的😀")));
    let mut r = rig("s-spoilt", &fake, false);
    for bad in [r"\q", r"\u00zz", "\u{1}", r"\ud83d"] {
        // 坏在正文里、参数里；坏的是头一步、中间一步、最后一步。
        for (n, step) in [0, 1, 2, 0, 1, 2].into_iter().enumerate() {
            let (mut log, mut want, mut line) = (vec![r#"{"k":"user","text":"第一句"}"#.to_owned()], vec!["user".to_owned()], 0);
            for (k, ids) in [&["c1", "c2"][..], &["c3"], &["c4", "c5"]].into_iter().enumerate() {
                let spoilt = |here: bool| if here && k == step { bad } else { "" };
                let calls = ids.iter().map(|id| format!(r#"{{"id":"{id}","name":"shell","args":"{{\"command\":\"true{}\"}}"}}"#, spoilt(n > 2))).collect::<Vec<_>>().join(",");
                log.push(format!(r#"{{"k":"assistant","text":"甲{}乙","calls":[{calls}]}}"#, spoilt(n < 3)));
                if k == step {
                    line = log.len();
                    want.push("user".into());
                } else {
                    want.push("assistant".into());
                    want.extend(ids.iter().map(|id| format!("tool {id}")));
                }
                log.extend(ids.iter().map(|id| format!(r#"{{"k":"tool","id":"{id}","name":"shell","ok":true,"output":"{id}😀"}}"#)));
            }
            log.extend([r#"{"k":"end","reason":"completed"}"#.into(), String::new()]);
            want.push("user".into());
            // 说坏了一行的那一句和前后的话在同一条里。
            want.dedup_by(|a, b| a == b && a == "user");
            let s = r.open_with(log.join("\n").as_bytes());
            r.spin(|core, _| !core.loading(s));
            r.seen.clear();
            r.core.prompt(s, "接着说，结尾是中文", &mut r.lp);
            r.pump(ended);
            assert!(r.seen.last().unwrap().ends_with(" end EndTurn -"), "{bad:?} {:?}", r.seen);
            let body = fake.bodies().pop().unwrap();
            let at = |i: usize, k: &str| field(&body, &["messages", &i.to_string(), k]);
            let got: Vec<String> = (0..want.len()).map(|i| at(i, "role") + &if at(i, "role") == "tool" { format!(" {}", at(i, "tool_call_id")) } else { String::new() }).collect();
            assert_eq!(got, want, "{bad:?} {body}");
            assert_eq!(body.matches(&format!("<log-damaged>Line {line} ")).count(), 1, "{bad:?} {body}");
            assert!(at(want.len() - 1, "content").ends_with("接着说，结尾是中文") && json::get(&body, &["messages", &want.len().to_string()]).is_none(), "{bad:?} {body}");
        }
    }
}

// ---- 待送：回合进行中说的话 ----

const HALF_CALL: &str = r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c9","function":{"name":"shell","arguments":"{\"command\":\"touch"}}]}}]}"#;
const DONE: &str = r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#;
const HALF_TEXT: &str = r#"{"choices":[{"delta":{"content":"说到一半😀"}}]}"#;

/// 说了这几块就停住不动的回答。
fn stalled(events: &[&str]) -> Canned {
    let mut resp = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
    for e in events {
        resp.extend_from_slice(format!("data: {e}\n\n").as_bytes());
    }
    Canned { parts: vec![resp], gap_ms: 0, hold: true }
}

/// 等工作目录里出现 `go` 才往下走的命令。
fn gated(then: &str) -> String {
    shell_args(&format!("{}; {then}", wait_for("go")), "")
}

/// 给 [`serve_held`] 用：回答的下一段等测试放行。`go.send(())` 放一段，`go` 没了就都放。
fn gate() -> (std::sync::mpsc::Sender<()>, impl Fn() + Send + Sync + 'static) {
    let (go, come) = std::sync::mpsc::channel();
    let come = Mutex::new(come);
    (go, move || _ = come.lock().unwrap().recv())
}

/// 第一次回答是这一条命令、以后都是一句话的假模型。
fn one_command(args: String) -> Fake {
    serve(move |_, n| Canned::whole(if n == 0 { call_reply(&[("c1", "shell", &args)]) } else { text_reply("都知道了") }))
}

fn labels(seen: &[String]) -> Vec<&str> {
    seen.iter().filter(|l| !l.contains(" meta ") && !l.contains(" usage ")).map(String::as_str).collect()
}

fn ended(seen: &[String]) -> bool {
    seen.iter().any(|l| l.contains(" end "))
}

fn started(seen: &[String]) -> bool {
    seen.iter().any(|l| l.contains("title=\"跑一下😀\""))
}

#[test]
fn a_prompt_while_the_reply_streams_cuts_it_and_goes_out_at_once() {
    let fake = serve(|_, n| if n == 0 { stalled(&[HALF_TEXT]) } else { Canned::whole(text_reply("那就换一个")) });
    let mut r = rig("s-cut", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "讲个故事", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text ")));
    r.core.prompt(s, "别讲了，换个话题", &mut r.lp);
    assert_eq!(r.waiting(s), "", "不是在等命令");
    r.pump(ended);
    assert_eq!(labels(&r.seen), ["0 text \"说到一半😀\"", "0 user \"别讲了，换个话题\"", "0 text \"那就换一个\"", "0 end EndTurn -"]);
    // 到了的半句照打断时的样子留在日志里，中间不记结束：还是同一个回合。
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "user", "assistant", "end"]);
    assert_eq!(field(&lines[1], &["text"]), "说到一半😀");
    // 环境没变：跟着的这一句不带事实。
    assert_eq!((field(&lines[2], &["context"]), field(&lines[2], &["text"])), ("<none>".into(), "别讲了，换个话题".into()));
    let bodies = fake.bodies();
    assert_eq!(bodies.len(), 2);
    assert!(json::valid(&bodies[1]));
    assert_eq!(field(&bodies[1], &["messages", "1", "content"]), "说到一半😀");
    assert_eq!(field(&bodies[1], &["messages", "2", "content"]), "别讲了，换个话题");
    assert!(json::get(&bodies[1], &["messages", "3"]).is_none());
}

#[test]
fn the_waiting_message_is_kept_in_the_session_until_it_is_logged() {
    let fake = one_command(gated("echo 跑完了 > done.txt; echo 好"));
    let mut r = rig("s-wait", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "第一句", &mut r.lp);
    r.pump(started);
    let said = "顺便看看时间，结尾是中文";
    r.core.prompt(s, said, &mut r.lp);
    // 命令跑着：话只在会话里，谁要看就来读；日志里没有它，也取不走。
    assert_eq!(r.waiting(s), said);
    assert_eq!(r.core.take_back(s).flat(), "");
    assert_eq!(r.waiting(s), said);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant"]);
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.pump(ended);
    let at = |needle: &str| r.seen.iter().position(|l| l.contains(needle)).unwrap();
    assert!(at("upd 1/c1 Completed") < at("0 user \"顺便看看时间，结尾是中文\""));
    assert!(at("0 user \"顺便看看时间，结尾是中文\"") < at("text \"都知道了\""));
    assert_eq!(r.seen.iter().filter(|l| l.starts_with("0 user ")).count(), 1);
    assert_eq!(r.waiting(s), "");
    assert_eq!(r.core.take_back(s).flat(), "");
    // 命令没有被打扰：它跑完了，结果是好的。
    assert_eq!(std::fs::read_to_string(r.dir.join("work/done.txt")).unwrap(), "跑完了\n");
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "tool", "user", "assistant", "end"]);
    assert_eq!((field(&lines[2], &["ok"]), field(&lines[2], &["output"])), ("true".into(), "好\n".into()));
    assert_eq!(field(&lines[3], &["text"]), said);
    let bodies = fake.bodies();
    assert_eq!(bodies.len(), 2);
    assert_eq!(field(&bodies[1], &["messages", "2", "role"]), "tool");
    assert_eq!(field(&bodies[1], &["messages", "3", "content"]), said);
    assert_eq!(r.ends(s), 1);
}

#[test]
fn a_waiting_message_reaches_the_model_with_no_head_looking() {
    let args = gated("echo 甲的命令跑完了");
    let fake = serve(move |req, _| {
        let body = String::from_utf8_lossy(req).into_owned();
        Canned::whole(if body.contains("我是乙") {
            text_reply("乙的回答")
        } else if body.contains("\"role\":\"tool\"") {
            text_reply("甲做完了")
        } else {
            call_reply(&[("c1", "shell", &args)])
        })
    });
    let mut r = rig("s-wait-bg", &fake, false);
    let (a, b) = (r.new_session(), r.new_session());
    r.core.prompt(a, "我是甲", &mut r.lp);
    r.pump(started);
    r.core.prompt(a, "甲后来补的一句，结尾是中文", &mut r.lp);
    // 从这里起没有人再为甲调核心的任何函数（头在看乙）：只有事件循环在转。
    r.core.prompt(b, "我是乙", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.starts_with("1 end")));
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.pump(|seen| seen.iter().any(|l| l.starts_with("0 end")));
    assert_eq!(kinds(&r.log_lines(a)), ["user", "assistant", "tool", "user", "assistant", "end"]);
    assert_eq!(field(&r.log_lines(a)[3], &["text"]), "甲后来补的一句，结尾是中文");
    assert_eq!(kinds(&r.log_lines(b)), ["user", "assistant", "end"]);
    let bodies = fake.bodies();
    assert_eq!(bodies.len(), 3);
    assert_eq!(bodies.iter().filter(|b| b.contains("甲后来补的一句，结尾是中文")).count(), 1);
    assert_eq!(field(&bodies[2], &["messages", "3", "content"]), "甲后来补的一句，结尾是中文");
}

#[test]
fn messages_sent_in_a_row_become_one_message_and_one_request() {
    let fake = one_command(gated("echo 好"));
    let mut r = rig("s-wait-join", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "第一句", &mut r.lp);
    r.pump(started);
    for said in ["补一条", "再补一条😀", "最后一条，结尾是中文"] {
        r.core.prompt(s, said, &mut r.lp);
    }
    let joined = "补一条\n\n再补一条😀\n\n最后一条，结尾是中文";
    assert_eq!(r.waiting(s), joined);
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.pump(ended);
    assert_eq!(fake.bodies().len(), 2);
    assert_eq!(r.seen.iter().filter(|l| l.starts_with("0 user ")).count(), 1);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "tool", "user", "assistant", "end"]);
    assert_eq!(field(&lines[3], &["text"]), joined);
    assert_eq!(field(&fake.bodies()[1], &["messages", "3", "content"]), joined);
    drop(r);

    // 正在收回答时连说两句：只掐一次，只多一个请求。
    let fake = serve(|_, n| if n == 0 { stalled(&[HALF_TEXT]) } else { Canned::whole(text_reply("都知道了")) });
    let mut r = rig("s-wait-join2", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "讲个故事", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text ")));
    r.core.prompt(s, "等一下", &mut r.lp);
    r.core.prompt(s, "先说结论，结尾是中文", &mut r.lp);
    r.pump(ended);
    assert_eq!(fake.bodies().len(), 2);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "user", "assistant", "end"]);
    assert_eq!(field(&lines[2], &["text"]), "等一下\n\n先说结论，结尾是中文");
}

/// 贴进来的几段在日志里记着各从哪到哪：退回来、撤回来的话交回同样的几段，接在一起的跟着挪；发给模型的和没记一样。
#[test]
fn what_was_pasted_is_marked_in_the_log_and_comes_back_marked() {
    let pasted = |text: &str, parts: &[&str]| {
        let find = |p: &&str| text.find(p).map(|at| (at, at + p.len(), 0)).unwrap();
        Said { text: text.into(), pasted: parts.iter().map(find).collect(), ..Said::default() }
    };
    let parts = |said: &Said| said.pasted.iter().map(|&(a, b, _)| said.text[a..b].to_owned()).collect::<Vec<_>>();
    let fake = one_command(gated("echo 好"));
    let mut r = rig("s-pasted", &fake, false);
    let s = r.new_session();
    let first = "看这段：\n一行😀\n两行\"引号\"，结尾是中文";
    r.core.say(s, pasted(first, &["一行😀\n两行\"引号\"", "结尾是中文"]), &mut r.lp);
    r.pump(started);
    let line = &r.log_lines(s)[0];
    assert!(line.contains(r#","pasted":[{"from":13,"to":38},{"from":41,"to":56}],"at":"#), "{line}");
    assert_eq!(field(&body_of(&fake.requests.lock().unwrap()[0]), &["messages", "0", "content"]), field(line, &["context"]) + first);
    // 跑命令时连说的几句：没贴的一句夹在中间。
    r.core.say(s, pasted("甲段😀后面", &["甲段😀"]), &mut r.lp);
    r.core.prompt(s, "没有贴的", &mut r.lp);
    r.core.say(s, pasted("前面乙段，结尾是中文", &["乙段，结尾是中文"]), &mut r.lp);
    r.core.cancel(s, &mut r.lp);
    r.pump(ended);
    let back = r.core.take_back(s).one();
    assert_eq!((back.text.as_str(), parts(&back)), ("甲段😀后面\n\n没有贴的\n\n前面乙段，结尾是中文", vec!["甲段😀".into(), "乙段，结尾是中文".to_owned()]));
    // 头一句就是贴的：会话照样有标题；刚发出就打断，撤回来的还是那几段。
    let s = r.new_session();
    r.core.say(s, pasted("整段都是贴的😀\n第二行，结尾是中文", &["整段都是贴的😀\n第二行，结尾是中文"]), &mut r.lp);
    r.core.cancel(s, &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.starts_with("1 end")));
    let meta = std::fs::read_to_string(r.dir.join("data/sessions").join(r.core.id(s)).join("meta.json")).unwrap();
    assert_eq!(field(&meta, &["preview"]), "整段都是贴的😀");
    let back = r.core.withdraw(s, &mut r.lp).unwrap().one();
    assert_eq!(parts(&back), [back.text.as_str()]);
    assert_eq!(back.text, "整段都是贴的😀\n第二行，结尾是中文");
}

/// 贴的文件多记块上写的字，形状和旧版的一样，读回来还是文件；旧版的长文字也记着，读回来是字。
#[test]
fn a_pasted_file_is_marked_with_its_name() {
    let mut said = Said { text: "看'/甲/a \"b\"😀.md'和/乙/src，长\n字".into(), ..Said::default() };
    let at = |s: &str| (said.text.find(s).unwrap(), said.text.find(s).unwrap() + s.len());
    let [a, b, c] = ["'/甲/a \"b\"😀.md'", "/乙/src", "长\n字"].map(at);
    said.pasted = vec![(a.0, a.1, acp::FILE), (b.0, b.1, acp::FOLDER), (c.0, c.1, acp::WORDS)];
    let tail = said.tail();
    let want = format!(r#","pasted":[{{"from":{},"to":{},"label":"[a \"b\"😀.md]"}},{{"from":{},"to":{},"label":"[src/]"}},{{"from":{},"to":{}}}]"#, a.0, a.1, b.0, b.1, c.0, c.1);
    assert_eq!(tail, want);
    assert_eq!(Said::of(said.text.clone(), &tail).pasted, said.pasted);
    let theirs = r#","pasted":[{"from":0,"to":7,"label":"[已粘贴 2 行]"},{"from":8,"to":10,"label":"[b]"}]"#;
    assert_eq!(Said::of("长\n字 /b".into(), theirs).pasted, [(0, 7, 0), (8, 10, 1)]);
}

/// 贴的图跟着话走：记进日志，叫得出每一张的名字、找得到它在哪；几句接在一起的照先后，退回来、撤回来的一个字不差。看不了图的模型也说得下去。
#[test]
fn pasted_images_are_kept_with_the_words_they_came_with() {
    let image = |name: &str| format!(r#"{{"name":"{name}","path":"/原来/{name}.png","blob":"ab12","type":"image/png","width":3,"height":2,"size":900}}"#);
    let with = |text: &str, names: &[&str]| Said { text: text.into(), images: names.iter().map(|n| image(n)).collect::<Vec<_>>().join(","), ..Said::default() };
    let fake = one_command(gated("echo 好"));
    let mut r = rig("s-images", &fake, false);
    let s = r.new_session();
    r.core.say(s, with("看[图片 1]和[图片 2]，结尾是中文", &["图片 1", "图片 2"]), &mut r.lp);
    // 会话照这句话起名字，和没有图的一样。
    assert_eq!(r.core.title(s), "看[图片 1]和[图片 2]，结尾是中文");
    r.pump(started);
    let line = &r.log_lines(s)[0];
    assert!(line.contains(&format!(r#"","images":[{},{}],"at":"#, image("图片 1"), image("图片 2"))), "{line}");
    let said = |n: u8| format!("An image was attached here (图片 {n}, from /原来/图片 {n}.png), but this model cannot view images.\n");
    let content = field(&body_of(&fake.requests.lock().unwrap()[0]), &["messages", "0", "content"]);
    assert_eq!(content, field(line, &["context"]) + "看[图片 1]和[图片 2]，结尾是中文\n" + &said(1) + &said(2));
    let blob = r.dir.join("data/blobs/ab/ab12").to_str().unwrap().to_owned();
    assert_eq!(["图片 1", "图片 2", "图片 3"].map(|n| r.core.image(s, 0, n)), [Some(blob.clone()), Some(blob), None]);
    assert_eq!((r.core.image(s, 1, "图片 1"), r.core.image(s, 99, "图片 1")), (None, None));
    // 跑命令时说的两句，等着送的也数得到。
    r.core.say(s, with("甲", &["图片 3"]), &mut r.lp);
    r.core.prompt(s, "没有图的", &mut r.lp);
    r.core.say(s, with("乙😀", &["图片 4", "图片 5"]), &mut r.lp);
    // 下一张接着编号。
    let last = |r: &Rig| r.core.pictures(s);
    assert_eq!(last(&r), 5);
    r.core.cancel(s, &mut r.lp);
    r.pump(ended);
    let back = r.core.take_back(s).one();
    assert_eq!((back.text.as_str(), back.images), ("甲\n\n没有图的\n\n乙😀", [image("图片 3"), image("图片 4"), image("图片 5")].join(",")));
    assert_eq!(last(&r), 2);
    // 撤掉的不再数。
    let back = r.core.undo(s, &mut r.lp).unwrap().one();
    assert_eq!((back.images, last(&r)), ([image("图片 1"), image("图片 2")].join(","), 0));
}

#[test]
fn a_reply_cut_in_the_middle_of_a_tool_call_leaves_no_call_behind() {
    let fake = serve(|_, n| {
        if n == 0 {
            stalled(&[
                r#"{"choices":[{"delta":{"role":"assistant","reasoning_content":"先想想😀"}}]}"#,
                r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"shell","arguments":""}}]}}]}"#,
                r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"command\":\"echo 不该跑 > ran"}}]}}]}"#,
            ])
        } else {
            Canned::whole(text_reply("好的"))
        }
    });
    let mut r = rig("s-cut-call", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "跑个命令", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("delta=\"{")));
    r.core.prompt(s, "先别跑，结尾是中文", &mut r.lp);
    r.pump(ended);
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    let at = |needle: &str| r.seen.iter().position(|l| l.contains(needle)).unwrap();
    assert!(at("0 upd 1/call_1 Failed title=- raw=- delta=- text=-") < at("0 user \"先别跑，结尾是中文\""));
    // 日志里：想过的留着，调用没有留下，更没有它的结果。
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "user", "assistant", "end"]);
    assert_eq!(field(&lines[1], &["reasoning"]), "先想想😀");
    assert!(lines.iter().all(|l| !l.contains("call_1") && !l.contains("不该跑")), "{lines:#?}");
    assert!(!r.dir.join("work/ran").exists());
    let bodies = fake.bodies();
    assert_eq!(bodies.len(), 2);
    assert!(json::valid(&bodies[1]) && !bodies[1].contains("tool_call") && !bodies[1].contains("\"role\":\"tool\""), "{}", bodies[1]);
    // 剩下的只有思考：不发，两句话并在一条里。
    assert!(!bodies[1].contains("先想想") && field(&bodies[1], &["messages", "0", "content"]).ends_with("\n跑个命令\n先别跑，结尾是中文"), "{}", bodies[1]);
    assert_eq!(field(&bodies[1], &["messages", "1", "role"]), "<none>");
    drop(r);

    // 一个字都还没到就掐：日志里什么都不留，两句话在请求里并成一条 user。
    let fake = serve(|_, n| if n == 0 { stalled(&[]) } else { Canned::whole(text_reply("好的")) });
    let mut r = rig("s-cut-empty", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "甲", &mut r.lp);
    r.pump(|_| !fake.requests.lock().unwrap().is_empty());
    r.core.prompt(s, "乙，结尾是中文", &mut r.lp);
    r.pump(ended);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "user", "assistant", "end"]);
    let body = fake.bodies()[1].clone();
    assert!(field(&body, &["messages", "0", "content"]).ends_with(" --help`.\n甲\n乙，结尾是中文"), "{body}");
    assert_eq!(field(&body, &["messages", "1", "role"]), "<none>");
}

#[test]
fn interrupting_keeps_the_waiting_message_for_the_head_to_take_back() {
    let fake = one_command(shell_args("echo 开始; sleep 300", ""));
    let mut r = rig("s-wait-cancel", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "跑一条", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text=\"开始\\n\"")));
    r.core.prompt(s, "等它跑完再说这句，结尾是中文", &mut r.lp);
    r.core.cancel(s, &mut r.lp);
    r.pump(ended);
    assert_eq!(r.seen.last().unwrap(), "0 end Cancelled -");
    assert!(!r.seen.iter().any(|l| l.starts_with("0 user ")));
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "tool", "end"]);
    assert_eq!(fake.bodies().len(), 1);
    // 不丢：头取得走，取一次就没了。不自动发：下一句话的请求里没有它。
    assert_eq!(r.waiting(s), "");
    assert_eq!(r.core.take_back(s).flat(), "等它跑完再说这句，结尾是中文");
    assert_eq!(r.core.take_back(s).flat(), "");
    r.core.prompt(s, "继续", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    assert_eq!(fake.bodies().len(), 2);
    assert!(!fake.bodies()[1].contains("等它跑完再说这句"));
    assert!(!r.log_lines(s).iter().any(|l| l.contains("等它跑完再说这句")));
}

/// 等着的几句一条条退得回来：点了哪一句退哪一句，图跟着它走；`/undo` 退最后说的；没有的那一句什么都不退。命令照跑，剩下的照送。
#[test]
fn what_is_waiting_is_taken_back_one_at_a_time() {
    let fake = one_command(gated("echo 好"));
    let mut r = rig("s-unsay", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "第一句", &mut r.lp);
    r.pump(started);
    let said = Said { text: "甲😀".into(), pasted: vec![(0, 3, 0)], images: r#"{"name":"图片 1"}"#.into(), ..Said::default() };
    r.core.say(s, said, &mut r.lp);
    for said in ["乙", "丙\n两行", "丁😀"] {
        r.core.prompt(s, said, &mut r.lp);
    }
    assert!(r.core.unsay(s, 4).is_none());
    assert_eq!(r.core.undo(s, &mut r.lp).unwrap().flat(), "丁😀");
    let back = r.core.unsay(s, 0).unwrap();
    assert_eq!((&*back.text, &*back.images, &*back.pasted), ("甲😀", r#"{"name":"图片 1"}"#, &[(0, 3, 0)][..]));
    assert_eq!(r.waiting(s), "乙\n\n丙\n两行");
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.pump(ended);
    assert!(r.core.unsay(s, 0).is_none() && r.core.take_back(s).flat().is_empty());
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "tool", "user", "assistant", "end"]);
    assert_eq!(field(&lines[3], &["text"]), "乙\n\n丙\n两行");
    assert!(!lines.iter().any(|l| l.contains("图片 1")));
}

/// 命令正在跑的时候说的几句不等了：命令停下，后面没跑的不跑，这一轮记成被打断，那几句合成一条马上另开一轮。没有等着的什么都不做；紧接着又打断
/// 的，照打断的办，话还给人。
#[test]
fn what_is_waiting_goes_out_at_once_when_asked() {
    let first = shell_args("echo 开始; sleep 300", "");
    let second = shell_args("echo 不该跑 > ran.txt", "");
    let fake = serve(move |_, n| Canned::whole(if n % 2 == 0 { call_reply(&[("c1", "shell", &first), ("c2", "shell", &second)]) } else { text_reply("都看到了😀") }));
    let mut r = rig("s-send-now", &fake, false);
    let s = r.new_session();
    let ends = |seen: &[String]| seen.iter().filter(|l| l.contains(" end ")).count();
    r.core.send_now(s, &mut r.lp);
    r.core.prompt(s, "跑两条", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text=\"开始\\n\"")));
    r.core.send_now(s, &mut r.lp);
    r.core.prompt(s, "第一句", &mut r.lp);
    r.core.prompt(s, "第二句😀", &mut r.lp);
    assert_eq!(r.waiting(s), "第一句\n\n第二句😀");
    r.core.send_now(s, &mut r.lp);
    r.pump(|seen| ends(seen) == 2);
    let from = r.seen.iter().position(|l| l.contains(" end ")).unwrap();
    assert_eq!(r.seen[from..from + 2], ["0 end Cancelled -", "0 user \"第一句\\n\\n第二句😀\""]);
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "tool", "tool", "end", "user", "assistant", "end"]);
    assert_eq!((field(&lines[4], &["reason"]), field(&lines[7], &["reason"])), ("interrupted".into(), "completed".into()));
    assert!(!r.dir.join("work/ran.txt").exists() && r.core.take_back(s).flat().is_empty());
    assert!(fake.bodies()[1].contains("第二句😀"));

    r.seen.clear();
    r.core.prompt(s, "再跑一次", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text=\"开始\\n\"")));
    r.core.prompt(s, "不发的，结尾是中文", &mut r.lp);
    r.core.send_now(s, &mut r.lp);
    r.core.cancel(s, &mut r.lp);
    r.pump(|seen| ends(seen) == 1);
    assert!(!r.core.busy(s) && r.core.take_back(s).flat() == "不发的，结尾是中文" && fake.bodies().len() == 3);
}

/// 还没有轮到打断，那一轮自己先做完了：由等着的几句开的下一轮不打断。
#[test]
fn a_turn_that_ends_by_itself_does_not_take_the_next_one_with_it() {
    let (go, held) = gate();
    let fake = serve_held(held, |_, n| {
        let whole = text_reply(if n == 0 { "讲完了" } else { "收到😀" });
        let cut = whole.windows(13).position(|w| w == b"finish_reason").unwrap();
        Canned { parts: vec![whole[..cut].to_vec(), whole[cut..].to_vec()], gap_ms: 0, hold: false }
    });
    let mut r = rig("s-send-now-end", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "讲个故事", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text ")));
    // 硬盘这时忙着：收完的回答写不进文件。
    let stuck = disk::tests::stall();
    drop(go);
    let hear = |r: &mut Rig, token| {
        let seen = &mut r.seen;
        r.core.on_event(Event { token }, &mut r.lp, &mut |s, u| note(seen, show(s, u)));
    };
    // 回答收完了，还差写进文件的一步。
    while let St::Req(q) = &r.core.sessions[s.0 as usize].st {
        let mut own = Loop::new();
        own.set(q.conn.fd(), 0, q.conn.interest());
        own.wait(&mut Vec::new());
        hear(&mut r, K_NET | s.0);
    }
    r.core.prompt(s, "赶上收尾的一句，结尾是中文", &mut r.lp);
    r.core.send_now(s, &mut r.lp);
    disk::tests::go_on(stuck);
    hear(&mut r, ev::LANDED);
    assert_eq!(r.seen[r.seen.len() - 2..], ["0 end EndTurn -", "0 user \"赶上收尾的一句，结尾是中文\""]);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
}

/// 不经核心的事件循环（里面排着别的事，不许先轮到），只等这个会话的连接上有动静就让核心处理，直到回合结束。
fn drive_net(r: &mut Rig, s: SessionId) {
    let t0 = fmt::mono_ms();
    while !ended(&r.seen) && !matches!(r.core.sessions[s.0 as usize].st, St::Start) {
        assert!(fmt::mono_ms() - t0 < 60_000, "回合没有结束：{:#?}", r.seen);
        // 回答收完以后回合还差一步：等它写进文件。
        let mut token = ev::LANDED;
        if let St::Req(q) = &r.core.sessions[s.0 as usize].st {
            let mut own = Loop::new();
            own.set(q.conn.fd(), 0, q.conn.interest());
            own.wait(&mut Vec::new());
            token = K_NET | s.0;
        }
        disk::wait();
        let seen = &mut r.seen;
        r.core.on_event(Event { token }, &mut r.lp, &mut |s, u| note(seen, show(s, u)));
    }
}

#[test]
fn a_turn_ending_on_an_error_keeps_the_waiting_message() {
    // 回答说到一半，放行以后对面把连接关了。
    let (go, held) = gate();
    let fake = serve_held(held, |_, _| {
        let mut head = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
        head.extend_from_slice(format!("data: {HALF_TEXT}\n\n").as_bytes());
        Canned { parts: vec![head, b"\n".to_vec()], gap_ms: 0, hold: false }
    });
    let mut r = rig("s-wait-err", &fake, false);
    opt::RETRIES.set(0);
    let s = r.new_session();
    r.core.prompt(s, "讲个故事", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text ")));
    // 话说出口了、掐断还没轮到，这时回答先出了错。
    r.core.prompt(s, "这句赶上了出错，结尾是中文", &mut r.lp);
    drop(go);
    drive_net(&mut r, s);
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn \"the reply ended before it was finished\"");
    // 排着的那一下掐断轮到时回合已经没了：什么都不发生。
    let n = r.seen.len();
    let mut events = Vec::new();
    r.lp.wait(&mut events);
    for &e in &events {
        r.core.on_event(e, &mut r.lp, &mut |_, _| panic!("不该再有更新"));
    }
    assert!(!r.core.busy(s) && r.seen.len() == n);
    assert_eq!(fake.bodies().len(), 1);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "end"]);
    assert_eq!(r.core.take_back(s).flat(), "这句赶上了出错，结尾是中文");
    assert_eq!(r.core.take_back(s).flat(), "");
    drop(r);

    // 同样的先后，但回答是正常收完的：不退回，接着开下一回合把它送出去。
    let (go, held) = gate();
    let fake = serve_held(held, |_, n| {
        let whole = text_reply(if n == 0 { "讲完了" } else { "收到" });
        let cut = whole.windows(13).position(|w| w == b"finish_reason").unwrap();
        Canned { parts: vec![whole[..cut].to_vec(), whole[cut..].to_vec()], gap_ms: 0, hold: false }
    });
    let mut r = rig("s-wait-done", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "讲个故事", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text ")));
    r.core.prompt(s, "这句赶上了收尾，结尾是中文", &mut r.lp);
    drop(go);
    drive_net(&mut r, s);
    assert_eq!(r.core.take_back(s).flat(), "", "回合接着跑，没有可退的");
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    assert_eq!(labels(&r.seen), ["0 text \"讲完了\"", "0 end EndTurn -", "0 user \"这句赶上了收尾，结尾是中文\"", "0 text \"收到\"", "0 end EndTurn -"]);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "end", "user", "assistant", "end"]);
    assert_eq!(fake.bodies().len(), 2);
}

#[test]
fn a_command_ending_and_a_message_arriving_in_the_same_round_make_one_request() {
    for message_first in [true, false] {
        let fake = one_command(shell_args("echo $$ > pid; echo 跑完了 > done.txt; echo 好", ""));
        let mut r = rig(if message_first { "s-wait-race1" } else { "s-wait-race2" }, &fake, false);
        let s = r.new_session();
        r.core.prompt(s, "跑一条", &mut r.lp);
        r.pump(started);
        assert!(!r.seen.iter().any(|l| l.contains("Completed")));
        // 事件先攒着不处理，攒到命令退出的信号也到了：它的输出和它的结束就在同一轮里。别的测试起的进程退出也是这个信号，所以先看它自己退出了没有。
        let mut events: Vec<Event> = Vec::new();
        let t0 = fmt::mono_ms();
        let over = |pid: String| pid.trim().parse().is_ok_and(|pid| crate::base::peek::state(pid) == Some('Z'));
        while !std::fs::read_to_string(r.dir.join("work/pid")).is_ok_and(over) {
            assert!(fmt::mono_ms() - t0 < 60_000, "命令没有退出");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        while !events.iter().any(|e| e.token == ev::SIGNAL | sys::SIGCHLD as u32) {
            assert!(fmt::mono_ms() - t0 < 60_000, "命令没有退出");
            std::thread::sleep(std::time::Duration::from_millis(20));
            r.lp.wait(&mut events);
        }
        let said = "和命令的结束撞在一起，结尾是中文";
        if message_first {
            r.core.prompt(s, said, &mut r.lp);
        }
        for &e in &events {
            let seen = &mut r.seen;
            r.core.on_event(e, &mut r.lp, &mut |s, u| note(seen, show(s, u)));
        }
        assert!(r.seen.iter().any(|l| l.contains("upd 1/c1 Completed")), "命令的结束应当就在这一轮里：{:#?}", r.seen);
        if !message_first {
            r.core.prompt(s, said, &mut r.lp);
        }
        r.pump(ended);
        let bodies = fake.bodies();
        assert_eq!(bodies.len(), 2, "先后 {message_first}");
        assert_eq!(bodies[1].matches(said).count(), 1);
        assert_eq!(field(&bodies[1], &["messages", "2", "role"]), "tool");
        assert_eq!(field(&bodies[1], &["messages", "3", "content"]), said);
        assert_eq!(r.seen.iter().filter(|l| l.starts_with("0 user ")).count(), 1);
        let lines = r.log_lines(s);
        assert_eq!(kinds(&lines), ["user", "assistant", "tool", "user", "assistant", "end"]);
        assert_eq!(lines.iter().filter(|l| l.contains(said)).count(), 1);
        assert_eq!(std::fs::read_to_string(r.dir.join("work/done.txt")).unwrap(), "跑完了\n");
        assert_eq!(r.core.take_back(s).flat(), "");
    }
}

#[test]
fn errors_end_the_turn_and_are_recorded() {
    let fake = serve(|_, n| {
        Canned::whole(match n {
            0 => "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 21\r\n\r\n{\"error\":\"慢一点\"}".as_bytes().to_vec(),
            1 => {
                let mut v = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
                v.extend_from_slice("data: {\"choices\":[{\"delta\":{\"content\":\"半截😀\"}}]}\n\n".as_bytes());
                v
            }
            _ => text_reply("好"),
        })
    });
    let mut r = rig("s-err", &fake, false);
    opt::RETRIES.set(0);
    let s = r.new_session();
    r.core.prompt(s, "一", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" end ")));
    assert_eq!(r.seen, ["0 end EndTurn \"HTTP 429: 慢一点\""]);
    // 流到一半断了：半截留在日志里。
    r.core.prompt(s, "二", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    assert_eq!(r.seen[1..], ["0 text \"半截😀\"", "0 end EndTurn \"the reply ended before it was finished\""]);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "end", "user", "assistant", "end"]);
    assert_eq!((field(&lines[1], &["reason"]), field(&lines[1], &["error"])), ("error".into(), "HTTP 429: 慢一点".into()));
    r.core.prompt(s, "三", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 3);
    let body = fake.bodies()[2].clone();
    let first = field(&body, &["messages", "0", "content"]);
    assert!(first.ends_with("一\n<turn-ended reason=\"error\">This turn stopped on an error.</turn-ended>\n二"), "{first}");
    assert_eq!(field(&body, &["messages", "2", "content"]), "<turn-ended reason=\"error\">This turn stopped on an error.</turn-ended>\n三");
    // 连不上、没有 TLS
    drop(r);
    let dead = Fake { port: 1, ..Default::default() };
    let mut r = rig("s-err2", &dead, false);
    opt::RETRIES.set(0);
    let s = r.new_session();
    r.core.prompt(s, "喂", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" end ")));
    let refused = "0 end EndTurn \"cannot connect to the provider: Connection refused\"";
    assert_eq!(r.seen, [refused]);
    r.core.conf.route_mut().url = "https://127.0.0.1:1/v1".into();
    r.core.prompt(s, "喂", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    assert_eq!(r.seen[1], if cfg!(feature = "tls") { refused } else { "0 end EndTurn \"this build has no https support; the url must start with http://\"" });
}

#[test]
fn shell_statuses_timeout_and_leftover_children() {
    let calls = [
        ("c1", shell_args("exit 3", "")),
        ("c2", shell_args("true", "")),
        ("c3", shell_args("echo 半行; sleep 20", ",\"timeout\":300")),
        ("c4", shell_args("kill -TERM $$", "")),
        // 命令退出了，后台的孙进程还攥着管道：不等它。
        ("c5", shell_args("sleep 20 & echo 留了个后台", "")),
        ("c6", shell_args("echo \"[${TESTHOST_KEY-}][${MY_TOKEN-}][$PLAIN][${TESTHOST_TOOL_PATH-}][$TERM][$TESTHOST_MODEL]\"; pwd", "")),
        ("c7", "{\"command\":".to_owned()),
        // 经文件一次写出来：Android 的 `printf` 分几次写，`a` 先单独到了就会当成文字。
        ("c8", shell_args("printf 'a\\0b\\n' > nul; cat nul; echo 字", "")),
        // 命令是在参数原文里就地解出来、就地交给系统的：转义、多字节的字、成对的代理、不在最前面的键、键两边的空白。
        ("c9", shell_args("echo \"引号\\\"和\\\\反斜杠\t制表😀\"; echo \"[${_command:-没了}][$PAGER]\"", "")),
        ("c10", "{ \"description\" : \"跑一下\" ,\n \"timeout\":5000, \"command\" :  \"echo \\ud83d\\ude00\\u4e2d，结尾是中文\" }".to_owned()),
        ("c11", "{\"command\":\"echo 前半\\u0000后半\",\"description\":\"带 NUL\"}".to_owned()),
        ("c12", "{\"command\":\"\",\"description\":\"空的\"}".to_owned()),
    ];
    let fake = serve(move |_, n| {
        let list: Vec<(&str, &str, &str)> = calls.iter().map(|(id, a)| (*id, "shell", a.as_str())).collect();
        Canned::whole(if n == 0 { call_reply(&list) } else { text_reply("完") })
    });
    // SAFETY: 这些测试排队跑，别的线程这时不读写环境变量。
    unsafe {
        std::env::set_var("TESTHOST_KEY", "不该传下去");
        std::env::set_var("MY_TOKEN", "不该传下去");
        std::env::set_var("PLAIN", "照传");
        std::env::set_var("TESTHOST_TOOL_PATH", "/没有 😀");
        std::env::set_var("PAGER", "less");
    }
    let mut r = rig("s-shell", &fake, false);
    let s = r.new_session();
    // 能放后台的会话里，到了时限的 c3 会挪过去（见后台命令的测试）。
    r.core.single_turn(s, 0);
    let t0 = fmt::mono_ms();
    r.core.prompt(s, "跑一串", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" end ")));
    assert!(fmt::mono_ms() - t0 < 15_000, "有命令被等到了头");
    let lines = r.log_lines(s);
    let out = |i: usize| (field(&lines[1 + i], &["ok"]), field(&lines[1 + i], &["output"]));
    assert_eq!(out(1), ("false".into(), "Exit status 3\n".into()));
    assert_eq!(out(2), ("true".into(), "No output\n".into()));
    assert_eq!(out(3), ("false".into(), "半行\nStopped at the 300 ms timeout.\n".into()));
    assert_eq!(out(4), ("false".into(), "Killed by signal 15\n".into()));
    assert_eq!(out(5), ("true".into(), "留了个后台\n".into()));
    assert_eq!(out(6), ("true".into(), format!("[][][照传][/没有 😀][dumb][供应商/模型]\n{}\n", r.dir.join("work").canonicalize().unwrap().display())));
    assert_eq!(out(7), ("false".into(), "The arguments for \"shell\" are not a JSON object.\n".into()));
    assert_eq!(out(8), ("true".into(), "[... 4 bytes of binary data ...]\n字\n".into()));
    assert_eq!(out(9), ("true".into(), "引号\"和\\反斜杠\t制表😀\n[没了][cat]\n".into()));
    assert_eq!(out(10), ("true".into(), "😀中，结尾是中文\n".into()));
    assert_eq!(out(11), ("false".into(), ["Could not run ", BASH, ": the command contains a NUL character.\n"].concat()));
    assert_eq!(out(12), ("true".into(), "No output\n".into()));
    // 不是 JSON 对象的参数在日志里记成 {}，请求里也是。
    assert_eq!(field(&lines[1], &["calls", "6", "args"]), "{}");
    assert_eq!(field(&fake.bodies()[1], &["messages", "1", "tool_calls", "6", "function", "arguments"]), "{}");
    // 含二进制字节的那一段输出不作为增量发。
    assert!(!r.seen.iter().any(|l| l.contains("InProgress") && l.contains("text=\"a")));
    assert!(r.seen.iter().any(|l| l == "0 upd 1/c3 InProgress title=- raw=- delta=- text=\"半行\\n\""));
}

/// 看过的图存一份：文件后来改了、删了，历史里还是原来那张，请求前面的部分一个字节都不变。已经有的不再写；存不下来的照样看得了，
/// 每次从原来的文件里读；不留在硬盘上的会话什么都不写。
#[test]
fn a_viewed_picture_is_kept_and_stays_the_one_that_was_seen() {
    let fake = serve(|_, n| {
        Canned::whole(match n {
            0 | 3 => call_reply(&[("v1", "view", "{\"path\":\"图.png\"}"), ("v2", "view", "{\"path\":\"又一张.png\"}")]),
            5 | 7 => call_reply(&[("v3", "view", "{\"path\":\"图.png\"}")]),
            _ => text_reply("看过了😀"),
        })
    });
    let mut r = rig("s-kept", &fake, true);
    let s = r.new_session();
    let picture = |side: u8, rest: &str| [b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\0\0\0", &[side, 0, 0, 0, 2, 8, 2, 0, 0, 0][..], rest.as_bytes()].concat();
    let (path, twin) = (r.dir.join("work/图.png"), r.dir.join("work/又一张.png"));
    let first = picture(3, "原来的，结尾是中文😀");
    std::fs::write(&path, &first).unwrap();
    std::fs::write(&twin, &first).unwrap();
    let ends = |seen: &[String]| seen.iter().filter(|l| l.contains(" end ")).count();
    r.core.prompt(s, "看看", &mut r.lp);
    r.pump(|seen| ends(seen) == 1);
    let images = |r: &Rig, s, i: usize| field(&r.log_lines(s)[i], &["images"]);
    let blob = field(&images(&r, s, 2), &["0", "blob"]);
    // 一样的内容只有一份，名字是内容的 SHA-256，只有自己能读；没有留下写到一半的。
    assert_eq!((blob.len(), field(&images(&r, s, 3), &["0", "blob"])), (64, blob.clone()));
    let kept = r.dir.join("data/blobs").join(&blob[..2]).join(&blob);
    // 它所在的目录里几样，`blobs` 里几样：临时文件直接放在 `blobs` 里。
    let files = || [kept.parent(), kept.ancestors().nth(2)].map(|d| std::fs::read_dir(d.unwrap()).unwrap().count());
    let was = fsx::stat(&kept).unwrap();
    assert_eq!((std::fs::read(&kept).unwrap(), files()), (first.clone(), [1, 1]));
    assert_eq!([&kept, kept.parent().unwrap()].map(crate::base::peek::mode), ["600", "700"]);
    let (prog, args) = if cfg!(target_os = "macos") { ("shasum", &["-a", "256"][..]) } else { ("sha256sum", &[][..]) };
    let sum = std::process::Command::new(prog).args(args).arg(&path).output().unwrap().stdout;
    assert!(sum.starts_with(blob.as_bytes()), "{}", String::from_utf8_lossy(&sum));

    // 改成一样长的，再删掉。
    let before = fake.bodies()[1].clone();
    let front = &before[..before.rfind("],\"tools\":[").unwrap()];
    assert_eq!(front.matches("data:image/png;base64,").count(), 2);
    std::fs::write(&path, picture(4, "改过的，结尾是中文😀")).unwrap();
    r.core.prompt(s, "再说", &mut r.lp);
    r.pump(|seen| ends(seen) == 2);
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, &first).unwrap();
    std::fs::remove_file(&twin).unwrap();
    std::fs::write(&twin, picture(5, "第二张")).unwrap();
    // 再看一遍原来的那张：已经有的那一份没有动过。改过的那张另有一份。
    r.core.prompt(s, "再看一遍", &mut r.lp);
    r.pump(|seen| ends(seen) == 3);
    assert!(fsx::stat(&kept).unwrap() == was && files() == [1, 2]);
    assert!(fake.bodies()[2..=4].iter().all(|b| b.starts_with(front)));

    // 存不下来：`blobs` 的位置被一个文件占了。
    std::fs::rename(r.dir.join("data/blobs"), r.dir.join("data/挪开")).unwrap();
    std::fs::write(r.dir.join("data/blobs"), "").unwrap();
    r.core.prompt(s, "看不同的", &mut r.lp);
    r.pump(|seen| ends(seen) == 4);
    let n = r.log_lines(s).len();
    let at = (0..n).rfind(|&i| r.log_lines(s)[i].contains("\"images\"")).unwrap();
    assert_eq!((field(&images(&r, s, at), &["0", "blob"]), field(&images(&r, s, at), &["0", "size"])), ("<none>".into(), first.len().to_string()));
    assert_eq!(fake.bodies()[6].matches("data:image/png;base64,").count(), 1, "{}", fake.bodies()[6]);
    std::fs::remove_file(r.dir.join("data/blobs")).unwrap();

    r.core.choose(None, None, true);
    let s = r.new_session();
    r.core.prompt(s, "不留下来的", &mut r.lp);
    r.pump(|seen| ends(seen) == 5);
    assert_eq!(fake.bodies()[8].matches("data:image/png;base64,").count(), 1);
    assert!(!r.dir.join("data/blobs").exists());
}

/// 正在存的时候打断：回合当场停下，不接着存，也不再记什么，会话照常往下走。
#[test]
fn interrupting_while_a_picture_is_being_kept_stops_at_once() {
    let args = shell_args("while [ ! -e 停好了 ]; do sleep 0.01; done", "");
    let fake = serve(move |_, n| Canned::whole(if n == 0 { call_reply(&[("c1", "shell", &args), ("v2", "view", "{\"path\":\"图.gif\"}")]) } else { text_reply("好的") }));
    let mut r = rig("s-kept-stop", &fake, true);
    let s = r.new_session();
    std::fs::write(r.dir.join("work/图.gif"), b"GIF89a\x0a\0\x14\0\0\0").unwrap();
    r.core.prompt(s, "看看", &mut r.lp);
    // 趁命令跑着让写盘线程停下，后面那张图一直存不完。停好了命令才结束。
    let (mut stuck, ready) = (None, r.dir.join("work/停好了"));
    r.spin(|_, seen| {
        if stuck.is_none() && seen.iter().any(|l| l.contains("upd 1/c1 InProgress title=\"跑一下😀\"")) {
            assert!(!seen.iter().any(|l| l.contains("upd 1/v2 InProgress title=\"")), "{seen:#?}");
            stuck = Some(disk::tests::stall());
            std::fs::write(&ready, "").unwrap();
        }
        seen.iter().any(|l| l.contains("upd 1/v2 InProgress title=\""))
    });
    r.core.cancel(s, &mut r.lp);
    r.spin(|_, seen| ended(seen));
    assert!(r.seen.last().unwrap().contains(" end Cancelled"), "{:#?}", r.seen);
    drop(stuck);
    disk::wait();
    assert!(!r.dir.join("data/blobs").exists());
    r.seen.clear();
    r.core.prompt(s, "接着说", &mut r.lp);
    r.pump(ended);
    let kinds: Vec<_> = r.log_lines(s).iter().map(|l| field(l, &["k"])).collect();
    assert_eq!(kinds, ["user", "assistant", "tool", "tool", "end", "user", "assistant", "end"]);
    assert_eq!(field(&r.log_lines(s)[3], &["output"]), prompt::CANCELLED_BEFORE);
    // 命令做完了；没有轮到的那一条记着是打断的，不是出了错。
    let lines = r.log_lines(s);
    assert_eq!([2, 3].map(|i| field(&lines[i], &["cancelled"]) == "true"), [false, true], "{lines:?}");
    let bits: Vec<_> = r.core.log(s).entries()[2..4].iter().map(|e| e.flags & (log::FAILED | log::CANCELLED)).collect();
    assert_eq!(bits, [0, log::FAILED | log::CANCELLED]);
}

/// 请求次数到了：最后一次回答里的命令跑完才停，日志照打断收尾，下一次打开接得上。没有成、说到一半断了、再来的那几次不算；正好说完的不算到了。
#[test]
fn a_turn_stops_when_its_requests_are_used_up() {
    let one = |n: usize| call_reply(&[(["c1", "c2"][n], "shell", &shell_args("echo 跑完了😀", ""))]);
    let fake = serve(move |_, n| match n {
        1 => Canned::whole(b"HTTP/1.1 503 X\r\nContent-Length: 0\r\n\r\n".to_vec()),
        2 => Canned::whole(format!("HTTP/1.1 200 OK\r\n\r\ndata: {HALF_TEXT}\n\n").into_bytes()),
        0 | 3 => Canned::whole(one(n / 3)),
        _ => Canned::whole(text_reply("好")),
    });
    let mut r = rig("s-max", &fake, false);
    r.core.second_ms = SECOND_MS;
    let s = r.new_session();
    r.core.single_turn(s, 2);
    r.core.prompt(s, "一直做", &mut r.lp);
    r.pump(ended);
    assert_eq!((r.seen.last().unwrap().as_str(), fake.bodies().len()), ("0 end MaxRequests -", 4), "{:#?}", r.seen);
    let kinds = |r: &Rig| -> Vec<String> { r.log_lines(s).iter().map(|l| field(l, &["k"])).collect() };
    assert_eq!(kinds(&r), ["user", "assistant", "tool", "assistant", "user", "assistant", "tool", "end"]);
    assert_eq!(field(&r.log_lines(s)[6], &["output"]), "跑完了😀\n");
    assert_eq!(field(&r.log_lines(s)[7], &["reason"]), "interrupted");
    // 再说一句：重新数，一次就说完的照常结束。
    r.core.single_turn(s, 1);
    r.seen.clear();
    r.core.prompt(s, "说完", &mut r.lp);
    r.pump(ended);
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    assert_eq!(fake.bodies().len(), 5);
}

/// 说好的次数是一个会话自己的：两个会话各数各的，配置里子代理的那一项不跟着变。
#[test]
fn how_many_requests_a_turn_may_make_is_the_sessions_own() {
    let fake = serve(|_, _| Canned::whole(call_reply(&[("c1", "shell", &shell_args("true", ""))])));
    let mut r = rig("s-max-two", &fake, false);
    r.core.second_ms = SECOND_MS;
    let steps = opt::AGENT_STEPS.get();
    let (a, b) = (r.new_session(), r.new_session());
    (r.core.single_turn(a, 2), r.core.single_turn(b, 4));
    for s in [a, b] {
        r.core.prompt(s, "一直做😀", &mut r.lp);
        r.pump(|seen| seen.last().is_some_and(|l| l == &format!("{} end MaxRequests -", s.0)));
    }
    let made = |s| kinds(&r.log_lines(s)).iter().filter(|k| *k == "assistant").count();
    assert_eq!((made(a), made(b), opt::AGENT_STEPS.get()), (2, 4, steps));
}

#[test]
fn view_results_and_reloading_a_session() {
    let fake = serve(|_, n| {
        Canned::whole(match n {
            0 => call_reply(&[("v1", "view", "{\"path\":\"笔记.txt\"}"), ("v2", "view", "{\"path\":\"图.png\"}")]),
            _ => text_reply("看过了"),
        })
    });
    let mut r = rig("s-view", &fake, true);
    let s = r.new_session();
    std::fs::write(r.dir.join("work/笔记.txt"), "一\n二😀\n").unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR".to_vec();
    png.extend_from_slice(&[0, 0, 0, 3, 0, 0, 0, 2, 8, 2, 0, 0, 0]);
    std::fs::write(r.dir.join("work/图.png"), &png).unwrap();
    r.core.prompt(s, "看看", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" end ")));
    assert!(r.seen.iter().any(|l| l == "0 upd 1/v1 Completed title=- raw=- delta=- text=\"1\\t一\\n2\\t二😀\\n\""), "{:#?}", r.seen);
    assert!(r.seen.iter().any(|l| l == "0 upd 1/v1 InProgress title=\"view\" raw=\"{\\\"path\\\":\\\"笔记.txt\\\"}\" delta=- text=-"));
    let body = fake.bodies()[1].clone();
    assert_eq!(field(&body, &["messages", "3", "content"]), "The tool returned only images or files, in the next message.\n");
    assert_eq!(field(&body, &["messages", "4", "content", "0", "text"]), "Images and files returned by the tool calls above.\n");
    let url = field(&body, &["messages", "4", "content", "1", "image_url", "url"]);
    assert!(url.starts_with("data:image/png;base64,iVBORw0KGgo"), "{url}");
    assert_eq!(url.len(), 22 + png.len().div_ceil(3) * 4);
    let id = r.core.id(s).to_owned();
    let before = r.log_lines(s);
    drop(r);

    // 另一个进程（这里是另一个 Core）接着这个会话说：事实不重复带，历史照旧发。
    let mut r = rig("s-view", &fake, false);
    // rig 会清目录：把数据目录指回刚才那一份是做不到的，所以这里另起一份日志来验重开。
    let s = r.new_session();
    let id2 = r.core.id(s).to_owned();
    let dir = r.dir.join("data/sessions").join(&id2);
    let mut text = before.join("\n");
    text.push('\n');
    text = text.replace(&id, &id2);
    // 末尾去掉 end，再加半行：像是写到一半程序没了。
    let cut = text[..text.len() - 1].rfind('\n').unwrap() + 1;
    text.truncate(cut);
    text.push_str("{\"k\":\"assistant\",\"text\":\"写到一");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("log.jsonl"), &text).unwrap();
    disk::wait();
    drop(r);
    let one = ev::ONE.lock().unwrap_or_else(|e| e.into_inner());
    let base = dir.parent().unwrap().parent().unwrap().to_path_buf();
    let conf = Conf { route: Route::to(fake.url(), "供应商/模型", "high", "").into(), system: "系统提示😀".into(), data: base, ..Conf::default() };
    opt::VISION.set(0);
    opt::CONTEXT.set(0);
    let mut core = Core::with(conf);
    let mut lp = Loop::new();
    lp.signals(&[sys::SIGCHLD]);
    assert!(core.load_session("../../etc", &mut lp).is_err());
    assert!(core.load_session("01234567-89ab-7def-8123-456789abcdef", &mut lp).is_err());
    let s = core.load_session(&id2, &mut lp).unwrap();
    assert_eq!(core.load_session(&id2, &mut lp).unwrap(), s);
    // 没写完的半行截掉了，「没走完」的结束记录接在最后一个完整的行后面。
    assert_eq!(core.log(s).len(), 6);
    assert!(!std::fs::read_to_string(dir.join("log.jsonl")).unwrap().contains("写到一"));
    core.prompt(s, "接着说", &mut lp);
    let mut seen = Vec::new();
    let mut events = Vec::new();
    lp.timer(15_000, WATCHDOG);
    while !seen.iter().any(|l: &String| l.contains(" end ")) {
        events.clear();
        lp.wait(&mut events);
        for &e in &events {
            assert!(e.token != WATCHDOG);
            core.on_event(e, &mut lp, &mut |s, u| note(&mut seen, show(s, u)));
        }
    }
    drop(one);
    let line = |i: usize| String::from_utf8(core.log(s).line(i)).unwrap();
    assert_eq!(field(&line(5), &["reason"]), "aborted");
    // 环境没变：这一句不再带事实。
    assert_eq!(field(&line(6), &["context"]), "<none>");
    assert_eq!(field(&line(6), &["text"]), "接着说");
    let body = fake.bodies().last().unwrap().clone();
    assert!(json::valid(&body));
    assert_eq!(field(&body, &["messages", "0", "content"]), "系统提示😀");
    // 这个模型看不了图：图换成占位的一句，没有另加的 user。
    assert_eq!(field(&body, &["messages", "4", "content"]), "An image was attached here, but this model cannot view images.");
    assert_eq!(field(&body, &["messages", "5", "role"]), "assistant");
    assert_eq!(field(&body, &["messages", "6", "content"]), "<turn-ended reason=\"aborted\">TestHost stopped unexpectedly and this turn did not finish.</turn-ended>\n接着说");
    let head = String::from_utf8_lossy(&fake.requests.lock().unwrap().last().unwrap()[..300]).into_owned();
    assert!(!head.contains("Authorization"));
}

/// 时间写到分钟：同一分钟里再说一句什么都不带，过了一分钟，只多时间那一行。十分钟一档的旧写法重开以后照样认得，接着说的那一句也只补这一行。
#[test]
fn the_time_is_told_again_when_the_minute_changed_and_nothing_else_is() {
    let fake = serve(|_, _| Canned::whole(text_reply("好，结尾是中文")));
    let mut r = rig("s-minute", &fake, false);
    let mut s = r.new_session();
    let told = |r: &mut Rig, s| {
        let (n, start) = (r.log_lines(s).len(), CLOCK.get());
        r.core.prompt(s, "再说一句😀", &mut r.lp);
        r.spin(|core, _| !core.busy(s));
        assert_eq!(CLOCK.get(), start);
        field(&r.log_lines(s)[n], &["context"])
    };
    let env = |now: i64, line: &str| {
        let (mut time, mut zone) = (String::new(), String::new());
        fmt::stamp(now, fmt::utc_offset(now).unwrap(), &mut time, &mut zone);
        assert!(line.starts_with(&format!("<env time=\"{time}\" timezone=\"{zone}\" cwd=\"")) && line.ends_with("\"/>"), "{line}");
        time
    };
    let start = CLOCK.get() / 60 * 60;
    CLOCK.set(start);
    let first = told(&mut r, s);
    env(start, first.lines().find(|l| l.starts_with("<env ")).unwrap());
    CLOCK.set(start + 59);
    assert_eq!(told(&mut r, s), "<none>");
    CLOCK.set(start + 60);
    let next = told(&mut r, s);
    let time = env(start + 60, next.strip_suffix('\n').unwrap());
    assert_eq!(told(&mut r, s), "<none>");
    // 以前写下的是一档。
    let (id, path) = (r.core.id(s).to_owned(), r.log_path(s));
    let log = std::fs::read_to_string(&path).unwrap();
    let old = log.replace(&time, &format!("{time}–23:59"));
    assert_eq!(log.matches(&time).count(), 1);
    r.restart();
    std::fs::write(&path, &old).unwrap();
    fsx::cool(&path);
    s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.spin(|core, _| !core.loading(s));
    assert_eq!(told(&mut r, s), next);
    assert!(fake.bodies().last().unwrap().contains(&format!("{time}–23:59")), "说过的不改写");
}

#[test]
fn a_log_changed_from_outside_is_rescanned_before_each_request() {
    // 第二回合的命令把第一回合的三行从日志里删掉，换了一个文件。
    let args = shell_args("cd \"$TESTHOST_SESSION_LOG\"; sed 1,3d log.jsonl > new; mv new log.jsonl; echo 删了", "");
    let a2 = args.clone();
    let fake = serve(move |_, n| Canned::whole(if n == 1 { call_reply(&[("call_9", "shell", &a2)]) } else { text_reply("好的，结尾是中文") }));
    let mut r = rig("s-outside", &fake, false);
    let s = r.new_session();
    let path = r.dir.join("data/sessions").join(r.core.id(s)).join("log.jsonl");
    r.core.prompt(s, "第一句", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.starts_with("0 end")).count() == 1);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "end"]);

    r.core.prompt(s, "把前面的删掉", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.starts_with("0 end")).count() == 2);
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    // 命令的结果、后面的回答都写进了新的那个文件，内存里的索引和它一致。
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "tool", "assistant", "end"]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), lines.join("\n") + "\n");
    assert_eq!(field(&lines[2], &["output"]), "删了\n");
    let bodies = fake.bodies();
    assert!(bodies.iter().all(|b| json::valid(b)));
    // 删了以后的那次请求里没有第一回合。这一句写下时第一句还在，所以它前面没带事实。
    assert_eq!(field(&bodies[2], &["messages", "0", "content"]), "把前面的删掉");
    assert_eq!(field(&bodies[2], &["messages", "1", "tool_calls", "0", "id"]), "call_9");
    assert_eq!(field(&bodies[2], &["messages", "2", "content"]), "删了\n");
    assert!(json::get(&bodies[2], &["messages", "3"]).is_none());

    // 外面把第二行（带调用的回答）改坏（以中文结尾）：下一次请求里它的位置换成一句说明，它的工具结果没有调用领着、
    // 不发，后面的回答照常带上。
    let mut whole = lines.clone();
    whole[1] = "这一行被改坏了，结尾是中文".into();
    std::fs::write(&path, whole.join("\n") + "\n").unwrap();
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5)).unwrap();
    r.core.prompt(s, "接着说，结尾是中文", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.starts_with("0 end")).count() == 3);
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    let body = fake.bodies().remove(3);
    assert!(json::valid(&body));
    let said = field(&body, &["messages", "0", "content"]);
    assert_eq!(said, "把前面的删掉\n<log-damaged>Line 2 of the session log is not a JSON object and was skipped.</log-damaged>\n");
    assert_eq!((field(&body, &["messages", "1", "role"]), field(&body, &["messages", "1", "content"])), ("assistant".into(), "好的，结尾是中文".into()));
    // 带着事实的那一句已经被删了：重扫以后认出事实没带过，新说的这一句前面补上。
    let tail = field(&body, &["messages", "2", "content"]);
    assert!(tail.starts_with("The local machine runs ") && tail.ends_with(" --help`.\n接着说，结尾是中文"), "{tail}");
    assert!(json::get(&body, &["messages", "3"]).is_none());
    // 文件里坏行还在原处，新的几行接在最后。
    let disk = std::fs::read_to_string(&path).unwrap();
    assert!(disk.starts_with(&(whole.join("\n") + "\n{\"k\":\"user\",\"context\":")), "{disk}");
    assert_eq!(kinds(&r.log_lines(s)), ["user", "<none>", "tool", "assistant", "end", "user", "assistant", "end"]);

    // 日志文件被删：照空日志接着跑，不崩。
    std::fs::remove_file(&path).unwrap();
    r.core.prompt(s, "文件没了", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.starts_with("0 end")).count() == 4);
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "end"]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), lines.join("\n") + "\n");
    let body = fake.bodies().last().unwrap().clone();
    assert!(field(&body, &["messages", "0", "content"]).ends_with(" --help`.\n文件没了"));
    assert!(json::get(&body, &["messages", "1"]).is_none());
    assert_eq!(r.core.take_back(s).flat(), "", "以前的回合里说的早就写成了，不还");

    // 整个会话目录被删：重新建，照样回答。
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    r.core.prompt(s, "目录也没了", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.starts_with("0 end")).count() == 5);
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    assert_eq!((fake.bodies().len(), r.log_lines(s).len()), (6, 3));
}

#[test]
fn buffers_a_long_call_passed_through_are_not_kept() {
    // 一条几十 kB 的命令（以中文结尾）：解它的参数、拼它的记录、把它发回去用过的缓冲，回合结束后都不留着。
    let args = shell_args(&format!("true # {}", "很长的注释，结尾是中文".repeat(1500)), "");
    let a2 = args.clone();
    let fake = serve(move |_, n| Canned::pieces(&if n == 0 { call_reply(&[("call_1", "shell", &a2)]) } else { text_reply("好了") }, 4096));
    let mut r = rig("s-long-call", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "跑一条很长的命令", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.starts_with("0 end")));
    let lines = r.log_lines(s);
    assert_eq!(field(&lines[1], &["calls", "0", "args"]), args);
    assert_eq!(field(&lines[2], &["ok"]), "true");
    assert_eq!(field(&fake.bodies()[1], &["messages", "1", "tool_calls", "0", "function", "arguments"]), args);
    let kept = [r.core.tmp.capacity(), r.core.rec.capacity(), r.core.io.len()];
    assert!(kept.iter().all(|&c| c <= 16 * 1024), "{kept:?}");
}

#[test]
fn a_command_writing_faster_than_it_is_read_leaves_the_loop_turning() {
    // 甲的命令不停地写，比读得快，管道永远不空。时限 1.5 秒的到了照样停；没有时限的，乙说一句话、走完一轮，再打断甲。
    for timed in [true, false] {
        let flood = shell_args("yes 输出压力，结尾是中文", if timed { ",\"timeout\":1500" } else { "" });
        let fake = serve(move |req, _| {
            let body = String::from_utf8_lossy(req).into_owned();
            Canned::whole(if body.contains("我是乙") {
                text_reply("乙的回答")
            } else if body.contains("\"role\":\"tool\"") {
                text_reply("甲做完了")
            } else {
                call_reply(&[("c1", "shell", &flood)])
            })
        });
        let mut r = rig("s-flood", &fake, false);
        let (a, b) = (r.new_session(), r.new_session());
        if timed {
            r.core.single_turn(a, 0);
        }
        let t0 = fmt::mono_ms();
        r.core.prompt(a, "我是甲", &mut r.lp);
        // 输出的增量不留（几百 MB）：只数字节。一次事件里读个没完的话，在回调里就认出来，不等到卡死。
        let (mut events, mut bytes, mut most, mut asked, mut cut) = (Vec::new(), 0, 0, false, false);
        while r.ends(a) == 0 {
            events.clear();
            r.lp.wait(&mut events);
            for &e in &events {
                let (was, told) = (bytes, r.seen.len());
                let seen = &mut r.seen;
                r.core.on_event(e, &mut r.lp, &mut |s, u| {
                    assert!(fmt::mono_ms() - t0 < 60_000, "事件循环被这条命令占住了");
                    match u {
                        Update::ToolCallUpdate { status: ToolStatus::InProgress, text: Some(t), .. } => bytes += t.len(),
                        _ => seen.push(show(s, u)),
                    }
                });
                // 命令结束的那一次把管道里剩下的都读完，不算：到了时限的，结果要等文件写完才来，所以看是不是时限。
                if r.seen.len() == told && e.token >> 24 != K_TIME >> 24 {
                    most = most.max(bytes - was);
                }
            }
            if bytes > 0 && !timed && !asked {
                asked = true;
                r.core.prompt(b, "我是乙", &mut r.lp);
            }
            if r.ends(b) == 1 && !cut {
                cut = true;
                r.core.cancel(a, &mut r.lp);
            }
        }
        // 一次事件至多读 64 kB，读满以前的最后一次可能多出一块缓冲。看字节不看时间：机器忙不忙都一样。
        assert!(most > 0 && most <= (64 << 10) + r.core.io.len(), "一次事件读了 {most} 字节");
        if !timed {
            assert!(cut && r.seen.last().unwrap() == "0 end Cancelled -", "{:?}", r.seen);
            continue;
        }
        let took = fmt::mono_ms() - t0;
        assert!((1500..20_000).contains(&took), "超时是 1.5 秒，用了 {took} 毫秒");
        let out = field(&r.log_lines(a)[2], &["output"]);
        assert!(out.starts_with("输出压力，结尾是中文\n") && out.contains(" characters. ") && out.ends_with("/jobs/j1.out)\nStopped at the 1500 ms timeout.\n"), "{}", &out[out.len() - 200..]);
        assert!(bytes > 1 << 20, "{bytes}");
    }

    // Android 上没有 python3，下面这一段测不了。
    if cfg!(target_os = "android") {
        return;
    }
    // 命令退出时管道里还留着很多（它把管道调大了，写满就走）：一个字节也不少。
    // 这个用户名下的管道占得多时系统不给调大（EPERM）：那就照平常的大小写，退出时留在管道里的少一些，要查的事不变。
    let big = "import fcntl, os\ntry: fcntl.fcntl(1, 1031, 1 << 20)\nexcept OSError: pass\nos.write(1, b'x' * 900000 + '\\n最后一行，结尾是中文\\n'.encode())";
    let fake = one_command(shell_args(&format!("python3 -c \"{big}\""), ""));
    let mut r = rig("s-flood-exit", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "跑", &mut r.lp);
    r.pump(ended);
    let out = field(&r.log_lines(s)[2], &["output"]);
    assert!(out.contains("x\n最后一行，结尾是中文\n(Showed the start and end of 900012 characters. Full output: /"), "{}", &out[out.len() - 200..]);
}

#[test]
fn a_command_longer_than_the_system_takes_is_refused_with_its_length() {
    // 命令经一条环境变量交给 shell，系统对单条的长度有上限（Linux 上是 32 页）。正好到上限的照常跑，多一个字节的不起进程。
    let max = sys::arg_limit() - "_command=".len() - 1;
    let head = "echo 跑了，结尾是中文 # ";
    let fits = format!("{head}{}", "x".repeat(max - head.len()));
    let (a1, a2) = (shell_args(&fits, ""), shell_args(&format!("{fits}y"), ""));
    let fake = serve(move |_, n| Canned::whole(if n == 0 { call_reply(&[("c1", "shell", &a1), ("c2", "shell", &a2)]) } else { text_reply("好") }));
    let mut r = rig("s-long-command", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "跑", &mut r.lp);
    r.pump(ended);
    let lines = r.log_lines(s);
    assert_eq!((field(&lines[2], &["ok"]), field(&lines[2], &["output"])), ("true".into(), "跑了，结尾是中文\n".into()));
    assert_eq!((field(&lines[3], &["ok"]), field(&lines[3], &["output"])), ("false".into(), format!("The command is {} bytes long. The limit is {max} bytes.\n", max + 1)));
}

#[test]
fn dropping_the_core_kills_and_reaps_the_commands_still_running() {
    // 两个会话各跑着一条命令，命令各带一个后台的孙进程；程序退出时 Core 被丢掉。
    let args = shell_args("sleep 300 & echo $$ $! > pids; echo 起来了; sleep 300", "");
    let fake = serve(move |_, _| Canned::whole(call_reply(&[("c1", "shell", &args)])));
    let mut r = rig("s-exit", &fake, false);
    let mut pids = Vec::new();
    for n in 0..2 {
        let cwd = r.dir.join(["work", "work2"][n]);
        std::fs::create_dir_all(&cwd).unwrap();
        let s = r.core.new_session(&cwd).unwrap();
        r.core.prompt(s, "跑", &mut r.lp);
        r.pump(|seen| seen.iter().filter(|l| l.contains("text=\"起来了\\n\"")).count() == n + 1);
        pids.extend(std::fs::read_to_string(cwd.join("pids")).unwrap().split_whitespace().map(str::to_owned));
    }
    let alive = |pid: &String| crate::base::peek::alive(pid.parse().unwrap());
    assert!(pids.len() == 4 && pids.iter().all(alive), "{pids:?}");
    drop(r);
    // 命令自己是当场回收的；孙进程被杀以后归别人回收，等它一下。
    let t0 = fmt::mono_ms();
    while pids.iter().any(alive) {
        assert!(fmt::mono_ms() - t0 < 60_000, "还活着：{:?}", pids.iter().filter(|p| alive(p)).collect::<Vec<_>>());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// 改了配置，下一次请求里的说明和做的事都是新的；正在收的那次回答照旧收完。
#[test]
fn the_next_request_says_and_does_what_the_settings_say() {
    let args = shell_args("sleep 300; echo 不该到这里", "");
    // 自己写着时限：跑多久看机器忙不忙，不照改小了的默认值。
    let look = shell_args("env | grep -c -e '^HOME=' -e '^PATH='; echo \"$0\"", ",\"timeout\":60000");
    let (go, held) = gate();
    let fake = serve_held(held, move |req, n| match n {
        // 边说边改：想的收到了，调用还没有来。
        0 => {
            let whole = call_reply(&[("c1", "shell", &args)]);
            let cut = whole.windows(10).position(|w| w == b"tool_calls").unwrap();
            Canned { parts: vec![whole[..cut].to_vec(), whole[cut..].to_vec()], gap_ms: 0, hold: false }
        }
        1 => Canned::whole(call_reply(&[("c2", "shell", &look)])),
        3 => Canned::whole(format!("HTTP/1.1 500 X\r\nContent-Length: 3000\r\n\r\n{}", "错".repeat(1000)).into_bytes()),
        _ => Canned::whole(text_reply(if body_of(req).is_empty() { "" } else { "好" })),
    });
    let mut r = rig("s-settings", &fake, false);
    let s = r.new_session();
    opt::TITLE_CHARS.set(3);
    r.core.prompt(s, "标题是中文😀", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("thought")));
    opt::TIMEOUT_MS.set(300);
    opt::TIMEOUT_MAX_MS.set(70_000);
    opt::WAKEUP_MIN_S.set(7);
    opt::ERROR_BYTES.set(256);
    r.core.conf.route_mut().set(false, ".headers", "['User-Agent: other/1.0 (x)']").unwrap();
    r.core.conf.shell = "sh".into();
    r.core.conf.hidden_env = "home".into();
    drop(go);
    r.pump(ended);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "tool", "assistant", "tool", "assistant", "end"]);
    assert_eq!(field(&lines[2], &["output"]), "Stopped at the 300 ms timeout.\n");
    let sh = field(&lines[4], &["output"]);
    assert!(sh.starts_with("1\n/") && sh.ends_with("/sh\n"), "{sh}");
    let said = |usual: u32, most: u32, wake: u32| (format!("up to {most}. Default {usual}."), format!("At least {wake}."));
    let (old, new) = (said(120_000, 600_000, 60), said(300, 70_000, 7));
    let requests = fake.requests.lock().unwrap().clone();
    for (n, req) in requests.iter().enumerate() {
        let (text, want, agent) = (String::from_utf8(req.clone()).unwrap(), if n == 0 { &old } else { &new }, if n == 0 { prompt::word(prompt::word::AGENT) } else { "other/1.0 (x)" });
        assert!(text.contains(&want.0) && text.contains(&want.1) && text.contains(&format!("\r\nUser-Agent: {agent}\r\n")), "第 {n} 次：{text}");
        assert!(json::valid(&body_of(req)));
    }
    let meta = std::fs::read_to_string(r.dir.join("data/sessions").join(r.core.id(s)).join("meta.json")).unwrap();
    assert_eq!(field(&meta, &["preview"]), "标题是");
    // 出错的回应只留这么多字节：85 个完整的字，断在半个字上的那一个字节显示成 `�`。
    r.seen.clear();
    opt::RETRIES.set(0);
    r.core.prompt(s, "再来", &mut r.lp);
    r.pump(ended);
    assert_eq!(r.seen, [format!("0 end EndTurn \"HTTP 500: {}\"", "错".repeat(85) + "�")]);
}

#[test]
fn the_turn_ends_when_the_reply_is_done_even_if_the_connection_stays_open() {
    // 回应没有长度、不分块（读到对方关连接才算完），对方说完了不关连接。
    let said = |events: &[&str]| {
        let mut v = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n".to_vec();
        for e in events {
            v.extend_from_slice(format!("data: {e}\n\n").as_bytes());
        }
        v
    };
    let text = r#"{"choices":[{"delta":{"content":"说完了，结尾是中文"}}]}"#;
    let stop = r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#;
    let usage = r#"{"choices":[],"usage":{"prompt_tokens":7,"completion_tokens":3}}"#;
    let fake = serve(move |_, n| {
        // 头一回 `[DONE]` 到了；第二回只有 `finish_reason` 和用量，`[DONE]` 一直不来；第三回话说到一半就没下文了。
        let all = [text, stop, usage, "[DONE]"];
        Canned { parts: vec![said(&all[..[4, 3, 1][n.min(2)]])], gap_ms: 0, hold: true }
    });
    let mut r = rig("s-held-open", &fake, false);
    let s = r.new_session();
    let t0 = fmt::mono_ms();
    r.core.prompt(s, "一", &mut r.lp);
    r.pump(ended);
    assert_eq!(r.seen, ["0 text \"说完了，结尾是中文\"", "0 meta 供应商/模型 7 3 0", "0 usage 10/100000", "0 end EndTurn -"]);
    assert!(fmt::mono_ms() - t0 < 8000, "`[DONE]` 到了就该当场收尾");
    // `[DONE]` 不来：说完以后再等一小会儿（测试里是 300 毫秒）就照说完了收尾，不算错。
    r.seen.clear();
    let t0 = fmt::mono_ms();
    r.core.prompt(s, "二", &mut r.lp);
    r.pump(ended);
    assert!((300..8000).contains(&(fmt::mono_ms() - t0)), "等多久照配置，默认是十秒");
    assert_eq!(r.seen, ["0 text \"说完了，结尾是中文\"", "0 meta 供应商/模型 7 3 0", "0 usage 10/100000", "0 end EndTurn -"]);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "end", "user", "assistant", "end"]);
    assert_eq!(field(&r.log_lines(s)[5], &["reason"]), "completed");
    // 没说完（没有 `finish_reason`）就没了下文：一直等，不自己掐；人来打断。
    r.seen.clear();
    r.core.prompt(s, "三", &mut r.lp);
    r.pump(|seen| !seen.is_empty());
    r.lp.timer(1500, WATCHDOG - 1);
    let mut events = Vec::new();
    while !events.iter().any(|e: &Event| e.token == WATCHDOG - 1) {
        events.clear();
        r.lp.wait(&mut events);
        for &e in &events {
            let seen = &mut r.seen;
            r.core.on_event(e, &mut r.lp, &mut |s, u| note(seen, show(s, u)));
        }
    }
    assert_eq!(r.seen, ["0 text \"说完了，结尾是中文\""]);
    assert!(r.core.busy(s));
    r.core.cancel(s, &mut r.lp);
    r.pump(ended);
    assert_eq!(r.seen.last().unwrap(), "0 end Cancelled -");
}

#[test]
fn an_error_in_the_stream_ends_the_turn_at_once() {
    // 对方报完错不关连接，也没有 `[DONE]`：当场收尾。错误单独一行的、和用量、`finish_reason` 同一行的都一样；这一行的用量不报。
    let text = r#"{"choices":[{"delta":{"content":"说到一半，结尾是中文"}}],"usage":{"prompt_tokens":7,"completion_tokens":3}}"#;
    let alone = r#"{"error":{"message":"上游断了😀"}}"#;
    let mixed = r#"{"choices":[{"delta":{"content":""},"finish_reason":"error"}],"usage":{"prompt_tokens":90},"error":{"message":"上游断了😀"}}"#;
    let fake = serve(move |_, n| stalled(&[text, [alone, mixed][n.min(1)], r#"{"choices":[{"delta":{"content":"后面的不看"}}]}"#]));
    let mut r = rig("s-stream-error", &fake, false);
    opt::RETRIES.set(0);
    // 当成说完了、还要等 `[DONE]` 的，等不到头。
    opt::DONE_WAIT_MS.set(600_000);
    let s = r.new_session();
    for turn in 0..2 {
        r.seen.clear();
        r.core.prompt(s, "说", &mut r.lp);
        r.pump(ended);
        assert_eq!(r.seen, ["0 text \"说到一半，结尾是中文\"", "0 meta 供应商/模型 7 3 0", "0 usage 10/100000", "0 end EndTurn \"上游断了😀\""]);
        let lines = &r.log_lines(s)[turn * 3..];
        assert_eq!(kinds(lines), ["user", "assistant", "end"]);
        assert_eq!((field(&lines[1], &["usage", "input"]), field(&lines[2], &["error"])), ("7".into(), "上游断了😀".into()));
    }
}

#[test]
fn a_reply_that_only_sends_keep_alives_for_a_while_is_waited_for() {
    // 中转站攒齐了才发：五秒里只有保活的注释行，然后才出字。照样等到，不报错。
    let fake = serve(|_, _| {
        let mut parts = vec![b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n".to_vec()];
        parts.extend(std::iter::repeat_n(b": keep-alive\n\n".to_vec(), 5));
        parts.push("data: {\"choices\":[{\"delta\":{\"content\":\"等到了，结尾是中文\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".as_bytes().to_vec());
        Canned { parts, gap_ms: 1000, hold: false }
    });
    let mut r = rig("s-keep-alive", &fake, false);
    let s = r.new_session();
    let t0 = fmt::mono_ms();
    r.core.prompt(s, "慢慢来", &mut r.lp);
    // 这一回合比平常的看门狗久：自己转循环。
    let mut events = Vec::new();
    while !ended(&r.seen) {
        assert!(fmt::mono_ms() - t0 < 30_000);
        events.clear();
        r.lp.wait(&mut events);
        for &e in &events {
            let seen = &mut r.seen;
            r.core.on_event(e, &mut r.lp, &mut |s, u| note(seen, show(s, u)));
        }
    }
    // 对方没报用量：是哪个模型照样说，窗口用了多少不说。
    assert_eq!(r.seen, ["0 text \"等到了，结尾是中文\"", "0 meta 供应商/模型 0 0 0", "0 end EndTurn -"]);
    assert!(fmt::mono_ms() - t0 >= 5000);
}

/// 回答还没有字、只来了空白的时候又来思考：思考照样进日志，界面上显示过的和日志里记的一样。空白再多也只留开头一小截。
/// 从头到尾只有空白的回答和以前一样，算说完了，原样记下来。
#[test]
fn blanks_before_the_first_word_neither_close_the_thought_nor_pile_up() {
    let delta = |key: &str, s: &str| format!(r#"{{"choices":[{{"delta":{{"{key}":{}}}}}]}}"#, quote(s));
    let (text, thought) = (|s: &str| delta("content", s), |s: &str| delta("reasoning_content", s));
    let call = r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"shell","arguments":"{\"command\":\"true\"}"}}]}}]}"#.to_owned();
    let cases = [
        (vec![thought("先想😀"), text("\n\n"), thought("再想，结尾是中文"), text("\n"), text(" 答😀")], "先想😀再想，结尾是中文", "\n\n\n 答😀"),
        (vec![text("\n\u{3000}"), thought("后想😀"), text("答，结尾是中文")], "后想😀", "\n\u{3000}答，结尾是中文"),
        (vec![text("\n\n"), thought("想😀"), call], "想😀", "\n\n"),
        (vec![thought("想😀"), text(" \n")], "想😀", " \n"),
        (vec![text(" \n")], "<none>", " \n"),
    ];
    for ((events, thoughts, said), done) in cases.iter().flat_map(|c| [(c, true), (c, false)]) {
        let mut events: Vec<&str> = events.iter().map(String::as_str).collect();
        events.push(r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#);
        events.extend(done.then_some("[DONE]"));
        let reply = sse(&events);
        let fake = serve(move |_, n| Canned::pieces(&if n == 0 { reply.clone() } else { text_reply("好") }, 23));
        let mut r = rig("s-blank-first", &fake, false);
        let s = r.new_session();
        r.core.prompt(s, "说", &mut r.lp);
        r.pump(ended);
        let line = &r.log_lines(s)[1];
        assert_eq!((field(line, &["reasoning"]).as_str(), field(line, &["text"]).as_str()), (*thoughts, *said), "{events:?}");
        let shown: String = r.seen.iter().filter_map(|l| l.strip_prefix("0 thought ")).map(|t| t.trim_matches('"')).collect();
        assert_eq!(shown, thoughts.trim_start_matches("<none>"), "{events:?}");
    }

    let blank = text(&" \n\u{3000}\n".repeat(1000));
    let mut events = vec![blank.as_str(); 100];
    let last = text("总算有字了，结尾是表情😀");
    events.push(&last);
    events.push("[DONE]");
    let reply = sse(&events);
    let fake = serve(move |_, _| Canned::whole(reply.clone()));
    let mut r = rig("s-blank-pile", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "说", &mut r.lp);
    r.pump(ended);
    let line = &r.log_lines(s)[1];
    assert!(field(line, &["text"]).trim_start() == "总算有字了，结尾是表情😀" && line.len() < 4096, "{} 字节", line.len());
}

#[test]
fn an_empty_reply_is_an_error_and_is_not_logged() {
    // 模型什么都没说就说完了：算出错，日志里不记。以前的版本记过的（一条没有字的回答）照样读，下一次请求里没有它。
    let fake = serve(|_, n| Canned::whole(if n == 0 { sse(&[r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#, "[DONE]"]) } else { text_reply("好") }));
    let mut r = rig("s-empty-reply", &fake, false);
    opt::BAD_REPLY_RETRIES.set(0);
    let s = r.new_session();
    r.core.prompt(s, "一", &mut r.lp);
    r.pump(ended);
    assert_eq!(r.seen, ["0 end EndTurn \"the reply was empty\""]);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "end"]);
    let path = r.dir.join("data/sessions").join(r.core.id(s)).join("log.jsonl");
    let old = std::fs::read_to_string(&path).unwrap().replace("{\"k\":\"end\",\"reason\":\"error\"", "{\"k\":\"assistant\",\"usage\":{\"input\":1},\"at\":1}\n{\"k\":\"end\",\"reason\":\"completed\"");
    std::fs::write(&path, old).unwrap();
    r.core.prompt(s, "二", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    let body = fake.bodies()[1].clone();
    assert!(body.contains(r#"一\n二"}],"tools":"#) && !body.contains("assistant"), "{body}");
}

// ---- schedule_wakeup：到点时会话空闲、在想、在出字、在跑命令、待送一格里有话、同一批里人按了 Enter、刚被打断 ----

/// 测试里「一秒」算这么多毫秒：最短的 60 秒成了 300 毫秒。
const SECOND_MS: u64 = 5;
const TICK: u32 = 0x7F00_00FF;

fn wake_args(delay: &str, prompt: &str) -> String {
    format!(r#"{{"delay_seconds":{delay},"prompt":{},"reason":"等一会儿😀"}}"#, quote(prompt))
}

/// 到点交给模型的那一块。
fn task(id: &str, prompt: &str) -> String {
    format!("<scheduled-task id=\"{id}\">\n{prompt}\n</scheduled-task>\n")
}

/// 请求体里最后一条消息的角色和内容。
fn last_message(body: &str) -> (String, String) {
    let n = (0..).find(|i| json::get(body, &["messages", &i.to_string()]).is_none()).unwrap() - 1;
    let i = n.to_string();
    (field(body, &["messages", &i, "role"]), field(body, &["messages", &i, "content"]))
}

impl Rig {
    /// 再转 `ms` 毫秒事件循环（定时器叫醒它，不忙等）。
    fn idle_for(&mut self, ms: u64) {
        let until = fmt::mono_ms() + ms;
        self.lp.timer(ms, TICK);
        self.pump(|_| fmt::mono_ms() >= until);
    }

    /// 挂着的定时这就到点：不真等那么久，机器再忙也不会在别的事做完以前自己到。
    fn due(&mut self, s: SessionId) {
        assert!(self.waits(s));
        self.lp.timer_boot(1, K_WAKE | s.0);
    }

    /// 定时还挂着。会话的那一格和循环的定时器一同有、一同没有：没有了就不会再到点。
    fn waits(&self, s: SessionId) -> bool {
        let on = self.core.sessions[s.0 as usize].wake.is_some();
        assert_eq!(on, self.lp.armed(K_WAKE | s.0));
        on
    }

    fn turns_ended(&self) -> usize {
        self.seen.iter().filter(|l| l.contains(" end ")).count()
    }
}

#[test]
fn a_wakeup_due_while_idle_opens_a_turn_by_itself() {
    let args = wake_args("-5", "看看 CI😀");
    let fake = serve(move |req, n| {
        Canned::whole(match n {
            0 => call_reply(&[("w1", "schedule_wakeup", &args)]),
            _ if body_of(req).contains("<scheduled-task") => text_reply("醒来看过了"),
            _ => text_reply("定好了"),
        })
    });
    let mut r = rig("s-wake-idle", &fake, false);
    r.core.second_ms = SECOND_MS;
    let s = r.new_session();
    let t0 = fmt::mono_ms();
    r.core.prompt(s, "一分钟后看看 CI", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 1);
    assert!(!r.core.busy(s));
    let result = r.seen.iter().find(|l| l.contains("upd 1/w1 Completed")).unwrap().clone();
    assert!(result.contains("text=\"Next iteration at ") && result.ends_with(".\""), "{result}");
    // 界面要的：挂着的几点到，就是说给模型的那个时刻；到过点就没有了。
    let (jobs, at) = r.core.standing(s);
    let mut told = String::from("Next iteration at ");
    fmt::local_minute(at.unwrap(), &mut told);
    assert!(jobs == 0 && result.contains(&told), "{told} / {result}");
    // 空闲着到点：自己开一个回合，头收到的头一条是那一句。
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    assert!(fmt::mono_ms() - t0 >= 60 * SECOND_MS, "不早于到点");
    let at = r.seen.iter().position(|l| l == "0 end EndTurn -").unwrap();
    assert_eq!(labels(&r.seen[at + 1..]), [format!("0 user {:?}", task("t1", "看看 CI😀")).as_str(), "0 text \"醒来看过了\"", "0 end EndTurn -"]);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "tool", "assistant", "end", "user", "assistant", "end"]);
    assert_eq!((field(&lines[5], &["text"]), field(&lines[5], &["woke"])), (task("t1", "看看 CI😀"), "t1".into()));
    assert!(lines[5].contains(r#"</scheduled-task>\n","woke":"t1","at":"#), "{}", lines[5]);
    // 索引里记着它是到点交进来的；人说的那一句没有这一位。
    let flags: Vec<bool> = r.core.log(s).entries().iter().map(|e| e.flags & log::WOKE != 0).collect();
    assert_eq!(flags, [false, false, false, false, false, true, false, false]);
    let bodies = fake.bodies();
    assert_eq!(bodies.len(), 3);
    let (role, content) = last_message(&bodies[2]);
    assert!(role == "user" && content.ends_with(&task("t1", "看看 CI😀")), "{content}");
    assert!(bodies[0].contains(r#""name":"schedule_wakeup""#));
    // 到过点了：不再来第二次。
    assert_eq!(r.core.standing(s), (0, None));
    r.idle_for(80 * SECOND_MS);
    assert_eq!(fake.bodies().len(), 3);
    let meta = std::fs::read_to_string(r.dir.join("data/sessions").join(r.core.id(s)).join("meta.json")).unwrap();
    assert_eq!((field(&meta, &["turns"]), field(&meta, &["preview"])), ("2".into(), "一分钟后看看 CI".into()));
}

#[test]
fn a_wakeup_due_while_a_command_runs_waits_for_it_behind_the_waiting_message() {
    let (wake, cmd) = (wake_args("1", "到点了"), gated("echo 好"));
    let fake = serve(move |_, n| Canned::whole(if n == 0 { call_reply(&[("w1", "schedule_wakeup", &wake), ("c1", "shell", &cmd)]) } else { text_reply("都知道了") }));
    let mut r = rig("s-wake-cmd", &fake, false);
    r.core.second_ms = SECOND_MS;
    let s = r.new_session();
    r.core.prompt(s, "定个时再跑命令", &mut r.lp);
    r.pump(started);
    r.core.prompt(s, "人在命令跑着时说的", &mut r.lp);
    // 过了到点：命令照跑，什么都不发，那一句不在待送一格里（那一格只放人说的话）。
    r.idle_for(100 * SECOND_MS);
    assert!(matches!(r.core.sessions[s.0 as usize].st, St::Tool(_)));
    assert_eq!(r.waiting(s), "人在命令跑着时说的");
    assert_eq!(fake.bodies().len(), 1);
    assert!(!r.seen.iter().any(|l| l.starts_with("0 user ")));
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.pump(ended);
    // 跟着同一次请求走：先结果，再人说的，再到点的那一句；一个回合。
    assert_eq!(r.ends(s), 1);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "tool", "tool", "user", "user", "assistant", "end"]);
    assert_eq!((field(&lines[3], &["ok"]), field(&lines[3], &["output"])), ("true".into(), "好\n".into()));
    assert_eq!((field(&lines[4], &["text"]), field(&lines[4], &["woke"])), ("人在命令跑着时说的".into(), "<none>".into()));
    assert_eq!((field(&lines[5], &["text"]), field(&lines[5], &["woke"])), (task("t1", "到点了"), "t1".into()));
    let bodies = fake.bodies();
    assert_eq!(bodies.len(), 2);
    let (role, content) = last_message(&bodies[1]);
    assert!(role == "user" && content.contains("人在命令跑着时说的") && content.ends_with(&task("t1", "到点了")), "{content}");
}

#[test]
fn a_wakeup_due_while_the_model_thinks_or_writes_does_not_cut_it() {
    // 第二次回答先想再说，一小段一小段地来，到点落在它中间；第三种是说到一半连接断了（出错）。
    for broken in [false, true] {
        let wake = wake_args("1", "看一眼");
        let fake = serve(move |req, n| {
            let body = body_of(req);
            match n {
                0 => Canned::whole(call_reply(&[("w1", "schedule_wakeup", &wake)])),
                _ if body.contains("<scheduled-task") => Canned::whole(text_reply("醒来看过了")),
                _ => {
                    let think = r#"{"choices":[{"delta":{"reasoning_content":"慢慢想，结尾是中文"}}]}"#;
                    let mut all = sse(&[think, think, think, r#"{"choices":[{"delta":{"content":"一个字一个字地说完，结尾是表情😀"}}]}"#, r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#, "[DONE]"]);
                    if broken {
                        all.truncate(all.len() - 60);
                    }
                    let mut c = Canned::pieces(&all, all.len() / 8 + 1);
                    c.gap_ms = 80;
                    c
                }
            }
        });
        let mut r = rig(if broken { "s-wake-reply-err" } else { "s-wake-reply" }, &fake, false);
        opt::RETRIES.set(0);
        r.core.second_ms = SECOND_MS;
        let s = r.new_session();
        r.core.prompt(s, "定个时", &mut r.lp);
        r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
        let lines = r.log_lines(s);
        let first_end = r.seen.iter().position(|l| l.contains(" end ")).unwrap();
        if broken {
            assert!(r.seen[first_end].starts_with("0 end EndTurn \""), "{:?}", r.seen[first_end]);
            assert_eq!(kinds(&lines), ["user", "assistant", "tool", "assistant", "end", "user", "assistant", "end"]);
        } else {
            // 没有被掐断：回答说完了，这一回合正常结束，到点的那一句再开下一回合。
            assert_eq!(r.seen[first_end], "0 end EndTurn -");
            assert_eq!(kinds(&lines), ["user", "assistant", "tool", "assistant", "end", "user", "assistant", "end"]);
            assert_eq!(field(&lines[3], &["text"]), "一个字一个字地说完，结尾是表情😀");
        }
        assert_eq!(field(&lines[5], &["text"]), task("t1", "看一眼"));
        assert_eq!(labels(&r.seen[first_end + 1..]), [format!("0 user {:?}", task("t1", "看一眼")).as_str(), "0 text \"醒来看过了\"", "0 end EndTurn -"]);
        // 到点的时候第二次请求还在收：只发了三次。
        assert_eq!(fake.bodies().len(), 3);
    }
}

#[test]
fn enter_in_the_same_round_as_a_wakeup_goes_first_and_shares_the_request() {
    let fake = serve(|_, _| Canned::whole(text_reply("一起回了")));
    let mut r = rig("s-wake-enter", &fake, false);
    r.core.second_ms = SECOND_MS;
    let s = r.new_session();
    // 挂上一个（直接动会话，省掉一次回答），让它和人按 Enter 落在同一批事件里。
    r.core.sessions[s.0 as usize].wake = Some(Wake { id: 1, given: 0, at: 0, prompt: "到点".into(), pace: Pace::Once, why: String::new() });
    r.core.prompt(s, "人说的", &mut r.lp);
    let seen = &mut r.seen;
    r.core.on_event(Event { token: K_WAKE | s.0 }, &mut r.lp, &mut |s, u| note(seen, show(s, u)));
    r.pump(ended);
    assert_eq!(r.ends(s), 1);
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "user", "assistant", "end"]);
    assert_eq!((field(&lines[0], &["text"]), field(&lines[1], &["text"])), ("人说的".into(), task("t1", "到点")));
    assert_eq!(fake.bodies().len(), 1);
    // 人这一边挨着的两块并成一条消息，中间隔一个换行。
    assert!(last_message(&fake.bodies()[0]).1.ends_with(&format!("人说的\n{}", task("t1", "到点"))));
}

#[test]
fn interrupting_keeps_the_wakeup_and_a_due_one_opens_the_next_turn() {
    let fresh = || {
        let (wake, cmd) = (wake_args("1", "到点了"), shell_args("echo 开始; sleep 300", ""));
        serve(move |req, n| {
            Canned::whole(match n {
                0 => call_reply(&[("w1", "schedule_wakeup", &wake), ("c1", "shell", &cmd)]),
                _ if body_of(req).contains("<scheduled-task") => text_reply("醒来看过了"),
                _ => text_reply("好"),
            })
        })
    };
    let fake = fresh();
    let mut r = rig("s-wake-cancel", &fake, false);
    r.core.second_ms = SECOND_MS;
    let s = r.new_session();
    r.core.prompt(s, "定个时再跑命令", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text=\"开始\\n\"")));
    // 一：到点以前打断：挂着的照旧到点，自己开一个回合。
    r.core.cancel(s, &mut r.lp);
    r.pump(ended);
    assert_eq!(r.seen.last().unwrap(), "0 end Cancelled -");
    assert!(r.core.withdraw(s, &mut r.lp).is_none());
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    assert_eq!(kinds(&r.log_lines(s))[4..], ["end", "user", "assistant", "end"]);
    assert_eq!(fake.bodies().len(), 2);

    drop(r);

    // 二：到点时命令在跑、人也说了一句，接着打断：到点的那一句再开一个回合，不带人说的，也不等头来取
    //（会话在后台时没有人取）；人说的那一句一直留着，什么时候取都在。
    let fake = fresh();
    let mut r = rig("s-wake-cancel-due", &fake, false);
    r.core.second_ms = SECOND_MS;
    let s = r.new_session();
    r.core.prompt(s, "定个时再跑命令", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text=\"开始\\n\"")));
    r.core.prompt(s, "人说的，要退回来", &mut r.lp);
    r.idle_for(100 * SECOND_MS);
    r.core.cancel(s, &mut r.lp);
    r.pump(ended);
    assert_eq!(r.seen.last().unwrap(), "0 end Cancelled -");
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    assert_eq!((r.core.take_back(s).flat(), r.core.take_back(s).flat()), ("人说的，要退回来".into(), String::new()));
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "tool", "tool", "end", "user", "assistant", "end"]);
    assert!(!lines.iter().any(|l| l.contains("人说的，要退回来")));
    assert_eq!(field(&lines[5], &["text"]), task("t1", "到点了"));

    drop(r);

    // 三：到点开的回合模型还什么都没做就被打断：不撤那一句（它不是人说的）。
    let fake = serve(|req, _| {
        if body_of(req).contains("<scheduled-task") {
            Canned { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true }
        } else {
            Canned::whole(text_reply("好"))
        }
    });
    let mut r = rig("s-wake-withdraw", &fake, false);
    r.core.second_ms = SECOND_MS;
    let s = r.new_session();
    r.core.sessions[s.0 as usize].wake = Some(Wake { id: 1, given: 0, at: 0, prompt: "到点".into(), pace: Pace::Once, why: String::new() });
    r.lp.timer(0, K_WAKE | s.0);
    r.pump(|_| !fake.requests.lock().unwrap().is_empty());
    r.core.cancel(s, &mut r.lp);
    r.pump(ended);
    assert!(r.core.withdraw(s, &mut r.lp).is_none());
    assert_eq!(kinds(&r.log_lines(s)), ["user", "end"]);
}

#[test]
fn one_wakeup_per_session_moved_stopped_and_gone_with_the_process() {
    // 挂一个、再调一次改到 120 秒并换一句：只到点一次，是后一句、编号不变。
    let calls = [wake_args("60", "甲"), r#"{"delay_seconds":120,"prompt":"乙"}"#.to_owned()];
    let fake = serve(move |req, n| {
        Canned::whole(match n {
            0 => call_reply(&[("w1", "schedule_wakeup", &calls[0]), ("w2", "schedule_wakeup", &calls[1])]),
            _ if body_of(req).contains("<scheduled-task") => text_reply("醒了"),
            _ => text_reply("好"),
        })
    });
    let mut r = rig("s-wake-move", &fake, false);
    r.core.second_ms = SECOND_MS;
    let s = r.new_session();
    let t0 = fmt::mono_ms();
    r.core.prompt(s, "定时", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    assert!(fmt::mono_ms() - t0 >= 120 * SECOND_MS, "定时器跟着改过的时刻走");
    assert!(!r.waits(s) && !r.core.busy(s));
    let woke: Vec<String> = r.log_lines(s).iter().filter(|l| l.starts_with(r#"{"k":"user""#) && l.contains("\"woke\"")).map(|l| field(l, &["text"])).collect();
    assert_eq!(woke, [task("t1", "乙")]);
    drop(r);

    // 带 stop 取消：不会到点了；再取消一次说没有。
    let calls = [wake_args("1", "丙"), r#"{"stop":true}"#.to_owned()];
    let fake = serve(move |_, n| Canned::whole(if n == 0 { call_reply(&[("w1", "schedule_wakeup", &calls[0]), ("w2", "schedule_wakeup", &calls[1]), ("w3", "schedule_wakeup", &calls[1])]) } else { text_reply("好") }));
    let mut r = rig("s-wake-stop", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "定时又取消", &mut r.lp);
    r.pump(ended);
    let lines = r.log_lines(s);
    assert_eq!((field(&lines[3], &["output"]), field(&lines[3], &["ok"])), ("Wakeup cancelled.".into(), "true".into()));
    // 这一格旧版只认字符串：写成 null 它就丢掉这一行。没有取消成的不记。
    assert!(lines[3].contains(r#""output":"Wakeup cancelled.","woke":"","at":"#) && !lines[4].contains("\"woke\""), "{lines:#?}");
    assert_eq!((field(&lines[4], &["output"]), field(&lines[4], &["ok"])), ("No wakeup is pending.".into(), "false".into()));
    assert_eq!((r.waits(s), r.turns_ended(), fake.bodies().len()), (false, 1, 2));
    drop(r);

    // 挂着的时候进程没了：重开的会话不恢复。
    let wake = wake_args("1", "丁");
    let fake = serve(move |_, n| Canned::whole(if n == 0 { call_reply(&[("w1", "schedule_wakeup", &wake)]) } else { text_reply("好") }));
    let mut r = rig("s-wake-gone", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "定时", &mut r.lp);
    r.pump(ended);
    assert!(r.waits(s));
    let id = r.core.id(s).to_owned();
    let conf = Conf { route: Route::to(fake.url(), "供应商/模型", "high", "").into(), data: r.dir.join("data"), ..Conf::default() };
    r.core = Core::with(conf);
    r.lp = Loop::new();
    assert!(r.lp.signals(&[sys::SIGCHLD]));
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.spin(|core, _| !core.loading(s));
    assert_eq!((r.waits(s), r.core.busy(s), fake.bodies().len()), (false, false, 2));
}

#[test]
fn two_sessions_wake_on_their_own_and_a_single_turn_session_cannot_wake() {
    let fake = serve(|req, _| {
        let body = body_of(req);
        Canned::whole(match (body.contains("<scheduled-task"), body.contains("tool_call_id")) {
            (true, _) => text_reply("醒了"),
            (false, false) => call_reply(&[("w1", "schedule_wakeup", &wake_args(if body.contains("慢的") { "600" } else { "60" }, "看看"))]),
            (false, true) => text_reply("好"),
        })
    });
    let mut r = rig("s-wake-two", &fake, false);
    r.core.second_ms = SECOND_MS;
    let (a, b) = (r.new_session(), r.new_session());
    r.core.prompt(a, "快的", &mut r.lp);
    r.core.prompt(b, "慢的", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 4);
    assert_eq!((r.ends(a), r.ends(b)), (2, 2));
    for s in [a, b] {
        assert_eq!(kinds(&r.log_lines(s))[5..], ["user", "assistant", "end"]);
    }
    // 慢的那个晚到点。
    let woke_at = |s: SessionId| r.seen.iter().position(|l| l.starts_with(&format!("{} user ", s.0))).unwrap();
    assert!(woke_at(a) < woke_at(b));
    drop(r);

    // 头在这一回合结束后就退出（只问一句的）：答「此会话用不了」，不挂定时器。
    let wake = wake_args("1", "看看");
    let fake = serve(move |_, n| Canned::whole(if n == 0 { call_reply(&[("w1", "schedule_wakeup", &wake)]) } else { text_reply("好") }));
    let mut r = rig("s-wake-single", &fake, false);
    r.core.second_ms = SECOND_MS;
    let s = r.new_session();
    r.core.single_turn(s, 0);
    r.core.prompt(s, "定时", &mut r.lp);
    r.pump(ended);
    let lines = r.log_lines(s);
    assert_eq!((field(&lines[2], &["output"]), field(&lines[2], &["ok"])), ("Wakeups are not available in this session.".into(), "false".into()));
    assert!(r.core.sessions[s.0 as usize].wake.is_none());
    r.idle_for(100 * SECOND_MS);
    assert_eq!(fake.bodies().len(), 2);
}

/// 把一批事件照给的先后交给核心，不经循环。
fn round(r: &mut Rig, s: SessionId, kinds: &[u32]) {
    for kind in kinds {
        let seen = &mut r.seen;
        r.core.on_event(Event { token: kind | s.0 }, &mut r.lp, &mut |s, u| note(seen, show(s, u)));
    }
}

/// 从 `state` 这个状态起照 `ops` 走：`H` 人说一句，`D` 到点，`J` 一条后台命令结束，`.` 过一轮（前后的不在同一批事件里）；这一批里最后来的是
/// `end`：`done` 说完了，`error` 连接断了、不重试（`Start` 是请求发不出去），`broke` 断了、重试一次就好了（`broke` 断在有字的，`thought+broke` 断在只有思考的，
/// `call+broke` 断在思考带着没收全的调用的），`cancel` 人打断；`cancel+` 是打断还没轮到、回合先自己
/// 结束了。头一直不来取（会话在后台）。
/// 交回日志里依次有什么（`H`、`D`、`J`、开头那句 `u`、让模型接着说的那句 `C`、回合结束的原因），头最后取得回什么，一共几次请求。
fn play(state: &'static str, ops: &str, end: &'static str) -> String {
    const SAID: &str = "人说的，结尾是表情😀";
    // `end` 落在第几次请求上：命令的结果是第二次请求；正在收回答时人说的话过了一轮，头一次就被掐断了。
    let target = match state {
        "Tool" => 1,
        "Req" => ops.find('H').is_some_and(|h| ops[h..].contains('.')) as usize,
        _ => 0,
    };
    let cmd = gated("echo 好");
    // 回答的后半截等下面放行：人说的、到点的、打断的都在它前面，机器再忙先后也不变。
    let gate = Arc::new(Mutex::new(()));
    let (held, open) = (gate.lock().unwrap(), gate.clone());
    let fake = serve_held(move || drop(open.lock()), move |_, n| {
        let whole = match end {
            "thought+broke" => sse(&[retry::THINK, DONE]),
            "call+broke" => sse(&[retry::THINK, HALF_CALL, DONE]),
            _ => text_reply("说完了"),
        };
        let cut = whole.windows(13).position(|w| w == b"finish_reason").unwrap();
        let two = |rest: &[u8]| Canned { parts: vec![whole[..cut].to_vec(), rest.to_vec()], gap_ms: 0, hold: false };
        match (state, end) {
            ("Tool", _) if n == 0 => Canned::whole(call_reply(&[("c1", "shell", &cmd)])),
            ("Req", _) if n < target => stalled(&[HALF_TEXT]),
            ("Req", "cancel") if n == target => stalled(&[HALF_TEXT]),
            (_, "error" | "cancel+error") if n == target => two(b"\n"),
            (_, e) if e.ends_with("broke") && n == target => two(b"\n"),
            (_, "done" | "cancel+done") | ("Idle", "cancel") if n == target => two(&whole[cut..]),
            _ => Canned::whole(text_reply("好")),
        }
    });
    let mut r = rig("s-wake-orders", &fake, false);
    opt::RETRIES.set(8 * end.ends_with("broke") as u32);
    r.core.second_ms = SECOND_MS;
    let s = r.new_session();
    let i = s.0 as usize;
    let pid = ops.contains('J').then(|| jobs::spawn(&mut r, s, &wait_for("over")));
    if state != "Idle" {
        r.core.prompt(s, "开头", &mut r.lp);
    }
    // 不等写盘线程：真的程序也不等它，盘慢的时候先后一样。
    match state {
        "Req" => r.spin(|_, seen| seen.iter().any(|l| l.contains(" text ") || l.contains(" thought "))),
        "Tool" => r.spin(|_, seen| started(seen)),
        _ => {}
    }
    for op in ops.chars() {
        match op {
            'H' => r.core.prompt(s, SAID, &mut r.lp),
            'D' => {
                r.core.sessions[i].wake = Some(Wake { id: 1, given: 0, at: 0, prompt: "到点".into(), pace: Pace::Once, why: String::new() });
                round(&mut r, s, &[K_WAKE]);
            }
            'J' => {
                std::fs::write(r.dir.join("work/over"), "").unwrap();
                jobs::until("后台命令退出", || jobs::state(pid.unwrap()) == Some('Z'));
                let seen = &mut r.seen;
                r.core.on_event(Event { token: ev::SIGNAL | sys::SIGCHLD as u32 }, &mut r.lp, &mut |s, u| note(seen, show(s, u)));
            }
            _ => {
                // 至少转 30 毫秒，等到要发的请求发出去了、回答的头一段也到了，或者还在等命令。不该停的停了就不等了，最后比的时候会说。
                let until = fmt::mono_ms() + 30;
                r.lp.timer(30, TICK);
                r.spin(|core, _| {
                    let quiet = match &core.sessions[i] {
                        Session { st: St::Req(q), pending, .. } => q.first.is_some() && pending.is_empty(),
                        Session { st: St::Idle, notes, .. } => notes.is_empty() && core.jobs.is_empty(),
                        Session { st, .. } => matches!(st, St::Tool(_)),
                    };
                    quiet && fmt::mono_ms() >= until
                });
            }
        }
    }
    if end.starts_with("cancel") {
        r.core.cancel(s, &mut r.lp);
    }
    // 都办完了，放行；只有打断的，等回合停了再放：回答不会赶在它前面完。
    let held = (end == "cancel").then_some(held);
    match (state, end) {
        (_, "cancel") => {}
        ("Start", "error") => r.core.conf.route_mut().url.clear(),
        ("Req", _) => drive_net(&mut r, s),
        ("Tool", _) => std::fs::write(r.dir.join("work/go"), "").unwrap(),
        _ => {}
    }
    r.pump(ended);
    drop(held);
    // 接着开的回合都走完；排着没人来开的话到时限也停不下来。
    let t0 = fmt::mono_ms();
    while r.core.busy(s) || !r.core.sessions[i].notes.is_empty() {
        assert!(fmt::mono_ms() - t0 < 60_000, "{state} {ops} {end}：还有排着的");
        r.idle_for(10);
    }
    let row: Vec<String> = r.log_lines(s).iter().filter_map(|l| match (field(l, &["k"]).as_str(), field(l, &["text"])) {
        ("user", t) if t == SAID => Some("H".into()),
        ("user", t) if t == task("t1", "到点") => Some("D".into()),
        ("user", t) if t.starts_with("<command-ended ") => Some("J".into()),
        ("user", t) if t.starts_with("<reply-cut>") => Some("C".into()),
        ("user", _) => Some("u".into()),
        ("end", _) => Some(field(l, &["reason"])),
        _ => None,
    }).collect();
    // 头收到的和日志里的一样多、先后一样；空闲时说的那一句当场进日志，不报给头。
    let told: Vec<&str> = r.seen.iter().filter(|l| l.starts_with("0 user ")).map(|l| if l.contains(SAID) { "H" } else if l.contains("<command-ended ") { "J" } else { "D" }).collect();
    let logged: Vec<&str> = row.iter().map(String::as_str).filter(|k| *k == "D" || *k == "J" || *k == "H" && (state != "Idle" || told.contains(k))).collect();
    assert_eq!(told, logged, "{state} {ops} {end}");
    // 刚开就被打断的那一次还没发出去，不算。
    let sent = fake.requests.lock().unwrap().iter().filter(|q| !q.is_empty()).count();
    format!("{} / 取回「{}」/ {sent}", row.join(" "), r.core.take_back(s).flat().replace(SAID, "H"))
}

#[test]
fn a_persons_words_and_a_due_wakeup_or_report_go_out_or_come_back_exactly_once_in_every_order() {
    let mut bad = Vec::new();
    for (state, orders, wants) in [
        ("Idle", "HD DH", &[("done", "H D completed / 取回「」/ 1"), ("error", "H D error / 取回「」/ 1"), ("cancel", "H interrupted D completed / 取回「」/ 1")][..]),
        ("Idle", "H.D", &[("done", "H completed D completed / 取回「」/ 2"), ("error", "H error D completed / 取回「」/ 2"), ("cancel", "H interrupted D completed / 取回「」/ 2")]),
        // 到点的先开了一回合，人说的把它掐断（出错的那一次也就不算了）；同时又打断的，人说的退回来。
        ("Idle", "D.H", &[("done", "D H completed / 取回「」/ 2"), ("error", "D H completed / 取回「」/ 2"), ("cancel", "D interrupted / 取回「H」/ 1")]),
        ("Start", "HD DH", &[("done", "u H D completed / 取回「」/ 1"), ("error", "u H D error / 取回「」/ 0"), ("cancel", "u interrupted D completed / 取回「H」/ 1")]),
        ("Req", "HD DH D.H", &[("done", "u completed H D completed / 取回「」/ 2"), ("error", "u error D completed / 取回「H」/ 2"), ("cancel", "u interrupted D completed / 取回「H」/ 2")]),
        ("Req", "HD. D.H.", &[("done", "u H D completed / 取回「」/ 2"), ("error", "u H D error / 取回「」/ 2"), ("cancel", "u H D interrupted / 取回「」/ 2")]),
        ("Req", "H.D", &[("done", "u H completed D completed / 取回「」/ 3"), ("error", "u H error D completed / 取回「」/ 3"), ("cancel", "u H interrupted D completed / 取回「」/ 3")]),
        ("Tool", "HD DH H.D D.H", &[("done", "u H D completed / 取回「」/ 2"), ("error", "u H D error / 取回「」/ 2"), ("cancel", "u interrupted D completed / 取回「H」/ 2")]),
        // 打断晚了一步，打断的是接着开的那一回合：话都已经在日志里。
        ("Req", "D", &[("cancel+done", "u completed D interrupted / 取回「」/ 1"), ("cancel+error", "u error D interrupted / 取回「」/ 1")]),
        ("Req", "HD DH", &[("cancel+done", "u completed H D interrupted / 取回「」/ 1"), ("cancel+error", "u error D interrupted / 取回「H」/ 1")]),
        // 断了会重试的：人说的不等，马上跟着去，不用再让模型接着说；到点的跟着下一次重试。
        ("Idle", "HD DH", &[("broke", "H D C completed / 取回「」/ 2")]),
        ("Idle", "H.D", &[("broke", "H C D completed / 取回「」/ 2")]),
        ("Idle", "D.H", &[("broke", "D H completed / 取回「」/ 2")]),
        ("Start", "HD DH", &[("broke", "u H D C completed / 取回「」/ 2")]),
        ("Req", "HD DH D.H", &[("broke", "u H D completed / 取回「」/ 2")]),
        ("Req", "HD. D.H.", &[("broke", "u H D C completed / 取回「」/ 3")]),
        ("Req", "H.D", &[("broke", "u H C D completed / 取回「」/ 3")]),
        ("Tool", "HD DH H.D D.H", &[("broke", "u H D C completed / 取回「」/ 3")]),
        ("Req", "D", &[("cancel+broke", "u interrupted D completed / 取回「」/ 2")]),
        ("Req", "HD DH", &[("cancel+broke", "u interrupted D completed / 取回「H」/ 2")]),
    ] {
        // 断在只有思考的（带着没收全的调用的也是）：先后都一样，只是没有让模型接着说的那一句。
        let quiet = wants.iter().filter(|w| w.0 == "broke").flat_map(|w| ["thought+broke", "call+broke"].map(|e| (e, w.1.replace(" C", ""))));
        let wants: Vec<(&'static str, String)> = wants.iter().map(|w| (w.0, w.1.to_owned())).chain(quiet).collect();
        for (ops, (end, want)) in orders.split(' ').flat_map(|o| wants.iter().map(move |w| (o, w))) {
            // 后台命令结束的回报走的是同一条路：每一种先后都和到点的一样。
            for other in ["D", "J"] {
                let (ops, want) = (ops.replace('D', other), want.replace('D', other));
                let got = play(state, &ops, end);
                if got != want {
                    bad.push(format!("{state} {ops} {end}：{got}，应当是 {want}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// 打断、回合的结束、到点撞在一起：到点的话不会排着没人来开。
#[test]
fn a_wakeup_due_as_an_interrupted_turn_ends_by_itself_still_opens_a_turn() {
    let (go, held) = gate();
    let fake = serve_held(held, |req, _| {
        if body_of(req).contains("<scheduled-task") {
            return Canned::whole(text_reply("醒来看过了"));
        }
        let head = format!("HTTP/1.1 200 OK\r\n\r\ndata: {HALF_TEXT}\n\n").into_bytes();
        Canned { parts: vec![head, b"\n".to_vec()], gap_ms: 0, hold: false }
    });
    let mut r = rig("s-wake-collide", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "说", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" text ")));
    // 打断还没轮到，回答先断了；这时又到了点。
    r.core.cancel(s, &mut r.lp);
    drop(go);
    drive_net(&mut r, s);
    r.core.sessions[s.0 as usize].wake = Some(Wake { id: 1, given: 0, at: 0, prompt: "到点".into(), pace: Pace::Once, why: String::new() });
    round(&mut r, s, &[K_WAKE]);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "end", "user", "assistant", "end"]);
}

/// 命令到了时限和 `schedule_wakeup` 到点落在同一批里，命令后面的调用又动了定时：先办的是命令，取出来的那一件到点就是
/// 旧的，改过的照新的时刻、取消了的不来；先办的是到点，它就算到过了。
#[test]
fn a_wakeup_changed_in_the_round_it_comes_due_goes_by_the_change() {
    let (move_, new, stop) = (r#"{"delay_seconds":100000}"#.to_owned(), wake_args("100000", "新的😀"), r#"{"stop":true}"#.to_owned());
    // 命令后面的调用；命令先办时、到点先办时最后挂着的是哪一个。
    for (then, left, left_after) in [
        (vec![&move_], Some((1, "旧的")), None),
        (vec![&new], Some((1, "新的😀")), Some((2, "新的😀"))),
        (vec![&stop], None, None),
        (vec![&stop, &new], Some((2, "新的😀")), Some((2, "新的😀"))),
    ] {
        for wake_first in [false, true] {
            let mut calls = vec![("shell", shell_args("sleep 30", r#","timeout":100"#))];
            calls.extend(then.iter().map(|a| ("schedule_wakeup", a.to_string())));
            let fake = serve(move |_, n| {
                let calls: Vec<_> = calls.iter().map(|c| ("c", c.0, c.1.as_str())).collect();
                Canned::whole(if n == 0 { call_reply(&calls) } else { text_reply("好") })
            });
            let mut r = rig("s-wake-stale", &fake, false);
            let s = r.new_session();
            let i = s.0 as usize;
            r.core.prompt(s, "跑", &mut r.lp);
            r.pump(started);
            (r.core.sessions[i].wake, r.core.sessions[i].woken) = (Some(Wake { id: 1, given: 0, at: 0, prompt: "旧的".into(), pace: Pace::Once, why: String::new() }), 1);
            r.lp.timer(50, K_WAKE | s.0);
            // 两个定时器都过了点才来取。
            std::thread::sleep(std::time::Duration::from_millis(200));
            let mut events = Vec::new();
            r.lp.wait(&mut events);
            assert!([K_TIME, K_WAKE].iter().all(|k| events.iter().any(|e| e.token == k | s.0)));
            round(&mut r, s, if wake_first { &[K_WAKE, K_TIME] } else { &[K_TIME, K_WAKE] });
            r.pump(ended);
            r.idle_for(50);
            let woke: Vec<String> = r.log_lines(s).iter().filter(|l| l.starts_with(r#"{"k":"user""#) && l.contains("\"woke\"")).map(|l| field(l, &["text"])).collect();
            assert_eq!(woke, if wake_first { vec![task("t1", "旧的")] } else { vec![] }, "{then:?} {wake_first}");
            let sess = &r.core.sessions[i];
            assert_eq!(sess.wake.as_ref().map(|w| (w.id, w.prompt.as_str())), if wake_first { left_after } else { left }, "{then:?} {wake_first}");
            assert_eq!(r.lp.armed(K_WAKE | s.0), sess.wake.is_some(), "定时器和挂着的那一格一同有、一同没有");
            // 停掉以后告诉模型的就是还挂着的那一个：另一个到过点的那一句，日志里可能写在约它的后面。
            let left = sess.wake.as_ref().map(|w| format!("<scheduled-task id=\"t{}\" reason=\"stopped\">\nThe user stopped this.\n</scheduled-task>\n", w.id));
            r.core.stop(s, &mut r.lp);
            let (n, ends) = (r.log_lines(s).len(), r.turns_ended());
            r.core.prompt(s, "说一句😀", &mut r.lp);
            r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() > ends);
            let told: Vec<String> = r.log_lines(s)[n + 1..].iter().filter(|l| l.starts_with(r#"{"k":"user""#)).map(|l| field(l, &["text"])).collect();
            assert_eq!(told, Vec::from_iter(left), "{then:?} {wake_first}");
        }
    }
}

/// 这个会话的回答收完了，还没写进文件。
fn unwritten(core: &Core, s: SessionId) -> bool {
    matches!(&core.sessions[s.0 as usize].st, St::Tool(run) if run.sh.is_none())
}

/// 回合先停了（被打断、被拒了），写盘后来才失败：人说的话这时还给人，说出原因。写成了的、撤回时已经还过的，不还。
#[test]
fn words_of_a_turn_that_stopped_before_the_write_failed_come_back() {
    let fake = serve(|req, _| match last_message(&body_of(req)).1 {
        said if said.ends_with("停住") => stalled(&[HALF_TEXT]),
        said if said.ends_with("被拒") => Canned::whole(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 2\r\n\r\nno".to_vec()),
        said if said.ends_with("跑") => Canned::whole(call_reply(&[("c1", "shell", &shell_args("true", ""))])),
        _ => Canned::whole(text_reply("好")),
    });
    let mut r = rig("s-late-fail", &fake, false);
    // 说一句，回合在知道写成了没有以前就停下。
    let stop = |r: &mut Rig, s: SessionId, said: &str| {
        r.seen.clear();
        r.core.prompt(s, said, &mut r.lp);
        if said.ends_with("停住") {
            r.spin(|_, seen| seen.iter().any(|l| l.contains(" text ")));
            r.core.cancel(s, &mut r.lp);
        }
        r.spin(|_, seen| ended(seen));
        assert_eq!(r.core.take_back(s).flat(), "", "还不知道写成了没有");
        r.seen.clear();
    };
    let failed = |r: &mut Rig, s: SessionId| {
        r.spin(|_, seen| ended(seen));
        // 这一回的结束行也写完了（多半同样写不成）再往下，测试接着要换写不写得进去。
        disk::wait();
        assert_eq!(r.seen, [format!("{} end EndTurn \"cannot write the session log; check disk space and directory permissions\"", s.0)]);
        r.seen.clear();
        r.core.take_back(s).flat()
    };
    for bad in [true, false] {
        for said in ["答到一半打断😀停住", "当场被拒"] {
            let s = r.new_session();
            let dir = r.log_path(s).parent().unwrap().to_path_buf();
            if bad {
                std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
                std::fs::write(&dir, "占着").unwrap();
            }
            let stuck = disk::tests::stall();
            stop(&mut r, s, said);
            drop(stuck);
            if bad {
                assert_eq!(failed(&mut r, s), said);
                std::fs::remove_file(&dir).unwrap();
            }
            // 说完了：不再报，也不再还；没写成的那一句不在日志里。
            r.core.prompt(s, "接着说", &mut r.lp);
            r.pump(ended);
            assert_eq!((r.core.take_back(s).flat().as_str(), r.turns_ended()), ("", 1), "{said}");
            assert_eq!(std::fs::read_to_string(r.log_path(s)).unwrap().matches(said).count(), !bad as usize, "{said}");
        }
    }

    // 知道没写成了，还没轮到告诉人：这时不撤前面的一轮；接着说的不送出去，两句照先后一起还。
    let s = r.new_session();
    r.core.prompt(s, "前面的一轮", &mut r.lp);
    r.pump(ended);
    let before = std::fs::read_to_string(r.log_path(s)).unwrap();
    for next in ["", "接着说，跑"] {
        let stuck = disk::tests::stall();
        r.core.sessions[s.0 as usize].log.only_read(true);
        stop(&mut r, s, "写不进去的😀停住");
        drop(stuck);
        disk::wait();
        if next.is_empty() {
            assert!(r.core.undo(s, &mut r.lp).is_none() && !r.core.redo(s, &mut r.lp));
            assert_eq!(failed(&mut r, s), "写不进去的😀停住");
            r.core.sessions[s.0 as usize].log.only_read(false);
            assert_eq!(std::fs::read_to_string(r.log_path(s)).unwrap(), before);
        } else {
            r.core.sessions[s.0 as usize].log.only_read(false);
            let sent = fake.bodies().len();
            r.core.prompt(s, next, &mut r.lp);
            assert_eq!((failed(&mut r, s).as_str(), fake.bodies().len()), ("写不进去的😀停住\n\n接着说，跑", sent));
            // 没写进去的那一句带过的几样事实不算说过：下一句说的还是哪个目录里的事。
            r.core.sessions[s.0 as usize].cwd = r.dir.join("别的目录😀");
            r.core.sessions[s.0 as usize].fault = true;
            r.core.prompt(s, "也不写的", &mut r.lp);
            assert_eq!(failed(&mut r, s), "也不写的");
            r.core.prompt(s, "接着说", &mut r.lp);
            r.pump(ended);
            assert!(fake.bodies().last().unwrap().contains("别的目录😀"));
            r.seen.clear();
        }
    }

    // 说的话写进了日志，回答以前又被别人从日志里截掉了：不送一个没有它的请求，还给人。
    let sent = fake.bodies().len();
    r.core.prompt(s, "被截掉的😀", &mut r.lp);
    disk::wait();
    let path = r.log_path(s);
    let whole = std::fs::read_to_string(&path).unwrap();
    let kept = whole[..whole.len() - 1].rfind('\n').unwrap() + 1;
    std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(kept as u64).unwrap();
    assert_eq!((failed(&mut r, s).as_str(), fake.bodies().len()), ("被截掉的😀", sent));

    // 撤回来的已经在人手里了，后来没写成也不还第二遍。
    let stuck = disk::tests::stall();
    r.core.sessions[s.0 as usize].log.only_read(true);
    stop(&mut r, s, "撤回来的😀停住");
    assert_eq!(r.core.undo(s, &mut r.lp).unwrap().flat(), "撤回来的😀停住");
    drop(stuck);
    disk::wait();
    r.idle_for(30);
    assert_eq!((r.core.take_back(s).flat().as_str(), r.turns_ended()), ("", 0));
    r.core.sessions[s.0 as usize].log.only_read(false);

    // 说的话写进去了，从说到一半的回答起一直写不进去：只报一次，没有话要还。
    r.core.prompt(s, "写进去的😀停住", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" text ")));
    let stuck = disk::tests::stall();
    r.core.sessions[s.0 as usize].log.only_read(true);
    r.core.cancel(s, &mut r.lp);
    r.spin(|_, seen| ended(seen));
    drop(stuck);
    r.idle_for(100);
    disk::wait();
    let ends: Vec<_> = r.seen.drain(..).filter(|l| l.contains(" end ")).collect();
    assert_eq!((ends, r.core.take_back(s).flat().as_str()), (vec!["4 end Cancelled -".into(), "4 end EndTurn \"cannot write the session log; check disk space and directory permissions\"".into()], ""));
    r.core.sessions[s.0 as usize].log.only_read(false);

    // 回答的时候日志没了，也打不开新的：说过的这一句同样还给人。
    r.core.prompt(s, "日志没了😀停住", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" text ")));
    std::fs::remove_file(r.log_path(s)).unwrap();
    std::fs::create_dir(r.log_path(s)).unwrap();
    r.core.cancel(s, &mut r.lp);
    r.pump(ended);
    assert_eq!((r.seen.last().unwrap().as_str(), r.core.take_back(s).flat().as_str()), ("4 end Cancelled \"cannot write the session log; check disk space and directory permissions\"", "日志没了😀停住"));
}

/// 开着的时候会话的目录被别的程序整个删了：再说一句，照新会话那样重新建，套接字也一起。没有人说话的不建，退出的时候也不；自己删掉的会话不会回来。
#[test]
fn a_directory_removed_from_outside_is_made_again_only_when_someone_speaks() {
    let fake = serve(|_, _| Canned::whole(text_reply("好的😀")));
    let mut r = rig("s-dir-gone", &fake, false);
    let s = r.new_session();
    let dir = r.log_path(s).parent().unwrap().to_owned();
    for said in ["头一句", "第二句😀", "第三句，结尾是中文"] {
        r.core.prompt(s, said, &mut r.lp);
        r.pump(ended);
        disk::wait();
        r.idle_for(20);
        assert_eq!(r.seen.drain(..).filter(|l| l.contains(" end ")).collect::<Vec<_>>(), ["0 end EndTurn -"], "{said}");
        assert!(r.log_lines(s).iter().any(|l| field(l, &["text"]) == said) && dir.join("meta.json").exists(), "{said}");
        assert!(door::reach(&dir).is_some(), "{said}");
        std::fs::remove_dir_all(&dir).unwrap();
        r.core.halt(s, &mut r.lp);
        disk::wait();
        r.idle_for(20);
        assert!(!dir.exists(), "没有人说话，又建了回来");
    }
    let id = r.core.id(s).to_owned();
    r.core.prompt(s, "又一句", &mut r.lp);
    r.pump(ended);
    r.core.erase(&id, &mut r.lp);
    disk::wait();
    assert_eq!(r.core.erased(), [(id, Ok(false))]);
    r.core.halt(s, &mut r.lp);
    disk::wait();
    assert!(!dir.exists(), "删掉的又回来了");
}

/// 忙着的时候又说了一句，前一句这时才知道没写成：两句照先后一起还。落在两句中间的回报照写，人说的不会被它顶掉。
#[test]
fn words_said_after_a_lost_line_come_back_together_with_it() {
    let fake = serve(|_, _| stalled(&[HALF_TEXT]));
    for note in [false, true] {
        let mut r = rig("s-lost-order", &fake, false);
        let s = r.new_session();
        let i = s.0 as usize;
        let stuck = disk::tests::stall();
        let dir = r.log_path(s).parent().unwrap().to_path_buf();
        std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
        std::fs::write(&dir, "占着").unwrap();
        let images = r#"{"name":"图片 1","path":"/没有/图😀.png"}"#;
        r.core.say(s, Said { text: "先说的[图片 1]😀".into(), images: images.into(), ..Said::default() }, &mut r.lp);
        r.spin(|_, seen| seen.iter().any(|l| l.contains(" text ")));
        r.seen.clear();
        drop(stuck);
        disk::wait();
        // 这时写得进去了。
        std::fs::remove_file(&dir).unwrap();
        r.core.prompt(s, "后说的，结尾是中文", &mut r.lp);
        r.core.sessions[i].notes.extend(note.then(|| Note { words: Words::Here("回报".into()), tail: ",\"job\":\"j1\"".into(), quiet: true, kept: true }));
        r.pump(ended);
        r.idle_for(30);
        assert_eq!(r.seen.iter().filter(|l| l.contains(" end ")).collect::<Vec<_>>(), ["0 end EndTurn \"cannot write the session log; check disk space and directory permissions\""], "{note}");
        let back = r.core.take_back(s).one();
        assert_eq!((back.text.as_str(), back.images.as_str()), ("先说的[图片 1]😀\n\n后说的，结尾是中文", images), "{note}");
        assert!(r.core.sessions[i].unsaved.is_empty());
    }
}

/// 跑过命令以后被打断，那半句回答、命令的结果没写成：没有话要还，原因照样说一次。打断时还在写的、打断以前就没写成而还没报出来的都算。
#[test]
fn a_line_lost_after_a_command_is_said_when_the_turn_is_stopped() {
    let fake = serve(|req, _| match last_message(&body_of(req)) {
        (role, _) if role == "tool" => stalled(&[HALF_TEXT]),
        (_, said) => {
            let (gate, wait) = (gated("true"), shell_args("sleep 300", ""));
            Canned::whole(call_reply(&if said.ends_with("两条") { vec![("c1", "shell", &gate[..]), ("c2", "shell", &wait)] } else { vec![("c1", "shell", &gate[..])] }))
        }
    });
    const LATE: [&str; 2] = ["0 end Cancelled -", "0 end EndTurn \"cannot write the session log; check disk space and directory permissions\""];
    for (said, known, want) in [("一条", false, &LATE[..]), ("两条", false, &LATE[..]), ("一条", true, &["0 end Cancelled \"cannot write the session log; check disk space and directory permissions\""]), ("两条", true, &["0 end Cancelled \"cannot write the session log; check disk space and directory permissions\""])] {
        let mut r = rig("s-lost-after", &fake, false);
        let s = r.new_session();
        r.core.prompt(s, said, &mut r.lp);
        r.pump(started);
        let stuck = disk::tests::stall();
        r.core.sessions[s.0 as usize].log.only_read(true);
        std::fs::write(r.dir.join("work/go"), "").unwrap();
        // 命令的结果没写成；接着的回答说到一半，或者接着的命令正在跑。
        let next = if said == "一条" { " text " } else { "/c2 InProgress title=\"" };
        r.spin(|_, seen| seen.iter().any(|l| l.contains(next)));
        r.core.cancel(s, &mut r.lp);
        if known {
            drop(stuck);
            disk::wait();
            let seen = &mut r.seen;
            r.core.on_event(Event { token: K_KICK | s.0 }, &mut r.lp, &mut |s, u| note(seen, show(s, u)));
        } else {
            r.spin(|_, seen| ended(seen));
            drop(stuck);
        }
        r.spin(|_, seen| seen.last().unwrap().contains("cannot write"));
        r.idle_for(30);
        assert_eq!(r.seen.iter().filter(|l| l.contains(" end ")).collect::<Vec<_>>(), want, "{said} {known}");
        assert!(r.core.take_back(s).flat().is_empty() && r.core.sessions[s.0 as usize].unsaved.is_empty());
    }
}

#[test]
fn with_the_disk_stuck_the_request_goes_out_and_the_command_waits_for_its_record() {
    // 命令数一数日志里有没有自己这次调用。
    let args = shell_args(r#"touch ran; grep -c call_9 "$TESTHOST_SESSION_LOG/log.jsonl""#, "");
    let a2 = args.clone();
    let fake = serve(move |_, n| Canned::whole(if n == 0 { call_reply(&[("call_9", "shell", &a2)]) } else { text_reply("好了，结尾是表情😀") }));
    let mut r = rig("s-stuck", &fake, false);
    let s = r.new_session();
    disk::wait();
    let path = r.dir.join("data/sessions").join(r.core.id(s)).join("log.jsonl");
    let stuck = disk::tests::stall();
    r.core.prompt(s, "硬盘停着的时候说的话，结尾是中文", &mut r.lp);
    r.spin(|core, _| unwritten(core, s));
    // 请求没有等硬盘，里面有刚说的这一句（它还在队列里）。
    assert!(last_message(&fake.bodies()[0]).1.ends_with("硬盘停着的时候说的话，结尾是中文"));
    assert!(!path.exists());
    // 命令一直不开始。
    let until = fmt::mono_ms() + 200;
    r.lp.timer(200, TICK);
    r.spin(|_, _| fmt::mono_ms() >= until);
    assert!(unwritten(&r.core, s) && !started(&r.seen) && !r.dir.join("work/ran").exists());
    // 硬盘回来了：马上开始，这时日志里已经有它。
    drop(stuck);
    r.pump(ended);
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "tool", "assistant", "end"]);
    assert_eq!(field(&lines[2], &["output"]), "1\n");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), lines.join("\n") + "\n");
}

#[test]
fn with_the_disk_stuck_two_sessions_go_on_and_esc_works() {
    let fake = serve(|_, _| Canned::whole(text_reply("说完了，结尾是表情😀")));
    let mut r = rig("s-stuck-two", &fake, false);
    let (a, b) = (r.new_session(), r.new_session());
    let stuck = disk::tests::stall();
    r.core.prompt(a, "甲说的", &mut r.lp);
    r.core.prompt(b, "乙说的", &mut r.lp);
    r.spin(|core, _| unwritten(core, a) && unwritten(core, b));
    assert!(!ended(&r.seen));
    // 打断的当场就停，不等硬盘。
    r.core.cancel(a, &mut r.lp);
    r.spin(|_, seen| seen.iter().any(|l| l.starts_with("0 end")));
    assert_eq!(r.seen.last().unwrap(), "0 end Cancelled -");
    drop(stuck);
    r.pump(|seen| seen.iter().any(|l| l.starts_with("1 end")));
    assert_eq!(r.seen.last().unwrap(), "1 end EndTurn -");
    for s in [a, b] {
        let lines = r.log_lines(s);
        assert_eq!(kinds(&lines), ["user", "assistant", "end"]);
        let file = r.dir.join("data/sessions").join(r.core.id(s)).join("log.jsonl");
        assert_eq!(std::fs::read_to_string(file).unwrap(), lines.join("\n") + "\n");
    }
}

#[test]
fn with_the_disk_stuck_the_reply_is_left_in_the_network() {
    // 一条 2 MB 的回答：硬盘停着的时候只收一点。
    const N: usize = 2000;
    let fake = serve(|_, _| {
        let piece = format!(r#"{{"choices":[{{"delta":{{"content":"{}"}}}}]}}"#, "很长的回答😀".repeat(60));
        let mut events = vec![piece.as_str(); N];
        events.extend([r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#, "[DONE]"]);
        Canned::whole(sse(&events))
    });
    let mut r = rig("s-stuck-long", &fake, false);
    let s = r.new_session();
    let stuck = disk::tests::stall();
    r.core.prompt(s, "说长一点", &mut r.lp);
    let mut most = 0;
    let until = fmt::mono_ms() + 1500;
    r.lp.timer(1500, TICK);
    r.spin(|core, _| {
        most = most.max(core.pending_len(s, true));
        fmt::mono_ms() >= until
    });
    // 够了就停：队列的上限（弄停它的那一段也算在里面），加上过线的那一块和一次收的。
    assert!((24 * 1024..48 * 1024).contains(&most), "收了 {most} 字节");
    drop(stuck);
    r.pump(ended);
    let line = r.log_lines(s).swap_remove(1);
    assert!(field(&line, &["text"]) == "很长的回答😀".repeat(60 * N));
}

#[test]
fn a_line_that_cannot_be_written_ends_the_turn_and_the_next_one_goes_on() {
    // 文件大小的上限是整个进程的：在另起的一个进程里跑（就是这条测试自己，带着记号）。
    if std::env::var_os("YUJIAN_TEST_DISK_FULL").is_none() {
        let me = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "core::session::tests::a_line_that_cannot_be_written_ends_the_turn_and_the_next_one_goes_on", "--nocapture", "--test-threads=1"])
            .env("YUJIAN_TEST_DISK_FULL", "1")
            .output()
            .unwrap();
        assert!(me.status.success(), "{}{}", String::from_utf8_lossy(&me.stdout), String::from_utf8_lossy(&me.stderr));
        return;
    }
    const FAILED: &str = "0 end EndTurn \"cannot write the session log; check disk space and directory permissions\"";
    let args = shell_args("touch ran", "");
    // 对方收下了请求，等这边放行才回话。
    static GOT: AtomicBool = AtomicBool::new(false);
    static HOW: AtomicU32 = AtomicU32::new(400);
    static ANSWER: Mutex<()> = Mutex::new(());
    let refuse = || Canned::whole("HTTP/1.1 400 Bad Request\r\nContent-Length: 14\r\n\r\n看不懂😀\n".as_bytes().to_vec());
    let answer = Arc::new(move |req: &[u8]| {
        // 边写边发的那一句没写成，后半截补的是空格，断在一个字中间。
        if std::str::from_utf8(req).is_err() {
            return refuse();
        }
        let body = body_of(req);
        let said = last_message(&body).1;
        if said.ends_with("回绝") {
            GOT.store(true, Ordering::SeqCst);
            crate::base::ev::poke();
            drop(ANSWER.lock());
            return match HOW.load(Ordering::SeqCst) {
                400 => refuse(),
                503 => Canned::whole(b"HTTP/1.1 503 Busy\r\nRetry-After: 0\r\nContent-Length: 0\r\n\r\n".to_vec()),
                // 不成样子的；一个字都不回就断开的。
                1 => Canned::whole(b"what\r\n\r\n".to_vec()),
                _ => Canned::whole(Vec::new()),
            };
        }
        if said.ends_with("停住") {
            return stalled(&[&format!(r#"{{"choices":[{{"delta":{{"content":"{}"}}}}]}}"#, "说到一半😀".repeat(1000))]);
        }
        Canned::whole(if said.ends_with("要长的") {
            let mut whole = call_reply(&[("c1", "shell", &args)]);
            let long = sse(&[&format!(r#"{{"choices":[{{"delta":{{"content":"{}"}}}}]}}"#, "长😀".repeat(4000))]);
            let head = whole.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
            let from = long.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
            whole.splice(head..head, long[from..long.len() - 5].iter().copied());
            whole
        } else {
            text_reply("短的😀")
        })
    });
    let fresh = || {
        let answer = answer.clone();
        serve(move |req, _| answer(req))
    };
    let fake = fresh();
    let mut r = rig("s-disk-full", &fake, false);
    let s = r.new_session();
    let path = r.dir.join("data/sessions").join(r.core.id(s)).join("log.jsonl");
    r.core.prompt(s, &"头一句，占点地方。".repeat(100), &mut r.lp);
    r.pump(ended);
    let size = || std::fs::metadata(&path).unwrap().len();
    sys::limit_file_size(size() + 9000);
    let turn = |r: &mut Rig, text: &str, stuck: bool| {
        let n = r.turns_ended() + 1;
        let stall = stuck.then(disk::tests::stall);
        r.core.prompt(s, text, &mut r.lp);
        if stuck {
            // 知道没写成以前，回答已经收完了。
            r.spin(|core, _| unwritten(core, s));
        }
        drop(stall);
        r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == n);
        r.seen.last().unwrap().clone()
    };
    // 每一行都是好的，和内存里的一致。
    let whole = |r: &Rig| {
        let lines = r.log_lines(s);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), lines.join("\n") + "\n");
        assert!(lines.iter().all(|l| json::valid(l)));
        kinds(&lines)[3..].to_vec()
    };
    for stuck in [false, true] {
        // 回答写不下：报错，它要的命令没有跑。
        assert_eq!(turn(&mut r, "要长的", stuck), FAILED, "{stuck}");
        assert_eq!(r.core.take_back(s).flat(), "", "这一句写进去了");
        assert!(!r.dir.join("work/ran").exists());
        // 自己说的一句写不下：一样报错。
        assert_eq!(turn(&mut r, &"人说的长话😀".repeat(1000), stuck), FAILED, "{stuck}");
        assert!(r.core.take_back(s).flat() == "人说的长话😀".repeat(1000), "没写进去的还给人");
        // 放得下的照常说；请求里没有丢掉的那些。换一家来看：没写成的那一句，请求可能已经发了一截，机器忙时原来那家这会儿才收到。
        let clean = fresh();
        r.core.conf.route_mut().url = clean.url();
        assert_eq!(turn(&mut r, "短的一句，结尾是中文", stuck), "0 end EndTurn -", "{stuck}");
        let sent = std::mem::take(&mut *clean.requests.lock().unwrap());
        assert!(sent.len() == 1 && !body_of(&sent[0]).contains("长😀长😀"));
        r.core.conf.route_mut().url = fake.url();
    }
    assert_eq!(whole(&r), ["user", "end", "end", "user", "assistant", "end"].repeat(2));
    // 打断以后才知道：说的话写进去了、说到一半的回答写不下，只说原因，话不还。
    let (stuck, n) = (disk::tests::stall(), r.turns_ended());
    r.core.prompt(s, "停住", &mut r.lp);
    r.spin(|_, seen| seen.last().is_some_and(|l| l.contains(" text ")));
    r.core.cancel(s, &mut r.lp);
    r.spin(|_, seen| seen.last().unwrap() == "0 end Cancelled -");
    drop(stuck);
    r.spin(|_, seen| seen.last().unwrap() == FAILED);
    assert_eq!((r.core.take_back(s).flat().as_str(), r.turns_ended()), ("", n + 2));
    disk::wait();
    assert_eq!(whole(&r)[12..], ["user", "end"]);

    // 请求发出去了才知道没写成，对方又报了错：起因是写不下，说的是它。平常会重试的错也当场报，不重试。
    for how in [400, 503, 1, 0] {
        HOW.store(how, Ordering::SeqCst);
        GOT.store(false, Ordering::SeqCst);
        let (stuck, answer) = (disk::tests::stall(), ANSWER.lock().unwrap());
        let n = r.turns_ended() + 1;
        r.core.prompt(s, &("人说的长话😀".repeat(1000) + "回绝"), &mut r.lp);
        r.spin(|_, _| GOT.load(Ordering::SeqCst));
        drop(stuck);
        disk::wait();
        drop(answer);
        r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == n);
        assert_eq!(r.seen.last().unwrap(), FAILED, "{how}");
        assert!(!r.seen.iter().any(|l| l.contains(" retry ")), "{how}：{:#?}", r.seen);
    }

    // 出错的时候还没写到那一句，等着重试的时候才知道没写成：马上就报，不等到点（一小时以后），不再发。
    HOW.store(503, Ordering::SeqCst);
    r.core.second_ms = 3_600_000;
    let other = fresh();
    r.core.conf.route_mut().url = other.url();
    let stuck = disk::tests::stall();
    let n = r.turns_ended() + 1;
    r.core.prompt(s, &("人说的长话😀".repeat(1000) + "回绝"), &mut r.lp);
    r.spin(|_, seen| seen.last().is_some_and(|l| l.contains(" retry ")));
    drop(stuck);
    disk::wait();
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == n);
    assert_eq!((r.seen.last().unwrap().as_str(), r.seen.iter().filter(|l| l.contains(" retry ")).count()), (FAILED, 1));
    assert_eq!(other.requests.lock().unwrap().len(), 1);
    r.core.second_ms = 1000;
    r.core.take_back(s);

    // 没写成的那一回合，等到报错以前就打断了：原因照样说，话还给人，下一句不受它连累。
    let stuck = disk::tests::stall();
    r.core.prompt(s, &"人说的长话😀".repeat(1000), &mut r.lp);
    r.spin(|core, _| unwritten(core, s));
    drop(stuck);
    disk::wait();
    r.core.cancel(s, &mut r.lp);
    let seen = &mut r.seen;
    r.core.on_event(Event { token: K_KICK | s.0 }, &mut r.lp, &mut |s, u| note(seen, show(s, u)));
    assert_eq!(r.seen.last().unwrap(), "0 end Cancelled \"cannot write the session log; check disk space and directory permissions\"");
    assert_eq!(r.core.take_back(s).flat(), "人说的长话😀".repeat(1000));
    assert_eq!(turn(&mut r, "短的一句", false), "0 end EndTurn -");

    // 只有最后的结束记录写不下：这一回合不算错，下一句（外面腾出了地方）也不算。
    let n = r.turns_ended() + 1;
    let stuck = disk::tests::stall();
    r.core.prompt(s, "短的一句", &mut r.lp);
    r.spin(|core, _| unwritten(core, s));
    // 到这条回答为止正好放得下。
    sys::limit_file_size(r.log_lines(s).iter().map(|l| l.len() as u64 + 1).sum::<u64>() + 10);
    drop(stuck);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == n);
    assert_eq!(r.seen.last().unwrap(), "0 end EndTurn -");
    assert!(!std::fs::read(&path).unwrap().ends_with(b"\n"), "结束记录只写进去一截");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, &text[text.find('\n').unwrap() + 1..]).unwrap();
    assert_eq!(turn(&mut r, "短的一句", false), "0 end EndTurn -");
    assert!(r.log_lines(s).iter().all(|l| json::valid(l)));
}

impl Rig {
    fn log_path(&self, s: SessionId) -> PathBuf {
        self.core.sessions[s.0 as usize].dir.join("log.jsonl")
    }

    /// 磁盘上有一个日志是 `log` 的会话（不在系统的缓存里），另起一个 [`Core`] 打开它：扫了头一块。
    fn open_with(&mut self, log: &[u8]) -> SessionId {
        let s = self.new_session();
        let (id, path) = (self.core.id(s).to_owned(), self.log_path(s));
        self.restart();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path.with_file_name("meta.json"), format!("{{\"cwd\":{}}}", quote(self.dir.join("work").to_str().unwrap()))).unwrap();
        std::fs::write(&path, log).unwrap();
        fsx::cool(&path);
        self.core.load_session(&id, &mut self.lp).unwrap()
    }

    /// 转一圈事件循环。
    fn round(&mut self) {
        let mut turned = false;
        self.spin(|_, _| core::mem::replace(&mut turned, true));
    }
}

/// 一份大日志：`blocks` 块（一块 64 kB）多一点，最后是一个走完的回合。没有压缩过：测试要看整份都发出去。
fn big_log(blocks: usize) -> Vec<u8> {
    // 不用 `dice`：它照 `YUJIAN_TEST_SEED` 换种子，用到它的测试数着里面有几条什么，换了就对不上。
    let mut seed = 5u64;
    let mut rnd = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let mut log = log::tests::any_log(&mut rnd, blocks << 16);
    while let Some(i) = fmt::find(&log, br#"{"k":"compact""#) {
        log[i + 6] = b'-';
    }
    log.extend_from_slice("{\"k\":\"user\",\"text\":\"最后一句，结尾是中文\"}\n{\"k\":\"assistant\",\"text\":\"答完了😀\"}\n{\"k\":\"end\",\"reason\":\"completed\"}\n".as_bytes());
    log
}

#[test]
fn facts_found_block_by_block_are_the_ones_in_the_log_whatever_happens_to_it_meanwhile() {
    let fake = serve(|_, _| Canned::whole(text_reply("不该问")));
    let mut r = rig("s-load-facts", &fake, false);
    let mut rnd = log::tests::dice(23);
    let mut folded = 0;
    for round in 0..40 {
        let most = rnd(5 << 16);
        let text = log::tests::any_log(&mut rnd, most);
        let s = r.open_with(&text);
        let (path, hit) = (r.log_path(s), rnd(8));
        for k in 0.. {
            if k == hit {
                // 扫完时可能自己补了一条 `aborted`：等它写进文件再动，自己的还没写完时只认得出文件换没换（见 [`Log::sync`]）。
                disk::wait();
                log::tests::meddle(&path, &mut rnd);
            }
            if !r.core.loading(s) {
                break;
            }
            r.round();
        }
        // 动得晚了，扫完才动的：下一次写日志以前认出来。
        let i = s.0 as usize;
        refresh(&mut r.core.sessions[i], &mut r.core.io).unwrap();
        let (mut want, mut taught): ([String; prompt::FACTS], u8) = Default::default();
        // 压缩过的：换掉的几行里的不算，算那一行抄下来的。
        let (e, lines) = (r.core.log(s).entries(), r.log_lines(s));
        let old = e.iter().rposition(|e| e.kind == log::COMPACT).and_then(|at| Fold::at(r.core.log(s), at));
        folded += old.is_some() as usize;
        let left = (old.map_or(0, |o| o.upto as usize)..e.len()).filter(|&i| e[i].kind == log::USER);
        for line in old.map(|o| o.at as usize).into_iter().chain(left).map(|i| &lines[i]) {
            if line.contains("\"context\"") {
                prompt::seen(&field(line, &["context"]), &mut |i, fact| match want.get_mut(i) {
                    Some(x) => *x = fact.into(),
                    None => taught |= prompt::taught(fact),
                });
            }
        }
        assert_eq!((&r.core.sessions[i].facts, r.core.sessions[i].taught), (&want, taught), "{round} {hit}");
    }
    assert!((5..35).contains(&folded), "{folded}");
}

#[test]
fn words_said_while_a_session_is_being_read_wait_and_then_go_out_with_all_of_it() {
    let fake = serve(|_, _| Canned::whole(text_reply("听到了，结尾是中文")));
    let mut r = rig("s-load-said", &fake, false);
    let log = big_log(20);
    let s = r.open_with(&log);
    let before = Log::peek(&r.log_path(s), &mut meter()).unwrap().len();
    // 扫着的时候：不算在忙，说两句，另一个会话照常问照常答。
    assert!(r.core.loading(s) && !r.core.busy(s) && r.core.log(s).len() < before);
    // 这时就退出的，照样接得上。
    assert_eq!(r.core.resumable(s), Some((r.core.id(s).to_owned(), r.log_path(s))));
    r.core.prompt(s, "第一句", &mut r.lp);
    r.round();
    r.core.prompt(s, "第二句😀", &mut r.lp);
    let other = r.new_session();
    r.core.prompt(other, "别的会话", &mut r.lp);
    assert!(r.core.loading(s) && fake.bodies().is_empty());
    r.spin(|_, seen| [s, other].iter().all(|s| seen.contains(&format!("{} end EndTurn -", s.0))));
    let lines = r.log_lines(s);
    assert_eq!((kinds(&lines[before..]), field(&lines[before], &["text"])), (vec!["user".into(), "assistant".into(), "end".into()], "第一句\n\n第二句😀".into()));
    // 随手造的日志，几个结果用同一个编号，不查它们和调用对不对得上。
    let bodies = fake.texts();
    let body = bodies.iter().find(|b| b.contains("第一句")).unwrap();
    assert!(bodies.len() == 2 && json::valid(body) && body.contains("最后一句，结尾是中文") && body.len() > 100_000, "{}", body.len());
    disk::wait();
    assert!(std::fs::read(r.log_path(s)).unwrap().starts_with(&log));
}

#[test]
fn stopping_while_a_session_is_being_read_stops_only_what_was_said_to_it() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = rig("s-load-cancel", &fake, false);
    // 没说过话：没有要停的，以后说的照常。
    let s = r.open_with(&big_log(4));
    r.core.cancel(s, &mut r.lp);
    r.spin(|core, _| !core.loading(s));
    r.core.prompt(s, "说一句", &mut r.lp);
    r.pump(|seen| seen.contains(&"0 end EndTurn -".into()));
    // 说过话又停下：和刚说完就打断一样，收得回来。
    r.seen.clear();
    let s = r.open_with(&big_log(4));
    r.core.prompt(s, "不说了，结尾是中文", &mut r.lp);
    r.core.cancel(s, &mut r.lp);
    r.pump(|seen| !seen.is_empty());
    assert_eq!((&r.seen[..], fake.bodies().len()), (&["0 end Cancelled -".to_owned()][..], 1));
    assert_eq!(kinds(&r.log_lines(s)).iter().rev().take(2).collect::<Vec<_>>(), ["end", "user"]);
    assert_eq!(r.core.withdraw(s, &mut r.lp).map(|w| w.flat()).as_deref(), Some("不说了，结尾是中文"));
}

#[test]
fn a_session_that_cannot_be_read_to_the_end_says_so_and_gives_the_words_back() {
    let fake = serve(|_, _| Canned::whole(text_reply("不该问")));
    let mut r = rig("s-load-broken", &fake, false);
    let s = r.open_with(&big_log(4));
    r.core.prompt(s, "话还在，结尾是中文", &mut r.lp);
    disk::tests::spoil(&r.core.log(s).out());
    let id = r.core.id(s).to_owned();
    for back in ["话还在，结尾是中文", ""] {
        r.pump(|seen| !seen.is_empty());
        assert_eq!(core::mem::take(&mut r.seen), ["0 end EndTurn \"cannot read the session log\""]);
        assert_eq!((r.core.take_back(s).flat().as_str(), r.core.loading(s), r.core.busy(s)), (back, true, false));
        // 再打开的是同一个，再试一次。
        assert_eq!(r.core.load_session(&id, &mut r.lp).unwrap(), s);
    }
    assert!(fake.bodies().is_empty());
}

#[test]
fn facts_in_the_last_lines_are_kept_when_the_half_line_after_them_is_cut_only_the_next_time() {
    let mut r = rig("s-load-uncut", &serve(|_, _| Canned::whole(text_reply("不该问"))), false);
    let mut log = big_log(2);
    log.extend_from_slice("{\"k\":\"user\",\"context\":\"<model name=\\\"最后换的😀\\\"/>\\n\",\"text\":\"问\"}\n{\"k\":\"assistant\",\"text\":\"写到一".as_bytes());
    let s = r.open_with(&log);
    let id = r.core.id(s).to_owned();
    r.core.sessions[s.0 as usize].log.only_read(true);
    r.pump(|seen| !seen.is_empty());
    assert!(r.core.loading(s) && r.seen[0].contains("cannot read the session log"), "{:?}", r.seen);
    r.core.sessions[s.0 as usize].log.only_read(false);
    r.core.load_session(&id, &mut r.lp).unwrap();
    r.spin(|core, _| !core.loading(s));
    assert_eq!(r.core.sessions[s.0 as usize].facts[5], "<model name=\"最后换的😀\"/>");
}

/// 每办一件事至多读一块日志，就让别的事先来。一圈里有几件事、一共转几圈跟着机器忙不忙变，不看它们。
#[test]
fn a_long_session_goes_out_a_piece_at_a_time_and_is_the_same_request_as_in_one_go() {
    let fake = serve(|_, _| Canned::whole(text_reply("收到，结尾是表情😀")));
    let mut r = rig("s-send", &fake, false);
    let log = big_log(5);
    let mut most = 0;
    for kb in [65_536, 8] {
        opt::SEND_KB.set(kb);
        let s = r.open_with(&log);
        r.spin(|core, _| !core.loading(s));
        fsx::cool(&r.log_path(s));
        r.core.prompt(s, "问一句，结尾是中文", &mut r.lp);
        (most, r.seen) = (0, Vec::new());
        r.lp.timer(15_000, WATCHDOG);
        let mut events = Vec::new();
        while !ended(&r.seen) {
            events.clear();
            r.lp.wait(&mut events);
            for &e in &events {
                assert!(e.token != WATCHDOG, "卡住了，到这里为止：{:#?}", r.seen);
                let (from, seen) = (crate::base::peek::eaten().0, &mut r.seen);
                r.core.on_event(e, &mut r.lp, &mut |s, u| note(seen, show(s, u)));
                most = most.max(crate::base::peek::eaten().0 - from);
            }
        }
        r.lp.timer_del(WATCHDOG);
        assert_eq!(labels(&r.seen), ["0 text \"收到，结尾是表情😀\"", "0 end EndTurn -"]);
    }
    // 随手造的日志，几个结果用同一个编号，不查它们和调用对不对得上。
    let bodies = fake.texts();
    // 最后一句带着的时刻、会话编号各不相同。
    let old = |b: &String| b[..b.rfind("<env ").unwrap()].to_owned();
    assert!(bodies.len() == 2 && old(&bodies[0]) == old(&bodies[1]) && bodies.iter().all(|b| json::valid(b)));
    // 头一次可能只读到半块（别的还在硬盘上），后面那一次又是一块；量的时候自己也读一点。
    assert!(most < 2 * 8192 + 1024, "一件事读了 {most} 字节");
}

#[test]
fn a_request_half_sent_can_be_stopped_and_other_sessions_go_on() {
    let fake = serve(|_, _| Canned::whole(text_reply("好的😀")));
    let mut r = rig("s-send-cut", &fake, false);
    opt::SEND_KB.set(8);
    let s = r.open_with(&big_log(9));
    r.core.prompt(s, "这一句不等了", &mut r.lp);
    r.spin(|core, _| matches!(core.sessions[s.0 as usize].st, St::Req(_)));
    for _ in 0..5 {
        r.round();
    }
    let other = r.new_session();
    r.core.prompt(other, "别的会话", &mut r.lp);
    r.core.cancel(s, &mut r.lp);
    r.round();
    assert_eq!(r.seen, ["0 end Cancelled -"]);
    r.core.prompt(s, "再说一句，结尾是中文", &mut r.lp);
    r.spin(|_, seen| [s, other].iter().all(|s| seen.contains(&format!("{} end EndTurn -", s.0))));
    // 停下的那一次只发出去了一截，它的话在最后面，没有发到。
    let sent = fake.requests.lock().unwrap().clone();
    let with = |said: &str| sent.iter().filter(|q| String::from_utf8_lossy(q).contains(said)).map(|q| body_of(q)).collect::<Vec<_>>();
    let (first, again) = (with("这一句不等了"), with("再说一句"));
    assert!(first.len() == 1 && first == again && json::valid(&again[0]) && again[0].contains("最后一句，结尾是中文"));
}
