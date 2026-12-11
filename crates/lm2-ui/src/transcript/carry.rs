//! 随请求发出的排着的话（QV-1，2026-12-11 项目主人：「排队的消息已经发出去了，那么就不应该还是排队的样子了」）：核心下一次请求
//! 带上它的那一刻（`model.called` 的 `seen` 够着它的序号，`queue.rs` 的 `took`）它就进正文：前面那段时间线收起，它接在后面，
//! 接着的步另起一段。输入框上方的排队区只剩还没随哪一次请求发出的话。
//!
//! 进了正文、模型还没回字的那一阵它还退得回（WD-1：`Ctrl+C`、`/undo`）：一句一条记着原样（几句拼成了一段的也拆得开），退回时
//! 从拼成的那一段里拿掉；这一次请求回了头一段（`heard`）以后退不回了，照原来的样子交给 `opened_by`。

use super::{Entry, Returned, Transcript};

/// 随请求发出、还退得回的一句：原样，拼进了正文的哪一条（编号）。
#[derive(Debug, Clone)]
pub(super) struct Carried {
    into: u64,
    piece: Entry,
}

/// 挪进正文的几句（照先后）拼成你说的话：挨着的几句拼成一段，一条一行；跑命令的各自一条（结果照序号挂回去，「人自己跑命令
/// `!`」第 4 条）。`keep` 为真时每一条另交回拼进它的那几句的原样（退回时拆）。
pub(super) fn join(moved: Vec<Entry>, turn: Option<u64>, keep: bool) -> Vec<(Entry, Vec<Entry>)> {
    let mut out: Vec<(Entry, Vec<Entry>)> = Vec::new();
    let mut joined: Option<(Entry, Vec<Entry>)> = None;
    for mut next in moved {
        next.turn = turn;
        next.queued = false;
        let part = |e: &Entry| if keep { vec![e.clone()] } else { Vec::new() };
        if next.shell.is_some() {
            out.extend(joined.take());
            let parts = part(&next);
            out.push((next, parts));
            continue;
        }
        match &mut joined {
            Some((first, parts)) => {
                first.text.push('\n');
                first.text.push_str(&next.text);
                if keep {
                    first.pasted.extend(next.pasted.iter().cloned());
                    parts.push(next);
                } else {
                    first.pasted.extend(next.pasted);
                }
            }
            None => {
                let parts = part(&next);
                joined = Some((next, parts));
            }
        }
    }
    out.extend(joined);
    out
}

impl Transcript {
    /// 这一次请求带上了第 `seen` 条为止：排着的话序号不超过它的挪进正文（还退得回，记进 `carrying`）。撤掉重发又带上了一句、
    /// 上一次带上的那一段还在正文末尾的，拼进那一段（同一起听到的拼成一段，重放时也是这样）。
    pub(super) fn carry(&mut self, seen: u64) {
        let Some(turn) = self.turn.filter(|_| self.running.is_some()) else {
            return;
        };
        let picked = self.picked(seen);
        if picked.is_empty() {
            return;
        }
        let last = (self.carrying.last())
            .filter(|c| c.piece.shell.is_none())
            .map(|c| c.into);
        let tail = self.tail().map(|t| self.entries[t].id);
        let merge = last.filter(|&id| tail == Some(id));
        if merge.is_none() {
            // 前面那段时间线收起，这几句接在后面，接着的步另起一段。
            self.close_open_blocks();
            self.finish_segment();
        }
        let mut moved = self.lift(&picked, turn);
        let mut at = None;
        if let Some(id) = merge {
            let earlier: Vec<Entry> = self.take_carried(id);
            moved.splice(0..0, earlier);
            at = self.entries.iter().position(|e| e.id == id);
        }
        for (entry, parts) in join(moved, Some(turn), true) {
            let into = match at.take() {
                Some(j) => {
                    let old = &self.entries[j];
                    let (id, piece, rewrites) = (old.id, old.piece, old.rewrites + 1);
                    self.entries[j] = Entry {
                        id,
                        piece,
                        rewrites,
                        ..entry
                    };
                    id
                }
                None => {
                    let id = entry.id;
                    self.entries.push(entry);
                    id
                }
            };
            self.carrying
                .extend(parts.into_iter().map(|piece| Carried { into, piece }));
        }
    }

