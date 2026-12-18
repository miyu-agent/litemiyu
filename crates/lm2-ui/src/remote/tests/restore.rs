//! 恢复撤回（[`crate::remote::undo::restore`]，2026-12-04 帮手四十四，同终端 `/restore`）：一次恢复最近撤的一轮、恢复完了没有、
//! 撤了以后又说了话或者压缩过就不能恢复、恢复以后重开会话照样不跳过。

use std::path::PathBuf;

use lm2_core::openai::Reply;
use lm2_core::record;
use lm2_core::store::{self, Session};

use crate::remote::undo::{self, Turn};

const MODEL: &str = "fake/m1";

fn scratch(name: &str) -> PathBuf {
    let dir = crate::settings::test_root().join(format!(
        "litemiyu-remote-restore-{}-{name}",
        std::process::id()
    ));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("建得了");
    dir
}

/// 说一句、答一句、收尾：交回这一轮。
fn said(session: &Session, text: &str) -> Turn {
    let from = session.len();
    let reply = Reply {
        text: format!("答：{text}"),
        ..Reply::default()
    };
    for line in [
        record::user(text, None),
        record::assistant(&reply, MODEL),
        record::end("completed", None),
    ] {
        session.append(&line).expect("写得进");
    }
    Turn {
        id: from as u64 + 1,
        from,
        to: session.len(),
    }
}

/// 撤最后一轮（同应用点「编辑」）。
fn undo_last(session: &Session) -> u64 {
    let turns = undo::plan(session.log(), None).expect("有能撤的");
    undo::revert(session, &turns).expect("写得进").turns[0]
}

/// 日志里第 `turn` 轮开头那一行跳没跳过。
fn skipped(session: &Session, turn: &Turn) -> bool {
    session.log().skipped(turn.from)
}

#[test]
fn restoring_brings_back_the_latest_undone_turn_one_at_a_time() {
    let root = scratch("order");
    let session = store::create(&root, "s1", &root, MODEL).expect("建得了");
    let one = said(&session, "第一句🍎");
    let two = said(&session, "第二句🍊");
    assert_eq!(undo_last(&session), two.id);
    assert_eq!(undo_last(&session), one.id);
    assert!(skipped(&session, &one) && skipped(&session, &two));
    assert_eq!(
        undo::restore(&session).expect("写得进"),
        Some((one.id, true)),
        "先回来的是最近撤的那一轮，还能再恢复"
    );
    assert!(!skipped(&session, &one) && skipped(&session, &two));
    // 重开会话：照日志认，恢复过的那一轮不再跳过，还能恢复的是第二轮。
    drop(session);
    let reopened = store::open(&root, "s1").expect("开得了");
    assert!(!skipped(&reopened, &one) && skipped(&reopened, &two));
    assert_eq!(
        undo::restore(&reopened).expect("写得进"),
        Some((two.id, false))
    );
    assert!(!skipped(&reopened, &two));
    assert_eq!(
        undo::restore(&reopened).expect("写得进"),
        None,
        "都恢复过了"
    );
    assert_eq!(
        undo::plan(reopened.log(), None).map(|t| t[0].id),
        Ok(two.id),
        "恢复以后又能撤最后一轮"
    );
    drop(std::fs::remove_dir_all(root));
}

#[test]
fn a_new_turn_or_a_compaction_after_the_undo_closes_the_door() {
    let root = scratch("closed");
    let session = store::create(&root, "s2", &root, MODEL).expect("建得了");
    said(&session, "先说一句🙂");
    let gone = said(&session, "要重新生成的这句🔁");
    undo_last(&session);
    said(&session, "重新发的这句🔁");
    assert_eq!(undo::restore(&session).expect("写得进"), None, "又开了一轮");
    assert!(skipped(&session, &gone));
    let gone = said(&session, "再撤一次✂️");
    undo_last(&session);
    let mark = record::compact(&record::Compaction {
        upto: session.len(),
        trigger: "clear".to_owned(),
        ..record::Compaction::default()
    });
    session.append(&mark).expect("写得进");
    assert_eq!(undo::restore(&session).expect("写得进"), None, "清空过");
    assert!(skipped(&session, &gone));
    assert_eq!(
        undo::restore(&store::create(&root, "s3", &root, MODEL).expect("建得了")).expect("写得进"),
        None,
        "新会话没撤过"
    );
    drop(std::fs::remove_dir_all(root));
}
