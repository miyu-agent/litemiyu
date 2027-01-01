//! 用量的明细：一轮的末尾那一行，会话累计的那几段，和它们的数。字都由界面画它们的那几个函数写。属于 head 层。

use super::*;

/// 毫秒写成本机时区的 RFC 3339，到秒为止。
#[lean]
fn local(ms: u64) -> String {
    let (at, mut out) = ((ms / 1000) as i64, String::new());
    let off = fmt::utc_offset(at).unwrap_or(0);
    fmt::minute(at + off, &mut out);
    let mut out = out.replacen(' ', "T", 1);
    let far = off.unsigned_abs();
    for (sep, n) in [(":", ms / 1000 % 60), (if off < 0 { "-" } else { "+" }, far / 3600), (":", far / 60 % 60)] {
        out.push_str(sep);
        fmt::two(n, &mut out);
    }
    out
}

/// 几段字写成一个数组，空的不写。
#[lean]
fn parts(all: &[String], out: &mut Vec<u8>) {
    out.extend_from_slice(b"\"parts\":[");
    for p in all.iter().filter(#[cold] |p| !p.is_empty()) {
        if out.last() != Some(&b'[') {
            out.push(b',');
        }
        crate::base::json::esc(p, out);
    }
    out.push(b']');
}

/// 一轮（日志的第 `from` 行到第 `to` 行，不含）的明细，`turn` 那一格。
#[lean]
pub fn turn(core: &Core, sid: SessionId, (from, to): (usize, usize), out: &mut Vec<u8>) {
    let (t, log) = (words::phone::turn(core, sid, from, to), core.log(sid));
    let wrote: u64 = (from..to).filter(#[cold] |&i| log.entries()[i].kind == log::ASSISTANT).map(#[cold] |i| log.near(i, true).usage().cache_write).sum();
    out.extend_from_slice(apart!("cold", "\"turn\":{").as_bytes());
    parts(&t.parts, out);
    if t.at > 0 {
        kv(out, "startedAt", &local(t.at));
    }
    if !t.model.is_empty() {
        kv(out, "model", &t.model);
    }
    out.extend_from_slice(fmt::fill(",\"seconds\":%%", &[N(t.ms / 1000), S(&fmt::part(t.ms % 1000, 1000))]).as_bytes());
    for (key, n) in [("input", t.input), ("output", t.output), ("cacheRead", t.cache), ("cacheWrite", wrote)] {
        kn(out, key, n);
    }
    if t.rate > 0 {
        kn(out, "tokensPerSecond", t.rate as u64);
    }
    if !t.error.is_empty() {
        out.push(b',');
        out.extend_from_slice(super::fault(&t.error).as_bytes());
    }
    out.push(b'}');
}

/// 上一次请求占了多少上下文，同界面（换了模型的见 [`Core::shown`]）：从后往前找第一条报了用量的回答，或者压缩。
#[lean]
fn context(log: &Log) -> u64 {
    for (i, e) in log.entries().iter().enumerate().rev() {
        let used = match e.kind {
            log::ASSISTANT => log.near(i, true).usage(),
            log::COMPACT => return log.near(i, true).number("\"after\":").unwrap_or(0),
            _ => continue,
        };
        if used.input + used.output > 0 {
            return used.input + used.output;
        }
    }
    0
}

/// 会话的累计，`session` 那一格。
#[lean]
fn session(core: &Core, c: &Chat, out: &mut Vec<u8>) {
    let (log, window, line) = (core.log(c.sid), core.window(c.sid), core.fold_line(c.sid));
    let (mut used, [input, output, read, wrote]) = (context(log), c.more.sum);
    core.shown(c.sid, &mut used);
    out.extend_from_slice(b"\"session\":{");
    parts(&words::phone::total([input, output, read], &c.spent.1), out);
    let state = match core.clogged(c.sid, used, window) {
        _ if core.folding(c.sid) => "\"compacting\"",
        Some(true) => apart!("cold", "\"failed\""),
        Some(false) => "\"over\"",
        None => "null",
    };
    let number = #[cold] |known: bool, n: u64| if known { fmt::fill("%", &[N(n)]) } else { "null".into() };
    let line = number(window > 0 && line < window, fmt::half_even(line.saturating_mul(100), window.max(1)));
    let form = ",\"context\":{\"used\":%,%,\"compactionLine\":%,\"state\":%}";
    out.extend_from_slice(fmt::fill(form, &[N(used), S(&super::session::windows(core, c.sid)), S(&line), S(state)]).as_bytes());
    let folds = log.entries()[log.own()..].iter().filter(#[cold] |e| e.kind == log::COMPACT).count() as u64;
    for (key, n) in [("total", input + output), ("input", input), ("output", output), ("cacheRead", read), ("cacheWrite", wrote), ("compactions", folds), ("cacheBreaks", c.more.breaks)] {
        kn(out, key, n);
    }
    let mut paid = String::new();
    c.spent.1.put("", &mut paid);
    if !paid.is_empty() {
        kv(out, "cost", &paid);
    }
    out.push(b'}');
}

/// 同 [`super::bill`]，带上明细；`at` 是刚结束的那一轮在日志的哪几行。不知道窗口多大的也报，写 0。
#[lean]
pub(in crate::head::acp) fn bill(core: &Core, c: &mut Chat, at: Option<(usize, usize)>, out: &mut Vec<u8>) {
    let (used, size, unit) = core.usage(c.sid);
    let (log, from) = (core.log(c.sid), out.len());
    let new = tool::usage::totals(log, core::mem::replace(&mut c.spent.0, log.len()), &mut c.spent.1).1;
    for (all, n) in c.more.sum.iter_mut().zip([new.input, new.output, new.cache_read, new.cache_write]) {
        *all += n;
    }
    wire::update(&c.id, "usage_update", out);
    kn(out, "used", used);
    kn(out, "size", size);
    if let Some((n, unit)) = c.spent.1.one(unit) {
        out.extend_from_slice(fmt::fill(",\"cost\":{\"amount\":%,\"currency\":\"%\"}", &[S(&n), S(&unit)]).as_bytes());
    }
    out.extend_from_slice(b",\"_meta\":{\"litemiyu\":{");
    session(core, c, out);
    if let Some(at) = at {
        out.push(b',');
        turn(core, c.sid, at, out);
    }
    out.extend_from_slice(b"}}");
    out.extend_from_slice(wire::SHUT.as_bytes());
    // 和上一次一样的不再报；带着一轮的明细的每次都报。
    if at.is_none() && out[from..] == c.told {
        out.truncate(from);
    } else {
        c.told = if at.is_none() { out[from..].into() } else { Vec::new() };
    }
}
