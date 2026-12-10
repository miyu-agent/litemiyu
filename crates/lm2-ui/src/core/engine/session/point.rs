//! `/undo` 撤到哪一句（UN-1，2026-12-03 项目主人定）：每次只撤回到你最近发出的那一句话之前，不论它是开一轮的还是一轮进行中
//! 插进去、被后来的请求带上的。一轮里人中途说的话（[`latest`] 找最近一句还没撤的）是撤回的边界；没有的照旧撤掉整轮。
//!
//! 一轮里每一行归哪一边（照发请求时的先后，同 `lm2_core` 的 `turn/body/plan.rs` 切段）：
//!
//! - 你说的话（各种来处的都算）：在这一句以前落盘的留着，这一句和以后的撤掉；
//! - 回答：发它的那次请求带上了这一句的（记下的 `seen` 够到它的序号）撤掉，没带上的留着；
//! - 工具结果：跟着调用它的那条回答（一次调用和它的结果不拆开）；回答写一半断了、写到上限截掉的那一句跟着前面那条回答；
//! - 别的（一轮结束、压缩、开回合补的那几块等）：落在这一句后面的撤掉。
//!
//! 边界只落在人打的话上：别的会话发来的、后台任务的回报、`空了告诉我` 的通知、循环和定时触发交进来的、人用 `!` 打的命令都不算。
//! 一次请求一起带上的几句（同一段里接着说的）算一句，界面也拼成一条画。

use lm2_core::record::read::{Kind, Record};
use lm2_core::store::Log;

/// 人打的一句话（不是别的会话、任务、通知、循环交进来的，也不是 `!` 命令）。
pub(super) fn human(rec: &Record) -> bool {
    rec.kind == Kind::User
        && rec.shell.is_none()
        && rec.from.is_none()
        && rec.job.is_none()
        && rec.peer.is_none()
        && rec.woke.is_none()
}

