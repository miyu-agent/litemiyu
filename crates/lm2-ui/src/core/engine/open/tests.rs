//! 切回留在后台、还在跑的会话（2026-11-28 帮手七十九，丁 2 第 4 处）：补发最后一次看日志长度以后、开闸以前，会话线程把这一轮
//! 做完了（落了盘、推送关在闸后面丢了）。开闸以后要照日志补上，不然界面一直显示「在回答」。

use std::sync::{Arc, Mutex};

use super::{catch_up, replay};
use crate::core::{Push, Update};

/// 收补发的一头：推送照先后记下，每一块当场回一声。
fn collector() -> (crate::core::Deliver, Arc<Mutex<Vec<Push>>>) {
    let got: Arc<Mutex<Vec<Push>>> = Arc::default();
    let sink = Arc::clone(&got);
    let deliver: crate::core::Deliver = Arc::new(move |update| {
        if let Update::Replayed { pushes, done } = update {
            sink.lock().expect("锁得上").extend(pushes);
            if done.send(()).is_err() {}
        }
        true
    });
    (deliver, got)
}

fn ended(got: &Arc<Mutex<Vec<Push>>>) -> bool {
    got.lock()
        .expect("锁得上")
        .iter()
        .any(|p| matches!(p, Push::TurnEnded(_)))
}

