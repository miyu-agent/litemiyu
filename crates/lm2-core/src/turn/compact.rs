//! 压缩（阶段 2 块三，T15；旧程序 `kernel/session/compaction.rs`、`compaction/cut.rs`、`manual.rs`、`kernel/estimate.rs`）：上下文
//! 用到压缩线（[`line`]），发主请求之前先发一次摘要请求，取到摘要记一条 `compact`（[`record::compact`]）：日志照旧只追加，拼请求时
//! 照它从被换掉的那几行后面编起、摘要那一块接在最前面（`body.rs`）。手动压缩（`/compact`）单开一轮只做这个；供应商报上下文太长
//! 的（窗口不知道时只有这一种）压完再来一次。
//!
//! - 用量（[`used`]）= 锚 + 锚以后新增的那几条的估算：锚是最近一次主请求报的真实用量（输入加输出），估算照编成请求的字节数除以 4；
//!   锚之前那一截本地估得比报的还多的取估算（宁多勿少）。没有锚的整份估。
//! - 换掉到哪（[`plan`]）：还没有哪次请求看到过的你说的话不压（最早那一句是边界）；尾巴一组一组地留，加起来不超过预算（压缩线的
//!   四分之一，至多 16000 token）；只在切得开的地方切（一组从你说的话或者一次回答开始，一次调用和它的结果不拆）。前面没有能压的，
//!   不压（`nothing_to_compact`）。
//! - 摘要请求照「有效历史到那一行」原样编、指令接在最后（fork 式：开头、工具和平常一样，前缀能命中缓存）；回复里调了工具的改走
//!   隔离式（system 换成那一句、不带工具）再来一次。
//!
//! 边读边算：只记每一组从第几行起、前面一共多少字节，和压掉的那一截读过、改过哪些文件；不把整段历史读进内存（第四节第 3 条）。
//! 提前在后台压好一份（`compaction.prepare`）在 `prepare.rs`；连着失败暂停自动压缩、摘要请求超长时截短再来这两样没有搬；压完重读文件在 `compact/reread.rs`。

mod reread;
mod summary;
pub(super) mod texts;

pub(super) use summary::{Progress, Summary, summarize};

use std::io;
use std::path::Path;

use lm2_net::Cancel;

use super::body::{Body, fill_lens};
use super::{Conn, Event, Failure, fail};
use crate::record::{self, Record, Usage};
use crate::store::Session;

/// 压缩线的几个数（旧程序 `policy/shipped.rs` 的出厂值）：输出预留的上限、余量、余量至多窗口的百分之几、尾巴的预算上限。
const RESERVE_CAP: u64 = 20_000;
const MARGIN: u64 = 13_000;
const MARGIN_PERCENT: u64 = 5;
const TAIL: u64 = 16_000;
use super::estimate::{self, tokens};
/// 进度的 `expected` 夹在这两头之间。
const EXPECTED: (u64, u64) = (20_000, 80_000);

/// 为什么压。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// `/compact`。
    Manual,
    /// 用量过了压缩线。
    Auto,
    /// 供应商报上下文太长：最后一组比预算大也留。
    Overflow,
}

impl Trigger {
    fn name(self) -> &'static str {
        match self {
            Trigger::Manual => "manual",
            Trigger::Auto => "auto",
            Trigger::Overflow => "overflow",
        }
    }
}

/// 压完了：压之前、压完估的用量。
#[derive(Clone, Copy, Debug)]
pub struct Compacted {
    pub before: u64,
    pub after: u64,
}

/// 压缩线（旧程序 `Compaction::line`）：min(窗口的 `compaction.line`%, 窗口 − 输出预留 − 余量)。不知道窗口的、算出来不是正数的
/// 没有线：不主动压，只在供应商报上下文太长时压。
pub fn line(conn: &Conn) -> Option<u64> {
    let window = conn.window_now()?;
    let margin = MARGIN.min(window * MARGIN_PERCENT / 100);
    let reserve = conn.max_output.map_or(RESERVE_CAP, |m| m.min(RESERVE_CAP));
    window
        .checked_sub(reserve)?
        .checked_sub(margin)
        .map(|l| l.min(window * conn.line_percent / 100))
        .filter(|&l| l > 0)
}

