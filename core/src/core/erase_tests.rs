//! 删会话：盘上的一个目录该少什么、该留什么，断在哪一步以后怎么样；开着的、别处开着的、正在写的。
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;

use super::jobs::{alive, bg};
use super::meta::listed;
use super::*;
use crate::core::meta::erase;

const ID: &str = "019b3bbc-fd40-7000-8000-000000000001";
const SAID: &str = "{\"k\":\"user\",\"text\":\"第一句，结尾是表情😀\",\"at\":1766233800000}\n";
/// 旧版还会留下的几个：`2026.12` 的，和从 2026.11 以前转换过来的。
const THEIRS: [&str; 13] = [
    "jobs/j3.cleared",
    "inbox/000653a1b2c3d4e5-0000abcd-4321.json",
    "inbox/.000653a1b2c3d4e6-ffffabcd-1.json.tmp",
    "inbox/handover.refused",
    "inbox.bad/000653a1b2c3d4e5-0000abcd-4321.json",
    "attachments/图片 1 (2).png",
    "attachments/.图片 1.png.4321.tmp",
    "lock",
    "busy",
    "summary.json",
    "000000000001.jsonl",
    "000000000123.jsonl",
    "log.jsonl.migrating",
];
/// 一个会话自己的几个文件，照删的先后（`jobs`、`inbox` 里的几个不论先后）。
const OURS: [&str; 10] = ["jobs/j1.out", "jobs/j22.out", "inbox/1766233800000000-1.json", "inbox/.1766233800000001-22.json", "inbox/stopped", "inbox/.stopped", "sock", "meta.json", "meta.json.tmp", "log.jsonl"];

/// 建出 `files` 里的几个，名字以 `/` 结尾的是目录。日志里是一句话，`meta.json` 里没有标题，要照日志补。
fn make(dir: &Path, files: &[&str]) {
    for f in files {
        let at = dir.join(f);
        fs::create_dir_all(if f.ends_with('/') { &at } else { at.parent().unwrap() }).unwrap();
        if !f.ends_with('/') {
            fs::write(at, if *f == "log.jsonl" { SAID } else { f }).unwrap();
        }
    }
}

/// `dir` 下面的每一个文件、链接、空目录，和里面的字节。
fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let (mut out, mut todo) = (BTreeMap::new(), vec![dir.to_path_buf()]);
    while let Some(at) = todo.pop() {
        let name = at.strip_prefix(dir).unwrap().to_str().unwrap().to_owned();
        let Ok(kind) = fs::symlink_metadata(&at).map(|m| m.file_type()) else { continue };
        if kind.is_dir() {
            let inside: Vec<_> = fs::read_dir(&at).unwrap().map(|e| e.unwrap().path()).collect();
            if inside.is_empty() {
                out.insert(name + "/", Vec::new());
            }
            todo.extend(inside);
        } else {
            // 开着的会话的套接字读不了，只记它在。
            out.insert(name, if at.ends_with("sock") { fs::read(&at).unwrap_or_default() } else if kind.is_symlink() { fs::read_link(&at).unwrap().into_os_string().into_encoded_bytes() } else { fs::read(&at).unwrap() });
        }
    }
    out
}

fn names(dir: &Path) -> Vec<String> {
    tree(dir).into_keys().collect()
}

/// 另一个进程（这里是另一个 [`Core`]）列出来的几个会话。
fn seen(root: &Path) -> Vec<(String, String)> {
    let mut core = Core::with(Conf { data: root.into(), ..Conf::default() });
    listed(&mut core).into_iter().map(|m| (m.id, m.title)).collect()
}

