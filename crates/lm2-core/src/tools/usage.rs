//! `session_usage`（阶段 2 块四，T29；旧程序 `lm-engine/src/basesystem/session_usage.rs`、`session/usage.rs`）：模型自己查这个
//! 会话用了多少 token、上下文还剩多少。零参数，写了什么都不报错。
//!
//! 输出一句一行（字照 `resources/software/basesystem/session_usage/`）：用量总有，后面接缓存命中了几成（有输入才写）、花了多少
//! （SU-1：和底栏同一个数，照 [`crate::price::bill::tree`] 算、照底栏的写法写；一部分请求没有价格的另一句写明；没有数的不写）；算得出上下文
//! 的写上下文，有窗口的写窗口、有压缩线的另写一句，没窗口的写大约多少；最后写干活用了多久（时分秒）。
//!
//! 用量照日志里每一次回答记的累计（从头一行行读，读完就放）；上下文照压缩线同一个算法估（[`crate::turn::compact::used`]）；
//! 干活的时间是每一轮从开它的那句话到收尾那一条的时刻加起来，刨掉这一轮里等人的几段：问了（`ask`）到答了（`answer`；等的时候被打断、
//! 没记 `answer` 的到这一轮收尾）。同旧程序内核 `waits.rs` 的 `Busy`（2026-11-28 帮手九十二补，C-9：原来等人的时间也算了进去）。

use super::{Done, ok, said};
use crate::record::read::{Kind, Record};
use crate::store::Session;

macro_rules! text {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/software/basesystem/session_usage/",
            $name
        ))
        .trim_end_matches('\n')
    };
}

/// 这件工具的名字。
pub const NAME: &str = "session_usage";

/// 这一刻的上下文：估的用量、窗口、压缩线。
pub struct Context {
    pub used: u64,
    pub window: Option<u64>,
    pub line: Option<u64>,
}

/// 金额那一句：照 `bill` 写（没有数的没有）；一部分请求没有价格的换一句，写明只算了有价格的（底栏照旧只写数）。
pub fn cost(bill: &crate::price::bill::Bill) -> Option<String> {
    let text = match bill.unpriced {
        0 => text!("cost.txt"),
        _ => text!("cost-partial.txt"),
    };
    bill.written().map(|amount| text.replace("{cost}", &amount))
}

/// 跑一次：照会话 `s` 的日志算累计，`context` 是这一刻估的上下文（算不出的没有），`cost` 是金额那一句（[`cost`]，没有的没有）。
pub fn run(s: &Session, context: Option<Context>, cost: Option<String>) -> Done {
    let (mut requests, mut input, mut cached, mut output) = (0u64, 0u64, 0u64, 0u64);
    let mut busy = 0u64;
    let mut started: Option<u64> = None;
    // 这一轮里在等人：从哪一刻起；这一轮里等人一共等了多久。
    let mut asked: Option<u64> = None;
    let mut waited = 0u64;
    let mut buf = Vec::new();
    for i in 0..s.len() {
        if s.read(i, &mut buf).is_err() {
            continue;
        }
        let Ok(rec) = Record::parse(&buf, true) else {
            continue;
        };
        match rec.kind {
            Kind::Assistant => {
                requests += 1;
                input += rec.usage.input;
                cached += rec.usage.cache_read;
                output += rec.usage.output;
            }
            Kind::User => {
                if started.is_none() {
                    started = rec.at;
                }
            }
            Kind::Ask if started.is_some() => asked = asked.or(rec.at),
            Kind::Answer => {
                if let (Some(from), Some(to)) = (asked.take(), rec.at) {
                    waited += to.saturating_sub(from);
                }
            }
            Kind::End => {
                if let (Some(from), Some(to)) = (asked.take(), rec.at) {
                    waited += to.saturating_sub(from);
                }
                if let (Some(from), Some(to)) = (started.take(), rec.at) {
                    busy += to
                        .saturating_sub(from)
                        .saturating_sub(std::mem::take(&mut waited));
                }
                waited = 0;
            }
            _ => {}
        }
        if buf.capacity() > 256 * 1024 {
            buf = Vec::new();
        }
    }
    // 这一轮还没收尾：算到现在（正在等人的那一段不算）。
    if let Some(from) = started {
        let now = crate::store::now_ms();
        if let Some(asking) = asked {
            waited += now.saturating_sub(asking);
        }
        busy += now.saturating_sub(from).saturating_sub(waited);
    }
    let fill = |t: &str, fields: &[(&str, u64)]| {
        let mut out = t.to_owned();
        for (k, v) in fields {
            out = out.replace(&format!("{{{k}}}"), &v.to_string());
        }
        out
    };
    let mut lines = vec![fill(
        text!("usage.txt"),
        &[
            ("requests", requests),
            ("input", input),
            ("cached", cached),
            ("output", output),
        ],
    )];
    if let Some(percent) = cached.saturating_mul(100).checked_div(input) {
        lines.push(fill(text!("cache.txt"), &[("percent", percent)]));
    }
    if let Some(cost) = cost {
        lines.push(cost);
    }
    if let Some(c) = context {
        match c.window {
            Some(window) => {
                lines.push(fill(
                    text!("context.txt"),
                    &[("used", c.used), ("window", window)],
                ));
                if let Some(line) = c.line {
                    lines.push(fill(text!("compaction.txt"), &[("line", line)]));
                }
            }
            None => lines.push(fill(text!("context-no-window.txt"), &[("used", c.used)])),
        }
    }
    lines.push(text!("time.txt").replace("{time}", &hms(busy)));
    ok(lines.join("\n"), said("session_usage/shown", &[]))
}

