//! 给关着的会话发信，在发信的这一头打开它（`session/mail.rs` 的 `welcome`；`session_tests.rs` 的一个子模块）。
use super::mail::{runner, wrapped, TOOL};
use super::*;
use crate::core::door::{self, State};

impl Rig {
    /// 会话 `s` 记下编号、关掉，别的照样开着；交回它的编号。
    fn put_away(&mut self, s: SessionId) -> String {
        let id = self.core.id(s).to_owned();
        self.core.release(&id, &mut self.lp).unwrap();
        disk::wait();
        let dir = self.core.session_dir(&id);
        sys::hushed(&dir);
        assert!(door::state(&dir) == State::Closed);
        id
    }

    /// 开着的会话里编号是 `id` 的。
    fn at(&self, id: &str) -> Option<SessionId> {
        self.core.sessions.iter().position(|s| s.id == id).map(|i| SessionId(i as u32))
    }

    /// 都停下来，信也看完了。
    fn still(&mut self) {
        self.spin(|core, _| core.sessions.iter().all(|s| s.idle() && !s.roused() && s.door.as_ref().is_none_or(|d| !d.behind())));
        disk::wait();
    }
}

const OPENED: &str = "it has been opened in the background and is working on it.";

/// AI 发给关着的会话：在这里打开，它答完；发信的一头知道打开了。头不收的、配置里关掉的，字和从前一样，信留着。
#[test]
fn a_message_opens_a_closed_session_where_it_was_sent() {
    let fake = runner();
    let mut r = rig("wk-open", &fake, false);
    let [a, b] = [r.chat("甲"), r.chat("乙😀")];
    let id = r.put_away(b);
    let to = id[28..].to_owned();
    let saved = format!("Message saved for {to}. {to} is not open and reads it once it is open.\n");
    assert_eq!(r.ran(a, &format!("tool send_message {to} 一")), saved);
    r.core.hosts = true;
    opt::MESSAGE_WAKE.set(0);
    assert_eq!(r.ran(a, &format!("tool send_message {to} 二")), saved);
    opt::MESSAGE_WAKE.set(1);
    assert!(r.at(&id).is_none());
    assert_eq!(r.ran(a, &format!("tool send_message {to} 三😀")), format!("Message sent to {to}. {to} was closed; {OPENED}\n"));
    r.still();
    let b = r.at(&id).unwrap();
    assert_eq!((r.core.called(), r.core.called()), (Some(b), None));
    let from = &r.core.id(a)[28..];
    let said: Vec<_> = r.mail(b).into_iter().map(|m| m.2).collect();
    assert_eq!(said, ["一", "二", "三😀"].map(|t| wrapped(from, t)));
    assert!(r.inbox(b).is_empty() && !r.core.astir(true, &mut r.lp));
    // 开着的了，再发就和平常一样。
    assert_eq!(r.ran(a, &format!("tool send_message {to} 四")), format!("Message sent to {to}.\n"));
    r.arrived(b, 4);
    r.same_reopened(b);
}

/// 说「跑：…」就跑，说「说一半」的停在一半，等接着做的时候才答完。
fn model() -> Fake {
    serve(|req, _| {
        let body = body_of(req);
        let (role, said) = last_message(&body);
        match said.rsplit_once("跑：") {
            Some((_, command)) if role == "user" => Canned::whole(call_reply(&[("c1", "shell", &shell_args(command, ""))])),
            _ if body.contains("说一半") && !body.contains("turn-ended") => stalled(&[HALF_TEXT]),
            _ => Canned::whole(text_reply("好了，结尾是中文")),
        }
    })
}

impl Rig {
    /// 会话 `s` 说到一半，程序退出了；这里重新起来，另开一个 `a` 看着。交回它的编号、`a`。
    fn left_half(&mut self) -> (String, SessionId) {
        let s = self.new_session();
        self.core.prompt(s, "说一半", &mut self.lp);
        self.pump(|seen| seen.iter().any(|l| l.contains("text ")));
        self.open(s);
        let id = self.core.id(s).to_owned();
        self.core.halt(s, &mut self.lp);
        disk::wait();
        self.restart();
        self.core.hosts = true;
        let a = self.chat("甲");
        self.core.hold(a, a, &mut self.lp);
        (id, a)
    }

    /// 会话 `a` 的模型给 `id` 发一句 `text`。
    fn tells(&mut self, a: SessionId, id: &str, text: &str) -> String {
        self.ran(a, &format!("tool send_message {} {text}", &id[28..]))
    }
}

