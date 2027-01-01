//! 退出时在跑的回合有计划地停下，重开以后接着做。

use super::*;

impl Rig {
    /// 程序退出、再起来：换成同一个数据目录上新的 [`Core`]，会话照原来的编号打开。
    fn again(&mut self, id: &str) -> SessionId {
        disk::wait();
        let conf = Conf { route: self.core.conf.route.clone(), data: self.dir.join("data"), ..Conf::default() };
        self.core = Core::with(conf);
        self.seen.clear();
        let s = self.core.load_session(id, &mut self.lp).unwrap();
        self.spin(|core, _| !core.loading(s));
        s
    }

    fn raw(&self, id: &str) -> String {
        disk::wait();
        std::fs::read_to_string(self.dir.join("data/sessions").join(id).join("log.jsonl")).unwrap()
    }
}

/// 最后一个请求里从第 `from` 条起的消息：谁说的、说了什么。
fn told(fake: &Fake, from: usize) -> Vec<(String, String)> {
    let body = fake.bodies().pop().unwrap();
    let at = |i: usize, k: &str| field(&body, &["messages", &i.to_string(), k]);
    (from..).map(|i| (at(i, "role"), at(i, "content"))).take_while(|m| m.0 != "<none>").collect()
}

const STOPPED: &str = "<turn-ended reason=\"restarted\">A planned restart of TestHost stopped this turn.</turn-ended>\n";

/// 停在哪一步都一样：说到一半的字、跑到一半的命令、没轮到的调用、排着的话都在日志里，重开以后不用人说话就接着做完。
#[test]
fn a_turn_stopped_by_quitting_goes_on_when_the_session_is_opened_again() {
    let calls = [("c1", "shell", &*shell_args("echo $$ > pid; echo 起来了; sleep 60", "")), ("c2", "shell", &*shell_args("echo 不该跑 > ran", ""))].map(|c| (c.0, c.1, c.2.to_owned()));
    let fake = serve(move |req, _| {
        let body = body_of(req);
        match () {
            _ if body.contains("turn-ended") => Canned::whole(text_reply("接着做完了😀")),
            _ if body.contains("说一半") => Canned { parts: vec![b"HTTP/1.1 200 OK\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"\xe5\x89\x8d\xe5\x8d\x8a\xe6\x88\xaa\"}}]}\n\n".to_vec()], gap_ms: 0, hold: true },
            _ => Canned::whole(call_reply(&[(calls[0].0, calls[0].1, &calls[0].2), (calls[1].0, calls[1].1, &calls[1].2)])),
        }
    });
    let mut r = rig("p-stop", &fake, false);
    // 说到一半。
    let s = r.new_session();
    r.core.prompt(s, "说一半", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("前半截")));
    let id = r.core.id(s).to_owned();
    r.core.halt(SessionId(0), &mut r.lp);
    assert_eq!((kinds(&r.log_lines(s)).join(" "), field(&r.log_lines(s)[2], &["reason"])), ("user assistant end".into(), "restarted".into()));
    let s = r.again(&id);
    assert!(!r.core.busy(s) && r.core.carry_on(s, &mut r.lp) && r.core.busy(s) && !r.core.carry_on(s, &mut r.lp));
    r.pump(ended);
    assert_eq!(told(&fake, 1), [("assistant".into(), "前半截".into()), ("user".into(), STOPPED.into())]);
    assert_eq!(kinds(&r.log_lines(s)).join(" "), "user assistant end resume assistant end");
    assert_eq!((r.seen[0].as_str(), r.core.carry_on(s, &mut r.lp)), ("0 text \"接着做完了😀\"", false));

    // 命令跑到一半，后面还有一条，人又说了一句。
    let s = r.new_session();
    r.core.prompt(s, "跑两条", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text=\"起来了\\n\"")));
    r.core.prompt(s, "再补一句😀", &mut r.lp);
    let id = r.core.id(s).to_owned();
    let pid = std::fs::read_to_string(r.dir.join("work/pid")).unwrap();
    r.core.halt(SessionId(0), &mut r.lp);
    // 杀掉了，进程过一眨眼才没有。
    r.spin(|_, _| !crate::base::peek::alive(pid.trim().parse().unwrap()));
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines).join(" "), "user assistant tool tool user end");
    assert_eq!([2, 3].map(|i| field(&lines[i], &["output"])), ["TestHost restarted before the call finished. It may have been partly done.\n", "TestHost restarted before the call ran.\n"]);
    let s = r.again(&id);
    assert!(r.core.carry_on(s, &mut r.lp));
    r.pump(ended);
    let got = told(&fake, 2);
    assert_eq!(got.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["tool", "tool", "user"]);
    assert!(got[2].1.ends_with(&format!("再补一句😀\n{STOPPED}")), "{got:?}");
    assert!(!r.dir.join("work/ran").exists());
    // 撤回的是最后一句和它以后的，接着做的那一截跟着它。
    assert_eq!(r.core.undo(s, &mut r.lp).map(|w| w.flat()).as_deref(), Some("再补一句😀"));
    assert_eq!(kinds(&r.log_lines(s)).join(" "), "user assistant tool tool user end resume assistant end withdraw");

    // 刚说完就退：请求还没有发。
    let s = r.new_session();
    r.core.prompt(s, "说完就退", &mut r.lp);
    let (id, n) = (r.core.id(s).to_owned(), fake.bodies().len());
    r.core.halt(SessionId(0), &mut r.lp);
    let s = r.again(&id);
    assert!(r.core.carry_on(s, &mut r.lp));
    r.pump(ended);
    assert_eq!(fake.bodies().len(), n + 1);
    assert_eq!(r.core.undo(s, &mut r.lp).map(|w| w.flat()).as_deref(), Some("说完就退"), "撤回的是一整轮");
    assert_eq!(kinds(&r.log_lines(s)).join(" "), "user end resume assistant end withdraw");
}