/// 尾巴的预算（token）：至多 [`TAIL`]，有压缩线的不超过它的四分之一，没有线、知道窗口的不超过窗口的四分之一。
fn tail_budget(conn: &Conn) -> u64 {
    line(conn)
        .or(conn.window_now())
        .map_or(TAIL, |b| TAIL.min(b / 4))
}

/// 现在发请求的话上下文用了多少（估，token；同旧程序内核 `estimate::usage`）：锚加上锚以后那几条的估算。锚是最近一次说完、报了
/// 用量的回答（压缩以后的），它的请求盖住工具面、系统提示和它以前的消息（连它自己）：照供应商报的和本地估的取大的。没有锚、
/// 锚换过模型的整份估。估算照 `estimate.rs` 的数法（字，不是编好的请求体）。
///
/// # Errors
///
/// 日志读不了。
pub fn used(s: &Session, conn: &Conn) -> io::Result<u64> {
    let seen = s.len();
    let words = Body::new(conn, s, seen).words()?;
    Ok(estimated(s, conn, Some(seen), &words))
}

/// 照排好的每一条消息的字（`Body::words`）算用量（[`used`]）：`anchored` 是照前几行找锚（压完估的那一份没有锚，同旧程序照压完的
/// 有效历史找：锚都在新的压缩前面）。
fn estimated(
    s: &Session,
    conn: &Conn,
    anchored: Option<usize>,
    words: &[(Option<usize>, u64)],
) -> u64 {
    let head = conn.ends().fixed;
    let per: Vec<u64> = words.iter().map(|&(_, w)| tokens(w)).collect();
    let all: u64 = per.iter().sum();
    let covered = anchored
        .and_then(|seen| anchor(s, conn, seen))
        .and_then(|(at, reported)| {
            let p = words.iter().position(|&(line, _)| line == Some(at))?;
            Some((p, reported))
        });
    match covered {
        None => head + all,
        Some((p, reported)) => {
            let before: u64 = per[..=p].iter().sum();
            reported.max(head + before) + (all - before)
        }
    }
}

/// 锚（同旧程序 `estimate::anchor`）：最近一次压缩以后、最近一条报了用量的回答在第几行、报的用量（输入加输出）；它换过模型的没有。
fn anchor(s: &Session, conn: &Conn, seen: usize) -> Option<(usize, u64)> {
    let log = s.log();
    let low = log.checkpoint(seen).map_or(0, |c| c.line + 1);
    let mut buf = Vec::new();
    let mut anchor = None;
    for i in (low..seen).rev() {
        if log.skipped(i) {
            continue;
        }
        s.read(i, &mut buf).ok()?;
        if !buf.starts_with(br#"{"k":"assistant""#) {
            continue;
        }
        let Ok(rec) = Record::parse(&buf, true) else {
            continue;
        };
        if rec.usage == Usage::default() {
            continue;
        }
        // 最近一次报了用量的换过模型：盖不住，整份估。
        if rec.model == conn.label {
            anchor = Some((i, rec.usage.input + rec.usage.output));
        }
        break;
    }
    anchor
}

/// 要不要先压（自动压缩）：有压缩线、用量过了线的交回用量。
pub fn due(s: &Session, conn: &Conn) -> Option<u64> {
    let line = line(conn)?;
    used(s, conn).ok().filter(|&used| used > line)
}

/// 上下文本来就是空的（旧程序 `clear.rs` 的 `context_is_empty`）：没有压缩、或者最近一次是清空，而且它后面一条消息都没有。
pub fn context_empty(s: &Session) -> bool {
    let log = s.log();
    let seen = s.len();
    let checkpoint = log.checkpoint(seen);
    if checkpoint.is_some_and(|c| !c.clear) {
        return false;
    }
    let from = checkpoint.map_or(0, |c| c.line + 1);
    let mut buf = Vec::new();
    !(from..seen)
        .any(|i| !log.skipped(i) && s.read(i, &mut buf).is_ok() && record::is_message(&buf))
}

/// 现在有没有能压的（手动压缩先看它：没有的当场说 `nothing_to_compact`，不开一轮）。
pub fn compactable(s: &Session, conn: &Conn) -> bool {
    plan(s, conn, false).ok().flatten().is_some()
}

