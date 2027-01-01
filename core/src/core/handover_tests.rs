//! 留在后台的会话让给别的窗口（`session/handover.rs`；`session_tests.rs` 的一个子模块）。别的窗口在这里只是一条连接，和同一个数据目录上的另一个
//! [`Core`]。

use super::*;
use crate::core::door;

impl Rig {
    /// 敲会话 `s` 的门：要打开它。
    pub fn beg(&self, s: SessionId) -> sys::Pipe {
        door::beg(&self.core.session_dir(self.core.id(s))).unwrap()
    }

    /// 等那边答。
    pub fn answer(&mut self, line: &sys::Pipe) -> Result<[u64; 2], bool> {
        self.spin(|_, _| sys::ready(sys::raw(line), false, 0) > 0);
        door::heard(line)
    }

    pub fn asked(&mut self, s: SessionId) -> Result<[u64; 2], bool> {
        let line = self.beg(s);
        self.answer(&line)
    }
}

/// 说「说一半」的停在一半，别的都答完。
fn half() -> Fake {
    serve(|req, _| {
        let body = body_of(req);
        if body.contains("说一半") && !body.contains("turn-ended") { stalled(&[HALF_TEXT]) } else { Canned::whole(text_reply("做完了😀")) }
    })
}

/// 正在回答的会话 `s`，另有一个 `here`。
fn answering(r: &mut Rig) -> [SessionId; 2] {
    let [s, here] = [r.new_session(), r.new_session()];
    r.core.prompt(s, "说一半", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains("text ")));
    r.open(s);
    [s, here]
}

/// 没有界面的（从来没有说过看着哪一个）、正看着的、正要换过去的都不让；在后台的停下来，答的时候锁已经放开了，另一头接着做完，一共只多问一次。
#[test]
fn a_session_left_in_the_background_goes_to_the_window_that_asks() {
    let fake = half();
    let mut r = rig("h-move", &fake, false);
    let [s, here] = answering(&mut r);
    let id = r.core.id(s).to_owned();
    assert_eq!(r.asked(s), Err(false));
    for held in [[s, s], [here, s], [s, here]] {
        r.core.hold(held[0], held[1], &mut r.lp);
        assert_eq!(r.asked(s), Err(false), "{held:?}");
    }
    assert!(r.core.busy(s) && r.core.callers.is_empty());
    r.core.hold(here, here, &mut r.lp);
    assert_eq!(r.asked(s), Ok([0, 0]));
    // 答到的时候锁已经放开了，`meta.json` 也写好了；答过的那条连接不留在事件循环里，不会一直把它叫醒。
    let dir = r.core.session_dir(&id);
    fsx::lock(&std::fs::File::open(dir.join("log.jsonl")).unwrap()).unwrap();
    assert!(std::fs::read_to_string(dir.join("meta.json")).unwrap().contains("\"turns\":1"));
    let wakes = r.lp.wakes;
    r.idle_for(30);
    assert!(r.lp.wakes - wakes < 20, "{}", r.lp.wakes - wakes);
    // 这边还开着，那边已经打得开了；门的文件是新的那一个。
    assert!(!r.core.seated(s) && r.core.seated(here) && r.core.callers.is_empty());
    let mut b = r.other();
    b.load_session(&id, &mut Loop::new()).unwrap();
    disk::wait();
    assert!(r.core.session_dir(&id).join("sock").exists());
    assert_eq!(r.core.load_session(&id, &mut r.lp).err(), Some("the session is open in another window"));
    drop(b);
    disk::wait();
    assert_eq!(fake.bodies().len(), 1);
    r.restart();
    let s = r.core.load_session(&id, &mut r.lp).unwrap();
    let lines = r.log_lines(s);
    assert_eq!((kinds(&lines).join(" "), field(&lines[2], &["reason"])), ("user assistant end".into(), "restarted".into()));
    r.seen.clear();
    assert!(r.core.carry_on(s, &mut r.lp));
    r.pump(ended);
    assert_eq!((fake.bodies().len(), kinds(&r.log_lines(s)).join(" ")), (2, "user assistant end resume assistant end".into()));
    r.same_reopened(s);
}

