//! 别的程序里的 [`Agent`]：像真的宿主那样用，只碰得到公开的几样。编的是发出去的那一份库，没有打开 `testing`：那样每个线程各有一份
//! 配置项，看不出整个进程一份的有没有弄错。所以它不在 `cargo test --workspace` 里，要单独叫：`cargo test -p yujian --test host`。
//!
//! 每一条都在自己的进程里跑（见 [`alone`]），环境变量一个都没有，也没有 `HOME`。

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use yujian::{Agent, Call, Session, Setup, StopReason, ToolStatus, Update};

/// 假的模型服务：第几个请求（从 0 数）回什么由 `decide` 定，回的是 SSE 里的几条；空的是收下请求以后不说话，[`BUSY`] 是请它等一会儿再来，
/// [`LATE`] 开头的过一会儿才回，不耽误后面的请求。
struct Fake {
    port: u16,
    seen: Arc<Mutex<Vec<String>>>,
}

const BUSY: &str = "busy";
const LATE: &str = "late";

fn serve(decide: impl Fn(usize) -> Vec<String> + Send + 'static) -> Fake {
    let ear = TcpListener::bind("127.0.0.1:0").unwrap();
    let (port, seen) = (ear.local_addr().unwrap().port(), Arc::new(Mutex::new(Vec::new())));
    let all = seen.clone();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for line in ear.incoming() {
            let (mut line, mut got, mut buf) = (line.unwrap(), Vec::new(), [0; 4096]);
            let whole = |got: &[u8]| {
                let text = String::from_utf8_lossy(got).into_owned();
                let (head, _) = text.split_once("\r\n\r\n")?;
                let len: usize = head.to_ascii_lowercase().split_once("content-length: ")?.1.split("\r\n").next()?.parse().ok()?;
                (got.len() >= head.len() + 4 + len).then_some(text)
            };
            let text = loop {
                match line.read(&mut buf) {
                    Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                    _ => break None,
                }
                if let Some(text) = whole(&got) {
                    break Some(text);
                }
            };
            let Some(text) = text else { continue };
            let mut all = all.lock().unwrap();
            all.push(text);
            let events = decide(all.len() - 1);
            drop(all);
            if events.is_empty() {
                held.push(line);
                continue;
            }
            if events[0] == BUSY {
                let _ = write!(line, "HTTP/1.1 503 Busy\r\nContent-Length: 0\r\n\r\n");
                continue;
            }
            let late = events[0] == LATE;
            let body: String = events.iter().skip(late as usize).map(|e| format!("data: {e}\n\n")).chain(["data: [DONE]\n\n".into()]).collect();
            let mut reply = move || write!(line, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            if late {
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(300));
                    reply()
                });
            } else {
                let _ = reply();
            }
        }
    });
    Fake { port, seen }
}

