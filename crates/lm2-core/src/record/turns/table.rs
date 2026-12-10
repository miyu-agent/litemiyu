//! 每轮起点的小表（PG-1 建在 ACP 那一头，PG-2a 挪到这里，几处共用）：日志里每一轮从第几行开始，一轮 4 字节（3000 轮约 12 kB）。
//! 从头一行行读、照 [`super::Turns`] 认（同撤回认的轮号：开这一轮的那一行的序号），工具的结果那几行不解析
//! （[`Record::skim`]）。日志后来又长了的，要用时接着读（[`Table::catch_up`]）；读到撤回、恢复、退回的（哪几行跳过变了）从头重建。
//!
//! 另记会话的「代」：撤回、恢复、退回排着的话、压缩、清空的记录一共几条。凡是会让「哪一轮从哪一行开始」变的事都会多一条，翻页的
//! 游标照它认失效。

use super::Turns;
use crate::record::read::Kind;
use crate::record::{Record, Usage};
use crate::store::Log;

/// 改了「哪一轮从哪一行开始」的那几种记录的开头（数代用）；最后一种（压缩、清空）不改跳过的几段。
const MARKS: [&[u8]; 4] = [
    br#"{"k":"revert""#,
    br#"{"k":"unrevert""#,
    br#"{"k":"withdraw""#,
    br#"{"k":"compact""#,
];

/// 每轮起点的小表。
#[derive(Debug, Default)]
pub struct Table {
    /// 每一轮开它的那一行（轮号是它加一），照先后。
    starts: Vec<u32>,
    /// 读到了第几行（不含）。
    seen: usize,
    /// 会话的代。
    generation: u64,
    turns: Turns,
}

impl Table {
    /// 照日志 `log` 从头读一遍建好；`used` 有的另把每次回答的用量（没跳过的，同 ACP 整份重放交的）记进去。
    pub fn build(log: &Log, used: Option<&mut Vec<Usage>>) -> Table {
        let mut table = Table::default();
        table.read(log, used);
        table.starts.shrink_to_fit();
        table
    }

    /// 接着读到日志现在的末尾。读到撤回、恢复、退回的从头重建。
    pub fn catch_up(&mut self, log: &Log) {
        if self.seen < log.len() && self.read(log, None) {
            *self = Table::default();
            self.read(log, None);
        }
    }

    /// 每一轮开它的那一行，照先后。
    pub fn starts(&self) -> &[u32] {
        &self.starts
    }

    /// 读到了第几行（不含）。
    pub fn seen(&self) -> usize {
        self.seen
    }

    /// 会话的代。
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// 第 `k` 轮从哪一行到哪一行（半开）：第一轮从第 0 行起（会话开头的那几行归它），最后一轮到读到的末尾。
    pub fn bounds(&self, k: usize) -> (usize, usize) {
        let from = if k == 0 { 0 } else { self.starts[k] as usize };
        let to = self.starts.get(k + 1).map_or(self.seen, |&s| s as usize);
        (from, to)
    }

    /// 轮号是 `turn` 的那一轮是表里第几轮；不在表里的（撤掉了、不是一轮的开头）是 `None`。
    pub fn find(&self, turn: u64) -> Option<usize> {
        let start = u32::try_from(turn.checked_sub(1)?).ok()?;
        self.starts.binary_search(&start).ok()
    }

    /// 从 `seen` 读到末尾；交回读到的新行里有没有改了跳过的几段的记录。
    fn read(&mut self, log: &Log, mut used: Option<&mut Vec<Usage>>) -> bool {
        let mut buf = Vec::new();
        let mut skips = false;
        let end = log.len();
        for i in self.seen..end {
            if log.read(i, &mut buf).is_err() {
                continue;
            }
            if MARKS.iter().any(|m| buf.starts_with(m)) {
                self.generation += 1;
                skips |= !buf.starts_with(MARKS[3]);
            }
            if log.skipped(i) {
                continue;
            }
            let Ok(rec) = Record::skim(&buf) else {
                continue;
            };
            if let (Some(used), Kind::Assistant) = (used.as_deref_mut(), rec.kind) {
                used.push(rec.usage);
            }
            if let Some(at) = self.turns.read(i, &rec) {
                self.starts.push(u32::try_from(at).unwrap_or(u32::MAX));
            }
            if buf.capacity() > 256 * 1024 {
                buf = Vec::new();
            }
        }
        self.seen = end;
        skips
    }
}

#[cfg(test)]
mod tests;
