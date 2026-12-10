//! 侧边栏「跳转消息」的小账：侧边栏列最近 `sidebar_jumps` 句你说的话、
//! 当前这一句写箭头，原来靠最近这几句所在的段整段常驻（`app/window.rs` 的 `tail_from`，80 轮以后约 900 kB）。现在放掉一段时
//! 把那一段里你说的话（序号、在第几段、哪一轮、原文）记进这里，常驻的段照正文、放掉的照这里拼起来列，段就只留视口要的那几屏。
//! 打开旧会话时补发一路放下来、说话以后那一段被放掉时，都是这一处记的。
//!
//! 只记够用的：从最新往前，记到看得见的（没撤掉的）够 `sidebar_jumps` 句为止，再往前的整段整段地丢，记着从第几段起放掉的段都
//! 记了（`from`）。撤掉几轮以后不够了、再往前的段放掉了又没记，侧边栏照那一段向引擎要读回（`app/window.rs`），读回来、再放掉时
//! 接着记上。

use std::borrow::Cow;

use super::{Entry, Kind, Transcript};

/// 小账里你说的一句。
#[derive(Debug, Clone)]
pub struct Noted {
    /// 落盘的序号：点了照它读回、跳过去（同 `/jump`）。
    pub seq: u64,
    /// 在第几段。
    piece: u32,
    /// 开了哪一轮：撤掉、恢复照它藏、露（`undo.rs` 的 `hide`）。
    turn: Option<u64>,
    /// 原文（[`Entry::text`]）：侧边栏写第一行；撤掉它那一轮时写进撤销说明（那一段放掉了的时候）。
    pub text: Box<str>,
    /// 是 `!` 跑的命令：列的时候前面写 `! `（[`Entry::listed`]）。
    shell: bool,
    /// 别处来的话：撤销不带走它（`undo.rs` 的 `hide`）。
    from: bool,
    /// 撤掉了。
    hidden: bool,
    /// 说的那一刻（[`Entry::at`]）：`/jump` 读不了日志、照正文和小账开列表时右边写它。
    at: Option<crate::time::Timestamp>,
}

/// 侧边栏「跳转消息」的小账。
#[derive(Debug, Default)]
pub(super) struct Jumps {
    /// 照先后（序号从小到大）。
    said: Vec<Noted>,
    /// 第几段起放掉的段里你说的话都记着；更早放掉的没记。
    from: usize,
    /// 记到看得见的够几句（`sidebar_jumps`）：0 的什么都不留（读回、列你说的话用的草稿）。
    keep: usize,
}

/// 侧边栏列的一句你说的话：常驻的条目，或者放掉的段里记在小账上的一句。
#[derive(Debug, Clone, Copy)]
pub enum Spoken<'a> {
    /// 常驻的条目。
    Entry(&'a Entry),
    /// 放掉的段里的一句。
    Noted(&'a Noted),
}

impl Spoken<'_> {
    /// 列的样子（[`Entry::listed`]）。
    pub fn listed(&self) -> Cow<'_, str> {
        match self {
            Spoken::Entry(e) => Cow::Owned(e.listed()),
            Spoken::Noted(n) if n.shell => Cow::Owned(format!("! {}", n.text)),
            Spoken::Noted(n) => Cow::Borrowed(&n.text),
        }
    }

    /// 还排着（没开轮）。放掉的段里的都开过轮了。
    pub fn queued(&self) -> bool {
        matches!(self, Spoken::Entry(e) if e.queued)
    }
}

impl Jumps {
    /// 第 `p` 段里记着的几句在 `said` 里从第几句到第几句（不含）。
    fn span(&self, p: usize) -> std::ops::Range<usize> {
        let start = self.said.partition_point(|n| (n.piece as usize) < p);
        let end = start + self.said[start..].partition_point(|n| n.piece as usize == p);
        start..end
    }

    /// 看得见的有几句。
    fn shown(&self) -> usize {
        self.said.iter().filter(|n| !n.hidden).count()
    }

    /// 最前面一段丢了以后看得见的还够 `keep` 句的，整段丢掉（`keep` 是 0 的全丢）。
    fn trim(&mut self) {
        while let Some(first) = self.said.first().map(|n| n.piece as usize) {
            let span = self.span(first);
            let gone = self.said[span.clone()].iter().filter(|n| !n.hidden).count();
            if self.keep > 0 && self.shown() - gone < self.keep {
                break;
            }
            self.said.drain(span);
            self.from = self.from.max(first + 1);
        }
    }
}

impl Transcript {
    /// 小账记到看得见的够几句（`sidebar_jumps`，`app/window.rs` 每次放段以前照设置交进来）。
    pub fn keep_jumps(&mut self, keep: usize) {
        self.jumps.keep = keep;
    }

