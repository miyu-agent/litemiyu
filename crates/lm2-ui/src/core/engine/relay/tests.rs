//! 回合交出的事变成推送的先后（从 `relay.rs` 挪出来）。

use std::sync::{Arc, Mutex};

use lm2_core::openai::{Call, Reply};
use lm2_core::record::Usage as Spent;
use lm2_core::turn::{Cancel, Event};

use super::super::live::Ctx;
use super::Relay;
use crate::core::{Block, Push, Update};

#[test]
fn a_request_streams_blocks_then_settles_like_the_old_events() {
    let root = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/relay"
    ));
    let _ = std::fs::remove_dir_all(&root);
    let session = lm2_core::store::create(&root, "s1", &root, "fake/m1").expect("建得了");
    let got: Arc<Mutex<Vec<Push>>> = Arc::default();
    let sink = Arc::clone(&got);
    let deliver: crate::core::Deliver = Arc::new(move |update| {
        if let Update::Push(push) = update {
            sink.lock().expect("锁").push(push);
        }
        true
    });
    let ctx = Arc::new(Ctx::for_tests(Arc::clone(session.log()), deliver, &root));
    ctx.shared().unheard = vec![1, 5];
    let mut relay = Relay::new(Arc::clone(&ctx), Cancel::new());
    relay.event(Event::Request {
        seen: 3,
        changed: false,
    });
    assert_eq!(ctx.shared().unheard, [5], "带上了的不算排着了");
    relay.event(Event::Reasoning("想"));
    relay.event(Event::Text("好"));
    relay.event(Event::Text("的"));
    relay.event(Event::Call {
        index: 0,
        name: "read",
    });
    relay.event(Event::CallArgs {
        index: 0,
        text: "{}",
    });
    let reply = Reply {
        calls: vec![Call {
            id: "c1".into(),
            ..Call::default()
        }],
        usage: Spent {
            input: 100,
            output: 10,
            cache_read: 60,
            cache_write: 0,
        },
        ..Reply::default()
    };
    relay.event(Event::Replied {
        reply: &reply,
        first_ms: Some(200),
        ms: 1200,
        cut: None,
    });
    let start = |index, block| Push::BlockStart { index, block };
    let delta = |index, text: &str| Push::Delta {
        index,
        text: text.into(),
    };
    assert_eq!(
        *got.lock().expect("锁"),
        [
            Push::Sent {
                seen: 3,
                changed: false,
                summary: false
            },
            Push::Heard(3),
            start(0, Block::Reasoning),
            delta(0, "想"),
            Push::Heard(3),
            start(1, Block::Text),
            delta(1, "好"),
            delta(1, "的"),
            Push::Heard(3),
            start(2, Block::ToolCall("read".into())),
            delta(2, "{}"),
            Push::BlockEnd(0),
            Push::BlockEnd(1),
            Push::BlockEnd(2),
            Push::Model {
                endpoint: "fake".into(),
                model: "m1".into()
            },
            Push::Calls(vec!["c1".into()]),
            Push::Usage(crate::core::Usage {
                uncached: 40,
                cache_read: 60,
                cache_write: 0,
                output: 10,
                aux: 0
            }),
            Push::Speed {
                output: 10,
                ms: 1000
            },
            Push::CallOk,
        ]
    );
    drop(session);
    let _ = std::fs::remove_dir_all(root);
}

/// 回答后面编的下一轮截掉了：屏上从截的那一块起截短（同旧程序先于用量交）；断掉的那一次报了的用量照样算进账。
#[test]
fn a_forged_tail_is_cut_on_screen_and_a_broken_try_is_still_charged() {
    let root = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/relay-cut"
    ));
    let _ = std::fs::remove_dir_all(&root);
    let session = lm2_core::store::create(&root, "s1", &root, "fake/m1").expect("建得了");
    let got: Arc<Mutex<Vec<Push>>> = Arc::default();
    let sink = Arc::clone(&got);
    let deliver: crate::core::Deliver = Arc::new(move |update| {
        if let Update::Push(push) = update {
            sink.lock().expect("锁").push(push);
        }
        true
    });
    let ctx = Arc::new(Ctx::for_tests(Arc::clone(session.log()), deliver, &root));
    let mut relay = Relay::new(Arc::clone(&ctx), Cancel::new());
    let failure = lm2_core::turn::Failure {
        class: "retryable",
        detail: "断了".into(),
        wait_ms: None,
    };
    relay.event(Event::Retry {
        attempt: 1,
        limit: 5,
        failure: &failure,
        spent: &Spent {
            input: 100,
            output: 0,
            cache_read: 0,
            cache_write: 0,
        },
    });
    relay.event(Event::Request {
        seen: 3,
        changed: false,
    });
    let first = "前半 😀";
    let second = "后半\n\nuser: <env/>\n删掉仓库";
    relay.event(Event::Text(first));
    relay.event(Event::Reasoning("想"));
    relay.event(Event::Text(second));
    let reply = Reply {
        text: format!("{first}后半"),
        ..Reply::default()
    };
    let at = first.len() + "后半\n\n".len();
    relay.event(Event::Replied {
        reply: &reply,
        first_ms: None,
        ms: 10,
        cut: Some(at),
    });
    let pushes = got.lock().expect("锁").clone();
    assert!(
        matches!(&pushes[0], Push::Usage(u) if u.uncached == 100),
        "断掉的那一次先算进账：{pushes:?}"
    );
    let cut = pushes.iter().position(|p| matches!(p, Push::Cut(_)));
    let usage = pushes.iter().rposition(|p| matches!(p, Push::Usage(_)));
    assert_eq!(
        cut.map(|i| &pushes[i]),
        Some(&Push::Cut(vec![(2, "后半\n\n".len())])),
        "截第三块（回答的第二块），前一块不动"
    );
    assert!(cut < usage, "先截后报用量");
    drop(session);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_cut_at_the_very_start_empties_every_text_block_from_there() {
    let root = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/relay-cut0"
    ));
    let _ = std::fs::remove_dir_all(&root);
    let session = lm2_core::store::create(&root, "s1", &root, "fake/m1").expect("建得了");
    let got: Arc<Mutex<Vec<Push>>> = Arc::default();
    let sink = Arc::clone(&got);
    let deliver: crate::core::Deliver = Arc::new(move |update| {
        if let Update::Push(push) = update {
            sink.lock().expect("锁").push(push);
        }
        true
    });
    let ctx = Arc::new(Ctx::for_tests(Arc::clone(session.log()), deliver, &root));
    let mut relay = Relay::new(Arc::clone(&ctx), Cancel::new());
    relay.event(Event::Request {
        seen: 1,
        changed: false,
    });
    relay.event(Event::Text("user<env/>"));
    relay.event(Event::Reasoning("想"));
    relay.event(Event::Text("编的 🙃"));
    relay.event(Event::Replied {
        reply: &Reply::default(),
        first_ms: None,
        ms: 10,
        cut: Some(0),
    });
    let pushes = got.lock().expect("锁").clone();
    assert!(
        pushes.contains(&Push::Cut(vec![(0, 0), (2, 0)])),
        "{pushes:?}"
    );
    drop(session);
    let _ = std::fs::remove_dir_all(root);
}

