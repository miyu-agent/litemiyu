//! `session_usage`：这个会话用了多少 token、花了多少、上下文还剩多少，说给模型看，字照旧版。属于 head 层。
//!
//! 累计从日志里加，算哪几笔和界面的一样（撤掉的、写摘要的、没有写成回答的、子代理报上来的都算），金额也由界面用的 [`Spent`] 写，所以两边是同一个数。
//! 上下文的几个数由会话答，它自己决定什么时候压缩时用的也是它们。

use crate::base::split::lean;
use super::super::cost::Spent;
use crate::base::fmt::{self, Arg::{N, S}, fill};
use crate::core::log;
use crate::core::peers::Me;

/// 日志从第 `from` 行起的每一笔加起来：请求几次，用掉多少 token，花了多少（接着加在 `cost` 上），有没有不知道花了多少的。
#[lean]
pub fn totals(log: &log::Log, from: usize, cost: &mut Spent) -> (u64, log::Usage, bool) {
    let (mut n, mut all, mut unpriced) = (0, log::Usage::default(), false);
    log.bills(from, &mut [0; 4096], &mut #[cold] |e, row, own| {
        let u = row.usage();
        let told = u.input + u.output > 0;
        n += (own && (told || e.kind == log::ASSISTANT)) as u64;
        (all.input, all.output, all.cache_read) = (all.input + u.input, all.output + u.output, all.cache_read + u.cache_read);
        {
            all.cache_write += u.cache_write;
        }
        cost.add(&u.cost);
        unpriced |= told && u.cost.n == 0;
    });
    (n, all, unpriced)
}

/// 一句一行；会话已经没有了、日志读不了的是 `None`。
#[lean]
pub fn usage(me: &Me) -> Option<String> {
    let ([used, window, line, from], log) = me.context()?;
    let mut cost = Spent::default();
    let (n, all, unpriced) = totals(&log, from as usize, &mut cost);
    let mut out = fill("Usage so far: % requests, % input tokens (% from cache), % output tokens.\n", &[N(n), N(all.input), N(all.cache_read), N(all.output)]);
    if let Some(part) = (all.cache_read * 100).checked_div(all.input) {
        out += &fill("Cache hit rate: %%.\n", &[N(part), S("%")]);
    }
    let mut paid = String::new();
    cost.put("", &mut paid);
    if !paid.is_empty() {
        out += &fill("Cost so far: %%.\n", &[S(&paid), S(if unpriced { " for the requests with a known price" } else { "" })]);
    }
    out += &fill(if window > 0 { "Context: % of % tokens.\n" } else { "Context: about % tokens. This model reports no window.\n" }, &[N(used), N(window)]);
    if line > 0 {
        out += &fill("Compaction starts at %.\n", &[N(line)]);
    }
    let mut time = String::new();
    clock(worked(&log, &mut [0; 4096]) / 1000, &mut time);
    Some(out + &fill("Working time so far: %, excluding waits for the user.\n", &[S(&time)]))
}

/// 每一轮从开头到结束加起来多少毫秒；还没有结束的算到现在。退出以后接着做的，从接着做的那一刻起另算：程序没有开着的时候不算。
#[lean]
fn worked(log: &log::Log, io: &mut [u8]) -> u64 {
    let (mut ms, mut from) = (0, None);
    for (i, e) in log.entries().iter().enumerate() {
        let at = #[cold] || log.near(i, true).number("\"at\":");
        match (e.kind, e.n) {
            // 旧版记在一轮外面的回报不开一轮。
            (log::USER, _) if from.is_none() && !log.aside(i, io) => from = at(),
            (log::OTHER, log::RESUME) => from = at(),
            (log::END, _) => ms += at().zip(from.take()).map_or(0, #[cold] |(to, from)| to.saturating_sub(from)),
            _ => {}
        }
    }
    ms + from.map_or(0, #[cold] |from| fmt::now_ms().saturating_sub(from))
}

/// `45s`、`2m 3s`、`1h 0m 5s`：前面是零的不写。
#[lean]
fn clock(secs: u64, out: &mut String) {
    for (n, unit, last) in [(secs / 3600, "h ", false), (secs / 60 % 60, "m ", false), (secs % 60, "s", true)] {
        if last || n > 0 || !out.is_empty() {
            fmt::num(n, out);
            out.push_str(unit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_is_written_without_leading_zeros() {
        for (secs, want) in [(0, "0s"), (45, "45s"), (123, "2m 3s"), (3605, "1h 0m 5s"), (360_000, "100h 0m 0s")] {
            let mut out = String::new();
            clock(secs, &mut out);
            assert_eq!(out, want);
        }
    }

    /// 程序没有开着的时候、旧版记在一轮外面的回报都不算；人自己运行的命令从写下的时候算起；最后一轮没有结束的算到现在。
    #[test]
    fn only_the_time_a_turn_was_going_counts() {
        let lines = [
            r#"{"k":"user","text":"问一句😀","at":10000}"#,
            r#"{"k":"assistant","text":"\"at\":7","at":12000}"#,
            r#"{"k":"user","text":"插一句","at":13000}"#,
            r#"{"k":"end","reason":"restarted","at":15000}"#,
            // 退出了一整天。
            r#"{"k":"resume","at":86415000}"#,
            r#"{"k":"assistant","text":"接着做完，结尾是中文","at":86417000}"#,
            r#"{"k":"end","reason":"completed","at":86418000}"#,
            r#"{"k":"user","text":"没有用的回报","job":"j1","report":"done","quiet":true,"at":86500000}"#,
            r#"{"k":"user","text":"x","shell":"make","ms":50000,"at":99000000}"#,
            r#"{"k":"end","reason":"completed","at":99000400}"#,
        ];
        let path = crate::base::fsx::test_dir("worked").join("log.jsonl");
        let read = |lines: &[&str]| {
            std::fs::write(&path, lines.concat().replace("}{", "}\n{") + "\n").unwrap();
            worked(&log::Log::open(&path, &mut crate::testkit::Enc::meter(false)).unwrap(), &mut [0; 4096])
        };
        assert_eq!(read(&lines), 5000 + 3000 + 400);
        let open = format!(r#"{{"k":"user","text":"还在做😀","at":{}}}"#, fmt::now_ms() - 60_000);
        let ms = read(&[&lines[..], &[&open]].concat());
        assert!((68_400..90_000).contains(&ms), "{ms}");
    }
}
