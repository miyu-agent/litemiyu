//! 她的回答排好的正文的行（蓝图 `tui.md`「正文」第 8 条）：同一篇因为悬停之类重排时不用再解析一遍。只留最近用过的
//! 几篇（`layout.json` 的 `markdown_cache`）：按条记着的行已经兜住了没变的那些，这里全留着就是重复的一份
//! （2026-10-01 性能体检：150 轮的会话光这份就 9.9 MB）。
//!
//! 记的是做好了的正文的行，和按条记着的行（`row_cache`）共用同一份（帮手五十八，2026-11-27）：原来这里记一份排好的
//! Markdown 行，命中时整份拷一份再做成正文的行，同一篇在内存里有两份。悬停在这一篇的 `<details>` 上变亮的那几行照
//! 记着的拷一份再改样子（`rows.rs` 的 `reply_parts`），别的直接用记着的。

use std::collections::HashMap;
use std::rc::Rc;

use super::rows::Laid;

/// 原文超过这么多字节的回答不记（miyu-tui 压测报告 O17，施工 YC-11）：排好的行已经是一份，再记一份就是两份；真模型
/// 一条最多 1～1.5 MB，照记。代价是这么大的一篇悬停这类重排时整篇重新解析（4 MB 约零点几秒）。
pub const KEEP_UP_TO: usize = 4 * 1024 * 1024;

/// 最近用过的几篇回答排好的行。
#[derive(Debug)]
pub struct MdCache {
    /// 最多留几篇。
    keep: usize,
    /// 用一次加一，记着的每篇写上最后一次用的时候。
    clock: u64,
    /// 第几条回答 → 排好的样子。
    kept: HashMap<usize, Kept>,
    /// 还在流的回答（条目的编号）→ 记着的前一截（`live_rows.rs`）。流完了、不在了就放掉。
    live: HashMap<u64, super::live_rows::Live>,
}

/// 一篇排好的样子：照什么字（哈希）、多宽排的，最后一次用是什么时候。
#[derive(Debug)]
struct Kept {
    hash: u64,
    width: u16,
    rows: Vec<Rc<Laid>>,
    used: u64,
}

impl MdCache {
    /// 最多留 `keep` 篇（至少一篇：正在收的那一篇每帧都要用）。
    pub fn new(keep: usize) -> Self {
        Self {
            keep: keep.max(1),
            clock: 0,
            kept: HashMap::new(),
            live: HashMap::new(),
        }
    }

    /// 第 `index` 条回答照 `hash`、`width` 排好的行（一块或几块）：记着的字、宽度对得上就用记着的（交的是同一份），不然用 `render`
    /// 现排，记下来；超过篇数的丢掉最久没用的那篇。原文（`bytes`）超过 [`KEEP_UP_TO`] 的现排、不记，记过的丢掉。
    pub fn rows(
        &mut self,
        index: usize,
        (hash, bytes): (u64, usize),
        width: u16,
        render: impl FnOnce() -> Vec<Rc<Laid>>,
    ) -> Vec<Rc<Laid>> {
        if bytes > KEEP_UP_TO {
            self.kept.remove(&index);
            return render();
        }
        self.clock += 1;
        let used = self.clock;
        if let Some(kept) = self
            .kept
            .get_mut(&index)
            .filter(|k| k.hash == hash && k.width == width)
        {
            kept.used = used;
            return kept.rows.clone();
        }
        // 先放掉这一条记着的旧样子，再排新的：两份不同时在。
        self.kept.remove(&index);
        let rows = render();
        self.kept.insert(
            index,
            Kept {
                hash,
                width,
                rows: rows.clone(),
                used,
            },
        );
        while self.kept.len() > self.keep {
            let oldest = self
                .kept
                .iter()
                .min_by_key(|(_, k)| k.used)
                .map(|(i, _)| *i);
            match oldest {
                Some(i) => self.kept.remove(&i),
                None => break,
            };
        }
        rows
    }

