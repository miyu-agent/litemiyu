//! 帮手（`session/aide.rs`），`session_tests.rs` 的一个子模块。帮手那一头由测试自己扮，或者是一个脚本。
use super::*;
use crate::base::door::{pair, receive};
use crate::core::session::mail::Caller;

const ASK: &[u8] = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"_yujian/aide\"}\n";

impl Rig {
    /// 进程 `pid` 连进会话 `s` 的门，说了一句要帮手：交回它那一头。
    fn call_in(&mut self, s: SessionId, pid: u32) -> sys::Pipe {
        let (Some(near), Some(far)) = pair() else { panic!() };
        ev::nonblock(sys::raw(&far));
        sys::send(sys::raw(&near), ASK);
        self.core.callers.push(Caller::by(far, pid, s.0));
        self.core.knocked(s.0 as usize, &mut self.lp);
        assert!(self.core.callers.is_empty(), "不管成不成，这边都不再拿着它");
        near
    }

    /// 同 [`heard`]，等的时候循环照转：交出去的那一份，macOS 上是循环放手的（见 [`ev::Loop::lend`]）。
    #[track_caller]
    fn hears(&mut self, line: &sys::Pipe) -> String {
        for _ in 0..1000 {
            if sys::ready(sys::raw(line), false, 0) > 0 {
                break;
            }
            self.lp.timer(10, WATCHDOG);
            self.lp.wait(&mut Vec::new());
        }
        heard(line)
    }
}

/// 从 `line` 读到的一次；断开了的是空的。等的时候来了信号（帮手正好退出）的接着等。
#[track_caller]
fn heard(line: &sys::Pipe) -> String {
    let ready = (0..10).any(|_| sys::ready(sys::raw(line), false, 10_000) > 0);
    assert!(ready);
    let mut buf = [0; 4096];
    let n = sys::recv(sys::raw(line), &mut buf);
    String::from_utf8(buf[..n.max(0) as usize].to_vec()).unwrap()
}

/// 一千次：每次帮手收到的都是那条连接本身，两头直接说话；帮手关了它，命令那一头当场就断开，所以这边没有留下一份。
#[test]
fn a_thousand_connections_pass_through_and_none_stays() {
    let mut r = rig("a-pass", &serve(|_, _| Canned::whole(text_reply("好"))), false);
    let s = r.new_session();
    let pid = jobs::spawn(&mut r, s, "sleep 300");
    let (ours, theirs) = pair();
    r.core.aide = ours;
    let (theirs, dir) = (theirs.unwrap(), r.core.sessions[s.0 as usize].dir.to_string_lossy().into_owned());
    for k in 0..1000 {
        let near = r.call_in(s, pid);
        let mut buf = [0; 4096];
        let (n, line) = receive(sys::raw(&theirs), &mut buf);
        assert_eq!(core::str::from_utf8(&buf[..n as usize]).unwrap(), format!("\x1e{{\"dir\":\"{dir}\",\"preset\":{{\"name\":\"full\"}}}}\n"));
        let line = line.unwrap();
        sys::send(sys::raw(&line), format!("第 {k} 次😀").as_bytes());
        assert_eq!(heard(&near), format!("第 {k} 次😀"));
        sys::send(sys::raw(&near), b"back");
        assert_eq!(heard(&line), "back");
        drop(line);
        assert_eq!(r.hears(&near), "", "只有帮手拿着另一头");
    }
}