/// 换掉到哪：日志的前 `upto` 行，和压掉的那一截读过、改过的文件（最近的在前、去重）。
struct Plan {
    upto: usize,
    paths: Vec<String>,
}

/// 碰文件的原生工具和参数里写文件的那一格（压掉的那一截里它们碰过的文件写进清单）：`view`（CT-2）；`read`、`write`、`edit`
/// 是 CT-3b 删掉的，旧会话的日志里照旧认（CT-6）。
const FILE_TOOLS: [(&str, &str); 4] = [
    ("view", "path"),
    ("read", "file_path"),
    ("write", "file_path"),
    ("edit", "file_path"),
];

/// 经通道改文件的那件命令（CT-2）：内层调用的结果里记着改到的文件（`files`，真实的位置），照它认。
const PATCH: &str = "apply_patch";

/// 换掉到哪（模块文档）。`keep_last`（供应商报太长）：最新的一组比预算大也留。前面没有能压的是 `None`。
fn plan(s: &Session, conn: &Conn, keep_last: bool) -> io::Result<Option<Plan>> {
    let log = s.log();
    let seen = s.len();
    let from = log.checkpoint(seen).map_or(0, |c| c.upto);
    let mut buf = Vec::new();
    // 最近一次请求带上了前几行：那以后的你说的话哪次请求都没看到过。
    let mut heard = 0usize;
    for i in (0..seen).rev() {
        if log.skipped(i) {
            continue;
        }
        s.read(i, &mut buf)?;
        if buf.starts_with(br#"{"k":"assistant""#) {
            heard = Record::parse(&buf, true)
                .ok()
                .and_then(|r| r.timing)
                .map_or(i, |t| t.seen as usize);
            break;
        }
    }
    let skips = log.skips();
    let lens = fill_lens(conn, s, seen, &mut buf)?;
    let (mut owed, mut later) = (0usize, 0usize);
    let mut bytes = 0u64;
    // 切得开的地方：第几行、前面（从 `from` 起）一共多少字节。
    let mut cuts: Vec<(usize, u64)> = Vec::new();
    let mut boundary = seen;
    let mut pending: Vec<(String, String)> = Vec::new();
    let mut touched: Vec<(usize, String)> = Vec::new();
    // `fill_lens` 交回的至少有 `seen` 条。
    // 一条一条照旧程序 `estimate::event` 估（token，每条取一次整）。
    for (i, &len) in lens.4.iter().enumerate().take(seen).skip(from) {
        if skips.iter().any(|&(f, t)| (f..t).contains(&i)) {
            continue;
        }
        s.read(i, &mut buf)?;
        if record::is_inner(&buf) {
            patched(&buf, &s.meta.cwd, &mut |path| touched.push((i, path)));
            continue;
        }
        if !record::is_message(&buf) {
            continue;
        }
        let user = record::is_user(&buf);
        if user && i >= heard {
            boundary = i;
            break;
        }
        let size = tokens(u64::from(len));
        if owed > 0 && user {
            later += 1;
            bytes += size;
            continue;
        }
        if !record::is_tool(&buf) && owed == 0 && later == 0 {
            cuts.push((i, bytes));
        }
        let rec = Record::parse(&buf, false).ok();
        if let Some(rec) = &rec {
            if !rec.calls.is_empty() {
                owed = rec.calls.len();
                for call in &rec.calls {
                    let Some(&(_, key)) = FILE_TOOLS.iter().find(|(name, _)| *name == call.name)
                    else {
                        continue;
                    };
                    if let Some(path) = file_path(&call.args, key) {
                        // 模型常写绝对位置（`view`、旧会话里的 `read`、`edit` 都有）：在工作目录下面的写成相对的，同一个文件
                        // 在清单里只出现一次（`apply_patch` 记的真实位置同样这样写）。
                        pending.push((call.id.clone(), relative(Path::new(&path), &s.meta.cwd)));
                    }
                }
            } else if record::is_tool(&buf) {
                owed = owed.saturating_sub(1);
                if let Some(at) = pending.iter().position(|(id, _)| *id == rec.id) {
                    let (_, path) = pending.swap_remove(at);
                    if rec.ok {
                        touched.push((i, path));
                    }
                }
            }
        }
        if owed == 0 {
            later = 0;
        }
        bytes += size;
    }
    // 尾巴照到最后算（同旧程序 `cut.rs` 的 `tail_upto` 从最新的一组往回加）：边界以后还没被听到的那几句也在尾巴里，它们本身就超了
    // 预算的，不留尾巴，压到边界为止。
    let rest: u64 = (boundary..seen)
        .filter(|&i| !skips.iter().any(|&(f, t)| (f..t).contains(&i)))
        .map(|i| tokens(u64::from(lens.4[i])))
        .sum();
    drop(lens);
    if owed == 0 && later == 0 {
        cuts.push((boundary, bytes));
    }
    let budget = tail_budget(conn);
    let Some(mut upto) = cuts
        .iter()
        .find(|&&(_, before)| bytes + rest - before <= budget)
        .or(cuts.last())
        .map(|&(line, _)| line)
    else {
        return Ok(None);
    };
    if keep_last && cuts.len() >= 2 && cuts.last().is_some_and(|&(l, _)| l == upto) {
        upto = cuts[cuts.len() - 2].0;
    }
    // 前面一条能压的消息都没有。
    if cuts.first().is_none_or(|&(first, _)| upto <= first) {
        return Ok(None);
    }
    let mut paths: Vec<String> = Vec::new();
    for (_, path) in touched.into_iter().rev().filter(|(line, _)| *line < upto) {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    Ok(Some(Plan { upto, paths }))
}

/// 参数里写文件的那一格（`key`）。
fn file_path(args: &str, key: &str) -> Option<String> {
    let mut found = None;
    let mut src = args.as_bytes();
    let mut r = lm2_json::Reader::new(&mut src);
    r.object(&mut |k, r| match k == key {
        true => r.string().map(|p| found = Some(p)),
        false => r.skip(),
    })
    .ok()?;
    found
}

/// 一条内层调用的结果是做成了的 `apply_patch` 的，把它改到的文件交给 `found`：照记下的真实位置，在会话的工作目录下面的写成
/// 相对的（[`relative`]）。
fn patched(line: &[u8], cwd: &str, found: &mut dyn FnMut(String)) {
    let Ok(rec) = Record::parse(line, false) else {
        return;
    };
    if !rec.ok || rec.name != PATCH {
        return;
    }
    for (path, _) in record::tool_files(line) {
        found(relative(&path, cwd));
    }
}

/// 在会话的工作目录下面的写成相对的，别的照原样。
fn relative(path: &Path, cwd: &str) -> String {
    match path.strip_prefix(cwd) {
        Ok(rest) if !rest.as_os_str().is_empty() => rest.to_string_lossy().into_owned(),
        _ => path.to_string_lossy().into_owned(),
    }
}

/// 现在就压（`/compact`，人附了要求的带上）。没有能压的交回 `nothing_to_compact` 那一类的错。
pub fn compact_now(
    s: &mut Session,
    conn: &Conn,
    cancel: &Cancel,
    asked: Option<&str>,
    on: &mut dyn FnMut(Event<'_>),
) -> Result<Compacted, Failure> {
    compact(s, conn, cancel, Trigger::Manual, asked, on)
}

/// 压一次（模块文档）：取到了摘要记一条 `compact`，交回压之前、压完估的用量。
pub(super) fn compact(
    s: &mut Session,
    conn: &Conn,
    cancel: &Cancel,
    trigger: Trigger,
    asked: Option<&str>,
    on: &mut dyn FnMut(Event<'_>),
) -> Result<Compacted, Failure> {
    let io = |e: io::Error| fail("other", format!("写不进会话日志：{e}"));
    let plan = plan(s, conn, trigger == Trigger::Overflow)
        .map_err(io)?
        .ok_or_else(|| fail("nothing_to_compact", "nothing to compact"))?;
    let before = used(s, conn).unwrap_or(0);
    let expected = before.clamp(EXPECTED.0, EXPECTED.1);
    let manual = trigger == Trigger::Manual;
    let asked = asked.filter(|a| !a.trim().is_empty());
    let (summary, usage) = summarize(s, conn, cancel, plan.upto, asked, &mut |p| match p {
        Progress::Written(written) => on(Event::Compacting {
            written,
            expected,
            manual,
        }),
        Progress::Isolating(failure) => on(Event::CompactFailed { failure, manual }),
    })?;
    let done = Done {
        upto: plan.upto,
        paths: plan.paths,
        trigger,
        asked,
        before,
        prepared: false,
    };
    write(s, conn, done, summary, &usage, on)
}

/// 压到哪、压掉的那一截碰过哪些文件、为什么压、人附的要求、压之前的用量（[`write`] 记一条要的）。
pub(super) struct Done<'a> {
    pub(super) upto: usize,
    pub(super) paths: Vec<String>,
    pub(super) trigger: Trigger,
    pub(super) asked: Option<&'a str>,
    pub(super) before: u64,
    /// 换上的是提前在后台压好的那一份（`prepare.rs`）。
    pub(super) prepared: bool,
}

/// 取到了摘要：记一条 `compact`，交「压完了」和压之前、压完估的用量。
#[optimize(size)]
pub(super) fn write(
    s: &mut Session,
    conn: &Conn,
    done: Done<'_>,
    summary: Summary,
    usage: &Usage,
    on: &mut dyn FnMut(Event<'_>),
) -> Result<Compacted, Failure> {
    let io = |e: io::Error| fail("other", format!("写不进会话日志：{e}"));
    let mut notes = texts::notes(&done.paths, done.upto);
    let seen = s.len();
    // 压完估的用量（同旧程序照压完的有效历史组装一次算）：回合里压的（自动）压完要补环境、会话编号、模型那几行
    // （`refresh.rs`，旧程序先补再算），这里先照压完的样子算出来一起数。
    let refresh = (done.trigger == Trigger::Auto)
        .then(|| super::refresh::pending(s, conn, done.upto))
        .flatten();
    let estimate_with = |notes: &str| {
        let block = texts::checkpoint(&summary.text, notes);
        let mut body = Body::compacted(conn, s, seen, done.upto, block);
        if let Some((text, before)) = &refresh {
            body = body.with_facts(text, *before);
        }
        body.words().map_or(0, |mut words| {
            // 这一轮回答过了的，补的那几行排在最后（同 `body/plan.rs` 照它记下的位置排）。
            if let Some((text, None)) = &refresh {
                words.push((None, estimate::literal(&super::body::literal(text))));
            }
            estimated(s, conn, None, &words)
        })
    };
    // 代码写的几段照旧程序的先后：清单和取回指路、太大没重读的、摘要没看到的那一段（截短重试过的，`compact/summary.rs`），
    // 接着是重读的原文（`compact/reread.rs`）。
    let uncovered = summary.uncovered();
    let mut after = estimate_with(&format!("{notes}{uncovered}"));
    let room = line(conn).map(|l| (l / 2).saturating_sub(after));
    let (too_large, blocks) = reread::restored(conn, s, &done.paths, done.upto, room);
    let changed = !too_large.is_empty() || !blocks.is_empty();
    notes.push_str(&too_large);
    notes.push_str(&uncovered);
    notes.push_str(&blocks);
    if changed {
        after = estimate_with(&notes);
    }
    let mark = record::compact(&record::Compaction {
        upto: done.upto,
        trigger: done.trigger.name().to_owned(),
        summary: summary.text,
        instructions: done.asked.map(str::to_owned),
        notes,
        before: done.before,
        after,
    });
    // 摘要请求花掉的记在压缩那一条前面：补回合开始那几块的 `facts` 要紧跟着压缩（`refresh.rs`）。
    crate::price::bill::note(s, usage, &conn.label);
    s.append(&mark).map_err(io)?;
    on(Event::Compacted {
        before: done.before,
        after,
        usage,
        prepared: done.prepared,
    });
    Ok(Compacted {
        before: done.before,
        after,
    })
}

/// 换掉到哪、压掉的那一截碰过哪些文件（[`plan`]，提前压好的那一次照它起压，`prepare.rs`）。
pub(super) fn plan_of(s: &Session, conn: &Conn) -> Option<(usize, Vec<String>)> {
    plan(s, conn, false)
        .ok()
        .flatten()
        .map(|p| (p.upto, p.paths))
}

#[cfg(test)]
mod tests;
