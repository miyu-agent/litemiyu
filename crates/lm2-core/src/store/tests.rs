//! 会话存储的测试（从 `store.rs` 挪出来）。
use super::*;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/store"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn create_append_reopen_and_list() {
    let data = scratch("basic");
    {
        let s = create(&data, "a1", Path::new("/w"), "p/m").expect("建得了");
        s.append(br#"{"k":"user","text":"hi"}"#).expect("写得进");
        s.append(br#"{"k":"assistant","text":"yo"}"#)
            .expect("写得进");
        assert!(
            matches!(open(&data, "a1"), Err(OpenError::Taken)),
            "开着的会话别的进程开不了"
        );
    }
    let s = open(&data, "a1").expect("关了以后能再开");
    assert_eq!(s.len(), 2);
    let mut buf = Vec::new();
    s.read(1, &mut buf).expect("读得了");
    assert_eq!(buf, br#"{"k":"assistant","text":"yo"}"#);
    assert_eq!(s.meta.model, "p/m");
    assert_eq!(s.meta.cwd, "/w");
    drop(s);
    assert!(matches!(open(&data, "nope"), Err(OpenError::Missing)));
    assert!(matches!(open(&data, "../a1"), Err(OpenError::Missing)));
    let listed = list(&data).expect("列得了");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, "a1");
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn a_half_written_last_line_is_cut() {
    let data = scratch("half");
    drop(create(&data, "b1", Path::new("/w"), "p/m").expect("建得了"));
    let log = root(&data).join("b1/log.jsonl");
    std::fs::write(&log, b"{\"k\":\"user\"}\n{\"k\":\"assis").expect("写得进");
    let s = open(&data, "b1").expect("开得了");
    assert_eq!(s.len(), 1);
    s.append(b"{\"k\":\"tool\"}").expect("写得进");
    assert_eq!(
        std::fs::read(&log).expect("读得了"),
        b"{\"k\":\"user\"}\n{\"k\":\"tool\"}\n"
    );
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn list_is_newest_first() {
    let data = scratch("order");
    for (id, t) in [("x", 5), ("y", 9), ("z", 5)] {
        let mut s = create(&data, id, Path::new("/"), "p/m").expect("建得了");
        s.meta.updated = t;
        // save_meta 把 updated 换成不早于现在的时刻：这里直接写进文件，量排序。
        let path = root(&data).join(id).join("meta.json");
        std::fs::write(
            &path,
            format!(
                r#"{{"id":"{id}","title":"","created":1,"updated":{t},"cwd":"/","model":"p/m"}}"#
            ),
        )
        .expect("写得进");
    }
    let ids: Vec<String> = list(&data)
        .expect("列得了")
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, ["y", "z", "x"]);
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn a_line_broken_in_the_middle_is_found_and_viewed_without_touching_the_log() {
    let data = scratch("broken");
    drop(create(&data, "c1", Path::new("/w"), "p/m").expect("建得了"));
    let log = root(&data).join("c1/log.jsonl");
    let text = "{\"k\":\"user\",\"text\":\"一\"}\n{坏了\n{\"k\":\"user\",\"text\":\"二\"}\n";
    std::fs::write(&log, text).expect("写得进");
    assert!(matches!(
        open(&data, "c1"),
        Err(OpenError::Broken { line: 2, upto: 1 })
    ));
    assert!(check(&data, "c1").is_ok(), "打不开的放开了锁");
    let (meta, viewed) = view(&data, "c1", 1).expect("只读看得了");
    assert_eq!((meta.id.as_str(), viewed.len()), ("c1", 1));
    let mut buf = Vec::new();
    viewed.read(0, &mut buf).expect("读得了");
    assert_eq!(buf, "{\"k\":\"user\",\"text\":\"一\"}".as_bytes());
    assert_eq!(
        std::fs::read_to_string(&log).expect("读得了"),
        text,
        "日志一个字节都不动"
    );
    let held = open(&data, "c1");
    assert!(held.is_err());
    std::fs::write(&log, "{\"k\":\"user\"}\n").expect("写得进");
    let held = open(&data, "c1").expect("修好了开得了");
    assert!(matches!(check(&data, "c1"), Err(OpenError::Taken)));
    assert!(taken(&data, "c1") && matches!(remove(&data, "c1"), Err(OpenError::Taken)));
    drop(held);
    remove(&data, "c1").expect("删得了");
    assert!(matches!(open(&data, "c1"), Err(OpenError::Missing)));
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn meta_keeps_the_preview_and_the_turns() {
    let data = scratch("meta");
    let mut s = create(&data, "d1", Path::new("/w"), "p/m").expect("建得了");
    s.meta.preview = "第一句".into();
    s.meta.turns = 3;
    s.save_meta().expect("写得进");
    drop(s);
    let listed = list(&data).expect("列得了");
    assert_eq!((listed[0].preview.as_str(), listed[0].turns), ("第一句", 3));
    let _ = std::fs::remove_dir_all(data);
}

/// 阶段 3 P1：子代理的会话不列；fork 的接着父会话日志的前几行（只存自己的那一段）；删主会话连它一起删；派出它的会话开着的
/// 不让开。
#[test]
fn children_are_not_listed_forks_read_the_parent_and_go_with_it() {
    let data = scratch("family");
    let parent = create(&data, "p1", Path::new("/w"), "p/m").expect("建得了");
    parent
        .append(br#"{"k":"user","text":"one"}"#)
        .expect("写得进");
    parent
        .append(br#"{"k":"assistant","calls":[{"id":"c1","name":"subagent"}]}"#)
        .expect("写得进");
    let lineage = Lineage {
        parent: "p1".into(),
        job: "j1".into(),
        depth: 1,
        fork: Some(2),
    };
    let child = create_child(&data, ("k1", Path::new("/w"), "p/m"), lineage).expect("建得了");
    child.append(br#"{"k":"tool","id":"c1"}"#).expect("写得进");
    parent
        .append(br#"{"k":"tool","id":"c1","output":"later"}"#)
        .expect("写得进");
    assert_eq!(
        (child.len(), child.log().base()),
        (3, 2),
        "底子两行，自己一行"
    );
    let mut buf = Vec::new();
    child.read(1, &mut buf).expect("读得了");
    assert!(buf.starts_with(br#"{"k":"assistant""#), "前两行照父会话读");
    child.read(2, &mut buf).expect("读得了");
    assert_eq!(buf, br#"{"k":"tool","id":"c1"}"#);
    assert_eq!(
        std::fs::read(root(&data).join("k1/log.jsonl")).expect("读得了"),
        b"{\"k\":\"tool\",\"id\":\"c1\"}\n",
        "自己的日志只存分叉以后的"
    );
    let ids: Vec<String> = list(&data)
        .expect("列得了")
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, ["p1"], "子会话不列");
    assert_eq!(children(&data, "p1"), ["k1"]);
    drop(child);
    assert!(
        matches!(open(&data, "k1"), Err(OpenError::ParentTaken(p)) if p == "p1"),
        "派出它的会话开着的不让开"
    );
    drop(parent);
    let reopened = open(&data, "k1").expect("父会话关了开得了");
    assert_eq!((reopened.len(), reopened.meta.job.as_str()), (3, "j1"));
    drop(reopened);
    remove(&data, "p1").expect("删得了");
    assert!(!root(&data).join("k1").exists(), "子会话跟着删");
    let _ = std::fs::remove_dir_all(data);
}

/// 只在内存里的会话（应急模式，阶段 3 的 P14）：日志、跳过的几段、压缩照平常认，读得回跨了几块的长行；`meta.json`、`busy`、
/// 后台命令的输出都不写盘。
#[test]
fn a_memory_session_reads_back_like_a_file_and_writes_nothing() {
    let cwd = scratch("memory");
    let mut s = create_memory("m1", &cwd, "p/m");
    assert!(s.in_memory() && s.dir().as_os_str().is_empty());
    let long = format!(r#"{{"k":"user","text":"{}"}}"#, "x".repeat(200 * 1024));
    s.append(br#"{"k":"user","text":"hi"}"#).expect("写得进");
    s.append(long.as_bytes()).expect("写得进");
    s.append(br#"{"k":"assistant","text":"yo"}"#)
        .expect("写得进");
    // 撤回同会话那一头：记一条、当场跳过（重新打开时照标记认）。
    s.append(&crate::record::revert(1, &[(2, 3)]))
        .expect("写得进");
    s.log().skip(2, 3);
    let mut buf = Vec::new();
    s.read(1, &mut buf).expect("读得了");
    assert_eq!(buf, long.as_bytes(), "跨块的那一行原样读回");
    s.read(2, &mut buf).expect("读得了");
    assert_eq!(buf, br#"{"k":"assistant","text":"yo"}"#);
    assert!(
        s.log().skipped(2) && !s.log().skipped(1),
        "跳过的照记下的认"
    );
    s.meta.title = "标题".into();
    s.save_meta().expect("内存里的不写");
    s.mark_busy(true);
    let jobs = s.attach_jobs(None);
    let place = jobs.output_place("j1");
    assert!(matches!(place, crate::jobs::place::Place::Memory(_)));
    let mut out = place.create().expect("内存里的建得了");
    std::io::Write::write_all(&mut out, b"out\n").unwrap();
    let mut read = String::new();
    std::io::Read::read_to_string(&mut place.open().unwrap(), &mut read).unwrap();
    assert_eq!(read, "out\n");
    assert!(!cwd.exists(), "一个目录都没建");
}

mod flush;
mod meta_cases;
mod switch_cases;
mod tail;
mod torn;

/// 关了会话马上重开，同时别的线程在起子进程（子进程到 `exec` 以前带着锁文件描述符的副本）：照样开得了（[`lock`]，2026-11-27
/// 帮手五十六）。改之前两千次里有几十次报「占着」。
#[test]
fn reopening_right_after_closing_while_children_are_spawned_succeeds() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let data = scratch("reopen-spawning");
    drop(create(&data, "s1", Path::new("/w"), "p/m").expect("建得了"));
    let stop = Arc::new(AtomicBool::new(false));
    let spawners: Vec<_> = (0..2)
        .map(|_| {
            let stop = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("spawner".into())
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let _ = std::process::Command::new("true").status();
                    }
                })
                .expect("起得了线程")
        })
        .collect();
    let mut taken = 0;
    for _ in 0..500 {
        match open(&data, "s1") {
            Ok(s) => drop(s),
            Err(OpenError::Taken) => taken += 1,
            Err(e) => panic!("开不了：{e:?}"),
        }
        taken += usize::from(!check(&data, "s1").is_ok());
    }
    stop.store(true, Ordering::Relaxed);
    for s in spawners {
        s.join().expect("线程没崩");
    }
    assert_eq!(taken, 0, "放掉以后马上重开、马上查，一次都不该报占着");
    let _ = std::fs::remove_dir_all(data);
}

/// 新建的会话只给自己（丙 1，旧版每一层 0700）：会话目录、上面缺的几层 0700，日志、`meta.json`、锁、`busy` 0600。umask 是多少都一样
/// （四种 umask 另见 `private/tests.rs`；这一条照测试进程的 umask 跑，umask 是 022 时在改之前是红的）。
#[test]
fn a_new_session_is_only_for_its_owner() {
    use std::os::unix::fs::PermissionsExt;
    let data = scratch("owner-only").join("数据");
    let s = create(&data, "o1", Path::new("/w"), "p/m").expect("建得了");
    s.append(&crate::record::user("只给自己看的话🙂", None))
        .expect("写得进");
    s.mark_busy(true);
    let mode = |p: &Path| std::fs::metadata(p).expect("在").permissions().mode() & 0o777;
    let dir = root(&data).join("o1");
    for d in [data.clone(), root(&data), dir.clone()] {
        assert_eq!(mode(&d), 0o700, "{}", d.display());
    }
    for f in ["log.jsonl", "meta.json", "lock", "busy"] {
        assert_eq!(mode(&dir.join(f)), 0o600, "{f}");
    }
    drop(s);
    let _ = std::fs::remove_dir_all(data);
}