/// 闲着的让出去，日志一个字不多；它的位子给了后来的会话，后来的不受影响。
#[test]
fn an_idle_one_goes_without_a_word_written() {
    let fake = half();
    let mut r = rig("h-idle", &fake, false);
    let s = r.chat("你好，结尾是表情😀");
    let here = r.new_session();
    r.core.hold(here, here, &mut r.lp);
    let path = r.log_path(s);
    let was = std::fs::read(&path).unwrap();
    assert_eq!(r.asked(s), Ok([0, 0]));
    assert!(std::fs::read(&path).unwrap() == was && !path.with_file_name("sock").exists());
    let next = r.chat("后来的😀");
    assert_eq!(next, s);
    r.idle_for(20);
    assert!(r.core.sessions[next.0 as usize].ear > 0);
    assert_eq!(fake.bodies().len(), 2);
}

/// 等不及走了的（这边停着的时候来问过）不算数，会话照常做；两个窗口一起要的，只给一个，另一个看到断开。
#[test]
fn one_who_left_gets_nothing_and_of_two_only_one_gets_it() {
    let fake = half();
    let mut r = rig("h-two", &fake, false);
    let [s, here] = answering(&mut r);
    r.core.hold(here, here, &mut r.lp);
    drop(r.beg(s));
    r.idle_for(30);
    assert!(r.core.busy(s) && r.core.callers.is_empty());
    let (gone, stays) = (r.beg(s), r.beg(s));
    drop(gone);
    assert_eq!(r.answer(&stays), Ok([0, 0]));
    // 另一个会话：都等着。
    let s = r.chat("再来😀");
    let two = [r.beg(s), r.beg(s)];
    assert_eq!(two.each_ref().map(|line| r.answer(line)), [Ok([0, 0]), Err(true)]);
}

/// 还没有读完的，读完了才让：没有说过话的日志不变，说了话的写进日志，那边接着做。正在写压缩的那一行的见 `fold_tests.rs`，有子代理、后台命令的见 `kids_tests.rs`。
#[test]
fn one_still_being_read_goes_when_it_is_read() {
    let fake = serve(|_, _| stalled(&[HALF_TEXT]));
    let mut r = rig("h-load", &fake, false);
    let big = big_log(20);
    for said in [false, true] {
        // 门由写盘的线程开，机器忙时开好以前就读完了：再打开一个。
        let mut tries = 0;
        let (s, path) = loop {
            let s = r.open_with(&big);
            let here = r.new_session();
            r.core.hold(here, here, &mut r.lp);
            r.spin(|core, _| core.sessions[s.0 as usize].ear > 0);
            if r.core.loading(s) {
                break (s, r.log_path(s));
            }
            tries += 1;
            assert!(tries < 100, "每次都是门还没有开就读完了");
        };
        if said {
            r.core.prompt(s, "读着的时候说的😀", &mut r.lp);
        }
        let line = r.beg(s);
        assert_eq!(r.answer(&line), Ok([0, 0]));
        let now = std::fs::read(&path).unwrap();
        let more = std::str::from_utf8(now.strip_prefix(&big[..]).unwrap()).unwrap();
        assert_eq!((more.is_empty(), more.contains("读着的时候说的😀"), more.contains("restarted")), (!said, said, said), "{more}");
    }
}

/// 不是在回答，可是正忙着的也让：`/compact` 正在压的、等着模型资料的，自己的命令（`!`）还在运行的。那边打开以后都不自己接着做。
#[test]
fn one_busy_with_something_else_goes_too() {
    for busy in 0..3 {
        let _back = Back;
        super::compact::keep_nothing();
        let fake = half();
        let mut r = rig(&format!("h-busy-{busy}"), &fake, false);
        let s = r.chat(&"很长的一句，结尾是表情😀".repeat(200));
        r.talk(s, "第二句");
        let here = r.new_session();
        r.open(s);
        r.core.hold(here, here, &mut r.lp);
        let was = r.log_lines(s).len();
        if busy < 2 {
            assert!(r.core.compact(s, "", &mut r.lp));
            if busy == 0 {
                // 要写摘要、模型的资料还没有取来的，停在这里等。
                r.core.sessions[s.0 as usize].st = St::Start;
            }
        } else {
            r.core.say(s, super::bang::bang("echo 开始😀; exec sleep 60"), &mut r.lp);
            r.seen.clear();
            r.pump(|seen| seen.iter().any(|l| l.contains("开始😀")));
        }
        let (id, n) = (r.core.id(s).to_owned(), fake.bodies().len());
        let line = r.beg(s);
        if busy == 0 {
            r.core.on_event(Event { token: K_DOOR | s.0 }, &mut r.lp, &mut |_, _| {});
        }
        assert!(matches!(r.answer(&line), Ok([0, 0])) && !r.core.seated(s), "{busy}");
        r.restart();
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        assert!(!r.core.carry_on(s, &mut r.lp) && r.log_lines(s).len() >= was, "{busy}");
        assert_eq!(fake.bodies().len(), n);
        r.same_reopened(s);
    }
}

