//! 发摘要请求、取摘要（从 `compact.rs` 挪出来，那边满了 500 行），连同截短重试（2026-11-27 帮手四十一，照旧程序内核
//! `kernel/session/shorten.rs`、组装 `assemble.rs` 的 `summarize`、`assemble/summary.rs` 的 `mark_truncated`）。
//!
//! 截短重试：摘要请求自己报超长（`context_too_long`）的，从检查点后面最老的几组起截掉再发，最多再试 3 次。一组从一句你说的话
//! 或者一条回答开始，只切在切得开的地方（调用和它的结果不分开）。报了超了多少 token 的，截掉的估算刚好盖过它（盖不过的截到只剩
//! 一组）；没报的截掉剩下的 20%，至少一组；只剩一组的截不动，照失败算。截过的、留下的头一条是回答、前面又没有摘要那一块的，
//! 前面补一句「Earlier messages were cut to fit this request.」（`compaction/truncated.txt`）。取到摘要以后，代码写的几段里多
//! 一句「摘要没看到的那一段」（`compaction/notes-uncovered.txt`，`compact.rs` 的 `write`）；编号照日志的行（同「Entries 1-N」）。

use super::super::body::{Body, fill_lens, literal};
use super::super::estimate::tokens;
use super::super::request::{To, again, send};
use super::super::{Conn, Failure, fail};
use super::texts;
use crate::openai::Piece;
use crate::record::{self, Record, Usage};
use crate::store::Session;
use lm2_net::Cancel;

/// 截着最多再试几次；没报超了多少时截掉剩下的组的百分之几（旧程序 `policy/shorten.rs` 的出厂值）。
const TRIES: u32 = 3;
const PERCENT: usize = 20;

const TRUNCATED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/compaction/truncated.txt"
));
const UNCOVERED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/compaction/notes-uncovered.txt"
));

/// 摘要请求里收到了多少字（发出去时先交一次 0）；回复调了工具、接着改走隔离式。
pub(in crate::turn) enum Progress<'a> {
    Written(u64),
    Isolating(&'a Failure),
}

/// 取到的摘要：字，截短重试过的另有摘要没看到的那一段（日志的第几行到第几行，从 1 数）。
pub(in crate::turn) struct Summary {
    pub text: String,
    pub uncovered: Option<(usize, usize)>,
}

impl Summary {
    /// 「摘要没看到的那一段」那一句；没截过的是空的。
    pub(in crate::turn) fn uncovered(&self) -> String {
        self.uncovered.map_or_else(String::new, |(from, to)| {
            crate::jobs::render::fill(
                UNCOVERED,
                &[("from", &from.to_string()), ("to", &to.to_string())],
            )
        })
    }
}