/// 毫秒写成时分秒，零的那一截不写：`45s`、`2m 3s`、`1h 0m 5s`（同旧程序）。
fn hms(ms: u64) -> String {
    let seconds = ms / 1000;
    let (h, m, s) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    match (h, m) {
        (0, 0) => format!("{s}s"),
        (0, _) => format!("{m}m {s}s"),
        _ => format!("{h}h {m}m {s}s"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openai::Reply;
    use crate::record;

    /// 全部算得出的照原句；一部分没有价格的另一句写明只算了有价格的；全部没有价格、全是 0 的不写。
    #[test]
    fn a_partly_priced_session_says_the_cost_covers_the_priced_requests() {
        use crate::price::bill::Bill;
        let mut bill = Bill::default();
        bill.amounts.insert("USD".to_owned(), 0.0028);
        assert_eq!(cost(&bill).as_deref(), Some("Cost so far: $0.0028."));
        bill.unpriced = 1;
        assert_eq!(
            cost(&bill).as_deref(),
            Some("Cost so far: $0.0028 for the requests with a known price.")
        );
        bill.amounts.insert("USD".to_owned(), 0.0);
        assert_eq!(cost(&bill), None, "全是 0 的不写");
        assert_eq!(
            cost(&Bill {
                unpriced: 2,
                ..Bill::default()
            }),
            None,
            "全部没有价格的不写"
        );
    }

    #[test]
    fn hours_minutes_and_seconds() {
        for (ms, written) in [
            (0, "0s"),
            (45_000, "45s"),
            (123_000, "2m 3s"),
            (3_605_000, "1h 0m 5s"),
        ] {
            assert_eq!(hms(ms), written, "{ms}");
        }
    }

    #[test]
    fn waiting_for_the_user_is_not_working_time() {
        let root = std::env::temp_dir().join(format!("lm2-usage-wait-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let s =
            crate::store::create(&root, "s1", std::path::Path::new("/w"), "p/m").expect("建得了");
        // 第一轮 10 秒，里面等人答题 6 秒；第二轮 3 秒，等确认 2 秒时被打断（没记 `answer`，到收尾算等人）。
        for line in [
            r#"{"k":"user","text":"问我一个问题 🙂","at":1000}"#,
            r#"{"k":"assistant","text":"好","at":2000}"#,
            r#"{"k":"ask","id":"c1","at":2000}"#,
            r#"{"k":"answer","id":"c1","decision":"answered","at":8000}"#,
            r#"{"k":"end","reason":"completed","at":11000}"#,
            r#"{"k":"user","text":"推上去","at":20000}"#,
            r#"{"k":"ask","id":"c2","hazard":"agent","at":21000}"#,
            r#"{"k":"end","reason":"interrupted","at":23000}"#,
        ] {
            s.append(line.as_bytes()).expect("写得进");
        }
        let done = run(&s, None, None);
        let last = done.output.lines().last().unwrap_or_default().to_owned();
        assert_eq!(
            last, "Working time so far: 5s, excluding waits for the user.",
            "{}",
            done.output
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn usage_adds_up_the_answers_and_writes_the_context() {
        let root = std::env::temp_dir().join(format!("lm2-usage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let s =
            crate::store::create(&root, "s1", std::path::Path::new("/w"), "p/m").expect("建得了");
        s.append(&record::user("一", None)).expect("写得进");
        let reply = Reply {
            usage: record::Usage {
                input: 200,
                output: 12,
                cache_read: 50,
                cache_write: 0,
            },
            ..Reply::default()
        };
        s.append(&record::assistant(&reply, "p/m")).expect("写得进");
        s.append(&record::assistant(&reply, "p/m")).expect("写得进");
        let done = run(
            &s,
            Some(Context {
                used: 1000,
                window: Some(128_000),
                line: Some(100_000),
            }),
            None,
        );
        assert!(done.ok);
        let lines: Vec<&str> = done.output.lines().collect();
        assert_eq!(
            lines[..4],
            [
                "Usage so far: 2 requests, 400 input tokens (100 from cache), 24 output tokens.",
                "Cache hit rate: 25%.",
                "Context: 1000 of 128000 tokens.",
                "Compaction starts at 100000.",
            ]
        );
        assert!(
            lines[4].starts_with("Working time so far: "),
            "{}",
            lines[4]
        );
        assert_eq!(lines.len(), 5, "没有金额的不多一行：{}", done.output);
        // SU-1：有金额的紧跟在缓存命中那一句后面，别的几句不变。
        let priced = run(&s, None, Some("Cost so far: $0.42 + 1.30 HKD.".to_owned()));
        let lines: Vec<&str> = priced.output.lines().collect();
        assert_eq!(
            lines[..3],
            [
                "Usage so far: 2 requests, 400 input tokens (100 from cache), 24 output tokens.",
                "Cache hit rate: 25%.",
                "Cost so far: $0.42 + 1.30 HKD.",
            ]
        );
        assert!(
            lines[3].starts_with("Working time so far: "),
            "{}",
            lines[3]
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
