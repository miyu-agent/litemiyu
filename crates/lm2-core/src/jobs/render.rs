//! 回报、监视的行拼成交给模型的那一块，和写进日志的那一条（照旧程序 `assemble/jobs.rs`、`kernel/template.rs` 的 `escape`）。
//!
//! 字从 `resources/core/jobs/` 原样取，模板带着末尾的换行（同旧程序：每一句占一行）。标签里的字段照旧程序的规矩转义
//! （[`escape`]）；输出、行原样放，只中和提前写出的本标签收尾（[`crate::bang::defuse`]）。
//!
//! 写进日志的那一条是一句别处来的话（`k` 是 `user`，拼请求照它的 `text`），另记几格给界面重开会话时画：`job`、`report`（结束
//! 的原因，或者 `lines`）、`exit`、`signal`、`ms`、`quiet`（不叫醒她的）、`lines`、`out`（监视的那一批原样）。拼请求不读它们。

use std::cmp::Ordering;

use lm2_json::Writer;

use super::Batch;
use super::run::Ended;

macro_rules! job_text {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/core/jobs/",
            $path
        ))
    };
}

/// 一条后台命令为什么结束。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// 自己退出了。
    Exited,
    /// 被停掉：人停的（`by_model` 假）、她用 `jobs` 停的。
    Stopped { by_model: bool },
    /// 派它的那一轮撤掉了。
    Undone,
    /// 跑过了最长时间。
    TimedOut,
    /// 输出写过了上限。
    TooLarge,
    /// 监视的最近一小时记满了。
    TooChatty,
    /// 会话有计划地停下（关窗口、`/new`、`ask` 收尾）。
    Restarted,
}

impl Why {
    /// 回报里写的原因（同旧程序 `JobReason`）。
    pub fn reason(self) -> &'static str {
        match self {
            Why::Exited => "exited",
            Why::Stopped { .. } => "stopped",
            Why::Undone => "undone",
            Why::TimedOut => "timed_out",
            Why::TooLarge => "too_large",
            Why::TooChatty => "too_chatty",
            Why::Restarted => "restarted",
        }
    }

    /// 叫不叫醒她（同旧程序内核 `jobs.rs` 的 `wakes`）：她自己停的、撤销停的、重启停的只记下。
    pub fn wakes(self) -> bool {
        match self {
            Why::Exited | Why::TimedOut | Why::TooLarge | Why::TooChatty => true,
            Why::Stopped { by_model } => !by_model,
            Why::Undone | Why::Restarted => false,
        }
    }
}

/// 转义一个要换进模板的字段（同旧程序 `template::escape`）：照 JSON 字符串的写法，另把 `"`、`&`、`<`、`>`、行分隔符、段分隔符
/// 也写成 `\u` 的样子。
pub(crate) fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '"' | '&' | '<' | '>' | '\u{2028}' | '\u{2029}' => unicode(&mut out, c),
            c if c.is_control() => unicode(&mut out, c),
            c => out.push(c),
        }
    }
    out
}

fn unicode(out: &mut String, c: char) {
    let code = u32::from(c);
    out.push_str("\\u");
    for shift in [12, 8, 4, 0] {
        out.push(char::from_digit((code >> shift) & 0xf, 16).unwrap_or('0'));
    }
}

/// 照模板填字段：每个字段先转义。
pub(crate) fn fill(template: &str, fields: &[(&str, &str)]) -> String {
    let mut out = template.to_owned();
    for (k, v) in fields {
        out = out.replace(&format!("{{{k}}}"), &escape(v));
    }
    out
}

/// 后台命令结束的那一块（同旧程序 `assemble/jobs.rs` 的 `command`）。
pub(crate) fn command_block(job: &str, title: &str, how: &Ended) -> String {
    let close = job_text!("command-close.txt");
    let reason = how.why.reason();
    let mut block = fill(
        job_text!("command-open.txt"),
        &[("job", job), ("title", title), ("reason", reason)],
    );
    if how.why == (Why::Stopped { by_model: false }) {
        block.push_str(job_text!("stopped-by-user.txt"));
    }
    let tail = how.tail.as_deref().zip(how.chars);
    let ms = how.took.as_millis().to_string();
    let lines = [
        (
            job_text!("command-exit.txt"),
            "code",
            how.exit.map(|n| n.to_string()),
        ),
        (
            job_text!("command-signal.txt"),
            "signal",
            how.signal.map(|n| n.to_string()),
        ),
        (job_text!("command-duration.txt"), "ms", Some(ms)),
        (
            job_text!("command-output.txt"),
            "chars",
            how.chars.filter(|_| tail.is_none()).map(|n| n.to_string()),
        ),
    ];
    for (template, field, value) in lines {
        if let Some(value) = value {
            block.push_str(&fill(template, &[(field, &value)]));
        }
    }
    if let Some((tail, chars)) = tail {
        let shown = how.shown.unwrap_or_else(|| tail.chars().count() as u64);
        if shown == chars {
            block.push_str(job_text!("command-tail.txt"));
        } else {
            block.push_str(&fill(
                job_text!("command-tail-cut.txt"),
                &[("shown", &shown.to_string()), ("chars", &chars.to_string())],
            ));
        }
        block.push_str(&crate::bang::defuse(tail, close));
        if !tail.ends_with('\n') {
            block.push('\n');
        }
    }
    block.push_str(close);
    block
}