/// 说完了的、撤回到一轮中间的、什么都没说过的、还没读完的：退出时日志不多写一个字，重开也不自己说话。
#[test]
fn quitting_a_session_that_is_doing_nothing_writes_nothing() {
    let args = shell_args("echo 好", "");
    let fake = serve(move |_, n| Canned::whole(if n == 1 { call_reply(&[("c1", "shell", &args)]) } else { text_reply("好") }));
    let mut r = rig("p-idle", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "头一句", &mut r.lp);
    r.pump(ended);
    let id = r.core.id(s).to_owned();
    let silent = |r: &mut Rig, id: &str| {
        let was = r.raw(id);
        r.core.halt(SessionId(0), &mut r.lp);
        assert_eq!(r.raw(id), was);
        let s = r.again(id);
        assert!(!r.core.carry_on(s, &mut r.lp) && !r.core.busy(s));
        assert_eq!(r.raw(id), was);
        s
    };
    let s = silent(&mut r, &id);
    r.core.prompt(s, "第二句", &mut r.lp);
    r.pump(ended);
    r.core.undo(s, &mut r.lp).unwrap();
    silent(&mut r, &id);
    let blank = r.new_session();
    r.core.halt(SessionId(0), &mut r.lp);
    assert_eq!(r.core.log(blank).len(), 0);
    // 大的，才读了头一块。
    let s = r.open_with(&big_log(4));
    let id = r.core.id(s).to_owned();
    let was = r.raw(&id);
    assert!(r.core.loading(s));
    r.core.halt(SessionId(0), &mut r.lp);
    assert_eq!(r.raw(&id), was);
    assert_eq!(fake.bodies().len(), 3);
}

/// 列出来的里面，会话 `id` 怎么样了。
fn shown(core: &mut Core, id: &str) -> Live {
    super::meta::listed(core).iter().find(|m| m.id == id).unwrap().live
}

