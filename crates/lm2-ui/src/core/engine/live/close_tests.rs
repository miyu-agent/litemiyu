//! 引擎线程上等会话线程收尾有期限（2026-11-28 审计清单第一节 F1）：会话线程卡在不看取消的地方（这里照 `Owner::hold` 让它停在
//! 写 `meta.json` 以前，演拿着锁阻塞地写管道、建连接这一类），关它的一方（停子代理、`/new`、删会话都走 [`Live::close`]）等满
//! 收尾的期限就不等了，不一直卡在 `join` 上；会话线程自己办完以后照常写好、退出，用的东西都是它自己拿着的。
//!
//! `/rename 名字` 写 `meta.json` 时磁盘卡住（2026-11-30 帮手九十四）：写完以前会话算「留在后台」（[`Live::kept`]），紧接着的
//! `/new` 不在引擎线程上等它写盘；写不进去的照「更改标题失败」接写盘的错告诉人（留在后台、闸关着也交），标题下次收尾时再写。

use lm2_core::mpsc;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lm2_core::setup::{Model, Paths};
use lm2_core::turn::Conn;

use super::super::session::Owner;
use super::{Ctx, Live};

#[test]
fn closing_a_session_stuck_where_it_does_not_look_at_cancel_waits_only_up_to_the_deadline() {
    let root = crate::settings::test_root().join("close-held");
    let _ = std::fs::remove_dir_all(&root);
    let paths = Paths::under(&root);
    let model = Model {
        provider: "fake".into(),
        name: "m1".into(),
        base_url: "http://127.0.0.1:9".into(),
        ..Model::default()
    };
    let conn = Conn::new(&paths, &model).expect("备得好");
    let session = lm2_core::store::create(&paths.data, "s1", &root, "fake/m1").expect("建得了");
    let deliver: crate::core::Deliver = Arc::new(|_| true);
    let ctx = Arc::new(Ctx::for_tests(Arc::clone(session.log()), deliver, &root));
    let (release, hold) = mpsc::channel();
    let owner = Owner::new(session, conn, Arc::clone(&ctx)).held(hold);
    let (jobs, inbox) = mpsc::channel();
    let (ended, gone) = mpsc::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("session".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            owner.run(&inbox);
            drop(ended);
        })
        .expect("起得了线程");
    let live = Live {
        ctx,
        jobs: jobs.clone(),
        thread: Some((thread, gone)),
        muted: Arc::new(AtomicBool::new(false)),
        flight: super::super::open::Flight::new(),
        listener: None,
        wake: Arc::new(Mutex::new(Some(jobs))),
    };
    // 起标题：会话线程写 `meta.json` 以前停住，不看取消。
    live.rename("慢慢写的标题 🐢".into());
    std::thread::sleep(Duration::from_millis(200));
    let from = Instant::now();
    live.close();
    let took = from.elapsed();
    assert!(
        took < crate::core::CLOSING + Duration::from_secs(1),
        "等了 {took:?}（期限是 {:?}）",
        crate::core::CLOSING
    );
    // 放它走：会话线程自己写好 `meta.json`、退出。
    release.send(()).expect("会话线程还在等");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let meta = std::fs::read_to_string(
            lm2_core::store::root(&paths.data)
                .join("s1")
                .join("meta.json"),
        )
        .unwrap_or_default();
        if meta.contains("慢慢写的标题 🐢") {
            break;
        }
        assert!(Instant::now() < deadline, "放走以后没写好：{meta}");
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_dir_all(root);
}

/// 照 `Owner::hold` 起一个会话线程（同上）：`hold` 给了的写 `meta.json` 以前等它来一声；会话线程交的照 `deliver` 收。
fn started(
    root: &std::path::Path,
    deliver: crate::core::Deliver,
    hold: bool,
) -> (Live, Option<mpsc::Sender<()>>) {
    let _ = std::fs::remove_dir_all(root);
    let paths = Paths::under(root);
    let model = Model {
        provider: "fake".into(),
        name: "m1".into(),
        base_url: "http://127.0.0.1:9".into(),
        ..Model::default()
    };
    let conn = Conn::new(&paths, &model).expect("备得好");
    let session = lm2_core::store::create(&paths.data, "s1", root, "fake/m1").expect("建得了");
    let ctx = Arc::new(Ctx::for_tests(Arc::clone(session.log()), deliver, root));
    let mut owner = Owner::new(session, conn, Arc::clone(&ctx));
    let mut release = None;
    if hold {
        let (tx, rx) = mpsc::channel();
        owner = owner.held(rx);
        release = Some(tx);
    }
    let (jobs, inbox) = mpsc::channel();
    let (ended, gone) = mpsc::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("session".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            owner.run(&inbox);
            drop(ended);
        })
        .expect("起得了线程");
    let live = Live {
        ctx,
        jobs: jobs.clone(),
        thread: Some((thread, gone)),
        muted: Arc::new(AtomicBool::new(false)),
        flight: super::super::open::Flight::new(),
        listener: None,
        wake: Arc::new(Mutex::new(Some(jobs))),
    };
    (live, release)
}

