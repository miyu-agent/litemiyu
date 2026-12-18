//! 重放的两处缺（帮手七十二，h70 派工单第二部分第 2、3 条）：一轮当中自动压缩过的那一轮（上下文超了先压再答：日志里你说的话后面
//! 先是一条 `overflow` 的压缩、再是回答），终端重开会话、应用重放，各收到什么。

use super::*;

fn compact(trigger: &str) -> Vec<u8> {
    record::compact(&record::Compaction {
        upto: 1,
        trigger: trigger.to_owned(),
        summary: "摘要📝".to_owned(),
        before: 130_000,
        after: 9_000,
        ..record::Compaction::default()
    })
}

/// 终端重开会话时每一轮结束画的最后一行（收尾行的几段；不是收尾行的是 `None`），应用收到的每一轮的明细。
fn both(lines: &[Vec<u8>]) -> (Vec<Option<Vec<String>>>, Vec<Value>) {
    let texts = Config::builtin().unwrap().text().clone();
    let (mut replay, mut t, mut pushes, mut shown) = (
        Replay::new(false),
        Transcript::default(),
        Vec::new(),
        Vec::new(),
    );
    for (i, line) in lines.iter().enumerate() {
        replay.read(i, Record::parse(line, false).unwrap(), &mut pushes);
    }
    replay.finish(true, &mut pushes);
    for p in pushes {
        let ended = matches!(p, Push::TurnEnded(_));
        t.update(Update::Push(p), &texts);
        if ended {
            let last = t.entries.last().unwrap();
            shown.push(
                (last.kind == Kind::Done)
                    .then(|| last.text.split(" · ").map(str::to_owned).collect()),
            );
        }
    }
    let mut b = Book::new(words(), None, (Some(128_000), None));
    let mut got = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        got.extend(b.read(i, &mut Record::parse(line, false).unwrap(), false));
    }
    got.extend(b.replayed());
    (shown, got)
}

#[test]
fn a_turn_that_overflowed_and_compacted_first_still_ends_with_its_usage() {
    let lines = vec![
        line_at(record::user("太长了📏", None), 0),
        line_at(compact("overflow"), 3_000),
        line_at(
            answer("压完了再答🙂", "中转/模型甲", (9_000, 0, 50), 1_000),
            4_200,
        ),
        line_at(record::end("completed", None), 4_300),
    ];
    let (shown, got) = both(&lines);
    assert_eq!(shown.len(), 1);
    assert!(shown[0].is_some(), "终端重开会话：这一轮有收尾行 {shown:?}");
    assert_eq!(got.len(), 1, "应用：这一轮有明细（usage_update 的 turn）");
    assert_eq!(
        parts(&got[0]),
        shown[0].clone().unwrap_or_default(),
        "和终端的收尾行逐段一样"
    );
}