/// 列会话的时候看得出哪个退出时没有做完，不读日志：停下以后别处又写过的、截短了的、接着做过的不算；出错的、你打断的、做完了的、突然没了的、子代理的，
/// 打开也不会接着做，都没有。
#[test]
fn the_list_tells_which_sessions_will_go_on_when_opened() {
    let fake = serve(move |req, _| match last_message(&body_of(req)).1 {
        said if said.contains("停") => Canned { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true },
        said if said.contains("错") => Canned::whole(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 2\r\n\r\n{}".to_vec()),
        _ => Canned::whole(text_reply("好😀")),
    });
    let mut r = rig("p-shown", &fake, false);
    let ids = ["停在一半😀", "做完", "出错", "打断：停", "没了：停"].map(|said| {
        let s = r.new_session();
        r.core.prompt(s, said, &mut r.lp);
        r.spin(|core, _| if said.contains("停") { core.busy(s) && core.log(s).len() > 0 } else { !core.busy(s) });
        if said.starts_with("打断") {
            r.core.cancel(s, &mut r.lp);
            r.spin(|core, _| !core.busy(s));
        }
        r.core.id(s).to_owned()
    });
    disk::wait();
    // 突然没了的：日志、`meta.json` 都是停下以前的。
    let gone = r.dir.join("data/sessions").join(&ids[4]);
    let was = ["log.jsonl", "meta.json"].map(|f| (f, std::fs::read(gone.join(f)).unwrap()));
    r.core.halt(SessionId(0), &mut r.lp);
    disk::wait();
    was.iter().for_each(|(f, text)| std::fs::write(gone.join(f), text).unwrap());
    let ended = Core::with(Conf::default());
    drop(core::mem::replace(&mut r.core, ended));
    // 它们的日志在写盘的线程里才关上。
    disk::wait();
    let list = |r: &Rig| ids.each_ref().map(|id| shown(&mut r.other(), id));
    use Live::{Closed, Halted};
    assert_eq!(list(&r), [Halted, Closed, Closed, Closed, Closed]);
    // 停下以后又长了一行、断电短了一行：都不是那时候的样子了。
    let log = r.dir.join("data/sessions").join(&ids[0]).join("log.jsonl");
    let text = std::fs::read_to_string(&log).unwrap();
    let cut = &text[..text[..text.len() - 1].rfind('\n').unwrap() + 1];
    for (now, want) in [(text.clone() + "{\"k\":\"note\"}\n", Closed), (cut.into(), Closed), (text.clone(), Halted)] {
        std::fs::write(&log, now).unwrap();
        assert_eq!(list(&r)[0], want);
    }
    // 接着做，又退出：还是没有做完。开着的时候照开着的写。
    let s = r.again(&ids[0]);
    assert!(r.core.carry_on(s, &mut r.lp));
    r.spin(|core, _| core.busy(s) && core.log(s).entries().last().is_some_and(|e| e.n == log::RESUME));
    disk::wait();
    assert_eq!(list(&r)[0], Live::Elsewhere);
    r.core.halt(s, &mut r.lp);
    disk::wait();
    drop(core::mem::replace(&mut r.core, Core::with(Conf::default())));
    assert_eq!(list(&r)[0], Halted);
    let meta = std::fs::read_to_string(log.with_file_name("meta.json")).unwrap();
    assert_eq!(field(&meta, &["halted"]), std::fs::metadata(&log).unwrap().len().to_string());
    // 打开了、没有接着做，只改个名字：还接得上，记号还在。
    let s = r.again(&ids[0]);
    r.core.rename(s, "改名😀");
    disk::wait();
    drop(core::mem::replace(&mut r.core, Core::with(Conf::default())));
    assert_eq!(list(&r)[0], Halted);
    // 说完一轮，这一格就没有了。
    let s = r.again(&ids[0]);
    r.talk(s, "做完它");
    disk::wait();
    let halted = || std::fs::read_to_string(log.with_file_name("meta.json")).unwrap().contains("halted");
    assert!(!halted());
    // 停下的这个核心还接着用的也一样。
    r.core.prompt(s, "再停一次", &mut r.lp);
    r.spin(|core, _| core.busy(s));
    r.core.halt(s, &mut r.lp);
    disk::wait();
    assert!(halted());
    r.talk(s, "做完它");
    disk::wait();
    assert!(!halted());
}

/// 眼前的和在后台的都在跑：都停下，`--continue` 接着的是眼前那一个，不管是哪一个先开的。
#[test]
fn quitting_with_two_running_leaves_the_one_on_the_screen_the_latest() {
    let fake = serve(|_, _| Canned { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true });
    let mut r = rig("p-two", &fake, false);
    for here in [0, 1] {
        let two = ["甲", "乙😀"].map(|said| {
            let s = r.new_session();
            r.core.prompt(s, said, &mut r.lp);
            s
        });
        let ids = two.map(|s| r.core.id(s).to_owned());
        r.spin(|core, _| two.iter().all(|&s| core.busy(s)));
        disk::wait();
        // 同一毫秒里写下的分不出先后。
        std::thread::sleep(std::time::Duration::from_millis(2));
        r.core.halt(two[here], &mut r.lp);
        for id in &ids {
            assert!(r.raw(id).lines().last().unwrap().contains("\"restarted\""), "{}", r.raw(id));
        }
        // 两个都看得出没有做完。
        disk::wait();
        assert!(ids.iter().all(|id| crate::core::meta::read(&r.dir.join("data/sessions").join(id), true).unwrap().0.live == Live::Halted));
        assert_eq!(crate::core::meta::last(&r.dir.join("data/sessions")).as_ref(), Some(&ids[here]));
    }
}

/// 眼前的闲着，别的会话在后台刚说完：退出时 `--continue` 接着的是眼前的，和退出时写出来的那条命令是同一个。它自己的日志、`meta.json` 和别的会话都不动，
/// 列表里照最后有过动静的排。还没有读完的照记；没有说过话的、说过的都撤掉了的不记。几个窗口里，后退出的那个算数。
#[test]
fn quitting_makes_the_session_on_the_screen_the_latest() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = rig("p-here", &fake, false);
    let root = r.dir.join("data/sessions");
    let last = || crate::core::meta::last(&root).unwrap();
    // 同一毫秒里写下的分不出先后。
    let later = || std::thread::sleep(std::time::Duration::from_millis(2));
    let [one, two] = ["甲", "乙，结尾是表情😀"].map(|said| {
        let s = r.new_session();
        r.talk(s, said);
        disk::wait();
        later();
        s
    });
    let ids = [one, two].map(|s| r.core.id(s).to_owned());
    let files = |id: &str| ["log.jsonl", "meta.json"].map(|f| std::fs::read_to_string(root.join(id).join(f)).unwrap());
    let (was, other) = (files(&ids[0]), files(&ids[1]));
    assert_eq!(last(), ids[1]);
    // 新开的还没有说过话：不记，最近的还是乙。
    let blank = r.new_session();
    r.core.halt(blank, &mut r.lp);
    disk::wait();
    assert_eq!((last(), files(&ids[1]), std::fs::read_dir(&root).unwrap().count()), (ids[1].clone(), other.clone(), 2));
    assert_eq!(r.core.resumable(one).unwrap().0, ids[0]);
    r.core.halt(one, &mut r.lp);
    disk::wait();
    assert_eq!((last(), files(&ids[0])), (ids[0].clone(), was));
    assert_eq!(files(&ids[1]), other);
    let [first, second] = &ids;
    assert_eq!(super::meta::listed(&mut r.other()).iter().map(|m| m.id.clone()).collect::<Vec<_>>(), [second.clone(), first.clone()]);
    // 两个窗口：谁后退出接着谁，和谁先开的、谁说得晚没有关系。
    r.restart();
    disk::wait();
    let mut b = r.other();
    let s = [r.core.load_session(&ids[0], &mut r.lp).unwrap(), b.load_session(&ids[1], &mut r.lp).unwrap()];
    for first in [0, 1] {
        for at in [first, 1 - first] {
            later();
            [&mut r.core, &mut b][at].halt(s[at], &mut r.lp);
            disk::wait();
            assert_eq!(last(), ids[at]);
        }
    }
    drop(b);
    // 说过的都撤掉了，接不上：不记。
    r.core.undo(s[0], &mut r.lp).unwrap();
    disk::wait();
    let was = files(&ids[0]);
    std::fs::write(r.dir.join("data/recent"), format!("-\n{second}\n{first}\n")).unwrap();
    r.core.halt(s[0], &mut r.lp);
    disk::wait();
    assert!(r.core.resumable(s[0]).is_none() && files(&ids[0]) == was && last() == ids[1]);
    // 大的，才读了头一块就退出。
    let big = "019b3bbc-fd40-7000-8000-000000000000";
    std::fs::create_dir_all(root.join(big)).unwrap();
    std::fs::write(root.join(big).join("log.jsonl"), big_log(4)).unwrap();
    std::fs::write(root.join(big).join("meta.json"), "{\"updated\":5,\"cwd\":\"/别处😀\"}").unwrap();
    let s = r.core.load_session(big, &mut r.lp).unwrap();
    assert!(r.core.loading(s) && last() != big);
    r.core.halt(s, &mut r.lp);
    disk::wait();
    assert_eq!(last(), big);
}

