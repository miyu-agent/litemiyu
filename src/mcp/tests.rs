use super::conf::{Val, read};
use super::*;
use crate::base::{door, fmt, fsx, json::{self, Raw}, rpc, sys};

const SCHEMA: &str = r##"{"type":"object","properties":{"text":{"type":"string","description":"What to say.\nTwice."},"max_count":{"anyOf":[{"type":"integer"},{"type":"null"}]},
"loud":{"type":"boolean"},"tags":{"type":"array","items":{"type":"string"}},"mode":{"type":"string","enum":["a","b😀"]},"who":{"$ref":"#/$defs/Who"},"any":{}},
"required":["text"],"$defs":{"Who":{"type":"object","properties":{"name":{"type":"string"}}}}}"##;

fn text(s: &str) -> Val {
    Val::Text(s.into())
}

#[test]
fn servers_are_read_however_they_are_written() {
    let conf = r#"
[mcp.files]
command = ["npx", "-y", "一 个"]
env = { A = "x", B = { secret = "k" }, "C.d" = { env = "HOME" } }
timeout_ms = 5000
[mcp.docs]
url = "https://example.com/mcp"
transport = "sse"
bearer = { env = "TOKEN" }
headers.X-A = "1"
[mcp.docs.headers]
X-B = { secret = "b" }
[mcp]
one = { command = ["a"], env = { K = { env = "V" } } }
[features]
mcp-docs = false
"#;
    let all = read(conf);
    assert!(all.iter().all(|s| s.bad.is_none()), "{all:?}");
    assert_eq!(all.iter().map(|s| (&*s.name, s.on)).collect::<Vec<_>>(), [("files", true), ("docs", false), ("one", true)]);
    assert_eq!(all[0].command, ["npx", "-y", "一 个"]);
    assert_eq!(all[0].env, [("A".into(), text("x")), ("B".into(), Val::Secret("k".into())), ("C.d".into(), Val::Env("HOME".into()))]);
    assert_eq!(all[0].limit, 5000);
    assert_eq!((&*all[1].url, all[1].sse, &all[1].bearer[0].1), ("https://example.com/mcp", true, &Val::Env("TOKEN".into())));
    assert_eq!(all[1].headers, [("X-A".into(), text("1")), ("X-B".into(), Val::Secret("b".into()))]);
    assert_eq!(all[2].env, [("K".into(), Val::Env("V".into()))]);
    // 怎么起它的几样变了，认它的数就变；开关、时限不算。
    let key = |s: &str| read(s)[0].key();
    let base = "[mcp.a]\ncommand = [\"x\"]\nenv.K = \"1\"\n";
    assert_eq!(key(base), key(&[base, "timeout_ms = 1000\n[features]\nmcp-a = false\n"].concat()));
    for other in [base.replace("\"x\"", "\"x\", \"y\""), base.replace("\"1\"", "\"2\""), base.replace("\"1\"", "{ env = \"1\" }"), base.replace("env.K", "env.J")] {
        assert_ne!(key(base), key(&other), "{other}");
    }
}