/// 界面里换过来的，那边不答（`Ctrl+Z` 停着）也马上交回开在哪里，不等：人可能正打着字。没有说过看着哪一个的（ACP）照旧问一句，等一会儿。
#[test]
fn a_window_is_told_at_once_that_a_session_is_open_elsewhere() {
    let fake = half();
    let mut r = rig("h-once", &fake, false);
    let s = r.chat("你好，结尾是表情😀");
    let (id, dir) = (r.core.id(s).to_owned(), r.core.session_dir(r.core.id(s)));
    r.restart();
    disk::wait();
    let here = r.new_session();
    let log = std::fs::File::open(dir.join("log.jsonl")).unwrap();
    fsx::lock(&log).unwrap();
    let ear = sys::own(sys::listen(&dir));
    opt::LEAVING_MS.set(1200);
    for asks in [true, false] {
        let t0 = fmt::mono_ms();
        assert_eq!(r.core.load_session(&id, &mut r.lp).err(), Some("the session is open in another window"));
        assert_eq!((fmt::mono_ms() - t0 >= 200, sys::accept(sys::raw(&ear)).is_ok()), (asks, asks));
        r.core.hold(here, here, &mut r.lp);
    }
}

/// 信到了、还没有读完就让出去的：没有写进日志的信还在，那边读；写进日志了的，放开锁以前就删掉了，那边不会再读一遍。写盘的线程停着的时候也是。
#[test]
fn a_message_on_its_way_is_read_once_when_the_session_moves() {
    for stage in 0..3 {
        let fake = serve(|req, _| if body_of(req).contains("先接口😀") { stalled(&[HALF_TEXT]) } else { Canned::whole(text_reply("好了")) });
        let mut r = rig(&format!("h-mail-{stage}"), &fake, false);
        let (s, here) = (r.chat("你好"), r.new_session());
        r.core.hold(here, here, &mut r.lp);
        let (id, dir) = (r.core.id(s).to_owned(), r.core.session_dir(r.core.id(s)));
        let line = if stage == 0 {
            // 收件目录还没有看：先敲的门，再放的信。
            let line = r.beg(s);
            r.post(s, "先接口😀");
            line
        } else {
            r.letter(s, "先接口😀");
            let stuck = disk::tests::stall();
            if stage == 2 {
                r.spin(|core, _| core.log(s).entries().iter().any(|e| e.flags & log::PEER != 0));
            }
            let line = r.beg(s);
            r.spin(|core, _| !core.seated(s));
            // 一个字都还没有写进去：信还在，也不许说让开了。
            assert!(r.core.session_dir(&id).join(door::INBOX).read_dir().unwrap().count() == 1 && sys::ready(sys::raw(&line), false, 0) == 0, "{stage}");
            assert!(fsx::lock(&std::fs::File::open(dir.join("log.jsonl")).unwrap()).is_err(), "{stage}");
            disk::tests::go_on(stuck);
            line
        };
        assert_eq!(r.answer(&line), Ok([0, 0]), "{stage}");
        fsx::lock(&std::fs::File::open(dir.join("log.jsonl")).unwrap()).unwrap();
        let logged = std::fs::read_to_string(dir.join("log.jsonl")).unwrap().matches("先接口😀").count();
        assert!(logged + door::unread(&dir) == 1 && (stage < 2 || logged == 1), "{stage} {logged}");
        r.restart();
        let s = r.core.load_session(&id, &mut r.lp).unwrap();
        r.seen.clear();
        r.core.carry_on(s, &mut r.lp);
        r.pump(|seen| seen.iter().any(|l| l.contains("text ")));
        assert_eq!((r.mail(s).len(), door::unread(&dir), fake.bodies().last().unwrap().matches("先接口😀").count()), (1, 0, 1), "{stage}");
    }
}
