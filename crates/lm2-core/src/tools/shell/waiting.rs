//! （照 litemiyu `02f0b081` 的 `basesystem/shell/waiting.rs` 搬来，`limit` 在 `shell.rs`。）不许前台 `sleep` 干等（项目主人 2026-10-26 定）：后台任务办完会自己回报，她前台 `sleep` 等它只是白白占着这一轮。
//!
//! 照顶层把命令切成几段（`;`、`&&`、`||`、换行、单个 `&`；引号、反斜杠、括号、花括号里的不算），有一段就是前台的
//! `sleep <时长>`，这一段的时长合起来不短于 [`SHORTEST`]，整条不跑（几段各算各的，不加在一起）。管道里的、循环体里的
//! （`do sleep 1; done` 那一段开头是 `do`）、放到后台的（`sleep 5 &`）、写不出时长的照跑；时长写成变量这类看不出多长的当长的。
//!
//! 2026-11-28 帮手六十九（项目主人定 30 秒）：门槛从 2 秒放宽到 [`SHORTEST`]；拒的时候交回是哪一段、合起来多少秒
//! （[`Waited`]），报错里照它说清。跑分里被拒的 21 次，按这一段的时长算：2 秒 8 次、3 秒 7 次、5 秒 3 次、20 秒、45 秒、60 秒各 1 次；30 秒的门槛下只剩 45 秒、60 秒那两次还拒。

use std::time::Duration;

/// 不短于这么久的算干等：起服务以后等几秒再看日志这类短停照跑。
pub(super) const SHORTEST: Duration = Duration::from_secs(30);

/// 被拒的那一段：去掉两头空白的原文、合起来的时长（看不出多长的是 `None`）。
#[derive(Debug, PartialEq)]
pub(super) struct Waited {
    pub segment: String,
    pub length: Option<Duration>,
}

/// 这条命令里头一段前台干等的（没有的是 `None`）。
pub(super) fn waiting(command: &str) -> Option<Waited> {
    segments(command)
        .into_iter()
        .filter(|(_, background)| !background)
        .find_map(|(segment, _)| {
            sleeps_long(&segment).map(|length| Waited {
                segment: segment.trim().to_owned(),
                length,
            })
        })
}

/// 这条命令有没有前台干等的一段。
#[cfg(test)]
pub(super) fn waits(command: &str) -> bool {
    waiting(command).is_some()
}

/// 照顶层切开：每段的字，和它是不是放到了后台（后面跟着单个 `&`）。
fn segments(command: &str) -> Vec<(String, bool)> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let (mut single, mut double, mut escaped, mut depth) = (false, false, false, 0usize);
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        if escaped {
            escaped = false;
            current.push(c);
            continue;
        }
        match c {
            '\\' if !single => escaped = true,
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            '(' | '{' if !single && !double => depth += 1,
            ')' | '}' if !single && !double => depth = depth.saturating_sub(1),
            _ => {}
        }
        let top = !single && !double && depth == 0 && !escaped;
        let split = match c {
            ';' | '\n' if top => Some(false),
            '&' if top && chars.peek() == Some(&'&') => {
                chars.next();
                Some(false)
            }
            '&' if top => Some(true),
            '|' if top && chars.peek() == Some(&'|') => {
                chars.next();
                Some(false)
            }
            _ => None,
        };
        match split {
            Some(background) => segments.push((std::mem::take(&mut current), background)),
            None => current.push(c),
        }
    }
    segments.push((current, false));
    segments
}

/// 这一段就是 `sleep <时长…>`，合起来不短于 [`SHORTEST`]：交回合起来的时长（看不出多长的是里面的 `None`）。不是的、短的是 `None`。
fn sleeps_long(segment: &str) -> Option<Option<Duration>> {
    let mut words = segment.split_whitespace();
    if words.next() != Some("sleep") {
        return None;
    }
    let rest: Vec<&str> = words.collect();
    match total(&rest) {
        Some(total) if total < SHORTEST => None,
        length => Some(length),
    }
}

/// 时长照秒写给模型看：整秒的写整数，别的最多留三位小数（`1.5`、`0.25`）。
pub(super) fn seconds(length: Duration) -> String {
    let text = format!("{:.3}", length.as_secs_f64());
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// `sleep` 的几个时长加起来（GNU 的写法：`5`、`0.5`、`1m`、`2h`、`1d`）；有一个看不出多长的交回 `None`，没写时长的是零。
fn total(args: &[&str]) -> Option<Duration> {
    args.iter().try_fold(Duration::ZERO, |sum, arg| {
        let (number, unit) = match arg.char_indices().last() {
            Some((at, unit)) if unit.is_ascii_alphabetic() => (&arg[..at], unit),
            _ => (*arg, 's'),
        };
        let seconds: f64 = number.parse().ok()?;
        let scale = match unit {
            's' => 1.0,
            'm' => 60.0,
            'h' => 3600.0,
            'd' => 86400.0,
            _ => return None,
        };
        (seconds.is_finite() && seconds >= 0.0).then(|| sum.saturating_add(span(seconds * scale)))
    })
}

/// 几秒合成 `Duration`：放不进的（`1e20` 这类，比 `Duration` 能记的约 1.8e19 秒还长）当最长的（2026-11-28 帮手八十八，
/// LM-38：原来 `Duration::from_secs_f64` 和相加在这里 panic，单进程里就是整个程序结束）。`seconds` 不是负数。
fn span(seconds: f64) -> Duration {
    if seconds == 0.0 {
        return Duration::ZERO;
    }
    Duration::try_from_secs_f64(seconds).unwrap_or(Duration::MAX)
}

/// 开头是 `sleep` 的（照 Claude Code）：到时照旧杀，不挪到后台（施工 7-12）。
pub(super) fn sleeps(command: &str) -> bool {
    command.split_whitespace().next() == Some("sleep")
}

#[cfg(test)]
mod tests;
