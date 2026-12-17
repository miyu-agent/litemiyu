//! 撤回、恢复、重做落在日志里的标记，重开会话以后和不重开一样（`store::open` 照标记认跳过的几段，会话线程照日志末尾认还能
//! 恢复的）。

use std::sync::{Arc, Mutex};

use lm2_core::openai::Reply;
use lm2_core::record;
use lm2_core::setup::{Model, Paths};
use lm2_core::turn::Conn;

use super::super::super::live::Ctx;
use super::Owner;
use crate::core::{Push, Update};

type Got = Arc<Mutex<Vec<Update>>>;

fn owner(root: &std::path::Path, session: lm2_core::store::Session, got: &Got) -> Owner {
    let model = Model {
        provider: "fake".into(),
        name: "m1".into(),
        base_url: "http://127.0.0.1:9".into(),
        ..Model::default()
    };
    let conn = Conn::new(&Paths::under(root), &model).expect("备得好");
    let sink = Arc::clone(got);
    let deliver: crate::core::Deliver = Arc::new(move |u| {
        sink.lock().expect("锁").push(u);
        true
    });
    let ctx = Arc::new(Ctx::for_tests(Arc::clone(session.log()), deliver, root));
    Owner::new(session, conn, ctx)
}

#[test]
fn undo_and_restore_after_reopening_match_without_reopening() {
    let root = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/undo-reopen"
    ));
    let _ = std::fs::remove_dir_all(&root);
    let data = Paths::under(&root).data;
    let session = lm2_core::store::create(&data, "s1", &root, "fake/m1").expect("建得了");
    let reply = || record::assistant(&Reply::default(), "fake/m1");
    for line in [
        record::user("一", Some("<env/>\n")),
        reply(),
        record::end("completed", None),
        record::user("二", None),
        reply(),
        record::end("completed", None),
    ] {
        session.append(&line).expect("写得进");
    }
    let got: Got = Arc::default();
    let mut first = owner(&root, session, &got);
    first.revert();
    first.revert();
    assert_eq!(
        first.session.log().skips(),
        [(3, 6), (0, 3)],
        "连着撤了两轮"
    );
    first.unrevert();
    assert_eq!(first.session.log().skips(), [(3, 6)], "恢复最近撤的那一轮");
    drop(first);
    // 重开：照日志认出还撤着的第二轮、还能恢复它。
    let reopened = lm2_core::store::open(&data, "s1").expect("开得了");
    assert_eq!(reopened.log().skips(), [(3, 6)]);
    let mut second = owner(&root, reopened, &got);
    got.lock().expect("锁").clear();
    second.unrevert();
    assert!(second.session.log().skips().is_empty(), "重开以后恢复得了");
    assert!(
        got.lock()
            .expect("锁")
            .iter()
            .any(|u| matches!(u, Update::Push(Push::Unreverted(t)) if t == &[4])),
        "交了「恢复了第二轮」"
    );
    got.lock().expect("锁").clear();
    second.unrevert();
    assert!(
        matches!(&got.lock().expect("锁")[..], [Update::Refused { reason: Some(r), .. }] if r == "nothing_to_unrevert"),
        "没有能再恢复的"
    );
    // 重做：撤掉最后一轮（带着命令编号），那一句带着同一个编号再说一次。
    got.lock().expect("锁").clear();
    second.redo(Some(super::super::super::live::Edited {
        text: "二，改过".into(),
        ..Default::default()
    }));
    let log = second.session.log();
    let mut buf = Vec::new();
    log.read(log.len() - 1, &mut buf).expect("读得了");
    let resent = record::Record::parse(&buf, false).expect("读得懂");
    assert_eq!(resent.text, "二，改过");
    let cause = resent.cause.clone().expect("带着命令编号");
    log.read(log.len() - 2, &mut buf).expect("读得了");
    let revert = record::Record::parse(&buf, false).expect("读得懂");
    assert_eq!(
        (revert.turn, revert.cause.as_ref()),
        (Some(4), Some(&cause))
    );
    drop(second);
    let _ = std::fs::remove_dir_all(root);
}