fn meta_of(root: &std::path::Path) -> std::path::PathBuf {
    lm2_core::store::root(&Paths::under(root).data)
        .join("s1")
        .join("meta.json")
}

/// 等到 `ready`，最多 10 秒。
fn until(what: &str, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < deadline, "10 秒内没等到：{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// 交给界面的，照先后记成字（`Debug` 的写法）。
fn recorded() -> (crate::core::Deliver, Arc<Mutex<Vec<String>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&seen);
    let deliver: crate::core::Deliver = Arc::new(move |update| {
        kept.lock().expect("锁得上").push(format!("{update:?}"));
        true
    });
    (deliver, seen)
}

#[test]
fn a_rename_still_being_written_keeps_the_session_aside_so_new_does_not_wait_for_the_disk() {
    let root = crate::settings::test_root().join("rename-held");
    let (deliver, seen) = recorded();
    let (live, release) = started(&root, deliver, true);
    let title = "磁盘卡住时起的标题 💾";
    live.rename(title.into());
    // 引擎线程这时换走它（`/new`）：照「留在后台」放着，不关、不等（`engine.rs` 的 `leave`）。
    assert!(live.kept(), "改的名字还没写完，换走时就该留在后台");
    // 磁盘回来了：会话线程写好、报改成了，之后闲着，下一次收拾时关掉（`reap`）。
    release.expect("给了").send(()).expect("会话线程还在等");
    until("写好以后不再留着", || !live.kept());
    let meta = std::fs::read_to_string(meta_of(&root)).unwrap_or_default();
    assert!(meta.contains(title), "{meta}");
    let told = seen.lock().expect("锁得上").clone();
    assert!(
        told.iter()
            .any(|u| u.starts_with("Renamed(Some(") && u.contains(title)),
        "{told:?}"
    );
    let from = Instant::now();
    live.close();
    assert!(
        from.elapsed() < Duration::from_secs(2),
        "闲着的关得快：{:?}",
        from.elapsed()
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_title_that_cannot_be_written_is_told_and_written_at_the_next_settle() {
    let root = crate::settings::test_root().join("rename-unwritable");
    let (deliver, seen) = recorded();
    let (live, _) = started(&root, deliver, false);
    // `meta.json` 换成一个目录：打开来写的时候出错（演磁盘写不进去）。
    let meta = meta_of(&root);
    std::fs::remove_file(&meta).expect("建会话时写了 meta.json");
    std::fs::create_dir_all(meta.join("占着")).expect("建得了目录");
    let title = "写不进去的标题 📛";
    live.rename(title.into());
    until("报了结果", || {
        seen.lock()
            .expect("锁得上")
            .iter()
            .any(|u| u.starts_with("Renamed(") || u.starts_with("RetitleFailed"))
    });
    let told = seen.lock().expect("锁得上").clone();
    assert!(
        !told.iter().any(|u| u.starts_with("Renamed(")),
        "写不进去不能说改好了：{told:?}"
    );
    let failed = told
        .iter()
        .find(|u| u.starts_with("RetitleFailed"))
        .expect("报了没改成");
    assert!(
        failed.contains("core/sessions/retitle-failed") && !failed.contains("error: \"\""),
        "说「更改标题失败」、接着写盘的错：{failed}"
    );
    until("办完不再留着", || !live.kept());
    // 磁盘好了：名字没丢，关会话收尾时写进去。
    std::fs::remove_dir_all(&meta).expect("删得掉");
    live.close();
    let written = std::fs::read_to_string(&meta).unwrap_or_default();
    assert!(written.contains(title), "收尾时没写上标题：{written}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_outcome_of_a_rename_passes_the_gate_of_a_session_kept_aside() {
    let (deliver, seen) = recorded();
    let muted = Arc::new(AtomicBool::new(true));
    let flight = super::super::open::Flight::new();
    let gated = super::super::open::gated(&deliver, &muted, &flight, "s1".into());
    let said = crate::compat::event::Said {
        key: "core/sessions/retitle-failed".to_owned(),
        fields: std::collections::BTreeMap::new(),
    };
    assert!(gated(crate::core::Update::Renamed(Some(
        "后台改的名 🌙".into()
    ))));
    assert!(gated(crate::core::Update::RetitleFailed {
        said,
        error: "No space left on device".into(),
    }));
    assert!(gated(crate::core::Update::Saved));
    assert!(gated(crate::core::Update::Push(crate::core::Push::Title {
        title: "后台改的名 🌙".into(),
        named: true,
    })));
    let told = seen.lock().expect("锁得上").clone();
    assert_eq!(told.len(), 3, "关着闸只交改名的结果和「写好了」：{told:?}");
    assert!(
        told[0].starts_with("Renamed(")
            && told[1].starts_with("RetitleFailed")
            && told[2] == "Saved",
        "{told:?}"
    );
}
