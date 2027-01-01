//! 会话怎么样了告诉正看着列表的窗口，做完了没有看过的记进 `meta.json`（`watch.rs`；`session_tests.rs` 的一个子模块）。
use super::mail::runner;
use super::*;
use std::fs;

/// 假的一个窗口：别的进程（1 号，一直在）的信箱。
struct Eye {
    dir: PathBuf,
    sock: sys::Fd,
}

impl Eye {
    fn of(r: &Rig, pid: &str) -> Eye {
        let dir = r.core.conf.data.join("watch").join(pid);
        fs::create_dir_all(&dir).unwrap();
        let sock = sys::mailbox(&dir);
        assert!(sock > 0);
        Eye { dir, sock }
    }

    /// 到现在为止投来的，会话只写编号的末八位。
    fn all(&self) -> Vec<String> {
        disk::wait();
        let mut buf = [0; 99];
        core::iter::from_fn(|| usize::try_from(sys::recv(self.sock, &mut buf)).ok().map(|n| String::from_utf8(buf[28.min(n - 1)..n].to_vec()).unwrap())).collect()
    }
}

impl Drop for Eye {
    fn drop(&mut self) {
        sys::close(self.sock);
    }
}

fn unseen(r: &Rig, id: &str) -> Option<u64> {
    disk::wait();
    let meta = fs::read_to_string(r.core.conf.data.join("sessions").join(id).join("meta.json")).unwrap();
    meta.split_once("\"unseen\":").map(|(_, n)| n[..1].parse().unwrap())
}

/// 开始做、做完、关上，各说一次，不重复；没有人看着的时候不建目录。没有说过话的不说。
#[test]
fn a_window_that_watches_is_told_of_every_change_once() {
    let fake = runner();
    let mut r = rig("wa-tell", &fake, false);
    let a = r.chat("甲");
    let all = r.core.conf.data.join("watch");
    disk::wait();
    assert!(!all.exists());
    let eye = Eye::of(&r, "1");
    let id = r.core.id(a).to_owned();
    let is = |n: &str| format!("{} {n}", &id[28..]);
    r.new_session();
    r.talk(a, "跑：true");
    assert_eq!(eye.all(), [is("40"), is("30")]);
    r.core.release(&id, &mut r.lp).unwrap();
    assert_eq!(eye.all(), [is("00")]);
    r.core.load_session(&id, &mut r.lp).unwrap();
    r.spin(|core, _| core.sessions.iter().all(Session::idle));
    assert_eq!(eye.all(), [is("30")]);
    drop(eye);
}

/// 自己也看着、又没有别的窗口的，不再每一轮把目录列一遍；后来开的一个招呼过一声，就照样说给它听。先开着的也收得到招呼。
#[test]
fn a_window_that_comes_later_says_hello_and_is_told() {
    let fake = runner();
    let mut r = rig("wa-later", &fake, false);
    let a = r.chat("甲");
    let is = |r: &Rig, n: &str| format!("{} {n}", &r.core.id(a)[28..]);
    r.core.listen_in(true, &mut r.lp);
    r.talk(a, "跑：true");
    let mine = r.core.conf.data.join("watch").join(std::process::id().to_string());
    // 来了、招呼了，自己的循环收没收走都一样。
    for taken in [true, false] {
        let eye = Eye::of(&r, "1");
        assert!(sys::post(&mine, b"+"));
        if taken {
            r.spin(|core, _| core.eye.as_ref().is_some_and(|(eye, _)| !sys::waits(eye.sock())));
        }
        r.talk(a, "跑：true");
        assert_eq!(eye.all(), [is(&r, "40"), is(&r, "30")], "{taken}");
        fs::remove_dir_all(&eye.dir).unwrap();
        // 走了以后说的这一次看到只剩自己。
        r.talk(a, "跑：true");
        disk::wait();
    }
    r.core.listen_in(false, &mut r.lp);
    let eye = Eye::of(&r, "1");
    r.core.listen_in(true, &mut r.lp);
    assert_eq!(eye.all(), ["+"]);
}

