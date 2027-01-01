//! `acp.rs` 的测试：把这个测试程序当成 `mi acp` 起来，像编辑器那样和它说话。属于 head 层。

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use super::*;
use crate::base::fsx::test_dir;
use crate::base::json;
use crate::testkit::{Fake, HOLD, Reply, peek, png, serve, serve_held, sse};

/// 不是测试：下面的测试把这个程序当成 `mi acp` 起来。家目录里有 `slow` 的时候，读记忆的一直等着，就是盘很慢。
#[test]
fn as_an_agent() {
    if std::env::var_os("YUJIAN_TEST_ACP").is_some() {
        let slow = PathBuf::from(std::env::var_os("HOME").unwrap()).join("slow");
        let (held, wait) = mpsc::channel();
        std::thread::spawn(move || {
            let _hold = HOLD.lock();
            held.send(()).unwrap();
            while slow.exists() {
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        wait.recv().unwrap();
        run(&[], crate::MORE.filter(|_| super::phone::app()));
    }
}

/// 不是测试：下面的测试把这个程序当成 `mi-config --rpc` 起来。
#[test]
fn as_the_configurator() {
    if std::env::var_os("YUJIAN_TEST_RPC").is_some() {
        std::process::exit(crate::RPC());
    }
}

#[path = "acp/clerk_tests.rs"]
mod clerk;
#[path = "acp/phone_tests.rs"]
mod phone;
#[path = "acp/providers_tests.rs"]
mod providers;
#[path = "acp/settings_tests.rs"]
mod settings;

const WAIT: Duration = Duration::from_secs(30);
const ASIDE: [&str; 3] = ["\"usage_update\"", "\"available_commands_update\"", "\"config_option_update\""];

struct Editor {
    child: Child,
    to: Option<ChildStdin>,
    from: mpsc::Receiver<String>,
    dir: PathBuf,
    n: u64,
    /// 对话以外的几种更新，见 [`Editor::next`]。
    side: std::cell::RefCell<Vec<String>>,
}

/// AI 跑的命令要等，就等工作目录里有了这两样里的一样：[`Editor`] 放手的时候会放上。
const GATES: [&str; 2] = ["go", "free"];

impl Drop for Editor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // 被强行结束的，它的命令没有人收（测试程序当不了看门的）。让它们自己走完；放上的再拿走，重开的那一个还要用。
        let work = self.dir.join("work");
        let left = || peek::inside(&work);
        if left().is_empty() {
            return;
        }
        let mine: Vec<_> = GATES.iter().map(|name| work.join(name)).filter(|at| !at.exists()).collect();
        mine.iter().for_each(|at| _ = std::fs::write(at, ""));
        let t0 = Instant::now();
        while !left().is_empty() && t0.elapsed() < WAIT {
            std::thread::sleep(Duration::from_millis(5));
        }
        mine.iter().for_each(|at| _ = std::fs::remove_file(at));
        let left = left();
        assert!(left.is_empty() || std::thread::panicking(), "{} 里还有命令没有走：{left:?}", work.display());
    }
}

/// 放手以后，前台、后台的命令都不留在那里；测试中途失败的也一样。
#[test]
fn no_command_is_left_behind_by_a_test() {
    let fake = serve(|_, _| {
        runs(&[
            ("shell", r#"{"command":"until [ -e go ]; do sleep 0.02; done","description":"后","run_in_background":true}"#),
            ("shell", r#"{"command":"until [ -e free ]; do sleep 0.02; done","description":"前"}"#),
        ])
    });
    for fails in [false, true] {
        let mut e = Editor::new("acp-behind", &fake, "");
        let work = e.dir.join("work");
        let id = e.open();
        e.say(&id, "两条");
        let t0 = Instant::now();
        while peek::inside(&work).len() < 2 {
            assert!(t0.elapsed() < WAIT, "命令没有起来：{}", e.told());
            std::thread::sleep(Duration::from_millis(5));
        }
        if fails {
            // 不经过 `panic!`：日志里不多出一段假的失败。
            let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                let _e = e;
                std::panic::resume_unwind(Box::new(()));
            }));
            assert!(got.is_err());
        } else {
            drop(e);
        }
        assert_eq!(peek::inside(&work), []);
        assert!(!GATES.iter().any(|name| work.join(name).exists()));
    }
}

/// `text` 里 `path` 那一格的原文；没有的是空的。
fn at<'a>(text: &'a str, path: &[&str]) -> &'a str {
    json::get(text, path).map_or("", |v| v.0)
}

fn quoted(s: &str) -> String {
    let mut out = Vec::new();
    json::esc(s, &mut out);
    String::from_utf8(out).unwrap()
}

/// 数据放在 `dir/home` 里，模型是 `fake`；`more` 接在 `config.toml` 后面。
fn settle_in(dir: &Path, url: &str, more: &str) {
    std::fs::create_dir_all(dir.join("home/config")).unwrap();
    std::fs::create_dir_all(dir.join("work")).unwrap();
    std::fs::write(dir.join("home/config/config.toml"), format!("[providers.p]\nbase_url = \"{url}\"\n[models]\nchat = \"p/m\"\n{more}")).unwrap();
}

/// `dir` 里放一个配置程序：一段脚本，把这个程序当成它起来；`first` 是起来以前先运行的几行。
fn configurator(dir: &Path, first: &str) {
    let exe = quoted(std::env::current_exe().unwrap().to_str().unwrap());
    let run = format!("#!/bin/sh\n{first}\nYUJIAN_TEST_RPC=1 exec {exe} --exact head::acp::tests::as_the_configurator --nocapture -q --test-threads=1\n");
    std::fs::write(dir.join("mi-config"), run).unwrap();
    settings::mode(&dir.join("mi-config"), "755");
}

/// 起一个，标准输出由 `reads` 的那一方读。
fn start(dir: &Path) -> Child {
    let exe = std::env::current_exe().unwrap();
    let mut c = Command::new(exe);
    c.args(["--exact", "head::acp::tests::as_an_agent", "--nocapture", "-q", "--test-threads=1"]).env_clear();
    c.envs([("YUJIAN_TEST_ACP", "1"), ("PATH", "/usr/bin:/bin"), ("LANG", "zh_CN.UTF-8")]).env("HOME", dir).env(own!("HOME"), dir.join("home")).env("YUJIAN_TEST_SELF", dir.join("self")).env("YUJIAN_TEST_CONFIGURATOR", dir.join("mi-config"));
    if dir.join("phone").exists() {
        c.env("YUJIAN_TEST_PHONE", "1");
    }
    // 应用把随应用带的工具放在哪里。
    if let Ok(at) = std::fs::read_to_string(dir.join("bundled")) {
        c.env(own!("BUNDLED_TOOLS"), at);
    }
    // 定时的一秒算多少毫秒。
    if let Ok(ms) = std::fs::read_to_string(dir.join("second")) {
        c.env(own!("TEST_SECOND_MS"), ms);
    }
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(std::fs::File::create(dir.join("stderr")).unwrap()).spawn().unwrap()
}

impl Editor {
    fn new(name: &str, fake: &Fake, more: &str) -> Editor {
        let dir = test_dir(name);
        settle_in(&dir, &fake.url(), more);
        Editor::again(&dir)
    }

    /// 同上，像电脑上的图形界面：握手时说了要另外的那些，旁边有配置程序。
    fn gui(name: &str, fake: &Fake, more: &str) -> Editor {
        let dir = test_dir(name);
        settle_in(&dir, &fake.url(), more);
        configurator(&dir, "");
        Editor::again(&dir)
    }

    /// 在 `dir` 里再起一个，握好手。
    fn again(dir: &Path) -> Editor {
        let mut e = Editor::raw(dir);
        let more = if dir.join("mi-config").exists() { r#","_meta":{"litemiyu":{}}"# } else { "" };
        let (_, hello) = e.call("initialize", &format!(r#"{{"protocolVersion":1,"clientCapabilities":{{"session":{{"notices":{{}},"compaction":{{}}}}{more}}}}}"#));
        assert_eq!(at(&hello, &["result", "protocolVersion"]), "1", "{hello}");
        e
    }

    fn raw(dir: &Path) -> Editor {
        let mut child = start(dir);
        let (out, (tx, from)) = (child.stdout.take().unwrap(), mpsc::channel());
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                // 测试的框架先写一行自己的。
                let Ok(line) = line else { return };
                if let Some(k) = line.find("{\"jsonrpc\"") {
                    assert!(json::valid(&line[k..]), "{line}");
                    let _ = tx.send(line[k..].to_owned());
                }
            }
        });
        Editor { to: child.stdin.take(), child, from, dir: dir.into(), n: 0, side: Default::default() }
    }

    fn send(&mut self, bytes: &[u8]) {
        self.to.as_mut().unwrap().write_all(bytes).unwrap();
    }

    fn told(&self) -> String {
        std::fs::read_to_string(self.dir.join("stderr")).unwrap()
    }

    /// 下一行。[`ASIDE`] 那几种和对话没有关系，什么时候来说不准（模型资料是另外的进程取的），另外收在 `side` 里。
    #[track_caller]
    fn next(&self) -> String {
        loop {
            let line = self.line();
            let one = at(&line, &["params", "update"]);
            if !ASIDE.contains(&at(one, &["sessionUpdate"])) {
                return line;
            }
            self.side.borrow_mut().push(one.to_owned());
        }
    }

    #[track_caller]
    fn line(&self) -> String {
        match self.from.recv_timeout(WAIT) {
            Ok(line) => line,
            Err(_) => panic!("没有等到下一行；标准错误：{}", self.told()),
        }
    }

