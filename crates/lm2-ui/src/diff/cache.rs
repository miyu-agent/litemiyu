//! 照参数排出来的差异记着（发布前审查 T2-1，2026-10-30）：编辑这一步的标题 `+N -N`、收起那一行的合计、点开的差异都要
//! 同一份，还在进行的那一段每帧重排（`row_cache` 不缓存），原来每帧各比一遍。照参数里那几段字记最近的几份，比过的直接拿。
//!
//! 只要加减几行的（标题、收起那一行的合计）另记一份只有两个数的（[`tally_or`]，2026-11-25）：收着的编辑、写入不再为了
//! 两个数把排好的每一行字都留着（拟真剧本 80 轮量到排好的差异常驻 209 kB，都是收着的步子的标题要的）。点开时才排整份、记进
//! 上面那一份，同时改写这里的两个数，标题和点开的差异照旧是同一份比出来的。

use std::cell::RefCell;
use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use crate::json::Value;

use super::Diff;

/// 记最近几份：一屏上的编辑、写入就这么多。
const KEEP: usize = 32;

/// 只记加减几行的记最近几份：一份只有两个数，多记几份也不占地方，一屏上收着的编辑、写入远没有这么多。
const KEEP_TALLIES: usize = 256;

/// 加了几行、删了几行。
pub(super) type Tally = (usize, usize);

thread_local! {
    /// 参数的指纹和排好的差异（不是编辑、写入的记成 `None`）。
    static SEEN: RefCell<VecDeque<(u64, Option<Rc<Diff>>)>> = const { RefCell::new(VecDeque::new()) };
    /// 参数的指纹和加减几行（不是编辑、写入的记成 `None`）。
    static TALLIES: RefCell<VecDeque<(u64, Option<Tally>)>> = const { RefCell::new(VecDeque::new()) };
}

/// 参数里要比的那几段字（写入的 `content`、编辑每一处的前后）的指纹；不拷字。
#[optimize(size)]
pub(super) fn key(args: &Value) -> u64 {
    let mut h = DefaultHasher::new();
    args["content"].as_str().hash(&mut h);
    // `apply_patch` 拆出来的一个文件（CT-5）：差异照这两格排。
    args[crate::transcript::inner::HUNKS].as_str().hash(&mut h);
    args[crate::transcript::inner::OP].as_str().hash(&mut h);
    args[crate::transcript::inner::GONE].as_u64().hash(&mut h);
    for piece in args["edits"].as_array().into_iter().flatten() {
        piece["old_string"].as_str().hash(&mut h);
        piece["new_string"].as_str().hash(&mut h);
    }
    h.finish()
}

/// 比过的直接拿；没比过的照 `make` 比一遍记下（最近的在前，多了丢最旧的）。
#[optimize(size)]
pub(super) fn get_or(key: u64, make: impl FnOnce() -> Option<Diff>) -> Option<Rc<Diff>> {
    if let Some(hit) =
        SEEN.with_borrow(|seen| seen.iter().find(|(k, _)| *k == key).map(|(_, d)| d.clone()))
    {
        return hit;
    }
    let made = make().map(Rc::new);
    SEEN.with_borrow_mut(|seen| {
        seen.push_front((key, made.clone()));
        seen.truncate(KEEP);
    });
    remember(key, made.as_ref().map(|d| (d.added, d.removed)));
    made
}

/// 只要加减几行：排好的整份记着的照它；只记过两个数的拿两个数；都没有的照 `make` 比一遍，只记两个数，排好的行不留。
#[optimize(size)]
pub(super) fn tally_or(key: u64, make: impl FnOnce() -> Option<Diff>) -> Option<Tally> {
    if let Some(hit) = SEEN.with_borrow(|seen| {
        seen.iter()
            .find(|(k, _)| *k == key)
            .map(|(_, d)| d.as_ref().map(|d| (d.added, d.removed)))
    }) {
        return hit;
    }
    if let Some(hit) =
        TALLIES.with_borrow(|seen| seen.iter().find(|(k, _)| *k == key).map(|(_, t)| *t))
    {
        return hit;
    }
    let made = make().map(|d| (d.added, d.removed));
    remember(key, made);
    made
}

/// 记下（或者改写）这份参数的加减几行：最近的在前，多了丢最旧的。
#[optimize(size)]
fn remember(key: u64, tally: Option<Tally>) {
    TALLIES.with_borrow_mut(|seen| {
        seen.retain(|(k, _)| *k != key);
        seen.push_front((key, tally));
        seen.truncate(KEEP_TALLIES);
    });
}

/// 排好的整份记着几份（测试看收着的步子没有把整份留下）。
#[cfg(test)]
#[optimize(size)]
pub(super) fn diffs_kept() -> usize {
    SEEN.with_borrow(VecDeque::len)
}
