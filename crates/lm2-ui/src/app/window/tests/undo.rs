//! 只留几屏和全留逐格对照，撤销那几样（第十五趟）：日志里中间撤过几轮（撤的那几轮跨了好几段，撤的时候早放掉了）、撤了又
//! 恢复，打开以后翻到顶、翻回底一屏屏一样；打开以后看着撤掉最后一轮，再翻上去翻回来也一样。

use crate::term::event::KeyCode;

use super::{Event, Ui, both, line, session};
use crate::compat::event::Undid;

use crate::core::{Push, Update};

/// 序号不小于 `from` 的那几行往后挪 `by`：行的序号，和回答里记的「这一次请求带上了前几行」（`seen`）。新日志里别的格不记
/// 序号（撤回的 `turn`、`skip` 是插进去的那几条自己写的）。
fn shift(event: &mut Event, from: u64, by: u64) {
    if event.seq.get() >= from {
        event.seq = super::Seq(event.seq.get() + by);
    }
    let Some(at) = event.line.find(r#""seen":"#) else {
        return;
    };
    let digits = &event.line[at + 7..];
    let len = digits.bytes().take_while(u8::is_ascii_digit).count();
    let Ok(seen) = digits[..len].parse::<u64>() else {
        return;
    };
    if seen >= from {
        event
            .line
            .replace_range(at + 7..at + 7 + len, &(seen + by).to_string());
    }
}