    fn ask(&mut self, method: &str, params: &str) -> u64 {
        self.n += 1;
        let line = format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"method\":\"{method}\",\"params\":{params}}}\n", self.n);
        self.send(line.as_bytes());
        self.n
    }

    /// 等到第 `id` 句的回答：以前的更新（每条是 `update` 那一格），和回答的一行。
    #[track_caller]
    fn until(&self, id: u64) -> (Vec<String>, String) {
        let mut all = Vec::new();
        loop {
            let line = self.next();
            if at(&line, &["id"]) == id.to_string() {
                return (all, line);
            }
            // 要了另外那些的，别的通知也会来。
            if at(&line, &["method"]).starts_with("\"_litemiyu/session/") && self.dir.join("mi-config").exists() {
                continue;
            }
            assert_eq!(at(&line, &["method"]), "\"session/update\"", "{line}");
            all.push(at(&line, &["params", "update"]).to_owned());
        }
    }

    /// 收下来的 `kind` 那几种，没有的等一条。
    #[track_caller]
    fn aside(&self, kind: &str) -> String {
        let its = |u: &String| at(u, &["sessionUpdate"]) == quoted(kind);
        loop {
            let mut side = self.side.borrow_mut();
            if let Some(i) = side.iter().position(its) {
                return side.remove(i);
            }
            side.push(at(&self.line(), &["params", "update"]).to_owned());
        }
    }

    /// 说一句几块的，等到答完。
    #[track_caller]
    fn blocks(&mut self, id: &str, blocks: &[String]) -> (Vec<String>, String) {
        self.call("session/prompt", &format!("{{\"sessionId\":{id},\"prompt\":[{}]}}", blocks.join(",")))
    }

    #[track_caller]
    fn call(&mut self, method: &str, params: &str) -> (Vec<String>, String) {
        let id = self.ask(method, params);
        self.until(id)
    }

    fn work(&self) -> String {
        std::fs::canonicalize(self.dir.join("work")).unwrap().to_str().unwrap().to_owned()
    }

    /// 新开一个会话，交回它的编号（带引号）。
    #[track_caller]
    fn open(&mut self) -> String {
        let (_, line) = self.call("session/new", &format!("{{\"cwd\":{},\"mcpServers\":[]}}", quoted(&self.work())));
        let id = at(&line, &["result", "sessionId"]).to_owned();
        assert_eq!(id.len(), 38, "{line}");
        id
    }

    fn of(&self, id: &str) -> String {
        format!("{{\"sessionId\":{id},\"cwd\":{},\"mcpServers\":[]}}", quoted(&self.work()))
    }

    fn say(&mut self, id: &str, text: &str) -> u64 {
        self.ask("session/prompt", &format!("{{\"sessionId\":{id},\"prompt\":[{{\"type\":\"text\",\"text\":{}}}]}}", quoted(text)))
    }

    /// 等到程序自己退出，交回退出码。
    #[track_caller]
    fn left(&mut self) -> Option<i32> {
        let from = Instant::now();
        loop {
            if let Some(s) = self.child.try_wait().unwrap() {
                return s.code();
            }
            assert!(from.elapsed() < WAIT, "没有退出；标准错误：{}", self.told());
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn says(text: &str) -> Reply {
    Reply::whole(sse(&[&format!(r#"{{"choices":[{{"index":0,"delta":{{"content":{}}},"finish_reason":"stop"}}]}}"#, quoted(text)), "[DONE]"]))
}

/// 一次回答的 `delta` 来了，还没有说完，用在 [`serve_held`] 里：放行以后才说完。`finish_reason` 也留到那时，不然程序等一会儿就自己收尾了。
fn half(delta: &str) -> Reply {
    let end = r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#;
    let whole = sse(&[&format!(r#"{{"choices":[{{"index":0,"delta":{delta}}}]}}"#), end, "[DONE]"]);
    let cut = String::from_utf8_lossy(&whole).find(end).unwrap();
    Reply { parts: vec![whole[..cut].to_vec(), whole[cut..].to_vec()], gap_ms: 0, hold: false }
}

/// 一次回答里调用几个工具：名字、参数。
fn runs(calls: &[(&str, &str)]) -> Reply {
    let all: Vec<String> = calls.iter().enumerate().map(|(i, (name, args))| format!(r#"{{"index":{i},"id":"c{i}","function":{{"name":"{name}","arguments":{}}}}}"#, quoted(args))).collect();
    Reply::whole(sse(&[&format!(r#"{{"choices":[{{"index":0,"delta":{{"tool_calls":[{}]}},"finish_reason":"tool_calls"}}]}}"#, all.join(",")), "[DONE]"]))
}

fn chunk(kind: &str, text: &str) -> String {
    format!("{{\"sessionUpdate\":\"{kind}\",\"content\":{{\"type\":\"text\",\"text\":{}}}}}", quoted(text))
}

fn stops(line: &str) -> &str {
    at(line, &["result", "stopReason"])
}

fn code(line: &str) -> &str {
    at(line, &["error", "code"])
}

/// 等 `ok`，至多三十秒。
#[track_caller]
fn wait(what: &str, mut ok: impl FnMut() -> bool) {
    let from = Instant::now();
    while !ok() {
        assert!(from.elapsed() < WAIT, "没有等到：{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 说到「做」就运行 `cmd`，结果回来了就说完；别的话直接答「好」。
fn doing(cmd: &'static str) -> Fake {
    serve(move |req, _| {
        let last = String::from_utf8_lossy(req);
        let (said, result) = (last.rfind(r#""role":"user""#), last.rfind(r#""role":"tool""#));
        if result > said {
            says("做完了😀")
        } else if last[said.unwrap()..].contains("做") {
            runs(&[("shell", &format!("{{\"command\":{},\"description\":\"跑一下\"}}", quoted(cmd)))])
        } else {
            says("好")
        }
    })
}

#[test]
fn the_handshake_says_what_it_can_do_and_mistakes_have_their_codes() {
    let fake = serve(|_, _| says("好"));
    let dir = test_dir("acp-hello");
    settle_in(&dir, &fake.url(), "");
    configurator(&dir, "");
    let mut e = Editor::raw(&dir);
    let (_, line) = e.call("session/new", "{}");
    assert_eq!((code(&line), at(&line, &["error", "message"])), ("-32600", "\"请先发送 initialize\""));
    // 版本更高的也回第一版；没有声明的不当成声明了。
    let (_, line) = e.call("initialize", r#"{"protocolVersion":9,"clientCapabilities":{"session":null}}"#);
    assert_eq!(
        at(&line, &["result"]),
        format!(
            "{{\"protocolVersion\":1,\"agentCapabilities\":{{\"loadSession\":true,\"sessionCapabilities\":{{\"list\":{{}},\"resume\":{{}},\"close\":{{}},\"delete\":{{}}}},\
             \"promptCapabilities\":{{\"image\":true,\"audio\":false,\"embeddedContext\":true}},\"mcpCapabilities\":{{\"http\":{},\"sse\":false}},\
             \"_meta\":{{\"litemiyu\":{{\"picture\":{{\"maxBytes\":5242880,\"maxSide\":2000}},\"history\":1}}}}}},\
             \"agentInfo\":{{\"name\":\"mi-agent\",\"title\":\"mi\",\"version\":\"{}\"}},\"authMethods\":[]}}",
            // 几种检查一起跑的时候旁边有连 MCP 服务的那个程序，单独跑的没有。
            able(),
            env!("CARGO_PKG_VERSION")
        )
    );
    // 说了要别的几种的才写；手机的程序不用说。
    let able = |e: &mut Editor, more: &str| {
        let (_, line) = e.call("initialize", &format!("{{\"protocolVersion\":1,\"clientCapabilities\":{{\"_meta\":{more}}}}}"));
        at(&line, &["result", "agentCapabilities", "_meta", "litemiyu"]).split_once("\"history\":1").unwrap().1.to_owned()
    };
    let own = ",\"settings\":1,\"ignored\":1,\"models\":3,\"cleared\":1,\"usage\":1,\"preparing\":1,\"woke\":1,\"retry\":1,\"replayMarks\":1,\"undo\":1,\"rename\":1,\"jobs\":2,\"presets\":3,\"loop\":3,\"agents\":2,\"peers\":1,\"context\":1,\"window\":1,\"say\":1,\"skills\":1,\"tools\":1";
    for (more, want) in [("{\"litemiyu\":{}}", own), ("{\"litemiyu\":null}", ""), ("null", ""), ("{\"别的\":{}}", ""), ("{\"litemiyu\":{\"以后的\":1}}", own), ("{}", "")] {
        assert_eq!(able(&mut e, more), format!("{want}}}"), "{more}");
    }
    std::fs::create_dir_all(dir.join("app")).unwrap();
    settle_in(&dir.join("app"), &fake.url(), "");
    std::fs::write(dir.join("app/phone"), "").unwrap();
    assert_eq!(able(&mut Editor::raw(&dir.join("app")), "null"), format!("{own},\"linux\":1}}"));
    // 收不下的几行各答一句，编号是空的；通知、对我们的回答不答。
    for (line, want) in [("{坏了\n", "-32700"), ("[]\n", "-32600"), ("{\"jsonrpc\":\"2.0\"}\n", "-32600")] {
        e.send(line.as_bytes());
        let got = e.next();
        assert_eq!((at(&got, &["id"]), code(&got)), ("null", want), "{line}");
    }
    e.send("{\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{}}\n{\"jsonrpc\":\"2.0\",\"method\":\"$/没见过\"}\n\n{\"jsonrpc\":\"2.0\",\"method\":\"session/cancel\",\"params\":{\"sessionId\":\"没有\"}}\n".as_bytes());
    let (_, line) = e.call("session/没见过", "{}");
    assert_eq!((code(&line), at(&line, &["error", "message"])), ("-32601", "\"Method not found\""));
    // 编号写成字的照原样抄回来。
    e.send("{\"id\":\"甲\\\"\",\"method\":\"session\\/list\"}\n".as_bytes());
    assert_eq!(e.next(), "{\"jsonrpc\":\"2.0\",\"id\":\"甲\\\"\",\"result\":{\"sessions\":[]}}");
    let gone = "\"019b3bbc-fd40-7000-8000-000000000001\"";
    for (method, params, want) in [
        ("session/new", "{\"cwd\":\"相对的\"}".to_owned(), "-32602"),
        ("session/new", "{}".into(), "-32602"),
        ("session/new", "{\"cwd\":\"/没有这个目录\"}".into(), "-32602"),
        ("session/load", e.of(gone), "-32002"),
        ("session/resume", e.of("\"../../x\""), "-32002"),
        ("session/prompt", e.of(gone), "-32002"),
        ("session/list", "{\"cursor\":\"x\"}".into(), "-32602"),
    ] {
        let (_, line) = e.call(method, &params);
        assert_eq!(code(&line), want, "{method} {params}: {line}");
        let named = at(&line, &["error", "data", "sessionId"]);
        assert_eq!(named, if want == "-32002" { at(&params, &["sessionId"]) } else { "" }, "{line}");
    }
    // 没有的，关掉、删掉都算好了。
    for method in ["session/close", "session/delete"] {
        for id in [gone, "\"x/../y\"", "null"] {
            assert_eq!(at(&e.call(method, &e.of(id)).1, &["result"]), "{}");
        }
    }
    let id = e.open();
    let n = e.say(&id, " \n ");
    assert_eq!(code(&e.until(n).1), "-32602");
    // 编辑器关了标准输入：自己退出。
    e.to = None;
    assert_eq!((e.left(), fake.texts().len()), (Some(0), 0));
}

#[test]
fn a_prompt_streams_its_answer_and_ends() {
    let fake = doing("echo 出来了; exit 3");
    let mut e = Editor::new("acp-say", &fake, "");
    let id = e.open();
    let n = e.say(&id, "你好");
    assert_eq!(e.until(n), (vec![chunk("agent_message_chunk", "好")], format!("{{\"jsonrpc\":\"2.0\",\"id\":{n},\"result\":{{\"stopReason\":\"end_turn\"}}}}")));
    let n = e.say(&id, "做");
    let (all, line) = e.until(n);
    let call = at(&all[0], &["toolCallId"]);
    assert!(call.ends_with("/c0\""), "{all:?}");
    assert_eq!(all, [
        format!("{{\"sessionUpdate\":\"tool_call\",\"toolCallId\":{call},\"title\":\"执行命令 echo 出来了; exit 3\",\"name\":\"shell\",\"kind\":\"execute\",\"status\":\"in_progress\",\"rawInput\":{{\"command\":\"echo 出来了; exit 3\",\"description\":\"跑一下\"}}}}"),
        format!("{{\"sessionUpdate\":\"tool_call_update\",\"toolCallId\":{call},\"status\":\"failed\",\"content\":[{{\"type\":\"content\",\"content\":{{\"type\":\"text\",\"text\":{}}}}}]}}", at(&all[1], &["content", "0", "content", "text"])),
        chunk("agent_message_chunk", "做完了😀"),
    ]);
    assert!(all[1].contains("出来了") && stops(&line) == "\"end_turn\"");
    // 重放的和当时报的一样，多了人说的话；接上的不重放。
    let (again, line) = e.call("session/load", &e.of(&id));
    let mut want = vec![chunk("user_message_chunk", "你好"), chunk("agent_message_chunk", "好"), chunk("user_message_chunk", "做")];
    want.extend(all);
    assert_eq!(&again, &want);
    assert!(at(&line, &["result"]).starts_with("{\"configOptions\":[{") && !line.contains("sessionId"), "{line}");
    assert_eq!(e.call("session/resume", &e.of(&id)).0, [""; 0]);
    // 关掉以后，别的进程打得开；没有开着的不能说话。
    assert_eq!(at(&e.call("session/close", &e.of(&id)).1, &["result"]), "{}");
    let n = e.say(&id, "还在吗");
    assert_eq!(code(&e.until(n).1), "-32002");
    let mut other = Editor::again(&e.dir);
    let (again, _) = other.call("session/load", &other.of(&id));
    assert_eq!(again, want);
    // 开在别的进程里的怎样回答，用真的程序试（`tools/pty-drive.py` 的 `acp_leaves_a_session_open_elsewhere_alone`）：测试里的 [`crate::base::fsx::lock`] 会等锁放开。
    let n = other.say(&id, "接着");
    assert_eq!(stops(&other.until(n).1), "\"end_turn\"");
}

#[test]
fn sessions_are_listed_and_deleted() {
    let fake = serve(|_, _| says("好"));
    let mut e = Editor::new("acp-list", &fake, "");
    let (a, b) = (e.open(), e.open());
    // 还没有说过话的不列。
    let n = e.say(&a, "头一个");
    e.until(n);
    let (_, line) = e.call("session/list", "{}");
    let one = at(&line, &["result", "sessions", "0"]).to_owned();
    assert_eq!((at(&one, &["sessionId"]), at(&one, &["cwd"]), at(&one, &["title"])), (&*a, &*quoted(&e.work()), "\"头一个\""), "{line}");
    let when = at(&one, &["updatedAt"]);
    assert!(when.len() >= 22 && when.ends_with("Z\"") && when.as_bytes()[11] == b'T', "{when}");
    assert_eq!(at(&line, &["result", "sessions", "1"]), "");
    // 换一个目录接着的，照新的目录。
    let other = e.dir.join("别处");
    std::fs::create_dir(&other).unwrap();
    assert!(Command::new("ln").arg("-s").arg(&other).arg(e.dir.join("链接")).status().unwrap().success());
    assert_eq!(at(&e.call("session/close", &e.of(&a)).1, &["result"]), "{}");
    let there = format!("{{\"sessionId\":{a},\"cwd\":{}}}", quoted(e.dir.join("链接").to_str().unwrap()));
    assert_eq!(code(&e.call("session/resume", &there).1), "");
    let n = e.say(&a, "再说");
    e.until(n);
    assert!(fake.texts().last().unwrap().contains(std::fs::canonicalize(&other).unwrap().to_str().unwrap()));
    assert!(at(&e.call("session/list", &there).1, &["result", "sessions"]).contains(&*a));
    assert_eq!(at(&e.call("session/list", &e.of(&b)).1, &["result", "sessions"]), "[]");
    for id in [&a, &b] {
        assert_eq!(at(&e.call("session/delete", &e.of(id)).1, &["result"]), "{}");
        assert_eq!(code(&e.call("session/load", &e.of(id)).1), "-32002");
    }
    assert_eq!(at(&e.call("session/list", "{\"cwd\":null}").1, &["result", "sessions"]), "[]");
    assert_eq!(std::fs::read_dir(e.dir.join("home/data/sessions")).unwrap().count(), 0);
}

#[test]
fn stopping_answers_the_prompt_and_leaves_nothing_running() {
    let fake = doing("echo $$ > pid; sleep 100 & wait");
    let mut e = Editor::new("acp-stop", &fake, "");
    let id = e.open();
    let pid = e.dir.join("work/pid");
    let alive = || std::fs::read_to_string(&pid).ok().and_then(|p| p.trim().parse::<u32>().ok()).filter(|&p| crate::testkit::peek::state(p).is_some());
    for how in ["session/cancel", "$/cancel_request", "session/close", "session/delete", "关掉"] {
        let _ = std::fs::remove_file(&pid);
        let id = if how == "session/delete" || how == "关掉" { e.open() } else { id.clone() };
        let n = e.say(&id, "做");
        wait("命令跑起来", || alive().is_some());
        // 在答的时候不能再说一句，也不能重放。
        let m = e.say(&id, "插一句");
        e.ask("session/load", &e.of(&id));
        let (mut got, mut left) = (Vec::new(), 0);
        while left < 2 {
            let line = e.next();
            left += (code(&line) == "-32600") as i32;
            got.push(line);
        }
        assert!(got.iter().any(|l| at(l, &["id"]) == m.to_string() && l.contains("尚未处理完毕")), "{got:?}");
        match how {
            "关掉" => e.to = None,
            "$/cancel_request" => e.send(format!("{{\"method\":\"{how}\",\"params\":{{\"requestId\":{n}}}}}\n").as_bytes()),
            "session/cancel" => e.send(format!("{{\"method\":\"{how}\",\"params\":{{\"sessionId\":{id}}}}}\n").as_bytes()),
            _ => _ = e.ask(how, &e.of(&id)),
        }
        let (all, line) = e.until(n);
        assert_eq!(stops(&line), "\"cancelled\"", "{how}: {line}");
        assert!(all.last().is_none_or(|u| u.contains("\"failed\"")), "{all:?}");
        if how.starts_with("session/") && how != "session/cancel" {
            assert_eq!(at(&e.next(), &["result"]), "{}");
        }
        if how == "session/close" {
            assert_eq!(code(&e.call("session/resume", &e.of(&id)).1), "");
        }
        wait("命令停下", || alive().is_none());
    }
    assert_eq!(e.left(), Some(0));
}

/// 盘很慢，记忆还没有读好就停下：编辑器收不回话，那一句照样留在会话里，下一次请求带着它。
#[test]
fn a_prompt_stopped_before_it_was_written_is_not_lost() {
    let fake = serve(|_, _| says("好😀"));
    let e = Editor::new("acp-slow", &fake, "");
    std::fs::write(e.dir.join("slow"), "").unwrap();
    let mut e = Editor::again(&e.dir.clone());
    let id = e.open();
    let n = e.say(&id, "还没有写下的😀");
    e.send(format!("{{\"method\":\"session/cancel\",\"params\":{{\"sessionId\":{id}}}}}\n").as_bytes());
    assert_eq!(stops(&e.until(n).1), "\"cancelled\"");
    std::fs::remove_file(e.dir.join("slow")).unwrap();
    let n = e.say(&id, "接着说");
    assert_eq!(stops(&e.until(n).1), "\"end_turn\"");
    let sent = String::from_utf8(fake.requests.lock().unwrap().last().unwrap().clone()).unwrap();
    assert!(sent.find("还没有写下的😀").unwrap() < sent.find("接着说").unwrap() && fake.requests.lock().unwrap().len() == 1, "{sent}");
}

/// 会话自己在忙（后台命令结束了，AI 在答）的时候说的一句：等它真的进了请求才算，不拿前一轮的结束当成它的回答。
#[test]
fn a_prompt_during_a_turn_of_its_own_waits_for_its_own_answer() {
    let go = Arc::new(AtomicBool::new(false));
    let held = go.clone();
    let fake = serve_held(move || wait("放行", || held.load(Ordering::Relaxed)), |req, _| {
        let last = String::from_utf8_lossy(req);
        let last = &last[last.rfind(r#""role":"user""#).unwrap()..];
        if last.contains("第二句") {
            says("答第二句")
        } else if last.contains(r#""role":"tool""#) {
            says("放到后台了")
        } else if last.contains("做") {
            runs(&[("shell", r#"{"command":"until [ -e go ]; do sleep 0.02; done","description":"等","run_in_background":true}"#)])
        } else {
            // 后台命令结束的那一轮：说到一半停住。
            half(&format!("{{\"content\":{}}}", quoted("它自己说的")))
        }
    });
    for how in ["说一句", "停掉再说", "只收回这一句"] {
        go.store(false, Ordering::Relaxed);
        let mut e = Editor::new("acp-own", &fake, "");
        let id = e.open();
        let n = e.say(&id, "做");
        assert_eq!(stops(&e.until(n).1), "\"end_turn\"");
        std::fs::write(e.dir.join("work/go"), "").unwrap();
        // 没有人问，也看得到它说的。
        assert_eq!(at(&e.next(), &["params", "update"]), chunk("agent_message_chunk", "它自己说的"));
        if how == "停掉再说" {
            e.send(format!("{{\"method\":\"session/cancel\",\"params\":{{\"sessionId\":{id}}}}}\n").as_bytes());
        }
        if how == "只收回这一句" {
            // 两行一次写：隔开了的话，程序可能已经掐断这次回答、把这一句发出去了，收回它就要停下整个一轮。
            e.n += 1;
            let (n, said) = (e.n, text("第二句"));
            e.send(format!("{{\"id\":{n},\"method\":\"session/prompt\",\"params\":{{\"sessionId\":{id},\"prompt\":[{said}]}}}}\n{{\"method\":\"$/cancel_request\",\"params\":{{\"requestId\":{n}}}}}\n").as_bytes());
            assert_eq!(stops(&e.until(n).1), "\"cancelled\"");
            // 它自己的那一轮没有停，说得完。
            go.store(true, Ordering::Relaxed);
            let log = e.dir.join("home/data/sessions").join(id.trim_matches('"')).join("log.jsonl");
            let ends = || std::fs::read_to_string(&log).unwrap().lines().filter(|l| l.starts_with("{\"k\":\"end\"")).map(String::from).collect::<Vec<_>>();
            wait("它自己的一轮说完", || ends().len() == 2);
            assert!(ends()[1].contains("\"completed\""), "{:?}", ends());
            continue;
        }
        let n = e.say(&id, "第二句");
        let (all, line) = e.until(n);
        assert_eq!((all.last().map(|s| &**s), stops(&line)), (Some(&*chunk("agent_message_chunk", "答第二句")), "\"end_turn\""), "{how}");
        go.store(true, Ordering::Relaxed);
        // 重放的和当时看到的一样：后台命令的回报不是人说的话。
        let (again, _) = e.call("session/load", &e.of(&id));
        let mine: Vec<_> = again.iter().filter(|u| u.contains("user_message_chunk")).collect();
        assert_eq!(mine, [&chunk("user_message_chunk", "做"), &chunk("user_message_chunk", "第二句")]);
        assert!(again.contains(&chunk("agent_message_chunk", "答第二句")) && !again.iter().any(|u| u.contains("command-ended")), "{again:?}");
    }
    go.store(true, Ordering::Relaxed);
}

#[test]
fn a_failed_turn_says_why_and_what_kind() {
    let fake = serve(|_, _| Reply::whole(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 31\r\n\r\n{\"error\":{\"message\":\"bad key\"}}".to_vec()));
    let mut e = Editor::new("acp-fail", &fake, "");
    let id = e.open();
    let n = e.say(&id, "你好");
    let (_, line) = e.until(n);
    assert_eq!((code(&line), at(&line, &["error", "data"])), ("-32603", "{\"class\":\"auth\"}"));
    assert!(at(&line, &["error", "message"]).contains("bad key"), "{line}");
    // 出过错的照样接着说；配置改了的，下一句就照新的。
    std::fs::write(e.dir.join("home/config/config.toml"), "tui.tab = 2\n不对的 = 1\n").unwrap();
    let n = e.say(&id, "再来");
    let (_, line) = e.until(n);
    assert_eq!((code(&line), at(&line, &["error", "data", "class"])), ("-32603", "\"no_model\""), "{line}");
    assert!(e.told().contains("不对的 不是有效的配置项") && !e.told().contains("tui.tab"), "{}", e.told());
    assert_eq!(fake.texts().len(), 1);
}

/// 双方同时写一大堆：各自等对方读，谁也不能卡住。
#[test]
fn both_sides_may_write_at_once() {
    let long = "长😀".repeat(60_000);
    let fake = serve(move |_, _| says(&long));
    let dir = test_dir("acp-both");
    settle_in(&dir, &fake.url(), "[acp]\nline_max_mb = 1\n");
    let mut e = Editor::again(&dir);
    let id = e.open();
    let n = e.say(&id, "写长的");
    e.until(n);
    drop(e);
    // 不经过那个一直在读的线程：先把要写的全写完，再读。
    let mut child = start(&dir);
    let mut to = child.stdin.take().unwrap();
    let work = quoted(std::fs::canonicalize(dir.join("work")).unwrap().to_str().unwrap());
    to.write_all(b"{\"id\":0,\"method\":\"initialize\"}\n").unwrap();
    for n in 1..=5 {
        to.write_all(format!("{{\"id\":{n},\"method\":\"session/load\",\"params\":{{\"sessionId\":{id},\"cwd\":{work}}}}}\n").as_bytes()).unwrap();
    }
    for n in 6..3000 {
        to.write_all(format!("{{\"id\":{n},\"method\":\"没有这个方法，写长一点\"}}\n").as_bytes()).unwrap();
    }
    // 太长的一行丢掉，答一句；最后的半行也算一行。
    to.write_all(&[b'x'; (1 << 20) + 1]).unwrap();
    to.write_all(b"\n{\"id\":3000,\"method\":\"session/list\"}").unwrap();
    drop(to);
    let mut all = String::new();
    child.stdout.take().unwrap().read_to_string(&mut all).unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(0));
    let lines: Vec<&str> = all.lines().filter_map(|l| Some(&l[l.find("{\"jsonrpc\"")?..])).collect();
    assert!(lines.iter().all(|l| json::valid(l)));
    let ids: Vec<&str> = lines.iter().map(|l| at(l, &["id"])).filter(|i| !i.is_empty()).collect();
    let want: Vec<String> = (0..3000).map(|n| n.to_string()).chain(["null".into(), "3000".into()]).collect();
    assert_eq!(ids, want);
    assert_eq!(lines.iter().filter(|l| l.contains("user_message_chunk")).count(), 5);
    assert_eq!(code(lines[lines.len() - 2]), "-32600");
}

/// 编辑器不读我们写的，又突然没有了：不卡住，命令停下，说过的话都在日志里。
#[test]
fn an_editor_that_dies_leaves_a_whole_session_behind() {
    let long = "长😀".repeat(60_000);
    let fake = serve(move |_, _| says(&long));
    let dir = test_dir("acp-dies");
    settle_in(&dir, &fake.url(), "[acp]\nexit_wait_s = 1\n");
    let work = quoted(std::fs::canonicalize(dir.join("work")).unwrap().to_str().unwrap());
    // 读的一头关了；读的一头开着、不读，写的一头关了；收到结束的信号。
    for how in ["不读了", "关了标准输入", "信号"] {
        let mut child = start(&dir);
        let (mut to, from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let mut from = BufReader::new(from);
        to.write_all(format!("{{\"id\":0,\"method\":\"initialize\"}}\n{{\"id\":1,\"method\":\"session/new\",\"params\":{{\"cwd\":{work}}}}}\n").as_bytes()).unwrap();
        let mut line = String::new();
        while !line.contains("\"id\":1,") {
            line.clear();
            assert!(from.read_line(&mut line).unwrap() > 0);
        }
        let id = at(&line, &["result", "sessionId"]).to_owned();
        to.write_all(format!("{{\"id\":2,\"method\":\"session/prompt\",\"params\":{{\"sessionId\":{id},\"prompt\":[{{\"type\":\"text\",\"text\":\"{how}\"}}]}}}}\n").as_bytes()).unwrap();
        let log = dir.join("home/data/sessions").join(id.trim_matches('"')).join("log.jsonl");
        // 写到一半的可能断在一个字中间。
        wait("说的话进了日志", || std::fs::read(&log).is_ok_and(|s| String::from_utf8_lossy(&s).contains(how)));
        let (mut to, mut from) = (Some(to), Some(from));
        match how {
            "不读了" => from = None,
            "关了标准输入" => to = None,
            _ => assert!(Command::new("kill").arg(child.id().to_string()).status().unwrap().success()),
        }
        let at = Instant::now();
        wait("退出", || child.try_wait().unwrap().is_some());
        assert_eq!(child.wait().unwrap().code(), Some(0), "{how}");
        assert!(at.elapsed() < Duration::from_secs(10), "{how}");
        drop((to, from));
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.lines().all(json::valid) && text.contains("\"k\":\"end\""), "{how}");
    }
}

#[test]
fn a_moment_is_written_in_utc() {
    for (ms, want) in [(0, "1970-01-01T00:00:00Z"), (1_766_233_800_120, "2025-12-20T12:30:00.12Z"), (1_766_233_805_007, "2025-12-20T12:30:05.007Z"), (999, "1970-01-01T00:00:00.999Z")] {
        assert_eq!(stamp(ms), want);
    }
}

#[test]
fn the_blocks_of_a_prompt_become_one_message() {
    let p = r#"{"prompt":[{"type":"text","text":"看看"},{"type":"text","text":""},{"type":"resource_link","uri":"file:///a/b.rs"},{"type":"resource","resource":{"uri":"file:///c.txt","text":"内容😀"}},{"type":"resource","resource":{"uri":"zed://x","blob":"AA=="}},{"type":"audio","data":"x"},1]}"#;
    assert_eq!(said(Raw(p)).0, "看看\n/a/b.rs\n/c.txt\n```\n内容😀\n```\nzed://x");
    assert_eq!([said(Raw("{}")).0, said(Raw("null")).0, said(Raw(r#"{"prompt":1}"#)).0], [""; 3]);
}

/// 日志读不了的会话打开时报错，同时放开它：别的程序用得了，修好以后就在这里也打得开。
#[test]
fn a_session_that_could_not_be_read_opens_once_it_can() {
    let fake = serve(|_, _| says("好"));
    let mut e = Editor::new("acp-unread", &fake, "");
    let id = e.open();
    let n = e.say(&id, "一句😀");
    e.until(n);
    assert_eq!(at(&e.call("session/close", &e.of(&id)).1, &["result"]), "{}");
    let log = e.dir.join("home/data/sessions").join(id.trim_matches('"')).join("log.jsonl");
    let good = std::fs::read(&log).unwrap();
    std::fs::write(&log, [&*good, b"{\"k\":\"revert\",\"to\":0}\n"].concat()).unwrap();
    for _ in 0..2 {
        assert_eq!(code(&e.call("session/load", &e.of(&id)).1), "-32603");
    }
    std::fs::write(&log, &good).unwrap();
    for e in [&mut Editor::again(&e.dir), &mut e] {
        let (all, line) = e.call("session/load", &e.of(&id));
        assert!(code(&line).is_empty() && all[0].contains("一句😀"), "{line}");
        e.call("session/close", &e.of(&id));
    }
}

/// 模型分级的几档排在各家的模型前面，说明是它现在的模型；没有填的、填了用不了的不列，也选不了。
#[test]
fn the_tiers_that_can_be_used_are_listed_first_and_picked() {
    let fake = serve(|_, _| says("好"));
    let dir = test_dir("acp-tier");
    settle_in(&dir, &fake.url(), "[providers.locked]\nbase_url = \"http://127.0.0.1:1\"\nkey = { secret = \"nokey\" }\n");
    let conf = dir.join("home/config/config.toml");
    let plain = std::fs::read_to_string(&conf).unwrap();
    let fill = |tiers: &str| std::fs::write(&conf, plain.replacen("[models]\n", &format!("[models]\n{tiers}"), 1)).unwrap();
    assert!(plain.contains("[models]\n"), "{plain}");
    fill("flagship = \"p/大😀\"\nlite = \"locked/x\"\n");
    let mut e = Editor::again(&dir);
    let (_, line) = e.call("session/new", &format!("{{\"cwd\":{},\"mcpServers\":[]}}", quoted(&e.work())));
    let id = at(&line, &["result", "sessionId"]).to_owned();
    let listed = |line: &str| items(at(line, &["result", "configOptions", "0", "options"]));
    let big = "{\"value\":\"@flagship\",\"name\":\"@旗舰\",\"description\":\"p/大😀\"}";
    assert_eq!(listed(&line)[0], big, "{line}");
    assert!(!line.contains("@normal") && !line.contains("@lite"), "{line}");
    // 写着一家没有的供应商的，和没有填一样不列。
    fill("flagship = \"nope/x\"\nnormal = \"没有斜杠\"\nlite = \"p/小😀\"\n");
    let (_, line) = e.call("session/new", &format!("{{\"cwd\":{},\"mcpServers\":[]}}", quoted(&e.work())));
    assert!(listed(&line)[0].contains("@lite") && !line.contains("@flagship") && !line.contains("@normal"), "{line}");
    fill("flagship = \"p/大😀\"\nlite = \"locked/x\"\n");
    let pick = |e: &mut Editor, value: &str| e.call("session/set_config_option", &format!("{{\"sessionId\":{id},\"configId\":\"model\",\"value\":{}}}", quoted(value))).1;
    for value in ["@normal", "@lite", "@没有"] {
        assert_eq!(code(&pick(&mut e, value)), "-32602", "{value}");
    }
    let line = pick(&mut e, "@flagship");
    assert_eq!((at(&line, &["result", "configOptions", "0", "currentValue"]), &*listed(&line)[0]), ("\"@flagship\"", big), "{line}");
    assert_eq!(listed(&line).iter().filter(|x| x.contains("@flagship")).count(), 1, "正在用的不列两遍：{line}");
    let n = e.say(&id, "你好");
    e.until(n);
    assert!(fake.texts().pop().unwrap().contains("大😀"));
    // 正在用的一档后来没有填了，列着的只有别的一档：照样显示得出来。
    fill("normal = \"p/m\"\n");
    e.open();
    // 模型的列表取回来时也报一次，可能先到：等到两样都有。
    let both = |new: &str| new.contains("{\"value\":\"@flagship\",\"name\":\"@旗舰\"}") && new.contains("\"@normal\"");
    while !both(&e.aside("config_option_update")) {}
}

/// 编辑器里的两个下拉框：列出来的只有用得了的，选了就换，重开还是它。
#[test]
fn the_model_and_the_effort_are_picked_from_lists() {
    let fake = serve(|_, _| says("好"));
    let dir = test_dir("acp-pick");
    let more = "[providers.q]\nbase_url = \"http://127.0.0.1:1\"\n[providers.locked]\nbase_url = \"http://127.0.0.1:1\"\nkey.env = \"YUJIAN_没有\"\n";
    settle_in(&dir, &fake.url(), more);
    std::fs::create_dir_all(dir.join("home/cache/models")).unwrap();
    std::fs::write(dir.join("home/cache/models/p.tsv"), "m\topenai-chat\t\t8000\t0\t\t\n想得多\topenai-chat\t\t9000\t0\t\tlow high \n").unwrap();
    std::fs::write(dir.join("home/cache/models/q.tsv"), "组织/甲😀\topenai-chat\t\t0\t0\t\t\n").unwrap();
    let mut e = Editor::again(&dir);
    let (_, line) = e.call("session/new", &format!("{{\"cwd\":{},\"mcpServers\":[{{\"type\":\"sse\",\"name\":\"甲\"}},{{\"type\":\"sse\",\"name\":\"乙\"}}]}}", quoted(&e.work())));
    let id = at(&line, &["result", "sessionId"]).to_owned();
    let list = |now: &str| {
        format!(
            "{{\"id\":\"model\",\"name\":\"模型\",\"category\":\"model\",\"type\":\"select\",\"currentValue\":\"{now}\",\"options\":[{{\"value\":\"p/m\",\"name\":\"m\",\"description\":\"p\"}},\
             {{\"value\":\"p/想得多\",\"name\":\"想得多\",\"description\":\"p\"}},{{\"value\":\"q/组织/甲😀\",\"name\":\"组织/甲😀\",\"description\":\"q\"}}]}}"
        )
    };
    let effort = |now: &str| {
        format!(
            ",{{\"id\":\"effort\",\"name\":\"思考强度\",\"category\":\"thought_level\",\"type\":\"select\",\"currentValue\":\"{now}\",\
             \"options\":[{{\"value\":\"default\",\"name\":\"默认\"}},{{\"value\":\"low\",\"name\":\"low\"}},{{\"value\":\"high\",\"name\":\"high\"}}]}}"
        )
    };
    assert_eq!(at(&line, &["result"]), format!("{{\"configOptions\":[{}],\"sessionId\":{id}}}", list("p/m")));
    let words = r#"{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"compact","description":"压缩上下文","input":{"hint":"对摘要的要求（可选）"}},{"name":"clear","description":"清空上下文"}]}"#;
    assert_eq!(e.aside("available_commands_update"), words);
    assert_eq!(e.aside("notice"), r#"{"sessionUpdate":"notice","severity":"warning","title":"不支持编辑器配置的 MCP 服务：甲, 乙"}"#);
    assert!(e.told().contains("不支持编辑器配置的 MCP 服务：甲, 乙"));
    let pick = |e: &mut Editor, what: &str, value: &str| e.call("session/set_config_option", &format!("{{\"sessionId\":{id},\"configId\":\"{what}\",\"value\":{}}}", quoted(value))).1;
    // 没有这一项、没有这个模型、少了密钥的、这个模型没有的一档：都不换。
    for (what, value) in [("mode", "p/m"), ("model", "p/没有"), ("model", "locked/x"), ("model", ""), ("effort", "high"), ("effort", "default")] {
        let line = pick(&mut e, what, value);
        assert_eq!((code(&line), at(&line, &["error", "message"])), ("-32602", "\"选项不存在，或者当前无法选择\""), "{what} {value}");
    }
    assert_eq!(code(&e.call("session/set_config_option", &e.of("\"没有\"")).1), "-32002");
    assert_eq!(at(&pick(&mut e, "model", "p/想得多"), &["result"]), format!("{{\"configOptions\":[{}{}]}}", list("p/想得多"), effort("default")));
    assert_eq!(code(&pick(&mut e, "effort", "没有这一档")), "-32602");
    assert!(pick(&mut e, "effort", "high").contains(&effort("high")));
    let n = e.say(&id, "你好");
    e.until(n);
    let sent = fake.texts().pop().unwrap();
    assert!(sent.contains("想得多") && sent.contains("\"high\""), "{sent}");
    // 换了没有这一档的模型，照默认的；换回来也是。
    assert_eq!(at(&pick(&mut e, "model", "p/m"), &["result", "configOptions", "1"]), "");
    assert!(pick(&mut e, "model", "p/想得多").contains(&effort("high")));
    assert!(pick(&mut e, "effort", "default").contains(&effort("default")));
    // 配置里没有它了：照样显示得出来。
    std::fs::write(dir.join("home/config/config.toml"), "[providers.q]\nbase_url = \"http://127.0.0.1:1\"\n").unwrap();
    let other = e.open();
    let new = e.aside("config_option_update");
    assert!(new.starts_with("{\"sessionUpdate\":\"config_option_update\",\"configOptions\":[{\"id\":\"model\""), "{new}");
    let (_, line) = e.call("session/resume", &e.of(&other));
    assert_eq!(at(&line, &["result", "configOptions", "0", "options", "0"]), "{\"value\":\"\",\"name\":\"未设置模型\"}", "{line}");
    assert!(at(&line, &["result", "configOptions", "0", "options", "1"]).contains("组织/甲😀"));
}

/// 一次回答，另外报用掉多少。
fn costs(text: &str, input: u64) -> Reply {
    Reply::whole(sse(&[&format!(r#"{{"choices":[{{"index":0,"delta":{{"content":{}}},"finish_reason":"stop"}}],"usage":{{"prompt_tokens":{input},"completion_tokens":10}}}}"#, quoted(text)), "[DONE]"]))
}

/// 每一轮以后报一次用量；`/compact`、`/clear` 不发给模型，说一句结果就答完。
#[test]
fn commands_are_done_here_and_the_usage_follows() {
    let fake = serve(|req, _| {
        let all = String::from_utf8_lossy(req);
        let last = &all[all.rfind(r#""role":"user""#).unwrap()..];
        if last.contains("<summary>") { costs("<summary>\n做到哪了：全好了😀\n</summary>", 900) } else { costs(&"很长的回答。".repeat(2000), 4000) }
    });
    let mut e = Editor::new("acp-fold", &fake, "[providers.p.models.m]\nwindow = 200000\nprice.input = 2.5\nprice.output = 10\n[compaction]\ntail_tokens = 1\n");
    let id = e.open();
    let run = |e: &mut Editor, text: &str| {
        let n = e.say(&id, text);
        let (all, line) = e.until(n);
        assert_eq!(stops(&line), "\"end_turn\"", "{text}: {line}");
        all
    };
    // 没有可压的、可清空的：说一声，不算出错。
    assert_eq!(run(&mut e, "/compact"), [chunk("agent_message_chunk", "没有可压缩的内容")]);
    assert_eq!(run(&mut e, " /clear\n"), [chunk("agent_message_chunk", "上下文为空")]);
    assert_eq!(fake.texts().len(), 0);
    e.side.borrow_mut().clear();
    run(&mut e, "你好");
    assert_eq!(e.aside("usage_update"), r#"{"sessionUpdate":"usage_update","used":4010,"size":200000,"cost":{"amount":0.0101,"currency":"USD"}}"#);
    // 不是命令的照平常的话发给模型。
    run(&mut e, "/clear 一下");
    run(&mut e, "/compactor");
    assert_eq!(fake.texts().len(), 3);
    let all = run(&mut e, "/compact 只留结论");
    let which = at(&all[0], &["compactionId"]).to_owned();
    assert!(which.starts_with("\"compaction-") && which.ends_with("-1\""), "{all:?}");
    let step = |status: &str| format!("{{\"sessionUpdate\":\"compaction_update\",\"compactionId\":{which},\"status\":\"{status}\"}}");
    assert_eq!(all[..2], [step("in_progress"), step("completed")]);
    assert!(all.len() == 3 && all[2].contains("上下文已压缩：") && all[2].contains(" token"), "{all:?}");
    assert!(fake.texts().len() == 4 && fake.texts()[3].contains("只留结论"));
    e.side.borrow_mut().retain(|u| !u.contains("usage_update"));
    assert_eq!(run(&mut e, "/clear"), [chunk("agent_message_chunk", "上下文已清空")]);
    let used = e.aside("usage_update");
    assert!(used.contains("\"cost\""), "{used}");
    // 重放里没有压缩，也没有命令。
    let (again, _) = e.call("session/load", &e.of(&id));
    assert_eq!(again.iter().filter(|u| u.contains("user_message_chunk")).count(), 3, "{again:?}");
    assert!(!again.iter().any(|u| u.contains("compaction") || u.contains("上下文")));
}

/// 停下正在写的摘要；会话自己在忙的时候来的命令，等它空了再办，停下就不办了。
#[test]
fn commands_wait_for_the_turn_and_can_be_stopped() {
    let go = Arc::new(AtomicBool::new(false));
    let held = go.clone();
    let fake = serve_held(move || wait("放行", || held.load(Ordering::Relaxed)), |req, _| {
        let all = String::from_utf8_lossy(req);
        let last = &all[all.rfind(r#""role":"user""#).unwrap()..];
        if last.contains("<summary>") {
            half(r#"{"content":"<summary>摘要</summary>"}"#)
        } else if last.contains(r#""role":"tool""#) {
            says(&"放到后台了。".repeat(2000))
        } else if last.contains("做") {
            runs(&[("shell", r#"{"command":"until [ -e go ]; do sleep 0.02; done","description":"等","run_in_background":true}"#)])
        } else {
            half(r#"{"content":"它自己说的"}"#)
        }
    });
    for how in ["等", "停下", "只停命令", "关掉", "断开", "断开时要压缩"] {
        go.store(false, Ordering::Relaxed);
        let mut e = Editor::new("acp-later", &fake, "[compaction]\ntail_tokens = 1\n");
        let id = e.open();
        let n = e.say(&id, "做");
        assert_eq!(stops(&e.until(n).1), "\"end_turn\"");
        let stop = |e: &mut Editor| e.send(format!("{{\"method\":\"session/cancel\",\"params\":{{\"sessionId\":{id}}}}}\n").as_bytes());
        if how == "停下" {
            // 正在压的停得下来，不说话；接着还能再压。
            let n = e.say(&id, "/compact 留着结论");
            let first = e.next();
            assert_eq!(at(&first, &["params", "update", "status"]), "\"in_progress\"", "{first}");
            stop(&mut e);
            let (all, line) = e.until(n);
            assert_eq!((all.len(), at(&all[0], &["status"]), stops(&line)), (1, "\"cancelled\"", "\"cancelled\""), "{all:?}");
        }
        std::fs::write(e.dir.join("work/go"), "").unwrap();
        assert_eq!(at(&e.next(), &["params", "update"]), chunk("agent_message_chunk", "它自己说的"), "{how}");
        let n = e.say(&id, if how == "断开时要压缩" { "/compact 留着结论" } else { "/clear" });
        match how {
            "等" => go.store(true, Ordering::Relaxed),
            "停下" => stop(&mut e),
            "断开" | "断开时要压缩" => e.to = None,
            "只停命令" => e.send(format!("{{\"method\":\"$/cancel_request\",\"params\":{{\"requestId\":{n}}}}}\n").as_bytes()),
            _ => _ = e.ask("session/close", &e.of(&id)),
        }
        let (all, line) = e.until(n);
        if how == "等" {
            assert_eq!((all, stops(&line)), (vec![chunk("agent_message_chunk", "上下文已清空")], "\"end_turn\""));
        } else {
            assert_eq!((all.len(), stops(&line)), (0, "\"cancelled\""), "{how}");
        }
        if how == "关掉" {
            assert_eq!(at(&e.next(), &["result"]), "{}");
        } else if e.to.is_none() {
            assert_eq!(e.left(), Some(0), "{how}");
        }
        go.store(true, Ordering::Relaxed);
    }
}

/// base64，斜杠写成转义：有的编辑器这样写。
fn raw(bytes: &[u8]) -> String {
    let mut out = Vec::new();
    fmt::base64(bytes, &mut out);
    String::from_utf8(out).unwrap().replace('/', "\\/")
}

fn image(data: &str) -> String {
    format!("{{\"type\":\"image\",\"mimeType\":\"image/png\",\"data\":\"{data}\"}}")
}

fn text(said: &str) -> String {
    format!("{{\"type\":\"text\",\"text\":{}}}", quoted(said))
}

/// 附的图存一份、照先后编号，名字写在话里它原来的位置；有一张不行的，整句都不发，会话也不留下它。
#[test]
fn pictures_go_with_the_words_and_a_bad_one_stops_the_whole_line() {
    let fake = serve(|_, _| says("看到了😀"));
    let mut e = Editor::new("acp-picture", &fake, "[tool]\nimage_max_side = 100\n");
    let id = e.open();
    let (one, two) = (png(3, 2, 60), png(100, 100, 5000));
    let say = |e: &mut Editor, blocks: &[String]| e.blocks(&id, blocks);
    let files = |e: &Editor| {
        let all = std::fs::read_dir(e.dir.join("home/data/blobs")).into_iter().flatten().map(|d| d.unwrap().path());
        let all = all.flat_map(|d| if d.is_dir() { std::fs::read_dir(d).unwrap().map(|f| f.unwrap().path()).collect() } else { vec![d] });
        all.map(|f| std::fs::read(f).unwrap().len()).collect::<Vec<_>>()
    };

    for (data, code_, why) in [
        ("不是", "-32602", "图片的内容不是有效的 base64"),
        ("", "-32602", "图片的内容不是有效的 base64"),
        ("aGk=", "-32603", "图片格式不受支持，请使用 PNG、JPEG、GIF 或者 WebP"),
        (&raw(&png(101, 2, 60)), "-32603", "图片超出限制。大小上限 5 MB，最长边上限 100 像素，请裁剪或压缩后重试。"),
        (&raw(&png(3, 2, (5 << 20) + 1)), "-32603", "图片超出限制。大小上限 5 MB，最长边上限 100 像素，请裁剪或压缩后重试。"),
    ] {
        let (all, line) = say(&mut e, &[text("看"), image(&raw(&one)), image(data)]);
        assert_eq!((all.len(), code(&line), at(&line, &["error", "message"])), (0, code_, &*quoted(why)), "{}", &data[..data.len().min(40)]);
        assert_eq!(files(&e), [60], "只留下好的那一张，没有半张的");
    }
    assert_eq!(fake.texts().len(), 0);

    let (_, line) = say(&mut e, &[text("先看😀"), image(&raw(&one)), text("再看"), image(&raw(&two)), text("说说")]);
    assert_eq!(stops(&line), "\"end_turn\"", "{line}");
    let mut all = files(&e);
    all.sort_unstable();
    assert_eq!(all, [60, 5000]);
    let sent = &fake.bodies()[0];
    let said = "先看😀\\n[图片 1]\\n再看\\n[图片 2]\\n说说";
    assert!(sent.contains(said), "名字在原来的位置");
    for bytes in [&one, &two] {
        assert!(sent.contains(&format!("data:image/png;base64,{}", raw(bytes).replace("\\/", "/"))));
    }
    // 只有图的也是一句话，接着编号；像命令的，带着图就不是命令。
    assert_eq!(stops(&say(&mut e, &[image(&raw(&one))]).1), "\"end_turn\"");
    assert_eq!(stops(&say(&mut e, &[text("/clear"), image(&raw(&one))]).1), "\"end_turn\"");
    assert_eq!(fake.texts().len(), 3);
    assert_eq!(files(&e).len(), 2, "一样的只存一份");

    // 重新打开看得到名字。
    let (again, _) = e.call("session/load", &e.of(&id));
    let mine: Vec<_> = again.iter().filter(|u| u.contains("user_message_chunk")).map(|u| at(u, &["content", "text"])).collect();
    assert_eq!(mine, [&*format!("\"{said}\""), "\"[图片 3]\"", "\"/clear\\n[图片 4]\""]);
}

/// 模型看不了图、也没有别的模型替它看的：每一次都说一声，话照样发出去。
#[test]
fn a_model_that_cannot_see_pictures_is_told_of() {
    let fake = serve(|req, _| {
        if crate::testkit::body_of(req).contains("image_url") {
            Reply::whole(b"HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: 41\r\n\r\n{\"error\":{\"message\":\"no\",\"type\":\"image\"}}".to_vec())
        } else {
            says("好")
        }
    });
    let mut e = Editor::new("acp-blind", &fake, "");
    let id = e.open();
    let say = |e: &mut Editor, blocks: &[String]| {
        let (all, line) = e.blocks(&id, blocks);
        assert_eq!(stops(&line), "\"end_turn\"", "{line}");
        all.iter().filter(|u| u.contains("当前模型不支持图片输入，只发送文件名和路径")).count()
    };
    // 没有资料的先当作看得了；被拒了一次，记住了。
    let shown = [text("看"), image(&raw(&png(3, 2, 60)))];
    assert_eq!([say(&mut e, &shown), say(&mut e, &shown), say(&mut e, &[text("没有图的")]), say(&mut e, &shown)], [0, 1, 0, 1]);
}

/// 去掉 `_meta.litemiyu.turn`，交回它和剩下的。
fn turn_of(update: &str) -> (u64, String) {
    let n = at(update, &["_meta", "litemiyu", "turn"]);
    let meta = format!(",\"_meta\":{{\"litemiyu\":{{\"turn\":{n}}}}}");
    assert!(!n.is_empty() && update.matches(&meta).count() == 1, "{update}");
    (n.parse().unwrap(), update.replace(&meta, ""))
}

/// 数组里的每一项。
fn items(list: &str) -> Vec<String> {
    let mut all = Vec::new();
    Raw(list).each(&mut |x| all.push(x.0.to_owned()));
    all
}

impl Editor {
    fn page(&mut self, id: &str, how: &str) -> String {
        let (all, line) = self.call("_litemiyu/session/history", &format!("{{\"sessionId\":{id},{how}}}"));
        assert_eq!(all.len(), 0, "放在回答里，不另发");
        line
    }

    fn latest(&mut self, id: &str, replay: &str) -> (Vec<String>, String) {
        let of = self.of(id);
        self.call("session/load", &format!("{},\"_meta\":{{\"litemiyu\":{{\"replay\":{replay}}}}}}}", &of[..of.len() - 1]))
    }
}

/// 一段一段取来的接起来，和整份重放的一条不多、一条不少；每一段不管从哪边取、多长，都在轮的边界上断开。
#[test]
fn history_comes_in_pages_that_add_up_to_the_whole() {
    let fake = serve(|_, n| {
        if n == 2 { runs(&[("shell", r#"{"command":"echo 好😀","description":"看看"}"#)]) } else { says(&format!("答{n}😀")) }
    });
    let mut e = Editor::new("acp-pages", &fake, "");
    let id = e.open();
    for k in 0..6 {
        let n = e.say(&id, &format!("第{k}句😀 {}", "长".repeat(k * 30)));
        assert_eq!(stops(&e.until(n).1), "\"end_turn\"");
    }
    let (whole, line) = e.call("session/load", &e.of(&id));
    assert!(!line.contains("_meta") && whole.iter().all(|u| !u.contains("_meta")) && whole.len() == 6 + 6 + 2, "{whole:?}");

    // 你说过的每一句，和它在哪一轮。
    let (_, line) = e.call("_litemiyu/session/spoken", &format!("{{\"sessionId\":{id}}}"));
    let said = items(at(&line, &["result", "items"]));
    assert_eq!(said.len(), 6, "{line}");
    let turns: Vec<u64> = said.iter().map(|s| at(s, &["turn"]).parse().unwrap()).collect();
    assert!(turns[0] == 1 && turns.is_sorted_by(|a, b| a < b), "{turns:?}");
    let cursor = |k: usize| at(&said[k], &["cursor"]).trim_matches('"').to_owned();
    assert_eq!((at(&said[1], &["text"]), at(&said[1], &["attachments"])), (&*quoted(&format!("第1句😀 {}", "长".repeat(30))), "0"));
    assert_eq!(at(&said[5], &["text"]), quoted(&format!("第5句😀 {}", "长".repeat(55))), "前六十个字");
    assert!(at(&said[0], &["at"]).parse::<u64>().unwrap() > 1_700_000_000_000);

    let check = |all: &[String], from: usize| {
        let (tags, bare): (Vec<_>, Vec<_>) = all.iter().map(|u| turn_of(u)).unzip();
        let first = whole.iter().position(|u| u.contains(&format!("第{from}句"))).unwrap_or(whole.len());
        assert_eq!(bare, whole[first..first + bare.len()], "从第 {from} 轮起");
        let kinds = bare.iter().zip(&tags).filter(|(u, _)| u.contains("user_message_chunk")).map(|(_, t)| *t).collect::<Vec<_>>();
        assert_eq!(kinds, turns[from..from + kinds.len()]);
        assert!(tags.is_sorted() && tags.iter().all(|t| kinds.contains(t)), "一轮不切开：{tags:?}");
        kinds.len()
    };
    for turns_ in 1..8 {
        let (last, line) = e.latest(&id, &format!("{{\"turns\":{turns_}}}"));
        let got = turns_.min(6);
        assert_eq!(check(&last, 6 - got), got);
        let history = at(&line, &["result", "_meta", "litemiyu", "history"]).to_owned();
        assert_eq!(history, format!("{{\"before\":\"{}\",\"more\":{}}}", cursor(6 - got), got < 6));
        // 一直往前翻到头，再从头往后翻。
        let (mut to, mut before) = (6 - got, cursor(6 - got));
        while to > 0 {
            let line = e.page(&id, &format!("\"before\":\"{before}\",\"turns\":{turns_}"));
            let from = to.saturating_sub(turns_);
            assert_eq!(check(&items(at(&line, &["result", "updates"])), from), to - from);
            assert_eq!(at(&line, &["result", "after"]), quoted(&before));
            assert_eq!([at(&line, &["result", "more"]), at(&line, &["result", "moreAfter"])], [if from > 0 { "true" } else { "false" }, "true"]);
            (to, before) = (from, cursor(from));
            assert_eq!(at(&line, &["result", "before"]), quoted(&before));
        }
        let (mut from, mut next) = (0, before);
        loop {
            let line = e.page(&id, &format!("\"from\":\"{next}\",\"turns\":{turns_}"));
            from += check(&items(at(&line, &["result", "updates"])), from);
            next = at(&line, &["result", "after"]).trim_matches('"').to_owned();
            if at(&line, &["result", "moreAfter"]) == "false" {
                break;
            }
            assert_eq!(next, cursor(from));
        }
        assert_eq!(from, 6);
        // 到头以后再取是空的，等有了新的再接着取。
        let line = e.page(&id, &format!("\"from\":\"{next}\",\"turns\":1"));
        assert_eq!((at(&line, &["result", "updates"]), at(&line, &["result", "after"])), ("[]", &*quoted(&next)));
    }
    // 多小都给一轮；够大的照轮数。
    for (bytes, want) in [(1, 1), (1 << 30, 4)] {
        assert_eq!(check(&e.latest(&id, &format!("{{\"turns\":4,\"maxBytes\":{bytes}}}")).0, 6 - want), want);
    }
    assert_eq!(check(&items(at(&e.page(&id, &format!("\"from\":\"{}\",\"turns\":4,\"maxBytes\":1", cursor(1))), &["result", "updates"])), 1), 1);

    // 分段打开的，现场的更新也带轮号；整份重放的不带。
    for (paged, more) in [(true, r#","_meta":{"litemiyu":{"replay":{"turns":1}}}"#), (false, "")] {
        let of = e.of(&id);
        e.call("session/load", &format!("{}{more}}}", &of[..of.len() - 1]));
        e.side.borrow_mut().clear();
        let n = e.say(&id, "又一句");
        let (all, _) = e.until(n);
        let (_, line) = e.call("_litemiyu/session/spoken", &format!("{{\"sessionId\":{id}}}"));
        let last = items(at(&line, &["result", "items"])).pop().unwrap();
        assert!(!all.is_empty());
        for u in &all {
            if paged { assert_eq!(turn_of(u).0.to_string(), at(&last, &["turn"])) } else { assert!(!u.contains("_meta"), "{u}") }
        }
    }
}

/// 写得不对的说是哪一格；会话变长了、换了一个进程，记号照样能用，清空、压缩过就都不能用了。
#[test]
fn a_cursor_lasts_until_the_session_changes() {
    let fake = serve(|_, n| says(&format!("答{n}")));
    let mut e = Editor::new("acp-cursor", &fake, "");
    let id = e.open();
    let run = |e: &mut Editor, text: &str| {
        let n = e.say(&id, text);
        assert_eq!(stops(&e.until(n).1), "\"end_turn\"");
    };
    let spoken = |e: &mut Editor| items(at(&e.call("_litemiyu/session/spoken", &format!("{{\"sessionId\":{id}}}")).1, &["result", "items"]));
    run(&mut e, "一");
    run(&mut e, "二");
    let old = at(&spoken(&mut e)[1], &["cursor"]).to_owned();
    let bad = |field: &str| format!("{{\"reason\":\"bad_value\",\"field\":\"{field}\"}}");
    let data = |line: &str| {
        assert_eq!(code(line), "-32602", "{line}");
        at(line, &["error", "data"]).to_owned()
    };
    for (how, field) in [
        ("\"turns\":1", "before"),
        (&*format!("\"before\":{old},\"from\":{old},\"turns\":1"), "before"),
        ("\"before\":3,\"turns\":1", "before"),
        (&format!("\"before\":{old}"), "turns"),
        (&format!("\"before\":{old},\"turns\":0"), "turns"),
        (&format!("\"before\":{old},\"turns\":\"3\""), "turns"),
        (&format!("\"before\":{old},\"turns\":1.5"), "turns"),
        (&format!("\"before\":{old},\"turns\":1,\"maxBytes\":0"), "maxBytes"),
    ] {
        assert_eq!(data(&e.page(&id, how)), bad(field), "{how}");
    }
    for (replay, field) in [("3", "replay"), ("{}", "turns"), ("{\"turns\":2,\"maxBytes\":-1}", "maxBytes")] {
        assert_eq!(data(&e.latest(&id, replay).1), bad(field), "{replay}");
    }
    // 写 null 的当作没有写。
    assert_eq!(e.latest(&id, "null").0.len(), 4);
    const STALE: &str = "{\"reason\":\"stale_cursor\"}";
    for cursor in ["", "x", "0", "0.t2", "0.x1", "9.t1", "0.t", "0.t99999999999999999999", "0.e2", "0.😀1"] {
        assert_eq!(data(&e.page(&id, &format!("\"before\":\"{cursor}\",\"turns\":1"))), STALE, "{cursor}");
    }
    let (_, line) = e.call("_litemiyu/session/history", "{\"sessionId\":\"没有\",\"turns\":1}");
    assert_eq!(code(&line), "-32002");

    let good = |e: &mut Editor| items(at(&e.page(&id, &format!("\"from\":{old},\"turns\":1")), &["result", "updates"]));
    let was = good(&mut e);
    assert!(was.len() == 2 && was[0].contains("二"));
    run(&mut e, "三");
    assert_eq!(good(&mut e), was);
    let dir = e.dir.clone();
    drop(e);
    let mut e = Editor::again(&dir);
    e.call("session/resume", &e.of(&id));
    assert_eq!(good(&mut e), was, "换了一个进程");

    run(&mut e, "/clear");
    assert_eq!(data(&e.page(&id, &format!("\"from\":{old},\"turns\":1"))), STALE);
    let now = spoken(&mut e);
    assert_eq!(now.len(), 3, "清空过的以前的话照样列出来：{now:?}");
    let first = at(&now[0], &["cursor"]).to_owned();
    assert!(items(at(&e.page(&id, &format!("\"from\":{first},\"turns\":1")), &["result", "updates"]))[0].contains("一"));

    // 重放和列表里只有人说的，在终端里撤回了的也没有。清空的那一行可能还在排着写，等它进了文件再结束程序。
    let log = dir.join("home/data/sessions").join(id.trim_matches('"')).join("log.jsonl");
    wait("清空进了日志", || std::fs::read_to_string(&log).is_ok_and(|s| s.contains("\"trigger\":\"clear\"") && s.ends_with('\n')));
    drop(e);
    let mut text = std::fs::read_to_string(&log).unwrap();
    let (from, to) = (at(&now[2], &["turn"]).parse::<usize>().unwrap() - 1, text.lines().count());
    text += &format!("{{\"k\":\"withdraw\",\"skip\":[[{from},{to}]]}}\n");
    // 让 AI 接着说的、别的会话发来的，也不是人说的。
    text += "{\"k\":\"user\",\"cut\":true,\"text\":\"接着说\"}\n{\"k\":\"user\",\"from\":\"01\",\"text\":\"那边来的\"}\n";
    std::fs::write(&log, text).unwrap();
    let mut e = Editor::again(&dir);
    let (whole, _) = e.call("session/load", &e.of(&id));
    assert!(whole.len() == 4 && whole.iter().all(|u| !u.contains("三")), "{whole:?}");
    assert_eq!(spoken(&mut e).len(), 2);
    assert_eq!(data(&e.page(&id, &format!("\"from\":{first},\"turns\":1"))), STALE);
}

/// `/compact` 当场算出来不用压的，会话已经空了，那一句还没有答：紧跟着来的打开请求不能把它顶掉。
#[test]
fn a_command_about_to_be_answered_is_not_forgotten() {
    let fake = serve(|_, _| costs("好", 4000));
    let mut e = Editor::new("acp-window", &fake, "[compaction]\ntail_tokens = 1\n");
    let id = e.open();
    let n = e.say(&id, "你好");
    e.until(n);
    for how in ["session/resume", "session/load"] {
        let of = e.of(&id);
        e.n += 2;
        let n = e.n;
        // 一次写进去，程序一次读到两行。
        e.send(format!("{{\"id\":{},\"method\":\"session/prompt\",\"params\":{{\"sessionId\":{id},\"prompt\":[{}]}}}}\n{{\"id\":{n},\"method\":\"{how}\",\"params\":{of}}}\n", n - 1, text("/compact")).as_bytes());
        // 两句都有回答，先后不定。
        let mut left = 2;
        while left > 0 {
            let line = e.next();
            match at(&line, &["id"]).parse::<u64>() {
                Ok(id) if id == n => assert!(["-32600", ""].contains(&code(&line)), "{how}: {line}"),
                Ok(_) => assert_eq!(stops(&line), "\"end_turn\"", "{how}: {line}"),
                Err(_) => continue,
            }
            left -= 1;
        }
    }
}

/// 日志读不了的会话打开以后报错，接着删掉它，要真的删掉；修好了再打开、关掉，也要真的放开。
#[test]
fn a_session_that_could_not_be_read_can_be_deleted() {
    let fake = serve(|_, _| says("好"));
    let mut e = Editor::new("acp-unread-gone", &fake, "");
    let id = e.open();
    // 长一点：短的日志打开时一口气就读完了，走的不是这一条路。
    let n = e.say(&id, &"一句😀".repeat(20_000));
    e.until(n);
    assert_eq!(at(&e.call("session/close", &e.of(&id)).1, &["result"]), "{}");
    let log = e.dir.join("home/data/sessions").join(id.trim_matches('"')).join("log.jsonl");
    let good = std::fs::read(&log).unwrap();
    std::fs::write(&log, [&*good, b"{\"k\":\"revert\",\"to\":0}\n"].concat()).unwrap();
    assert_eq!(code(&e.call("session/load", &e.of(&id)).1), "-32603");
    assert_eq!(at(&e.call("session/delete", &e.of(&id)).1, &["result"]), "{}");
    assert!(!log.exists(), "说删掉了，文件还在");
}

/// 换模型在日志里也记一行，会话没有因此改变：游标照样能用。
#[test]
fn a_cursor_outlives_a_change_of_model() {
    let fake = serve(|_, n| costs(&format!("答{n}"), 1000));
    let mut e = Editor::new("acp-cursor-model", &fake, "[providers.p.models.n]\nwindow = 8000\n[providers.p.models.m]\nwindow = 9000\nprice.input = 1\nprice.output = 0\n");
    let id = e.open();
    let run = |e: &mut Editor, text: &str| {
        let n = e.say(&id, text);
        assert_eq!(stops(&e.until(n).1), "\"end_turn\"");
        e.aside("usage_update")
    };
    // 花费接着上一轮加，换了进程、重新打开的也是。
    assert!(run(&mut e, "一").contains("\"amount\":0.001,"));
    assert!(run(&mut e, "二").contains("\"amount\":0.002,"));
    let (_, line) = e.latest(&id, "{\"turns\":1}");
    let before = at(&line, &["result", "_meta", "litemiyu", "history", "before"]).to_owned();
    assert_eq!(code(&e.call("session/set_config_option", &format!("{{\"sessionId\":{id},\"configId\":\"model\",\"value\":\"p/n\"}}")).1), "");
    assert!(run(&mut e, "三").contains("\"amount\":0.002,"));
    let line = e.page(&id, &format!("\"before\":{before},\"turns\":1"));
    assert!(at(&line, &["result", "updates"]).contains("一"), "{line}");
    let dir = e.dir.clone();
    drop(e);
    let mut e = Editor::again(&dir);
    e.call("session/resume", &e.of(&id));
    e.call("session/set_config_option", &format!("{{\"sessionId\":{id},\"configId\":\"model\",\"value\":\"p/m\"}}"));
    assert!(run(&mut e, "四").contains("\"amount\":0.003,"));
}

/// 参数还没有写完就停下的调用，编辑器没有见过，一个字都不报。正在压缩时关掉会话，两句都有回答。
#[test]
fn what_was_cut_short_leaves_nothing_behind() {
    let go = Arc::new(AtomicBool::new(false));
    let held = go.clone();
    let fake = serve_held(move || wait("放行", || held.load(Ordering::Relaxed)), |req, n| {
        if String::from_utf8_lossy(req).contains("<summary>") {
            half(r#"{"content":"<summary>摘😀"}"#)
        } else if n == 0 {
            half(r#"{"content":"看看😀","tool_calls":[{"index":0,"id":"c0","function":{"name":"view","arguments":"{\"pa"}}]}"#)
        } else if n == 1 {
            runs(&[("shell", r#"{"command":"echo 好","description":"看看"}"#)])
        } else {
            says(&"长😀".repeat(9000))
        }
    });
    let mut e = Editor::new("acp-cut", &fake, "[compaction]\ntail_tokens = 1\n");
    let id = e.open();
    let n = e.say(&id, "一");
    assert_eq!(at(&e.next(), &["params", "update"]), chunk("agent_message_chunk", "看看😀"));
    e.send(format!("{{\"method\":\"session/cancel\",\"params\":{{\"sessionId\":{id}}}}}\n").as_bytes());
    let (all, line) = e.until(n);
    assert_eq!((all, stops(&line)), (vec![], "\"cancelled\""));
    go.store(true, Ordering::Relaxed);
    let n = e.say(&id, "二");
    let (all, _) = e.until(n);
    assert!(all[0].contains("echo 好") && at(&all[1], &["status"]) == "\"completed\"" && all[2].contains("长😀"), "{}", &all[..2].concat());
    // 不知道窗口多大，用量不报。
    assert!(!e.side.borrow().iter().any(|u| u.contains("usage_update")));
    let n = e.say(&id, "三");
    e.until(n);
    go.store(false, Ordering::Relaxed);
    let n = e.say(&id, "/compact 留着结论");
    let first = e.next();
    assert_eq!(at(&first, &["params", "update", "status"]), "\"in_progress\"", "{first}");
    let shut = e.ask("session/close", &e.of(&id));
    assert_eq!(stops(&e.until(n).1), "\"cancelled\"");
    assert_eq!(at(&e.until(shut).1, &["result"]), "{}");
}