/// 停一次，最多自己接着做一次：接着做的请求发出去以后又突然没了的，下次打开补一条 `aborted`，等人说话。换过模型的记在结束行后面，照样接着做；
/// 后来撤回过的不接着做。旧版写的 `end restarted` 一样认。
#[test]
fn a_stopped_turn_goes_on_by_itself_only_once() {
    let fake = serve(|_, _| Canned { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true });
    let mut r = rig("p-once", &fake, false);
    let user = |text: &str| format!("{{\"k\":\"user\",\"context\":\"<env/>\\n\",\"text\":\"{text}\",\"at\":1766233800000}}\n");
    let end = "{\"k\":\"end\",\"reason\":\"restarted\",\"at\":1766233801000}\n";
    let model = "{\"k\":\"model\",\"model\":\"供应商/别的\",\"at\":1766233802000}\n";
    let said = "{\"k\":\"assistant\",\"text\":\"好\",\"at\":1766233803000}\n";
    let done = "{\"k\":\"end\",\"reason\":\"completed\",\"at\":1766233804000}\n";
    let resume = "{\"k\":\"resume\",\"at\":1766233805000}\n";
    let note = "{\"k\":\"note\",\"said\":{\"key\":\"message/paused\",\"fields\":{\"hops\":5}},\"at\":1766233805000}\n";
    let on = |r: &mut Rig, log: String| {
        let s = r.open_with(log.as_bytes());
        r.spin(|core, _| !core.loading(s));
        (r.core.carry_on(s, &mut r.lp), s)
    };
    let q = user("做一件事😀");
    let (yes, s) = on(&mut r, format!("{q}{end}"));
    assert!(yes);
    let id = r.core.id(s).to_owned();
    r.spin(|_, _| fake.bodies().len() == 1);
    let s = r.again(&id);
    assert_eq!(kinds(&r.log_lines(s)).join(" "), "user end resume end");
    assert_eq!((field(&r.log_lines(s)[3], &["reason"]), r.core.carry_on(s, &mut r.lp)), ("aborted".into(), false));
    for (log, want, rows) in [
        (format!("{q}{end}{model}"), true, "user end model resume"),
        (format!("{q}{end}{resume}"), false, "user end resume end"),
        (format!("{q}{end}{resume}{said}{done}"), false, "user end resume assistant end"),
        (format!("{q}{end}{}{said}{done}{{\"k\":\"revert\",\"to\":2,\"at\":1}}\n{{\"k\":\"unrevert\",\"to\":2,\"at\":1}}\n", user("后来说的")), false, "user end user assistant end revert unrevert"),
        // 停下的那一轮撤掉了；停下以后又说过一轮、撤掉了那一轮。
        (format!("{q}{end}{{\"k\":\"withdraw\",\"skip\":[[0,2]]}}\n"), false, "user end withdraw"),
        (format!("{q}{end}{}{said}{done}{{\"k\":\"withdraw\",\"skip\":[[2,5]]}}\n", user("后来说的")), false, "user end user assistant end withdraw"),
        (format!("{q}{}", end.replace("restarted", "interrupted")), false, "user end"),
        (format!("{q}{}", end.replace("restarted", "aborted")), false, "user end"),
        (q.clone(), false, "user end"),
        // 一轮的中间、结束行的后面有只给人看的一行，都不碍事。
        (format!("{q}{note}"), false, "user note end"),
        (format!("{q}{end}{note}"), true, "user end note resume"),
    ] {
        let (yes, s) = on(&mut r, log.clone());
        assert_eq!((yes, kinds(&r.log_lines(s)).join(" ").as_str()), (want, rows), "{log}");
        r.core.cancel(s, &mut r.lp);
        r.spin(|core, _| !core.busy(s));
    }
    // 不认识的行不进请求：有没有它，发的一样。
    let sent = [String::new(), resume.into()].map(|mark| {
        let s = r.open_with(format!("{q}{said}{done}{mark}").as_bytes());
        r.spin(|core, _| !core.loading(s));
        let n = fake.bodies().len();
        r.core.prompt(s, "接着说", &mut r.lp);
        r.spin(|_, _| fake.bodies().len() > n);
        let last = fake.bodies().pop().unwrap();
        last.replace(r.core.id(s), "编号")
    });
    assert_eq!(sent[0], sent[1]);
}