    /// 这一次请求回了头一段：带上的那几句退不回了。照原来「听到了」时的样子记成开这一段的那几句（`takeback`）。
    pub(super) fn answered_now(&mut self) {
        self.answered = true;
        if !self.carrying.is_empty() {
            self.opened_by = std::mem::take(&mut self.carrying)
                .iter()
                .map(|c| c.piece.returned())
                .collect();
        }
    }

    /// 拿出拼进第 `id` 条的那几句的原样（照先后）。
    fn take_carried(&mut self, id: u64) -> Vec<Entry> {
        let (mine, rest): (Vec<Carried>, Vec<Carried>) = std::mem::take(&mut self.carrying)
            .into_iter()
            .partition(|c| c.into == id);
        self.carrying = rest;
        mine.into_iter().map(|c| c.piece).collect()
    }

    /// 第 `j` 条是随请求发出、拼成的一段：拿掉序号在 `seqs` 里的那几句，交回它们（字和粘贴块）；剩下的照先后重新拼，一句不剩的
    /// 这一条拿出正文。不是的交回 `None`。
    pub(super) fn unjoin(&mut self, j: usize, seqs: &[u64]) -> Option<Vec<Returned>> {
        let id = self.entries[j].id;
        if !self.carrying.iter().any(|c| c.into == id) {
            return None;
        }
        let back = |e: &Entry| e.seq.is_some_and(|s| seqs.contains(&s));
        // 一句都不退的不动它（跑命令的那一条照序号挂着结果，不拿原样重拼）。
        if !self.carrying.iter().any(|c| c.into == id && back(&c.piece)) {
            return Some(Vec::new());
        }
        let pieces = self.take_carried(id);
        let (gone, kept): (Vec<Entry>, Vec<Entry>) = pieces.into_iter().partition(back);
        let returned: Vec<Returned> = gone.iter().map(Entry::returned).collect();
        if kept.is_empty() {
            self.entries.remove(j);
            self.removed(j);
            return Some(returned);
        }
        let (turn, piece, rewrites) = {
            let old = &self.entries[j];
            (old.turn, old.piece, old.rewrites + 1)
        };
        for (entry, parts) in join(kept, turn, true) {
            self.entries[j] = Entry {
                id,
                piece,
                rewrites,
                ..entry
            };
            self.carrying
                .extend(parts.into_iter().map(|piece| Carried { into: id, piece }));
        }
        self.carrying.sort_by_key(|c| c.piece.seq);
        Some(returned)
    }

    /// 有排着的话，或者随请求发出、模型还没回字的话（还退得回）：`Ctrl+C`、两下 `Esc` 照「有排着的话」办，不撤这一轮。
    pub fn holding(&self) -> bool {
        self.entries.iter().any(|e| e.queued && !e.hidden) || !self.carrying.is_empty()
    }

    /// 排着的、随请求发出还没回字的话里有退得回的（你打的，WD-1、WD-2）：`/undo` 先退回它。
    pub fn withdrawable_waiting(&self) -> bool {
        self.queued().any(Entry::withdrawable)
            || self.carrying.iter().any(|c| c.piece.withdrawable())
    }

    /// shell 集成里先不印进滚动历史的几条（编号）：印进去就收不回来了（`app/inline.rs` 的 `lay_inline`）。
    ///
    /// - 重做撤掉了上一轮、重发的那句还没到：最近那一行撤销说明一会儿就藏起来（`undo.rs` 的 `resent`）。先印进滚动历史的话，
    ///   藏起来以后排出来的行少了那几行，照行数记着的「印到哪」就越过了后来的回答（2026-11-26 在慢的模拟器里 `--redo` 漏印了
    ///   回答）。
    /// - 随请求发出、模型还没回字的话（QV-1）：还退得回（`Ctrl+C`、`/undo`），退回时从活动区里去掉。
    pub fn held_back(&self) -> Vec<u64> {
        let resending = self
            .resending()
            .then(|| (self.entries.iter().rev()).find(|e| e.kind == super::Kind::Undo && !e.hidden))
            .flatten()
            .map(|entry| entry.id);
        let mut held: Vec<u64> = self.carrying.iter().map(|c| c.into).collect();
        held.extend(resending);
        held
    }
}
