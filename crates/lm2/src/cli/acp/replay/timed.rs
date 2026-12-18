//! Android 上重放的步骤带上时刻（2026-12-04 帮手四十四，约定「核心经 ACP 补的几样（再续）」第七节）：思考的那一块带起止和
//! 用时，工具调用带开始的时刻，它收尾的那一条带做完的时刻和这一步的用时。算法同终端重放（`lm2-ui` 的
//! `core/engine/replay.rs` 的 `answer`）：这一次请求发出去的时刻 = 回答落盘的时刻往回倒整次用的毫秒，每一块的起止照记下的偏移；
//! 没有这一块的起止的照回答落盘的那一刻，没有时刻的旧记录什么都不带。
//!
//! 思考想到下一块（回答的字、调用）开始为止（[`thought`]，2026-12-16 帮手一百五十八）：现场的应用、终端都在下一块开始时停表，原来
//! 重放照思考最后一段到的时刻停，重开以后每段思考少了那一截（实测 0.7s 变 0.4s）。工具做完的那一条另带这一步真跑的起止
//! （[`ran`]：`ranAt`、`ranMs`）：现场的应用照「开始跑」到「做完」算，原来重放只给「模型开始写这个调用」的时刻，重开以后多算了
//! 写参数和同一次回答里前面几条调用跑的时间（实测 119 ms 变 720 ms）。

use lm2_core::record::Record;
use lm2_ui::json::Value;

use super::super::rpc::{obj, put};

/// 一条回答里第 `block` 块（0 是思考、1 是回答、2 起是第几次调用加 2）的起止（毫秒时刻）。
pub fn span(rec: &Record, block: u64) -> Option<(u64, u64)> {
    let at = rec.at?;
    let timing = rec.timing.as_ref();
    let sent = at.saturating_sub(timing.map_or(0, |t| t.ms));
    let found = timing.and_then(|t| t.spans.iter().find(|s| s.0 == block));
    Some(found.map_or((at, at), |s| (sent + s.1, sent + s.2)))
}

/// 一条回答里思考那一块的起止（毫秒时刻）：从第一段到的时刻，到思考以后头一个开始的别的块（回答的字、调用）开始的时刻；后面没有
/// 别的块的到最后一段思考到的时刻。没有时刻的旧记录是 `None`。
pub fn thought(rec: &Record) -> Option<(u64, u64)> {
    let (from, last) = span(rec, 0)?;
    let Some(timing) = rec
        .timing
        .as_ref()
        .filter(|t| t.spans.iter().any(|s| s.0 == 0))
    else {
        return Some((from, last));
    };
    let sent = from - timing.spans.iter().find(|s| s.0 == 0).map_or(0, |s| s.1);
    let next = (timing.spans.iter())
        .filter(|s| s.0 != 0)
        .map(|s| sent + s.1)
        .filter(|&start| start >= last)
        .min();
    Some((from, next.unwrap_or(last)))
}

/// 给工具做完的那一条加上这一步真跑的起止（`_meta.litemiyu` 的 `ranAt`、`ranMs`）：`from` 是开始跑的时刻（这次回答落盘、同一次
/// 回答里上一条调用做完的那一刻），`to` 是做完的时刻。缺一个、或者倒过来的原样交回。
pub fn ran(mut update: Value, from: Option<u64>, to: Option<u64>) -> Value {
    let (Some(from), Some(to)) = (from, to) else {
        return update;
    };
    if to < from {
        return update;
    }
    if update["_meta"]["litemiyu"].is_null() {
        put(&mut update, "_meta", obj([("litemiyu", obj([]))]));
    }
    let lm = &mut update["_meta"]["litemiyu"];
    put(lm, "ranAt", from.into());
    put(lm, "ranMs", (to - from).into());
    update
}

/// 给一条更新加上 `_meta.litemiyu` 的 `startedAt`、`endedAt`，两个都有的另加 `tookMs`（已经有 `_meta.litemiyu` 的接在里面）。
/// 两个都没有的原样交回。
pub fn stamped(mut update: Value, started: Option<u64>, ended: Option<u64>) -> Value {
    if started.is_none() && ended.is_none() {
        return update;
    }
    if update["_meta"]["litemiyu"].is_null() {
        put(&mut update, "_meta", obj([("litemiyu", obj([]))]));
    }
    let lm = &mut update["_meta"]["litemiyu"];
    if let Some(started) = started {
        put(lm, "startedAt", started.into());
    }
    if let Some(ended) = ended {
        put(lm, "endedAt", ended.into());
    }
    if let (Some(started), Some(ended)) = (started, ended) {
        put(lm, "tookMs", ended.saturating_sub(started).into());
    }
    update
}