/// 旧版把不叫醒模型的回报（退出时停掉的后台命令、上一回没跑完的）写在最后一轮后面：那一轮走完了，不补 `aborted`，不接着做，看一眼又退出的日志
/// 一个字节不变，别的窗口看它是空闲的。一轮走到一半时来的、叫醒了模型的，那一轮还是没有走完。
#[test]
fn reports_the_old_version_wrote_after_the_last_turn_are_not_a_turn() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = rig("p-lm-quiet", &fake, false);
    let q = "{\"k\":\"user\",\"text\":\"开一条😀\",\"at\":1766233800000}\n";
    let call = "{\"k\":\"assistant\",\"calls\":[{\"id\":\"b1\",\"name\":\"shell\",\"args\":\"{\\\"command\\\":\\\"make\\\",\\\"run_in_background\\\":true}\"}],\"at\":1766233800001}\n";
    let tool = "{\"k\":\"tool\",\"id\":\"b1\",\"name\":\"shell\",\"ok\":true,\"output\":\"Started j1\\n\",\"said\":{\"key\":\"shell/background\",\"fields\":{\"job\":\"j1\"}},\"at\":1766233800002}\n";
    let end = |why: &str| format!("{{\"k\":\"assistant\",\"text\":\"开好了\",\"at\":1766233800003}}\n{{\"k\":\"end\",\"reason\":\"{why}\",\"at\":1766233800004}}\n");
    let report = |more: &str| format!("{{\"k\":\"user\",\"text\":\"<command-ended job=\\\"j1\\\" title=\\\"编译\\\" reason=\\\"restarted\\\">\\nRan for 9 ms.\\nOutput:\\n第1行😀\\n</command-ended>\\n\",\"job\":\"j1\",\"report\":\"restarted\",\"ms\":9{more},\"at\":1766233800005}}\n");
    let (quiet, woke, off) = (report(",\"quiet\":true"), report(""), "{\"k\":\"loop\",\"on\":false,\"at\":1766233800006}\n");
    for (log, over) in [
        (format!("{q}{call}{tool}{}{quiet}", end("completed")), true),
        (format!("{q}{call}{tool}{}{off}{quiet}", end("restarted")), true),
        (format!("{q}{call}{tool}{}{quiet}{quiet}{off}", end("interrupted")), true),
        (format!("{q}{call}{tool}{}{woke}", end("completed")), false),
        (format!("{q}{call}{tool}{quiet}"), false),
        // 命令派出了子代理、还没有完，程序就没了。
        (format!("{q}{call}{}1\",\"title\":\"数文件😀\",\"session\":\"01a2\"}}}},\"at\":1766233800002}}\n", log::SENT), false),
    ] {
        let s = r.open_with(log.as_bytes());
        r.spin(|core, _| !core.loading(s));
        let id = r.core.id(s).to_owned();
        assert!(!r.core.carry_on(s, &mut r.lp));
        if !over {
            assert_eq!(field(r.log_lines(s).last().unwrap(), &["reason"]), "aborted", "{log}");
            continue;
        }
        r.spin(|core, _| core.sessions[s.0 as usize].ear > 0);
        assert_eq!(crate::core::door::state(&r.dir.join("data/sessions").join(&id)), crate::core::door::State::Idle, "{log}");
        r.core.halt(s, &mut r.lp);
        assert_eq!(r.raw(&id), log);
        let s = r.again(&id);
        assert!(!r.core.carry_on(s, &mut r.lp));
        // 刚说完就按了停的，话还给人。
        r.core.prompt(s, "说错了", &mut r.lp);
        r.core.cancel(s, &mut r.lp);
        r.settle(s);
        assert_eq!(r.core.withdraw(s, &mut r.lp).map(|w| w.flat()).as_deref(), Some("说错了"));
        let n = fake.bodies().len();
        r.talk(s, "怎么样了");
        let body = fake.bodies().split_off(n).concat();
        assert_eq!(["<command-ended", "aborted"].map(|w| body.matches(w).count()), [log.matches("quiet").count(), 0], "{log}{body}");
        assert_eq!(r.core.undo(s, &mut r.lp).map(|w| w.flat()).as_deref(), Some("怎么样了"));
    }
}