/// 头一次要的时候才起；它没了，下一次再起一个；会话的预设跟着过去。不是会话起的命令要不到，没有装的说得出来。
#[test]
fn the_helper_starts_on_demand_and_again_after_it_is_gone() {
    static AT: std::sync::Mutex<PathBuf> = std::sync::Mutex::new(PathBuf::new());
    let mut r = rig("a-start", &serve(|_, _| Canned::whole(text_reply("好"))), false);
    let s = r.new_session();
    let pid = jobs::spawn(&mut r, s, "sleep 300");
    let no = |said: String| assert!(said.contains("\"code\":-32603") && crate::base::json::valid(&said), "{said}");
    let near = r.call_in(s, pid);
    no(heard(&near));
    r.core.conf.aide = Some(|| AT.lock().unwrap().clone());
    *AT.lock().unwrap() = r.dir.join("没有😀");
    let near = r.call_in(s, pid);
    no(heard(&near));
    assert!(r.core.aide.is_none());
    // 读一行、记下来就退出：没有描述符可收，那条连接也就断了。
    let (at, log) = (r.dir.join("helper"), r.dir.join("log"));
    std::fs::write(&at, format!("#!/bin/sh\nhead -n 1 <&1 >> '{}'\n", log.display())).unwrap();
    assert!(std::process::Command::new("chmod").arg("+x").arg(&at).status().unwrap().success());
    *AT.lock().unwrap() = at;
    // 测试进程自己不是会话起的。
    let near = r.call_in(s, std::process::id());
    assert!(heard(&near).contains("\"code\":-32601") && r.core.aide.is_none() && !log.exists());
    super::super::keep(&mut r.core.sessions[s.0 as usize], "{\"name\":\"甲\",\"unlisted\":false,\"features\":{\"x\":true}}");
    for n in 1..=2 {
        let near = r.call_in(s, pid);
        assert_eq!(r.hears(&near), "", "没有人收的那条连接断开了");
        assert_eq!(heard(r.core.aide.as_ref().unwrap()), "", "它退出了");
        let said = std::fs::read_to_string(&log).unwrap();
        assert_eq!(said.lines().count(), n, "{said}");
        assert!(said.lines().all(|l| l.contains("\"preset\":{\"name\":\"甲\",\"unlisted\":false,")), "{said}");
    }
}

/// 重新读配置：起过的告诉它一句；没有起过的不为这个起一个，已经没了的、不听了的也不碍事，会话接着用。
#[test]
fn a_helper_is_told_when_the_configuration_is_read_again() {
    let mut r = rig("a-config", &serve(|_, _| Canned::whole(text_reply("好"))), false);
    let s = r.new_session();
    let again = |r: &mut Rig| r.core.renew(Conf { data: r.dir.join("data"), aide: Some(|| panic!("起了一个")), ..Conf::at(&r.dir) });
    again(&mut r);
    assert!(r.core.aide.is_none());
    let (ours, theirs) = pair();
    r.core.aide = ours;
    let theirs = theirs.unwrap();
    again(&mut r);
    assert_eq!(heard(&theirs), "\x1e{\"config\":true}\n");
    // 和一条连接前后脚到的，各是各的一行，连接跟着自己的那一行。
    let pid = jobs::spawn(&mut r, s, "sleep 300");
    again(&mut r);
    let near = r.call_in(s, pid);
    let (mut all, mut line) = (Vec::new(), None);
    while line.is_none() {
        let mut buf = [0; 4096];
        let (n, came) = receive(sys::raw(&theirs), &mut buf);
        all.extend_from_slice(&buf[..n as usize]);
        line = came;
    }
    assert!(all.starts_with(b"\x1e{\"config\":true}\n\x1e{\"dir\":"));
    sys::send(sys::raw(&line.unwrap()), "它的😀".as_bytes());
    assert_eq!(heard(&near), "它的😀");
    // 不听了的排满了，不等它。
    while sys::ready(sys::raw(r.core.aide.as_ref().unwrap()), true, 0) > 0 {
        again(&mut r);
    }
    again(&mut r);
    drop(theirs);
    again(&mut r);
    assert!(r.core.aide.is_some());
}

