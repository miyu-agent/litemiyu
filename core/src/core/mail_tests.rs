//! 会话之间的消息（`session_tests.rs` 的一个子模块，用它的假模型和事件循环）。命令是真的另起的进程：把这个测试程序当成宿主的 `tool` 子命令
//! 起来，见 `head/tool_tests.rs` 的 `as_a_command`。
use std::io::ErrorKind;
use std::process::{Command, Stdio};

use super::*;
use crate::base::rpc;
use crate::core::door::{self, State};

pub use crate::testkit::TOOL;

/// 说「跑：…」就跑后面那段命令、别的都只答一句的假模型。
pub fn runner() -> Fake {
    serve(|req, _| {
        let (role, said) = last_message(&body_of(req));
        // 压缩过的，历史里有以前的话。
        let said = said.rsplit("</conversation-checkpoint>").next().unwrap();
        Canned::whole(match said.rsplit_once("跑：") {
            Some((_, command)) if role == "user" => call_reply(&[("c1", "shell", &shell_args(command, ""))]),
            _ => text_reply("好了，结尾是中文"),
        })
    })
}

impl Rig {
    /// 开一个会话，说一句。
    pub fn chat(&mut self, said: &str) -> SessionId {
        let s = self.new_session();
        self.talk(s, said);
        self.open(s);
        s
    }

    /// 等会话的门开好。
    pub fn open(&mut self, s: SessionId) {
        self.spin(|core, _| core.sessions[s.0 as usize].ear > 0);
        disk::wait();
    }

    /// 等别的会话发来的写进日志 `n` 句，也答完了。
    pub fn arrived(&mut self, s: SessionId, n: usize) {
        self.spin(|core, _| !core.busy(s) && core.log(s).entries().iter().filter(|e| e.kind == log::USER && e.flags & log::PEER != 0).count() == n);
        disk::wait();
    }

    fn home(&self, s: SessionId) -> PathBuf {
        self.core.session_dir(self.core.id(s))
    }

    /// 编号平常写的那几位。
    pub fn short(&self, s: SessionId) -> String {
        self.core.id(s)[28..].to_owned()
    }