/// 第 `[from, to)` 行这一轮（不归它的几行 `holes` 除外）里你最近说的、还没撤的那一句中途的话：它的序号和撤它要跳过的几段。没有的
/// （只有开这一轮的那几句，或者中途的都撤了）是 `None`，照旧撤整轮。`known` 是 `holes` 记全了（这一次运行里跑的一轮）：没记全的
/// （重开会话以后从日志里认的，`undo.rs` 的 `earlier`）只认有一条回答带上了的，免得把留给下一轮的话当成中途的。
pub(super) fn latest(
    log: &Log,
    (from, to): (usize, usize),
    holes: &[usize],
    known: bool,
) -> Option<(u64, Vec<(usize, usize)>)> {
    let mut lines = Vec::new();
    let mut buf = Vec::new();
    for i in (from..to).filter(|i| !holes.contains(i)) {
        log.read(i, &mut buf).ok()?;
        let cut = buf.starts_with(br#"{"k":"cut""#);
        lines.push((i, Record::parse(&buf, true).ok()?, cut));
    }
    // 每条回答的那次请求带上了日志的前几行；块二以前没记的照它自己前面那几行（同 `replay.rs`）。
    let seen = |i: usize, rec: &Record| rec.timing.as_ref().map_or(i as u64, |t| t.seen);
    let answers: Vec<u64> = (lines.iter())
        .filter(|(_, rec, _)| rec.kind == Kind::Assistant)
        .map(|(i, rec, _)| seen(*i, rec))
        .collect();
    let point = lines.iter().rev().find(|(i, rec, _)| {
        let seq = *i as u64 + 1;
        human(rec)
            && !log.skipped(*i)
            && answers.iter().any(|&s| s < seq)
            && (known || answers.iter().any(|&s| s >= seq))
    })?;
    let at = point.0;
    // 每一行撤不撤：调用的编号记着它那条回答撤不撤，结果照它。
    let mut calls: Vec<(&str, bool)> = Vec::new();
    let mut last = false;
    let mut skips: Vec<(usize, usize)> = Vec::new();
    for (i, rec, cut) in &lines {
        let gone = match rec.kind {
            Kind::Assistant => {
                last = seen(*i, rec) > at as u64;
                calls.extend(rec.calls.iter().map(|c| (c.id.as_str(), last)));
                last
            }
            Kind::Tool => (calls.iter().rev())
                .find(|(id, _)| *id == rec.id)
                .map_or(last, |&(_, gone)| gone),
            _ if *cut => last,
            _ => *i >= at,
        };
        if !gone || *i < at {
            continue;
        }
        match skips.last_mut() {
            Some((_, end)) if *end == *i => *end = i + 1,
            _ => skips.push((*i, i + 1)),
        }
    }
    Some((at as u64 + 1, skips))
}

#[cfg(test)]
mod tests {
    //! 边界落在哪一行：一次调用和它的结果不拆开、回答收着的时候插的话、压缩跨在中间、别的会话的话不当边界。

    use lm2_core::openai::{Call, Reply};
    use lm2_core::record;

    use super::latest;

    fn answer(calls: &[&str], seen: u64) -> Vec<u8> {
        let reply = Reply {
            text: "好的 🙂".into(),
            calls: (calls.iter())
                .map(|id| Call {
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
        record::assistant_timed(&reply, "p/m", Some(&timing))
    }

    fn log(lines: &[Vec<u8>]) -> lm2_core::store::Session {
        let s = lm2_core::store::create_memory("s1", std::path::Path::new("/"), "p/m");
        for line in lines {
            s.append(line).expect("写得进");
        }
        s
    }

    #[test]
    fn the_words_said_while_a_tool_ran_are_cut_and_the_result_before_them_stays() {
        // 0 开轮的话，1 调用，2 工具跑着时插的话（落盘在结果前面），3 结果，4 带上了插话的回答，5 收尾。
        let s = log(&[
            record::user("先看看文件 🙂", None),
            answer(&["c1"], 1),
            record::user("顺便看看测试，中文结尾", None),
            record::tool("c1", "read", true, "内容"),
            answer(&[], 4),
            record::end("completed", None),
        ]);
        let got = latest(s.log(), (0, 6), &[], true);
        assert_eq!(
            got,
            Some((3, vec![(2, 3), (4, 6)])),
            "结果留着，插话和以后的撤掉"
        );
        // 撤了它以后再找：没有中途的了，撤整轮。
        s.log().skip(2, 3);
        s.log().skip(4, 6);
        assert_eq!(latest(s.log(), (0, 6), &[], true), None);
    }

    #[test]
    fn words_said_while_the_answer_streamed_in_cut_after_that_answer_and_its_result() {
        // 插话落盘在回答前面（回答流着时说的），那条回答的请求没带上它：回答和结果都留着。
        let s = log(&[
            record::user("一", None),
            record::user("插一句 🐍", None),
            answer(&["c1"], 1),
            record::tool("c1", "read", true, "内容"),
            answer(&[], 4),
            record::end("completed", None),
        ]);
        assert_eq!(
            latest(s.log(), (0, 6), &[], true),
            Some((2, vec![(1, 2), (4, 6)]))
        );
    }

    #[test]
    fn two_sentences_one_request_heard_count_as_one_and_foreign_words_are_not_a_border() {
        let s = log(&[
            record::user("一", None),
            answer(&["c1"], 1),
            record::user("二", None),
            record::user_from("别的会话说的", None, "s2", None),
            record::user("三 🙂", None),
            record::tool("c1", "read", true, "内容"),
            answer(&[], 6),
            record::end("completed", None),
        ]);
        // 「三」是最近一句人打的：从它撤；「别的会话说的」不当边界。
        assert_eq!(
            latest(s.log(), (0, 8), &[], true),
            Some((5, vec![(4, 5), (6, 8)]))
        );
        s.log().skip(4, 5);
        s.log().skip(6, 8);
        // 下一次到「二」：别的会话发来的那句落在它后面，跟着撤。
        assert_eq!(
            latest(s.log(), (0, 8), &[], true),
            Some((3, vec![(2, 5), (6, 8)]))
        );
    }

    #[test]
    fn a_compaction_after_the_words_goes_with_them_and_holes_stay() {
        let compact = record::compact(&record::Compaction {
            upto: 2,
            trigger: "auto".into(),
            summary: "摘要".into(),
            ..record::Compaction::default()
        });
        let s = log(&[
            record::user("一", None),
            answer(&["c1"], 1),
            record::tool("c1", "read", true, "内容"),
            record::user("二 🙂", None),
            compact,
            answer(&[], 5),
            record::user("留给下一轮的话", None),
            record::end("completed", None),
        ]);
        // 第 6 行是留给下一轮的（不归这一轮）：不跳过它，跳过的两段在它两边。
        assert_eq!(
            latest(s.log(), (0, 8), &[6], true),
            Some((4, vec![(3, 6), (7, 8)]))
        );
        // 重开以后认的一轮（不归它的几行没记全）：只认有回答带上了的，留给下一轮的那句不当中途的话。
        assert_eq!(latest(s.log(), (0, 8), &[], false), Some((4, vec![(3, 8)])));
    }

    #[test]
    fn only_the_opening_words_means_the_whole_turn() {
        let s = log(&[
            record::user("一", None),
            record::user("连着说的二", None),
            answer(&["c1"], 2),
            record::tool("c1", "read", true, "内容"),
            answer(&[], 4),
            record::end("completed", None),
        ]);
        assert_eq!(latest(s.log(), (0, 6), &[], true), None);
    }
}