/// 给人看的一截：密钥可能在的地方都不写。
#[test]
fn where_a_server_is_shows_no_key() {
    let of = |line: &str| login::place(&read(&["[mcp.a]\n", line, "\n"].concat())[0]);
    for (url, want) in [("https://e.com/a/@b", "https://e.com/a/@b"), ("https://u:K1@e.com:1/a?key=K2#K3", "https://e.com:1/a"), ("https://e.com#K3", "https://e.com"), ("https://e.com?a=/x@K2", "https://e.com")] {
        assert_eq!(of(&format!("url = \"{url}\"")), want);
    }
    for (line, want) in [
        (r#""npx", "-y", "@a/server-b@1.0", "--api-key", "K""#, "npx … @a/server-b@1.0 …"),
        (r#""npx", "foo""#, "npx foo"),
        (r#""/usr/bin/python3", "/家/服务.py""#, "/usr/bin/python3 /家/服务.py"),
        (r#""docker", "run", "-i", "--rm", "a/b""#, "docker … a/b"),
        (r#""docker", "run", "-i", "-e", "GITHUB_PAT=K", "a/b""#, "docker …"),
        (r#""npx", "--api-key", "K", "foo""#, "npx …"),
        (r#""uv", "--directory", "/a", "run", "b""#, "uv …"),
        (r#""sh", "-c", "npx foo --api-key K""#, "sh …"),
        (r#""node", "--env=API_KEY=K", "a.js""#, "node …"),
        (r#""npx", "TOKEN=K""#, "npx …"),
        (r#""npx", "https://u:K@e.com""#, "npx …"),
        (r#""x""#, "x"),
        (r#""npx -y foo --api-key K""#, "…"),
        (r#""API_KEY=K", "npx", "foo""#, "… …"),
    ] {
        assert_eq!(of(&format!("command = [{line}]")), want);
    }
    // 不知道参数是什么的程序，一个都不写。
    for key in [r#""--config", '{"apiKey":"K"}'"#, r#""--env=API_KEY=K""#, r#""X-Api-Key: K""#, r#""-u", "a:K""#, r#""-e", "GITHUB_PAT=K""#, r#""--pat", "K""#, r#""--pwd", "K""#, r#""sk-K""#, r#""ghp_K""#, r#""/K""#] {
        assert_eq!(of(&format!("command = [\"/a/server\", {key}]")), "/a/server …");
    }
}

/// 迁移过来的旧版配置（`tools/migrate-test.py` 里那一段）：分成几行写的、拆开了的几格都读得到。
#[test]
fn what_the_migration_leaves_can_be_read() {
    let all = read("[features]\nmcp-docs = false\n[mcp.docs]\ncommand = [\n  \"npx\",\n  \"-y\",\n  \"docs\", # ] 不算\n]\nenv.TOKEN.secret = \"docs\"\nenv.MODE = \"a, b\"\ntimeout_ms = 60000\n[mcp]\nweb.url = \"https://e.com\"\nweb.headers.X-A = \"1\"\n");
    assert!(all.iter().all(|s| s.bad.is_none()), "{all:?}");
    assert_eq!(all[0].command, ["npx", "-y", "docs"]);
    assert_eq!((all[0].on, all[0].limit, &all[0].env[..]), (false, 60000, &[("TOKEN".into(), Val::Secret("docs".into())), ("MODE".into(), text("a, b"))][..]));
    assert_eq!((all[1].on, &*all[1].url, &all[1].headers[..]), (true, "https://e.com", &[("X-A".into(), text("1"))][..]));
}

#[test]
fn only_the_server_that_is_written_wrong_is_unusable() {
    let good = "[mcp.good]\ncommand = [\"x\"]\n";
    for (bad, line, why) in [
        ("[mcp.b]\ncommand = \"npx\"\n", 5, "mcp.b.command must be a list"),
        ("[mcp.b]\ncommand = []\n", 5, "mcp.b.command must be a list"),
        ("[mcp.b]\ncommand = [\"x\"]\nargs = [\"y\"]\n", 6, "mcp.b.args is not a known key"),
        ("[mcp.b]\ncommand = [\"x\"]\nurl = \"https://a\"\n", 5, "mcp.b.command goes with command, not url"),
        ("[mcp.b]\ncommand = [\"x\"]\nbearer = \"t\"\n", 5, "mcp.b.bearer goes with url"),
        ("[mcp.b]\ncommand = [\"x\"]\nclient_id = \"i\"\n", 5, "mcp.b.client_id goes with url"),
        ("[mcp.b]\nurl = \"https://a\"\nclient_secret = \"s\"\n", 5, "mcp.b.client_secret needs client_id"),
        ("[mcp.b]\nurl = \"https://a\"\nclient_id = \"字\"\n", 6, "mcp.b.client_id must be the id"),
        ("[mcp.b]\nurl = \"ftp://a\"\n", 5, "mcp.b.url must start with https://"),
        ("[mcp.b]\ntimeout_ms = 5\ncommand = [\"x\"]\n", 5, "mcp.b.timeout_ms must be"),
        ("[mcp.b]\ncommand = [\"x\"]\nenv = { A = { file = \"x\" } }\n", 6, "mcp.b.env must be a table"),
        ("[mcp.b]\ncommand = [\"x\"]\nenv = \"A\"\n", 6, "mcp.b.env must be a table"),
        ("[mcp.b]\nurl = \"https://a\"\nheaders.Authorization = \"x\"\n", 6, "mcp.b.headers must be a table"),
        ("[mcp.b]\nenv.A = \"x\"\n", 5, "mcp.b has neither command nor url"),
        ("[mcp.B_b]\ncommand = [\"x\"]\n", 5, "mcp.B_b is not a server name"),
        // 名称要拿去做文件名。
        ("[mcp.\"../b\"]\ncommand = [\"x\"]\n", 5, "mcp.../b is not a server name"),
        ("[mcp.\"b/c\"]\nurl = \"https://a\"\n", 5, "mcp.b/c is not a server name"),
        ("[mcp.abcdefghijklmnopqrstuvwxyzabcdefg]\nurl = \"https://a\"\n", 5, "mcp.abcdefghijklmnopqrstuvwxyzabcdefg is not a server name"),
        ("[mcp.b]\ncommand = \"x\n", 5, "mcp.b is written wrong on this line"),
    ] {
        let all = read(&[good, "\n", bad].concat());
        assert_eq!(all.len(), 2, "{bad}");
        assert!(all[0].bad.is_none() && all[0].on, "{bad}");
        let (at, said) = all[1].bad.as_ref().unwrap_or_else(|| panic!("{bad}"));
        assert!(*at == line && said.starts_with(why), "{bad}: {at} {said}");
    }
}

#[test]
fn a_preset_can_leave_a_server_out() {
    for (worn, want) in [
        ("", true),
        (r#"{"name":"full"}"#, true),
        (r#"{"name":"bare"}"#, false),
        (r#"{"name":"x","unlisted":false,"features":{}}"#, false),
        (r#"{"name":"x","unlisted":false,"features":{"mcp-a":true}}"#, true),
        (r#"{"name":"x","unlisted":true,"features":{"mcp-a":false}}"#, false),
        (r#"{"name":"x","unlisted":true,"features":{"mcp-b":false}}"#, true),
    ] {
        assert_eq!(lets(worn, "a"), want, "{worn}");
    }
}

#[test]
fn arguments_become_one_json_object() {
    let all = args::params(json::root(SCHEMA).unwrap());
    assert_eq!(all.iter().map(|p| (&*p.name, &*p.kind, p.must)).collect::<Vec<_>>(), [
        ("text", "string", true), ("max_count", "integer", false), ("loud", "boolean", false), ("tags", "array", false), ("mode", "string", false), ("who", "object", false), ("any", "", false),
    ]);
    let build = |list: &[&str]| args::build("s.t", &all, &list.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    for (list, want) in [
        (&["--text", "说\"😀\n"][..], r#"{"text":"说\"😀\n"}"#),
        (&["--text", "5", "--max-count", " 7 "], r#"{"text":"5","max_count":7}"#),
        (&["--loud", "--text", "a"], r#"{"text":"a","loud":true}"#),
        (&["--loud", "false", "a"], r#"{"text":"a","loud":false}"#),
        (&["a", "--loud", "5"], r#"{"text":"a","max_count":5,"loud":true}"#),
        (&["a", "--tags", "[\"x\",\n1]", "--who", "{\"name\":\"甲\"}"], r#"{"text":"a","tags":["x", 1],"who":{"name":"甲"}}"#),
        (&["a", "--any", "{\"a\":1}"], r#"{"text":"a","any":{"a":1}}"#),
        (&["a", "--any", "一段字"], r#"{"text":"a","any":"一段字"}"#),
        (&["{\"text\":\"b\"}"], r#"{"text":"b"}"#),
        (&["{\"other\":\"b\"}"], r#"{"text":"{\"other\":\"b\"}"}"#),
        (&["--", "{\"text\":\"b\"}"], r#"{"text":"{\"text\":\"b\"}"}"#),
        (&["--", "--text"], r#"{"text":"--text"}"#),
        (&["--json-args", "{ \"text\" :\n\"b\", \"new\": 1}"], "{ \"text\" : \"b\", \"new\": 1}"),
    ] {
        let got = build(list).unwrap_or_else(|e| panic!("{list:?}: {e}"));
        assert_eq!(got, (want.to_owned(), false), "{list:?}");
        assert!(json::valid(&got.0) && !got.0.contains('\n'));
    }
    assert!(build(&["--json", "a"]).unwrap().1);
    for (list, want) in [
        (&[][..], "--text is required for s.t"),
        (&["--text"], "--text needs a value"),
        (&["--text", "--loud"], "--text needs a value"),
        (&["--text", "a", "--text", "b"], "--text was given twice"),
        (&["--甲", "b"], "unknown parameter --甲 for s.t. Parameters: --text --max_count --loud --tags --mode --who --any"),
        (&["a", "--max_count", "1.5"], "--max_count expects <integer>, got \"1.5\""),
        (&["a", "--tags", "x"], "--tags expects <array>, got \"x\""),
        (&["a", "1", "true", "[]", "a", "{}", "1", "多的"], "unexpected argument \"多的\" for s.t"),
        (&["--json-args", "[]"], "--json-args must be one JSON object"),
        (&["--json-args", "{}"], "--text is required for s.t"),
        (&["--json-args", "{}", "a"], "--json-args cannot be mixed with other parameters"),
        (&["--json-args"], "--json-args needs a value"),
    ] {
        assert_eq!(build(list), Err(want.to_owned()), "{list:?}");
    }
}

#[test]
fn a_result_is_shown_as_plain_text() {
    let show = |s: &str| show::show(json::root(s).unwrap(), Path::new("/没有这个目录"), "s");
    let ok = |s: &str| (s.to_owned(), false);
    assert_eq!(show(r#"{"content":[{"type":"text","text":"一\u001b[2J\r\n"},{"type":"text","text":"二\u202e😀"}]}"#), ok("一[2J\n二😀"));
    assert_eq!(show(r#"{"content":[{"type":"text","text":"x"}],"isError":true}"#), ("x".into(), true));
    assert_eq!(show(r#"{"content":[{"type":"image","mimeType":"image/png","data":"AAAA"},{"type":"resource_link","name":"n","uri":"u"},{"type":"resource","resource":{"uri":"u","text":"t"}},{"type":"new","a":1}]}"#),
        ok("[image/png, 3 bytes, not shown]\n[n](u)\nt\n{\"type\":\"new\",\"a\":1}"));
    assert_eq!(show(r#"{"content":[],"structuredContent":{"a":1}}"#), ok("{\"a\":1}"));
    assert_eq!(show(r#"{"content":[{"type":"text","text":"t"}],"structuredContent":{"a":1}}"#), ok("t"));
    assert_eq!(show(r#"{"content":[]}"#), ok("(no output)"));
    let long = show(&format!(r#"{{"content":[{{"type":"text","text":"{}"}}]}}"#, "字😀".repeat(60_000))).0;
    assert!(long.ends_with("😀\n[20000 more characters were cut]") && long.chars().filter(|&c| c == '字').count() == 50_000);
}

/// 图片存进会话的目录，照内容认；同时来的几张各是各的；存不成的照实说；太长的结果省略了，图片在哪里还在。
#[test]
fn pictures_become_files_of_the_session() {
    let dir = fsx::test_dir("mcp-图 片😀");
    let b64 = |b: &[u8]| {
        let mut out = Vec::new();
        fmt::base64(b, &mut out);
        String::from_utf8(out).unwrap()
    };
    let (png, gif) = (&b"\x89PNG\r\n\x1a\nabc"[..], &b"GIF89a12"[..]);
    let one = |kind: &str, mime: &str, b: &[u8]| format!(r#"{{"type":"{kind}","mimeType":"{mime}","data":"{}"}}"#, b64(b));
    let show = |list: &[String], dir: &Path| show::show(json::root(&format!(r#"{{"content":[{}]}}"#, list.join(","))).unwrap(), dir, "web").0;
    let text = format!(r#"{{"type":"text","text":"{}"}}"#, "字".repeat(100_001));
    let bin = format!(r#"{{"type":"resource","resource":{{"uri":"u","mimeType":"image/x","blob":"{}"}}}}"#, b64(gif));
    let out = show(&[one("image", "image/jpeg", png), text, one("image", "image/png", png), bin, one("audio", "audio/wav", b"RIFF")], &dir);
    let files: Vec<&str> = out.split("saved to ").skip(1).map(|s| s.split(". Use view to see it]").next().unwrap()).collect();
    assert!(files.len() == 3 && out.starts_with("[image/png, 11 bytes, saved to ") && out.contains(" more characters were cut]\n[image/png, 11 bytes, saved to "), "{files:?}");
    assert_eq!(files.iter().map(|f| std::fs::read(f).unwrap()).collect::<Vec<_>>(), [png, png, gif]);
    assert!(files[2].ends_with(".gif") && files[0] != files[1] && files.iter().all(|f| Path::new(f).parent() == Some(&dir.join("attachments"))));
    assert_eq!(std::fs::read_dir(dir.join("attachments")).unwrap().count(), 3);
    assert_eq!(show(&[one("audio", "audio/wav", b"RIFF"), one("image", "image/png", b"no")], &dir), "[audio/wav, 4 bytes, not shown]\n[image/png, 2 bytes, not shown]");
    let gone = dir.join("没有了");
    assert_eq!(show(&[one("image", "image/png", png)], &gone), "[image/png, 11 bytes, could not be saved: No such file or directory]");
    assert!(!gone.exists());
}

/// 另起一个进程当帮手，它就是测试程序自己，只跑 [`idle_servers_stop_and_the_helper_leaves_when_it_has_none`]；闲多久算闲是 0.6 秒。交回通往它的那一头。
fn helper(home: &Path) -> (sys::Pipe, std::process::Child) {
    use std::process::{Command, Stdio};
    let (main, theirs) = door::pair();
    let name = "mcp::tests::idle_servers_stop_and_the_helper_leaves_when_it_has_none";
    let aide = Command::new(std::env::current_exe().unwrap()).args(["--exact", name, "--nocapture", "--test-threads=1"]).env("YUJIAN_TEST_IDLE", "600").env("HOME", home).stdin(Stdio::from(std::fs::File::from(theirs.unwrap()))).stdout(Stdio::null()).spawn().unwrap();
    (main.unwrap(), aide)
}

/// 一条连接上的下一句（[`cli::next`]），连同 `lines`；至多等 20 秒，`what` 是在等什么。它自己会一直等，所以在另一个线程里读：等不到的，这一条测试红了，那个线程留到
/// 测试程序结束。
fn next(mut lines: rpc::Lines, from: &sys::Pipe, what: &str) -> (String, rpc::Lines) {
    let same = from.try_clone().unwrap();
    let (got, lines) = apart(what, move || {
        let got = cli::next(&mut lines, &same);
        // 先关上：这一份还在，对面就读不到断开。
        drop(same);
        (got, lines)
    });
    (got.unwrap_or_else(|| panic!("{what}：没有说完就断开了，或者不是一行合法的 JSON")), lines)
}

/// 在另一个线程里做 `f`，至多等 20 秒，`what` 是在等什么。它崩溃了的，说它为什么崩溃，不说成等不到。
fn apart<T: Send + 'static>(what: &str, f: impl FnOnce() -> T + Send + 'static) -> T {
    use std::sync::mpsc::{RecvTimeoutError, channel};
    let (told, wait) = channel();
    let it = std::thread::spawn(move || told.send(f()).is_ok());
    wait.recv_timeout(WAIT).unwrap_or_else(|e| {
        if e == RecvTimeoutError::Timeout {
            panic!("{what}：等了 20 秒");
        }
        let why = it.join().unwrap_err();
        let said = why.downcast_ref::<String>().map(|s| &**s).or(why.downcast_ref::<&str>().copied());
        panic!("{what}：读的线程崩溃了：{}", said.unwrap_or("没有说为什么"))
    })
}

#[test]
#[should_panic(expected = "目录：读的线程崩溃了：第 3 行坏了😀")]
fn a_reader_that_panics_says_why() {
    apart("目录", || panic!("第 {} 行坏了😀", 3));
}

const WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// 等到 `done`，至多 20 秒；`what` 是在等什么，`more` 是等不到时另外说的。
fn until(what: &str, more: &dyn Fn() -> String, done: &mut dyn FnMut() -> bool) {
    let end = std::time::Instant::now() + WAIT;
    while !done() {
        assert!(std::time::Instant::now() < end, "等不到{what}：{}", more());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// 会话 `session` 里的一条命令，向帮手要 `tool`（空的只要目录）。交回那条连接，帮手说的头一句已经读掉了。
fn command(main: &sys::Pipe, home: &Path, session: &str, tool: &str) -> (sys::Pipe, rpc::Lines) {
    let (ours, theirs) = door::pair();
    let (ours, theirs) = (ours.unwrap(), theirs.unwrap());
    // 和会话接来的一样，写不下时不等人。
    crate::base::ev::nonblock(sys::raw(&theirs));
    let mut line = format!("\x1e{{\"dir\":\"{}\",\"preset\":null}}\n", home.join("data/sessions").join(session).display()).into_bytes();
    assert!(door::pass(sys::raw(main), &mut line, sys::raw(&theirs)));
    let said = if tool.is_empty() { "{\"server\":\"svc\"}\n".into() } else { format!("{{\"server\":\"svc\",\"tool\":\"{tool}\",\"args\":{{}}}}\n") };
    sys::send(sys::raw(&ours), said.as_bytes());
    // 有回话了，就是帮手收下了：自己的一份到这时才能关，见 [`crate::base::ev::Loop::lend`]。
    assert!(sys::ready(sys::raw(&ours), false, 20_000) > 0);
    drop(theirs);
    let (_, lines) = next(rpc::Lines::new(0), &ours, "帮手说的头一句");
    (ours, lines)
}

/// `timeout_ms` 到的时候回答已经写了一半：接着写完，不在中间插一句。
#[test]
fn an_answer_half_written_when_its_time_is_up_is_still_whole() {
    let home = fsx::test_dir("mcp-half");
    std::fs::create_dir(home.join("config")).unwrap();
    std::fs::write(home.join("svc.sh"), r#"while read -r l; do
  id=${l#*\"id\":}; id=${id%%,*}
  case $l in
  *'"server/discover"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"supportedVersions\":[\"2026-07-28\"]}}" ;;
  *'"tools/list"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"tools\":[]}}" ;;
  *'"tools/call"'*) printf %s "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"a\":\""; head -c 8000000 /dev/zero | tr '\0' x; echo '"}}' ;;
  esac
done
"#).unwrap();
    std::fs::write(home.join("config/config.toml"), format!("[mcp.svc]\ntimeout_ms = 2000\ncommand = [\"/bin/sh\", \"{}\"]\n", home.join("svc.sh").display())).unwrap();
    let (main, mut aide) = helper(&home);
    let (ours, lines) = command(&main, &home, "一", "big");
    assert!(sys::ready(sys::raw(&ours), false, 20_000) > 0);
    std::thread::sleep(std::time::Duration::from_millis(2500));
    let (got, _) = next(lines, &ours, "写了一半的回答");
    assert!(json::get(&got, &["said"]).is_none() && json::get(&got, &["result", "a"]).unwrap().0.len() == 8_000_002);
    drop((ours, main));
    until("帮手退出", &String::new, &mut || aide.try_wait().unwrap().is_some_and(|s| s.success()));
}

/// 只列过工具的服务闲了就停；用过的一直留着，它自己没了的，用过它的几个会话各听说一次；一个服务都没有了，帮手自己退出。
#[test]
fn idle_servers_stop_and_the_helper_leaves_when_it_has_none() {
    if std::env::var_os("YUJIAN_TEST_IDLE").is_some() {
        return aide::serve(0);
    }
    let home = fsx::test_dir("mcp-idle");
    let (conf, seen) = (home.join("config"), home.join("seen"));
    std::fs::create_dir(&conf).unwrap();
    std::fs::write(home.join("svc.sh"), r#"echo start >> seen
n=0
while read -r l; do
  id=${l#*\"id\":}; id=${id%%,*}; r='"error":{"code":-32601,"message":"no"}'
  case $l in
  *'"initialize"'*) r='"result":{"protocolVersion":"2025-11-25","capabilities":{}}' ;;
  *'"tools/list"'*) r='"result":{"tools":[{"name":"count","inputSchema":{"type":"object"}}]}' ;;
  *'"name":"die"'*) exit 3 ;;
  *'"tools/call"'*) n=$((n+1)); r='"result":{"content":[{"type":"text","text":"'$n'"}]}' ;;
  *'"notifications/'*) continue ;;
  esac
  printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,$r}"
done
echo end >> seen
"#.replace("seen", seen.to_str().unwrap())).unwrap();
    let on = format!("[mcp.svc]\ncommand = [\"/bin/sh\", \"{}\"]\n", home.join("svc.sh").display());
    std::fs::write(conf.join("config.toml"), &on).unwrap();
    let (main, mut aide) = helper(&home);
    let ask = |session: &str, tool: &str| {
        let (ours, lines) = command(&main, &home, session, tool);
        let (got, _) = next(lines, &ours, &format!("会话 {session} 要的 {tool:?}"));
        let of = |path: &[&str]| book::text(json::get(&got, path));
        let text = json::get(&got, &["result", "content"]).and_then(|c| c.item(1)).map(|c| book::text(c.1.child("text"))).unwrap_or_default();
        (of(&["note"]), [text, of(&["said"])].concat(), got)
    };
    let log = || std::fs::read_to_string(&seen).unwrap_or_default();
    let note = "The MCP server svc was started again since your last call to it. Its earlier state is gone.";
    let short = |got: (String, String, String)| (got.0, got.1);
    let ok = |n: &str| (String::new(), n.to_owned());
    // 只列过的停了；它没有丢掉什么，再用时不说。
    assert!(ask("一", "").2.starts_with("{\"book\":"));
    until("它停", &log, &mut || log() == "start\nend\n");
    assert_eq!(short(ask("一", "count")), ok("1"));
    // 用过的不停，过了几个那么久。
    std::thread::sleep(std::time::Duration::from_millis(2000));
    assert_eq!(short(ask("一", "count")), ok("2"));
    assert_eq!(short(ask("二", "count")), ok("3"));
    assert_eq!(log(), "start\nend\nstart\n");
    // 它自己没了：两个会话各听说一次，没有用过的不说。
    assert!(ask("一", "die").1.starts_with("The MCP server svc stopped before it answered: it exited with status 3."));
    assert_eq!(short(ask("三", "count")), ok("1"));
    assert_eq!(short(ask("一", "count")), (note.into(), "2".into()));
    assert_eq!(short(ask("一", "count")), ok("3"));
    assert_eq!(short(ask("二", "count")), (note.into(), "4".into()));
    // 手上还有一个，帮手不走；关了它，帮手闲够了自己退出。
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(aide.try_wait().unwrap().is_none());
    std::fs::write(conf.join("config.toml"), on + "[features]\nmcp-svc = false\n").unwrap();
    assert_eq!(ask("一", "count").1, "The MCP server svc is turned off in the configuration.");
    until("帮手退出", &log, &mut || aide.try_wait().unwrap().is_some_and(|s| s.success()));
    assert_eq!(log(), "start\nend\nstart\nstart\nend\n");
}

/// 核心说配置重新读过了：开着的几个会话还能接着用；关了的马上停，正在等它的几条命令各答一句；另一个会话里也一样。改了起法的停下，下一次用新的；后面跟着的连接照样收得到。
#[test]
fn a_server_stops_as_soon_as_it_is_turned_off() {
    let home = fsx::test_dir("mcp-reread");
    std::fs::create_dir(home.join("config")).unwrap();
    std::fs::write(home.join("svc.sh"), r#"echo start $1 >> seen
while read -r l; do
  id=${l#*\"id\":}; id=${id%%,*}
  case $l in
  *'"server/discover"'*) r='"supportedVersions":["2026-07-28"]' ;;
  *'"tools/list"'*) r='"tools":[]' ;;
  *'"name":"never"'*) echo asked >> seen; continue ;;
  *'"tools/call"'*) r='"content":[{"type":"text","text":"好"}]' ;;
  *) continue ;;
  esac
  printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{$r}}"
done
echo end $1 >> seen
"#.replace("seen", home.join("seen").to_str().unwrap())).unwrap();
    // 帮手随时可能在读：写好了再换上去。
    let put = |text: String| std::fs::write(home.join("new"), text).and_then(|_| std::fs::rename(home.join("new"), home.join("config/config.toml"))).unwrap();
    let conf = |arg: &str, more: &str| put(format!("[mcp.svc]\ncommand = [\"/bin/sh\", \"{}\", \"{arg}\"]\n{more}", home.join("svc.sh").display()));
    conf("a", "");
    let (mut main, mut aide) = helper(&home);
    let read = |(ours, lines): (sys::Pipe, rpc::Lines)| next(lines, &ours, "帮手的回话").0;
    let told = |main: &sys::Pipe| assert!(sys::send(sys::raw(main), b"\x1e{\"config\":true}\n") > 0);
    let log = || std::fs::read_to_string(home.join("seen")).unwrap_or_default();
    // 一个服务、一条命令都没有了，帮手自己也退出，不等主程序。
    let left = |aide: &mut std::process::Child| {
        let mut out = None;
        until("帮手退出", &String::new, &mut || {
            out = aide.try_wait().unwrap();
            out.is_some()
        });
        assert!(out.unwrap().success());
    };
    let until = |want: &str| until("服务起了、停了", &|| format!("要 {want}，是 {}", log()), &mut || log() == want);
    let (one, two) = (command(&main, &home, "一", "never"), command(&main, &home, "二", "never"));
    until("start a\nasked\nasked\n");
    // 没有改什么、只在预设里关掉的：都不停，等着的接着等。
    told(&main);
    conf("a", "[presets.p]\nunlisted = \"on\"\n[presets.p.features]\nmcp-svc = false\n");
    told(&main);
    assert!(read(command(&main, &home, "一", "x")).contains("好"));
    assert_eq!(sys::ready(sys::raw(&one.0), false, 0), 0);
    // 关掉：没有人再来要，也马上停。
    conf("a", "[features]\nmcp-svc = false\n");
    told(&main);
    for c in [one, two] {
        assert_eq!(read(c).trim_end(), "{\"said\":\"The MCP server svc was stopped because its configuration changed. The call may have been partly done.\"}");
    }
    until("start a\nasked\nasked\nend a\n");
    left(&mut aide);
    (main, aide) = helper(&home);
    // 开着的时候换了参数。
    conf("b", "");
    assert!(read(command(&main, &home, "一", "x")).contains("好"));
    // 配置一时读不了：不知道改了没有，服务不动。
    let mode = |m: &str| assert!(std::process::Command::new("chmod").arg(m).arg(home.join("config/config.toml")).status().unwrap().success());
    mode("0");
    told(&main);
    assert!(read(command(&main, &home, "一", "x")).contains("config.toml cannot be read: "));
    mode("600");
    assert!(read(command(&main, &home, "一", "x")).contains("好"));
    assert_eq!(log(), "start a\nasked\nasked\nend a\nstart b\n");
    conf("c", "");
    told(&main);
    until("start a\nasked\nasked\nend a\nstart b\nend b\n");
    // 又重新读了一遍：以前的状态没有了，这一句还没有说，帮手不走。
    told(&main);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(read(command(&main, &home, "一", "x")).contains("state"));
    // 整个删了。
    put(String::new());
    told(&main);
    until("start a\nasked\nasked\nend a\nstart b\nend b\nstart c\nend c\n");
    left(&mut aide);
    drop(main);
}

/// 编辑器带来的：名字换成服务名，和配置里重名的不要，几个换成一样的加上数；用不了的只有它自己，说的话里没有值；存目录用的数不随密钥变。
#[test]
fn servers_from_the_editor_are_read_one_by_one() {
    let conf = "[mcp.docs]\ncommand = [\"x\"]\n[features]\nmcp-off = false\nmcp-docs = false\n";
    let (mut all, off) = conf::parse(conf);
    let long = "A".repeat(40);
    let raw = format!(r#"[{{"name":"My Tools","command":"/bin/x","args":["-y","", "一 个😀"],"env":[{{"name":"KEY","value":"sk-1"}},{{"name":"N.x","value":""}}]}},
        {{"name":"Docs","command":"/bin/y","args":[],"env":[]}},{{"name":"甲","command":"a"}},{{"name":"乙","command":"b"}},{{"name":"{long}","command":"c"}},{{"name":"{long}","command":"d"}},
        {{"type":"http","name":"web","url":"https://e/mcp","headers":[{{"name":"Authorization","value":"Bearer sk-2"}},{{"name":"X-A","value":"1"}}]}},
        {{"name":"off","command":"e"}},{{"type":"sse","name":"old","url":"https://e/sse","headers":[]}},{{"name":"none"}},{{"name":"args","command":"x","args":[1]}},
        {{"name":"env","command":"x","env":[{{"name":"A=sk-3","value":""}}]}},{{"type":"http","name":"url","url":"file:///sk-4"}},
        {{"type":"http","name":"head","url":"https://e","headers":[{{"name":"Host","value":"sk-5"}}]}},{{"type":"http","name":"line","url":"https://e","headers":[{{"name":"X","value":"sk-6\r\nY: 1"}}]}}]"#);
    let raw = raw.replace("\n        ", "");
    conf::given(&raw, &off, &mut all);
    let a = "a".repeat(32);
    let b = format!("{}-2", "a".repeat(30));
    assert_eq!(all.iter().map(|s| &*s.name).collect::<Vec<_>>(), ["docs", "my-tools", "s--", "s---2", &a, &b, "web", "off", "old", "none", "args", "env", "url", "head", "line"]);
    assert_eq!((all[1].command.join("|"), &all[1].env[..]), ("/bin/x|-y||一 个😀".into(), &[("KEY".into(), Val::Text("sk-1".into())), ("N.x".into(), Val::Text(String::new()))][..]));
    assert_eq!((&*all[6].url, all[6].headers.len(), all[6].on, all[7].on, all[1].fault()), ("https://e/mcp", 2, true, false, None));
    let why: Vec<_> = all[8..].iter().map(|s| s.fault().unwrap()).collect();
    assert!(why.iter().all(|w| w.starts_with("the settings of the editor: its ") || w.starts_with("the settings of the editor: one of its ")) && !why.concat().contains("sk-"), "{why:?}");
    // 写给命令看的读回来一样，里面没有值。
    let shown: String = all[1..].iter().map(conf::Spec::show).collect();
    assert!(!shown.contains("sk-") && !shown.contains("/bin/x"), "{shown}");
    let back = conf::Spec::shown(Raw(&all[6].show()));
    assert_eq!((back.name, back.given, back.on, back.url.is_empty()), ("web".into(), all[6].mark(), true, false));
    let mut other = Vec::new();
    conf::given(&raw.replace("sk-1", "sk-9"), "", &mut other);
    let same = other.iter().find(|s| s.name == "my-tools").unwrap();
    assert!(same.mark() == all[1].mark() && same.key() != all[1].key() && all[0].mark() == all[0].key());
    // 不是数组、空的。
    for raw in ["", "[]", "{}", "null", "[1,null]"] {
        let mut none = Vec::new();
        conf::given(raw, "", &mut none);
        assert!(none.iter().all(|s| s.bad.is_some()), "{raw}");
    }
}

/// 数着调用过几次的服务，起来、退出各记一笔；读到头以后过一秒才退出。`arg` 是记的名字。
const COUNTS: &str = r#"echo start $1 >> seen; n=0
while read -r l; do
  id=${l#*\"id\":}; id=${id%%,*}
  case $l in
  *'"server/discover"'*) r='"supportedVersions":["2026-07-28"]' ;;
  *'"tools/call"'*) n=$((n+1)); r='"content":[{"type":"text","text":"第 '$n' 次"}]' ;;
  *) continue ;;
  esac
  printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{$r}}"
done
sleep 1; echo end $1 >> seen
"#;

/// 会话的目录是 `session`，带着编辑器给的 `given`：那一行的样子。
fn line_of(home: &Path, session: &str, given: &str) -> Vec<u8> {
    let dir = home.join("data/sessions").join(session);
    format!("\x1e{{\"dir\":\"{0}\",\"preset\":null,\"given\":{given},\"from\":\"{0}\"}}\n", dir.display()).into_bytes()
}

/// 交过去一条连接和 `line`，已经说了要服务 `svc` 的 `x`。交回两头：自己的一份要等帮手收下才能关。
fn hand(main: &sys::Pipe, line: &mut [u8]) -> (sys::Pipe, sys::Pipe) {
    let (ours, theirs) = door::pair();
    let (ours, theirs) = (ours.unwrap(), theirs.unwrap());
    crate::base::ev::nonblock(sys::raw(&theirs));
    sys::send(sys::raw(&ours), b"{\"server\":\"svc\",\"tool\":\"x\",\"args\":{}}\n");
    assert!(door::pass(sys::raw(main), line, sys::raw(&theirs)));
    (ours, theirs)
}

/// 听它答的那一句，头一句是帮手自己的版本。
fn answer((ours, theirs): (sys::Pipe, sys::Pipe)) -> String {
    let (_, lines) = next(rpc::Lines::new(0), &ours, "帮手说的头一句");
    drop(theirs);
    next(lines, &ours, "回答").0
}

/// 排满了只写进去一半的一行：不管断在哪里，连同它的连接作废，绝不照办，后面的一行照常，连接也对得上。
#[test]
fn a_line_cut_short_is_never_acted_on() {
    let home = fsx::test_dir("mcp-cut");
    std::fs::create_dir(home.join("config")).unwrap();
    std::fs::write(home.join("svc.sh"), COUNTS.replace("seen", home.join("seen").to_str().unwrap())).unwrap();
    std::fs::write(home.join("config/config.toml"), format!("[mcp.svc]\ncommand = [\"/bin/sh\", \"{}\", \"a\"]\n", home.join("svc.sh").display())).unwrap();
    let (main, mut aide) = helper(&home);
    // 长的，帮手要分几次读。
    let long = format!("[{{\"name\":\"长\",\"command\":\"{}\"}}]", "x".repeat(6000));
    let whole = |given: &str| line_of(&home, "一", given);
    assert!(answer(hand(&main, &mut whole("[]"))).contains("第 1 次"));
    let mut n = 1;
    for given in ["[]", &long] {
        let len = whole(given).len();
        for cut in [len - 1, len - 2, len / 2, 2, 1] {
            let (cut, more) = (hand(&main, &mut whole(given)[..cut]), n % 2 == 0);
            // macOS 的一对连接里只放得下 8 kB：等它读走。
            std::thread::sleep(std::time::Duration::from_millis(30));
            // 后面的有时是没有连接的一行。
            if more {
                assert!(sys::send(sys::raw(&main), b"\x1e{\"config\":true}\n") > 0);
            }
            n += 1;
            assert!(answer(hand(&main, &mut whole(given))).contains(&format!("第 {n} 次")), "断开的那一句也办了");
            // 那条连接关掉了，什么都没有说。
            drop(cut.1);
            let mut buf = [0; 64];
            assert!(sys::ready(sys::raw(&cut.0), false, 20_000) > 0);
            assert!(sys::recv(sys::raw(&cut.0), &mut buf) <= 0);
        }
    }
    drop(main);
    until("帮手退出", &String::new, &mut || aide.try_wait().unwrap().is_some_and(|s| s.success()));
}

/// 在 `line` 上说一句 `said`，另一头 `near` 听得到：是同一条连接。
fn same(line: Option<sys::Pipe>, near: &sys::Pipe) {
    sys::send(sys::raw(&line.expect("没有连接")), b"it");
    let mut buf = [0; 8];
    assert_eq!((sys::ready(sys::raw(near), false, 5000) > 0, sys::recv(sys::raw(near), &mut buf)), (true, 2));
}

/// 读到的一段里有好几行：连接跟着的那一行，Linux 上是最后开头的，macOS 上是头一个开头的。两种分法都不看是在哪个系统上跑。
#[test]
fn a_connection_stays_with_its_own_line() {
    let (own, gone, conf) = ("{\"dir\":\"甲😀\"}", "{\"gone\":\"/乙\"}", "{\"config\":true}");
    let row = |all: &[&str]| all.iter().map(|l| format!("\x1e{l}\n")).collect::<String>().into_bytes();
    // 一次交过去、一次读到的一段。`first` 的分法，这一段在哪个系统上都是真的。
    let cases = [
        (true, vec![own], 0), (false, vec![own], 0), (true, vec![own, gone], 0), (true, vec![own, conf, gone], 0),
        (false, vec![gone, own], 1), (false, vec![conf, gone, own], 2),
    ];
    for (first, all, at) in cases {
        // 整段、末尾少一个字节的、前面有半行没有收尾的。
        for (cut, half) in [(0, false), (1, false), (0, true), (1, true)] {
            let mut heard = super::aide::Heard::default();
            if half {
                assert!(heard.feed(b"\x1e{\"dir\":\"half", door::pair().0, first).is_empty());
            }
            let (here, there) = door::pair();
            let (near, line) = door::pair();
            let (here, near) = (here.unwrap(), near.unwrap());
            let mut sent = row(&all);
            sent.truncate(sent.len() - cut);
            assert!(door::pass(sys::raw(&here), &mut sent, sys::raw(line.as_ref().unwrap())));
            let mut buf = [0; 4096];
            let (n, came) = door::receive(sys::raw(there.as_ref().unwrap()), &mut buf);
            assert_eq!(n as usize, sent.len());
            let mut got = heard.feed(&buf[..n as usize], came, first);
            if cut > 0 {
                got.extend(heard.feed(b"\n", None, first));
            }
            assert_eq!(got.iter().map(|g| &*g.0).collect::<Vec<_>>(), all, "{first} {cut} {half}");
            assert_eq!(got.iter().position(|g| g.1.is_some()), Some(at), "{first} {cut} {half} {all:?}");
            assert_eq!(got.iter().filter(|g| g.1.is_some()).count(), 1);
            same(got.swap_remove(at).1, &near);
        }
    }
}

/// 用真的一对连接：先交连接，不读，再说没有连接的几句，再读。系统怎样分段都一样，连接跟着自己那一行。
#[test]
fn lines_waiting_together_are_told_apart() {
    let whole = "\x1e{\"dir\":\"甲😀\"}\n";
    let gone = "\x1e{\"gone\":\"/乙\"}\n";
    // 每一段：写什么，带不带连接。
    let cases: [&[(&str, bool)]; 6] = [
        &[(whole, true), (gone, false)],
        &[(gone, false), (whole, true)],
        &[(gone, false), (whole, true), (gone, false), (whole, true), (gone, false), (gone, false)],
        &[(whole, true), (whole, true)],
        // 半行，后面跟着没有连接的、带着连接的。
        &[(&whole[..whole.len() - 1], true), (gone, false), (whole, true), (gone, false)],
        &[(&whole[..9], true), (whole, true), (gone, false)],
    ];
    for all in cases {
        let (here, there) = door::pair();
        let (here, there) = (here.unwrap(), there.unwrap());
        crate::base::ev::nonblock(sys::raw(&there));
        // 自己的一份留到最后：在路上的连接，macOS 会关上没有别人开着的。
        let (mut nears, mut kept, mut want) = (Vec::new(), Vec::new(), Vec::new());
        for &(said, with) in all {
            let ends = said.ends_with('\n');
            if ends {
                want.push(said.trim_matches(['\x1e', '\n']));
            }
            if with {
                let (near, line) = door::pair();
                assert!(door::pass(sys::raw(&here), &mut said.as_bytes().to_vec(), sys::raw(line.as_ref().unwrap())));
                kept.push(line);
                if ends {
                    nears.push(near.unwrap());
                }
            } else {
                assert_eq!(sys::send(sys::raw(&here), said.as_bytes()), said.len() as isize);
            }
        }
        let (mut heard, mut got) = (super::aide::Heard::default(), Vec::new());
        loop {
            let mut buf = [0; 4096];
            let (n, came) = door::receive(sys::raw(&there), &mut buf);
            if n <= 0 {
                break;
            }
            got.extend(heard.feed(&buf[..n as usize], came, cfg!(target_os = "macos")));
        }
        assert_eq!(got.iter().map(|g| &*g.0).collect::<Vec<_>>(), want);
        let mut nears = nears.iter();
        for (said, line) in got {
            assert_eq!(line.is_some(), said.contains("dir"), "{all:?}");
            line.into_iter().for_each(|l| same(Some(l), nears.next().unwrap()));
        }
    }
}

/// 会话换了、关了编辑器带来的服务时，还有一句在等旧的停完：当场答它，不再起一个没有会话带着的。
#[test]
fn a_call_left_waiting_does_not_start_a_server_nobody_has() {
    let home = fsx::test_dir("mcp-late");
    std::fs::write(home.join("svc.sh"), COUNTS.replace("seen", home.join("seen").to_str().unwrap())).unwrap();
    let (main, mut aide) = helper(&home);
    let given = |arg: &str| line_of(&home, "一", &format!("[{{\"name\":\"svc\",\"command\":\"/bin/sh\",\"args\":[\"{}\",\"{arg}\"]}}]", home.join("svc.sh").display()));
    let gone = || assert!(sys::send(sys::raw(&main), format!("\x1e{{\"gone\":\"{}\"}}\n", home.join("data/sessions/一").display()).as_bytes()) > 0);
    let log = || std::fs::read_to_string(home.join("seen")).unwrap_or_default();
    assert!(answer(hand(&main, &mut given("a"))).contains("第 1 次"));
    gone();
    let waits = hand(&main, &mut given("b"));
    let (_, lines) = next(rpc::Lines::new(0), &waits.0, "帮手说的头一句");
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(log(), "start a\n", "旧的还没有停完");
    gone();
    assert!(next(lines, &waits.0, "等着的那一句").0.contains("changed before this call was made. Nothing was done."));
    assert_eq!(log(), "start a\n");
    until("旧的停完", &log, &mut || log().ends_with("end a\n"));
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(log(), "start a\nend a\n");
    drop((waits, main));
    until("帮手退出", &String::new, &mut || aide.try_wait().unwrap().is_some_and(|s| s.success()));
}

/// 编辑器带来的环境变量、请求头，值都当成密钥，不看名字；太短的、确实有的路径不管，不然报错看不懂。配置里的照旧看名字。命令写成一个词的不印出来。
#[test]
fn what_the_editor_gives_is_hidden_whatever_it_is_called() {
    let home = fsx::test_dir("mcp-hide");
    let at = home.to_str().unwrap();
    let vars = [("GITHUB_PAT", "ghp_PAT1234", true), ("PLAIN", "seven77", false), ("EIGHT", "eight888", true), ("MY_TOKEN", "tok4", true), ("AT", at, false), ("NOT_THERE", "/没有/这个😀", true), ("KEY_FILE", at, true)];
    let mut lp = crate::base::ev::Loop::new();
    let dir = home.join("data/sessions/一");
    let pairs = vars.map(|v| format!("{{\"name\":\"{}\",\"value\":\"{}\"}}", v.0, v.1));
    for (name, val, hidden) in vars {
        let own = format!("[{}]", pairs[vars.iter().position(|v| v.0 == name).unwrap()]);
        for how in [format!("\"command\":\"/bin/sh\",\"args\":[\"-c\",\"exit\"],\"env\":{own}"), format!("\"type\":\"http\",\"url\":\"http://127.0.0.1:1/\",\"headers\":{}", own.replace("没有/这个😀", "none/none"))] {
            let val = if how.contains("http") { val.replace("没有/这个😀", "none/none") } else { val.into() };
            let mut all = Vec::new();
            conf::given(&format!("[{{\"name\":\"svc\",{how}}}]"), "", &mut all);
            let s = super::serve::Serve::start(1, &all[0], &dir, false, &mut lp).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(s.hide(&format!("bad {val}.")), if hidden { "bad ***.".to_owned() } else { format!("bad {val}.") }, "{name} {how}");
        }
    }
    // 换行是 `\r\n` 的，它说的先去掉控制字符再找。工具报错的整份 JSON 里，每个字符串解开了再找，别的原样。
    let mut all = Vec::new();
    conf::given(r#"[{"name":"svc","command":"/bin/sh","args":["-c","exit"],"env":[{"name":"PEM","value":"-----BEGIN\r\nabcdefgh"},{"name":"PAT","value":"gh\"p\\1234"}]}]"#, "", &mut all);
    let s = super::serve::Serve::start(1, &all[0], &dir, false, &mut lp).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(s.hide(&super::clean("a -----BEGIN\r\nabcdefgh b")), "a *** b");
    let raw = r#"{"isError":true, "content":[{"type":"text","text":"bad gh\"p\u005c1234\\"},{"text":"g\u0007h\"p\\1234 😀"}],"n":[1,"a\"\u4e00",{}],"structuredContent":{"pem":"-----BEGIN\r\nabcdefgh"}}"#;
    let want = r#"{"isError":true, "content":[{"type":"text","text":"bad ***\\"},{"text":"*** 😀"}],"n":[1,"a\"\u4e00",{}],"structuredContent":{"pem":"***"}}"#;
    assert_eq!(s.cover(raw), want);
    for odd in ["{}", "[\"\"]", "\"\\\\\"", "{\"a\":\"\\\"\"}"] {
        assert_eq!(s.cover(odd), odd);
    }
    let own = conf::read("[mcp.svc]\ncommand = [\"/bin/sh\", \"-c\", \"exit\"]\nenv = { GITHUB_PAT = \"ghp_PAT1234\", A_KEY = \"key12345\" }\n");
    assert_eq!(super::serve::Serve::start(1, &own[0], &dir, false, &mut lp).unwrap_or_else(|e| panic!("{e}")).hide("ghp_PAT1234 key12345"), "ghp_PAT1234 ***");
    for one in ["npx --api-key sk-ONE", "/bin/npx --api-key sk-ONE", "KEY=sk-ONE"] {
        let mut all = Vec::new();
        conf::given(&format!("[{{\"name\":\"svc\",\"command\":\"{one}\"}}]"), "", &mut all);
        let why = super::serve::Serve::start(1, &all[0], &dir, false, &mut lp).err().unwrap();
        assert!(why.starts_with('…') && !why.contains("sk-"), "{why}");
    }
}

#[test]
fn a_catalog_keeps_what_can_be_called_and_nothing_else() {
    let page = |s: &str| {
        let mut pile = book::Pile::default();
        assert_eq!(pile.add(json::root(s).unwrap(), false), "");
        pile.whole(7, "说\"明")
    };
    let whole = page(r#"{"tools":[{"name":"读 a","description":" 一\n二 ","inputSchema":{"type":
"object"},"annotations":{}},{"name":"__a","inputSchema":{}},{"name":"b"},{"inputSchema":{}},{"name":"c","inputSchema":{}}]}"#);
    assert!(json::valid(&whole) && !whole.contains('\n'), "{whole}");
    assert_eq!(whole, r#"{"key":"7","about":"说\"明","tools":[{"name":"读 a","description":"一\n二","inputSchema":{"type": "object"}},{"name":"c","inputSchema":{}}]}"#.replace(r#"{"name":"c","#, r#"{"name":"c","description":"","#));
    let mut names = Vec::new();
    book::each(&whole, &mut |name, _| names.push(name.to_owned()));
    assert_eq!(names, ["__a", "c"]);
    let many: Vec<String> = (0..1200).map(|i| format!(r#"{{"name":"t{i}","inputSchema":{{}}}}"#)).collect();
    names.clear();
    book::each(&page(&format!("{{\"tools\":[{}]}}", many.join(","))), &mut |name, _| names.push(name.to_owned()));
    assert_eq!(names.len(), 1000);
    let big = format!(r#"{{"tools":[{{"name":"big","inputSchema":{{"d":"{}"}}}},{{"name":"ok","inputSchema":{{}}}}]}}"#, "x".repeat(70_000));
    assert!(page(&big).len() < 200);
}

/// 事件流不管怎么断开、用哪一种换行，认出来的都一样。
#[test]
fn an_event_stream_is_read_however_it_is_cut() {
    let of = |text: &str, step: usize, end: bool| {
        let (mut e, mut got) = (net::Events::default(), Vec::new());
        text.as_bytes().chunks(step).for_each(|c| e.feed(c, &mut got));
        if end {
            e.end(&mut got);
        }
        assert!(!e.over);
        got.into_iter().map(|g| (g.event, g.data)).collect::<Vec<_>>()
    };
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    let text = ": 注释\n\nid: 1\ndata:\n\nevent: endpoint\ndata: /a?b\nretry: 5\n\ndata:{\"一\":\ndata:  \"😀\"}\nother\n\n\ndata: x\n\n";
    let want = [pair("endpoint", "/a?b"), pair("", "{\"一\":\n \"😀\"}"), pair("", "x")];
    for nl in ["\n", "\r\n", "\r"] {
        for step in 1..40 {
            assert_eq!(of(&text.replace('\n', nl), step, true), want, "{nl:?} {step}");
        }
    }
    // 几种换行混着用的，一行也不少。
    let mixed = "data: {\r\ndata: 1\rdata: 2\ndata: 3\r\n\rdata: x\ndata: y\r\r";
    for step in 1..40 {
        assert_eq!(of(mixed, step, false), [pair("", "{\n1\n2\n3"), pair("", "x\ny")], "{step}");
    }
    // 没有空行收尾的，正文完了才算；一份 JSON 的里面有换行也是一件。
    assert_eq!(of("data: 一", 2, false), []);
    assert_eq!(of("data: 一", 2, true), [pair("", "一")]);
    assert_eq!(of(" \n{\"a\":\n[1]}\n", 3, true), [pair("", "{\"a\":\n[1]}\n")]);
    assert_eq!(of("\u{feff}data: x\n\n", 1, true), [pair("", "x")]);
    // 恰好到上限的收得下，多一个字节的不要，也不留着。
    for (n, over) in [(LINE, false), (LINE + 1, true)] {
        let (mut e, mut got) = (net::Events::default(), Vec::new());
        e.feed(b"[", &mut got);
        e.feed(&vec![b' '; n - 1], &mut got);
        e.end(&mut got);
        assert_eq!((e.over, got.len()), (over, !over as usize));
    }
}

/// 参数抄进请求头：规范 2026-07-28 的 “Custom Headers from Tool Parameters” 里的几条。
#[test]
fn marked_parameters_become_headers_and_a_wrong_mark_drops_the_tool() {
    let good = r#"{"type":"object","properties":{"region":{"type":"string","x-mcp-header":"Region"},"n":{"type":"integer","x-mcp-header":"N"},"深":{"type":"object","properties":{"on":{"type":"boolean","x-mcp-header":"On"}}},"x-mcp-header":{"type":"string"}},"default":{"x-mcp-header":1}}"#;
    let mirror = |args: &str| net::mirror(json::root(good).unwrap(), args);
    assert_eq!(mirror(r#"{"region":"us-west1","n":42.0,"深":{"on":true}}"#), "Mcp-Param-Region: us-west1\r\nMcp-Param-N: 42\r\nMcp-Param-On: true\r\n");
    assert_eq!(mirror(r#"{"region":"a\r\nX: 1","n":-7,"\u6df1":{"on":false}}"#), "Mcp-Param-Region: =?base64?YQ0KWDogMQ==?=\r\nMcp-Param-N: -7\r\nMcp-Param-On: false\r\n");
    assert_eq!(mirror(r#"{"region":null,"深":5}"#), "");
    for (val, want) in [("Hello, 世界", "=?base64?SGVsbG8sIOS4lueVjA==?="), (" padded ", "=?base64?IHBhZGRlZCA=?="), ("=?base64?x?=", "=?base64?PT9iYXNlNjQ/eD89?="), ("a\tb", "a\tb"), ("", "")] {
        assert_eq!(net::header("H", val), format!("H: {want}\r\n"));
    }
    for bad in [
        r#"{"properties":{"a":{"type":"object","x-mcp-header":"A"}}}"#,
        r#"{"properties":{"a":{"type":"number","x-mcp-header":"A"}}}"#,
        r#"{"properties":{"a":{"type":"string","x-mcp-header":"A"},"b":{"type":"string","x-mcp-header":"a"}}}"#,
        r#"{"properties":{"a":{"type":"array","items":{"type":"string","x-mcp-header":"A"}}}}"#,
        r#"{"anyOf":[{"properties":{"a":{"type":"string","x-mcp-header":"A"}}}]}"#,
        r#"{"properties":{"a":{"type":"string","x-mcp-header":"坏 名"}}}"#,
        r#"{"properties":{"a":{"type":"string","x-mcp-header":""}}}"#,
        r#"{"properties":{"a":{"type":"string","x-mcp-header":5}}}"#,
    ] {
        assert!(net::marks(json::root(bad).unwrap()).is_err(), "{bad}");
    }
}

/// 旧式的事件流说往哪里发：只认同一台主机的，不然令牌会交给别人。
#[test]
fn an_endpoint_on_another_host_is_refused() {
    let to = |base: &str, given: &str| {
        let mut net = net::Net::new(1, base, "Authorization: Bearer sk-1234\r\nX-A: abcd\r\n".into(), true, false);
        net.point(given).then_some(net.to)
    };
    let base = "https://Example.com:444/a/sse?key=k";
    for (given, want) in [("/say?s=1", "https://Example.com:444/say?s=1"), ("say", "https://Example.com:444/a/say"), ("?s=1", "https://Example.com:444/a/sse?s=1"), ("https://example.com:444/x", "https://example.com:444/x"), ("//example.com:444/x", "https://example.com:444/x"), (" /b\n", "https://Example.com:444/b")] {
        assert_eq!(to(base, given).as_deref(), Some(want), "{given}");
    }
    for given in ["", "https://evil.com:444/x", "http://example.com:444/x", "https://example.com/x", "//evil.com:444/", "/a b", "/a\r\nX: 1", "ftp://example.com:444/", "https://u:p@example.com:444/", "javascript:1"] {
        assert_eq!(to(base, given), None, "{given:?}");
    }
    assert_eq!(to("http://a", "x").as_deref(), Some("http://a/x"));
    for (base, given, want) in [("http://a", "?s=1", "http://a/?s=1"), ("http://a/", "?s=1", "http://a/?s=1"), ("http://a/b/", "c/?s=1", "http://a/b/c/?s=1"), ("http://a/b/", "?s=1", "http://a/b/?s=1"), ("http://a/sse", "/messages/?s=1", "http://a/messages/?s=1")] {
        assert_eq!(to(base, given).as_deref(), Some(want), "{base} {given}");
    }
}

/// 登录的几样小东西：表头里的参数、网址归谁、说明在哪里。
#[test]
fn what_a_server_says_about_logging_in_is_read_strictly() {
    use super::oauth::{belongs, code, fields, form, known, param, safe};
    let head = r#"Basic realm="scope=no", Bearer error="invalid_token", error_description="a \"b\", scope=x", scope = "mcp read" , resource_metadata=https://h/x"#;
    assert_eq!([param(head, "scope"), param(head, "SCOPE"), param(head, "resource_metadata"), param(head, "realm"), param(head, "error_description")], ["mcp read", "mcp read", "https://h/x", "", "a \"b\", scope=x"]);
    for odd in ["", ",", "=", "Bearer", "Bearer scope", "Bearer scope=\"没有完😀", "Bearer =x", "Bearer a=\"\\", "a=b=c,,=\""] {
        assert!(param(odd, "none").is_empty(), "{odd}");
    }
    let name = "oauth-protected-resource";
    assert_eq!([known("https://h/a/b?k=1", name), known("https://h:8/", name)], ["https://h/.well-known/oauth-protected-resource/a/b", "https://h:8/.well-known/oauth-protected-resource"]);
    let url = "https://h/one/mcp?key=k";
    for (resource, from, good) in [
        ("https://h/one/mcp?key=k", "https://elsewhere/x", true),
        ("https://H/one/mcp", "https://h/x", true),
        ("https://h", "https://h/.well-known/oauth-protected-resource", true),
        ("https://h/one", "https://h/.well-known/oauth-protected-resource/one", true),
        // 写着上一级，却不是从上一级自己的地方取来的。
        ("https://h", "https://h/.well-known/oauth-protected-resource/one/mcp", false),
        ("https://h/on", "https://h/.well-known/oauth-protected-resource/on", false),
        ("https://h/two/mcp", "https://h/.well-known/oauth-protected-resource/two/mcp", false),
        ("https://h/one/mcp?key=other", "https://h/x", false),
        ("http://h/one/mcp", "https://h/x", false),
        ("https://h.evil/one/mcp", "https://h/x", false),
        ("", "https://h/x", false),
    ] {
        assert_eq!(belongs(resource, url, from), good, "{resource} {from}");
    }
    for (url, local, good) in [("https://h/a", false, true), ("http://h/a", true, false), ("http://127.0.0.1:1/a", true, true), ("http://[::1]:1/a", true, true), ("http://localhost/a", true, true), ("http://127.0.0.1/a", false, false),
        ("http://127.0.0.1.evil/a", true, false), ("https://h/a\u{1b}[2J", false, false), ("https://h/\u{202e}a", false, false), ("https://h/a#b", false, false), ("https://u@h/a", false, false), ("javascript:alert(1)", true, false), ("file:///etc/passwd", true, false), ("https://h/a b", false, false), ("", true, false)]
    {
        assert_eq!(safe(url, local), good, "{url}");
    }
    let odd = "a+b &=%/?#é😀~";
    assert_eq!(fields(&form(&[("x", odd), ("none", ""), ("y", "1")])), [("x".to_string(), odd.to_string()), ("y".into(), "1".into())]);
    assert_eq!(code("~a b"), "~a%20b");
    assert_eq!(fields("a=1+2&b&c=%zz%4&&d=%E5"), [("a", "1 2"), ("b", ""), ("c", "%zz%4"), ("d", "\u{fffd}")].map(|(k, v)| (k.to_string(), v.to_string())));
    // RFC 7636 附录 B。
    if let Some(got) = super::oauth::challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk") {
        assert_eq!(got, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }
}

/// 存下来的读回来一样；给的令牌不对的不收；没有新的续期令牌的照原来的；报错里不带令牌。
#[test]
fn logins_are_kept_as_they_were_given() {
    use super::oauth::{Client, Login, fill_in, read, save};
    let dir = std::env::temp_dir().join(format!("mcp-login-{}", std::process::id()));
    let file = dir.join("mcp/login.json");
    std::fs::create_dir_all(&dir).unwrap();
    let mut l = Login { name: "a".into(), url: "https://h/m?k=\"引号\\".into(), client: Client { id: "i".into(), ..Client::default() }, refresh: "old-refresh".into(), scope: "x".into(), ..Login::default() };
    fill_in(&mut l, r#"{"access_token":"new-access","token_type":"Bearer","expires_in":"60"}"#, &[]).unwrap();
    assert_eq!((&*l.access, &*l.refresh, &*l.scope, l.until.len()), ("new-access", "old-refresh", "x", 13));
    save(&file, &mut |all| all.push(l.clone())).unwrap();
    save(&file, &mut |all| all.push(Login { name: "b".into(), until: "1".into(), ..Login::default() })).unwrap();
    let back = read(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(back.iter().map(|l| (&*l.name, &*l.url, &*l.access, l.stale())).collect::<Vec<_>>(), [("a", "https://h/m?k=\"引号\\", "new-access", false), ("b", "", "", true)]);
    save(&file, &mut |all| all.clear()).unwrap();
    assert!(read(&std::fs::read_to_string(&file).unwrap()).unwrap().is_empty());
    // 读不懂的，不当成一个也没有写回去。
    for odd in ["[]", "{", "{\"logins\":{}}", "{\"logins\":[{\"name\":\"别的😀\"}]", "\0\0"] {
        std::fs::write(&file, odd).unwrap();
        assert!(read(odd).is_none() && save(&file, &mut |all| all.push(l.clone())).unwrap_err().contains("login.json"), "{odd}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), odd);
    }
    // 空的是一个也没有。
    std::fs::write(&file, "").unwrap();
    save(&file, &mut |all| all.push(l.clone())).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    for bad in ["", "[]", "<html>", r#"{"access_token":"a b","token_type":"bearer"}"#, r#"{"access_token":"x\ny","token_type":"bearer"}"#, r#"{"access_token":"x","token_type":"mac"}"#, r#"{"access_token":"x"}"#, r#"{"error":"no","error_description":"code s3cret/x"}"#, r#"{"error":"no","error_description":"code s3cret%2Fx"}"#] {
        let mut l = Login::default();
        let why = fill_in(&mut l, bad, &["s3cret/x"]).unwrap_err();
        assert!(l.access.is_empty() && !why.contains("s3cret") && !why.is_empty(), "{bad}: {why}");
    }
}
