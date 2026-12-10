//! 放掉一段时留下来的（帮手六十五，2026-11-30）：原来一段里只要有一条日志里没有的（界面那一头写的旁白：会话列表、别处来的话、
//! 后台任务和子代理的回报、循环、提问这些），或者人点开、收起过，整段就钉住、永远不放；混合着用三百轮以后常驻的段里九成是
//! 钉住的，大段的粘贴、长回答落在里面就一直留着。现在一段照常放：日志里有的条目放掉，日志里没有的留下来，连同它前面有几条
//! 日志里有的条目；回报夹在一段时间线里的，记下它在第几步前；人点开过的，只记哪几条、哪几步是开着的。读回这一段时照这些
//! 放回原来的位置（`pieces.rs` 的 `restore`），屏幕上和从没放过时一样。

use std::collections::HashMap;

use super::Entry;
use super::steps::{Step, StepKind};

/// 各段放掉时留下来的。
#[derive(Debug, Default)]
pub struct Kept {
    pieces: HashMap<usize, Left>,
}

/// 一段留下来的。位置都是「前面有几条日志里有的条目」「前面有几步日志里有的步骤」：读回来的只有日志里有的那些。
#[derive(Debug, Default)]
struct Left {
    /// 日志里没有的整条。
    asides: Vec<(usize, Entry)>,
    /// 夹在日志里有的那一段时间线里的回报：第几条、它前面有几步。
    reports: Vec<(usize, Vec<(usize, Step)>)>,
    /// 人点开、收起过的这一段：每一条开着的样子。
    opened: Vec<Opened>,
}

/// 一条开着的样子。
#[derive(Debug)]
struct Opened {
    open: bool,
    details: Vec<usize>,
    segment: Option<Option<bool>>,
    steps: Vec<Option<bool>>,
}

/// 是回报那一步（界面写的，日志里没有）。
fn report(step: &Step) -> bool {
    matches!(step.kind, StepKind::Report { .. })
}

impl Kept {
    /// 第 `p` 段放掉了，这是它的条目：日志里没有的留下（交回留下了几条），别的丢掉；`touched` 的另记每一条开着的样子。
    pub fn keep(&mut self, p: usize, entries: Vec<Entry>, touched: bool) {
        let mut left = Left::default();
        let mut logged = 0;
        for mut entry in entries {
            let reports = entry
                .segment
                .as_ref()
                .map_or(0, |s| s.steps.iter().filter(|s| report(s)).count());
            let steps = entry.segment.as_ref().map_or(0, |s| s.steps.len());
            // 只有回报的一段时间线（一轮进行中来的回报开的那一段，后来没有日志里的步骤接进来）：整条日志里没有。
            if entry.aside || (reports > 0 && reports == steps) {
                left.asides.push((logged, entry));
                continue;
            }
            if reports > 0
                && let Some(segment) = entry.segment.as_mut()
            {
                let mut mine = Vec::new();
                let mut before = 0;
                for step in std::mem::take(&mut segment.steps) {
                    if report(&step) {
                        mine.push((before, step));
                    } else {
                        before += 1;
                        segment.steps.push(step);
                    }
                }
                left.reports.push((logged, mine));
            }
            if touched {
                left.opened.push(Opened {
                    open: entry.open,
                    details: std::mem::take(&mut entry.details),
                    segment: entry.segment.as_ref().map(|s| s.open),
                    steps: entry
                        .segment
                        .as_ref()
                        .map(|s| s.steps.iter().map(|s| s.open).collect())
                        .unwrap_or_default(),
                });
            }
            logged += 1;
        }
        if left.asides.is_empty() && left.reports.is_empty() && left.opened.is_empty() {
            self.pieces.remove(&p);
        } else {
            self.pieces.insert(p, left);
        }
    }

    /// 第 `p` 段读回来了，`entries` 是日志里有的那些：留下来的照原来的位置放回去。
    pub fn put_back(&mut self, p: usize, entries: &mut Vec<Entry>) {
        let Some(left) = self.pieces.remove(&p) else {
            return;
        };
        // 开着的样子照日志里有的那些步骤记的：先放开着的样子，再插回报。
        for (entry, opened) in entries.iter_mut().zip(left.opened) {
            entry.open = opened.open;
            entry.details = opened.details;
            if let (Some(segment), Some(open)) = (entry.segment.as_mut(), opened.segment) {
                segment.open = open;
                for (step, open) in segment.steps.iter_mut().zip(opened.steps) {
                    step.open = open;
                }
            }
        }
        for (at, steps) in left.reports {
            let Some(segment) = entries.get_mut(at).and_then(|e| e.segment.as_mut()) else {
                continue;
            };
            for (before, step) in steps {
                // 前面有 `before` 步日志里有的：插在第 `before + 1` 步日志里有的前面（中间插过的回报不算）。
                let mut seen = 0;
                let mut i = 0;
                while i < segment.steps.len() && (seen < before || report(&segment.steps[i])) {
                    if !report(&segment.steps[i]) {
                        seen += 1;
                    }
                    i += 1;
                }
                segment.steps.insert(i, step);
            }
        }
        if left.asides.is_empty() {
            return;
        }
        let mut out = Vec::with_capacity(entries.len() + left.asides.len());
        let mut asides = left.asides.into_iter().peekable();
        for (k, entry) in std::mem::take(entries).into_iter().enumerate() {
            while let Some((_, aside)) = asides.next_if(|(at, _)| *at <= k) {
                out.push(aside);
            }
            out.push(entry);
        }
        out.extend(asides.map(|(_, aside)| aside));
        *entries = out;
    }

    /// 编号是 `id` 的回报留在放掉的段里：补上读回来的全文（同 [`super::Transcript::fill_report`]）。
    pub fn fill(&mut self, id: u64, detail: String) {
        for left in self.pieces.values_mut() {
            let entries = left.asides.iter_mut().map(|(_, e)| e);
            for entry in entries {
                if entry.id == id {
                    entry.detail = detail;
                    return;
                }
                for step in entry.segment.iter_mut().flat_map(|s| s.steps.iter_mut()) {
                    if let StepKind::Report { note, .. } = &mut step.kind
                        && note.id == id
                    {
                        note.detail = detail;
                        return;
                    }
                }
            }
            for step in left
                .reports
                .iter_mut()
                .flat_map(|(_, steps)| steps.iter_mut().map(|(_, s)| s))
            {
                if let StepKind::Report { note, .. } = &mut step.kind
                    && note.id == id
                {
                    note.detail = detail;
                    return;
                }
            }
        }
    }

    /// 留下来的一共占多少字节（量尺看）：条目本身、字、粘贴的原文，不算时间线里各步的内容。
    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.pieces
            .values()
            .flat_map(|l| &l.asides)
            .map(|(_, e)| std::mem::size_of::<Entry>() + e.text.len() + e.detail.len())
            .sum()
    }
}

#[cfg(test)]
impl super::Transcript {
    /// 放掉的段里留下来的旁白一共占多少字节（[`Kept::bytes`]）。
    pub fn kept_bytes(&self) -> usize {
        self.kept.bytes()
    }
}