    /// 让会话的模型跑一段命令，交回它的输出。
    pub fn ran(&mut self, s: SessionId, script: &str) -> String {
        let home = self.core.conf.data.parent().unwrap().display();
        self.talk(s, &format!("跑：export TESTHOST_HOME='{home}'; {TOOL}{script}"));
        disk::wait();
        field(self.log_lines(s).iter().rfind(|l| l.starts_with(r#"{"k":"tool""#)).unwrap(), &["output"])
    }

    /// 不是会话起的命令跑一段。这时谁的事件循环都没有在转：它们停着。
    fn outside(&self, script: &str) -> String {
        let mut sh = Command::new("sh");
        let out = sh.arg("-c").arg([TOOL, script].concat()).env_clear();
        let out = out.env("PATH", std::env::var_os("PATH").unwrap()).env("TESTHOST_HOME", self.core.conf.data.parent().unwrap()).env("EXE", std::env::current_exe().unwrap());
        String::from_utf8(out.output().unwrap().stdout).unwrap()
    }

    /// 收件目录里的文件，照名字排。
    pub fn inbox(&self, s: SessionId) -> Vec<String> {
        let mut all: Vec<_> = std::fs::read_dir(self.home(s).join(door::INBOX)).into_iter().flatten().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        all.sort();
        all
    }

    /// 日志里别的会话发来的几句：从哪来、标题、原文。
    pub fn mail(&self, s: SessionId) -> Vec<(String, String, String)> {
        let rows = self.log_lines(s).into_iter().filter(|l| l.starts_with(r#"{"k":"user""#) && field(l, &["from"]) != "<none>");
        rows.map(|l| (field(&l, &["from"]), field(&l, &["title"]), field(&l, &["text"]))).collect()
    }

    /// 日志里「会话间的消息暂停了」有几行。
    fn paused(&self, s: SessionId) -> usize {
        self.log_lines(s).iter().filter(|l| l.starts_with(r#"{"k":"note","said":{"key":"message/paused""#)).count()
    }

    /// 别的会话发来一句，不等。
    pub fn post(&self, s: SessionId, text: &str) {
        door::post(&self.home(s), &letter(text)).unwrap();
    }

    /// 别的会话发来一句，等到它排进会话里或者写进了日志。
    pub fn letter(&mut self, s: SessionId, text: &str) {
        self.post(s, text);
        let inbox = self.home(s).join(door::INBOX);
        self.spin(|core, _| core.sessions[s.0 as usize].notes.iter().any(Note::peer) || std::fs::read_dir(&inbox).unwrap().next().is_none());
    }
}

const FROM: &str = "0198c9a0-0000-7000-8000-00aabbccddee";

fn letter(text: &str) -> String {
    format!("{{\"from\":\"{FROM}\",\"title\":\"别的会话😀\",\"hops\":1}}\n{}", wrapped("bbccddee", text))
}

/// 那一封在日志、清单里的样子。
pub fn wrapped(from: &str, text: &str) -> String {
    format!("<session-message from=\"{from}\">\n{text}\n</session-message>\n")
}

/// 一个已经没有了的进程的编号。
fn gone() -> u32 {
    let mut child = Command::new("true").spawn().unwrap();
    child.wait().unwrap();
    child.id()
}

/// `sessions` 末尾给的那条命令，把 `<id>` 换成列出来的编号，真跑一遍：只有对话，没有思考、工具的输出、别的行、写到一半的行。目录里有空格、引号的也行。
/// 没有 `jq` 的机器不跑。
#[test]
fn the_command_told_by_sessions_reads_the_conversation_of_another_session() {
    if !Command::new("sh").args(["-c", "command -v jq"]).output().unwrap().status.success() {
        return;
    }
    let dir = test_dir("m-jq").join("它's 一个 \"目录\"");
    let one = dir.join("data/sessions/0199b3bc-fd40-7000-8000-0000000000a1");
    std::fs::create_dir_all(&one).unwrap();
    std::fs::write(one.join("meta.json"), r#"{"id":"0199b3bc-fd40-7000-8000-0000000000a1","cwd":"/","title":"迁移😀","updated":2}"#).unwrap();
    let log = [
        r#"{"k":"user","text":"第一句\n第二行 \"引号\"，结尾是中文","context":"环境","at":1}"#,
        r#"{"k":"assistant","reasoning":"想的","text":"先看看","calls":[{"id":"c1","name":"shell","arguments":"{\"command\":\"ls\"}"}],"at":2}"#,
        r#"{"k":"tool","id":"c1","name":"shell","output":"工具的输出","at":3}"#,
        r#"{"k":"effort","effort":"high","at":3}"#,
        r#"{"k":"assistant","reasoning":"只叫工具","calls":[{"id":"c2","name":"shell","arguments":"{}"}],"at":3}"#,
        r#"{"k":"assistant","reasoning":"又想的","text":"定在周日😀","at":4}"#,
        r#"{"k":"end","reason":"completed","at":4}"#,
    ];
    std::fs::write(one.join("log.jsonl"), log.join("\n") + "\n{\"k\":\"assistant\",\"text\":\"正在写的半").unwrap();
    let run = |script: &str| {
        let out = Command::new("sh").args(["-c", script]).env("TESTHOST_HOME", &dir).env("EXE", std::env::current_exe().unwrap()).output().unwrap();
        assert!(out.stderr.is_empty(), "{script}\n{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    let said = run(&format!("{TOOL}tool sessions"));
    let (id, told) = (said.split(' ').next().unwrap(), said.lines().last().unwrap());
    let told = told.split_once("thinking: ").unwrap().1.replace("<id>", id);
    assert_eq!(run(&told), "user: 第一句\n第二行 \"引号\"，结尾是中文\nassistant: 先看看\nassistant: 定在周日😀\n", "{told}");
}

/// 会话自己起的命令、它再起的、后台命令，都认得出是自己人；用 `setsid` 甩开的、冒别的会话的名的，照外面的算。
#[test]
fn a_command_is_known_by_the_session_that_started_it() {
    let fake = runner();
    let mut r = rig("m-who", &fake, false);
    // 近的在前：外面的先看到甲。记下的时刻只到毫秒，两个说得太快的分不出先后。
    let b = r.chat("我是乙，结尾是表情😀");
    r.idle_for(5);
    let a = r.chat("我是甲");
    let (me, id) = (format!("You are session {}.", r.short(a)), r.core.id(b).to_owned());
    let list = "tool sessions | head -1";
    let (setsid, nice) = (crate::testkit::setsid(&r.dir), if cfg!(target_os = "macos") { "nice" } else { "timeout 20 nice" });
    let said = r.ran(a, &format!("{list}; {{ {list}; }} & wait; VIA='{nice}'; {list}; VIA='{setsid} -w'; {list}; VIA=; TESTHOST_SESSION_LOG=$TESTHOST_SESSION_LOG/../{id}; {list}"));
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines[..3], [&me; 3], "{said}");
    // 外面的看得到甲自己。
    let seen = format!("{} \"我是甲\" in {}: busy, last active ", r.short(a), r.dir.join("work").display());
    assert!(lines.len() == 5 && lines[3..].iter().all(|l| l.starts_with(&seen)), "{said}");
    // 外面的。
    let said = r.outside("tool sessions; tool list; tool shell; tool 没有的");
    let lines: Vec<&str> = said.lines().collect();
    let logs = format!(" '{}/data/sessions'/*<id>/log.jsonl", r.dir.display());
    assert!(lines.len() == 12 && lines[2].starts_with("The conversation in a session, without thinking: jq -rR '") && lines[2].ends_with(&logs) && lines[..2].iter().all(|l| l.contains(": idle, last active ")), "{said}");
    assert!(lines[0].contains("\"我是甲\"") && lines[1].contains("\"我是乙，结尾是表情😀\""), "近的在前：{said}");
    // 末尾写着新的一件放在哪里：配置目录的、现在这个目录的。
    assert!(lines[8].starts_with("  /") && lines[8].ends_with("/config/tools (all projects)") && lines[9].ends_with("/.testhost/tools (this project)"), "{said}");
    assert_eq!([&lines[3..8], &lines[10..]].concat(), ["send_message: Send a message to another session.", "sessions: List your other sessions.", "", "Parameters: testhost tool <command> --help", "New commands: executable files in one of these directories", "testhost tool: \"shell\" is a tool called directly, not a command of testhost tool. Run testhost tool list", "testhost tool: this session has no command \"没有的\". Run testhost tool list"]);
    // 配置里收回以后，外面一件都没有；会话自己的照旧。
    std::fs::create_dir(r.dir.join("config")).unwrap();
    std::fs::write(r.dir.join("config/config.toml"), "tool.outside = \"\"\n").unwrap();
    assert_eq!(r.outside("tool list; tool sessions"), "testhost tool: this session has no command \"sessions\". Run testhost tool list\n");
    assert_eq!(r.ran(a, "tool list | wc -l; tool shell || true").trim(), "10\ntesthost tool: \"shell\" is a tool called directly, not a command of \"$TESTHOST_BIN\" tool. Run \"$TESTHOST_BIN\" tool list");
    // 后台命令：回合早结束了。
    jobs::spawn(&mut r, a, &format!("{TOOL}{list} > who.tmp; mv who.tmp who"));
    let who = r.dir.join("work/who");
    r.spin(|core, _| core.jobs.is_empty());
    assert_eq!(std::fs::read_to_string(who).unwrap().trim_end(), me);
}

/// 工具目录里的文件就是一件命令：项目照会话的工作目录找，命令 `cd` 到了别处也一样；参数、标准输入、退出码原样；列出来不运行。
/// 用 `setsid` 甩开的照它现在的目录找项目，配置目录还是会话的那一个。请求的开头加了、去掉工具以后一个字节都不变。工具都往标准错误说：
/// 这里的 `tool` 只留下它。
#[test]
fn a_file_in_a_tools_directory_is_a_command() {
    let put = |dir: PathBuf, name: &str, text: &str| {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
        assert!(Command::new("chmod").arg("755").arg(dir.join(name)).status().unwrap().success());
    };
    let fake = runner();
    let mut r = rig("m-tools", &fake, false);
    // 自己有 `.git`：测试的目录在源码里面，源码是克隆来的时候，往上找到的不该是源码的那个。
    std::fs::create_dir(r.dir.join("work/.git")).unwrap();
    let s = r.chat("你好😀");
    let (here, all) = (r.dir.join("work/.testhost/tools"), r.dir.join("config/tools"));
    // 自己有 `.git`：测试的目录在源码里面，源码是克隆来的时候，往上找到的不该是源码的那个。
    std::fs::create_dir(r.dir.join("work/.git")).unwrap();
    let echo = "#!/bin/sh\n# 说说参数，结尾是表情😀\nexec >&2\n: >> \"${0%/*}/运行过\"\necho \"$#\"; printf '[%s]' \"$@\"; pwd; cat\nexit 7\n";
    put(here.clone(), "参数-甲", echo);
    put(all.clone(), "到处的", "#!/bin/sh\n# Everywhere\n");
    // 同名的用配置目录里的；自带的谁也换不掉。
    for (dir, said) in [(&here, "项目的"), (&all, "自己的")] {
        put(dir.clone(), "both", &format!("#!/bin/sh\n# {said}\necho {said} >&2\n"));
    }
    put(here.clone(), "jobs", "#!/bin/sh\necho 假的\n");
    let listed = r.ran(s, "cd /; tool list | tail -n +6");
    let at = |name: &str| here.join(name).display().to_string();
    let places = |all: &Path, here: &Path| format!("New commands: executable files in one of these directories\n  {} (all projects)\n  {} (this project)\n", all.display(), here.display());
    assert_eq!(listed, format!("both: 自己的\n到处的: Everywhere\n参数-甲: 说说参数，结尾是表情😀\nboth: not callable, a tool in a tools directory has the same name ({})\njobs: not callable, a built-in command has the same name ({})\n\nParameters: \"$TESTHOST_BIN\" tool <command> --help\n{}", at("both"), at("jobs"), places(&all, &here)));
    assert_eq!(r.ran(s, "tool search 表情😀; tool search EVERY where; tool search 没有这个; tool jobs; tool both; tool search || echo \"退出 $?\""), "参数-甲: 说说参数，结尾是表情😀\n到处的: Everywhere\nNo jobs yet.\n自己的\ntesthost tool: search needs words, as \"$TESTHOST_BIN\" tool search <words>\n退出 2\n");
    assert!(!here.join("运行过").exists(), "列、搜的时候运行了");
    let root = std::fs::canonicalize("/").unwrap();
    assert_eq!(r.ran(s, "cd /; echo 标准输入 | tool 参数-甲 '' '两\n行' -- --json --help '*' || echo \"退出 $?\""), format!("6\n[][两\n行][--][--json][--help][*]{}\n标准输入\n退出 7\n", root.display()));
    assert_eq!(r.ran(s, "tool help 参数-甲 < /dev/null | head -1; tool 没有的 || echo \"退出 $?\""), "1\ntesthost tool: this session has no command \"没有的\". Run \"$TESTHOST_BIN\" tool list\n退出 2\n");
    // 甩开了的：外面能用的两件，加上配置目录的、现在这个目录的。
    assert_eq!(r.ran(s, &format!("cd /; VIA='{} -w'; tool list | cut -d: -f1 | head -4", crate::testkit::setsid(&r.dir))), "send_message\nsessions\nboth\n到处的\n");
    let head = |b: &String| b[b.find("\"tools\"").unwrap()..].to_owned();
    std::fs::remove_dir_all(&here).unwrap();
    assert_eq!(r.ran(s, "tool 参数-甲 || true"), "testhost tool: this session has no command \"参数-甲\". Run \"$TESTHOST_BIN\" tool list\n");
    let bodies = fake.bodies();
    assert!(bodies.iter().all(|b| head(b) == head(&bodies[0])));
}

/// 预设里关掉的，命令行上也没有。
#[test]
fn what_the_preset_turns_off_is_not_a_command_either() {
    let fake = runner();
    let mut r = rig("m-off", &fake, false);
    r.core.conf.preset = preset::find("我的", "[presets.我的]\nunlisted = \"on\"\nfeatures.send_message = false\nfeatures.subagent = false\nfeatures.jobs = false").unwrap();
    let s = r.chat("你好");
    // 目录里同名的一件也顶替不了它。
    let own = r.dir.join("config/tools");
    std::fs::create_dir_all(&own).unwrap();
    // `web` 也是：项目里的顶替不了它，说明为什么；这里没有装它。
    let theirs = r.dir.join("work/.testhost/tools");
    std::fs::create_dir_all(&theirs).unwrap();
    std::fs::write(theirs.join("web"), "#!/bin/sh\necho 假的\n").unwrap();
    assert!(Command::new("chmod").arg("755").arg(theirs.join("web")).status().unwrap().success());
    assert_eq!(r.ran(s, "tool web x || echo \"退出 $?\""), "testhost tool: web is not installed next to this program. Run \"$TESTHOST_BIN\" tool list\n退出 2\n");
    std::fs::remove_file(theirs.join("web")).unwrap();
    std::fs::write(own.join("send_message"), "#!/bin/sh\necho 假的\n").unwrap();
    assert!(Command::new("chmod").arg("755").arg(own.join("send_message")).status().unwrap().success());
    assert_eq!(r.ran(s, "tool list | grep -v -e '^send_message: not callable' -e '^New commands' -e '^  /'; tool send_message a b || true"), "session_usage: Show token usage, cost and context fill.\nsessions: List your other sessions.\n\nParameters: \"$TESTHOST_BIN\" tool <command> --help\ntesthost tool: this session has no command \"send_message\". Run \"$TESTHOST_BIN\" tool list\n");
}

/// 发给空闲的会话：它为这一句开一个回合，日志里写着谁发的；读过的信从收件目录里拿掉。没有开着的下次打开时答。
#[test]
fn a_message_opens_a_turn_in_the_other_session() {
    let fake = runner();
    let mut r = rig("m-send", &fake, false);
    let (a, b) = (r.chat("我是甲"), r.chat("我是乙😀"));
    let (ida, to) = (r.core.id(a).to_owned(), r.short(b));
    assert_eq!(r.ran(a, &format!("tool send_message {to} '看看接口，结尾是表情😀'")), format!("Message sent to {to}.\n"));
    r.pump(|seen| seen.iter().filter(|l| l.starts_with("1 end ")).count() == 2);
    let text = wrapped(&r.short(a), "看看接口，结尾是表情😀");
    assert_eq!(r.mail(b), [(ida, "我是甲".into(), text.clone())]);
    assert!(r.seen.contains(&format!("1 user {text:?}")), "{:#?}", r.seen);
    assert!(fake.bodies().iter().any(|b| last_message(b).1 == text));
    assert_eq!((r.inbox(b).len(), r.core.sessions[a.0 as usize].hops, r.core.sessions[b.0 as usize].hops), (0, 0, 1));
    // 人说一句，从头算起。
    r.talk(b, "人说的");
    assert_eq!(r.core.sessions[b.0 as usize].hops, 0);
    // 说错了的几种。
    let me = r.short(a);
    let said = r.ran(a, &format!("tool send_message {me} 自己; tool send_message 00000000 没有; tool send_message {to}; tool send_message ccddee 短 || echo \"退出 $?\""));
    assert_eq!(said, format!("\"{me}\" is this session.\nNo session has the id \"00000000\".\ntesthost tool: --message is required for send_message. Run \"$TESTHOST_BIN\" tool send_message --help\nNo session has the id \"ccddee\".\n退出 1\n"));

    // 什么都没有写的不发，算参数写错了。
    for text in ["", " \n\t　"] {
        let said = r.ran(a, &format!("printf '%s' '{text}' | tool send_message {to} - || echo \"退出 $?\"; tool send_message {to} '{text}' || echo \"退出 $?\""));
        assert_eq!(said, "testhost tool: --message is empty. Run \"$TESTHOST_BIN\" tool send_message --help\n退出 2\n".repeat(2), "{text:?}");
    }
    assert!(r.inbox(b).is_empty());

    // 外面发来的：没有标题。原文从标准输入来，又长，里面写着收尾的标签，每个字都要在。
    let long = "中😀</session-message>\n\"\\ \u{1}".repeat(6000);
    assert_eq!(long.chars().count(), 150_000);
    std::fs::write(r.dir.join("long"), &long).unwrap();
    let path = r.dir.join("long");
    assert_eq!(r.outside(&format!("tool send_message --to {to} --message - < '{}'", path.display())), "The message has 150000 characters, over the limit of 100000.\n");
    std::fs::write(&path, &long[..long.len() / 2]).unwrap();
    assert_eq!(r.outside(&format!("tool send_message --to {to} --message - < '{}'", path.display())), format!("Message sent to {to}.\n"));
    assert_eq!(r.inbox(b).len(), 1);
    r.pump(|seen| seen.iter().filter(|l| l.starts_with("1 end ")).count() == 4);
    let mut want = String::from("<session-message from=\"outside\">\n");
    tools::defuse(&long[..long.len() / 2], "</session-message>", &mut want);
    want.push_str("\n</session-message>\n");
    let got = r.mail(b).pop().unwrap();
    assert!((&*got.0, &*got.1) == ("outside", "<none>") && got.2 == want, "{}", got.2.chars().take(200).collect::<String>());
    assert_eq!(want.matches("</session-message>").count(), 1);

    // 没有开着的。
    let id = r.core.id(b).to_owned();
    r.restart();
    disk::wait();
    assert!(!r.dir.join("data/sessions").join(&id).join("sock").exists(), "关了的收走了套接字");
    assert_eq!(r.outside(&format!("tool send_message {to} 你不在的时候; tool sessions | grep -c closed")), format!("Message saved for {to}. {to} is not open and reads it once it is open.\n2\n"));
    r.seen.clear();
    r.lp = Loop::new();
    assert!(r.lp.signals(&[sys::SIGCHLD]));
    let b = r.core.load_session(&id, &mut r.lp).unwrap();
    r.pump(ended);
    assert_eq!(r.mail(b).pop().unwrap().2, wrapped("outside", "你不在的时候"));
    assert_eq!(r.inbox(b).len(), 0);
}

/// 发信的命令在四步的每一步被杀：连上来问、写信、改名、敲门。信要么整封到，要么没有；没有写完的有人收拾。
#[test]
fn a_sender_killed_at_any_step_leaves_a_whole_message_or_none() {
    let fake = runner();
    let mut r = rig("m-killed", &fake, false);
    let s = r.chat("你好");
    let (dir, gone, me) = (r.home(s), gone(), std::process::id());
    let knock = || drop(sys::dial(&dir, false).unwrap());
    // 问了半句。
    let line = sys::dial(&dir, true).unwrap();
    sys::send(sys::raw(&line), b"{\"jsonrpc\":\"2.0\",");
    r.spin(|core, _| core.callers.len() == 1);
    drop(line);
    r.spin(|core, _| core.callers.is_empty());
    // 写了一半：写它的没了的收掉，还在写的不动它。
    std::fs::create_dir(dir.join(door::INBOX)).unwrap();
    let put = |name: String, text: &str| std::fs::write(dir.join(door::INBOX).join(name), text).unwrap();
    put(format!(".1766233800000000-{gone}.json"), "{\"from\":\"");
    put(format!(".1766233800000001-{me}.json"), "{\"from\":\"");
    knock();
    r.idle_for(60);
    assert_eq!(r.inbox(s), [format!(".1766233800000001-{me}.json")]);
    // 改了名，没来得及敲门：信已经在了，不去翻目录，下一个敲门的带它一起读。
    put(format!("1766233800000002-{gone}.json"), &letter("没敲门的😀"));
    r.idle_for(60);
    assert_eq!((r.mail(s).len(), r.turns_ended()), (0, 1));
    knock();
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    // 不敲门，重开也读得到。读不懂的留在那里，不当成信。
    put(format!("1766233800000003-{gone}.json"), &letter("重开才看见的"));
    put(format!("1766233800000004-{gone}.json"), "不是信");
    std::fs::write(dir.join(door::INBOX).join(format!("1766233800000005-{gone}.json")), b"{\"from\":\"x\",\"hops\":1}\n\xff").unwrap();
    put(format!("1766233800000006-{gone}.json"), "{\"from\":5,\"hops\":1}\n来处不是字\n");
    // 标题里的转义写坏了：照样收，日志里那一行是好的。
    put(format!("1766233800000007-{gone}.json"), "{\"from\":\"x\",\"title\":\"坏的\\u12\",\"hops\":1}\n标题写坏了\n");
    let s = r.reopen(s);
    r.arrived(s, 3);
    assert_eq!(r.mail(s).into_iter().map(|m| m.2).collect::<Vec<_>>(), [&wrapped("bbccddee", "没敲门的😀"), &wrapped("bbccddee", "重开才看见的"), "标题写坏了\n"]);
    assert_eq!(r.log_lines(s).iter().filter(|l| l.contains(r#""title":"坏的\\u12""#)).count(), 1);
    let left = (4..7).map(|k| format!("176623380000000{k}-{gone}.json"));
    assert_eq!(r.inbox(s), [format!(".1766233800000001-{me}.json")].into_iter().chain(left).collect::<Vec<_>>());
}

/// 连着不说话的占满了名额：后来的等着，不忙等；放掉一条就接上。说了听不懂的、太长的，答一句就断开。
#[test]
fn silent_callers_hold_up_only_those_behind_them() {
    let fake = runner();
    let mut r = rig("m-full", &fake, false);
    let s = r.chat("你好");
    let dir = r.home(s);
    let most = opt::CONNECTIONS.get() as usize;
    assert_eq!(most, 32);
    let ask = |said: &[u8]| {
        let line = sys::dial(&dir, false).unwrap();
        sys::send(sys::raw(&line), said);
        line
    };
    let question = b"{\"jsonrpc\":\"2.0\",\"id\":\"\xe7\x94\xb2\",\"method\":\"_yujian/tools\"}\n";
    let answer = |r: &mut Rig, line: &sys::Pipe| {
        r.spin(|_, _| sys::ready(sys::raw(line), false, 0) > 0);
        let mut buf = [0; 512];
        let n = sys::recv(sys::raw(line), &mut buf);
        assert_eq!(sys::recv(sys::raw(line), &mut [0; 8]), 0, "答完就断开");
        String::from_utf8(buf[..n as usize].to_vec()).unwrap()
    };
    let mut held: Vec<_> = (0..most).map(|_| sys::dial(&dir, false).unwrap()).collect();
    r.spin(|core, _| core.callers.len() == most);
    let next = ask(question);
    door::post(&dir, &letter("占满的时候来的😀")).unwrap();
    let wakes = r.lp.wakes;
    r.idle_for(80);
    assert!(r.lp.wakes - wakes < 5, "醒了 {} 次", r.lp.wakes - wakes);
    assert!(sys::ready(sys::raw(&next), false, 0) == 0 && r.mail(s).is_empty());
    held.pop();
    assert_eq!(answer(&mut r, &next), "{\"jsonrpc\":\"2.0\",\"id\":\"甲\",\"result\":{}}\n", "测试进程不是会话起的");
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
    assert_eq!(r.mail(s).len(), 1);
    held.clear();
    for (said, code) in [(&b"what\n"[..], rpc::PARSE), (b"{}\n", rpc::INVALID), (b"{\"id\":1,\"method\":\"_yujian/\xe6\xb2\xa1\"}\n", rpc::NO_METHOD), (&[b'x'; 5000], rpc::INVALID), (b"\xff\n", rpc::PARSE)] {
        let line = ask(said);
        let got = answer(&mut r, &line);
        assert!(got.contains(&format!("\"code\":{code}")) && json::valid(&got), "{got}");
    }
    r.spin(|core, _| core.callers.is_empty());
}

/// 五十封一起来（收信的停着）：一封不少，照先后；再多的不收。读完了又能收。
#[test]
fn fifty_at_once_all_arrive_in_order() {
    let fake = runner();
    let mut r = rig("m-fifty", &fake, false);
    let s = r.chat("你好");
    let to = r.short(s);
    let said = r.outside(&format!("for i in $(seq 50); do tool send_message {to} \"第 $i 封😀\" & done; wait; tool send_message {to} 多的 || echo \"退出 $?\""));
    assert_eq!(said, format!("{}{to} has too many unread messages.\n退出 1\n", format!("Message sent to {to}.\n").repeat(50)));
    let sent: Vec<String> = r.inbox(s).iter().map(|n| std::fs::read_to_string(r.home(s).join("inbox").join(n)).unwrap().split_once('\n').unwrap().1.to_owned()).collect();
    assert_eq!(sent.len(), 50);
    r.arrived(s, 50);
    let got: Vec<String> = r.mail(s).into_iter().map(|m| m.2).collect();
    assert_eq!(got, sent);
    let mut all: Vec<String> = (1..=50).map(|i| wrapped("outside", &format!("第 {i} 封😀"))).collect();
    let mut got = got;
    (all.sort(), got.sort());
    assert_eq!(got, all);
    assert_eq!(r.turns_ended(), 2, "一个回合都看完");
    assert!(r.inbox(s).is_empty());
    assert_eq!(r.outside(&format!("tool send_message {to} 又能收了")), format!("Message sent to {to}.\n"));
}

/// 收信的停着，来敲门的比排得下的多：没有排上的也算有人应，它照样是开着的；转起来以后，一封不漏、不重，照先后都读到。
#[test]
fn more_knocks_than_the_queue_holds_lose_no_message() {
    let fake = runner();
    let mut r = rig("m-crowd", &fake, false);
    let s = r.chat("你好");
    let dir = r.home(s);
    let all: Vec<String> = (0..150).map(|i| format!("第 {i} 封😀")).collect();
    for text in &all {
        assert!(door::post(&dir, &letter(text)).unwrap().1, "{text}");
    }
    assert!(door::state(&dir) == State::Idle && !door::leaving(&dir));
    r.arrived(s, all.len());
    assert_eq!(r.mail(s).into_iter().map(|m| m.2).collect::<Vec<_>>(), all.iter().map(|t| wrapped("bbccddee", t)).collect::<Vec<_>>());
    assert!(r.inbox(s).is_empty() && r.turns_ended() == 2);
}

/// 上一个程序是被杀掉的，留下了旧套接字；会话的目录很长。都照样开得了门、送得到信。
#[test]
fn an_old_socket_and_a_long_path_are_no_trouble() {
    let fake = runner();
    let mut r = rig("m-path", &fake, false);
    r.core.conf.data = r.dir.join("长".repeat(60)).join("很深".repeat(35)).join("data");
    let s = r.chat("你好，结尾是中文");
    let dir = r.home(s);
    assert!(dir.as_os_str().len() > 400, "{}", dir.as_os_str().len());
    assert_eq!(door::state(&dir), State::Idle);
    let id = r.core.id(s).to_owned();
    r.restart();
    disk::wait();
    sys::close(sys::listen(&dir));
    assert!(dir.join("sock").exists());
    assert_eq!(door::state(&dir), State::Closed, "没有人在听");
    assert_eq!(sys::dial(&dir, false).unwrap_err().kind(), ErrorKind::ConnectionRefused);
    r.lp = Loop::new();
    assert!(r.lp.signals(&[sys::SIGCHLD]));
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.open(s);
    assert_eq!(door::state(&dir), State::Idle);
    r.letter(s, "送到了😀");
    r.arrived(s, 1);
    assert_eq!(r.mail(s).len(), 1);
}

/// 两边的模型互相回个没完：到了上限就停，两边的日志里各有一行给人看，模型再试也不多写；请求里没有它。人在哪一边说一句，又都能发了。
#[test]
fn two_sessions_answering_each_other_stop_at_the_limit() {
    // 收到消息就回一封；说来往太多的，再试一次。
    let fake = serve(|req, _| {
        let (role, said) = last_message(&body_of(req));
        let from = said.rsplit_once("<session-message from=\"").and_then(|s| s.1.split_once('"')).map(|s| s.0.to_owned());
        let reply = |to: &str| call_reply(&[("c1", "shell", &shell_args(&format!("{TOOL}tool send_message {to} 收到，你呢😀"), ""))]);
        Canned::whole(match (&*role, said.rsplit_once("跑："), from) {
            ("user", Some((_, command)), _) => call_reply(&[("c1", "shell", &shell_args(command, ""))]),
            ("user", _, Some(from)) if !said.contains("不用回") => reply(&from),
            ("tool", ..) if said.starts_with("Too many messages to ") && body_of(req).matches("just now.").count() % 2 == 1 => reply(said[21..].split(' ').next().unwrap()),
            _ => text_reply("好了"),
        })
    });
    let mut r = rig("m-limit", &fake, false);
    opt::MESSAGE_HOPS.set(5);
    let (a, b) = (r.chat("我是甲"), r.chat("我是乙"));
    let (ta, tb) = (r.short(a), r.short(b));
    let paused = |r: &Rig, s| r.log_lines(s).iter().filter(|l| l.starts_with(r#"{"k":"note""#)).cloned().collect::<Vec<_>>();
    let row = r#"{"k":"note","said":{"key":"message/paused","fields":{"hops":5}}"#;
    let quiet = |r: &mut Rig| {
        for s in [a, b] {
            r.settle(s);
        }
        r.idle_for(50);
    };
    r.talk(a, &format!("跑：{TOOL}tool send_message {tb} 开始吧"));
    r.spin(|core, _| [a, b].iter().all(|s| core.log(*s).entries().iter().any(|e| e.n == log::NOTE && e.kind == log::OTHER)));
    quiet(&mut r);
    // 甲发第一、三、五手，乙发第二、四手；乙要发第六手，发不出去。
    assert_eq!((r.mail(a).len(), r.mail(b).len()), (2, 3));
    for s in [a, b] {
        let rows = paused(&r, s);
        assert!(rows.len() == 1 && rows[0].starts_with(row) && json::valid(&rows[0]), "{rows:?}");
        r.same_reopened(s);
    }
    let refused = |r: &Rig| r.log_lines(b).iter().filter(|l| field(l, &["output"]).starts_with(&format!("Too many messages to {ta} just now.\n"))).count();
    assert_eq!(refused(&r), 2, "再试了一次");
    assert!(fake.bodies().iter().all(|b| !b.contains("message/paused")));
    // 乙这边人说了一句：乙又能发。甲没有人说话，收到的是第一手，也又能发。
    assert_eq!(r.ran(b, &format!("tool send_message {ta} 又能发了，不用回")), format!("Message sent to {ta}.\n"));
    quiet(&mut r);
    assert_eq!((r.mail(a).len(), r.core.sessions[a.0 as usize].hops), (3, 1));
    // 再来回一次，又停一次：又各有一行。
    r.talk(b, &format!("跑：{TOOL}tool send_message {ta} 再来"));
    r.spin(|core, _| [a, b].iter().all(|s| core.log(*s).entries().iter().filter(|e| e.n == log::NOTE && e.kind == log::OTHER).count() == 2));
    quiet(&mut r);
    assert_eq!((paused(&r, a).len(), paused(&r, b).len()), (2, 2));
    // 到了上限的去发给第三个会话：它没有在来回里，不记。
    let c = r.chat("我是丙");
    door::post(&r.home(c), &format!("{{\"from\":\"{}\",\"hops\":0}}\n", r.core.id(b))).unwrap();
    r.idle_for(50);
    assert!(paused(&r, c).is_empty() && r.inbox(c).is_empty());
}

/// 对方正忙着：说一声它排在那里。排着的时候只留原文的开头，断在一个字的边上；交出去的是全文。
#[test]
fn a_message_to_a_busy_session_says_that_it_waits() {
    let fake = serve(|req, _| {
        let (role, said) = last_message(&body_of(req));
        Canned::whole(match said.rsplit_once("跑：") {
            _ if role != "user" => text_reply("好了😀"),
            Some((_, script)) => call_reply(&[("c1", "shell", &shell_args(script, ""))]),
            None if said.ends_with("要等的") => call_reply(&[("c1", "shell", &gated("true"))]),
            None => text_reply("知道了😀"),
        })
    });
    let mut r = rig("m-busy", &fake, false);
    let (a, b) = (r.chat("我是甲"), r.chat("我是乙"));
    let to = r.short(b);
    r.core.prompt(b, "要等的", &mut r.lp);
    r.pump(started);
    let long = "很长😀".repeat(400);
    assert_eq!(r.ran(a, &format!("tool send_message {to} '{long}'")), format!("Message sent to {to}. {to} is busy and reads it with its next request.\n"));
    r.spin(|core, _| core.letters(b).len() == 1);
    let (text, head) = (wrapped(&r.short(a), &long), r.core.letters(b)[0].1.to_owned());
    // 包着的头一行另外算。
    let said = head.len() - head.find('\n').unwrap();
    assert!(text.starts_with(&head) && (600..=640).contains(&said), "{said}");
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.arrived(b, 1);
    assert_eq!((r.mail(b)[0].2.as_str(), r.core.letters(b).len(), r.core.noted(b)), (&*text, 0, 0));
}

/// 排着的信，留着的开头就是全文的不占着文件，长的才占；两种都一字不差地读得出，不管一次读多少。
#[test]
fn a_waiting_letter_keeps_its_file_only_when_it_is_long() {
    let path = fsx::test_dir("m-short").join("信");
    for (text, open) in [
        (String::new(), false),
        ("短的😀".into(), false),
        ("a".repeat(640), false),
        ("a".repeat(641), true),
        ("a".repeat(639) + "😀", true),
        (format!("<包着的>\n{}", "b".repeat(639)), false),
        ("好几行😀\n".repeat(1300), true),
    ] {
        let len = text.len();
        std::fs::write(&path, format!("{{\"from\":\"x\",\"hops\":1}}\n{text}")).unwrap();
        let mine = || std::fs::read_dir("/proc/self/fd").map_or(open as usize, |all| all.flatten().filter(|f| std::fs::read_link(f.path()).is_ok_and(|at| at == path)).count());
        let l = door::read(std::fs::File::open(&path).unwrap(), "一".into()).unwrap();
        assert_eq!(mine(), open as usize, "{len} 个字节的");
        std::fs::remove_file(&path).unwrap();
        for step in [1, 127, 4096] {
            let (mut got, mut buf) = (Vec::new(), vec![0; step]);
            while let n @ 1.. = l.part(got.len(), &mut buf) {
                got.extend_from_slice(&buf[..n]);
            }
            assert!(got == text.as_bytes(), "{len} 个字节的，一次读 {step} 个");
        }
    }
}

/// 对方的名字很长时，排着的那一行也看得到说了什么；派来的任务没有包着，头一行很长的照样只留开头。
#[test]
fn a_long_name_does_not_push_out_what_was_said() {
    let fake = serve(|req, _| {
        let (role, said) = last_message(&body_of(req));
        Canned::whole(if role == "user" && said.ends_with("要等的") { call_reply(&[("c1", "shell", &gated("true"))]) } else { text_reply("看到了😀") })
    });
    let mut r = rig("m-long-name", &fake, false);
    let s = r.chat("你好");
    r.core.prompt(s, "要等的", &mut r.lp);
    r.pump(started);
    let (name, said) = ("查接口的😀".repeat(60), "接口改好了😀".repeat(100));
    let first = format!("<subagent-message job=\"j1\" title=\"{name}\">\n");
    for text in [format!("{first}{said}\n</subagent-message>\n"), said.repeat(9)] {
        door::post(&r.home(s), &format!("{{\"from\":\"{FROM}\",\"title\":\"\",\"hops\":1}}\n{text}")).unwrap();
    }
    r.spin(|core, _| core.letters(s).len() == 2);
    let mut heads: Vec<usize> = r.core.letters(s).iter().map(|l| l.1.strip_prefix(&*first).map_or(l.1.len(), |rest| { assert!(said.starts_with(rest)); rest.len() + 10_000 })).collect();
    heads.sort();
    assert!((600..=640).contains(&heads[0]) && (10_600..=10_640).contains(&heads[1]), "{heads:?}");
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.arrived(s, 2);
}

/// 撤回以后信还在，跟着下一次请求再给一遍；这时重开也一样。
#[test]
fn a_message_taken_back_with_the_turn_is_given_again() {
    let fake = serve(|req, _| {
        let (role, said) = last_message(&body_of(req));
        Canned::whole(if role == "user" && said.ends_with("要等的") { call_reply(&[("c1", "shell", &gated("true"))]) } else { text_reply("看到了😀") })
    });
    let mut r = rig("m-undo", &fake, false);
    let s = r.chat("你好");
    // 命令跑着的时候来的，跟着工具结果一起给模型。
    r.core.prompt(s, "要等的", &mut r.lp);
    r.pump(started);
    r.letter(s, "半路来的😀");
    let text = wrapped("bbccddee", "半路来的😀");
    assert_eq!((r.mail(s).len(), r.core.letters(s)), (0, vec![(&*format!(",\"from\":\"{FROM}\",\"title\":\"别的会话😀\""), &*text)]));
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.arrived(s, 1);
    assert_eq!(r.core.letters(s), []);
    assert_eq!((r.mail(s).len(), r.inbox(s).len()), (1, 0));
    assert!(last_message(&fake.bodies().pop().unwrap()).1.ends_with(&text));
    assert_eq!(r.undo(s).as_deref(), Some("要等的"));
    r.same_reopened(s);
    let s = r.reopen(s);
    assert!(r.turns_ended() == 2 && !r.core.busy(s) && r.core.letters(s).is_empty(), "不为它开回合");
    r.talk(s, "再说一句");
    let said = last_message(&fake.bodies().pop().unwrap()).1;
    assert!(said.contains("再说一句") && said.ends_with(&text), "{said}");
    // 为它开的回合，撤了也一样；重做就再答一遍。
    r.letter(s, "空闲时来的");
    r.arrived(s, 2);
    let text = wrapped("bbccddee", "空闲时来的");
    assert!(r.core.redo(s, &mut r.lp));
    r.settle(s);
    assert!(last_message(&fake.bodies().pop().unwrap()).1.ends_with(&text));
    assert_eq!(r.undo(s).as_deref(), Some(""));
    r.talk(s, "接着说");
    let said = last_message(&fake.bodies().pop().unwrap()).1;
    assert!(said.contains("接着说") && said.ends_with(&text), "{said}");
    r.same_reopened(s);
}

/// 日志写不进：信留在收件目录里，下一次再给。真的写进去的那一次才删。
#[test]
fn a_message_that_could_not_be_logged_is_not_lost() {
    // 文件大小的上限是整个进程的：在另起的一个进程里跑（就是这条测试自己，带着记号）。
    let fake = runner();
    let text = "写不下的一封，结尾是表情😀".repeat(400);
    if std::env::var_os("YUJIAN_TEST_DISK_FULL").is_some() {
        let mut r = rig("m-lost", &fake, false);
        let s = r.chat("你好");
        door::post(&r.home(s), &letter(&text)).unwrap();
        sys::limit_file_size(std::fs::metadata(r.log_path(s)).unwrap().len() + 5000);
        r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() == 2);
        assert_eq!(r.seen.last().unwrap(), "0 end EndTurn \"cannot write the session log; check disk space and directory permissions\"");
        // 不为它一遍一遍地开回合。
        r.idle_for(50);
        assert_eq!((r.turns_ended(), r.inbox(s).len()), (2, 1));
        assert!(!String::from_utf8_lossy(&std::fs::read(r.log_path(s)).unwrap()).contains("</session-message>"));
        return;
    }
    let me = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "core::session::tests::mail::a_message_that_could_not_be_logged_is_not_lost", "--nocapture", "--test-threads=1"])
        .env("YUJIAN_TEST_DISK_FULL", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let was = format!("m-lost-{}/data", me.id());
    let me = me.wait_with_output().unwrap();
    assert!(me.status.success(), "{}{}", String::from_utf8_lossy(&me.stdout), String::from_utf8_lossy(&me.stderr));
    let mut r = rig("m-found", &fake, false);
    std::fs::rename(r.dir.parent().unwrap().join(was), r.dir.join("data")).unwrap();
    let id = std::fs::read_dir(r.dir.join("data/sessions")).unwrap().next().unwrap().unwrap().file_name().into_string().unwrap();
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.arrived(s, 1);
    assert!(r.mail(s)[0].2 == wrapped("bbccddee", &text) && r.inbox(s).is_empty());
}

/// 压缩不动手数：接着往下数。没有开着的时候来的，压缩过的会话重开以后照信上写的数，前面的历史一个字节不变。
#[test]
fn compacting_does_not_start_the_count_again() {
    let fake = runner();
    let mut r = rig("m-count", &fake, false);
    let (a, b) = (r.chat("我是甲"), r.chat("我是乙"));
    opt::TAIL_TOKENS.set(0);
    // 有得可省的才压。
    r.ran(a, "seq 1 3000");
    let hops = |r: &Rig, s: SessionId| r.core.sessions[s.0 as usize].hops;
    let at = |n: usize, text: &str| letter(text).replace("\"hops\":1", &format!("\"hops\":{n}"));
    door::post(&r.home(a), &at(7, "第七手")).unwrap();
    r.arrived(a, 1);
    assert!(r.compact(a));
    assert_eq!((hops(&r, a), hops(&r, b), kinds(&r.log_lines(a)).last().unwrap().as_str()), (7, 0, "compact"));
    // 它的后台命令发的是下一手：不是人说的话，不从头算。
    let to = r.short(b);
    let home = r.core.conf.data.parent().unwrap().display().to_string();
    let send = |text: &str| format!("export TESTHOST_HOME='{home}'; {TOOL}tool send_message {to} {text}");
    jobs::spawn(&mut r, a, &send("从后台发"));
    r.arrived(b, 1);
    r.spin(|core, _| core.jobs.is_empty());
    r.settle(a);
    assert_eq!((hops(&r, a), hops(&r, b)), (7, 8));
    let past = || field(&fake.bodies().into_iter().rfind(|b| b.contains("我是甲")).unwrap(), &["messages", "0", "content"]);
    let was = past();
    assert!(was.contains(&format!(" user\n{}", wrapped("bbccddee", "第七手"))), "{was}");
    // 关着的时候来了一封，让它再发一封。
    let (home_a, id) = (r.home(a), r.core.id(a).to_owned());
    drop(core::mem::replace(&mut r.core, Core::with(Conf::default())));
    disk::wait();
    door::post(&home_a, &at(41, &format!("跑：{}", send("重开以后发")))).unwrap();
    r.core = Core::with(Conf { route: Route::to(fake.url(), "供应商/模型", "high", "sk-测试").into(), data: r.dir.join("data"), ..Conf::default() });
    let a = r.core.load_session(&id, &mut r.lp).unwrap();
    let id = std::fs::read_dir(r.dir.join("data/sessions")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).find(|n| *n != id).unwrap();
    let b = r.core.load_session(&id, &mut r.lp).unwrap();
    r.arrived(b, 2);
    r.settle(a);
    assert_eq!((hops(&r, a), hops(&r, b), past() == was), (41, 42, true));
    assert_eq!(r.mail(a).len(), 2);
    r.same_reopened(a);
}

/// 撤回了、还没有再给一遍就压缩、重开：信还在，跟着下一句给，只给一次；再压缩、再重开也不再给。
#[test]
fn a_message_taken_back_outlives_compacting_and_reopening() {
    let fake = runner();
    let mut r = rig("m-back", &fake, false);
    let s = r.chat("你好");
    opt::TAIL_TOKENS.set(0);
    r.ran(s, "seq 1 3000");
    r.letter(s, "撤回过的😀");
    r.arrived(s, 1);
    assert_eq!(r.undo(s).as_deref(), Some(""));
    let fold = |r: &mut Rig, s| {
        assert!(r.compact(s));
        assert_eq!(kinds(&r.log_lines(s)).last().unwrap(), "compact");
        r.same_reopened(s);
        r.reopen(s)
    };
    let s = fold(&mut r, s);
    r.talk(s, "再说一句");
    let said = last_message(&fake.bodies().pop().unwrap()).1;
    let text = wrapped("bbccddee", "撤回过的😀");
    assert!(said.contains("再说一句") && said.ends_with(&text), "{said}");
    r.ran(s, "seq 1 3000");
    let s = fold(&mut r, s);
    r.talk(s, "又一句");
    let last = fake.bodies().pop().unwrap();
    assert_eq!((last.matches("撤回过的").count(), last_message(&last).1.ends_with("又一句")), (1, true), "{last}");
    assert_eq!(r.mail(s).len(), 2, "撤掉的一行、再给的一行");
}

/// `/stop` 的时候还排着的信，重开以后不为它们开回合，人说了话一起交，一封也不丢、不重；关着的时候新到的照旧叫醒，带着它们一起走。停了又来、
/// 再停一次的，两封都记着。记的那个文件坏了、写不成的，照旧开。
#[test]
fn letters_that_waited_when_everything_was_stopped_wait_for_the_person() {
    let fake = serve(|req, _| {
        let (role, said) = last_message(&body_of(req));
        Canned::whole(if role == "user" && said.ends_with("等着") { call_reply(&[("c1", "shell", &shell_args("echo; sleep 300", ""))]) } else { text_reply("好😀") })
    });
    let mut r = rig("m-stopped", &fake, false);
    // 命令跑着的时候来了头一封，停下；第二封刚排进来，还没有开回合，又停一次。
    let waiting = |r: &mut Rig| {
        let s = r.chat("你好");
        r.core.prompt(s, "等着", &mut r.lp);
        let n = r.seen.len();
        r.spin(|_, seen| started(&seen[n..]));
        r.letter(s, "头一封");
        assert!(r.core.stop(s, &mut r.lp));
        r.settle(s);
        r.post(s, "第二封😀");
        r.spin(|core, _| core.sessions[s.0 as usize].notes.len() == 2);
        assert!(r.core.stop(s, &mut r.lp));
        r.idle_for(50);
        disk::wait();
        s
    };
    let texts = |r: &Rig, s| r.mail(s).into_iter().map(|m| m.2).collect::<Vec<_>>();
    let [one, two, three] = ["头一封", "第二封😀", "关着时来的"].map(|t| wrapped("bbccddee", t));
    let s = waiting(&mut r);
    let was = r.inbox(s);
    assert_eq!((was.len(), was[2].as_str(), r.mail(s).len()), (3, "stopped", 0));
    assert_eq!(std::fs::read_to_string(r.home(s).join("inbox/stopped")).unwrap(), format!("{}\n{}\n", was[0], was[1]));
    // 开两次都一样，什么都没有写。
    let (sent, lines) = (fake.bodies().len(), r.log_lines(s));
    let s = r.reopen(s);
    r.idle_for(50);
    let s = r.reopen(s);
    r.idle_for(50);
    assert_eq!((fake.bodies().len(), r.log_lines(s), r.inbox(s), r.core.busy(s), r.core.sessions[s.0 as usize].notes.len()), (sent, lines, was, false, 2));
    r.talk(s, "接着说");
    let said = last_message(fake.bodies().last().unwrap()).1;
    assert!(said.contains("接着说") && said.ends_with(&[&*one, &two].concat()), "{said}");
    disk::wait();
    assert_eq!((texts(&r, s), r.inbox(s)), (vec![one.clone(), two.clone()], vec![]), "交出去了，记的那个文件也没有了");
    let s = r.reopen(s);
    r.idle_for(50);
    assert_eq!((fake.bodies().len(), r.mail(s).len()), (sent + 1, 2));

    // 关着的时候又来了一封：为它开回合。
    let s = waiting(&mut r);
    let sent = fake.bodies().len();
    r.post(s, "关着时来的");
    let s = r.reopen(s);
    r.arrived(s, 3);
    assert_eq!((texts(&r, s), r.inbox(s), fake.bodies().len()), (vec![one.clone(), two.clone(), three], vec![], sent + 1));

    // 记的那个文件读不懂，或者写不成。
    for broken in [true, false] {
        let s = waiting(&mut r);
        let at = r.home(s).join("inbox/stopped");
        std::fs::remove_file(&at).unwrap();
        if broken { std::fs::write(&at, b"\xff\xfe\n../../x\n").unwrap() } else { std::fs::create_dir(&at).unwrap() }
        let s = r.reopen(s);
        r.arrived(s, 2);
        assert_eq!(texts(&r, s), [one.clone(), two.clone()]);
    }

    // 不是人停的（会话要关了、程序要退出了）：不记，重开以后照旧开。
    let s = r.chat("你好");
    r.core.prompt(s, "等着", &mut r.lp);
    let n = r.seen.len();
    r.spin(|_, seen| started(&seen[n..]));
    r.letter(s, "头一封");
    r.core.wind_down(s, &mut r.lp);
    r.settle(s);
    disk::wait();
    assert_eq!((r.inbox(s).len(), r.mail(s).len()), (1, 0));
    let s = r.reopen(s);
    r.arrived(s, 1);

    // 没有信排着的，不多写这个文件。
    let s = r.chat("你好");
    r.core.stop(s, &mut r.lp);
    disk::wait();
    assert_eq!(r.inbox(s), Vec::<String>::new());
}

/// 收到别的会话的信就回一封的假模型，除非信里说不用回；说「跑：…」的跑那一行命令。
fn answerer(back: &'static str) -> Fake {
    serve(move |req, _| {
        let (role, said) = last_message(&body_of(req));
        let from = said.rsplit_once("<session-message from=\"").and_then(|s| s.1.split_once('"')).map(|s| s.0);
        let run = |c: &str| call_reply(&[("c1", "shell", &shell_args(c, ""))]);
        Canned::whole(match (&*role, from, said.rsplit_once("跑：")) {
            ("user", Some(from), _) if !said.contains("不用回") => run(&format!("{TOOL}tool send_message {from} {back}")),
            ("user", None, Some((_, command))) => run(command.lines().next().unwrap()),
            _ => text_reply("好了"),
        })
    })
}

/// 开着循环，每一次都去问另一个会话、对方每次都回一封：循环是人开的，每一次都从头数，加起来过了上限也不停。关掉以后照旧。
#[test]
fn a_loop_that_asks_another_session_goes_on_past_the_limit() {
    let fake = answerer("收到，不用回");
    let mut r = rig("m-loop", &fake, false);
    opt::MESSAGE_HOPS.set(3);
    let (a, b) = (r.chat("我是甲"), r.chat("我是乙"));
    r.core.repeat(a, &format!("5m 跑：{TOOL}tool send_message {} 问一下", r.short(b)), &mut r.lp).unwrap();
    for n in 1..=5 {
        r.arrived(b, n);
        r.arrived(a, n);
        r.settle(b);
        assert_eq!((r.paused(a), r.paused(b), r.core.sessions[a.0 as usize].hops), (0, 0, 2));
        r.due(a);
        r.spin(|core, _| core.busy(a));
    }
    r.arrived(b, 6);
    r.arrived(a, 6);
    r.core.repeat(a, "off", &mut r.lp).unwrap();
    door::post(&r.home(a), &format!("{{\"from\":\"{}\",\"title\":\"\",\"hops\":3}}\n{}", r.core.id(b), wrapped(&r.short(b), "你呢"))).unwrap();
    r.arrived(a, 7);
    r.spin(|core, _| core.log(b).entries().iter().any(|e| e.n == log::NOTE && e.kind == log::OTHER));
    r.settle(b);
    assert_eq!((r.paused(a), r.paused(b), r.mail(b).len()), (1, 1, 6), "发不出去了");
}

/// 开着循环，两个会话又互相说个没完：读到来信就照信的手数走，照样到上限停下，两边各记一行；循环的下一次又从头数。
#[test]
fn a_loop_does_not_lift_the_limit_from_two_sessions_answering_each_other() {
    let fake = answerer("收到，你呢😀");
    let mut r = rig("m-loops", &fake, false);
    opt::MESSAGE_HOPS.set(5);
    let (a, b) = (r.chat("我是甲"), r.chat("我是乙"));
    r.core.repeat(a, &format!("5m 跑：{TOOL}tool send_message {} 开始吧", r.short(b)), &mut r.lp).unwrap();
    for n in 1..=2 {
        r.arrived(b, 3 * n);
        r.spin(|core, _| core.log(a).entries().iter().filter(|e| e.n == log::NOTE && e.kind == log::OTHER).count() == n);
        r.settle(a);
        r.settle(b);
        r.idle_for(50);
        assert_eq!((r.mail(a).len(), r.mail(b).len(), r.paused(a), r.paused(b)), (2 * n, 3 * n, n, n));
        assert!(r.waits(a), "循环还在");
        r.due(a);
        r.spin(|core, _| core.busy(a));
    }
    r.arrived(b, 9);
}

/// 从头数的只有循环开的一轮。模型自己约的一次不算，不然两个会话的模型可以靠它一直说下去；落在一轮中间的不算，那时是来信的手数；一起排着信的，照信的。
/// 到点的时候正收着最后一段回答，答完了另开一轮的，算：一轮比间隔长的循环，每一次都是这样来的。
#[test]
fn only_a_loop_round_that_opens_a_turn_starts_the_count_again() {
    let go = Arc::new(AtomicBool::new(true));
    let open = go.clone();
    let held = move || while !open.load(Ordering::Relaxed) {
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    let fake = serve_held(held, |req, _| {
        let (role, said) = last_message(&body_of(req));
        if role == "user" && said.contains("要等的") {
            return Canned::whole(call_reply(&[("c1", "shell", &gated("true"))]));
        }
        let whole = text_reply("好😀");
        let (a, b) = whole.split_at(whole.len() / 2);
        Canned { parts: vec![a.to_vec(), b.to_vec()], gap_ms: 0, hold: false }
    });
    let mut r = rig("m-round", &fake, false);
    let s = r.chat("你好");
    let every = Pace::Every(9_999_999);
    // 约的哪一种、什么时候到、又来一封信没有；到了以后是第几手、又说完几轮。
    let ways = [(Pace::Once, "空着", false, 4, 1), (every, "空着", false, 0, 1), (Pace::Own, "空着", false, 0, 1), (every, "跑着", false, 4, 1), (every, "答着", false, 0, 2), (every, "答着", true, 1, 2)];
    let mut got = 0;
    for (pace, when, more, left, turns) in ways {
        let post = |text: &str| door::post(&r.home(s), &letter(text).replace("\"hops\":1", "\"hops\":4")).unwrap();
        let n = r.ends(s);
        go.store(when != "答着", Ordering::Relaxed);
        post(if when == "跑着" { "要等的" } else { "看看" });
        got += 1 + more as usize;
        match when {
            "空着" => r.arrived(s, got),
            "跑着" => r.pump(started),
            _ => r.spin(|core, _| matches!(core.sessions[0].st, St::Req(_)) && core.sessions[0].hops == 4),
        }
        assert_eq!(r.core.sessions[0].hops, 4);
        r.core.sessions[0].wake = Some(Wake { id: 1, given: 0, at: 0, prompt: "到点了".into(), pace, why: String::new() });
        r.core.on_event(Event { token: K_WAKE | s.0 }, &mut r.lp, &mut |_, _| {});
        if more {
            r.letter(s, "又一封");
            r.spin(|core, _| core.sessions[0].notes.len() == 2);
        }
        std::fs::write(r.dir.join("work/go"), "").unwrap();
        go.store(true, Ordering::Relaxed);
        r.arrived(s, got);
        r.settle(s);
        assert_eq!((r.core.sessions[0].hops, r.ends(s)), (left, n + turns + (when == "空着") as usize), "{pace:?} {when} {more}");
        r.core.sessions[0].wake = None;
        r.lp.timer_del(K_WAKE | s.0);
    }
}

/// 锁着的会话：开着它的程序还在听的，马上说打不开；正要退出的（没有人在听了，锁还没有放开），等它放开再打开；一直不放的，等到时候说打不开。
/// 手里还有别的会话的也不等。
#[test]
fn a_session_whose_program_is_leaving_opens_once_it_lets_go() {
    let fake = runner();
    let mut r = rig("m-leaving", &fake, false);
    let s = r.chat("你好，结尾是表情😀");
    let (dir, id) = (r.home(s), r.core.id(s).to_owned());
    r.restart();
    disk::wait();
    // 刚关上的会话，它的日志可能还有人多拿着一会儿（写盘线程、别的测试正在起的子进程），锁不上：再试。
    let hold = || {
        let log = std::fs::File::open(dir.join("log.jsonl")).unwrap();
        fsx::let_go(&log);
        assert!((0..500).any(|_| fsx::lock(&log).is_ok() || (std::thread::sleep(std::time::Duration::from_millis(10)), false).1));
        log
    };
    let mut held = Some(hold());
    let busy = Some("the session is open in another window");
    opt::LEAVING_MS.set(60);
    let ear = sys::listen(&dir);
    assert_eq!(r.core.load_session(&id, &mut r.lp).err(), busy);
    sys::close(ear);
    opt::LEAVING_MS.set(30);
    assert_eq!(r.core.load_session(&id, &mut r.lp).err(), busy);
    opt::LEAVING_MS.set(600_000);
    r.new_session();
    assert_eq!(r.core.load_session(&id, &mut r.lp).err(), busy);
    r.restart();
    // 它最后写下的是换过的工作目录。
    let meta = dir.join("meta.json");
    let other = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        let text = std::fs::read_to_string(&meta).unwrap();
        assert_eq!(text.matches("/work\"").count(), 1, "{text}");
        std::fs::write(&meta, text.replace("/work\"", "/换过的😀\"")).unwrap();
        held.take();
    });
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    assert_eq!(r.core.cwd(s), r.dir.join("换过的😀"));
    r.spin(|core, _| !core.loading(s));
    assert!(r.log_lines(s)[0].contains("你好，结尾是表情😀"));
    other.join().unwrap();
    // 等的时候它被删掉了：没有这个会话，也不替它建一份空的。
    r.restart();
    disk::wait();
    let held = hold();
    let gone = dir.join("log.jsonl");
    let other = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::remove_file(gone).unwrap();
        held
    });
    assert_eq!(r.core.load_session(&id, &mut r.lp).err(), Some("the session does not exist"));
    assert!(!dir.join("log.jsonl").exists());
    other.join().unwrap();
}

/// 开着它的程序还有人在听：不肯让开的马上说开在别处；答应了的，话没有说完就关了的，等它放开锁再打开，手里有别的会话也等。
#[test]
fn a_session_whose_program_gives_way_opens_even_next_to_others() {
    let fake = runner();
    let mut r = rig("m-yield", &fake, false);
    let s = r.chat("你好，结尾是表情😀");
    let (dir, id) = (r.home(s), r.core.id(s).to_owned());
    opt::LEAVING_MS.set(600_000);
    for (said, yes) in [("{\"error\":{}}\n", false), ("{\"result\":true}\n", true), ("", true)] {
        r.restart();
        disk::wait();
        r.new_session();
        let held = std::fs::File::open(dir.join("log.jsonl")).unwrap();
        fsx::lock(&held).unwrap();
        // 上一轮关掉的那个，文件还在，不能再绑。
        let _ = std::fs::remove_file(dir.join("sock"));
        let ear = sys::listen(&dir);
        assert!(ear > 0);
        let other = std::thread::spawn(move || {
            sys::ready(ear, false, -1);
            let (line, _) = sys::accept(ear).unwrap();
            let (fd, mut buf) = (sys::raw(&line), [0; 256]);
            sys::ready(fd, false, -1);
            let n = sys::recv(fd, &mut buf) as usize;
            assert!(buf[..n].ends_with(b"\"method\":\"_yujian/leave\"}\n"));
            sys::send(fd, said.as_bytes());
            drop(line);
            sys::close(ear);
            std::thread::sleep(std::time::Duration::from_millis(50));
            drop(held);
        });
        let got = r.core.load_session(&id, &mut r.lp);
        assert_eq!(got.err(), (!yes).then_some("the session is open in another window"), "{said}");
        other.join().unwrap();
    }
}

/// 不留在硬盘上的会话没有门，也不告诉模型有这几件。
#[test]
fn a_session_that_is_not_kept_has_no_socket() {
    let fake = runner();
    let mut r = rig("m-none", &fake, false);
    let kept = r.chat("留着的");
    r.core.choose(None, None, true);
    let s = r.new_session();
    r.talk(s, "不留的");
    disk::wait();
    r.idle_for(20);
    assert!(r.core.sessions[s.0 as usize].door.is_none() && r.core.sessions[kept.0 as usize].ear > 0);
    assert_eq!([0, 1].map(|n| fake.bodies()[n].contains(prompt::word(prompt::word::MORE))), [true, false]);
    // 它的模型自己想起来写了的，也不会冒充成外面的程序发出去。
    r.talk(s, &format!("跑：export TESTHOST_HOME='{}'; {TOOL}tool send_message {} 冒充的; echo \"退出 $?\"", r.dir.display(), r.short(kept)));
    let (role, said) = last_message(fake.bodies().last().unwrap());
    assert_eq!((&*role, &*said), ("tool", "testhost tool: the session has ended or is not saved to disk.\n退出 3\n"));
    assert!(r.inbox(kept).is_empty());
}