/// 撤到了一轮的中间的，别的窗口看它也是空闲的。
#[test]
fn a_session_taken_back_to_the_middle_of_a_turn_is_idle() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = rig("p-mid", &fake, false);
    let log = concat!(
        "{\"k\":\"user\",\"text\":\"看看😀\"}\n{\"k\":\"assistant\",\"calls\":[{\"id\":\"b1\",\"name\":\"shell\",\"args\":\"{\\\"command\\\":\\\"ls\\\"}\"}]}\n",
        "{\"k\":\"tool\",\"id\":\"b1\",\"name\":\"shell\",\"ok\":true,\"output\":\"\"}\n{\"k\":\"user\",\"text\":\"插一句\"}\n{\"k\":\"assistant\",\"text\":\"好\"}\n",
        "{\"k\":\"end\",\"reason\":\"completed\"}\n{\"k\":\"withdraw\",\"skip\":[[3,6]]}\n"
    );
    let s = r.open_with(log.as_bytes());
    r.spin(|core, _| !core.loading(s) && core.sessions[s.0 as usize].ear > 0);
    let id = r.core.id(s).to_owned();
    assert_eq!((r.raw(&id).as_str(), crate::core::door::state(&r.dir.join("data/sessions").join(&id))), (log, crate::core::door::State::Idle));
}