    /// 全部放掉（换了一份会话，`app/session.rs` 的 `reset_talk`）。
    pub fn clear(&mut self) {
        self.kept.clear();
        self.live.clear();
    }

    /// 只留 `keep` 认的那几条回答（第几条）排好的行：不在正文里了的放掉。
    pub fn retain(&mut self, keep: impl Fn(usize) -> bool) {
        self.kept.retain(|index, _| keep(*index));
    }

    /// 拿走编号 `id` 那条还在流的回答记着的前一截。
    pub fn take_live(&mut self, id: u64) -> Option<super::live_rows::Live> {
        self.live.remove(&id)
    }

    /// 记下编号 `id` 那条还在流的回答的前一截。
    pub fn keep_live(&mut self, id: u64, live: super::live_rows::Live) {
        self.live.insert(id, live);
    }

    /// 编号 `id` 那条流完了：记着的前一截放掉。
    pub fn forget_live(&mut self, id: u64) {
        if !self.live.is_empty() {
            self.live.remove(&id);
        }
    }

    /// 只留 `keep` 认的那几条记着的前一截（不在正文里了的放掉）。
    pub fn retain_live(&mut self, keep: impl Fn(u64) -> bool) {
        self.live.retain(|id, _| keep(*id));
    }

    /// 记着几条还在流的回答的前一截。
    #[cfg(test)]
    pub fn live_len(&self) -> usize {
        self.live.len()
    }

    /// 编号 `id` 那条还在流的回答记着的前一截有多少字节。
    #[cfg(test)]
    pub fn live_settled(&self, id: u64) -> Option<usize> {
        self.live.get(&id).map(super::live_rows::Live::settled)
    }

    /// 记着几篇。
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.kept.len()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::MdCache;

    #[test]
    fn only_the_most_recently_used_replies_are_kept() {
        let renders = Cell::new(0);
        let render = || {
            renders.set(renders.get() + 1);
            vec![Rc::new(super::super::rows::Laid::default())]
        };
        let mut cache = MdCache::new(2);
        cache.rows(0, (1, 10), 80, render);
        cache.rows(1, (1, 10), 80, render);
        cache.rows(0, (1, 10), 80, render);
        assert_eq!(renders.get(), 2, "第 0 篇用记着的");
        cache.rows(2, (1, 10), 80, render);
        assert_eq!(cache.len(), 2, "只留两篇");
        cache.rows(0, (1, 10), 80, render);
        assert_eq!(renders.get(), 3, "第 0 篇最近用过，留着");
        cache.rows(1, (1, 10), 80, render);
        assert_eq!(renders.get(), 4, "第 1 篇最久没用，丢了，重排");
        cache.rows(1, (2, 10), 80, render);
        cache.rows(1, (2, 10), 60, render);
        assert_eq!(renders.get(), 6, "字、宽度变了都重排");
        cache.retain(|index| index != 1);
        assert_eq!(cache.len(), 1, "不在正文里了的放掉");
        cache.rows(0, (1, 10), 80, render);
        assert_eq!(renders.get(), 6, "留下的照旧用记着的");
    }

    /// 几 MB 以上的一篇不记：每次现排，原来记着的（流式时还小）丢掉。
    #[test]
    fn a_huge_reply_is_not_kept() {
        let renders = Cell::new(0);
        let render = || {
            renders.set(renders.get() + 1);
            vec![Rc::new(super::super::rows::Laid::default())]
        };
        let mut cache = MdCache::new(4);
        cache.rows(0, (1, 10), 80, render);
        assert_eq!(cache.len(), 1);
        let huge = super::KEEP_UP_TO + 1;
        cache.rows(0, (2, huge), 80, render);
        cache.rows(0, (2, huge), 80, render);
        assert_eq!(renders.get(), 3, "每次现排");
        assert_eq!(cache.len(), 0, "记着的那份丢了");
    }
}
