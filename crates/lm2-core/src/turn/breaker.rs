//! 自动压缩连着失败就暂停（2026-11-28 帮手九十二，A-2、C-201；照旧程序内核 `kernel/session/breaker.rs` 的「连续失败」那一半）：
//! 到线自动压缩、摘要请求没成的那一轮出错结束（日志里那一轮的 `end` 记 `class` 为 [`CLASS`]）；最近一次压缩（清空）、最近一次
//! 换模型以后这样结束的回合到了 [`PAUSE_AFTER`] 个，就不再自动压缩，照发主请求（窗口真放不下的由供应商报超长，走被动压缩）。
//!
//! 全照日志算、不另记状态（同旧程序）：重开、`ask -c` 接着说都和不重开一样；撤掉了那几轮的，暂停跟着撤掉；手动压缩成了、换了模型
//! 的，以前的失败不再算。被动压缩（供应商报超长）没成的那一轮照旧以 `context_too_long` 结束，不算进连续失败（和旧程序不一样）。
//!
//! 2026-11-30 帮手一百零四补上旧程序的另外两样：
//!
//! - 压完很快又到线（旧程序 `too_large`）：上一次压缩所在的那一轮算第 1 个回合，[`TURNS`] 个回合以内又到线的算「很快」，连着的第几次
//!   照日志里一次次压缩的位置往回数（[`refills`]，旧程序记在压缩那一条的 `refills` 上）；到了 [`REFILLS`] 次的这一次不压，暂停。
//!   暂停记在这一轮结束那一条上（`end` 带 `"paused":"too_large"`，[`PAUSED_TOO_LARGE`]），之后同「连着失败」的暂停一样算。
//! - 暂停着、这一次明知放不下（用量加回答的下限超过窗口，`prepare.rs` 的 `fits`）：不发，这一轮以 `compaction_paused` 出错结束
//!   （[`REFUSED`]，原话同旧程序）。放得下的照发。

use crate::record::read::Record;
use crate::store::Session;

/// 自动压缩没成、这一轮出错结束时 `end` 记的种类（`ask` 照它只说「模型出错」，界面不另写一行出错：压缩失败那一行说过了）。
pub const CLASS: &str = "compaction";

/// 连着几轮自动压缩没成就暂停（同旧程序出厂的 `failures = 3`）。
pub const PAUSE_AFTER: u32 = 3;

/// 暂停着、这一次明知放不下的这一轮出错结束时记的种类（同旧程序 `ErrorClass::CompactionPaused`）。
pub const REFUSED: &str = "compaction_paused";

/// 上一次压缩所在的那一轮算第 1 个回合，几个回合以内又到线算「很快」（同旧程序出厂的 `turns = 3`）。
pub const TURNS: u32 = 3;

/// 连着很快又到线几次就暂停：到了这一次不压（同旧程序出厂的 `refills = 3`）。
pub const REFILLS: u32 = 3;

/// 压完很快又到线、这一轮暂停了自动压缩：这一轮结束那一条带的一格（[`crate::turn::end_record`]）。
pub const PAUSED_TOO_LARGE: &[u8] = br#","paused":"too_large""#;

/// 最近一次压缩（清空）、最近一次换模型以后，自动压缩没成、出错结束的回合有几个；撤掉了的不算。只从那一行往后读。
pub fn failures(s: &Session) -> u32 {
    tally(s).0
}

/// 最近一次压缩（清空）、最近一次换模型以后：自动压缩没成、出错结束的回合有几个，有没有一轮因为压完很快又到线暂停了。
fn tally(s: &Session) -> (u32, bool) {
    let log = s.log();
    let len = s.len();
    let after = [log.checkpoint(len).map(|c| c.line), log.setting("model")]
        .into_iter()
        .flatten()
        .max();
    let mut buf = Vec::new();
    let mut n = 0u32;
    let mut too_large = false;
    for i in after.map_or(0, |line| line + 1)..len {
        if log.skipped(i) || s.read(i, &mut buf).is_err() || !buf.starts_with(br#"{"k":"end""#) {
            continue;
        }
        too_large |= has(&buf, PAUSED_TOO_LARGE);
        if Record::parse(&buf, true).is_ok_and(|r| r.reason == "error" && r.class == CLASS) {
            n = n.saturating_add(1);
        }
    }
    (n, too_large)
}

/// 暂停着：连着失败到了次数，或者有一轮压完很快又到线、暂停了。
pub fn paused(s: &Session) -> bool {
    let (failures, too_large) = tally(s);
    too_large || failures >= PAUSE_AFTER
}

/// 现在到线要压的这一次是连着第几次「压完很快又到线」（旧程序 `breaker.rs` 的 `refills`）：最近一次压缩（不是清空）以后结束的回合
/// 不到 [`TURNS`] 个的，是那一次的加一；不是的、没压过的、最近一次是清空的是 0。数到 [`REFILLS`] 就够了。
pub fn refills(s: &Session) -> u32 {
    let log = s.log();
    let mut at = s.len();
    let mut n = 0u32;
    let mut buf = Vec::new();
    // 从现在往回：每一次压缩离它后面那一次（头一次是现在）不到 TURNS 个回合的接着数，手动压缩、清空的那一次记 0（人要的不数）。
    while n < REFILLS {
        let Some(c) = log.checkpoint(at) else {
            break;
        };
        if c.clear || ends_between(s, c.line, at, &mut buf) >= TURNS {
            break;
        }
        n += 1;
        if s.read(c.line, &mut buf).is_err() || has(&buf, br#""trigger":"manual""#) {
            break;
        }
        at = c.line;
    }
    n
}