/// 发摘要请求（fork 式：有效历史到第 `upto` 行原样编、指令接在最后；回复里调了工具的改走隔离式再来一次；报超长的截短再来），
/// 取出摘要：交回摘要和摘要请求的用量。提前在后台压好的那一次（`prepare.rs`）也走这里。
pub(in crate::turn) fn summarize(
    s: &Session,
    conn: &Conn,
    cancel: &Cancel,
    upto: usize,
    asked: Option<&str>,
    progress: &mut dyn FnMut(Progress<'_>),
) -> Result<(Summary, Usage), Failure> {
    let instruction = texts::instruction(asked);
    let mut usage = Usage::default();
    let start = s.log().checkpoint(s.len()).map_or(0, |c| c.upto);
    let (mut cut, mut tries, mut isolated) = (None::<usize>, 0u32, false);
    // 思考块的签名对不上被拒的（Anthropic，CT-7a1）：一个思考块都不带再来一次，只再来一次。
    let mut alone = false;
    loop {
        progress(Progress::Written(0));
        let got = again(cancel, &mut |_, _| {}, &mut || {
            let mut written = 0u64;
            let mut body = Body::summary(conn, s, upto, &instruction, isolated);
            if let Some(cut) = cut {
                body = body.cut_at(
                    cut,
                    first_is_reply(s, cut, upto).then(|| literal(TRUNCATED)),
                );
            }
            if alone {
                body.drop_thinking();
            }
            send(conn, &To::session(s), &mut body, cancel, &mut |piece| {
                if let Piece::Text(t) = piece {
                    written += t.chars().count() as u64;
                    progress(Progress::Written(written));
                }
            })
            .map(|got| got.reply)
            .map_err(|e| *e)
            .map_err(|(f, part)| (f, part.is_some_and(|g| !g.reply.text.is_empty())))
        });
        let reply = match got {
            Ok(reply) => reply,
            Err(f) if f.class == "context_too_long" && tries < TRIES => {
                let excess = crate::drivers::classify::excess_in(&f.detail.to_lowercase());
                match next_cut(conn, s, upto, cut.unwrap_or(start), excess) {
                    Some(next) => {
                        cut = Some(next);
                        tries += 1;
                        continue;
                    }
                    None => return Err(f),
                }
            }
            Err(f)
                if !alone
                    && conn.driver == crate::drivers::Driver::Anthropic
                    && crate::drivers::anthropic::unbound(&f.detail) =>
            {
                alone = true;
                continue;
            }
            Err(f) => return Err(f),
        };
        usage.add(&reply.usage);
        if reply.calls.is_empty() {
            let text = texts::extract(&reply.text)
                .ok_or_else(|| fail("bad_summary", "the summary reply has no summary"))?;
            let uncovered = cut.map(|cut| (start + 1, cut));
            return Ok((Summary { text, uncovered }, usage));
        }
        if isolated {
            return Err(fail("bad_summary", "the summary reply called a tool"));
        }
        let isolating = fail(
            "bad_summary",
            "the summary reply called a tool; trying again without tools",
        );
        progress(Progress::Isolating(&isolating));
        isolated = true;
    }
}

/// 第 `cut` 行起（到 `upto` 为止）头一条进请求的是回答。
fn first_is_reply(s: &Session, cut: usize, upto: usize) -> bool {
    let log = s.log();
    let mut buf = Vec::new();
    for i in cut..upto {
        if log.skipped(i) || s.read(i, &mut buf).is_err() || !record::is_message(&buf) {
            continue;
        }
        return buf.starts_with(br#"{"k":"assistant""#);
    }
    false
}

/// 再截到第几行（照旧程序 `next_cut`）：第 `from` 行到第 `upto` 行以前的组（一组从切得开的一句话或者一条回答开始），从最老的
/// 起去掉，交回留下的头一行。只剩一组的截不动。
fn next_cut(
    conn: &Conn,
    s: &Session,
    upto: usize,
    from: usize,
    excess: Option<u64>,
) -> Option<usize> {
    let mut buf = Vec::new();
    let lens = fill_lens(conn, s, upto, &mut buf).ok()?;
    let words = lens.4.clone();
    drop(lens);
    let log = s.log();
    let mut starts = Vec::new();
    let mut owed = 0usize;
    for i in from..upto {
        if log.skipped(i) || s.read(i, &mut buf).is_err() || !record::is_message(&buf) {
            continue;
        }
        let tool = record::is_tool(&buf);
        if !tool && owed == 0 {
            starts.push(i);
        }
        if tool {
            owed = owed.saturating_sub(1);
        } else if let Ok(rec) = Record::parse(&buf, false) {
            owed = rec.calls.len();
        }
    }
    let groups = starts.len();
    if groups <= 1 {
        return None;
    }
    let dropped_to = |k: usize| -> u64 {
        (from..starts[k])
            .filter(|&i| !log.skipped(i))
            .map(|i| tokens(u64::from(words.get(i).copied().unwrap_or(0))))
            .sum()
    };
    let drop = match excess {
        Some(excess) => (1..groups)
            .find(|&k| dropped_to(k) >= excess)
            .unwrap_or(groups - 1),
        None => (groups * PERCENT).div_ceil(100).clamp(1, groups - 1),
    };
    Some(starts[drop])
}

#[cfg(test)]
mod tests;
