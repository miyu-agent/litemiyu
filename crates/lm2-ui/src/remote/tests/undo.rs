//! 撤回（[`crate::remote::undo`]，2026-12-03 帮手三十六）：撤最后一轮、一次撤到更早、没有可撤的、点名的不在能撤的里、开头带图的
//! 那一句、撤到压缩以前、撤完重开会话照样跳过、撤完再说一句、后台回报叫醒的那一轮挡住、`session/prompt` 回答的轮号、重放认轮号。

use std::path::PathBuf;

use lm2_core::drivers::media::Image;
use lm2_core::openai::Reply;
use lm2_core::record::{self, read::Record};
use lm2_core::store::{self, Session};

use crate::remote::undo::{self, Refused, Turn};

const MODEL: &str = "fake/m1";

fn scratch(name: &str) -> PathBuf {
    let dir = crate::settings::test_root().join(format!(
        "litemiyu-remote-undo-{}-{name}",
        std::process::id()
    ));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("建得了");
    dir
}

fn reply(text: &str) -> Vec<u8> {
    let reply = Reply {
        text: text.to_owned(),
        ..Reply::default()
    };
    record::assistant(&reply, MODEL)
}

fn put(session: &Session, lines: &[Vec<u8>]) {
    for line in lines {
        session.append(line).expect("写得进");
    }
}

/// 说一句、答一句、收尾：交回这一轮（轮号是那一句的序号）。
fn said(session: &Session, user: Vec<u8>, answer: &str) -> Turn {
    let from = session.len();
    put(
        session,
        &[user, reply(answer), record::end("completed", None)],
    );
    Turn {
        id: from as u64 + 1,
        from,
        to: session.len(),
    }
}

fn picture(dir: &std::path::Path) -> Image {
    let path = dir.join("附件 图🙂.png");
    std::fs::write(&path, b"\x89PNG not really").expect("写得进");
    Image {
        blob: "ab".repeat(32),
        media_type: "image/png".into(),
        name: Some("图🙂.png".into()),
        path: Some(path.display().to_string()),
        width: 2,
        height: 3,
    }
}

