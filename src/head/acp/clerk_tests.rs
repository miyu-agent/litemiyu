//! 电脑上改配置的请求转给配置程序：它在不在、是不是同一版，没了、闲了、我们没了各怎么办。属于 head 层。

use super::settings::no;
use super::*;

const SET: &str = "_litemiyu/settings/set";
const LIST: &str = "_litemiyu/settings/list";
const HELLO: &str = r#"{"protocolVersion":1,"clientCapabilities":{"_meta":{"litemiyu":{}}}}"#;
/// 配置程序起来以前先把编号接在 `pid` 后面。
const MARK: &str = "echo $$ >> \"${0%/*}/pids\"";

fn name(value: &str) -> String {
    format!("{{\"key\":\"profile.name\",\"value\":{value}}}")
}

/// 起过的几个的编号，照先后。
fn pids(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("pids")).unwrap_or_default().lines().map(str::to_owned).collect()
}

fn gone(pid: &str) {
    let pid = pid.parse().unwrap();
    wait("配置程序退出", || peek::state(pid).is_none());
}

/// 旁边放着这样一个配置程序，还没有握手。
fn beside(name: &str, fake: &Fake, first: &str, more: &str) -> Editor {
    let dir = test_dir(name);
    settle_in(&dir, &fake.url(), more);
    configurator(&dir, &format!("{MARK}\n{first}"));
    Editor::raw(&dir)
}

/// 握手，交回能力和用不了的原因。
fn greet(e: &mut Editor) -> (bool, String, String) {
    let line = e.call("initialize", HELLO).1;
    let ours = |k: &str| at(&line, &["result", "agentCapabilities", "_meta", "litemiyu", k]).to_owned();
    assert_eq!(ours("undo"), "1", "{line}");
    let sets = ours("settings") == "1";
    assert_eq!((ours("models") == "3", ours("skills") == "1", ours("tools") == "1", ours("presets").as_str()), (sets, sets, sets, if sets { "3" } else { "2" }), "{line}");
    let why = ours("settingsError");
    (sets, at(&why, &["reason"]).to_owned(), at(&why, &["message"]).to_owned())
}

/// 能力有哪几种，docs/接口.md 的表里一样多，值也一样；`settingsError` 只在用不了的时候有，`linux` 只在手机上有。
#[test]
fn every_ability_is_in_the_document_and_no_other() {
    let page = include_str!("../../../docs/接口.md");
    let table = page.split("### 能力表").nth(1).unwrap().split("###").next().unwrap();
    let mut said: Vec<(&str, &str)> = table.lines().filter_map(|l| l.strip_prefix("| `")?.split_once("` | ")).map(|(name, rest)| (name, rest.split(" | ").next().unwrap())).collect();
    let mut have = Vec::new();
    for missing in [false, true] {
        let fake = serve(|_, _| says("好😀"));
        let mut e = beside(if missing { "doc-none" } else { "doc-all" }, &fake, "", "");
        if missing {
            std::fs::remove_file(e.dir.join("mi-config")).unwrap();
        }
        let line = e.call("initialize", HELLO).1;
        crate::base::json::get(&line, &["result", "agentCapabilities", "_meta", "litemiyu"]).unwrap().fields(&mut |k, v| have.push((k.trim_matches('"').to_owned(), if v.is_object() { "对象".into() } else { v.0.to_owned() })));
    }
    have.sort();
    have.dedup();
    said.sort();
    let mut lines: Vec<(&str, String)> = Vec::new();
    for (name, val) in &have {
        match lines.last_mut() {
            Some((last, all)) if last == name => *all += &format!(" 或 {val}"),
            _ => lines.push((name, val.clone())),
        }
    }
    lines.push(("linux", "1".into()));
    lines.sort();
    assert_eq!(said, lines.iter().map(|(n, v)| (*n, v.as_str())).collect::<Vec<_>>());
}