/// 一条回答：那次请求带上了日志的前 `seen` 行，调了 `calls` 那几次。
fn answer(calls: &[&str], seen: u64) -> Vec<u8> {
    let reply = Reply {
        text: "好的 🙂".into(),
        calls: (calls.iter())
            .map(|id| lm2_core::openai::Call {
                id: (*id).into(),
                name: "read".into(),
                arguments: "{}".into(),
            })
            .collect(),
        ..Reply::default()
    };
    let timing = record::Timing {
        seen,
        ..record::Timing::default()
    };
    record::assistant_timed(&reply, "fake/m1", Some(&timing))
}

fn reverted(got: &Got) -> Vec<Vec<u64>> {
    let got = got.lock().expect("锁");
    (got.iter())
        .filter_map(|u| match u {
            Update::Push(Push::Reverted { turns, .. }) => Some(turns.clone()),
            _ => None,
        })
        .collect()
}

/// UN-1：一轮进行中插进去、被后来的请求带上的那一句，`/undo` 先撤它和它以后的（调用和结果留着），再撤才撤整轮；`/restore` 一次
/// 一次放回来，跳过的几段和撤之前一样（拼出来的请求就一个字节都不差）。重开以后照日志接着撤、接着恢复。
#[test]
fn undo_takes_back_the_words_said_mid_turn_first_and_restore_puts_back_the_same_skips() {
    let root = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/undo-point"
    ));
    let _ = std::fs::remove_dir_all(&root);
    let data = Paths::under(&root).data;
    let session = lm2_core::store::create(&data, "s1", &root, "fake/m1").expect("建得了");
    for line in [
        record::user("先看看文件 🙂", Some("<env/>\n")),
        answer(&["c1"], 1),
        record::user("顺便看看测试，中文结尾", None),
        record::tool("c1", "read", true, "内容"),
        answer(&[], 4),
        record::end("completed", None),
    ] {
        session.append(&line).expect("写得进");
    }
    let got: Got = Arc::default();
    let mut first = owner(&root, session, &got);
    let before = first.session.log().skips();
    first.revert();
    assert_eq!(
        first.session.log().skips(),
        [(2, 3), (4, 6)],
        "只撤插话和以后的"
    );
    first.revert();
    assert_eq!(
        first.session.log().skips(),
        [(2, 3), (4, 6), (0, 6)],
        "再撤才撤整轮"
    );
    assert_eq!(
        reverted(&got),
        [vec![3], vec![1]],
        "先记那一句的序号，再记这一轮"
    );
    first.unrevert();
    assert_eq!(first.session.log().skips(), [(2, 3), (4, 6)]);
    first.unrevert();
    assert_eq!(first.session.log().skips(), before, "恢复以后和撤之前一样");
    first.revert();
    drop(first);
    // 重开：撤着的那一句照日志认出来，还能恢复；接着撤是整轮。
    let reopened = lm2_core::store::open(&data, "s1").expect("开得了");
    assert_eq!(reopened.log().skips(), [(2, 3), (4, 6)]);
    got.lock().expect("锁").clear();
    let mut second = owner(&root, reopened, &got);
    second.revert();
    assert_eq!(reverted(&got), [vec![1]], "重开以后接着撤整轮");
    second.unrevert();
    second.unrevert();
    assert!(
        second.session.log().skips().is_empty(),
        "重开以后两次都恢复得了"
    );
    assert!(
        got.lock()
            .expect("锁")
            .iter()
            .any(|u| matches!(u, Update::Push(Push::Unreverted(t)) if t == &[3])),
        "交了「恢复了那一句」"
    );
    // 重做、编辑的是最近发出的那一句：撤它（带着命令编号），改过的那一句带着同一个编号再说一次。
    got.lock().expect("锁").clear();
    second.redo(Some(super::super::super::live::Edited {
        text: "改过的插话 🐍".into(),
        ..Default::default()
    }));
    let log = second.session.log();
    let mut buf = Vec::new();
    log.read(log.len() - 1, &mut buf).expect("读得了");
    let resent = record::Record::parse(&buf, false).expect("读得懂");
    assert_eq!(resent.text, "改过的插话 🐍");
    log.read(log.len() - 2, &mut buf).expect("读得了");
    let revert = record::Record::parse(&buf, false).expect("读得懂");
    assert_eq!((revert.turn, revert.skip), (Some(3), vec![(2, 3), (4, 6)]));
    drop(second);
    let _ = std::fs::remove_dir_all(root);
}