    /// 第 `p` 段要放掉了（`pieces.rs` 的 `shed`）：它里面你说的话记进小账。比记着的那一截还早、中间隔着没记的放掉的段的
    /// 不记（那一截里你说过什么不知道，接不上）。
    pub(super) fn note_said(&mut self, p: usize) {
        let jumps = &self.jumps;
        if jumps.keep == 0 {
            // 不记：这一段以后放掉的也不算记着（设置改成要列的时候照读回补）。
            self.jumps.from = self.jumps.from.max(p + 1);
            return;
        }
        let joined = p >= jumps.from || (p + 1..jumps.from).all(|q| self.pieces.resident(q));
        if !joined {
            return;
        }
        let piece = u32::try_from(p).unwrap_or(u32::MAX);
        let said: Vec<Noted> = self.entries[self.span(p)]
            .iter()
            .filter(|e| e.kind == Kind::User)
            .filter_map(|e| {
                Some(Noted {
                    seq: e.seq?,
                    piece,
                    turn: e.turn,
                    text: e.text.as_str().into(),
                    shell: e.shell.is_some(),
                    from: e.from.is_some(),
                    hidden: e.hidden,
                    at: e.at,
                })
            })
            .collect();
        let jumps = &mut self.jumps;
        // 读回来又放掉的段照旧记过：换成这一份（序号一样）。段里的条目照日志的先后，小账照段排着，插在该在的地方就还是照先后。
        let span = jumps.span(p);
        jumps.said.splice(span, said);
        jumps.from = jumps.from.min(p);
        jumps.trim();
    }

    /// 撤掉、恢复了这几轮（`undo.rs` 的 `hide`）：小账里的跟着藏、露。
    pub(super) fn hide_noted(&mut self, turns: &[u64], hidden: bool) {
        for noted in self.jumps.said.iter_mut().filter(|n| !n.from) {
            if noted.turn.is_some_and(|t| turns.contains(&t)) {
                noted.hidden = hidden;
            }
        }
        self.jumps.trim();
    }

    /// 小账里开了这几轮里头一轮的那句话（撤销说明那一行要写它，`undo.rs` 的 `reverted`）；撤的是一轮中途的话的（UN-1），是那一句。
    pub(super) fn noted_of(&self, turns: &[u64]) -> Option<&Noted> {
        let said = || self.jumps.said.iter();
        said()
            .find(|n| n.turn.is_some_and(|t| turns.contains(&t)))
            .or_else(|| said().find(|n| n.turn.is_some() && turns.contains(&n.seq)))
    }

    /// 小账里有这一轮说的话（`undo.rs` 认撤的是一轮还是一轮中途的那一句）。
    pub(super) fn noted_turn(&self, turn: u64) -> bool {
        self.jumps.said.iter().any(|n| n.turn == Some(turn))
    }

    /// 撤掉、恢复了一轮中途的那一句（序号 `point`，UN-1）：小账里它和这一轮在它后面说的跟着藏、露（那一轮整轮撤着的不露）。交回
    /// 它是哪一轮的；小账里没记它的是 `None`。
    pub(super) fn noted_point(&mut self, point: u64, hidden: bool) -> Option<u64> {
        let turn = (self.jumps.said.iter())
            .find(|n| n.seq == point)
            .and_then(|n| n.turn)?;
        if hidden || !self.undone(turn) {
            for noted in self.jumps.said.iter_mut().filter(|n| !n.from) {
                if noted.turn == Some(turn) && noted.seq >= point {
                    noted.hidden = hidden;
                }
            }
            self.jumps.trim();
        }
        Some(turn)
    }

    /// 小账里你说的话（撤掉的不算），照先后：`/jump` 读不了日志里你说的话时，放掉的段里照它列（`app/jump.rs`）。
    pub fn noted_said(&self) -> Vec<super::Said> {
        let jumps = self.jumps.said.iter().filter(|n| !n.hidden);
        jumps
            .map(|n| super::Said {
                seq: n.seq,
                text: Spoken::Noted(n).listed().into_owned(),
                at: n.at,
            })
            .collect()
    }

    /// 从最后一条往前走你说的话（撤掉的不算），见 [`Transcript::said_back`]。
    pub fn said_back_from_end<'a>(&'a self, each: impl FnMut(Spoken<'a>) -> bool) -> Option<usize> {
        let last = self.pieces.len().checked_sub(1)?;
        self.said_back((last, None), each)
    }

    /// 从第 `piece` 段往前走你说的话（撤掉的不算，排着的算），新的先交给 `each`，它交回假就停：常驻的段照正文，放掉的照小账。
    /// `upto` 是那一段常驻的条目只走到 `entries` 里第几条为止（含它），`None` 是整段。走到放掉了、小账里又没记的段停下，交回
    /// 那一段（要读回它才知道里面说过什么）；走完了、`each` 叫停了的是 `None`。
    pub fn said_back<'a>(
        &'a self,
        (piece, upto): (usize, Option<usize>),
        mut each: impl FnMut(Spoken<'a>) -> bool,
    ) -> Option<usize> {
        let said = |e: &&Entry| e.kind == Kind::User && !e.hidden;
        for p in (0..=piece).rev() {
            if self.pieces.resident(p) {
                let mut span = self.span(p);
                if let Some(i) = upto.filter(|_| p == piece) {
                    span.end = span.end.min(i + 1);
                }
                for entry in self.entries[span].iter().rev().filter(said) {
                    if !each(Spoken::Entry(entry)) {
                        return None;
                    }
                }
            } else if p >= self.jumps.from {
                let span = self.jumps.span(p);
                for noted in self.jumps.said[span].iter().rev().filter(|n| !n.hidden) {
                    if !each(Spoken::Noted(noted)) {
                        return None;
                    }
                }
            } else {
                return Some(p);
            }
        }
        None
    }
}