/// 一行里有这一截原文（键和值都是写死的，不会出现在转义过的字里）。
fn has(line: &[u8], part: &[u8]) -> bool {
    line.windows(part.len()).any(|w| w == part)
}

/// `(from, to)` 这几行里结束了几个回合（撤掉了的不算），数到 [`TURNS`] 就够了。
fn ends_between(s: &Session, from: usize, to: usize, buf: &mut Vec<u8>) -> u32 {
    let mut n = 0u32;
    for i in from + 1..to {
        if n >= TURNS {
            break;
        }
        if !s.log().skipped(i) && s.read(i, buf).is_ok() && buf.starts_with(br#"{"k":"end""#) {
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/breaker"
        ))
        .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建得了");
        dir
    }

    #[test]
    fn three_failed_turns_pause_and_a_model_change_starts_over() {
        let data = scratch("pause");
        let s =
            crate::store::create(&data, "s1", std::path::Path::new("/w"), "p/m").expect("建得了");
        let failed = record::end("error", Some((CLASS, "")));
        for n in 0..3 {
            assert!(!paused(&s), "第 {n} 次以前");
            s.append(&record::user("长长的一句话：中文和表情 🙂", None))
                .expect("写得进");
            s.append(&failed).expect("写得进");
        }
        assert_eq!(failures(&s), 3);
        assert!(paused(&s), "连着三轮没压成");
        // 别的出错不算。
        s.append(&record::end("error", Some(("retryable", "连不上"))))
            .expect("写得进");
        assert_eq!(failures(&s), 3);
        // 换了模型的从头数（同旧程序施工 8-10）。
        s.append(&record::model("p/other")).expect("写得进");
        assert!(!paused(&s));
        s.append(&failed).expect("写得进");
        assert_eq!(failures(&s), 1);
        let _ = std::fs::remove_dir_all(data);
    }

    /// 一轮：一句话（中文、表情）、可能的一次压缩、结束那一条。
    fn turn(s: &Session, compacted: Option<&str>, end: &[u8]) {
        s.append(&record::user("一句话：中文和表情 🙂", None))
            .expect("写得进");
        if let Some(trigger) = compacted {
            s.append(&record::compact(&record::Compaction {
                upto: s.len(),
                trigger: trigger.into(),
                summary: "摘要：\"trigger\":\"manual\" 这几个字不算 😀".into(),
                ..record::Compaction::default()
            }))
            .expect("写得进");
        }
        s.append(end).expect("写得进");
    }

    /// 压完很快又到线（2026-11-30 帮手一百零四，同旧程序 `refills`）：上一次压缩以后结束的回合不到三个的算「很快」，连着往回数；
    /// 隔得远的、手动的、清空的那一次从头数。
    #[test]
    fn refills_count_compactions_that_came_soon_after_the_one_before() {
        let data = scratch("refills");
        let s =
            crate::store::create(&data, "s1", std::path::Path::new("/w"), "p/m").expect("建得了");
        let done = record::end("completed", None);
        assert_eq!(refills(&s), 0, "没压过");
        turn(&s, None, &done);
        turn(&s, Some("auto"), &done);
        assert_eq!(refills(&s), 1, "上一次压缩以后才结束了一轮");
        turn(&s, Some("auto"), &done);
        assert_eq!(refills(&s), 2);
        turn(&s, Some("overflow"), &done);
        assert_eq!(refills(&s), 3, "供应商报超长的那一次也算");
        // 隔了三轮：不算很快，从头数。
        for _ in 0..3 {
            turn(&s, None, &done);
        }
        assert_eq!(refills(&s), 0);
        turn(&s, Some("auto"), &done);
        turn(&s, Some("auto"), &done);
        assert_eq!(refills(&s), 2, "隔得远的那一次以前的不接着数");
        // 手动的那一次记 0：现在是它的加一。
        turn(&s, Some("manual"), &done);
        assert_eq!(refills(&s), 1);
        let _ = std::fs::remove_dir_all(data);
    }

    /// 压完很快又到线的暂停记在那一轮结束那一条上：之后一直暂停着，手动压缩、换模型以后不算；撤掉那一轮的跟着撤掉。
    #[test]
    fn a_too_large_pause_holds_until_a_compaction_or_a_model_change() {
        let data = scratch("too-large");
        let s =
            crate::store::create(&data, "s1", std::path::Path::new("/w"), "p/m").expect("建得了");
        let done = record::end("completed", None);
        let paused_end = record::end_paused("completed", None, true);
        assert!(
            String::from_utf8_lossy(&paused_end).contains(r#""paused":"too_large""#),
            "{}",
            String::from_utf8_lossy(&paused_end)
        );
        turn(&s, Some("auto"), &done);
        assert!(!paused(&s));
        turn(&s, None, &paused_end);
        assert!(paused(&s), "那一轮暂停了");
        for _ in 0..4 {
            turn(&s, None, &done);
        }
        assert!(paused(&s), "过了几轮照样暂停着");
        assert_eq!(failures(&s), 0, "不算没成");
        s.append(&record::model("p/other")).expect("写得进");
        assert!(!paused(&s), "换了模型的从头来");
        turn(&s, None, &paused_end);
        assert!(paused(&s));
        turn(&s, Some("manual"), &done);
        assert!(!paused(&s), "压过一次的从头来");
        let _ = std::fs::remove_dir_all(data);
    }
}