/// 不在的、和主程序不同版的、不认得 `--rpc` 的以前的配置程序：能力里不写，硬要问的答为什么；别的照常。后来装好了的当场用得上。
#[test]
fn one_that_cannot_be_used_is_named_and_the_rest_works() {
    let fake = serve(|_, _| says("好😀"));
    let other = format!("\"配置程序 mi-config 的版本应为 {}。如果刚刚更新过 mi，请重新启动程序；否则请重新安装\"", env!("CARGO_PKG_VERSION"));
    for (dir, first, reason) in [
        ("clerk-none", "", "\"config_missing\""),
        ("clerk-other", "echo '{\"version\":\"0.0.0-😀\"}'; read x <&1; exit 0", "\"config_version\""),
        ("clerk-old", "echo 不认得--rpc >&2; exit 2", "\"config_version\""),
    ] {
        let mut e = beside(dir, &fake, first, "");
        if first.is_empty() {
            std::fs::remove_file(e.dir.join("mi-config")).unwrap();
        }
        let (sets, why, said) = greet(&mut e);
        assert_eq!((sets, why.as_str()), (false, reason));
        assert!(if first.is_empty() { said.contains(e.dir.to_str().unwrap()) } else { said == other }, "{said}");
        assert!(e.told().contains(said.trim_matches('"')), "{}", e.told());
        let was = std::fs::read_to_string(e.dir.join("home/config/config.toml")).unwrap();
        for method in [SET, "_litemiyu/prompt/get", "_litemiyu/providers/list", "_litemiyu/models/default", "_litemiyu/presets/get", "_litemiyu/skills/list", "_litemiyu/tools/set"] {
            let line = e.get(method, &name_of(method));
            assert_eq!((code(&line), at(&line, &["error", "message"]), no(&line).2), ("-32603", &*said, reason.trim_matches('"')), "{method} {line}");
        }
        assert_eq!(code(&e.get("_litemiyu/别的/list", "{}")), "-32601");
        let id = e.open();
        let n = e.say(&id, "你好");
        assert_eq!(at(&e.until(n).1, &["result", "stopReason"]), "\"end_turn\"");
        assert_eq!(e.holds("config.toml"), was);
        configurator(&e.dir, "");
        assert_eq!(at(&e.get(SET, &name("\"甲😀\"")), &["result", "value"]), "\"甲😀\"");
        assert!(greet(&mut e).0);
    }
}

fn name_of(method: &str) -> String {
    if method == SET { name("\"甲\"") } else { "{}".into() }
}

/// 没有说要的：不起它，问了也不认得。
#[test]
fn nobody_who_did_not_ask_starts_it() {
    let fake = serve(|_, _| says("好"));
    let mut e = beside("clerk-plain", &fake, "", "");
    for hello in [r#"{"protocolVersion":1}"#, r#"{"protocolVersion":1,"clientCapabilities":{"_meta":{"litemiyu":1,"别的":{}}}}"#] {
        let line = e.call("initialize", hello).1;
        assert_eq!(at(&line, &["result", "agentCapabilities", "_meta", "litemiyu", "settings"]), "", "{line}");
        assert_eq!(code(&e.get(LIST, "{}")), "-32601");
    }
    e.open();
    assert_eq!(pids(&e.dir), [""; 0]);
}

/// 半路没了：正在办的那一件答不行，后面的重新起一个接着办；什么都不会不答。
#[test]
fn one_that_dies_fails_its_request_and_the_next_gets_another() {
    let fake = serve(|_, _| says("好"));
    let first = format!("cd \"${{0%/*}}\"; [ -e die ] && {{ echo '{{\"version\":\"{}\"}}'; read x <&1; rm die; exit 9; }}", env!("CARGO_PKG_VERSION"));
    let mut e = beside("clerk-dies", &fake, &first, "");
    std::fs::write(e.dir.join("die"), "").unwrap();
    assert!(greet(&mut e).0);
    let (a, b, c) = (e.ask(SET, &name("\"甲\"")), e.ask(SET, &name("\"乙😀\"")), e.ask(LIST, "{}"));
    let line = e.next();
    assert_eq!((at(&line, &["id"]), code(&line), no(&line).2), (&*a.to_string(), "-32603", "config_stopped"), "{line}");
    assert_eq!(at(&line, &["error", "message"]), "\"配置程序意外停止，修改可能没有保存，请重试\"");
    assert_eq!(at(&e.next(), &["id"]), b.to_string());
    let line = e.next();
    assert_eq!(at(&line, &["id"]), c.to_string());
    assert!(line.contains("乙😀"), "{line}");
    // 闲着的时候被结束的，下一件不受影响。
    let last = pids(&e.dir);
    assert_eq!(last.len(), 2);
    // 号是从文件里读来的：是这里起的那一个才结束它。同时在跑的另一份测试命令行一样，目录不一样。
    let pid: u32 = last[1].parse().unwrap();
    let ([args, env], home) = (peek::words(pid), format!("MI_AGENT_HOME={}", e.dir.join("home").display()));
    assert!(pid > 1 && args.iter().any(|a| a.ends_with("::as_the_configurator")) && env.contains(&home), "{pid} {args:?}");
    assert!(Command::new("kill").args(["-9", &last[1]]).status().unwrap().success());
    gone(&last[1]);
    assert_eq!(at(&e.get(SET, &name("\"丙\"")), &["result", "value"]), "\"丙\"");
    assert_eq!(pids(&e.dir).len(), 3);
}