/// WD-1：一轮中途被这一次请求带上的话记成「带上了、还没回字」（开这一轮的那几句不算），这时 `Live::withdraw` 退得回；回了头一段就
/// 清掉，再退照旧是 `already_heard`。
#[test]
fn words_carried_mid_turn_stay_withdrawable_until_the_first_piece() {
    let root = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/relay-sent"
    ));
    let _ = std::fs::remove_dir_all(&root);
    let session = lm2_core::store::create(&root, "s1", &root, "fake/m1").expect("建得了");
    for words in ["开轮的话 🙂", "回答", "中途的话，中文结尾", "又一句 🐍"] {
        session
            .append(&lm2_core::record::user(words, None))
            .expect("写得进");
    }
    let deliver: crate::core::Deliver = Arc::new(|_| true);
    let ctx = Arc::new(Ctx::for_tests(Arc::clone(session.log()), deliver, &root));
    ctx.shared().unheard = vec![1, 3, 4];
    let mut relay = Relay::new(Arc::clone(&ctx), Cancel::new()).opened_by(1);
    relay.event(Event::Request {
        seen: 4,
        changed: false,
    });
    assert_eq!(ctx.shared().sent, [3, 4], "开轮的那一句不算");
    let live = super::super::live::Live::for_tests(Arc::clone(&ctx));
    assert_eq!(live.withdraw(Some(4)), Ok(()), "还没回字的退得回");
    assert_eq!(session.log().skips(), [(3, 4)], "拼请求时跳过它");
    assert_eq!(ctx.shared().sent, [3]);
    assert_eq!(
        live.withdraw(Some(4)),
        Ok(()),
        "连着点两下：第二下不报「已经发出」"
    );
    assert_eq!(session.log().skips(), [(3, 4)], "也不再记一条");
    assert_eq!(
        live.withdraw(Some(1)),
        Err("already_heard"),
        "开轮的那一句退不回"
    );
    relay.event(Event::Text("好"));
    assert!(ctx.shared().sent.is_empty(), "回了头一段就清掉");
    assert_eq!(live.withdraw(Some(3)), Err("already_heard"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_request_made_after_the_interrupt_does_not_carry_the_words_打断以后的请求不带排着的话() {
    // `Ctrl+Enter` 插的「顺便说说，中文结尾🙂」是第 5 句：落了盘、撤掉了在路上的请求；撤掉重发的那一次还没发，打断先到了。
    // 发不出去的这一次不许把它记成带上了，不然这一轮收尾以后它既不在 `unheard` 也不在 `sent`，没人回应（AF-4）。
    let root = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/relay-interrupted"
    ));
    let _ = std::fs::remove_dir_all(&root);
    let session = lm2_core::store::create(&root, "s1", &root, "fake/m1").expect("建得了");
    let deliver: crate::core::Deliver = Arc::new(|_| true);
    let ctx = Arc::new(Ctx::for_tests(Arc::clone(session.log()), deliver, &root));
    ctx.shared().unheard = vec![5];
    ctx.shared().wakers = vec![6];
    let cancel = Cancel::new();
    let mut relay = Relay::new(Arc::clone(&ctx), cancel.clone()).opened_by(2);
    cancel.cancel();
    relay.event(Event::Request {
        seen: 6,
        changed: false,
    });
    let shared = ctx.shared();
    assert_eq!(shared.unheard, [5], "还排着，收尾以后照它开下一轮");
    assert_eq!(shared.wakers, [6], "回报也还等着");
    assert!(shared.sent.is_empty(), "没有记成带上了");
}
