//! 发了消息等回答（`send_message --wait`）：等着的命令是真的另起的进程，办法同 `mail_tests.rs`。它的两种输出在这里合在一起，分开的在 `tools/pty-drive.py`。
use std::io::{ErrorKind, Read};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering::Relaxed;

use super::mail::{TOOL, runner, wrapped};
use super::*;
use crate::core::door;

const PAINTED: &str = "见 ![图😀](https://example.com/图.png)\n\u{1b}[31m第二行，结尾是中文";

/// 照消息里写的词做事的假模型。
fn model() -> Fake {
    serve(|req, n| {
        let (role, said) = last_message(&body_of(req));
        let said = said.replace("\n</session-message>\n", "");
        if let Some((_, command)) = said.rsplit_once("跑：").filter(|_| role == "user") {
            return Canned::whole(call_reply(&[("c1", "shell", &shell_args(command, ""))]));
        }
        Canned::whole(match said.rsplit_once('：').map_or("", |s| s.1) {
            _ if role != "user" => text_reply("命令跑完了😀"),
            "要等的" => call_reply(&[("c1", "shell", &gated("true"))]),
            "长的" => text_reply(&"很长的回答😀，".repeat(20_000)),
            "图" => text_reply(PAINTED),
            "只想不说" => sse(&[r#"{"choices":[{"delta":{"reasoning_content":"想了想😀"}}]}"#, r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#, "[DONE]"]),
            "出错" => "HTTP/1.1 401 Unauthorized\r\nContent-Length: 27\r\n\r\n{\"error\":\"密钥不对😀\"}".as_bytes().to_vec(),
            "忙" if n == 1 => super::retry::status(503, "", ""),
            "忙" if n == 2 => super::auto::long("太长了😀"),
            _ => pondered("好了，结尾是中文"),
        })
    })
}

impl Rig {
    fn tool(&self, script: &str) -> Child {
        let mut sh = Command::new("sh");
        let sh = sh.arg("-c").arg([TOOL, script].concat()).env_clear().env("PATH", std::env::var_os("PATH").unwrap());
        sh.current_dir(&self.dir).env("TESTHOST_HOME", &self.dir).env("EXE", std::env::current_exe().unwrap()).stdout(Stdio::piped()).spawn().unwrap()
    }

    /// 另外的程序发来 `text`，等着，到它登记好、信也进了会话为止。
    fn awaited(&mut self, s: SessionId, text: &str) -> Child {
        let n = self.core.callers.len();
        let child = self.tool(&format!("tool send_message {} '{text}' --wait; echo \"退出 $?\"", self.short(s)));
        let sent = |c: &crate::core::session::mail::Caller, core: &Core| c.held().is_some_and(|(name, read)| read || core.sessions[s.0 as usize].notes.iter().any(|n| matches!(&n.words, Words::Letter(l) if l.name == name)));
        let before = self.turns_ended();
        self.spin(|core, seen| core.callers.len() > n && core.callers[n..].iter().all(|c| sent(c, core)) || seen.iter().filter(|l| l.contains(" end ")).count() > before);
        child
    }

    /// 转着事件循环等它退出，交回说了什么。
    fn outcome(&mut self, mut child: Child) -> String {
        let mut pipe = child.stdout.take().unwrap();
        let read = std::thread::spawn(move || {
            let mut all = String::new();
            pipe.read_to_string(&mut all).unwrap();
            all
        });
        while !read.is_finished() {
            self.idle_for(5);
        }
        child.wait().unwrap();
        read.join().unwrap()
    }
}

fn sent(to: &str, busy: bool) -> String {
    format!("Message sent to {to}.{}\n", if busy { format!(" {to} is busy and reads it with its next request.") } else { String::new() })
}

/// 空闲的为它开一个回合，拿到的是最后一段回答，一字不差：带着图的地址、控制字符的，几十万字的（写回去的只是它在哪）。
#[test]
fn a_program_that_waits_gets_the_last_answer_of_the_turn() {
    let fake = model();
    let mut r = rig("w-answer", &fake, false);
    let s = r.chat("你好");
    let to = r.short(s);
    for (ask, want) in [("甲：好", "好了，结尾是中文"), ("甲：图", PAINTED), ("甲：长的", &*"很长的回答😀，".repeat(20_000))] {
        let child = r.awaited(s, ask);
        let got = r.outcome(child);
        assert!(got == format!("{}{want}\n退出 0\n", sent(&to, false)), "{ask}：{}", got.chars().take(300).collect::<String>());
    }
    assert!(r.core.callers.is_empty() && r.mail(s).len() == 3);
    r.same_reopened(s);
}

/// 对方正忙：信跟着下一次请求走，等的是读到它的那个回合；前面说过的一段不算，几个人等同一个回合的都给同一段。
#[test]
fn several_waiting_for_a_busy_session_all_get_the_same_answer() {
    let fake = model();
    let mut r = rig("w-busy", &fake, false);
    let s = r.chat("你好");
    let to = r.short(s);
    r.core.prompt(s, "人：要等的", &mut r.lp);
    r.pump(started);
    let all = [r.awaited(s, "一"), r.awaited(s, "二😀")];
    r.idle_for(50);
    assert_eq!((r.core.callers.len(), r.turns_ended()), (2, 1), "还没有读到");
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    for child in all {
        assert_eq!(r.outcome(child), format!("{}好了，结尾是中文\n退出 0\n", sent(&to, true)));
    }
    assert_eq!((r.turns_ended(), r.mail(s).len()), (2, 2));
}

/// 读到信的回合里先重试了一次，又太长压了一次：都不算结束，照常等着。
#[test]
fn a_retry_and_a_compaction_do_not_end_the_wait() {
    let fake = model();
    let mut r = rig("w-long", &fake, false);
    r.core.second_ms = SECOND_MS;
    opt::TAIL_TOKENS.set(0);
    let s = r.chat("你好");
    let to = r.short(s);
    let child = r.awaited(s, "甲：忙");
    assert_eq!(r.outcome(child), format!("{}好了，结尾是中文\n退出 0\n", sent(&to, false)));
    assert!(super::retry::retries(&r.seen).len() == 1 && kinds(&r.log_lines(s)).contains(&"compact".into()) && r.turns_ended() == 2, "{:#?}", r.seen);
}

/// 读到信的回合刚结束，接着就有别的事：另一封信马上开了下一回合，等着的预设换上了（`end` 后面又记几行），说好先压缩的压了起来。拿到的都是自己那一回合的，
/// 不等到下一回合。
#[test]
fn what_follows_the_turn_at_once_does_not_change_the_answer() {
    let go = Arc::new(AtomicBool::new(false));
    let gate = go.clone();
    let fake = serve(move |req, _| {
        let (_, said) = last_message(&body_of(req));
        if !said.contains("慢的") || said.contains("后一封") {
            return Canned::whole(text_reply("后一封的回答"));
        }
        jobs::until("放行", || gate.swap(false, Relaxed));
        Canned::whole(text_reply("慢的答完了😀"))
    });
    let mut r = rig("w-next", &fake, false);
    opt::TAIL_TOKENS.set(0);
    let s = r.chat("你好");
    let to = r.short(s);
    for (k, next) in ["信", "预设", "压缩"].into_iter().enumerate() {
        let slow = r.awaited(s, "甲：慢的");
        r.spin(|core, _| core.callers[0].held().unwrap().1);
        match next {
            "预设" => assert!(r.core.set_preset(s, "bare", false, &mut r.lp)),
            "压缩" => assert!(r.core.compact_then(s, "full", false, &mut r.lp)),
            _ => {}
        }
        let after = r.awaited(s, "乙：后一封");
        go.store(true, Relaxed);
        assert_eq!(r.outcome(slow), format!("{}慢的答完了😀\n退出 0\n", sent(&to, false)), "{next}");
        assert_eq!(r.outcome(after), format!("{}后一封的回答\n退出 0\n", sent(&to, true)), "{next}");
        assert_eq!(r.turns_ended(), 3 + 2 * k, "{next}");
        assert_eq!(kinds(&r.log_lines(s)).contains(&"compact".into()), next == "压缩");
    }
}

/// 不成的几种，各说各的，都退 1。
#[test]
fn what_went_wrong_is_told_to_the_one_that_waits() {
    let fake = model();
    let mut r = rig("w-wrong", &fake, false);
    (opt::RETRIES.set(1), opt::BAD_REPLY_RETRIES.set(0));
    let s = r.chat("你好");
    let (to, sent) = (r.short(s), sent(&r.short(s), false));
    let child = r.awaited(s, "甲：出错");
    assert_eq!(r.outcome(child), format!("{sent}{to} stopped on an error: HTTP 401: 密钥不对😀\n退出 1\n"));
    let child = r.awaited(s, "甲：只想不说");
    assert_eq!(r.outcome(child), format!("{sent}{to} has finished the turn without a text answer.\n退出 1\n"));
    // 人打断。
    let child = r.awaited(s, "甲：要等的");
    r.pump(started);
    r.core.cancel(s, &mut r.lp);
    assert_eq!(r.outcome(child), format!("{sent}{to} was interrupted before it finished the turn that read the message.\n退出 1\n"));
    // 答完的那一刻日志被外面换掉了：不拿别的字当回答。
    let path = r.dir.join("data/sessions").join(r.core.id(s)).join("log.jsonl");
    let child = r.awaited(s, "甲：要等的");
    r.pump(|seen| seen.iter().filter(|l| l.contains("title=\"跑一下😀\"")).count() == 2);
    let n = r.turns_ended();
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.lp.timer(0, TICK);
    let old = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, old.replacen("你好", "被改过的一句，比原来长", 1)).unwrap();
    let got = r.outcome(child);
    assert!(got.ends_with("退出 1\n") && !got.contains("命令跑完了") && r.turns_ended() == n + 1, "{got}");
    assert!(r.core.callers.is_empty());
}

/// 排着的时候按了 `/stop`：它不再为这封信开回合，说清楚信还留着；下一次说话照样读到，只读一次。
#[test]
fn a_stopped_session_keeps_the_message_and_says_so() {
    let fake = model();
    let mut r = rig("w-stop", &fake, false);
    let s = r.chat("你好");
    let to = r.short(s);
    let kept = format!("{}{to} did not read the message: it was stopped, closed, opened in another window, or could not write its log. The message is kept and will be read later; do not send it again.\n退出 1\n", sent(&to, true));
    r.core.prompt(s, "人：要等的", &mut r.lp);
    r.pump(started);
    let child = r.awaited(s, "排着的😀");
    assert!(r.core.stop(s, &mut r.lp));
    assert_eq!(r.outcome(child), kept);
    disk::wait();
    assert_eq!((r.mail(s).len(), r.inbox(s).len(), r.inbox(s).last().map(|n| &**n)), (0, 2, Some(door::STOPPED)), "信，和记着它的那个文件");
    r.talk(s, "再说一句");
    disk::wait();
    assert_eq!((r.mail(s).len(), r.inbox(s).len()), (1, 0));
    // 登记好、排着的时候窗口关了：同一句。
    r.core.prompt(s, "人：要等的", &mut r.lp);
    r.pump(|seen| seen.iter().filter(|l| l.contains("title=\"跑一下😀\"")).count() == 2);
    let child = r.awaited(s, "又一封");
    let id = r.core.id(s).to_owned();
    r.core.halt(s, &mut r.lp);
    r.restart();
    r.lp = Loop::new();
    assert!(r.lp.signals(&[sys::SIGCHLD]));
    assert_eq!(r.outcome(child), kept);
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.arrived(s, 2);
    assert!(r.inbox(s).is_empty());
}

/// 会话移到别的窗口去接着做：等的人知道那边读到了，回答在那边。
#[test]
fn a_session_that_moves_to_another_window_ends_the_wait() {
    let fake = model();
    let mut r = rig("w-move", &fake, false);
    let (s, here) = (r.chat("你好"), r.new_session());
    let to = r.short(s);
    r.core.hold(here, here, &mut r.lp);
    let child = r.awaited(s, "甲：要等的");
    r.pump(started);
    assert_eq!(r.asked(s), Ok([0, 0]));
    assert_eq!(r.outcome(child), format!("{}{to} did not finish the turn that read the message: it was closed, opened in another window, or could not write its log.\n退出 1\n", sent(&to, false)));
}

/// 没有开着的不投，说可以改用哪条命令；登记以后、投信以前被结束的，对方马上放掉它，什么都没有收到；等着的时候被结束的也是，回合照常做完。
#[test]
fn a_waiter_that_leaves_is_let_go_and_a_closed_session_gets_nothing() {
    let fake = model();
    let mut r = rig("w-gone", &fake, false);
    let s = r.chat("你好");
    let dir = r.dir.join("data/sessions").join(r.core.id(s));
    let line = {
        let name = door::name();
        let (d, n) = (dir.clone(), name.clone());
        let ask = std::thread::spawn(move || door::wait(&d, &n).unwrap().ok().unwrap());
        r.spin(|core, _| core.callers.iter().any(|c| c.held().is_some()));
        ask.join().unwrap()
    };
    drop(line);
    r.spin(|core, _| core.callers.is_empty());
    std::fs::write(r.dir.join("note.sh"), "echo $$ > pid; exec \"$@\"\n").unwrap();
    let child = r.tool(&format!("VIA='sh note.sh'; tool send_message {} 甲：要等的 --wait", r.short(s)));
    r.pump(started);
    assert!(r.tool("kill -9 \"$(cat pid)\"").wait().unwrap().success());
    r.outcome(child);
    r.spin(|core, _| core.callers.is_empty());
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.arrived(s, 1);
    assert_eq!(field(r.log_lines(s).iter().rfind(|l| l.starts_with("{\"k\":\"assistant\"")).unwrap(), &["text"]), "命令跑完了😀");
    // 名额满了、旧版的程序不会答：都不投。
    let held: Vec<_> = (0..opt::CONNECTIONS.get()).map(|k| {
        let line = sys::dial(&dir, false).unwrap();
        sys::send(sys::raw(&line), format!("{{\"id\":1,\"method\":\"_yujian/wait\",\"params\":{{\"letter\":\"{k}\"}}}}\n").as_bytes());
        line
    }).collect();
    r.spin(|core, _| core.callers.len() == held.len());
    let to = r.short(s);
    let child = r.tool(&format!("tool send_message {to} 满了 --wait; echo \"退出 $?\""));
    assert_eq!(r.outcome(child), format!("32 programs are already waiting for answers from the program that has {to} open, the most it allows (tool.connections). The message was not sent.\n退出 1\n"));
    // 等的人再多，会话自己的命令照样连得上来。
    assert!(r.ran(s, "tool list").contains("send_message: "));
    drop(held);
    r.spin(|core, _| core.callers.is_empty());
    let most = opt::CONNECTIONS.get();
    opt::CONNECTIONS.set(1);
    let line = sys::dial(&dir, false).unwrap();
    sys::send(sys::raw(&line), b"{\"id\":1,\"method\":\"_yujian/wait\",\"params\":{\"letter\":\"a\"}}\n");
    r.spin(|core, _| core.callers.iter().any(|c| c.held().is_some()));
    let child = r.tool(&format!("tool send_message {to} 满了 --wait; echo \"退出 $?\""));
    assert_eq!(r.outcome(child), format!("1 program is already waiting for an answer from the program that has {to} open, the most it allows (tool.connections). The message was not sent.\n退出 1\n"));
    drop(line);
    r.spin(|core, _| core.callers.is_empty());
    opt::CONNECTIONS.set(most);
    r.restart();
    disk::wait();
    let child = r.tool(&format!("tool send_message {to} 在吗 --wait; echo \"退出 $?\""));
    assert_eq!(r.outcome(child), format!("{to} is not open. The message was not sent. To continue the session from here: testhost ask --resume {to}\n退出 1\n"));
    let ear = sys::listen(&dir);
    let old = std::thread::spawn(move || {
        while sys::ready(ear, false, 5000) > 0 {
            let (line, _) = sys::accept(ear).unwrap();
            sys::ready(sys::raw(&line), false, -1);
            if sys::recv(sys::raw(&line), &mut [0; 512]) > 0 {
                sys::send(sys::raw(&line), b"{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":-32601,\"message\":\"method not found\"}}\n");
                return;
            }
        }
    });
    let child = r.tool(&format!("tool send_message {to} 在吗 --wait; echo \"退出 $?\""));
    assert_eq!(r.outcome(child), format!("{to} is open in an older version of this program that cannot report the answer. The message was not sent.\n退出 1\n"));
    old.join().unwrap();
    assert!(!dir.join(door::INBOX).exists() || std::fs::read_dir(dir.join(door::INBOX)).unwrap().next().is_none());
}

/// 对方停着，门前排满了：等回答的、会话自己的命令都等着，不当成没有开着，它转起来就答。等着的时候它关了，说没有开着，什么都不投；
/// 不等的已经存下，再打开时读到，只有一封。
#[test]
fn a_full_door_is_waited_at_until_there_is_room_or_nobody() {
    let fake = model();
    let mut r = rig("w-crowd", &fake, false);
    let s = r.chat("你好");
    let (id, to) = (r.core.id(s).to_owned(), r.short(s));
    let dir = r.dir.join("data/sessions").join(&id);
    let crowd = || {
        let mut held = Vec::new();
        let why = loop {
            match sys::dial(&dir, false) {
                Ok(line) if held.len() < 1000 => held.push(line),
                got => break got.err().map(|e| e.kind()),
            }
        };
        assert!(why == Some(ErrorKind::WouldBlock) && held.len() > 8, "{why:?} {}", held.len());
        held
    };
    let wait = format!("tool send_message {to} 甲：好 --wait; echo \"退出 $?\"");
    let held = crowd();
    let mut child = r.tool(&wait);
    let own = std::thread::spawn({
        let dir = dir.clone();
        move || door::ask(&dir, "_yujian/tools", "{}")
    });
    // 够它们起来、连一次的了；还没有连的，后面照样等得到。
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(child.try_wait().unwrap().is_none() && !own.is_finished(), "不等就走了");
    drop(held);
    assert_eq!(r.outcome(child), format!("{}好了，结尾是中文\n退出 0\n", sent(&to, false)));
    while !own.is_finished() {
        r.idle_for(5);
    }
    assert!(own.join().unwrap().is_some() && r.mail(s).len() == 1);

    let held = crowd();
    let mut child = r.tool(&wait);
    let mut now = r.tool(&format!("tool send_message {to} 乙：好"));
    assert!(now.wait().unwrap().success(), "排满了也不等");
    let mut said = String::new();
    now.stdout.take().unwrap().read_to_string(&mut said).unwrap();
    assert_eq!(said, sent(&to, false));
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(child.try_wait().unwrap().is_none(), "不等就走了");
    r.restart();
    disk::wait();
    assert_eq!(r.outcome(child), format!("{to} is not open. The message was not sent. To continue the session from here: testhost ask --resume {to}\n退出 1\n"));
    drop(held);
    assert_eq!(std::fs::read_dir(dir.join(door::INBOX)).unwrap().count(), 1);
    r.lp = Loop::new();
    assert!(r.lp.signals(&[sys::SIGCHLD]));
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    r.arrived(s, 2);
    assert!(r.mail(s)[1].2.contains("乙：好") && r.inbox(s).is_empty());
}

/// 答完了，等的那一头还没有读回来，会话就被删了：说删掉了，不说日志被改过。
#[test]
fn an_answer_whose_session_was_deleted_meanwhile_is_told_as_that() {
    let fake = model();
    let mut r = rig("w-deleted", &fake, false);
    let s = r.chat("你好");
    let (to, dir) = (r.short(s), r.dir.join("data/sessions").join(r.core.id(s)));
    r.restart();
    disk::wait();
    // 开着会话的一头照样子演：答应了，信到了，删掉，再说答好了。
    let ear = sys::listen(&dir);
    let owner = std::thread::spawn(move || {
        while sys::ready(ear, false, 5000) > 0 {
            let (line, _) = sys::accept(ear).unwrap();
            sys::ready(sys::raw(&line), false, -1);
            if sys::recv(sys::raw(&line), &mut [0; 512]) > 0 {
                sys::send(sys::raw(&line), b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n");
                jobs::until("信到了", || std::fs::read_dir(dir.join(door::INBOX)).is_ok_and(|mut d| d.next().is_some()));
                std::fs::remove_file(dir.join("log.jsonl")).unwrap();
                sys::send(sys::raw(&line), b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"end\":[100,20],\"assistant\":[0,0]}}\n");
                return;
            }
        }
    });
    let child = r.tool(&format!("tool send_message {to} 在吗 --wait; echo \"退出 $?\""));
    let got = r.outcome(child);
    owner.join().unwrap();
    assert_eq!(got, format!("{}{to} has been deleted.\n退出 1\n", sent(&to, false)));
}

/// 会话里的 AI 用不了它，报错说该怎么做；它看到的说明里没有这个参数，和外面看到的只差这几行。
#[test]
fn the_model_of_a_session_cannot_wait_and_is_not_told_of_it() {
    let fake = runner();
    let mut r = rig("w-inside", &fake, false);
    let (a, b) = (r.chat("我是甲"), r.chat("我是乙"));
    let to = r.short(b);
    let said = r.ran(a, &format!("tool send_message {to} 在吗 --wait; echo \"退出 $?\""));
    assert_eq!(said, "testhost tool: --wait works only outside a session. To get an answer here, ask for it in the message; the other session replies with send_message. Run \"$TESTHOST_BIN\" tool send_message --help\n退出 2\n");
    assert_eq!(r.ran(a, &format!("tool send_message {to} -- --wait")), format!("Message sent to {to}.\n"), "`--` 后面的是消息");
    let inside = r.ran(a, "tool send_message --help");
    let form = "Usage: \"$TESTHOST_BIN\" tool send_message --to <string> --message <string>\n\nSend a message to another session.\nAn idle or closed session starts a turn with it; a closed one that cannot be opened receives it when reopened.\n\nParameters:\n  --to <string>, required\n      A subagent's job id like j1, parent, or a session id.\n  --message <string>, required\n      Not blank.\n\nValues";
    assert!(inside.starts_with(form) && !inside.contains("--wait"), "{inside}");
    assert_eq!(r.ran(a, "tool help send_message"), inside);
    let child = r.tool("tool send_message --help; echo; tool list");
    let outside = r.outcome(child);
    let (help, list) = outside.split_once("\n\nsend_message: ").unwrap();
    let more: Vec<&str> = help.lines().filter(|l| !inside.contains(l)).collect();
    assert!(more.len() == 3 && more[0].ends_with(" --message <string> [--wait]") && more[1] == "  --wait" && more[2].starts_with("      Wait for the turn"), "{more:?}");
    assert!(!list.contains("--wait"), "{list}");
    r.arrived(b, 1);
    assert_eq!(r.mail(b)[0].2, wrapped(&r.short(a), "--wait"));
}