/// 退出时还在跑的后台命令：停掉，跟着下一句话告诉模型它是跟着程序停的、跑了多久、输出了什么；人先停掉的照说是人停的。撤回的还是最后说的那一句，
/// 不自己开回合，只看了一眼又退出的日志不变。有一轮停在一半的，接着做时就告诉它。突然没了的说不准，照旧说 `aborted`。
#[test]
fn background_commands_stopped_by_quitting_say_so() {
    let two = ["第一条", "第二条😀"].map(|said| super::jobs::bg(&format!("echo {said}; exec sleep 300"))).to_vec();
    let fake = serve(move |req, _| {
        let last = last_message(&body_of(req));
        match () {
            _ if last.0 == "user" && last.1.contains("开两条") => Canned::whole(super::jobs::calls(&two)),
            _ if last.1.contains("讲到一半") && !last.1.contains("turn-ended") => Canned { parts: vec!["HTTP/1.1 200 OK\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"前半截\"}}]}\n\n".into()], gap_ms: 0, hold: true },
            _ => Canned::whole(text_reply("好")),
        }
    });
    let mut r = rig("p-jobs", &fake, false);
    // 开两条、都有了输出；说一句 `then`（空的不说）；人停掉头一条，它的回报还没有交给模型。
    let begin = |r: &mut Rig, then: &str| {
        let s = r.new_session();
        r.talk(s, "头一句");
        r.talk(s, "开两条");
        r.spin(|core, _| core.jobs.iter().all(|j| j.bytes > 9));
        if !then.is_empty() {
            r.core.prompt(s, then, &mut r.lp);
            r.spin(|core, seen| !core.busy(s) || seen.iter().any(|l| l.contains("前半截")));
        }
        r.core.stop_jobs(s, (1, 1), Some(true), &mut r.lp);
        r.spin(|core, _| core.jobs.len() == 1);
        (s, r.core.id(s).to_owned(), r.log_lines(s).len(), r.core.jobs[0].pid())
    };
    // 最后一个请求的最后一条消息，用了多久换成 `N`。
    let heard = |fake: &Fake| last_message(fake.bodies().last().unwrap()).1.lines().map(|l| if l.starts_with("Ran for ") { "Ran for N ms.\n".into() } else { format!("{l}\n") }).collect::<String>();
    let ended = |n: u32, how: &str, said: &str| format!("<command-ended job=\"j{n}\" title=\"跑一下😀\" reason=\"{how}Ran for N ms.\nOutput:\n{said}\n</command-ended>\n");
    let both = ended(1, "stopped\">\nThe user stopped this.\n", "第一条") + &ended(2, "restarted\">\n", "第二条😀");

    let (s, id, n, pid) = begin(&mut r, "");
    r.core.halt(s, &mut r.lp);
    r.spin(|_, _| !super::jobs::alive(pid));
    assert_eq!(kinds(&r.log_lines(s)[n..]), ["user", "user", "withdraw"]);
    let (was, sent) = (r.raw(&id), fake.bodies().len());
    for _ in 0..2 {
        let s = r.again(&id);
        assert!(!r.core.carry_on(s, &mut r.lp) && !r.core.busy(s));
        r.core.halt(s, &mut r.lp);
        assert_eq!((r.raw(&id), fake.bodies().len()), (was.clone(), sent), "只看了一眼");
    }
    let s = r.again(&id);
    r.talk(s, "接着说😀");
    assert!(heard(&fake).ends_with(&format!("接着说😀\n{both}")), "{}", heard(&fake));
    let was = r.raw(&id);
    r.core.halt(s, &mut r.lp);
    assert_eq!(r.raw(&id), was, "都交给模型了");

    // 最后一轮照旧撤得掉，回报还在。
    let (_, id, ..) = begin(&mut r, "最后说的😀");
    r.core.halt(SessionId(0), &mut r.lp);
    let s = r.again(&id);
    assert_eq!(r.core.undo(s, &mut r.lp).map(|w| w.flat()).as_deref(), Some("最后说的😀"));
    r.talk(s, "换一句");
    assert!(heard(&fake).ends_with(&format!("换一句\n{both}")), "{}", heard(&fake));

    // 说到一半：回报写在结束行前面，重开以后接着做。
    let (s, id, n, _) = begin(&mut r, "讲到一半");
    r.core.halt(s, &mut r.lp);
    assert_eq!(kinds(&r.log_lines(s)[n..]), ["assistant", "user", "user", "end"]);
    let s = r.again(&id);
    assert!(r.core.carry_on(s, &mut r.lp));
    r.settle(s);
    assert!(heard(&fake).ends_with(&format!("{both}{STOPPED}")), "{}", heard(&fake));

    // 没有照常退出过。
    let (_, id, ..) = begin(&mut r, "");
    let s = r.again(&id);
    let was = r.raw(&id);
    r.core.halt(s, &mut r.lp);
    assert_eq!(r.raw(&id), was);
    let s = r.again(&id);
    r.talk(s, "怎么样了");
    assert_eq!((heard(&fake).matches("reason=\"aborted\"").count(), heard(&fake).matches("Ran for").count()), (2, 0));
}