/// 一轮在后台做完、出错的记下来，关了也还在；切过去、重新打开就去掉。正看着的、头没有说过看着哪一个的（`ask`、编辑器）不记。
#[test]
fn a_turn_nobody_watched_is_remembered_until_it_is_opened() {
    let fake = serve(|req, _| {
        let (_, said) = last_message(&body_of(req));
        Canned::whole(if said.ends_with("出错") { b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n".to_vec() } else { text_reply("好了😀") })
    });
    let mut r = rig("wa-unseen", &fake, false);
    let [a, b] = [r.chat("甲"), r.chat("乙")];
    let [ia, ib] = [a, b].map(|s| r.core.id(s).to_owned());
    assert_eq!((unseen(&r, &ia), unseen(&r, &ib)), (None, None));
    r.core.hold(a, a, &mut r.lp);
    r.talk(a, "看着的");
    r.talk(b, "后台的");
    assert_eq!((unseen(&r, &ia), unseen(&r, &ib)), (None, Some(1)));
    r.talk(b, "出错");
    assert_eq!(unseen(&r, &ib), Some(2));
    let eye = Eye::of(&r, "1");
    r.core.release(&ib, &mut r.lp).unwrap();
    assert_eq!((unseen(&r, &ib), eye.all()), (Some(2), vec![format!("{} 02", &ib[28..])]));
    // 列得出来。
    let l = r.core.scan(9, false);
    let mut found = None;
    r.spin(|core, _| {
        found = found.take().or_else(|| core.gather(&l));
        found.is_some()
    });
    let found = found.unwrap();
    assert_eq!(found.iter().map(|m| (m.id == ib, m.unseen)).filter(|m| m.0).collect::<Vec<_>>(), [(true, 2)]);
    let b = r.core.load_session(&ib, &mut r.lp).unwrap();
    r.spin(|core, _| core.sessions.iter().all(Session::idle));
    assert_eq!((unseen(&r, &ib), eye.all().last().cloned()), (None, Some(format!("{} 30", &ib[28..]))));
    r.talk(b, "再来");
    assert_eq!(unseen(&r, &ib), Some(1));
    r.core.hold(b, b, &mut r.lp);
    assert_eq!(unseen(&r, &ib), None);
}

/// 来信打开的总记着，`ask` 里也一样：人没有在看着它。
#[test]
fn a_session_opened_by_a_message_is_always_unseen() {
    let fake = runner();
    let mut r = rig("wa-called", &fake, false);
    let [a, b] = [r.chat("甲"), r.chat("乙")];
    let id = r.core.id(b).to_owned();
    r.core.release(&id, &mut r.lp).unwrap();
    r.core.hosts = true;
    r.ran(a, &format!("tool send_message {} 看看😀", &id[28..]));
    r.spin(|core, _| core.sessions.iter().all(|s| s.idle() && !s.roused() && s.door.as_ref().is_none_or(|d| !d.behind())));
    assert_eq!(unseen(&r, &id), Some(1));
}

/// 自己看着列表：别的窗口投来的交给头，自己开着的、读不懂的、断在中间的不算；不看了，目录一起收走。
#[test]
fn what_other_windows_say_is_handed_over() {
    let fake = runner();
    let mut r = rig("wa-news", &fake, false);
    let a = r.chat("甲");
    let own = r.core.id(a).to_owned();
    r.core.listen_in(true, &mut r.lp);
    r.core.listen_in(true, &mut r.lp);
    let all = r.core.conf.data.join("watch");
    let mine = all.join(std::process::id().to_string());
    r.spin(|core, _| core.eye.as_ref().is_some_and(|e| e.1 > 0));
    let other = "0197aaaa-0000-7000-8000-0000000000😀".replace('😀', "ab");
    let long = "长😀".repeat(200);
    for said in ["", "乱写的😀", &format!("{own} 40"), &format!("{other} 90"), &format!("{other} 4"), &format!("{other} 400"), &long, &format!("{other} 40"), &format!("{other} 01")] {
        assert!(sys::post(&mine, said.as_bytes()));
    }
    r.spin(|core, _| core.news.len() >= 2);
    assert_eq!(r.core.news, [(other.clone(), Live::BusyElsewhere, 0), (other, Live::Closed, 1)]);
    // 排满了的：读得出漏了几句。
    r.core.news.clear();
    let n = (0..999).take_while(|_| sys::post(&mine, format!("{own} 40").as_bytes())).count();
    assert!(n >= crate::core::watch::PILE);
    r.spin(|core, _| !core.news.is_empty());
    assert_eq!(r.core.news, [(String::new(), Live::Closed, 0)]);
    r.core.listen_in(false, &mut r.lp);
    disk::wait();
    assert!(!all.exists());
}

/// 被强行结束的窗口留下的，下一个说话的收走；停着不收的、排满了的不等。建不了目录的照常工作。
#[test]
fn dead_and_stuck_windows_hold_nobody_up() {
    let fake = runner();
    let mut r = rig("wa-dead", &fake, false);
    let a = r.chat("甲");
    let all = r.core.conf.data.join("watch");
    drop(Eye::of(&r, "2147483600"));
    drop(Eye::of(&r, "1"));
    fs::create_dir_all(all.join("不是数字😀")).unwrap();
    r.talk(a, "一");
    disk::wait();
    assert!(!all.join("2147483600").exists() && all.join("1/sock").exists() && all.join("不是数字😀").exists());
    fs::remove_file(all.join("1/sock")).unwrap();
    let eye = Eye::of(&r, "1");
    let mut sent = 0;
    while sys::post(&eye.dir, b"x") {
        sent += 1;
        assert!(sent < 1_000_000);
    }
    r.talk(a, "二");
    disk::wait();
    assert_eq!(field(r.log_lines(a).last().unwrap(), &["k"]), "end");
    drop(eye);
    fs::remove_dir_all(&all).unwrap();
    fs::write(&all, "占着名字").unwrap();
    r.core.listen_in(true, &mut r.lp);
    r.talk(a, "三");
    disk::wait();
    r.core.listen_in(false, &mut r.lp);
    disk::wait();
    assert_eq!((r.core.eye.is_none(), fs::read_to_string(&all).unwrap()), (true, "占着名字".into()));
}

/// 路径比套接字的地址长的，一样投得到。
#[test]
fn a_deep_directory_has_a_mailbox_too() {
    let dir = fsx::test_dir("wa-deep").join("很深的目录😀".repeat(12)).join("7");
    fs::create_dir_all(&dir).unwrap();
    let sock = sys::mailbox(&dir);
    assert!(sock > 0 && sys::post(&dir, "到了".as_bytes()));
    let mut buf = [0; 99];
    let n = sys::recv(sock, &mut buf);
    assert_eq!(&buf[..n as usize], "到了".as_bytes());
    sys::close(sock);
    assert!(!sys::post(&dir, b"x") && watch_gone(&dir));
}

fn watch_gone(dir: &Path) -> bool {
    fs::remove_file(dir.join("sock")).unwrap();
    !sys::post(dir, b"x") && sys::mailbox(&dir.join("没有的")) == -1
}