/// 在第 `after` 轮结束以后插几行（`made` 照插在哪个序号、每一轮开它的那句话的序号、每一轮收尾那一行的序号写出来），后面的
/// 序号往后挪。
pub(super) fn insert(
    events: &mut Vec<Event>,
    after: usize,
    made: impl Fn(u64, &[u64], &[u64]) -> Vec<String>,
) {
    let starts = |k: &str| -> Vec<u64> {
        events
            .iter()
            .filter(|e| e.line.starts_with(k))
            .map(|e| e.seq.get())
            .collect()
    };
    let turns = starts(r#"{"k":"user""#);
    let ends = starts(r#"{"k":"end""#);
    let ended = ends[after];
    let added = made(ended + 1, &turns, &ends);
    let by = added.len() as u64;
    for event in events.iter_mut() {
        shift(event, ended + 1, by);
    }
    let at = events
        .iter()
        .position(|e| e.seq.get() == ended + 1 + by)
        .unwrap_or(events.len());
    let lines = added
        .into_iter()
        .enumerate()
        .map(|(k, text)| line(ended + 1 + k as u64, text));
    events.splice(at..at, lines);
}

/// 撤掉（`unrevert` 是恢复）开它的那句话序号是 `turns[from..=to]` 的那几轮：跳过从第一轮开头到最后一轮收尾那几行。
pub(super) fn mark(kind: &str, turns: &[u64], ends: &[u64], (from, to): (usize, usize)) -> String {
    let list: Vec<String> = turns[from..=to].iter().map(u64::to_string).collect();
    let skip = format!("[[{},{}]]", turns[from] - 1, ends[to]);
    match from == to {
        true => format!(r#"{{"k":"{kind}","turn":{},"skip":{skip}}}"#, turns[from]),
        false => format!(
            r#"{{"k":"{kind}","turns":[{}],"skip":{skip}}}"#,
            list.join(",")
        ),
    }
}

/// 120 轮：第 40 轮结束后撤掉第 38–40 轮；第 80 轮结束后撤掉第 80 轮又恢复（`/restore`）。
fn undone_session() -> Vec<Event> {
    let mut events = session(120);
    // 先插前面的：后插的那几条只记它前面的行，不跟着挪。
    insert(&mut events, 40, |_, turns, ends| {
        vec![mark("revert", turns, ends, (38, 40))]
    });
    insert(&mut events, 80, |_, turns, ends| {
        vec![
            mark("revert", turns, ends, (80, 80)),
            mark("unrevert", turns, ends, (80, 80)),
        ]
    });
    events
}

/// 翻到顶、再翻回底，一屏屏一样。
pub(super) fn page_up_and_back(full: &mut Ui, kept: &mut Ui) {
    let mut pages = 0;
    while full.first() > 0 {
        pages += 1;
        both(full, kept, KeyCode::PageUp, &format!("上翻第 {pages} 下"));
        assert!(pages < 2000, "翻不到顶");
    }
    let mut down = 0;
    while full.app.screen.view.top.is_some() {
        down += 1;
        both(full, kept, KeyCode::PageDown, &format!("下翻第 {down} 下"));
        assert!(down < 4000, "翻不回底");
    }
}

#[test]
fn turns_undone_long_ago_stay_hidden_when_read_back_and_match_screen_by_screen() {
    let events = undone_session();
    let mut full = Ui::open(&events, usize::MAX, 72, 20);
    let mut kept = Ui::open(&events, super::super::SCREENS, 72, 20);
    assert_eq!(full.draw(), kept.draw(), "打开以后底下一样");
    let shown = |ui: &Ui, text: &str| {
        ui.app
            .talk
            .transcript
            .entries
            .iter()
            .any(|e| !e.hidden && e.text.contains(text))
    };
    assert!(!shown(&full, "第 39 轮回答"), "撤掉的那几轮藏着");
    assert!(shown(&full, "第 80 轮回答"), "撤了又恢复的那一轮露着");
    let lines = |ui: &Ui| {
        let kind = crate::transcript::Kind::Undo;
        ui.app
            .talk
            .transcript
            .entries
            .iter()
            .filter(|e| e.kind == kind && !e.hidden)
            .count()
    };
    assert_eq!(
        lines(&full),
        1,
        "恢复去掉了它那一行撤销说明，只剩第 38–40 轮的"
    );

    page_up_and_back(&mut full, &mut kept);
    assert!(
        !shown(&kept, "第 39 轮回答") && !shown(&kept, "第 38 轮的第 0 行问话"),
        "读回来的段里撤掉的那几轮照样藏着"
    );
}

#[test]
fn undoing_the_last_turn_while_watching_matches_after_paging() {
    let events = session(90);
    let mut full = Ui::open(&events, usize::MAX, 72, 20);
    let mut kept = Ui::open(&events, super::super::SCREENS, 72, 20);
    let last = events
        .iter()
        .rev()
        // 新日志没有「一轮开始」的记录：一轮的编号是开它的那句话的序号（`core/engine/replay.rs`）。
        .find(|e| e.line.starts_with(r#"{"k":"user""#))
        .map(|e| e.seq.get())
        .expect("有一轮");
    let seq = events.last().map_or(0, |e| e.seq.get()) + 1;
    for ui in [&mut full, &mut kept] {
        ui.app.core(Update::Push(Push::Reverted {
            turns: vec![last],
            seq,
            cause: None,
        }));
        ui.app.core(Update::Undone {
            restore: false,
            undid: Undid::default(),
        });
    }
    let (a, b) = (full.settle(), kept.settle());
    assert_eq!(a, b, "撤掉以后一样");
    assert!(
        a.iter()
            .any(|l| l.contains("↶ 已撤回 · /restore 恢复 · 第 89 轮")),
        "撤销说明那一行贴着底：\n{}",
        a.join("\n")
    );
    page_up_and_back(&mut full, &mut kept);
}

#[test]
fn what_the_undo_also_undid_is_drawn_whichever_comes_first_and_after_paging() {
    // A15（Miyu 终端 `ui/undo_rows.rs::rows`、`transcript/words.rs::undo_counts`）：撤销的回应说撤掉了压缩、清空：说明那一行
    // 下面各一行；点开最后一行写停了几个任务。回应先到、推送先到都一样；翻到顶（说明那一段放掉）再翻回来，几行照旧。
    let events = session(90);
    let last = events
        .iter()
        .rev()
        // 新日志没有「一轮开始」的记录：一轮的编号是开它的那句话的序号（`core/engine/replay.rs`）。
        .find(|e| e.line.starts_with(r#"{"k":"user""#))
        .map(|e| e.seq.get())
        .expect("有一轮");
    let seq = events.last().map_or(0, |e| e.seq.get()) + 1;
    let undid = Undid {
        compactions: 1,
        clears: 1,
        jobs: 2,
    };
    let reverted = || {
        Update::Push(Push::Reverted {
            turns: vec![last],
            seq,
            cause: None,
        })
    };
    let answered = || Update::Undone {
        restore: false,
        undid,
    };
    let mut full = Ui::open(&events, usize::MAX, 72, 20);
    let mut kept = Ui::open(&events, super::super::SCREENS, 72, 20);
    // 一个先到推送，一个先到回应。
    full.app.core(reverted());
    full.app.core(answered());
    kept.app.core(answered());
    kept.app.core(reverted());
    let (a, b) = (full.settle(), kept.settle());
    assert_eq!(a, b, "谁先到都一样");
    let has = |screen: &[String], text: &str| screen.iter().any(|l| l.contains(text));
    assert!(
        has(&a, "↶ 已撤回 · /restore 恢复")
            && has(&a, "  已撤回压缩，上下文恢复到压缩前")
            && has(&a, "  已撤回清空，上下文恢复到清空前"),
        "头一行下面两行，和「已撤回」对齐：\n{}",
        a.join("\n")
    );
    assert!(!has(&a, "已停止 2 个任务"), "停了几个任务收着不写");
    page_up_and_back(&mut full, &mut kept);
    let back = kept.settle();
    assert!(
        has(&back, "已撤回压缩，上下文恢复到压缩前")
            && has(&back, "已撤回清空，上下文恢复到清空前"),
        "放掉又读回来的那一段照旧写着：\n{}",
        back.join("\n")
    );
    // 点开：最后一行写停了几个任务。
    for ui in [&mut full, &mut kept] {
        let line = ui
            .app
            .talk
            .transcript
            .entries
            .iter_mut()
            .rev()
            .find(|e| e.kind == crate::transcript::Kind::Undo)
            .expect("有说明那一行");
        line.open = true;
    }
    let (a, b) = (full.settle(), kept.settle());
    assert_eq!(a, b, "点开以后一样");
    assert!(
        has(&a, "  已停止 2 个任务"),
        "点开最后写停了几个任务：\n{}",
        a.join("\n")
    );
}
