//! 重开会话以后说的第一句能撤（2026-12-04 帮手七十）：重开时核心给上一次没跑完的后台命令补一条「上次退出时已停止」（不叫醒她，
//! 写在日志末尾），之后说的第一句开的那一轮，`session/prompt` 回答的轮号（[`undo::opened_at`]）要和撤回（[`undo::plan`]）、
//! 重放（[`undo::Opener`]）认的一样；编辑框里拿到的只有你说的那一句。原来回答带的是这一句自己的行号，撤回回 `unknown_turn`
//! （帮手五十五在模拟器上重现过）。另：`unknown_turn` 分得清「撤过了」和「撤不到」。

use std::path::PathBuf;

use lm2_core::openai::Reply;
use lm2_core::record::{self, read::Kind, read::Record};
use lm2_core::store::{self, Session};

use crate::remote::undo::{self, Refused};

const MODEL: &str = "fake/m1";

fn scratch(name: &str) -> PathBuf {
    let dir = crate::settings::test_root().join(format!(
        "litemiyu-remote-undo-reopen-{}-{name}",
        std::process::id()
    ));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("建得了");
    dir
}

fn put(session: &Session, lines: &[Vec<u8>]) {
    for line in lines {
        session.append(line).expect("写得进");
    }
}

fn reply(text: &str) -> Vec<u8> {
    let reply = Reply {
        text: text.to_owned(),
        ..Reply::default()
    };
    record::assistant(&reply, MODEL)
}

/// 重开会话时补的那一条（同 `lm2_core::jobs` 的 `aborted`：你说的话那一种，带 `job`、`report`、`quiet`）。
fn aborted(job: &str) -> Vec<u8> {
    format!(
        r#"{{"k":"user","text":"<command-ended job=\"{job}\" title=\"睡三十秒😴\" reason=\"aborted\">\n</command-ended>\n","job":"{job}","report":"aborted","quiet":true,"at":1}}"#
    )
    .into_bytes()
}

/// 照重放的认法（[`undo::Opener`]，跳过撤掉的行）列出每一句你说的话和它的轮号。
fn replayed(session: &Session) -> Vec<(String, Option<u64>)> {
    let log = session.log();
    let mut turns = undo::Opener::default();
    let mut seen = Vec::new();
    let mut buf = Vec::new();
    for i in 0..log.len() {
        if log.skipped(i) {
            continue;
        }
        log.read(i, &mut buf).expect("读得了");
        let rec = Record::parse(&buf, false).expect("读得懂");
        let opener = turns.read(i, &rec);
        if rec.kind == Kind::User && rec.job.is_none() {
            seen.push((rec.text.clone(), opener));
        }
    }
    seen
}

#[test]
fn the_first_prompt_after_reopening_with_an_aborted_report_can_be_redone() {
    let root = scratch("aborted");
    let session = store::create(&root, "s1", &root, MODEL).expect("建得了");
    // 上一次运行：说一句、派了一条后台命令、收尾；程序被强行停掉，后台命令没有回报。
    put(
        &session,
        &[
            record::user("起一条后台命令😀", Some("<env/>\n")),
            reply("好的，已经放到后台🚀"),
            record::end("completed", None),
        ],
    );
    // 重开：核心补「上次退出时已停止」。
    let report_at = session.len();
    put(&session, &[aborted("j1")]);
    // 重开以后说的第一句。
    let before = session.len();
    put(
        &session,
        &[
            record::user("重开以后说一句🎈", None),
            reply("收到"),
            record::end("completed", None),
        ],
    );
    let log = session.log();
    let opened = undo::opened_at(log, before).expect("这一句写进去了");
    assert_eq!(
        opened,
        report_at as u64 + 1,
        "轮号照上一轮收尾以后最早的那一条"
    );
    // 撤回认得这个轮号（原来回 unknown_turn）。
    let turns = undo::plan(log, Some(opened)).expect("撤得了");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].id, opened);
    // 编辑框里只有你说的那一句，没有回报的原文。
    let said: Vec<String> = undo::opening(log, &turns[0])
        .into_iter()
        .map(|r| r.text)
        .collect();
    assert_eq!(said, ["重开以后说一句🎈"]);
    // 重放给这一句的轮号同回答的。
    assert_eq!(
        replayed(&session).last(),
        Some(&("重开以后说一句🎈".to_owned(), Some(opened)))
    );
    // 撤掉以后再点同一轮：说「已经撤回了」。
    undo::revert(&session, &turns).expect("写得进");
    let log = session.log();
    assert_eq!(undo::plan(log, Some(opened)), Err(Refused::UnknownTurn));
    assert!(undo::was_undone(log, opened));
    // 恢复了就不算撤过。
    assert!(undo::restore(&session).expect("写得进").is_some());
    assert!(!undo::was_undone(session.log(), opened));
    drop(session);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_turn_number_that_never_opened_a_turn_is_unreachable_not_undone() {
    let root = scratch("unreachable");
    let session = store::create(&root, "s2", &root, MODEL).expect("建得了");
    put(
        &session,
        &[
            record::user("一😀", Some("<env/>\n")),
            reply("答一"),
            record::end("completed", None),
        ],
    );
    let log = session.log();
    // 第 2 行是回答，不是哪一轮的开头。
    assert_eq!(undo::plan(log, Some(2)), Err(Refused::UnknownTurn));
    assert!(!undo::was_undone(log, 2));
    drop(session);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn the_two_unknown_turn_sentences_read_in_the_interface_language() {
    assert_eq!(undo::said("zh", "undone_turn", "turn"), "这一轮已经撤回了");
    assert_eq!(
        undo::said("zh", "unreachable_turn", "turn"),
        "撤不到这一轮：它不在还能撤回的回合里"
    );
    assert_eq!(
        undo::said("en", "undone_turn", "turn"),
        "This turn has already been undone"
    );
    assert!(undo::said("en", "unreachable_turn", "turn").starts_with("This turn cannot be undone"));
}