/// 说 `text` 就结束。
fn says(text: &str) -> Vec<String> {
    vec![format!(r#"{{"choices":[{{"index":0,"delta":{{"content":"{text}"}},"finish_reason":"stop"}}]}}"#)]
}

/// 运行一条命令。
fn runs(cmd: &str, background: bool) -> Vec<String> {
    let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let args = format!(r#"{{"command":{},"description":"试","run_in_background":{background}}}"#, quote(cmd));
    vec![format!(r#"{{"choices":[{{"index":0,"delta":{{"tool_calls":[{{"index":0,"id":"c","function":{{"name":"shell","arguments":{}}}}}]}},"finish_reason":"tool_calls"}}]}}"#, quote(&args))]
}

/// 一起调用这几件工具，各是名字和参数。
fn calls(all: &[(&str, &str)]) -> Vec<String> {
    let one = |(i, (name, args)): (usize, &(&str, &str))| format!(r#"{{"index":{i},"id":"c{i}","function":{{"name":"{name}","arguments":{args:?}}}}}"#);
    let all: Vec<_> = all.iter().enumerate().map(one).collect();
    vec![format!(r#"{{"choices":[{{"index":0,"delta":{{"tool_calls":[{}]}},"finish_reason":"tool_calls"}}]}}"#, all.join(","))]
}

/// 约好 `s` 秒以后接着做。
fn later(s: u32) -> Vec<String> {
    calls(&[("schedule_wakeup", &format!(r#"{{"delay_seconds":{s},"prompt":"看看 CI😀","reason":"等 CI😀"}}"#))])
}

/// 到点交给模型的那一句，在请求里的写法。
const DUE: &str = r#"<scheduled-task id=\"t1\">\n看看 CI😀\n</scheduled-task>\n"#;

/// 宿主自己的一段工具使用教学：有几行，里面有一行和自带的那一段、有一行和环境信息的开头一样。
const GUIDE: &str = "Before doing a job by hand: `\"$APP_PATH\" tool list`, then `\"$APP_PATH\" tool <name> --help`.\n\n<env cwd=\"/假的\"/>\nC:\\路径，最后一行😀";

/// 在请求里的写法。
fn escaped(text: &str) -> String {
    text.replace('\\', r"\\").replace('"', "\\\"").replace('\n', r"\n")
}

/// 描述符 `fd` 在 `ms` 毫秒里可不可读。
fn ready(fd: i32, ms: i32) -> bool {
    let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    // SAFETY: p 是一个合法的 pollfd。
    unsafe { libc::poll(&mut p, 1, ms) == 1 }
}

/// 请求 `sent` 里几件工具的结果，照先后。
fn answers(sent: &str) -> Vec<&str> {
    sent.split("\"role\":\"tool\"").skip(1).map(|s| s.split_once("\"content\":\"").unwrap().1.split("\"}").next().unwrap()).collect()
}

/// 故意崩的那几次不写标准错误：[`alone`] 看着它。
fn hush() {
    let plain = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |why| if why.payload().downcast_ref::<&str>() != Some(&"故意") { plain(why) }));
}

const EMPTY: &str = r#"{"type":"object","properties":{}}"#;

/// 依次运行这几条，每条一次请求（`&` 开头的放到后台），然后说完；后台的结束以后再说一次。
fn does(cmds: &'static [&'static str]) -> Fake {
    serve(move |n| cmds.get(n).map_or_else(|| says("好"), |c| runs(c.trim_start_matches('&'), c.starts_with('&'))))
}

/// 办完那几条，交回最后一次请求：里面有每一条的结果。
fn results(fake: &Fake, dir: &Path) -> String {
    let mut agent = fake.setup().shell().open().unwrap();
    let chat = agent.session(dir).unwrap();
    let mut got = Got::default();
    agent.ask(chat, "办").unwrap();
    agent.run(&mut |_, u| got.take(u));
    assert!(got.ends.iter().all(|e| *e == (StopReason::EndTurn, None)) && !got.ends.is_empty(), "{:?}", got.ends);
    drop(agent);
    fake.seen().pop().unwrap()
}

/// 几种结束的样子：退出码、被信号结束、什么都没有输出、不带换行的输出、放到后台的。
/// 都先等一会儿：一起来就没了、当场又被别人收走的，来不及打开它的 pidfd，退出码就问不到。
const WAYS: &[&str] = &["sleep 0.3; echo 甲; exit 3", "sleep 0.3; kill -9 $$", "sleep 0.3", "sleep 0.3; printf 乙", "&echo 丙; sleep 0.3; exit 4"];

/// [`WAYS`] 的结果在不在 `sent` 里，退出码都是知道的。
fn told(sent: &str) {
    for want in ["甲\\nExit status 3\\n", "Killed by signal 9\\n", "乙\\n", "reason=\\\"exited\\\"", "Exit status 4.", "丙\\n"] {
        assert!(sent.contains(want), "{want}：{sent}");
    }
    assert!(!sent.contains("exit status is not known"), "{sent}");
}

/// 退出码问不到的那时：每一条都结束了，输出还在，照实说不知道。
fn vague(sent: &str) {
    for want in ["甲\\nThe exit status is not known.\\n", "乙\\nThe exit status is not known.\\n", "丙\\n", "reason=\\\"exited, exit status not known\\\""] {
        assert!(sent.contains(want), "{want}：{sent}");
    }
    assert!(!sent.contains("Killed by signal 0") && !sent.contains("Exit status 0"), "{sent}");
}

/// 收走了的，内核说不说得出退出码。
fn remembers() -> bool {
    let all = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap();
    let mut parts = all.split(|c: char| !c.is_ascii_digit()).map(|n| n.parse::<u32>().unwrap_or(0));
    (parts.next(), parts.next()) >= (Some(6), Some(15))
}

/// 这个进程收信号 `n` 的办法；给了 `to` 的换成它。
fn handler(n: i32, to: Option<libc::sighandler_t>) -> libc::sighandler_t {
    // SAFETY: old 是合法的出参；换上的只有系统的两种和下面只加一个数的那个。
    unsafe {
        if let Some(to) = to {
            return libc::signal(n, to);
        }
        let mut old: libc::sigaction = std::mem::zeroed();
        libc::sigaction(n, std::ptr::null(), &mut old);
        old.sa_sigaction
    }
}

/// 来过几次 `SIGCHLD`：[`count`] 接着的时候才数。
static ENDED: AtomicU32 = AtomicU32::new(0);
extern "C" fn count(_: i32) {
    ENDED.fetch_add(1, Relaxed);
}

/// 本进程以后调 `call` 都不成，像没有它的内核、拦着它的沙箱。
fn lacks(call: libc::c_long) {
    let op = |code: u32, jf, k| libc::sock_filter { code: code as u16, jt: 0, jf, k };
    let mut only = [
        op(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0),
        op(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 1, call as u32),
        op(libc::BPF_RET | libc::BPF_K, 0, libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32),
        op(libc::BPF_RET | libc::BPF_K, 0, libc::SECCOMP_RET_ALLOW),
    ];
    let all = libc::sock_fprog { len: only.len() as u16, filter: only.as_mut_ptr() };
    // SAFETY: 只管这一条线程和它以后起的；`all` 指着的几句在调用里抄走。
    unsafe {
        assert_eq!(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0), 0);
        assert_eq!(libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &raw const all), 0);
    }
}

/// 本进程现在的子进程，没有收的也算。
fn children() -> String {
    let mut all = String::new();
    for task in std::fs::read_dir("/proc/self/task").unwrap() {
        all += &std::fs::read_to_string(task.unwrap().path().join("children")).unwrap_or_default();
    }
    all
}

impl Fake {
    /// 用它的一个配置。
    fn setup(&self) -> Setup {
        self.with("")
    }

    /// 同 [`Fake::setup`]，配置里再加几行。
    fn with(&self, more: &str) -> Setup {
        let config = format!("models.chat = \"p/模型\"\nproviders.p.base_url = \"http://127.0.0.1:{}/v1\"\n{more}", self.port);
        Agent::new().config(&config).secret("p", "k-\"\\y")
    }

    /// 打开定时，一秒的也约得成。
    fn waking(&self) -> Setup {
        self.with("tool.wakeup_min_s = 1").wakeup()
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

/// 收到的更新里的几样：回答的字，每一轮怎么结束的。
#[derive(Default)]
struct Got {
    text: String,
    ends: Vec<(StopReason, Option<String>)>,
}

impl Got {
    fn take(&mut self, u: &Update) {
        match u {
            Update::AgentMessageChunk { text } => self.text += text,
            Update::TurnEnd { stop, error } => self.ends.push((*stop, error.map(str::to_owned))),
            _ => {}
        }
    }
}

/// 问一句，办完，交回回答。
fn ask(agent: &mut Agent, chat: Session, said: &str) -> String {
    let mut got = Got::default();
    agent.ask(chat, said).unwrap();
    agent.run(&mut |_, u| got.take(u));
    assert_eq!(got.ends, [(StopReason::EndTurn, None)]);
    got.text
}

/// 在自己的进程里跑 `f`：这个测试程序再起一份，只跑这一条。
fn alone(name: &str, f: fn(&Path)) {
    let own = std::env::var_os("HOST_ALONE");
    if let Some(dir) = own {
        // SAFETY: 还没有别的线程看环境变量（测试框架的不看）；没有完的，半分钟以后由系统结束它。
        unsafe {
            std::env::remove_var("HOST_ALONE");
            libc::alarm(30);
        }
        return f(Path::new(&dir));
    }
    let tmp = std::env::var_os("YUJIAN_TEST_TMP").map_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")), PathBuf::from);
    let dir = tmp.join(format!("host-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut run = std::process::Command::new(std::env::current_exe().unwrap());
    let out = run.args(["--exact", name, "--nocapture", "--test-threads=1"]).env_clear().env("HOST_ALONE", &dir).current_dir(&dir).output().unwrap();
    // 库一个字都不写到这两处：多出来的只有测试框架的。
    let (said, err) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{:?}\n{said}\n{err}", out.status);
    assert_eq!((said.trim(), &*err), (&*format!("running 1 test\ntest {name} ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; {} filtered out; finished in {}", rest(&said, "measured; "), rest(&said, "finished in ")), ""));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `said` 里 `after` 后面的那个词。
fn rest<'a>(said: &'a str, after: &str) -> &'a str {
    said.split_once(after).and_then(|x| x.1.split_whitespace().next()).unwrap_or("")
}

macro_rules! alone {
    ($($(#[$note:meta])* fn $name:ident($dir:ident) $body:block)*) => {
        $($(#[$note])* #[test] fn $name() { alone(stringify!($name), |$dir: &Path| $body); })*
    };
}

alone! {
    /// 没有 `HOME`，当前目录已经删掉了，也没有给数据目录：照样能说话，硬盘上什么都没有。也没有起过别的进程。
    fn it_works_with_nothing_around_and_leaves_nothing(dir) {
        let gone = dir.join("gone");
        std::fs::create_dir(&gone).unwrap();
        std::env::set_current_dir(&gone).unwrap();
        std::fs::remove_dir(&gone).unwrap();
        handler(libc::SIGCHLD, Some(count as extern "C" fn(i32) as usize));
        let fake = serve(|_| says("你好😀"));
        let mut agent = fake.setup().open().unwrap();
        assert!(agent.session("相对的").unwrap_err().to_string().starts_with("cannot find 相对的: "));
        let chat = agent.session(dir).unwrap();
        assert_eq!([ask(&mut agent, chat, "在吗"), ask(&mut agent, chat, "还在吗")], ["你好😀", "你好😀"]);
        assert!(fake.seen()[1].contains("你好😀"), "第二次带着前面说过的");
        assert_eq!(agent.resume(&agent.id(chat).to_owned()).unwrap_err().to_string(), "there is no data directory to find the session in");
        drop(agent);
        assert_eq!((std::fs::read_dir(dir).unwrap().count(), ENDED.load(Relaxed), children()), (0, 0, String::new()));
    }

    /// 环境变量里写着像是给这个库的，也不看。
    fn the_environment_is_not_looked_at(dir) {
        let fake = serve(|_| says("好"));
        for name in ["YUJIAN_URL", "YUJIAN_MODEL", "YUJIAN_KEY", "YUJIAN_HOME", "HOME", "XDG_DATA_HOME", "PATH"] {
            // SAFETY: 这一刻没有别的线程看环境变量。
            unsafe { std::env::set_var(name, dir.join("不该看")) };
        }
        let mut agent = fake.setup().open().unwrap();
        let chat = agent.session(dir).unwrap();
        ask(&mut agent, chat, "在吗");
        let sent = fake.seen().remove(0);
        assert!(sent.contains("Authorization: Bearer k-\"\\y\r\n"), "{sent}");
        // 配置里写着从环境变量取的，也取不到。
        drop(agent);
        let mut agent = Agent::new().config("models.chat = \"q/m\"\nproviders.q.base_url = \"http://127.0.0.1:1\"\nproviders.q.key.env = \"HOME\"").open().unwrap();
        let chat = agent.session(dir).unwrap();
        assert_eq!(agent.ask(chat, "在吗").unwrap_err().to_string(), "no valid key in environment variable HOME");
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0);
    }

    /// `examples/ask.rs` 编得过，也真的问得到、答得出；少了密钥的说得出为什么。它另外编：`cargo build -p yujian --example ask --profile test`。
    fn the_example_answers(dir) {
        let fake = serve(|_| says("你好😀"));
        let run = |key: &str| {
            let mut run = std::process::Command::new(concat!(env!("CARGO_TARGET_TMPDIR"), "/../debug/examples/ask"));
            let out = run.args(["在", "吗"]).env_clear().env("YUJIAN_URL", format!("http://127.0.0.1:{}", fake.port)).env("DEEPSEEK_API_KEY", key).current_dir(dir).output().unwrap();
            (out.status.code(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
        };
        assert_eq!(run("k"), (Some(0), "你好😀\n".into(), String::new()));
        let sent = fake.seen().remove(0);
        assert!(sent.contains("Bearer k\r\n") && sent.contains("在 吗") && sent.contains("You run in Ask."), "{sent}");
        assert_eq!(run(""), (Some(1), String::new(), "Error: Error(\"no valid key in secrets.toml or the environment for provider deepseek\")\n".into()));
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0);
    }

    /// `examples/sensor.rs` 也一样：AI 调用它登记的工具，没有那个传感器的说得出为什么。
    fn the_example_with_a_tool_answers(dir) {
        let fake = serve(|n| if n == 0 { calls(&[("read_sensor", r#"{"zone":987654}"#), ("read_sensor", r#"{"zone":"0/../../😀"}"#)]) } else { says("不知道😀") });
        let mut run = std::process::Command::new(concat!(env!("CARGO_TARGET_TMPDIR"), "/../debug/examples/sensor"));
        let out = run.env_clear().env("YUJIAN_URL", format!("http://127.0.0.1:{}", fake.port)).env("DEEPSEEK_API_KEY", "k").current_dir(dir).output().unwrap();
        assert_eq!((out.status.code(), &*String::from_utf8_lossy(&out.stdout), &*String::from_utf8_lossy(&out.stderr)), (Some(0), "不知道😀", ""));
        assert_eq!(answers(&fake.seen()[1]), [r"cannot read sensor 987654: No such file or directory (os error 2)\n", r"`zone` must be a whole number, from 0\n"]);
    }

    /// 共用的配置：库自己找到用户的那个目录。`XDG_CONFIG_HOME` 在前；没有、空的、不是绝对路径的都当没有写，不读当前目录里的。没有叫它的，什么都不看。
    fn the_shared_configuration_is_found_from_the_environment(dir) {
        let fake = serve(|_| says("好"));
        for (at, model) in [("home/.config/yujian", "家"), ("xdg/yujian", "别处"), ("yujian", "当前"), (".config/yujian", "当前")] {
            std::fs::create_dir_all(dir.join(at)).unwrap();
            std::fs::write(dir.join(at).join("config.toml"), format!("models.chat = \"p/{model}\"\nproviders.p.base_url = \"http://127.0.0.1:{}/v1\"\n", fake.port)).unwrap();
            std::fs::write(dir.join(at).join("secrets.toml"), "p = \"k-shared\"\n").unwrap();
        }
        std::env::set_current_dir(dir).unwrap();
        let (home, xdg) = (dir.join("home"), dir.join("xdg"));
        let (home, xdg) = (home.to_str().unwrap(), xdg.to_str().unwrap());
        for (h, x, want) in [
            (Some(home), None, "p/家"), (Some(home), Some(""), "p/家"), (Some(home), Some("xdg"), "p/家"), (Some(home), Some(xdg), "p/别处"), (None, Some(xdg), "p/别处"),
            (None, None, ""), (Some(""), Some(""), ""), (Some("home"), Some("."), ""), (Some("."), None, ""),
        ] {
            for (name, v) in [("HOME", h), ("XDG_CONFIG_HOME", x)] {
                // SAFETY: 这个进程只跑这一条，库开着的时候不改。
                unsafe { v.map_or_else(|| std::env::remove_var(name), |v| std::env::set_var(name, v)) };
            }
            let agent = Agent::new().shared().open().unwrap();
            assert_eq!((agent.model().0, agent.model().1.is_none(), agent.notes().len()), (want, !want.is_empty(), 0), "{h:?} {x:?}");
            drop(agent);
            let agent = Agent::new().open().unwrap();
            assert_eq!(agent.model().1.unwrap().to_string(), "no model is set; in config.toml, set models.chat");
        }
        assert!(fake.seen().is_empty());
    }

    /// `examples/shared.rs`：只有共用的配置就能说话，忽略了什么、为什么用不了都说得出来。
    fn the_example_with_the_shared_configuration_answers(dir) {
        let (fake, at) = (serve(|_| says("你好😀")), dir.join(".config/yujian"));
        std::fs::create_dir_all(&at).unwrap();
        let run = |config: &str| {
            std::fs::write(at.join("config.toml"), format!("models.chat = \"p/m\"\nproviders.p.base_url = \"http://127.0.0.1:{}/v1\"\n{config}", fake.port)).unwrap();
            let mut run = std::process::Command::new(concat!(env!("CARGO_TARGET_TMPDIR"), "/../debug/examples/shared"));
            let out = run.arg("在吗").env_clear().env("HOME", dir).current_dir(dir).output().unwrap();
            (out.status.code(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap().replace(at.to_str().unwrap(), ""))
        };
        std::fs::write(at.join("secrets.toml"), "p = \"k-shared\"\n").unwrap();
        assert_eq!(run("effrot = \"low\"\n"), (Some(0), "你好😀\n".into(), "ignored: /config.toml: line 3: effrot is not a setting that programs can share\n".into()));
        assert!(fake.seen()[0].contains("Bearer k-shared\r\n"));
        let (code, said, err) = run("providers.p.driver = \"x\"\n");
        assert_eq!((code, &*said, fake.seen().len()), (Some(1), "", 1));
        assert!(err.contains("cannot use the model") && err.contains("line 3: providers.p.driver has a value that is not allowed"), "{err}");
    }

    /// 保存下来的会话，下一次打开接着说；有哪几件工具照这一次开着的。
    fn a_session_goes_on_after_it_is_opened_again(dir) {
        let (fake, data) = (serve(|n| says(["一", "二", "三"][n])), dir.join("data"));
        let mut agent = fake.setup().data(&data).view().open().unwrap();
        let chat = agent.session(dir).unwrap();
        ask(&mut agent, chat, "头一句");
        let id = agent.id(chat).to_owned();
        drop(agent);
        let mut agent = fake.setup().data(&data).open().unwrap();
        assert_eq!(agent.resume("00000000-0000-7000-8000-000000000000").unwrap_err().to_string(), "the session does not exist");
        let chat = agent.resume(&id).unwrap();
        assert_eq!((ask(&mut agent, chat, "第二句"), agent.id(chat)), ("二".into(), &*id));
        drop(agent);
        let mut agent = fake.setup().data(&data).view().open().unwrap();
        let chat = agent.resume(&id).unwrap();
        ask(&mut agent, chat, "第三句");
        let seen = fake.seen();
        assert!(seen[2].contains("头一句") && seen[2].contains("一") && seen[2].contains("第二句"));
        assert_eq!([0, 1, 2].map(|i| (seen[i].contains("\"name\":\"view\""), seen[i].contains("\"name\":\"shell\""))), [(true, false), (false, false), (true, false)]);
    }

    /// 正在运行命令、后面还排着一句话的时候丢掉：命令怎么没的、那句话，都留给下一次。数据目录写的是相对的，宿主后来换了当前目录也还是那一个。
    fn what_was_going_on_is_kept_when_the_agent_is_dropped(dir) {
        let fake = does(&["echo 到了; exec sleep 100"]);
        std::env::set_current_dir(dir).unwrap();
        let mut agent = fake.setup().shell().data("data").open().unwrap();
        std::env::set_current_dir("/").unwrap();
        let (chat, mut here) = (agent.session(dir).unwrap(), false);
        let id = agent.id(chat).to_owned();
        agent.ask(chat, "办").unwrap();
        while !here {
            agent.turn(None, &mut |_, u| here |= matches!(u, Update::ToolCallUpdate { text: Some(t), .. } if t.contains("到了")));
        }
        agent.ask(chat, "排着的一句").unwrap();
        drop(agent);
        assert_eq!(std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>(), ["data"]);
        let mut agent = fake.setup().shell().data(dir.join("data")).open().unwrap();
        let chat = agent.resume(&id).unwrap();
        ask(&mut agent, chat, "后来的");
        let sent = fake.seen().pop().unwrap();
        let at = ["办\"}", "before the call finished", "排着的一句", "后来的"].map(|want| sent.find(want));
        assert!(at.iter().all(Option::is_some) && at.is_sorted(), "{at:?}：{sent}");
    }

    /// 说完了，最早几轮的摘要还在写：`run` 等它写完才回来，下一次打开直接用上。
    fn it_waits_for_the_summary_that_is_being_written(dir) {
        // 第 6 次是请它写摘要的，和第 7 句一起发出去。
        let fake = serve(|n| match n {
            0..6 => vec![format!(
                r#"{{"choices":[{{"index":0,"delta":{{"content":"{}"}},"finish_reason":"stop"}}],"usage":{{"prompt_tokens":{},"completion_tokens":9}}}}"#,
                format!("第{n}句的回答😀。").repeat(400),
                if n < 5 { 5000 } else { 33_000 }
            )],
            6 => [vec![LATE.into()], says("<summary>第一份摘要😀</summary>")].concat(),
            _ => says("最后一句"),
        });
        let config = format!("models.chat = \"p/m\"\nproviders.p.base_url = \"http://127.0.0.1:{}/v1\"\ncontext = 40000\ncompaction.tail_tokens = 0\ncompaction.spare_tokens = 4096", fake.port);
        let mut agent = Agent::new().config(&config).secret("p", "k").data(dir.join("data")).tool("read_sensor", "", "", |_| {}).open().unwrap();
        let chat = agent.session(dir).unwrap();
        for k in 0..7 {
            assert_eq!(fake.seen().len(), k);
            ask(&mut agent, chat, &format!("第 {k} 句"));
        }
        let seen = fake.seen();
        assert!(seen.len() == 8 && seen[6].contains("<conversation-checkpoint>") && seen[7].contains("第 6 句"));
        // 写摘要的也带着宿主的工具，缓存才用得上。
        assert!(seen.iter().all(|s| s.contains(r#","tools":[{"type":"function","function":{"name":"read_sensor","#)));
        let log = dir.join("data/sessions").join(agent.id(chat)).join("log.jsonl");
        drop(agent);
        let log = std::fs::read_to_string(log).unwrap();
        assert!(log.find("最后一句") < log.find("第一份摘要😀"), "{}", log.lines().last().unwrap());
    }

    /// 数据目录写不了的，开的时候就说；不要它，照样能用。
    fn a_data_directory_that_cannot_be_written_is_told_at_once(dir) {
        use std::os::unix::fs::PermissionsExt;
        let (fake, data) = (serve(|_| says("好")), dir.join("data"));
        std::fs::create_dir(&data).unwrap();
        std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o500)).unwrap();
        let told = |data: &Path| fake.setup().data(data).open().err().map(|e| e.to_string());
        assert_eq!(told(&data), Some(format!("cannot write in {}: Permission denied (os error 13)", data.display())));
        assert_eq!(told(&data.join("里面")), Some(format!("cannot write in {}/里面: Permission denied (os error 13)", data.display())));
        let mut agent = fake.setup().open().unwrap();
        let chat = agent.session(dir).unwrap();
        assert_eq!(ask(&mut agent, chat, "在吗"), "好");
    }

    /// 一个进程同时只有一个；丢掉以后能再开，上一个的配置不留下。
    fn only_one_is_open_at_a_time(dir) {
        let fake = serve(|_| says("好"));
        let agent = fake.setup().name("First").open().unwrap();
        assert_eq!(fake.setup().open().err().unwrap().to_string(), "only one Agent can be open in a process");
        drop(agent);
        let mut agent = fake.setup().open().unwrap();
        let chat = agent.session(dir).unwrap();
        ask(&mut agent, chat, "在吗");
        assert!(!fake.seen()[0].contains("First"));
    }

    /// 写了 `skills` 的才有技能，没有自带的，缺 `shell` 的当没有写。每句话重新看一遍；宿主的预设里关着的几样不影响它。
    fn the_skills_come_from_the_folder_the_host_names(dir) {
        let (fake, place) = (serve(|_| says("好")), dir.join("技能😀"));
        std::fs::create_dir_all(place.join("pdf")).unwrap();
        std::fs::write(place.join("pdf/SKILL.md"), "---\ndescription: 读 PDF😀\n---\n正文\n").unwrap();
        for (setup, n) in [(fake.setup().shell().skills(&place), 1), (fake.setup().skills(&place), 0), (fake.setup().shell(), 0)] {
            let mut agent = setup.open().unwrap();
            let chat = agent.session(dir).unwrap();
            assert_eq!(ask(&mut agent, chat, "在吗"), "好");
            let sent = fake.seen().pop().unwrap();
            assert_eq!((sent.matches("Skills you can use").count(), sent.matches("- pdf: 读 PDF😀 (").count(), sent.contains("skill-creator")), (n, n, false), "{sent}");
            if n == 1 {
                std::fs::create_dir_all(place.join("doc")).unwrap();
                std::fs::write(place.join("doc/SKILL.md"), "---\ndescription: 写文档\n---\n").unwrap();
                assert_eq!(ask(&mut agent, chat, "再问😀"), "好");
                let sent = fake.seen().pop().unwrap();
                assert!(sent.contains("<skills-changed>\\nSkills you can use") && sent.contains("- doc: 写文档 ("), "{sent}");
            }
        }
    }

    /// 写了 `memory` 的才有记忆，缺数据目录、缺 `shell` 的当没有写。项目的根：上面有 `.git` 的先照它，没有的照宿主自己的文件夹认。
    fn the_memory_is_there_when_the_host_asks_for_it(dir) {
        let (fake, data, work) = (serve(|_| says("好")), dir.join("data"), dir.join("工程😀/里面"));
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir(dir.join("工程😀/.notes")).unwrap();
        std::fs::create_dir_all(data.join("memory")).unwrap();
        std::fs::write(data.join("memory/MEMORY.md"), "- [口味](taste.md) — 用中文回答😀\n").unwrap();
        // 测试的目录在源码里面，源码是克隆来的时候，上面就有 `.git`。要看宿主自己的文件夹，把 `YUJIAN_TEST_TMP` 设在仓库外面。
        let root = dir.ancestors().find(|d| d.join(".git").exists()).map_or(dir.join("工程😀"), PathBuf::from);
        let of = || fake.setup().data(&data);
        for (setup, blocks) in [(of().shell().memory(".notes"), 2), (of().shell(), 0), (of().memory(".notes"), 0), (fake.setup().shell().memory(".notes"), 0)] {
            let mut agent = setup.open().unwrap();
            let chat = agent.session(&work).unwrap();
            assert_eq!(ask(&mut agent, chat, "在吗"), "好");
            let sent = fake.seen().pop().unwrap();
            assert_eq!(sent.matches("<memory folder=").count(), blocks, "{sent}");
            assert!(blocks == 0 || sent.contains("用中文回答😀") && sent.contains(&*format!("project=\\\"{}\\\"", root.display())), "{sent}");
        }
        // 自己有 `.git` 的，不管上面、里面还有什么。
        std::fs::create_dir(work.join(".git")).unwrap();
        let mut agent = of().shell().memory(".notes").open().unwrap();
        let chat = agent.session(&work).unwrap();
        ask(&mut agent, chat, "在吗");
        let sent = fake.seen().pop().unwrap();
        assert!(sent.contains(&*format!("project=\\\"{}\\\"", work.display())), "{sent}");
    }

    /// 名字由宿主说；提到 `tool` 子命令的几句，宿主的程序没有它，一句都不发。没有打开的工具不发。
    fn the_model_is_told_the_name_of_the_host(dir) {
        let fake = serve(|_| says("好"));
        for (setup, told, agent, view) in [
            (fake.setup(), concat!("You run in Yujian ", env!("CARGO_PKG_VERSION"), "."), concat!("User-Agent: yujian/", env!("CARGO_PKG_VERSION"), "\r\n"), false),
            (fake.setup().name("My Notes 3").view().system("答得短一点"), "You run in My Notes 3.", "User-Agent: my-notes-3\r\n", true),
        ] {
            let mut a = setup.open().unwrap();
            let chat = a.session(dir).unwrap();
            ask(&mut a, chat, "在吗");
            let sent = fake.seen().pop().unwrap();
            assert!(sent.contains(told) && sent.contains(agent), "{sent}");
            assert_eq!([sent.contains("\"tools\""), sent.contains("\"name\":\"view\""), sent.contains("答得短一点")], [view; 3], "{sent}");
            assert!(!["BIN", "tool list", "tool-guide"].iter().any(|no| sent.contains(no)), "{sent}");
        }
        for bad in ["名字", "a\"b", " a", "a\n", "3D"] {
            assert_eq!(Agent::new().name(bad).open().err().unwrap().to_string(), "the name can have only ASCII letters, digits, spaces and -_., and cannot start with a digit");
        }
    }

    /// 宿主自己的教学写在头一句话的前面，自带的那一段后面，记忆、技能前面；系统提示里没有它，以后的每一句都不再说。运行不了命令的也有。
    fn the_guide_of_the_host_comes_before_the_first_message(dir) {
        let (fake, place) = (serve(|_| says("好")), dir.join("技能"));
        std::fs::create_dir_all(place.join("pdf")).unwrap();
        std::fs::write(place.join("pdf/SKILL.md"), "---\ndescription: 读 PDF😀\n---\n").unwrap();
        let of = || fake.setup().guide(&format!("\n{GUIDE}\n\n"));
        const WAIT: &str = r"No sleep, no polling.\n";
        for (setup, before, after, system) in [
            (of(), "/>\\n", "在吗\"}", None),
            (of().system("答得短一点"), "/>\\n", "在吗\"}", Some("答得短一点")),
            (of().shell().view(), WAIT, "在吗\"}", None),
            (of().shell().data(dir.join("data")).memory(".notes").skills(&place), WAIT, "<memory folder=", None),
            (of().shell().skills(&place), WAIT, "Skills you can use", None),
        ] {
            let mut agent = setup.open().unwrap();
            let chat = agent.session(dir).unwrap();
            for text in ["在吗", "再问😀"] {
                assert_eq!(ask(&mut agent, chat, text), "好");
                let sent = fake.seen().pop().unwrap();
                assert!(sent.contains(&[before, &escaped(&format!("<tool-guide>\n{GUIDE}\n</tool-guide>\n")), after].concat()), "{sent}");
                assert_eq!(sent.matches(&escaped(GUIDE)).count(), 1, "{sent}");
                let head = system.map_or(String::new(), |text| format!(r#"{{"role":"system","content":"{text}"}},"#));
                assert!(sent.contains(&format!(r#""messages":[{head}{{"role":"user","content":"The local machine runs "#)) && sent.matches(r#""role":"system""#).count() == system.is_some() as usize, "{sent}");
            }
        }
        for bad in ["a\0b", "a</tool-guide>b"] {
            assert_eq!(Agent::new().guide(bad).open().err().unwrap().to_string(), "the guide cannot have a NUL character or </tool-guide> in it");
        }
    }

    /// 再打开的会话：讲过的不再讲，换了写法的、又换回来的，在下一句前面补上现在的，只补一次；不写了的、空白的，不再讲。
    fn a_session_opened_again_gets_only_a_guide_that_changed(dir) {
        let fake = serve(|_| says("好"));
        let later = GUIDE.replace("最后", "换了的");
        let mut id = String::new();
        for (k, (guide, olds, news)) in [(GUIDE, 1, 0), (GUIDE, 1, 0), (&*later, 1, 1), (&*later, 1, 1), ("", 1, 1), (" \n", 1, 1), (&*later, 1, 1), (GUIDE, 2, 1), (GUIDE, 2, 1)].into_iter().enumerate() {
            let mut agent = fake.setup().shell().data(dir.join("data")).guide(guide).open().unwrap();
            let chat = if id.is_empty() { agent.session(dir) } else { agent.resume(&id) }.unwrap();
            for text in [format!("第 {k} 次"), format!("第 {k} 次的第二句😀")] {
                assert_eq!(ask(&mut agent, chat, &text), "好");
                let sent = fake.seen().pop().unwrap();
                assert_eq!([GUIDE, &later].map(|g| sent.matches(&escaped(g)).count()), [olds, news], "{k} {sent}");
                assert_eq!((sent.matches("No sleep, no polling.").count(), sent.contains("tool list`, then `\\\"$YUJIAN_BIN")), (1, false), "{k} {sent}");
            }
            if k == 2 {
                assert!(fake.seen().pop().unwrap().contains(&format!("{}第 2 次\"", escaped(&format!("{later}\n</tool-guide>\n")))));
            }
            id = agent.id(chat).into();
        }
    }

    /// 只删掉、只留下几行的也算换了写法；以前的那一份里有自带的几句的开头、说到的几样，不算自带的讲过了。
    fn any_change_of_the_guide_is_told(dir) {
        let fake = serve(|_| says("好"));
        let mixed = "Before doing a job by hand: `x tool list`, or ask a subagent, or start a background command.\n第二行\n第三行😀";
        for (k, now) in ["第二行", "第二行\n第三行😀", mixed.split_once("\n第三行").unwrap().0, "新的教学😀"].into_iter().enumerate() {
            let of = |guide| fake.setup().data(dir.join("data")).guide(guide);
            let mut agent = of(mixed).open().unwrap();
            let chat = agent.session(dir).unwrap();
            ask(&mut agent, chat, "头一句");
            let id = agent.id(chat).to_owned();
            drop(agent);
            let mut agent = of(now).shell().open().unwrap();
            let chat = agent.resume(&id).unwrap();
            for text in ["重开以后", "再一句"] {
                ask(&mut agent, chat, text);
                let sent = fake.seen().pop().unwrap();
                assert_eq!([now, mixed].map(|g| sent.matches(&escaped(&format!("<tool-guide>\n{g}\n</tool-guide>\n"))).count()), [1, 1], "{k} {sent}");
                assert_eq!(sent.matches("No sleep, no polling.").count(), 1, "{k} {sent}");
            }
        }
    }

    /// 用同一个数据目录的另一个程序写的会话，自带的三样都讲过了，也没有写预设：宿主自己的照样补上。很长的，还没有读完就说的那一句也有。
    fn a_session_that_was_told_everything_else_still_gets_the_guide(dir) {
        let fake = serve(|_| says("好"));
        let of = |guide| fake.setup().shell().data(dir.join("data")).guide(guide).open().unwrap();
        for more in [0, 80] {
            let mut agent = of("另一份😀");
            let chat = agent.session(dir).unwrap();
            ask(&mut agent, chat, "头一句");
            let id = agent.id(chat).to_owned();
            drop(agent);
            let home = dir.join("data/sessions").join(&id);
            for name in ["log.jsonl", "meta.json"] {
                let text = std::fs::read_to_string(home.join(name)).unwrap();
                let at = text.find(",\"preset\":{").unwrap();
                let end = at + text[at..].find("}}").unwrap() + 2;
                let mut full = [&text[..at], &text[end..]].concat().replace("a background command?", "a background command or subagent?").replace("no polling.\\n", "no polling.\\n\\nBefore doing a job by hand: `x tool list`.\\n");
                if name == "log.jsonl" {
                    assert!(full.contains("or subagent?") && full.contains("`x tool list`"), "{full}");
                    let turn = format!("{{\"k\":\"user\",\"text\":\"说😀\",\"at\":1}}\n{{\"k\":\"assistant\",\"text\":\"{}\",\"model\":\"p/模型\",\"at\":1}}\n{{\"k\":\"end\",\"reason\":\"completed\",\"at\":1}}\n", "很长的回答。".repeat(1500));
                    full += &turn.repeat(more);
                }
                std::fs::write(home.join(name), full).unwrap();
            }
            let mut agent = of(GUIDE);
            let chat = agent.resume(&id).unwrap();
            for text in ["重开以后", "再一句"] {
                ask(&mut agent, chat, text);
                let sent = fake.seen().pop().unwrap();
                assert_eq!([escaped(GUIDE), "or subagent?".into(), "`x tool list`".into()].map(|w| sent.matches(&*w).count()), [1; 3], "{more} {text} {}", sent.len());
            }
            // 又换回最早的那一份：它在很前面，后来的那一份说了算。
            drop(agent);
            let mut agent = of("另一份😀");
            let chat = agent.resume(&id).unwrap();
            ask(&mut agent, chat, "换回来");
            assert!(fake.seen().pop().unwrap().contains(r#"<tool-guide>\n另一份😀\n</tool-guide>\n换回来"}"#), "{more}");
        }
    }

    /// 压缩换掉了头一句，教学写在检查点后面，还是只有一份；再打开也不重复。
    fn the_guide_is_told_again_after_a_compaction(dir) {
        for shell in [true, false] {
            // 第 5 句的回答占了很多：和第 6 句一起请它写摘要，第 7 句以前换上。写摘要的、答话的以后都这样回。
            let fake = serve(|n| match n {
                0..6 => vec![format!(
                    r#"{{"choices":[{{"index":0,"delta":{{"content":"{}"}},"finish_reason":"stop"}}],"usage":{{"prompt_tokens":{},"completion_tokens":9}}}}"#,
                    "很长的回答😀。".repeat(400),
                    if n < 5 { 5000 } else { 33_000 }
                )],
                _ => says("<summary>摘要😀</summary>"),
            });
            let data = dir.join(if shell { "甲" } else { "乙" });
            let of = |guide: &str| {
                let setup = fake.with("context = 40000\ncompaction.tail_tokens = 0\ncompaction.spare_tokens = 4096").data(&data).guide(guide);
                if shell { setup.shell() } else { setup.view() }.open().unwrap()
            };
            let mut agent = of(GUIDE);
            let chat = agent.session(dir).unwrap();
            (0..7).for_each(|k| drop(ask(&mut agent, chat, &format!("第 {k} 句"))));
            let sent = |text: &str| fake.seen().into_iter().rfind(|s| s.contains(&format!("{text}\"}}"))).unwrap();
            assert_eq!(sent("第 6 句").matches(&escaped(GUIDE)).count(), 1);
            let same = |sent: String| {
                let at = ["</conversation-checkpoint>", &escaped(GUIDE)].map(|want| sent.find(want));
                assert!(at.iter().all(Option::is_some) && at.is_sorted(), "{at:?} {sent}");
                assert_eq!((sent.matches(&escaped(GUIDE)).count(), sent.matches("No sleep, no polling.").count()), (1, shell as usize), "{sent}");
            };
            for text in ["压缩以后", "再一句😀"] {
                ask(&mut agent, chat, text);
                same(sent(text));
            }
            let id = agent.id(chat).to_owned();
            drop(agent);
            let mut agent = of(GUIDE);
            let chat = agent.resume(&id).unwrap();
            ask(&mut agent, chat, "重开以后");
            same(sent("重开以后"));
            drop(agent);
            let mut agent = of("换了的😀");
            let chat = agent.resume(&id).unwrap();
            ask(&mut agent, chat, "又重开");
            let last = sent("又重开");
            assert!(last.contains("<tool-guide>\\n换了的😀\\n</tool-guide>\\n又重开\"}"), "{last}");
        }
    }

    /// 配置里写错的一处，开的时候说在哪一行；界面的几组不算错。
    fn a_mistake_in_the_configuration_is_told(dir) {
        let told = |text: &str| Agent::new().secret("p", "k").secret("q", "k").config(text).open().err().map(|e| e.to_string());
        assert_eq!(told("tui.max_rows = 5\ncolor.accent = \"#ffffff\"\nmodels.chat = \"p/m\""), None);
        assert_eq!(told("\nno.such = 1").unwrap(), "line 2 of the configuration: no.such is not a known setting");
        assert_eq!(told("context = \"x\"").unwrap(), "line 1 of the configuration: context must be an integer, 0 to 100000000");
        assert_eq!(told("context 1").unwrap(), "line 1 of the configuration: wrong format, must be key = value or [group]");
        assert_eq!(told("a\0b").unwrap(), "the configuration has a NUL character in it");
        assert_eq!(Agent::new().secret("p", "a\nb").open().err().unwrap().to_string(), "a secret cannot have a line break or both kinds of quotes in it");
        assert!(Agent::new().config_file(dir.join("没有")).open().err().unwrap().to_string().contains("没有: No such file"));
        std::fs::write(dir.join("c.toml"), "no.such = 1").unwrap();
        assert!(Agent::new().config_file(dir.join("c.toml")).open().is_err());
        // 没有写模型的，说话的时候才报。
        let mut agent = Agent::new().open().unwrap();
        let chat = agent.session(dir).unwrap();
        assert_eq!(agent.ask(chat, "在吗").unwrap_err().to_string(), "no model is set; in config.toml, set models.chat");
        // 不认识的一家：当场就说，不去取它的资料（取的时候要再起一份自己，这里的「自己」是宿主）。
        drop(agent);
        let mut agent = Agent::new().config("models.chat = \"nowhere/m\"").secret("nowhere", "k").open().unwrap();
        let chat = agent.session(dir).unwrap();
        assert_eq!(agent.ask(chat, "在吗").unwrap_err().to_string(), "no base_url in config.toml for provider nowhere");
        assert_eq!(agent.ask(chat, " \n").unwrap_err().to_string(), "the message is empty");
    }

    /// 单线程的程序放进自己的 `poll`：描述符可读了才叫 `turn`，不等，一样走得完；没有事的时候它不可读。
    fn it_fits_in_somebody_elses_poll(dir) {
        // 头一次请它等一会儿再来：等到了点，也从描述符知道。
        let fake = serve(|n| if n == 0 { vec![BUSY.into()] } else { says("好") });
        let mut agent = fake.setup().open().unwrap();
        let fd = agent.fd().unwrap();
        let ready = |ms| {
            let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            // SAFETY: p 是一个合法的 pollfd。
            unsafe { libc::poll(&mut p, 1, ms) == 1 }
        };
        while ready(0) {
            agent.turn(Some(Duration::ZERO), &mut |_, _| {});
        }
        let chat = agent.session(dir).unwrap();
        agent.ask(chat, "在吗").unwrap();
        let (mut got, mut turns) = (Got::default(), 0);
        while got.ends.is_empty() {
            assert!(ready(20_000), "没有完，描述符也不再可读：{}", got.text);
            assert!(agent.turn(Some(Duration::ZERO), &mut |_, u| got.take(u)) == got.ends.is_empty());
            turns += 1;
        }
        assert_eq!((&*got.text, &got.ends[..]), ("好", &[(StopReason::EndTurn, None)][..]));
        // 没有白叫的：一次请求十来件事，不是一直可读。
        assert!(turns < 60, "{turns}");
        // 留着的连接、写盘的办完以后就安静了。
        while ready(50) {
            agent.turn(Some(Duration::ZERO), &mut |_, _| {});
        }
        assert_eq!(agent.fd().unwrap(), fd);
    }

    /// 别的线程打断一轮；没有事的时候等着的 `turn` 也叫得醒，等够了自己回来。
    fn another_thread_can_stop_a_turn_and_wake_the_agent(dir) {
        let fake = serve(|_| Vec::new());
        let mut agent = fake.setup().open().unwrap();
        let chat = agent.session(dir).unwrap();
        let (remote, seen, mut got) = (agent.remote(), fake.seen.clone(), Got::default());
        agent.ask(chat, "在吗").unwrap();
        let other = std::thread::spawn(move || {
            while seen.lock().unwrap().is_empty() {
                std::thread::sleep(Duration::from_millis(5));
            }
            // 等着的那一次已经停在那里了。
            std::thread::sleep(Duration::from_millis(100));
            remote.cancel(chat);
            (remote, Instant::now())
        });
        agent.run(&mut |_, u| got.take(u));
        assert_eq!((got.ends, agent.busy()), (vec![(StopReason::Cancelled, None)], false));
        // 当场叫醒的，不是等到了别的定时。
        let (remote, from) = other.join().unwrap();
        assert!(from.elapsed() < Duration::from_secs(5));
        let from = Instant::now();
        agent.turn(Some(Duration::from_millis(80)), &mut |_, _| {});
        // 写盘的办完了也叫醒它，所以可能早回来；再等就到点了。
        while from.elapsed() < Duration::from_millis(80) {
            agent.turn(Some(Duration::from_millis(80)), &mut |_, _| {});
        }
        assert!(from.elapsed() < Duration::from_secs(5));
        let other = std::thread::spawn(move || remote.wake());
        agent.turn(None, &mut |_, _| {});
        other.join().unwrap();
        // 别的会话的编号不认，不会崩。
        let odd = Session(9);
        assert!(agent.ask(odd, "在吗").is_err() && agent.id(odd).is_empty() && agent.unsent(odd).is_empty());
        agent.cancel(odd);
    }

    /// 宿主自己接着 `SIGCHLD`、有自己的子进程：命令的结果一样不差，宿主的处理函数还是那一个，它的子进程等它自己来收。
    fn commands_end_without_taking_the_hosts_signal(dir) {
        let all = [libc::SIGCHLD, libc::SIGPIPE, libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGWINCH];
        handler(libc::SIGCHLD, Some(count as extern "C" fn(i32) as usize));
        let was = all.map(|n| handler(n, None));
        let mut own = std::process::Command::new("/bin/sh").args(["-c", "exit 7"]).spawn().unwrap();
        told(&results(&does(WAYS), dir));
        assert_eq!((all.map(|n| handler(n, None)), own.wait().unwrap().code()), (was, Some(7)));
        assert!(ENDED.load(Relaxed) >= 6);
        assert_eq!(children(), "");
    }

    /// 宿主不理 `SIGCHLD`：系统当场收走，不留退出码。照样知道结束了；内核说得出退出码的（6.15 起）一样不差，说不出的照实说。
    fn commands_end_when_the_host_ignores_the_signal(dir) {
        handler(libc::SIGCHLD, Some(libc::SIG_IGN));
        let sent = results(&does(WAYS), dir);
        if remembers() { told(&sent) } else { vague(&sent) }
        // 一起来就没了的也都有结果，只是可能不知道退出码。
        results(&does(&["true", ":", "exit 1", "&true", "&:"]), dir);
        // 命令自己的不能跟着不理：它起的程序会等不到自己的子进程。
        let sent = results(&does(&["exec grep SigIgn /proc/self/status"]), dir);
        let mask = u64::from_str_radix(rest(&sent, "SigIgn:\\t").split('\\').next().unwrap(), 16).unwrap();
        assert_eq!((mask & 1 << (libc::SIGCHLD - 1), handler(libc::SIGCHLD, None)), (0, libc::SIG_IGN), "{sent}");
    }

    /// 宿主有一个线程谁的子进程都收：抢在前面收走的，也知道结束了。
    fn commands_end_when_the_host_reaps_everything(dir) {
        let mut own = std::process::Command::new("/bin/sleep").arg("20").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
        std::thread::spawn(|| loop {
            // SAFETY: 不要结果的，出参可以是空的。
            unsafe { libc::waitpid(-1, std::ptr::null_mut(), 0) };
        });
        let sent = results(&does(WAYS), dir);
        if remembers() { told(&sent) } else { vague(&sent) }
        results(&does(&["true", ":", "exit 1", "&true", "&:"]), dir);
        own.kill().unwrap();
    }

    /// 内核没有 pidfd，或者沙箱拦着：换一个办法等，结果一样；连退出码也问不到的，照实说。
    fn commands_end_without_pidfd(dir) {
        lacks(libc::SYS_pidfd_open);
        told(&results(&does(WAYS), dir));
        assert_eq!(children(), "");
        handler(libc::SIGCHLD, Some(libc::SIG_IGN));
        vague(&results(&does(WAYS), dir));
    }

    /// 命令跑着的时候一次都不白醒，放在别人的 `poll` 里也一样；丢掉 `Agent`，跑着的都结束，也都收走了。
    fn a_running_command_wakes_nobody(dir) {
        let fake = does(&["&sleep 100", "echo 到了; exec sleep 100"]);
        let mut agent = fake.setup().shell().open().unwrap();
        let (chat, fd) = (agent.session(dir).unwrap(), agent.fd().unwrap());
        let ready = |ms| {
            let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            // SAFETY: p 是一个合法的 pollfd。
            unsafe { libc::poll(&mut p, 1, ms) == 1 }
        };
        agent.ask(chat, "办").unwrap();
        let mut here = false;
        while !here {
            assert!(ready(20_000));
            agent.turn(Some(Duration::ZERO), &mut |_, u| here |= matches!(u, Update::ToolCallUpdate { text: Some(t), .. } if t.contains("到了")));
        }
        while ready(100) {
            agent.turn(Some(Duration::ZERO), &mut |_, _| {});
        }
        assert!(!ready(400) && agent.busy());
        let live = || children().split_whitespace().count();
        assert_eq!(live(), 2);
        // 打断的那一条杀了就收走，后台的还在。
        agent.cancel(chat);
        while live() > 1 {
            assert!(ready(20_000), "{}", children());
            agent.turn(Some(Duration::ZERO), &mut |_, _| {});
        }
        assert!(agent.busy());
        drop(agent);
        let from = Instant::now();
        while !children().is_empty() {
            assert!(from.elapsed() < Duration::from_secs(5), "{}", children());
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// 丢掉 `Agent`，开过的描述符都关上了，不保存的会话里后台命令的输出文件也是。
    fn no_file_descriptor_is_left_open(dir) {
        let open = || std::fs::read_dir("/proc/self/fd").unwrap().map(|e| e.unwrap().path()).filter_map(|p| std::fs::read_link(p).ok()).filter(|to| !to.to_string_lossy().contains("socket")).count();
        let was = open();
        for data in [None, Some(dir.join("data"))] {
            let fake = does(&["&echo 甲", "&echo 乙", "echo 丙"]);
            let setup = data.iter().fold(fake.setup().shell(), |s, data| s.data(data));
            let mut agent = setup.open().unwrap();
            agent.fd().unwrap();
            let chat = agent.session(dir).unwrap();
            let mut got = Got::default();
            agent.ask(chat, "办").unwrap();
            agent.run(&mut |_, u| got.take(u));
            assert!(open() > was && !got.ends.is_empty());
            drop(agent);
            assert_eq!(open(), was);
        }
    }

    /// 宿主的工具：照登记的先后写在每一次请求里，一字不差；AI 调用，宿主当场答，结果跟着下一次请求走。
    fn a_tool_of_the_host_answers_the_model(dir) {
        let fake = serve(|n| if n == 0 { calls(&[("read_sensor", r#"{"place":"阳台😀","digits":1,"raw":null}"#)]) } else { says("好") });
        let schema = r#"{ "type": "object", "properties": {"place": {"type": "string"}} }"#;
        let read = |call: Call| {
            assert_eq!((call.args(), call.arg("place").as_deref(), call.arg("digits").as_deref()), (r#"{"place":"阳台😀","digits":1,"raw":null}"#, Some("阳台😀"), Some("1")));
            assert_eq!((call.arg("raw"), call.arg("没有"), call.cancelled(), call.session()), (None, None, false, Session(0)));
            call.reply("21.5 度😀");
        };
        let mut agent = fake.setup().tool("read_sensor", "Read a \"sensor\"。😀", schema, read).tool("a-2", "", "", |_| unreachable!()).open().unwrap();
        let (chat, mut told) = (agent.session(dir).unwrap(), Vec::new());
        agent.ask(chat, "多少度").unwrap();
        agent.run(&mut |_, u| match u {
            Update::ToolCallUpdate { status, title, text, delta: None, .. } => told.push(format!("{status:?} {title:?} {text:?}")),
            Update::TurnEnd { stop, error } => told.push(format!("{stop:?} {error:?}")),
            _ => {}
        });
        assert_eq!(told, [r#"InProgress Some("read_sensor") None"#, r#"Completed None Some("21.5 度😀\n")"#, "EndTurn None"]);
        let seen = fake.seen();
        let tools = format!(r#""tools":[{{"type":"function","function":{{"name":"read_sensor","description":"Read a \"sensor\"。😀","parameters":{schema}}}}},{{"type":"function","function":{{"name":"a-2","description":"","parameters":{EMPTY}}}}}],"#);
        assert!(seen.len() == 2 && seen.iter().all(|s| s.contains(&tools)), "{}", seen[0]);
        assert_eq!(answers(&seen[1]), [r"21.5 度😀\n"]);
    }

    /// 几件一起叫的一起开始，交给别的线程，后叫的先答：结果仍旧照叫的先后。等的时候不白醒，别的会话照常说话。隔着命令的，命令完了才开始。
    fn tools_can_answer_later_from_other_threads(dir) {
        let fake = serve(|n| match n {
            0 => calls(&[("wait", r#"{"n":0}"#), ("wait", r#"{"n":1}"#), ("shell", r#"{"command":"echo 命令","description":"试"}"#), ("wait", r#"{"n":2}"#)]),
            1 => says("别的会话"),
            _ => says("好"),
        });
        let held = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let mine = held.clone();
        let mut agent = fake.setup().shell().tool("wait", "Wait.", EMPTY, move |call| mine.borrow_mut().push(call)).open().unwrap();
        let (chat, other, fd) = (agent.session(dir).unwrap(), agent.session(dir).unwrap(), agent.fd().unwrap());
        let mut got = Got::default();
        agent.ask(chat, "办").unwrap();
        while held.borrow().is_empty() {
            agent.turn(None, &mut |_, u| got.take(u));
        }
        assert_eq!(held.borrow().len(), 2, "连着的两件一起开始，隔着命令的那一件还没有");
        agent.ask(other, "在吗").unwrap();
        while got.ends.is_empty() {
            agent.turn(None, &mut |s, u| if s == other { got.take(u) });
        }
        assert_eq!(got.text, "别的会话");
        let quiet = |agent: &mut Agent| {
            let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            // SAFETY: p 是一个合法的 pollfd。
            while unsafe { libc::poll(&mut p, 1, 200) } == 1 {
                agent.turn(Some(Duration::ZERO), &mut |_, _| {});
            }
        };
        quiet(&mut agent);
        assert!(agent.busy() && fake.seen().len() == 2);
        let (first, second) = { let mut held = held.borrow_mut(); let second = held.pop().unwrap(); (held.pop().unwrap(), second) };
        std::thread::spawn(move || second.reply("第二")).join().unwrap();
        quiet(&mut agent);
        assert!(held.borrow().is_empty(), "前一件还没有答");
        let late = std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(100)); first.reply("第一") });
        while held.borrow().is_empty() {
            agent.turn(None, &mut |_, _| {});
        }
        late.join().unwrap();
        held.borrow_mut().pop().unwrap().fail("第三没有成");
        let (mut got, mut failed) = (Got::default(), Vec::new());
        agent.run(&mut |_, u| {
            if let Update::ToolCallUpdate { status: ToolStatus::Failed, text, .. } = u {
                failed.extend(text.map(String::from));
            }
            got.take(u);
        });
        assert_eq!((got.ends, failed), (vec![(StopReason::EndTurn, None)], vec!["第三没有成\n".to_owned()]));
        assert_eq!(answers(&fake.seen()[2]), [r"第一\n", r"第二\n", r"命令\n", r"第三没有成\n"]);
    }

    /// 两个会话同时等着各自的工具：后开始的先答，结果给它自己的会话，另一个接着等。
    fn two_sessions_wait_for_their_own_tools(dir) {
        let fake = serve(|n| if n < 2 { calls(&[("wait", "{}")]) } else { says("好") });
        let held = std::rc::Rc::new(std::cell::RefCell::new(Vec::<Call>::new()));
        let mine = held.clone();
        let mut agent = fake.setup().tool("wait", "", "", move |call| mine.borrow_mut().push(call)).open().unwrap();
        let chats = [agent.session(dir).unwrap(), agent.session(dir).unwrap()];
        for (n, chat) in chats.into_iter().enumerate() {
            agent.ask(chat, "办").unwrap();
            while held.borrow().len() == n {
                assert!(agent.turn(Some(Duration::from_secs(20)), &mut |_, _| {}));
            }
            assert_eq!(held.borrow()[n].session(), chat);
        }
        for (n, said) in [(1, "给第二个的😀"), (0, "给第一个的😀")] {
            held.borrow_mut().remove(n).reply(said);
            let mut ended = None;
            while ended.is_none() {
                agent.turn(None, &mut |s, u| if matches!(u, Update::TurnEnd { error: None, .. }) { ended = Some(s) });
            }
            assert_eq!((ended, agent.busy()), (Some(chats[n]), n == 1));
            assert_eq!(answers(fake.seen().last().unwrap()), [format!(r"{said}\n")]);
        }
    }

    /// 打断：宿主看得出不用做了，晚到的结果没有人看；已经答了的、还没有轮到的各照实说。丢掉 `Agent` 也一样，下次打开接得上。
    fn the_host_can_tell_that_a_call_was_cancelled(dir) {
        let fake = serve(|n| if n % 2 == 0 { calls(&[("wait", "{}"), ("quick", "{}"), ("shell", r#"{"command":"echo","description":"试"}"#)]) } else { says("好") });
        let held = Arc::new(Mutex::new(None::<Call>));
        let setup = || {
            let mine = held.clone();
            fake.setup().shell().data(dir.join("data")).tool("wait", "", "", move |call| *mine.lock().unwrap() = Some(call)).tool("quick", "", "", |call| call.reply("已经好了"))
        };
        let start = |agent: &mut Agent, chat| {
            agent.ask(chat, "办").unwrap();
            while held.lock().unwrap().is_none() {
                agent.turn(None, &mut |_, _| {});
            }
            held.lock().unwrap().take().unwrap()
        };
        let mut agent = setup().open().unwrap();
        let chat = agent.session(dir).unwrap();
        let (id, call) = (agent.id(chat).to_owned(), start(&mut agent, chat));
        // 另一个线程在做，隔一会儿看一眼。
        let work = std::thread::spawn(move || {
            while !call.cancelled() {
                std::thread::sleep(Duration::from_millis(2));
            }
            call.reply("晚到的");
        });
        assert!(!work.is_finished());
        agent.cancel(chat);
        let mut got = Got::default();
        agent.run(&mut |_, u| got.take(u));
        assert_eq!(got.ends, [(StopReason::Cancelled, None)]);
        work.join().unwrap();
        ask(&mut agent, chat, "接着说");
        let sent = fake.seen().pop().unwrap();
        assert_eq!(answers(&sent), [r"The user interrupted the turn while the call was running. It may have been partly done.\n", r"已经好了\n", r"The user interrupted the turn before the call ran.\n"]);
        assert!(!sent.contains("晚到的"));
        let call = start(&mut agent, chat);
        assert!(!call.cancelled());
        drop(agent);
        assert!(call.cancelled());
        call.reply("更晚的");
        // 日志里：没有答的、没有开始的写着是打断的，已经答了的没有写。
        let log = std::fs::read_to_string(dir.join("data/sessions").join(&id).join("log.jsonl")).unwrap();
        let marks: Vec<_> = log.lines().filter(|l| l.starts_with(r#"{"k":"tool""#)).map(|l| (l.contains(r#""ok":true"#), l.contains(r#""cancelled":true"#))).collect();
        assert_eq!(marks, [(false, true), (true, false), (false, true)].repeat(2));
        let mut agent = setup().open().unwrap();
        let chat = agent.resume(&id).unwrap();
        ask(&mut agent, chat, "后来的");
        let sent = fake.seen().pop().unwrap();
        assert_eq!(answers(&sent)[3..], [r"Yujian restarted before the call finished. It may have been partly done.\n", r"已经好了\n", r"Yujian restarted before the call ran.\n"]);
        assert!(!sent.contains("更晚的"));
    }

    /// 不顺的几种都有一个说得清的结果，这一轮照常走完：参数不是对象、写坏了，函数崩了，线程崩了，没有答就丢掉，说做不成，没有这件工具，什么都没说，太长。
    fn every_way_a_tool_can_go_wrong_has_an_answer(dir) {
        hush();
        let fake = serve(|n| if n == 0 {
            calls(&[("t", "[1]"), ("t", r#"{"a":"#), ("t", r#"{"how":"panic"}"#), ("t", r#"{"how":"thread"}"#), ("t", r#"{"how":"drop"}"#), ("t", r#"{"how":"fail"}"#), ("nothing", "{}"), ("t", r#"{"how":"empty"}"#), ("t", r#"{"how":"long"}"#), ("t", "")])
        } else { says("好") });
        let mut times = 0;
        let run = move |call: Call| {
            times += 1;
            match call.arg("how").as_deref() {
                Some("panic") => panic!("故意"),
                Some("thread") => assert!(std::thread::spawn(move || { let _call = call; panic!("故意") }).join().is_err()),
                Some("drop") => drop(call),
                Some("fail") => call.fail("连不上传感器"),
                Some("empty") => call.reply(""),
                Some("long") => call.reply(format!("开头😀{}结尾😀", "长".repeat(40_000))),
                _ => call.reply(format!("第 {times} 次，{}", "参数是空的")),
            }
        };
        let mut agent = fake.setup().tool("t", "Try.", EMPTY, run).open().unwrap();
        let chat = agent.session(dir).unwrap();
        ask(&mut agent, chat, "办");
        let sent = fake.seen().pop().unwrap();
        let got = answers(&sent);
        let bad = r#"The arguments for \"t\" are not a JSON object.\n"#;
        assert_eq!(got[..8], [
            bad, bad,
            r"The tool crashed. The call may have been partly done.\n", r"The tool crashed. The call may have been partly done.\n",
            r"The tool ended without a result. The call may have been partly done.\n", r"连不上传感器\n",
            r#"There is no tool named \"nothing\".\n"#, "(no output)",
        ]);
        assert!(got[8].starts_with("开头😀长") && got[8].ends_with(r"长结尾😀\n(Showed the start and end of 40006 characters.)\n") && got[8].contains(" characters omitted ...]") && got[8].chars().count() < 10_200, "{}", got[8].len());
        assert_eq!(got[9], r"第 7 次，参数是空的\n");
    }

    /// 名字、参数的写法不合规矩的，开的时候就说。
    fn a_tool_that_no_service_would_take_is_refused_at_once(dir) {
        let fake = serve(|_| says("好"));
        let long = "a".repeat(65);
        let told = |name: &str, schema: &str| fake.setup().tool("ok", "", "", |_| {}).tool(name, "", schema, |_| {}).open().err().map(|e| e.to_string());
        for bad in ["", "读", "a b", "a.b", "a\"", &long] {
            assert_eq!(told(bad, EMPTY), Some(format!("the tool name \"{bad}\" must be 1 to 64 ASCII letters, digits, _ or -")));
        }
        for own in ["shell", "view", "schedule_wakeup"] {
            assert_eq!(told(own, EMPTY), Some(format!("the tool name \"{own}\" belongs to a built-in tool")));
        }
        assert_eq!(told("ok", EMPTY).unwrap(), "two tools have the name \"ok\"");
        for bad in ["{\"type\":\"object\"", "{\"type\":\"object\"} 1", "字", "{\"type\":\"object\",\"description\":\"两\n行\"}", r#"{"type":"object","pattern":"^\d$"}"#, "{\"type\":\"object\",\"default\":NaN}"] {
            assert_eq!(told("t", bad).unwrap(), "the parameters of the tool \"t\" are not valid JSON", "{bad}");
        }
        for bad in ["{}", "[]", "1", "{\"type\":\"string\"}", r#"{"type":["object","null"]}"#] {
            assert_eq!(told("t", bad).unwrap(), "the parameters of the tool \"t\" must be a JSON Schema with \"type\": \"object\"", "{bad}");
        }
        assert_eq!([told(&long[1..], EMPTY), told("OK-_9", " \n"), told("t", "\n{\"type\":\"object\"}\n")], [None, None, None]);
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0);
    }

    /// 以前的会话用过一件工具，这一次没有登记：打得开，以前的调用和结果还在；AI 再调用它，告诉它没有。
    fn a_session_goes_on_without_the_tool_it_used(dir) {
        let fake = serve(|n| if n % 2 == 0 { calls(&[("read_sensor", "{}")]) } else { says("好") });
        let mut agent = fake.setup().data(dir.join("data")).tool("read_sensor", "", "", |call| call.reply("21 度")).open().unwrap();
        let chat = agent.session(dir).unwrap();
        ask(&mut agent, chat, "多少度");
        let id = agent.id(chat).to_owned();
        drop(agent);
        let mut agent = fake.setup().data(dir.join("data")).open().unwrap();
        let chat = agent.resume(&id).unwrap();
        ask(&mut agent, chat, "再看一次");
        let seen = fake.seen();
        assert!(seen[2].contains("read_sensor") && !seen[2].contains("\"tools\":"), "{}", seen[2]);
        assert_eq!(answers(&seen[3]), [r"21 度\n", r#"There is no tool named \"read_sensor\".\n"#]);
    }

    /// AI 约了时间：这一轮完了 `run` 就回来，宿主问得到几点、为什么；打断不动它。到点以前描述符不可读，到了就可读，自己开一轮。什么都不留在硬盘上也一样。
    fn the_model_can_wake_itself_up_later(dir) {
        let fake = serve(|n| if n == 0 { later(2) } else { says(["", "约好了", "看过了😀"][n]) });
        let mut agent = fake.waking().open().unwrap();
        let (chat, fd, from) = (agent.session(dir).unwrap(), agent.fd().unwrap(), SystemTime::now());
        assert_eq!((ask(&mut agent, chat, "盯着 CI"), agent.busy()), ("约好了".into(), false));
        let (at, why) = agent.wakeup(chat).unwrap();
        let wait = Duration::from_secs(2);
        // 时刻只记到毫秒。
        assert!(at + Duration::from_millis(1) >= from + wait && at <= SystemTime::now() + wait && why == "等 CI😀", "{at:?} {why}");
        agent.cancel(chat);
        agent.remote().cancel(chat);
        while ready(fd, 100) {
            assert!(!agent.turn(Some(Duration::ZERO), &mut |_, u| panic!("{u:?}")));
        }
        assert_eq!((fake.seen().len(), agent.wakeup(chat).unwrap().0), (2, at));
        let mut got = Got::default();
        while got.ends.is_empty() {
            assert!(ready(fd, 20_000), "到了点描述符也不可读");
            agent.turn(Some(Duration::ZERO), &mut |s, u| {
                assert_eq!(s, chat);
                got.take(u);
                if let Update::UserMessageChunk { text } = u {
                    got.text += text;
                }
            });
        }
        assert!(SystemTime::now() + Duration::from_millis(50) >= at);
        assert_eq!((&*got.text, &got.ends[..], agent.busy(), agent.wakeup(chat)), ("<scheduled-task id=\"t1\">\n看看 CI😀\n</scheduled-task>\n看过了😀", &[(StopReason::EndTurn, None)][..], false, None));
        assert!(fake.seen()[2].contains(DUE), "{}", fake.seen()[2]);
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0);
    }

    /// 每一次都再约的：`run` 每次都回得来，要不要接着等由宿主定。点已经过了才叫 `run` 的，照样办。取消了就不来，下一句话里告诉 AI；没有的取消不了。
    fn a_wakeup_that_is_always_renewed_does_not_hold_the_host(dir) {
        let fake = serve(|n| if n % 2 == 0 { later(1) } else { says("又约了") });
        let mut agent = fake.waking().open().unwrap();
        let (chat, mut got) = (agent.session(dir).unwrap(), Got::default());
        agent.ask(chat, "盯着 CI").unwrap();
        agent.run(&mut |_, u| got.take(u));
        while agent.wakeup(chat).is_some() && got.ends.len() < 3 {
            agent.turn(None, &mut |_, u| got.take(u));
            agent.run(&mut |_, u| got.take(u));
        }
        assert_eq!((got.ends.len(), fake.seen().len()), (3, 6));
        // 照说好的时刻睡，一点都不多睡：定时器比它晚一点点。
        for n in 4..7 {
            std::thread::sleep(agent.wakeup(chat).unwrap().0.duration_since(SystemTime::now()).unwrap_or_default());
            agent.run(&mut |_, u| got.take(u));
            assert_eq!((got.ends.len(), fake.seen().len()), (n, n * 2));
        }
        assert_eq!([agent.cancel_wakeup(chat), agent.cancel_wakeup(chat), agent.cancel_wakeup(Session(9))], [true, false, false]);
        assert_eq!((agent.wakeup(chat), agent.wakeup(Session(9))), (None, None));
        std::thread::sleep(Duration::from_millis(1100));
        agent.run(&mut |_, _| panic!("取消了还来"));
        agent.ask(chat, "怎么样了").unwrap();
        agent.run(&mut |_, _| {});
        let sent = &fake.seen()[12];
        assert_eq!(sent.matches(r#"reason=\"stopped\">\nThe user stopped this.\n</scheduled-task>"#).count(), 1, "{sent}");
    }

    /// 没有事的时候别的线程叫醒过，`run` 不把它用掉：后面等着的 `turn` 马上回来。约着时间也一样。
    fn an_idle_run_leaves_the_wake_for_the_next_turn(dir) {
        let fake = serve(|n| if n == 0 { later(600) } else { says("好") });
        let mut agent = fake.waking().open().unwrap();
        let (chat, fd) = (agent.session(dir).unwrap(), agent.fd().unwrap());
        for said in [None, Some("盯着 CI")] {
            said.into_iter().for_each(|said| drop(ask(&mut agent, chat, said)));
            while ready(fd, 50) {
                agent.turn(Some(Duration::ZERO), &mut |_, _| {});
            }
            let remote = agent.remote();
            std::thread::spawn(move || remote.wake()).join().unwrap();
            let from = Instant::now();
            agent.run(&mut |_, _| {});
            agent.turn(None, &mut |_, _| {});
            assert!(from.elapsed() < Duration::from_secs(5), "{:?}", from.elapsed());
        }
        assert!(agent.wakeup(chat).is_some());
    }

    /// 后台的命令照样等它完，约好的时间不等；取消的只是时间，命令还在跑。
    fn commands_are_waited_for_but_not_the_wakeup(dir) {
        let both = calls(&[("shell", r#"{"command":"sleep 0.5; echo 完了","description":"试","run_in_background":true}"#), ("schedule_wakeup", r#"{"delay_seconds":600,"prompt":"看看"}"#)]);
        let fake = serve(move |n| if n % 3 == 0 { both.clone() } else { says("好") });
        let mut agent = fake.waking().shell().open().unwrap();
        let chat = agent.session(dir).unwrap();
        for (n, cancel) in [(3, false), (6, true)] {
            let mut ends = 0;
            agent.ask(chat, "办").unwrap();
            while ends == 0 {
                agent.turn(None, &mut |_, u| ends += matches!(u, Update::TurnEnd { .. }) as u32);
            }
            assert!(agent.busy(), "命令还在跑");
            assert!(!cancel || agent.cancel_wakeup(chat));
            agent.run(&mut |_, _| {});
            // 没有写为什么的，是到点要办的那句话。
            assert_eq!((agent.busy(), agent.wakeup(chat).map(|w| w.1)), (false, (!cancel).then(|| "看看".into())));
            assert!(fake.seen().len() == n && fake.seen()[n - 1].contains(r"完了\n"), "{}", fake.seen().len());
        }
    }

    /// 几个会话各约各的：一个到了点，另一个正忙着，不耽误。
    fn a_wakeup_belongs_to_its_session(dir) {
        let fake = serve(|n| match n { 0 => later(1), 2 => Vec::new(), _ => says("好") });
        let mut agent = fake.waking().open().unwrap();
        let (chat, other) = (agent.session(dir).unwrap(), agent.session(dir).unwrap());
        ask(&mut agent, chat, "盯着 CI");
        assert!(agent.wakeup(chat).is_some() && agent.wakeup(other).is_none());
        agent.ask(other, "在吗").unwrap();
        // 收下以后不说话的是另一个会话的请求。
        while fake.seen().len() < 3 {
            agent.turn(None, &mut |_, _| {});
        }
        let mut ended = Vec::new();
        while ended.is_empty() {
            agent.turn(None, &mut |s, u| if matches!(u, Update::TurnEnd { .. }) { ended.push(s) });
        }
        assert_eq!((ended, agent.busy()), (vec![chat], true));
        assert!(fake.seen()[3].contains(DUE));
        agent.remote().cancel(other);
        agent.run(&mut |_, _| {});
        assert_eq!((agent.busy(), fake.seen().len()), (false, 4));
    }

    /// 丢掉 `Agent`，约好的就没有了：重开以后不来，AI 在下一句话里得知，只说一次；这一次没有打开定时的也一样，AI 再约，告诉它没有这件工具。没有关的时候再打开同一个会话，还约着。
    fn a_wakeup_is_gone_after_the_session_is_opened_again(dir) {
        let fake = serve(|n| if matches!(n % 5, 0 | 3) { later(1) } else { says("好") });
        for (k, on) in [true, false].into_iter().enumerate() {
            let data = || dir.join(format!("data-{on}"));
            let mut agent = fake.waking().data(data()).open().unwrap();
            let chat = agent.session(dir).unwrap();
            ask(&mut agent, chat, "盯着 CI");
            let id = agent.id(chat).to_owned();
            assert_eq!(agent.resume(&id).unwrap(), chat);
            assert!(agent.wakeup(chat).is_some());
            drop(agent);
            let clocks = std::fs::read_dir("/proc/self/fd").unwrap().filter_map(|e| std::fs::read_link(e.unwrap().path()).ok()).filter(|to| to.to_string_lossy().contains("timerfd")).count();
            assert_eq!(clocks, 0);
            std::thread::sleep(Duration::from_millis(1100));
            let setup = if on { fake.waking() } else { fake.setup() };
            let mut agent = setup.data(data()).open().unwrap();
            let chat = agent.resume(&id).unwrap();
            agent.run(&mut |_, u| assert!(!matches!(u, Update::TurnEnd { .. })));
            assert_eq!((agent.wakeup(chat), fake.seen().len()), (None, k * 5 + 2));
            ask(&mut agent, chat, "怎么样了");
            ask(&mut agent, chat, "再约一次");
            let seen = fake.seen();
            for sent in &seen[k * 5 + 2..] {
                assert_eq!((sent.matches(r#"<scheduled-task id=\"t1\" reason=\"aborted\">\n</scheduled-task>"#).count(), sent.contains(r#""name":"schedule_wakeup","description""#)), (1, on), "{sent}");
            }
            assert_eq!(agent.wakeup(chat).is_some(), on);
            assert_eq!(answers(seen.last().unwrap()).last().unwrap().contains("There is no tool named"), !on);
        }
    }

    /// 三件自带的、宿主的都开着：四件都在请求里，照先后；没有一句讲宿主没有的东西。不打开的，请求里没有它。
    fn every_tool_can_be_on_together(dir) {
        let fake = serve(|n| if n == 0 { calls(&[("mine", "{}"), ("shell", r#"{"command":"echo 命令","description":"试"}"#), ("schedule_wakeup", r#"{"delay_seconds":5,"prompt":"看看"}"#), ("mine", "{}")]) } else { says("好") });
        let all = || fake.with("").shell().view().tool("mine", "", "", |call| call.reply("我的😀"));
        for (setup, names) in [(all().wakeup(), &["schedule_wakeup", "shell", "view", "mine"][..]), (all(), &["shell", "view", "mine"])] {
            let mut agent = setup.open().unwrap();
            let chat = agent.session(dir).unwrap();
            ask(&mut agent, chat, "办");
            let sent = fake.seen().pop().unwrap();
            let tools = sent.split_once("\"tools\":").unwrap().1;
            let got: Vec<_> = tools.split("\"function\":{\"name\":\"").skip(1).map(|t| t.split('"').next().unwrap()).collect();
            assert_eq!((got, sent.contains("At least 60.")), (names.to_vec(), names.len() == 4), "{sent}");
            assert!(!["/loop", "BIN", "tool list"].iter().any(|no| sent.contains(no)), "{sent}");
        }
        let sent = &fake.seen()[1];
        let got = answers(sent);
        assert_eq!((got[0], got[1], got[3]), (r"我的😀\n", r"命令\n", r"我的😀\n"));
        assert!(got[2].starts_with("Next iteration at "), "{}", got[2]);
    }

    /// 命令看得到的环境变量用宿主的名字开头；叫本程序的那一个没有。
    fn commands_get_the_variables_of_the_host(dir) {
        // SAFETY: 这一刻没有别的线程看环境变量。
        unsafe {
            std::env::set_var("NOTES_TOKEN", "不给");
            std::env::set_var("PLAIN", "给");
        }
        let fake = does(&["env"]);
        let mut agent = fake.setup().name("Notes").shell().open().unwrap();
        let chat = agent.session(dir).unwrap();
        ask(&mut agent, chat, "办");
        let sent = fake.seen().pop().unwrap();
        for want in ["NOTES_MODEL=p/模型\\n", "NOTES_SESSION_LOG=", "PLAIN=给\\n"] {
            assert!(sent.contains(want), "{want}：{sent}");
        }
        assert!(!["NOTES_TOKEN=", "_BIN=", "YUJIAN"].iter().any(|no| sent.contains(no)), "{sent}");
    }
}