#[test]
fn a_turn_that_ends_before_the_gate_opens_is_caught_up_from_the_log() {
    let root = crate::settings::test_root().join("open-catch-up");
    let _ = std::fs::remove_dir_all(&root);
    let session = lm2_core::store::create(&root, "s1", &root, "fake/m1").expect("建得了");
    // 这一轮开着：你说的一句落了盘，回答还没来。
    session
        .append(&lm2_core::record::user(
            "🙂看看构建日志，链接错在哪😀",
            None,
        ))
        .expect("写得进");
    let log = session.log();
    let (deliver, got) = collector();
    // 补发（留在后台、还在跑的照 `follow` 读到不再长；还在跑的这一轮不收尾）。
    let (_, read) = replay(&deliver, log, (log.len(), true), false, (None, None)).expect("读得了");
    assert_eq!(read, log.len(), "读到了末尾");
    assert!(!ended(&got), "补发时这一轮还在跑");
    // 补发看完长度以后、开闸以前：会话线程把这一轮做完了，落了盘，推送关在闸后面丢了。
    session
        .append(r#"{"k":"assistant","text":"链接顺序不对：第二个静态库要放在后面🎉","model":"fake/m1","at":1}"#.as_bytes())
        .expect("写得进");
    session
        .append(br#"{"k":"end","reason":"completed","at":2}"#)
        .expect("写得进");
    assert!(!ended(&got), "原来到这里为止：界面收不到这一轮结束");
    // 开闸以后补读新增的行。
    catch_up(&deliver, log, read);
    assert!(
        ended(&got),
        "补上了这一轮结束：{:?}",
        got.lock().expect("锁得上")
    );
    let said = got
        .lock()
        .expect("锁得上")
        .iter()
        .any(|p| format!("{p:?}").contains("第二个静态库"));
    assert!(said, "补上了回答的字");
    // 没有新增的：什么都不交。
    let before = got.lock().expect("锁得上").len();
    catch_up(&deliver, log, log.len());
    assert_eq!(got.lock().expect("锁得上").len(), before, "没有新增的不交");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn open_gate_replays_in_flight_request_and_merges_deltas() {
    use super::{Flight, gated};
    use crate::core::Block;
    use std::sync::atomic::AtomicBool;

    let root = crate::settings::test_root().join("open-flight");
    let _ = std::fs::remove_dir_all(&root);
    let session = lm2_core::store::create(&root, "s1", &root, "fake/m1").expect("建得了");
    let got: Arc<Mutex<Vec<Push>>> = Arc::default();
    let sink = Arc::clone(&got);
    // 补交时垫的钟（CT-9g）另有一条测试看（`open_gate_pads_each_push_with_when_it_arrived`），这里只数推送本身。
    let deliver: crate::core::Deliver = Arc::new(move |update| {
        if let Update::PushOf { push, .. } = update
            && !matches!(push, Push::Clock(_))
        {
            sink.lock().expect("锁得上").push(push);
        }
        true
    });
    let muted = Arc::new(AtomicBool::new(true));
    let flight = Flight::new();
    let gate = gated(&deliver, &muted, &flight, "s1".into());

    assert!(gate(Update::Push(Push::Sent {
        seen: 2,
        changed: false,
        summary: false,
    })));
    assert!(gate(Update::Push(Push::BlockStart {
        index: 0,
        block: Block::Text,
    })));
    assert!(gate(Update::Push(Push::Delta {
        index: 0,
        text: "前半截".into(),
    })));
    assert!(gate(Update::Push(Push::Delta {
        index: 0,
        text: "拼接".into(),
    })));
    assert!(got.lock().expect("锁得上").is_empty(), "关闸时不交出去");

    flight.open_gate(&deliver, &muted, session.log(), 0, "s1");
    let replayed = got.lock().expect("锁得上").clone();
    assert_eq!(replayed.len(), 3, "Sent + BlockStart + 合并后的 Delta");
    assert!(matches!(
        &replayed[2],
        Push::Delta { index: 0, text } if text == "前半截拼接"
    ));

    // 请求完成后清空，再次关闸再开不重复补发
    assert!(gate(Update::Push(Push::CallOk)));
    muted.store(true, std::sync::atomic::Ordering::SeqCst);
    let before = got.lock().expect("锁得上").len();
    flight.open_gate(&deliver, &muted, session.log(), 0, "s1");
    assert_eq!(
        got.lock().expect("锁得上").len(),
        before,
        "CallOk 后不再补发"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// 切进子会话（CT-9e）：拿着闸的锁照 [`Update::ViewPush`] 补交正在流的那一次请求，每条前面垫上它到的时刻、末了把钟拨回
/// 现在，再设「有人看着」；之后经闸到的照常走闸。
#[test]
fn open_view_hands_the_request_in_flight_with_its_clock_then_marks_viewed() {
    use super::{Flight, gated};
    use crate::core::Block;
    use std::sync::atomic::{AtomicBool, Ordering};

    let root = crate::settings::test_root().join("open-view-flight");
    let _ = std::fs::remove_dir_all(&root);
    let session = lm2_core::store::create(&root, "k1", &root, "fake/m1").expect("建得了");
    let got: Arc<Mutex<Vec<(String, Push)>>> = Arc::default();
    let sink = Arc::clone(&got);
    let deliver: crate::core::Deliver = Arc::new(move |update| {
        if let Update::ViewPush { session, push } = update {
            sink.lock().expect("锁得上").push((session, push));
        }
        true
    });
    // 子会话的闸一直开着（往父会话交）；这里只看补交的那一份。
    let muted = Arc::new(AtomicBool::new(false));
    let flight = Flight::new();
    let quiet: crate::core::Deliver = Arc::new(|_| true);
    let gate = gated(&quiet, &muted, &flight, "k1".into());
    let before = crate::time::Timestamp::now();
    for push in [
        Push::Sent {
            seen: 3,
            changed: false,
            summary: false,
        },
        Push::BlockStart {
            index: 0,
            block: Block::Reasoning,
        },
        Push::Delta {
            index: 0,
            text: "前半段思考😀".into(),
        },
        Push::Delta {
            index: 0,
            text: "\r\n接着想".into(),
        },
    ] {
        assert!(gate(Update::Push(push)));
    }
    let viewed = AtomicBool::new(false);
    flight.open_view(&deliver, &viewed, session.log(), 0, "k1");
    assert!(viewed.load(Ordering::SeqCst), "补交完才算有人看着");
    let got = got.lock().expect("锁得上").clone();
    assert!(got.iter().all(|(s, _)| s == "k1"), "照子会话的编号交");
    let pushes: Vec<Push> = got.into_iter().map(|(_, p)| p).collect();
    assert_eq!(
        pushes.len(),
        7,
        "三条推送各垫一次钟，末了拨回现在：{pushes:?}"
    );
    for at in [0, 2, 4] {
        assert!(
            matches!(&pushes[at], Push::Clock(Some(t)) if *t >= before),
            "第 {at} 条是它到的时刻：{pushes:?}"
        );
    }
    assert!(matches!(&pushes[1], Push::Sent { seen: 3, .. }));
    assert!(matches!(
        &pushes[3],
        Push::BlockStart {
            index: 0,
            block: Block::Reasoning
        }
    ));
    assert!(
        matches!(&pushes[5], Push::Delta { index: 0, text } if text == "前半段思考😀\r\n接着想")
    );
    assert!(matches!(&pushes[6], Push::Clock(None)));
    let _ = std::fs::remove_dir_all(&root);
}

/// 切回留在后台、正在流的会话（CT-9g）：开闸补交还没落盘的那一次请求时，同切进子会话一样每条前面垫上它到的时刻、末了把钟
/// 拨回现在。原来不垫钟：正在想的那一段从切回来的这一刻起读秒。
#[test]
fn open_gate_pads_each_push_with_when_it_arrived() {
    use super::{Flight, gated};
    use crate::core::Block;
    use std::sync::atomic::{AtomicBool, Ordering};

    let root = crate::settings::test_root().join("open-gate-clock");
    let _ = std::fs::remove_dir_all(&root);
    let session = lm2_core::store::create(&root, "s1", &root, "fake/m1").expect("建得了");
    let got: Arc<Mutex<Vec<(String, Push)>>> = Arc::default();
    let sink = Arc::clone(&got);
    let deliver: crate::core::Deliver = Arc::new(move |update| {
        if let Update::PushOf { session, push } = update {
            sink.lock().expect("锁得上").push((session, push));
        }
        true
    });
    let muted = Arc::new(AtomicBool::new(true));
    let flight = Flight::new();
    let gate = gated(&deliver, &muted, &flight, "s1".into());
    let before = crate::time::Timestamp::now();
    for push in [
        Push::Sent {
            seen: 3,
            changed: false,
            summary: false,
        },
        Push::BlockStart {
            index: 0,
            block: Block::Reasoning,
        },
        Push::Delta {
            index: 0,
            text: "前半段思考😀".into(),
        },
        Push::Delta {
            index: 0,
            text: "\r\n接着想🎉".into(),
        },
    ] {
        assert!(gate(Update::Push(push)));
    }
    assert!(got.lock().expect("锁得上").is_empty(), "关闸时不交出去");
    let after = crate::time::Timestamp::now();
    flight.open_gate(&deliver, &muted, session.log(), 0, "s1");
    assert!(!muted.load(Ordering::SeqCst), "补交完开了闸");
    let got = got.lock().expect("锁得上").clone();
    assert!(got.iter().all(|(s, _)| s == "s1"), "照会话的编号交");
    let pushes: Vec<Push> = got.into_iter().map(|(_, p)| p).collect();
    assert_eq!(
        pushes.len(),
        7,
        "三条推送各垫一次钟，末了拨回现在：{pushes:?}"
    );
    for at in [0, 2, 4] {
        assert!(
            matches!(&pushes[at], Push::Clock(Some(t)) if *t >= before && *t <= after),
            "第 {at} 条是它到的时刻：{pushes:?}"
        );
    }
    assert!(matches!(&pushes[1], Push::Sent { seen: 3, .. }));
    assert!(matches!(
        &pushes[3],
        Push::BlockStart {
            index: 0,
            block: Block::Reasoning
        }
    ));
    assert!(
        matches!(&pushes[5], Push::Delta { index: 0, text } if text == "前半段思考😀\r\n接着想🎉")
    );
    assert!(matches!(&pushes[6], Push::Clock(None)));
    let _ = std::fs::remove_dir_all(&root);
}