#[cfg(test)]
mod tests {
    use lm2_core::record::{Record, Timing};
    use lm2_ui::json::Value;

    use super::super::super::wire::chunk;
    use super::{ran, span, stamped, thought};

    fn answer(at: Option<u64>, timing: Option<Timing>) -> Record {
        Record {
            at,
            timing,
            ..Record::default()
        }
    }

    #[test]
    fn blocks_are_placed_back_from_when_the_answer_was_written() {
        let timing = Timing {
            seen: 3,
            first: Some(400),
            ms: 5_000,
            spans: vec![(0, 100, 1_100), (2, 1_200, 4_900)],
            bound: None,
            alone: false,
        };
        let rec = answer(Some(1_000_000), Some(timing));
        assert_eq!(span(&rec, 0), Some((995_100, 996_100)), "思考");
        assert_eq!(span(&rec, 2), Some((996_200, 999_900)), "第一次调用");
        assert_eq!(
            span(&rec, 3),
            Some((1_000_000, 1_000_000)),
            "没记起止的照落盘的那一刻"
        );
        assert_eq!(span(&answer(None, None), 0), None, "旧记录没有时刻");
        assert_eq!(span(&answer(Some(7), None), 2), Some((7, 7)));
    }

    /// 思考想到下一块开始为止（现场的应用、终端都在那时停表）；后面没有别的块、别的块在思考完以前就开始了的到最后一段为止。
    #[test]
    fn a_thought_lasts_until_the_next_block_starts() {
        let timing = |spans: Vec<(u64, u64, u64)>| Timing {
            seen: 3,
            first: Some(5),
            ms: 5_000,
            spans,
            bound: None,
            alone: false,
        };
        let rec = answer(
            Some(1_000_000),
            Some(timing(vec![
                (0, 100, 1_100),
                (2, 1_400, 4_900),
                (3, 1_200, 1_300),
            ])),
        );
        assert_eq!(
            thought(&rec),
            Some((995_100, 996_200)),
            "到第二次调用开始写"
        );
        let rec = answer(
            Some(1_000_000),
            Some(timing(vec![(0, 100, 1_100), (1, 1_150, 2_000)])),
        );
        assert_eq!(thought(&rec), Some((995_100, 996_150)), "到回答的头一个字");
        let rec = answer(Some(1_000_000), Some(timing(vec![(0, 100, 1_100)])));
        assert_eq!(thought(&rec), Some((995_100, 996_100)), "后面什么都没有");
        let rec = answer(
            Some(1_000_000),
            Some(timing(vec![(0, 100, 1_100), (1, 50, 90)])),
        );
        assert_eq!(
            thought(&rec),
            Some((995_100, 996_100)),
            "回答的字在思考以前"
        );
        assert_eq!(
            thought(&answer(Some(7), None)),
            Some((7, 7)),
            "没记起止的照落盘的那一刻"
        );
        assert_eq!(thought(&answer(None, None)), None, "旧记录没有时刻");
    }

    #[test]
    fn a_finished_step_carries_when_it_ran() {
        let done = ran(chunk("x", "完成✅"), Some(1_000), Some(1_119));
        let lm = &done["_meta"]["litemiyu"];
        assert_eq!(
            (&lm["ranAt"], &lm["ranMs"]),
            (&Value::from(1_000u64), &Value::from(119u64))
        );
        assert_eq!(done["content"]["text"], "完成✅");
        for (from, to) in [(None, Some(5)), (Some(5), None), (Some(9), Some(5))] {
            assert!(
                ran(chunk("x", "y"), from, to)["_meta"].is_null(),
                "{from:?} {to:?}"
            );
        }
    }

    #[test]
    fn stamps_go_under_meta_litemiyu_and_leave_the_rest_alone() {
        let thought = stamped(
            chunk("agent_thought_chunk", "想一想🤔"),
            Some(10),
            Some(250),
        );
        assert_eq!(thought["content"]["text"], "想一想🤔");
        let lm = &thought["_meta"]["litemiyu"];
        assert_eq!(
            (&lm["startedAt"], &lm["endedAt"], &lm["tookMs"]),
            (
                &Value::from(10u64),
                &Value::from(250u64),
                &Value::from(240u64)
            )
        );
        let only_end = stamped(chunk("x", "完成✅"), None, Some(9));
        assert!(
            only_end["_meta"]["litemiyu"]["tookMs"].is_null(),
            "没有开始的不算用时"
        );
        assert_eq!(only_end["_meta"]["litemiyu"]["endedAt"], 9u64);
        let plain = stamped(chunk("x", "旧的"), None, None);
        assert!(plain["_meta"].is_null(), "没有时刻的原样");
    }
}