/// 监视的命令出的一批行那一块（同旧程序 `assemble/jobs.rs` 的 `lines`）。
pub(crate) fn lines_block(job: &str, title: &str, text: &str) -> String {
    let close = job_text!("lines-close.txt");
    let mut block = fill(
        job_text!("lines-open.txt"),
        &[("job", job), ("title", title)],
    );
    block.push_str(&crate::bang::defuse(text, close));
    if !text.ends_with('\n') {
        block.push('\n');
    }
    block.push_str(close);
    block
}

fn record(build: &mut dyn FnMut(&mut Writer<'_>) -> std::io::Result<()>) -> Vec<u8> {
    let mut out = Vec::new();
    // 写进 Vec 不会出错。
    let _ = build(&mut Writer::new(&mut out));
    out
}

/// 后台命令结束写进日志的那一条。派它的那一轮撤掉了的（`hidden`）记成 `job`：不是一句话，拼请求时不带（同旧程序「派它的那一轮
/// 撤掉了的不渲染」），界面照样画。
/// `wakes` 是这一条叫不叫醒她（[`Why::wakes`]，另有只派了一个子代理的命令不叫醒，CT-9j）：不叫醒的记 `quiet`。
pub(crate) fn report(job: &str, title: &str, how: &Ended, hidden: bool, wakes: bool) -> Vec<u8> {
    let text = command_block(job, title, how);
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string(if hidden { "job" } else { "user" })?;
        w.key("text")?;
        w.string(&text)?;
        w.key("job")?;
        w.string(job)?;
        w.key("report")?;
        w.string(how.why.reason())?;
        for (k, v) in [("exit", how.exit), ("signal", how.signal)] {
            if let Some(v) = v {
                w.key(k)?;
                w.i64(i64::from(v))?;
            }
        }
        w.key("ms")?;
        w.u64(how.took.as_millis() as u64)?;
        if !wakes {
            w.key("quiet")?;
            w.bool(true)?;
        }
        w.key("at")?;
        w.u64(crate::store::now_ms())?;
        w.end_object()
    })
}

/// 上一次运行没跑完就没了的后台命令补的那一条（同旧程序载入时补的 `aborted`）：没有退出码、用时、输出，只有开头和收尾；不叫醒她。
pub(crate) fn aborted(job: &str, title: &str) -> Vec<u8> {
    let mut text = fill(
        job_text!("command-open.txt"),
        &[("job", job), ("title", title), ("reason", "aborted")],
    );
    text.push_str(job_text!("command-close.txt"));
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("user")?;
        w.key("text")?;
        w.string(&text)?;
        w.key("job")?;
        w.string(job)?;
        w.key("report")?;
        w.string("aborted")?;
        w.key("quiet")?;
        w.bool(true)?;
        w.key("at")?;
        w.u64(crate::store::now_ms())?;
        w.end_object()
    })
}

/// 监视的一批行写进日志的那一条。
pub(crate) fn lines(job: &str, title: &str, batch: &Batch) -> Vec<u8> {
    let text = lines_block(job, title, &batch.text);
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("user")?;
        w.key("text")?;
        w.string(&text)?;
        w.key("job")?;
        w.string(job)?;
        w.key("report")?;
        w.string("lines")?;
        w.key("lines")?;
        w.u64(batch.lines)?;
        w.key("out")?;
        w.string(&batch.text)?;
        w.key("at")?;
        w.u64(crate::store::now_ms())?;
        w.end_object()
    })
}

/// 时长的写法（`jobs.max_running`）：数字后面跟 `s`、`m`、`h`、`d`，不写是秒；交回秒数。
pub(crate) fn seconds(text: &str) -> Option<u64> {
    let text = text.trim();
    let (number, scale) = match text.as_bytes().last()? {
        b's' => (&text[..text.len() - 1], 1),
        b'm' => (&text[..text.len() - 1], 60),
        b'h' => (&text[..text.len() - 1], 3600),
        b'd' => (&text[..text.len() - 1], 86400),
        _ => (text, 1),
    };
    number.trim().parse::<u64>().ok()?.checked_mul(scale)
}

/// 一行日志里记着的编号（`"job":"<want><数>"`）的最后一段：`want` 是 `j`，或者子会话的 `j2.`。
pub(crate) fn job_numbers(line: &[u8], want: &str) -> Vec<u64> {
    let needle = format!("\"job\":\"{want}");
    let mut found = Vec::new();
    let text = String::from_utf8_lossy(line);
    let mut from = 0;
    while let Some(at) = text[from..].find(&needle) {
        let start = from + at + needle.len();
        let digits: String = text[start..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        let after = text[start + digits.len()..].chars().next();
        if after == Some('"')
            && let Ok(n) = digits.parse()
        {
            found.push(n);
        }
        from = start;
    }
    found
}

/// 编号的先后：一段段照数比（`j2` 在 `j10` 前面，`j2` 在 `j2.1` 前面）。
pub(crate) fn job_order(a: &str, b: &str) -> Ordering {
    let parts = |s: &str| -> Vec<u64> {
        s.trim_start_matches('j')
            .split('.')
            .map(|p| p.parse().unwrap_or(u64::MAX))
            .collect()
    };
    parts(a).cmp(&parts(b))
}
