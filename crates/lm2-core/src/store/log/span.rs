//! 一段行有多大（PG-1，2026-12-09）：ACP 分段重放照它估一段报文有多大（`lm2` 的 `cli/acp/pages.rs`）。

use super::Log;

impl Log {
    /// 第 `from` 到 `to` 行（半开，越界的截到末尾）里没跳过的几行一共多少字节（不算换行）。只看内存里的索引，不读盘。
    pub fn bytes(&self, from: usize, to: usize) -> u64 {
        let index = self.index();
        let to = to.min(index.lines.len());
        (from.min(to)..to)
            .filter(|&i| !index.skipped(i))
            .map(|i| u64::from(index.line(i).1))
            .sum()
    }
}