/// 一报完版本就没了的（装坏了）：一件一件都答不行，每一件至多另起一次，不会起个没完。
#[test]
fn one_that_always_dies_is_started_at_most_once_for_each_request() {
    let fake = serve(|_, _| says("好"));
    let first = format!("echo '{{\"version\":\"{}\"}}'; exit 0", env!("CARGO_PKG_VERSION"));
    let mut e = beside("clerk-short", &fake, &first, "");
    greet(&mut e);
    wait("握手时起的那一个", || !pids(&e.dir).is_empty());
    let all = [e.ask(SET, &name("\"甲\"")), e.ask(SET, &name("\"乙😀\"")), e.ask(LIST, "{}")];
    for n in all {
        let line = e.next();
        assert_eq!((at(&line, &["id"]), code(&line), no(&line).2), (&*n.to_string(), "-32603", "config_stopped"), "{line}");
    }
    // 没有事了就不再起：等一会儿也还是这么多。
    std::thread::sleep(Duration::from_millis(300));
    let n = pids(&e.dir).len();
    assert!(n <= 1 + 3, "起了 {n} 次");
    e.open();
}

/// 至多一个，闲够了退出，再要的时候另起；正在上网取东西的不算闲。
#[test]
fn an_idle_one_leaves_and_there_is_never_more_than_one() {
    let fake = serve(|_, _| says("好"));
    let mut e = beside("clerk-idle", &fake, "", "[acp]\nconfig_idle_s = 1\n");
    assert!(greet(&mut e).0);
    for i in 0..20 {
        e.get(SET, &name(&format!("\"第{i}个\"")));
    }
    let one = pids(&e.dir);
    assert_eq!(one.len(), 1);
    gone(&one[0]);
    super::providers::plays(&e.dir, "sleep 2.5; printf '甲😀\\tfakevendor\\tFAKE_KEY\\n'");
    let line = e.get("_litemiyu/providers/catalog", "{}");
    assert!(line.contains("甲😀"), "{line}");
    let two = pids(&e.dir);
    assert_eq!(two.len(), 2);
    gone(&two[1]);
}

/// 我们不管怎么没的，它都跟着走；正在办的写完。
#[test]
fn it_leaves_with_us() {
    let fake = serve(|_, _| says("好"));
    for (name, kill) in [("clerk-kill", true), ("clerk-end", false)] {
        let mut e = beside(name, &fake, "", "");
        assert!(greet(&mut e).0);
        e.get(LIST, "{}");
        if kill {
            e.child.kill().unwrap();
            e.child.wait().unwrap();
        } else {
            e.to = None;
            assert_eq!(e.left(), Some(0));
        }
        gone(&pids(&e.dir)[0]);
    }
}