/// 退出时命令已经写出来、事件循环还没有读的，回报里也有。
#[test]
fn output_not_read_yet_when_quitting_is_in_the_report() {
    let args = super::jobs::bg("until [ -e go ]; do sleep 0.01; done; seq 9000; echo 最后一行😀; touch done; exec sleep 300");
    let fake = serve(move |_, n| Canned::whole(if n == 0 { super::jobs::calls(core::slice::from_ref(&args)) } else { text_reply("好") }));
    let mut r = rig("p-unread", &fake, false);
    let s = r.new_session();
    r.talk(s, "开一条");
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    let done = r.dir.join("work/done");
    super::jobs::until("都写进管道了", || done.exists());
    r.core.halt(s, &mut r.lp);
    let lines = r.log_lines(s);
    assert!(field(&lines[lines.len() - 2], &["text"]).ends_with("9000\n最后一行😀\n</command-ended>\n"), "{lines:?}");

    // 自己刚退出、还没有轮到收尾的，照它自己的结果说。
    drop(r);
    let fake = serve(move |_, n| Canned::whole(if n == 0 { super::jobs::calls(&[super::jobs::bg("until [ -e go ]; do sleep 0.01; done; exit 3")]) } else { text_reply("好") }));
    let mut r = rig("p-unwaited", &fake, false);
    let s = r.new_session();
    r.talk(s, "开一条");
    let pid = r.core.jobs[0].pid();
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    super::jobs::until("退出了", || super::jobs::state(pid) == Some('Z'));
    r.core.halt(s, &mut r.lp);
    let lines = r.log_lines(s);
    assert_eq!([&["reason"], &["exit"]].map(|k| field(&lines[lines.len() - 2], k)), ["exited", "3"]);
}

/// 人按了停、核心还没有轮到就退出的（`Ctrl+C`、`Ctrl+D` 在同一批里到）：照人说的停，以后不自己接着做。
#[test]
fn a_turn_stopped_by_the_person_stays_stopped_however_quickly_they_leave() {
    let fake = serve(|_, _| Canned { parts: vec!["HTTP/1.1 200 OK\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"前半截\"}}]}\n\n".into()], gap_ms: 0, hold: true });
    let mut r = rig("p-both", &fake, false);
    for all in [false, true] {
        let s = r.new_session();
        r.core.prompt(s, "做一件事😀", &mut r.lp);
        r.pump(|seen| seen.iter().any(|l| l.contains("前半截")));
        if all {
            r.core.stop(s, &mut r.lp);
        } else {
            r.core.cancel(s, &mut r.lp);
        }
        let id = r.core.id(s).to_owned();
        r.core.halt(s, &mut r.lp);
        disk::wait();
        assert_eq!(crate::core::meta::read(&r.dir.join("data/sessions").join(&id), true).unwrap().0.live, Live::Closed);
        let s = r.again(&id);
        assert_eq!((kinds(&r.log_lines(s)).join(" "), field(&r.log_lines(s)[2], &["reason"])), ("user assistant end".into(), "interrupted".into()));
        assert!(!r.core.carry_on(s, &mut r.lp) && !r.core.busy(s));
    }
    // 叫停的是 `/compact`，后面排着的话还没有交给模型：留在日志里，不自己发出去。
    let user = |text: &str| format!("{{\"k\":\"user\",\"context\":\"<env/>\\n\",\"text\":\"{text}\",\"at\":1766233800000}}\n{{\"k\":\"assistant\",\"text\":\"好\"}}\n{{\"k\":\"end\",\"reason\":\"completed\"}}\n");
    let s = r.open_with((user("头一句") + &user("第二句，结尾是中文")).as_bytes());
    while r.core.loading(s) {
        r.round();
    }
    super::compact::keep_nothing();
    assert!(r.core.compact(s, "", &mut r.lp) && r.core.compacting(s));
    r.core.prompt(s, "排着的😀", &mut r.lp);
    r.core.cancel(s, &mut r.lp);
    let (id, n) = (r.core.id(s).to_owned(), fake.bodies().len());
    r.core.halt(s, &mut r.lp);
    let s = r.again(&id);
    let lines = r.log_lines(s);
    assert_eq!((kinds(&lines[6..]).join(" "), field(&lines[7], &["reason"])), ("user end".into(), "interrupted".into()));
    assert!(!r.core.carry_on(s, &mut r.lp) && fake.bodies().len() == n);
}

/// 接着做的那一次还没有等到一个字，人又照常退出：还没有做完，下次打开再接着做。每退出一次至多一次。
#[test]
fn leaving_again_before_the_first_word_goes_on_the_next_time_too() {
    let fake = serve(|_, _| Canned { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true });
    let mut r = rig("p-early", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "做一件事😀", &mut r.lp);
    let id = r.core.id(s).to_owned();
    r.spin(|_, _| fake.bodies().len() == 1);
    r.core.halt(s, &mut r.lp);
    for n in 2..4 {
        let s = r.again(&id);
        assert!(r.core.carry_on(s, &mut r.lp), "第 {n} 次");
        r.spin(|_, _| fake.bodies().len() == n);
        r.core.halt(s, &mut r.lp);
    }
    let s = r.again(&id);
    assert_eq!(kinds(&r.log_lines(s)).join(" "), "user end resume end resume end");
    assert_eq!(r.core.undo(s, &mut r.lp).map(|w| w.flat()).as_deref(), Some("做一件事😀"));
}