#[test]
fn undo_the_last_turn_then_back_to_an_earlier_one_and_the_log_remembers_it() {
    let root = scratch("turns");
    let session = store::create(&root, "s1", &root, MODEL).expect("建得了");
    let image = picture(&root);
    let one = said(
        &session,
        record::user("第一句，写中文😀", Some("<env/>\n")),
        "答一",
    );
    let two = said(
        &session,
        record::user_with("看这张图🖼️", None, None, std::slice::from_ref(&image)),
        "答二",
    );
    let three = said(&session, record::user("第三句🎉", None), "答三");
    let log = session.log();

    // 最后一轮：省掉轮号、给它的轮号一样。
    assert_eq!(undo::plan(log, None), Ok(vec![three]));
    assert_eq!(undo::plan(log, Some(three.id)), Ok(vec![three]));
    // 点名一轮以外的号：没有这一轮、轮号写错了一行、比最后一轮还晚。
    for wrong in [two.id + 1, three.id + 100, 0] {
        assert_eq!(
            undo::plan(log, Some(wrong)),
            Err(Refused::UnknownTurn),
            "{wrong}"
        );
    }
    let undone = undo::revert(&session, &[three]).expect("写得进");
    assert_eq!(undone.turns, [three.id]);
    assert_eq!(log.skips(), [(three.from, three.to)]);
    // 撤过的不能再点名，撤到更早的一次撤两轮（从早到晚交）。
    assert_eq!(undo::plan(log, Some(three.id)), Err(Refused::UnknownTurn));
    let earlier = undo::plan(log, Some(one.id)).expect("够得着");
    assert_eq!(earlier, [one, two]);
    // 开那一轮的话：字和图都在（图照存的路径、名字）。
    let opened = undo::opening(log, &earlier[1]);
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].text, "看这张图🖼️");
    assert_eq!(opened[0].images.len(), 1);
    assert_eq!(opened[0].images[0].path, image.path);
    assert_eq!(opened[0].images[0].name.as_deref(), Some("图🙂.png"));
    assert_eq!(undo::opening(log, &one)[0].text, "第一句，写中文😀");
    let undone = undo::revert(&session, &earlier).expect("写得进");
    assert_eq!(undone.turns, [one.id, two.id]);
    assert_eq!(undo::plan(log, None), Err(Refused::Nothing), "全撤了");
    assert_eq!(undo::plan(log, Some(one.id)), Err(Refused::Nothing));
    // 日志里是一轮一条的 revert（同连按 /undo），从晚到早。
    let mut buf = Vec::new();
    let marks: Vec<u64> = (log.len() - 3..log.len())
        .map(|i| {
            log.read(i, &mut buf).expect("读得了");
            Record::parse(&buf, false)
                .expect("读得懂")
                .turn
                .expect("带轮号")
        })
        .collect();
    assert_eq!(marks, [three.id, two.id, one.id]);
    let skips = log.skips();
    drop(session);

    // 重开：照标记跳过同样几段，终端重开以后的 /undo 也认不出能撤的。
    let reopened = store::open(&root, "s1").expect("开得了");
    assert_eq!(reopened.log().skips(), skips);
    assert_eq!(undo::plan(reopened.log(), None), Err(Refused::Nothing));
    // 撤完再说一句：新的一轮能撤，轮号比撤掉的都大；撤掉的那几轮还是点不着。
    let four = said(&reopened, record::user("重新说一句✨", None), "答四");
    assert!(four.id > three.id);
    assert_eq!(undo::plan(reopened.log(), None), Ok(vec![four]));
    assert_eq!(
        undo::plan(reopened.log(), Some(one.id)),
        Err(Refused::UnknownTurn)
    );
    drop(reopened);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn undoing_past_a_compaction_takes_the_compaction_back_too() {
    let root = scratch("compact");
    let session = store::create(&root, "s2", &root, MODEL).expect("建得了");
    let one = said(&session, record::user("一😀", Some("<env/>\n")), "答一");
    // 第二轮里自动压缩了一次。
    let from = session.len();
    let auto = record::compact(&record::Compaction {
        upto: from + 1,
        trigger: "auto".into(),
        summary: "前面说了一句🙂".into(),
        ..record::Compaction::default()
    });
    put(
        &session,
        &[
            record::user("二", None),
            reply("先答一半"),
            auto,
            reply("答完"),
            record::end("completed", None),
        ],
    );
    let two = Turn {
        id: from as u64 + 1,
        from,
        to: session.len(),
    };
    // 第三轮是手动压缩（`/compact` 单开的那一轮：开它的是压缩那一条）。
    let from = session.len();
    let manual = record::compact(&record::Compaction {
        upto: from,
        trigger: "manual".into(),
        summary: "又压了一次".into(),
        ..record::Compaction::default()
    });
    put(&session, &[manual, record::end("completed", None)]);
    let three = Turn {
        id: from as u64 + 1,
        from,
        to: session.len(),
    };
    let log = session.log();
    assert_eq!(log.checkpoint(log.len()).map(|c| c.line), Some(three.from));
    // 压缩那一轮开头没有你说的话：撤回交回的话是空的。
    assert_eq!(undo::plan(log, None), Ok(vec![three]));
    assert!(undo::opening(log, &three).is_empty());
    let plan = undo::plan(log, Some(one.id)).expect("够得着压缩以前");
    assert_eq!(plan, [one, two, three]);
    let undone = undo::revert(&session, &plan).expect("写得进");
    assert_eq!((undone.compactions, undone.clears), (2, 0));
    // 两次压缩都不算数了：拼请求照压缩以前的原文。
    assert_eq!(log.checkpoint(log.len()).map(|c| c.line), None);
    drop(session);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_turn_woken_by_a_report_cannot_be_undone_nor_reached_past() {
    let root = scratch("woke");
    let session = store::create(&root, "s3", &root, MODEL).expect("建得了");
    let one = said(&session, record::user("一😀", Some("<env/>\n")), "答一");
    // 后台回报叫醒的一轮：没有你说的话开头（同终端重开会话以后的 /undo，认到它就停）。
    put(
        &session,
        &[reply("回报到了🔔"), record::end("completed", None)],
    );
    let log = session.log();
    assert_eq!(undo::plan(log, None), Err(Refused::Nothing));
    assert_eq!(undo::plan(log, Some(one.id)), Err(Refused::Nothing));
    drop(session);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn the_turn_a_prompt_opened_and_the_turns_replay_reports() {
    let root = scratch("ids");
    let session = store::create(&root, "s4", &root, MODEL).expect("建得了");
    let one = said(&session, record::user("一😀", Some("<env/>\n")), "答一");
    let before = session.len();
    assert_eq!(undo::opened_at(session.log(), before), None, "还没写进去");
    // 说的这一句前面先落了一行别的（后台命令的回报这类）：轮号照你说的那一行。
    put(&session, &[reply("插进来的一行")]);
    let two = said(&session, record::user("二🎈", None), "答二");
    assert_eq!(two.from, before + 1);
    assert_eq!(undo::opened_at(session.log(), before), Some(two.id));
    // 重放照没跳过的行认：每一句你说的话标上它那一轮的轮号。
    undo::revert(&session, &[two]).expect("写得进");
    let three = said(&session, record::user("三🎯", None), "答三");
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
        if rec.kind == record::read::Kind::User {
            seen.push((rec.text.clone(), opener));
        }
    }
    assert_eq!(
        seen,
        [
            ("一😀".to_owned(), Some(one.id)),
            ("三🎯".to_owned(), Some(three.id))
        ]
    );
    drop(session);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn refusals_read_in_the_interface_language() {
    assert_eq!(
        undo::said("zh", Refused::Nothing.reason(), ""),
        "没有可撤回的回合"
    );
    assert_eq!(
        undo::said("en", Refused::Nothing.reason(), ""),
        "Nothing to undo"
    );
    assert!(undo::said("zh", Refused::UnknownTurn.reason(), "turn").contains("撤"));
    assert_eq!(undo::said("zh", "bad_value", "turn"), "「turn」的值不对");
}