/// 改了以后紧跟着的几句都看得到新的，照先后答；很长的一段也过得去。
#[test]
fn requests_are_answered_in_order_and_long_ones_pass() {
    let fake = serve(|_, _| says("好"));
    let mut e = beside("clerk-order", &fake, "", "");
    let hello = e.ask("initialize", HELLO);
    let long = "长长的一段😀\n".repeat(20_000);
    let set = e.ask("_litemiyu/prompt/set", &format!("{{\"text\":{}}}", quoted(&long)));
    let get = e.ask("_litemiyu/prompt/get", "{}");
    let work = quoted(&e.work());
    let new = e.ask("session/new", &format!("{{\"cwd\":{work},\"mcpServers\":[]}}"));
    let list = e.ask(LIST, "{}");
    let mut seen = Vec::new();
    while seen.len() < 5 {
        let line = e.next();
        let id = at(&line, &["id"]);
        if id.is_empty() {
            continue;
        }
        assert_eq!(code(&line), "", "{}", line.chars().take(300).collect::<String>());
        if id == get.to_string() {
            assert!(line.contains(quoted(long.trim_end()).trim_matches('"')));
        }
        seen.push(id.to_owned());
    }
    assert_eq!(seen, [hello, set, get, new, list].map(|n| n.to_string()));
    assert_eq!(pids(&e.dir).len(), 1);
}

/// 配置程序一直不回答：紧接着的停止照样马上停下这一轮；后面的请求仍然等它，先后不变。
#[test]
fn stopping_a_turn_does_not_wait_for_a_stuck_one() {
    let fake = serve_held(|| std::thread::sleep(Duration::from_secs(20)), |_, _| half(r#"{"content":"说到一半😀"}"#));
    let first = format!("cd \"${{0%/*}}\"; [ -e hang ] && {{ echo '{{\"version\":\"{}\"}}'; read x <&1; until [ -e go ]; do sleep 0.02; done; rm hang; exit 9; }}", env!("CARGO_PKG_VERSION"));
    let mut e = beside("clerk-stuck", &fake, &first, "");
    std::fs::write(e.dir.join("hang"), "").unwrap();
    assert!(greet(&mut e).0);
    let id = e.open();
    let turn = e.say(&id, "你好");
    e.through("说到一半😀");
    let list = e.ask(LIST, "{}");
    e.send(format!("{{\"method\":\"session/cancel\",\"params\":{{\"sessionId\":{id}}}}}\n").as_bytes());
    let after = e.ask("session/list", "{}");
    // 配置程序还停着，先答的是停下的这一轮。
    assert_eq!(at(&e.until(turn).1, &["result", "stopReason"]), "\"cancelled\"");
    std::fs::write(e.dir.join("go"), "").unwrap();
    let mut seen = Vec::new();
    while seen.len() < 2 {
        let line = e.next();
        if !at(&line, &["id"]).is_empty() {
            seen.push((at(&line, &["id"]).to_owned(), no(&line).2.to_owned()));
        }
    }
    assert_eq!(seen, [(list.to_string(), "config_stopped".to_owned()), (after.to_string(), String::new())]);
}

/// 密钥只从管道里走：两个程序的参数、环境里没有，标准错误、回答里也没有。
#[test]
fn a_key_travels_only_through_the_pipe() {
    const KEY: &str = "sk-clerk-not-real";
    let fake = serve(|_, _| says("好"));
    let mut e = beside("clerk-key", &fake, "", "");
    assert!(greet(&mut e).0);
    let mut said = String::new();
    for (id, want) in [("mine", ""), ("a/b", "-32602")] {
        let line = e.get("_litemiyu/providers/add", &format!("{{\"custom\":{{\"id\":\"{id}\",\"baseUrl\":\"http://127.0.0.1:1/v1\",\"driver\":\"openai-chat\",\"key\":\"{KEY}\"}}}}"));
        assert_eq!(code(&line), want, "{line}");
        said += &line;
    }
    said += &e.get("_litemiyu/providers/list", "{}");
    said += &e.told();
    for pid in [&pids(&e.dir)[0], &e.child.id().to_string()] {
        let [args, env] = peek::words(pid.parse().unwrap());
        assert!(args.iter().any(|a| a == "--exact") && env.iter().any(|a| a.starts_with("MI_AGENT_HOME=")), "{args:?} {env:?}");
        said += &[args, env].concat().join("\n");
    }
    assert!(!said.contains("sk-clerk"), "{said}");
    assert!(e.holds("secrets.toml").contains(KEY));
}