#[test]
fn only_the_files_of_the_session_are_deleted() {
    let root = test_dir("er-files");
    let dir = root.join("sessions").join(ID);
    for (more, left) in [
        (&[][..], &[][..]),
        (&["笔记😀.txt"], &["笔记😀.txt"]),
        (&["jobs/j.out", "jobs/jx.out", "jobs/j1.out.bak", "jobs/x1.out", "jobs/j1x.out"], &["jobs/j.out", "jobs/j1.out.bak", "jobs/j1x.out", "jobs/jx.out", "jobs/x1.out"]),
        (&["inbox/看过了.json", "inbox/1.json", "inbox/1-.json", "inbox/1-2.json.bak", "inbox/..1-2.json", "inbox/1-甲.json"], &["inbox/..1-2.json", "inbox/1-.json", "inbox/1-2.json.bak", "inbox/1-甲.json", "inbox/1.json", "inbox/看过了.json"]),
        // 名字像，可是个目录。
        (&["jobs/j3.out/里面的", "inbox/1-2.json/里面的"], &["inbox/1-2.json/里面的", "jobs/j3.out/里面的"]),
        (&THEIRS, &[]),
        (&["attachments/别的/图.png", "attachments/图.png"], &["attachments/别的/图.png"]),
        (&["00000000001.jsonl", "0000000000001.jsonl", "00000000000x.jsonl", "000000000001.jsonl.bak", "lock/里面的"], &["0000000000001.jsonl", "000000000001.jsonl.bak", "00000000000x.jsonl", "00000000001.jsonl", "lock/里面的"]),
        (
            &["jobs/j1.cleared.bak", "jobs/jx.cleared", "inbox/000653a1b2c3d4e5-0000abcd-.json", "inbox/000653a1b2c3d4e-0000abcd-1.json", "inbox/000653a1b2c3d4e5-0000abcd-1.json.tmp", "inbox.bad/别的.json", "inbox/一二三四五六七八九十😀-1-1.json"],
            &["inbox.bad/别的.json", "inbox/000653a1b2c3d4e-0000abcd-1.json", "inbox/000653a1b2c3d4e5-0000abcd-.json", "inbox/000653a1b2c3d4e5-0000abcd-1.json.tmp", "inbox/一二三四五六七八九十😀-1-1.json", "jobs/j1.cleared.bak", "jobs/jx.cleared"],
        ),
        (&["别的目录/meta.json", "别的目录/log.jsonl", "空的/"], &["别的目录/log.jsonl", "别的目录/meta.json", "空的/"]),
    ] {
        make(&dir, &OURS);
        make(&dir, more);
        assert_eq!(erase(&dir, Vec::new()).unwrap(), !left.is_empty(), "{more:?}");
        assert_eq!((names(&dir), dir.exists()), (left.iter().map(|s| s.to_string()).collect(), !left.is_empty()), "{more:?}");
        assert!(seen(&root).is_empty(), "没有日志的不是会话");
        // 再删一次什么都不发生：剩下的还在，本来就没有的不算错。
        assert_eq!(erase(&dir, Vec::new()).unwrap(), !left.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}

/// `jobs`、`inbox`、`attachments` 是指向别处的链接：那边的一个字节不变。里面的一个链接自己删掉，指着的不动。
#[test]
fn a_link_to_another_place_is_not_followed() {
    let root = test_dir("er-link");
    let (dir, other) = (root.join("sessions").join(ID), root.join("别处"));
    make(&other, &["j1.out", "j2.out", "1-2.json"]);
    make(&dir, &["meta.json", "log.jsonl"]);
    fsx::link(&other, &dir.join("jobs")).unwrap();
    fsx::link(&other, &dir.join("inbox")).unwrap();
    fsx::link(&other, &dir.join("attachments")).unwrap();
    let was = tree(&other);
    assert!(erase(&dir, Vec::new()).unwrap());
    assert_eq!((names(&dir), tree(&other)), (vec!["attachments".into(), "inbox".into(), "jobs".into()], was.clone()));
    fs::remove_file(dir.join("attachments")).unwrap();
    make(&dir, &["attachments/"]);
    fsx::link(&other, &dir.join("attachments/图.png")).unwrap();
    assert!(erase(&dir, Vec::new()).unwrap());
    assert_eq!((names(&dir), tree(&other)), (vec!["inbox".into(), "jobs".into()], was));
}

/// 断在哪一步以后，会话要么还在、标题照日志补得出来，要么已经不在了；再删一次就干净了。
#[test]
fn cut_off_after_any_step_the_session_is_whole_or_gone() {
    let root = test_dir("er-cut");
    let dir = root.join("sessions").join(ID);
    for done in 0..=OURS.len() {
        make(&dir, &["jobs/", "inbox/"]);
        make(&dir, &THEIRS[if done == 0 { 0 } else { THEIRS.len() }..]);
        make(&dir, &OURS[done..]);
        let want: Vec<_> = (done < OURS.len()).then(|| (ID.into(), "第一句，结尾是表情😀".into())).into_iter().collect();
        assert_eq!(seen(&root), want, "做完了 {done} 步");
        assert!(!erase(&dir, Vec::new()).unwrap() && !dir.exists(), "做完了 {done} 步");
    }
    // 停在哪一步，它后面的都没有动：删不掉的先换成一个不空的目录。
    for stuck in 7..9 {
        make(&dir, &OURS);
        make(&dir, &THEIRS);
        fs::remove_file(dir.join(OURS[stuck])).unwrap();
        make(&dir, &[&format!("{}/占着", OURS[stuck])]);
        assert!(erase(&dir, Vec::new()).is_err());
        assert_eq!(fs::read_to_string(dir.join("log.jsonl")).unwrap(), SAID, "日志在最后");
        assert_eq!((dir.join("meta.json").exists(), dir.join("jobs").exists() || dir.join("inbox").exists() || dir.join("sock").exists()), (stuck == 7, false));
        fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn what_cannot_be_deleted_keeps_its_log() {
    let root = test_dir("er-denied");
    let dir = root.join("sessions").join(ID);
    make(&dir, &OURS);
    let was = fs::metadata(&dir).unwrap().permissions();
    let mut shut = was.clone();
    shut.set_readonly(true);
    fs::set_permissions(&dir, shut).unwrap();
    // 用 root 跑的，什么都拦不住。
    if fs::write(dir.join("试试"), "").is_err() {
        assert_eq!(erase(&dir, Vec::new()).unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert_eq!(names(&dir), ["inbox/", "jobs/", "log.jsonl", "meta.json", "meta.json.tmp", "sock"], "只少了后台命令的输出、没有读的信");
        assert_eq!((fs::read_to_string(dir.join("log.jsonl")).unwrap(), seen(&root).len()), (SAID.into(), 1));
    }
    fs::set_permissions(&dir, was).unwrap();
    assert!(!erase(&dir, Vec::new()).unwrap());
}

/// 锁在别处：一个字节都不动。开着的时候日志被换成了别的文件、又被别处打开的也是。
#[test]
fn a_session_open_elsewhere_is_left_alone() {
    let root = test_dir("er-lock");
    let dir = root.join("sessions").join(ID);
    make(&dir, &OURS);
    let mine = Log::begin(&dir.join("log.jsonl")).unwrap();
    let was = tree(&dir);
    assert_eq!(erase(&dir, Vec::new()).unwrap_err().kind(), ErrorKind::WouldBlock);
    assert_eq!(tree(&dir), was);
    fs::rename(dir.join("log.jsonl"), root.join("旧的")).unwrap();
    make(&dir, &["log.jsonl"]);
    let theirs = Log::begin(&dir.join("log.jsonl")).unwrap();
    assert_eq!(erase(&dir, vec![mine.out()]).unwrap_err().kind(), ErrorKind::WouldBlock);
    assert_eq!(tree(&dir), was);
    // 自己手里的就是现在的那个文件：不用再锁。
    assert!(!erase(&dir, vec![theirs.out()]).unwrap() && !dir.exists());
}

/// 派出去的子代理的会话跟着删，派的再派的也是，从里面删起；有一个别处开着，就一个字节都不动。别的会话派的、互相派的不会跟错。
#[test]
fn the_sessions_it_sent_out_are_deleted_with_it() {
    let root = test_dir("er-subs");
    let of = |n: usize| root.join("sessions").join(format!("019b3bbc-fd40-7000-8000-00000000000{n}"));
    // 1 派了 2、3，2 派了 4；5 派了 6；7、8 互相派。
    let up = [0, 0, 1, 1, 2, 0, 5, 8, 7];
    for n in 1..=8 {
        make(&of(n), &OURS);
        let parent = if up[n] == 0 { String::new() } else { of(up[n]).file_name().unwrap().to_string_lossy().into_owned() };
        fs::write(of(n).join("meta.json"), format!(r#"{{"id":"x","cwd":"/","preset":{{"name":"p","parent":"别的"}},"parent":"{parent}","job":"j1"}}"#)).unwrap();
    }
    let there = || (1..=8).filter(|&n| of(n).exists()).collect::<Vec<_>>();
    let was = tree(&root);
    // 最里面的、中间一层的。
    for n in [2, 4] {
        let _held = Log::begin(&of(n).join("log.jsonl")).unwrap();
        assert_eq!(erase(&of(1), Vec::new()).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(tree(&root), was);
    }
    let held = Log::begin(&of(4).join("log.jsonl")).unwrap();
    // 自己开着的不用再锁；子代理的目录里留下了别的文件，也说一声。
    fs::write(of(3).join("笔记"), "").unwrap();
    assert!(erase(&of(1), vec![held.out()]).unwrap());
    assert_eq!((there(), names(&of(3))), (vec![3, 5, 6, 7, 8], vec!["笔记".into()]));
    assert!(!erase(&of(5), Vec::new()).unwrap());
    assert!(!erase(&of(7), Vec::new()).unwrap());
    assert_eq!(there(), [3]);
}

impl Rig {
    /// 删几个，等到都有结果。
    fn erase_all(&mut self, ids: &[String]) -> Vec<(String, Result<bool, String>)> {
        ids.iter().for_each(|id| self.core.erase(id, &mut self.lp));
        assert!(self.core.erasing());
        disk::wait();
        let got = self.core.erased();
        assert!(!self.core.erasing() && self.core.erased().is_empty(), "只交回一次");
        got
    }
}

/// 开着的：它的后台命令、定时一起停掉，还排着没写的先写完，删掉以后不会又建出来。别的会话照旧。正在回答的不删。
#[test]
fn an_open_session_is_stopped_and_deleted_with_what_it_runs() {
    let args = [bg("echo 起来了; sleep 300"), bg("sleep 300")];
    let fake = serve(move |req, n| {
        let body = String::from_utf8_lossy(req).into_owned();
        match n {
            0 => Canned::whole(call_reply(&[("c1", "shell", &args[0]), ("c2", "schedule_wakeup", r#"{"delay_seconds":3600,"prompt":"看看","reason":"等一会儿"}"#)])),
            1 => Canned::whole(text_reply("知道了")),
            2 => Canned::whole(call_reply(&[("c1", "shell", &args[1])])),
            3 => Canned::whole(text_reply("好的")),
            _ => {
                assert!(body.contains("别停"));
                Canned { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true }
            }
        }
    });
    let mut r = rig("er-open", &fake, false);
    let (a, b) = (r.new_session(), r.new_session());
    for (n, s) in [(1, a), (1, b)] {
        r.core.prompt(s, "跑一条", &mut r.lp);
        r.pump(|seen| seen.iter().filter(|l| l.starts_with(&format!("{} end ", s.0))).count() == n);
    }
    let (ida, idb) = (r.core.id(a).to_owned(), r.core.id(b).to_owned());
    let root = r.dir.join("data/sessions");
    let group = r.core.jobs[0].pid();
    assert!(r.core.standing(a) == (1, r.core.standing(a).1) && r.core.standing(a).1.is_some() && root.join(&ida).join("jobs/j1.out").exists());
    // 正在回答的：不删，别的几个照删。
    r.core.prompt(b, "别停", &mut r.lp);
    assert!(r.core.running(&idb) && !r.core.running(&ida) && !r.core.running("没有的"));
    disk::wait();
    let was = tree(&root.join(&idb));
    // 还有排着没写的。
    r.core.set_effort(a, "high");
    r.core.sessions[a.0 as usize].log.append(&mut log::Pen::default(), &mut meter(), &mut |o| log::whole(o, "{\"k\":\"没有写完的\"")).unwrap();
    let got = r.erase_all(&[ida.clone(), "../../work".into(), idb.clone(), ida.clone()]);
    assert_eq!(got, [(ida.clone(), Ok(false)), ("../../work".into(), Err("the session does not exist".into())), (idb.clone(), Err(String::new()))]);
    assert!(!root.join(&ida).exists() && r.dir.join("work").exists());
    assert!(!r.lp.armed(K_WAKE | a.0) && r.core.standing(a) == (0, None) && r.core.standing(b).0 == 1);
    r.pump(|_| sys::reap() || !alive(group));
    assert_eq!(tree(&root.join(&idb)), was, "没删的一个字节都不变");
    // 留下的空位子不列出来，也打不开。
    assert_eq!(listed(&mut r.core).iter().map(|m| &*m.id).collect::<Vec<_>>(), [&*idb]);
    assert!(r.core.load_session(&ida, &mut r.lp).is_err_and(|e| e == "the session does not exist"));
    // 打断了就删得掉。
    r.core.stop(b, &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l == "1 end Cancelled -"));
    assert_eq!(r.erase_all(std::slice::from_ref(&idb)), [(idb, Ok(false))]);
    assert_eq!(names(&root), ["/"]);
}

/// 说了一句、还没写进盘就删：排在前面的先写完，删完以后什么都不剩。没有开着的照样删；别处开着的说清楚。
#[test]
fn a_session_not_yet_written_or_not_open_is_deleted_too() {
    let fake = serve(|_, _| Canned::whole(text_reply("好的😀")));
    let mut r = rig("er-late", &fake, false);
    let root = r.dir.join("data/sessions");
    let s = r.new_session();
    let stuck = disk::tests::stall();
    r.core.prompt(s, "还没写进去的", &mut r.lp);
    r.core.cancel(s, &mut r.lp);
    r.spin(|core, _| !core.busy(s));
    let id = r.core.id(s).to_owned();
    r.core.erase(&id, &mut r.lp);
    assert!(r.core.erased().is_empty() && r.core.erasing());
    drop(stuck);
    disk::wait();
    assert_eq!(r.core.erased(), [(id, Ok(false))]);
    assert_eq!(names(&root), ["/"]);

    let other = ID.replace("0001", "0002");
    make(&root.join(ID), &OURS);
    make(&root.join(&other), &OURS);
    let theirs = Log::begin(&root.join(&other).join("log.jsonl")).unwrap();
    let was = tree(&root.join(&other));
    let got = r.erase_all(&[ID.into(), other.clone()]);
    assert_eq!(got, [(ID.into(), Ok(false)), (other.clone(), Err("the session is open in another window".into()))]);
    assert_eq!((tree(&root.join(&other)), root.join(ID).exists()), (was, false));
    drop(theirs);
}

/// 关会话：排着的写完、锁放掉了才算好，文件都在，别的进程接着打得开。回合在跑的不关；没有开着的算关好了。
#[test]
fn a_session_put_away_is_whole_and_free() {
    let fake = serve(|_, _| Canned::whole(text_reply("好的😀")));
    let mut r = rig("er-away", &fake, false);
    let s = r.new_session();
    let id = r.core.id(s).to_owned();
    r.core.prompt(s, "说过的😀", &mut r.lp);
    r.core.put_away(&id, &mut r.lp);
    assert_eq!((r.core.erased(), r.core.id(s)), (vec![(id.clone(), Err(String::new()))], &*id), "正在回答");
    r.spin(|core, _| !core.busy(s));
    let stuck = disk::tests::stall();
    r.core.put_away(&id, &mut r.lp);
    assert!(r.core.erased().is_empty() && r.core.erasing() && r.core.id(s) != id);
    drop(stuck);
    disk::wait();
    assert_eq!(r.core.erased(), [(id.clone(), Ok(false))]);
    let path = r.dir.join("data/sessions").join(&id).join("log.jsonl");
    let log = Log::open(&path, &mut meter());
    let text = fs::read_to_string(&path).unwrap();
    assert!(log.is_ok() && text.contains("说过的😀") && text.contains("好的😀") && text.lines().last().unwrap().contains("\"k\":\"end\""), "{text}");
    r.core.put_away(ID, &mut r.lp);
    disk::wait();
    assert_eq!(r.core.erased(), [(ID.into(), Ok(false))]);
}