/// 已暂停的接着做，信和工作时到的一样，跟着下一次请求走。它不是看着的，别的窗口接得走，没有说过看着哪个的头（`held` 没有）也是；
/// 人在这里打开以后就照平常的规矩。
#[test]
fn a_paused_one_goes_on_and_reads_the_message_with_its_next_request() {
    let fake = model();
    let mut r = rig("wk-half", &fake, false);
    let (id, a) = r.left_half();
    assert!(r.tells(a, &id, "接口改了😀").contains(OPENED));
    r.still();
    let b = r.at(&id).unwrap();
    let lines = r.log_lines(b);
    // 信在接着发的那一次请求以前到的，跟着它走；到得晚的在下一次。
    let all = kinds(&lines).join(" ");
    assert!(["user assistant end resume assistant end user assistant end", "user assistant end resume user assistant end"].contains(&&*all), "{lines:#?}");
    assert_eq!((field(&lines[2], &["reason"]), field(lines.last().unwrap(), &["reason"])), ("restarted".into(), "completed".into()));
    let bodies = fake.bodies();
    let last = bodies.iter().rfind(|b| b.contains("说一半")).unwrap();
    assert!(last.contains("接口改了😀") && last.contains("turn-ended"), "{last}");
    r.same_reopened(b);
    // 换一个从来不说看着哪个的头：这样打开的照样让，人打开过的不让。
    r.core.held = [u32::MAX; 2];
    assert_eq!(r.core.load_session(&id, &mut r.lp), Ok(b));
    assert_eq!(r.asked(b), Err(false));
    r.core.sessions[b.0 as usize].called = true;
    assert_eq!(r.asked(b), Ok([0, 0]));
    assert!(!r.core.seated(b));
}

/// 日志很大的：打开好了才答发信的那一头，这时在看着的会话照常说话；两个会话同时发给它，只打开一次，两封都读到。发完命令没有了的，信照样在。
#[test]
fn a_long_one_is_read_first_and_opened_only_once() {
    let fake = model();
    let mut r = rig("wk-long", &fake, false);
    let s = r.open_with(&big_log(20));
    let id = r.core.id(s).to_owned();
    r.restart();
    r.core.hosts = true;
    let [a, c] = [r.chat("甲"), r.chat("丙")];
    let home = r.core.conf.data.parent().unwrap().display().to_string();
    for (n, from) in [a, c].into_iter().enumerate() {
        r.core.prompt(from, &format!("跑：export TESTHOST_HOME='{home}'; {TOOL}tool send_message {} 第{n}封😀", &id[28..]), &mut r.lp);
    }
    r.spin(|core, _| core.sessions.iter().filter(|s| s.id == id).count() == 1);
    r.still();
    r.spin(|core, _| core.sessions.iter().all(|s| s.idle() && !s.roused()));
    disk::wait();
    for from in [a, c] {
        let out = r.log_lines(from).into_iter().find(|l| l.starts_with(r#"{"k":"tool""#)).unwrap();
        assert!(out.contains("Message sent to"), "{out}");
    }
    let b = r.at(&id).unwrap();
    let mut got: Vec<_> = r.mail(b).into_iter().map(|m| m.2).collect();
    got.sort();
    let mut want = [(a, "第0封😀"), (c, "第1封😀")].map(|(s, t)| wrapped(&r.short(s), t));
    want.sort();
    assert_eq!((got, r.inbox(b).len()), (want.to_vec(), 0));
    assert_eq!((r.core.called(), r.core.called()), (Some(b), None));
}

/// 正开在别的程序里的，送到那边，这里不打开；那个程序正要退出的，等它放开再打开。
#[test]
fn one_that_opens_elsewhere_at_that_moment_gets_it_there() {
    let fake = model();
    let mut r = rig("wk-race", &fake, false);
    let [a, b] = [r.chat("甲"), r.chat("乙")];
    let id = r.put_away(b);
    r.core.hosts = true;
    let mut far = r.other();
    far.load_session(&id, &mut Loop::new()).unwrap();
    disk::wait();
    assert_eq!(r.tells(a, &id, "一"), format!("Message sent to {}.\n", &id[28..]));
    assert!(r.at(&id).is_none() && r.core.called().is_none());
    // 没有人听了，锁还没有放开：正在退出。
    drop(far);
    disk::wait();
    let dir = r.core.session_dir(&id);
    let log = std::fs::File::open(dir.join("log.jsonl")).unwrap();
    fsx::lock(&log).unwrap();
    sys::hush(sys::listen(&dir), &dir);
    assert!(door::leaving(&dir));
    let gone = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        drop(log);
    });
    let said = r.tells(a, &id, "二😀");
    gone.join().unwrap();
    assert!(said.contains(OPENED), "{said}");
    r.still();
    let b = r.at(&id).unwrap();
    assert_eq!(r.mail(b).len(), 2);
}

