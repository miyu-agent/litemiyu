//! 窗口之间交流的单元测试（阶段 3 P3）：一封信写进去读得回来、门铃叫得醒、防刷屏。

use super::letter::{self, Letter};
use super::outbox::{NotSent, Outbox};
use std::path::PathBuf;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/peers"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("建得了");
    dir
}

#[test]
fn a_letter_is_posted_scanned_and_read_back() {
    let dir = scratch("letter");
    let sent = Letter::Idle {
        from: "a".into(),
        since: 7,
        status: Some("好了".into()),
    };
    letter::post(&dir, &sent).expect("放得进");
    letter::post(
        &dir,
        &Letter::Closed {
            from: "b".into(),
            since: 1,
        },
    )
    .expect("放得进");
    let found = letter::scan(&dir);
    assert_eq!(found.len(), 2, "照文件名排：先放的在前");
    assert_eq!(letter::read(&dir, &found[0].1), Some(sent));
    std::fs::write(dir.join("inbox/zz.json"), b"{not json").expect("写得进");
    let bad = letter::scan(&dir).pop().expect("在");
    assert_eq!(letter::read(&dir, &bad.1), None);
    assert!(dir.join("inbox.bad/zz.json").exists(), "读不懂的挪到一边");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_bell_wakes_the_listener_which_hands_letters_over() {
    let dir = scratch("bell");
    let (tx, rx) = crate::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let listener = super::Listener::start(
        &dir,
        std::sync::Arc::new(move |l: &Letter| {
            let _ = tx.lock().expect("锁").send(l.clone());
            true
        }),
    )
    .expect("起得来");
    let one = Letter::Message {
        from: "a".into(),
        call: "c1".into(),
        text: "hi".into(),
    };
    letter::post(&dir, &one).expect("放得进");
    let got = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("门铃叫醒了它");
    assert_eq!(got, one);
    drop(listener);
    assert!(letter::scan(&dir).is_empty(), "交了的删掉");
    let _ = std::fs::remove_dir_all(dir);
}

/// 门铃的文件被删掉以后（2026-12-03，PL-1：绑上门铃的不再定时醒）：放下时照旧停得下来，不卡在等门铃上。
#[test]
fn the_listener_still_stops_after_its_bell_file_was_removed() {
    let dir = scratch("bell-gone-门铃没了😀");
    let (tx, rx) = crate::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let listener = super::Listener::start(
        &dir,
        std::sync::Arc::new(move |l: &Letter| {
            let _ = tx.lock().expect("锁").send(l.clone());
            true
        }),
    )
    .expect("起得来");
    // 先收一封：收到了就是门铃已经绑好、线程在等了。
    let one = Letter::Message {
        from: "a".into(),
        call: "c1".into(),
        text: "门铃还在时的一封😀".into(),
    };
    letter::post(&dir, &one).expect("放得进");
    let got = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("门铃叫醒了它");
    assert_eq!(got, one);
    let mut removed = 0;
    for spot in super::bell::spots(&dir) {
        if std::fs::remove_file(&spot).is_ok() {
            removed += 1;
        }
    }
    assert_eq!(removed, 1, "它绑的那一个门铃删掉了");
    let (done, stopped) = crate::mpsc::channel();
    // 门禁第 5 条：`crates/lm2-core/src/` 下（测试也算）不许 `std::thread::spawn`，用 `Builder`。
    std::thread::Builder::new()
        .name("放下门铃".into())
        .spawn(move || {
            drop(listener);
            let _ = done.send(());
        })
        .expect("起得了线程");
    stopped
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("门铃的文件没了也停得下来");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_outbox_refuses_duplicates_bursts_and_unread_floods() {
    let dir = scratch("outbox");
    std::fs::create_dir_all(dir.join("t")).expect("建得了");
    let outbox = Outbox::default();
    let send = |text: &str| outbox.send(("me", "c"), ("t", dir.join("t")), text);
    assert_eq!(send("一"), Ok(()));
    assert_eq!(send("一"), Err(NotSent::Duplicate), "一字不差的不发");
    for n in 2..=5 {
        assert_eq!(send(&n.to_string()), Ok(()));
    }
    assert_eq!(send("六"), Err(NotSent::TooMany), "600 秒里 5 句");
    outbox.heard("t");
    assert_eq!(send("七"), Ok(()), "它回过话了：重新数");
    assert_eq!(
        outbox.send(("me", "c"), ("gone", dir.join("gone")), "x"),
        Err(NotSent::Undelivered),
        "会话目录不在了的送不到"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// C-206（帮手九十二）：闲下来过的会话记下那一刻，订在它以前的登记晚读到时照样当场回；订在以后的等下一次忙完。
#[test]
fn a_watch_older_than_the_last_finish_is_answered_at_once() {
    let dir = scratch("finished");
    let desk = super::desk::Desk::new(dir, "乙".into(), None, Box::new(|_, _, _| {}));
    assert!(!desk.finished_since(0), "还没闲下来过");
    let before = i64::try_from(crate::store::now_ms()).expect("在范围里");
    desk.idle_with(|| Some("做完了 ✅".into()));
    assert!(desk.finished_since(before), "订在忙完以前的");
    assert!(!desk.finished_since(before + 3_600_000), "订在忙完以后的");
}

/// C-205（帮手九十二）：收件目录里 10 分钟以前的 `.` 开头临时文件是写到一半被杀留下的，删掉；新的、正经的信不动。
#[test]
fn half_written_letters_left_by_a_killed_sender_are_swept() {
    let dir = scratch("sweep");
    letter::post(
        &dir,
        &Letter::Closed {
            from: "甲".into(),
            since: 1,
        },
    )
    .expect("放得进");
    let inbox = dir.join("inbox");
    let old = inbox.join(".0001-写了一半.json.tmp");
    let fresh = inbox.join(".0002-正在写.json.tmp");
    for path in [&old, &fresh] {
        std::fs::write(path, "{\"kind\":").expect("写得进");
    }
    let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(1200);
    std::fs::File::options()
        .write(true)
        .open(&old)
        .and_then(|f| f.set_modified(long_ago))
        .expect("改得了时刻");
    letter::sweep(&dir);
    assert!(!old.exists(), "旧的临时文件删了");
    assert!(fresh.exists(), "新的不动");
    assert_eq!(letter::scan(&dir).len(), 1, "正经的信不动");
}