/// 上层给会话的一格：跟着它和它派的子代理的连接一起到帮手手上，它们的命令看得到那个变量，别的会话都没有；换了、没有了，说一声。里面的密钥哪个文件里都没有。
#[test]
fn what_a_session_is_given_goes_with_its_commands_only() {
    const CELL: &str = "[{\"env\":\"sk-给的密钥😀\"}]";
    const ASKED: &str = "echo \"看到 ${TESTHOST_GIVEN-没有}\"";
    let fake = super::kids::workers();
    let mut r = rig("a-cell", &fake, false);
    let (a, b) = (r.new_session(), r.new_session());
    let (ours, theirs) = pair();
    r.core.aide = ours;
    let theirs = theirs.unwrap();
    ev::nonblock(sys::raw(&theirs));
    let said = |r: &mut Rig, s: SessionId| {
        let pid = jobs::spawn(r, s, "sleep 300");
        drop(r.call_in(s, pid));
        heard(&theirs)
    };
    assert!(!said(&mut r, a).contains("given"));
    assert!(r.core.carry(a, CELL, c"TESTHOST_GIVEN=1"));
    // 它派的，和子代理再派的：编号在 `meta.json` 里。
    let root = r.core.sessions[a.0 as usize].dir.parent().unwrap().to_owned();
    let mut up = r.core.id(a).to_owned();
    let kids = ["01890a5d-ac96-774b-bcce-b302099a8057", "01890a5d-ac96-774b-bcce-b302099a8058"].map(|id| {
        std::fs::create_dir_all(root.join(id)).unwrap();
        std::fs::write(root.join(id).join("meta.json"), format!(r#"{{"id":"{id}","cwd":"/","parent":"{up}","job":"j7","depth":1}}"#)).unwrap();
        std::fs::write(root.join(id).join("log.jsonl"), "{\"k\":\"user\",\"text\":\"做\",\"at\":1}\n").unwrap();
        up = id.into();
        r.core.load_session(id, &mut r.lp).unwrap()
    });
    let from = r.core.sessions[a.0 as usize].dir.to_string_lossy().into_owned();
    for s in [a, kids[0], kids[1]] {
        assert!(said(&mut r, s).ends_with(&format!(",\"given\":{CELL},\"from\":\"{from}\"}}\n")));
        assert!(r.ran(s, ASKED).contains("看到 1"));
    }
    assert!(!said(&mut r, b).contains("given"));
    assert!(r.ran(b, ASKED).contains("看到 没有"));
    for (s, want) in [(a, "看到 1"), (b, "看到 没有")] {
        r.seen.clear();
        r.core.say(s, super::bang::bang(ASKED), &mut r.lp);
        r.pump(ended);
        let lines = r.log_lines(s);
        assert!(field(lines.iter().rfind(|l| l.contains("\"shell\":")).unwrap(), &["output"]).contains(want), "{want}");
    }
    disk::wait();
    for s in [a, kids[0], kids[1]] {
        for f in std::fs::read_dir(&r.core.sessions[s.0 as usize].dir).unwrap() {
            let path = f.unwrap().path();
            assert!(!String::from_utf8_lossy(&std::fs::read(&path).unwrap_or_default()).contains("sk-"), "{}", path.display());
        }
    }
    // 和以前一样的不说；换了的、没有了的说一声。太长的不收，以前的也不留着。
    assert!(r.core.carry(a, CELL, c"TESTHOST_GIVEN=1"));
    assert_eq!(sys::ready(sys::raw(&theirs), false, 0), 0);
    assert!(r.core.carry(a, "[1]", c"TESTHOST_GIVEN=1"));
    assert_eq!(heard(&theirs), format!("\x1e{{\"gone\":\"{from}\"}}\n"));
    assert!(!r.core.carry(a, &"长".repeat(Core::GIVEN), c"TESTHOST_GIVEN=1"));
    assert_eq!(heard(&theirs), format!("\x1e{{\"gone\":\"{from}\"}}\n"));
    assert!(!r.core.carry(a, "[\"\x1e\"]", c"TESTHOST_GIVEN=1"), "行的开头用的字，原文里不能有");
    assert!(r.ran(kids[1], ASKED).contains("看到 没有") && !said(&mut r, a).contains("given"));
}

/// 帮手一时不收、排满了：要的那一条听到一句“忙”就断开，不另起一个，也不等。写进去一半的由下一行的开头收尾。它收下以后，带着一格的、没有带的会话都照常。
#[test]
fn a_helper_that_is_behind_is_not_replaced() {
    let mut r = rig("a-full", &serve(|_, _| Canned::whole(text_reply("好"))), false);
    let (a, b) = (r.new_session(), r.new_session());
    let pids = [a, b].map(|s| jobs::spawn(&mut r, s, "sleep 300"));
    r.core.conf.aide = Some(|| panic!("另起了一个"));
    let (ours, theirs) = pair();
    r.core.aide = ours;
    let theirs = theirs.unwrap();
    ev::nonblock(sys::raw(&theirs));
    assert!(r.core.carry(a, &format!("[\"{}\"]", "x".repeat(Core::GIVEN - 4)), c"TESTHOST_GIVEN=1"));
    let round = |r: &mut Rig, s: SessionId, pid| {
        // 交了的那几条一直没有回话，头一条没有交成的当场就说。
        let (mut given, mut said) = (Vec::new(), String::new());
        while said.is_empty() {
            assert!(given.len() < 5000);
            let near = r.call_in(s, pid);
            if sys::ready(sys::raw(&near), false, 0) > 0 { said = heard(&near) } else { given.push(near) }
        }
        assert!(said.contains("\"code\":-32001") && crate::base::json::valid(&said), "{said}");
        assert!(!given.is_empty());
        // 都收下：每一条连接跟着的是自己那一行，写了一半的后面接着别的。
        let (mut all, mut lines) = (Vec::new(), Vec::new());
        loop {
            let mut buf = [0; 4096];
            let (n, came) = receive(sys::raw(&theirs), &mut buf);
            if n <= 0 {
                break;
            }
            all.extend_from_slice(&buf[..n as usize]);
            lines.extend(came);
        }
        let whole = all.split(|&c| c == 0x1e).skip(1).filter(|l| l.ends_with(b"\n")).count();
        assert_eq!(whole, given.len());
        assert!(lines.len() - whole <= 1, "至多一条写了一半");
        for (line, near) in lines.iter().zip(&given) {
            sys::send(sys::raw(line), "它的😀".as_bytes());
            assert_eq!(heard(near), "它的😀");
        }
    };
    for _ in 0..2 {
        round(&mut r, a, pids[0]);
        round(&mut r, b, pids[1]);
    }
    let near = r.call_in(b, pids[1]);
    let mut buf = [0; 4096];
    let (n, line) = receive(sys::raw(&theirs), &mut buf);
    assert!(buf[..n as usize].starts_with(b"\x1e{\"dir\":") && !buf[..n as usize].windows(7).any(|w| w == b"\"given\""));
    sys::send(sys::raw(&line.unwrap()), b"ok");
    assert_eq!(heard(&near), "ok");
}

/// 有一条长的还没有读走：几十个字节的一句仍然放得下，不能因为系统说“不能写”就不说。真的排满的不等。
#[test]
fn a_short_word_gets_past_a_long_line() {
    let mut r = rig("a-tell", &serve(|_, _| Canned::whole(text_reply("好"))), false);
    let (a, b) = (r.new_session(), r.new_session());
    let pid = jobs::spawn(&mut r, a, "sleep 300");
    let (ours, theirs) = pair();
    r.core.aide = ours;
    let theirs = theirs.unwrap();
    ev::nonblock(sys::raw(&theirs));
    assert!(r.core.carry(a, &format!("[\"{}\"]", "x".repeat(Core::GIVEN - 4)), c"TESTHOST_GIVEN=1"));
    assert!(r.core.carry(b, "[1]", c"TESTHOST_GIVEN=1"));
    let near = r.call_in(a, pid);
    assert!(r.core.carry(b, "", c""));
    r.core.renew(Conf { data: r.dir.join("data"), ..Conf::at(&r.dir) });
    let mut all = Vec::new();
    loop {
        let mut buf = [0; 4096];
        match receive(sys::raw(&theirs), &mut buf).0 {
            n @ 1.. => all.extend_from_slice(&buf[..n as usize]),
            _ => break,
        }
    }
    let all = String::from_utf8(all).unwrap();
    let from = r.core.sessions[b.0 as usize].dir.to_string_lossy().into_owned();
    assert!(all.ends_with(&format!("}}\n\x1e{{\"gone\":\"{from}\"}}\n\x1e{{\"config\":true}}\n")), "{}", &all[all.len() - 200..]);
    drop(near);
}