/// 打不开的：说为什么，信留着；没有占着它。
#[test]
fn one_that_cannot_be_opened_keeps_the_message_and_says_why() {
    let fake = model();
    let mut r = rig("wk-bad", &fake, false);
    let [a, b] = [r.chat("甲"), r.chat("乙")];
    let (id, path) = (r.core.id(b).to_owned(), r.log_path(b));
    r.put_away(b);
    r.core.hosts = true;
    let was = std::fs::read(&path).unwrap();
    // 旧版撤回过、没有转换的：小的当场就知道，大的读到了才知道。
    for big in [false, true] {
        let mut log = if big { big_log(20) } else { was.clone() };
        log.extend_from_slice(super::old::TAKEN.as_bytes());
        std::fs::write(&path, &log).unwrap();
        fsx::cool(&path);
        let said = r.tells(a, &id, "一");
        assert_eq!(said, format!("Message saved for {0}. {0} is closed and could not be opened: {UNDONE}. It reads the message once it is open.\n", &id[28..]), "{big}");
        assert!(r.at(&id).is_none() && r.core.called().is_none() && r.core.callers.is_empty());
        fsx::lock(&std::fs::File::open(&path).unwrap()).unwrap();
    }
    assert_eq!(std::fs::read_dir(path.with_file_name(door::INBOX)).unwrap().count(), 2);
    std::fs::write(&path, &was).unwrap();
    // 原因再长也一次说得完。
    let b = r.core.welcome(&id, &mut r.lp).unwrap();
    assert_eq!(r.core.greeting(b, ""), r#"{"lack":""}"#);
    assert!((400..420).contains(&r.core.greeting(b, &"很长的原因".repeat(100)).len()));
}

/// 开着的都做完了要退出：最后看的那一眼里来了信的不退出，接着听、答完；没有的停下不再听。挂着的定时，说了要等才等。
#[test]
fn the_last_look_before_leaving_finds_a_message_that_just_came() {
    let fake = serve(|req, _| {
        let (role, said) = last_message(&body_of(req));
        Canned::whole(if role == "user" && said.contains("约一个") { call_reply(&[("w1", "schedule_wakeup", &wake_args("99999", "回来看看😀"))]) } else { text_reply("好了") })
    });
    let mut r = rig("wk-last", &fake, false);
    let b = r.chat("乙");
    let id = r.put_away(b);
    r.core.hosts = true;
    let b = r.core.welcome(&id, &mut r.lp).unwrap();
    r.still();
    // 不听的时候放的信：敲的门没有人应。
    let ear = r.core.sessions[b.0 as usize].ear;
    r.lp.del(ear);
    r.post(b, "最后一刻的😀");
    assert!(!r.core.retire(&mut r.lp));
    r.arrived(b, 1);
    r.still();
    assert!(!r.core.astir(true, &mut r.lp) && r.core.retire(&mut r.lp) && !door::knock(&r.core.session_dir(&id)));

    r.restart();
    let b = r.core.welcome(&id, &mut r.lp).unwrap();
    r.still();
    r.post(b, "约一个");
    r.arrived(b, 2);
    assert!(r.waits(b) && r.core.astir(true, &mut r.lp) && !r.core.astir(false, &mut r.lp));
}

/// 被来信打开的会话，它的命令看不到藏起来的变量，和人打开的一样；它再给别的关着的发，也在这里打开。
#[test]
fn what_it_runs_sees_what_it_would_see_in_a_window() {
    let fake = runner();
    let mut r = rig("wk-env", &fake, false);
    r.core.conf.hidden_env = "home".into();
    let [a, b, c] = [r.chat("甲"), r.chat("乙"), r.chat("丙")];
    let [b, c] = [b, c].map(|s| r.core.id(s).to_owned());
    for id in [&b, &c] {
        let s = r.at(id).unwrap();
        r.put_away(s);
    }
    r.core.hosts = true;
    let home = r.core.conf.data.parent().unwrap().display().to_string();
    // 一层套一层：甲让乙跑一条，乙再告诉丙。假模型照最后一个「跑：」分，里面的那个拆开写。
    let far = format!("跑：export TESTHOST_HOME={home}; echo HOME=[${{HOME-没有}}]; {TOOL}tool send_message {} 传到了😀; exit", &c[28..]).replace('\'', r"'\''").replace("跑：", "跑''：");
    let said = r.ran(a, &format!("tool send_message {} '{far}'", &b[28..]));
    assert!(said.contains(OPENED), "{said}");
    r.spin(|core, _| core.sessions.iter().filter(|s| s.id == c).count() == 1);
    r.still();
    r.spin(|core, _| core.sessions.iter().all(|s| s.idle() && !s.roused()));
    disk::wait();
    let (b, c) = (r.at(&b).unwrap(), r.at(&c).unwrap());
    let out = field(r.log_lines(b).iter().rfind(|l| l.starts_with(r#"{"k":"tool""#)).unwrap(), &["output"]);
    assert!(out.starts_with("HOME=[没有]\n") && out.contains(OPENED), "{out}");
    assert_eq!(r.mail(c).into_iter().map(|m| m.2).collect::<Vec<_>>(), [wrapped(&r.short(b), "传到了😀")]);
}
