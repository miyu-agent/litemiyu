//! 撤回、恢复、重做（`/undo`、`/restore`、`/redo`、`/edit`，阶段 2 块三 T14；旧程序 `kernel/session/revert.rs`、`redo.rs`）。每一样
//! 在日志里是一条标记：撤回记 `revert`（拼请求时跳过的几段行），恢复记 `unrevert`（那几段不再跳过），重做是撤回（带着命令
//! 编号 `cause`）加上原样或者改过的那几句话再说一次（带着同一个 `cause`，界面照它不留撤销说明）。重开会话以后照标记还原出同样的
//! 样子（`store::open`、`replay.rs`）。改过的文件不改回（同旧程序，Miyu 核心 U-1）。
//!
//! 一次撤到你最近发出的那一句话之前（UN-1，`point.rs`）：最近一轮里有你中途插进去、被后来的请求带上的话的，只撤那一句和它以后的，
//! `revert` 的 `turn` 记那一句的序号；没有的撤整轮，`turn` 记这一轮的编号（开它的那句话的序号），和原来一样。
//!
//! 能恢复的是最近几次撤回，一次一次地从最近的恢复；开了新的一轮、压缩、清空以后恢复不了（旧程序 `ledger.last_reverted`）。

use lm2_core::record::{self, read::Kind, read::Record};
use lm2_core::store::Session;

use super::super::live::Edited;
use super::super::{Push, Update, push};
use super::{Owner, Ran, point};
use crate::compat::event::Undid;

/// 撤掉了的：撤回记的编号、这一条标记的序号、跳过的几段。
struct Reverted {
    id: u64,
    seq: u64,
    skips: Vec<(usize, usize)>,
}

/// 要撤的：编号（整轮是这一轮的编号，中途的话是那一句的序号）、是不是整轮、拼请求时跳过的几段。
struct Plan {
    id: u64,
    whole: bool,
    skips: Vec<(usize, usize)>,
}

impl Owner {
    /// 撤回、恢复、重做以后上下文那一格当场换成撤回点、恢复点的数（不等下一句话的回答报用量）。
    fn context_now(&self) {
        if let Some(used) = super::super::context::now(self.session.log(), usize::MAX) {
            push(&self.ctx.deliver, Push::Context(used));
        }
    }

    fn refuse(&self, reason: &str) {
        self.report(Update::Refused {
            reason: Some(reason.to_owned()),
            message: reason.to_owned(),
        });
    }

    /// 撤到你最近发出的那一句话之前（`point.rs`；没有中途的话撤最近一轮还没撤的）：拼请求时跳过那几行（日志里记一条），交
    /// 「撤掉了」和「成了」（带着撤掉了几次压缩、清空）。
    pub(super) fn revert(&mut self) {
        let Some(plan) = self.revert_plan() else {
            return self.refuse("nothing_to_revert");
        };
        let mut undid = Undid::default();
        for &(from, to) in &plan.skips {
            let (compactions, clears) = self.session.log().compactions_in(from, to);
            // 撤掉的那几行派出去、还在跑的后台命令停掉（阶段 3 P2，`undone`）。
            let jobs =
                (self.session.jobs()).map_or(0, |j| j.undo(from, to) + j.agents_in(from, to));
            undid.compactions += compactions;
            undid.clears += clears;
            undid.jobs += jobs as u64;
        }
        let done = match self.revert_with(plan, None) {
            Ok(done) => done,
            Err(message) => {
                return self.report(Update::Refused {
                    reason: None,
                    message,
                });
            }
        };
        push(
            &self.ctx.deliver,
            Push::Reverted {
                turns: vec![done.id],
                seq: done.seq,
                cause: None,
            },
        );
        self.context_now();
        // 撤掉的那几行派出去的子代理（阶段 3 P1）：撤销落了盘以后再停（同旧程序，正文里「已撤回」在前）。
        if let Some(j) = self.session.jobs() {
            for &(from, to) in &done.skips {
                j.undo_agents(from, to);
            }
        }
        self.undone.push((done.id, done.skips));
        self.report(Update::Undone {
            restore: false,
            undid,
        });
    }

    /// 最近一轮还没撤的（这一次运行里跑的都撤了的，往前从日志里认，`earlier`）。
    fn last_turn(&mut self) -> Option<&mut Ran> {
        if self.turns.iter().all(|t| t.reverted)
            && let Some(earlier) = self.earlier()
        {
            self.turns.insert(0, earlier);
        }
        self.turns.iter_mut().rev().find(|t| !t.reverted)
    }

    /// 照 `plan` 撤，`cause` 是撤它的命令（重做）。写不进日志的交回原因。
    fn revert_with(&mut self, plan: Plan, cause: Option<&str>) -> Result<Reverted, String> {
        let at = (self.session.log())
            .append(&record::revert_by(plan.id, &plan.skips, cause))
            .map_err(|e| format!("session log not written: {e}"))?;
        Ok(self.reverted(plan, at))
    }

    /// 要撤的：最近一轮里你中途说的、还没撤的最近那一句（`point.rs`）；没有的撤这一轮（跳过它那几行，不归它的几行除外）。
    /// 什么都不写。
    fn revert_plan(&mut self) -> Option<Plan> {
        let ran = self.last_turn()?;
        let (id, from, to, known) = (ran.id, ran.from, ran.to, ran.known);
        let holes = ran.holes.clone();
        if let Some((id, skips)) = point::latest(self.session.log(), (from, to), &holes, known) {
            return Some(Plan {
                id,
                whole: false,
                skips,
            });
        }
        let mut skips = Vec::new();
        let mut from = from;
        for &hole in &holes {
            skips.push((from, hole));
            from = hole + 1;
        }
        skips.push((from, to));
        skips.retain(|(a, b)| a < b);
        Some(Plan {
            id,
            whole: true,
            skips,
        })
    }

    /// 撤回落了盘（第 `at` 行）：拼请求时跳过那几段；撤的是整轮的记下它撤了。
    fn reverted(&mut self, plan: Plan, at: usize) -> Reverted {
        for &(a, b) in &plan.skips {
            self.session.log().skip(a, b);
        }
        if plan.whole
            && let Some(ran) = self.turns.iter_mut().find(|t| t.id == plan.id)
        {
            ran.reverted = true;
        }
        Reverted {
            id: plan.id,
            seq: at as u64 + 1,
            skips: plan.skips,
        }
    }

    /// 恢复最近一次撤回：记一条 `unrevert`，那几段不再跳过，交「恢复了」和「成了」。没有能恢复的照 `nothing_to_unrevert` 拒。
    pub(super) fn unrevert(&mut self) {
        let Some((id, skips)) = self.undone.pop() else {
            return self.refuse("nothing_to_unrevert");
        };
        let log = self.session.log();
        if let Err(e) = log.append(&record::unrevert(id, &skips)) {
            self.undone.push((id, skips));
            return self.report(Update::Refused {
                reason: None,
                message: format!("session log not written: {e}"),
            });
        }
        for &(a, b) in &skips {
            log.unskip(a, b);
        }
        let line = id as usize - 1;
        match self.turns.iter().position(|t| t.id == id) {
            Some(k) => self.turns[k].reverted = false,
            // 恢复的是一轮中途的话（UN-1）：那一轮没撤，跳过的几段放开就是。那一轮不在这里的（重开以后还没撤过别的），下一次撤回
            // 照日志认（`earlier`）。
            None if self.turns.iter().any(|t| (t.from..t.to).contains(&line)) => {}
            None if !opens_turn(&self.session, line) => {}
            None => {
                // 重开以前撤的：照跳过的几段认回那一轮（中间的空当是不归它的几行）。
                let from = skips.first().map_or(0, |s| s.0);
                let to = skips.last().map_or(from, |s| s.1);
                let holes = skips.windows(2).flat_map(|w| w[0].1..w[1].0).collect();
                let at = self.turns.partition_point(|t| t.id < id);
                self.turns.insert(
                    at,
                    Ran {
                        id,
                        from,
                        to,
                        holes,
                        known: false,
                        reverted: false,
                    },
                );
            }
        }
        push(&self.ctx.deliver, Push::Unreverted(vec![id]));
        self.context_now();
        self.report(Update::Undone {
            restore: true,
            undid: Undid::default(),
        });
    }

    /// 重做最后一轮（`text` 给了的是编辑过的那一句）：撤掉它（带着命令编号），开它的那几句你说的话原样（头一句换成编辑过的）再说
    /// 一次，开新的一轮。最后一轮不是你说的话开的（清空、压缩单开的，人用 `!` 打的命令开的）照 `not_redoable` 拒，编辑成空的照
    /// `empty_message` 拒，都照「没发出去」报。
    pub(super) fn redo(&mut self, edited: Option<Edited>) {
        let unsent = |o: &Owner, reason: &str| {
            o.report(Update::Unsent {
                reason: Some(reason.to_owned()),
                message: reason.to_owned(),
            });
        };
        let Some(plan) = self.revert_plan() else {
            return unsent(self, "not_redoable");
        };
        let said = match said_in(&self.session, &plan.skips) {
            Some(said) if !said.is_empty() => said,
            _ => return unsent(self, "not_redoable"),
        };
        if edited.as_ref().is_some_and(|e| e.text.trim().is_empty()) {
            return unsent(self, "empty_message");
        }
        let cause = format!("redo-{}-{}", plan.id, lm2_core::store::now_ms());
        // 撤回和重发的那几句一起写（[`lm2_core::store::Log::append_all`]）：写不进的一条都不留，这一轮照旧在、能恢复的照旧能恢复
        // （2026-11-28 审计第 4 条补的 4b：原来撤回写下了、重发的那一句没写下，屏幕上那一轮还在，请求里却没有了，`/restore` 也
        // 找不回来）。
        let ctx = std::sync::Arc::clone(&self.ctx);
        let mut shared = ctx.shared();
        let mut lines = vec![record::revert_by(plan.id, &plan.skips, Some(&cause))];
        let mut texts = Vec::new();
        let mut edited = edited;
        for (k, original) in said.into_iter().enumerate() {
            // 编辑过的头一句照编辑过的（字、留下的图、粘贴块）；别的照原来那句（RI-1：原来只取字，图和粘贴块丢了）。
            let one = match (k, edited.take()) {
                (0, Some(edited)) => edited,
                _ => original,
            };
            // 重发的头一句开一个回合：带变了的几块（后面几句是排着的，同 `say`）。
            let context = (k == 0).then(|| ctx.facts(&shared.now)).flatten();
            let pasted: Vec<(usize, usize, &str)> = one
                .pasted
                .iter()
                .map(|(a, b, label)| (*a, *b, label.as_str()))
                .collect();
            lines.push(record::user_pasted(
                &one.text,
                context.as_deref(),
                Some(&cause),
                &one.images,
                &pasted,
            ));
            texts.push(one);
        }
        let first = match self.session.log().append_all(&lines) {
            Ok(first) => first,
            Err(e) => {
                drop(shared);
                return self.report(Update::Unsent {
                    reason: None,
                    message: format!("session log not written: {e}"),
                });
            }
        };
        let done = self.reverted(plan, first);
        push(
            &self.ctx.deliver,
            Push::Reverted {
                turns: vec![done.id],
                seq: done.seq,
                cause: Some(cause.clone()),
            },
        );
        self.context_now();
        self.undone.clear();
        for (k, one) in texts.into_iter().enumerate() {
            let seq = (first + 1 + k) as u64 + 1;
            push(&self.ctx.deliver, Push::Resent(cause.clone()));
            // 头一句界面先画上了（`app/redo.rs`），照序号认它；后面几句（排着接过来的）照你说的画。
            push(
                &self.ctx.deliver,
                if k == 0 {
                    Push::UserMessage(seq)
                } else {
                    Push::Said {
                        seq,
                        text: one.text,
                    }
                },
            );
            // 附的图在哪（同 `live/said.rs` 落下一句话时）。
            if !one.images.is_empty() {
                push(
                    &self.ctx.deliver,
                    Push::Images {
                        seq,
                        files: one.images.iter().map(|i| i.path.clone()).collect(),
                    },
                );
            }
            shared.unheard.push(seq);
        }
    }

    /// 这一次运行以前、还没撤的最近一轮（重开的会话里 `/undo`）：从这一次最早的那一轮（没有的照日志末尾）往前一行行读，
    /// 认出它的收尾那一条和开它的那句话（同 `replay.rs` 认一轮的办法；清空、手动压缩单开的那一轮照它那一条标记认）；撤过、没恢复
    /// 的（后面有它的 `revert`、没有它的 `unrevert`）跳过。不留整段日志。
    pub(super) fn earlier(&self) -> Option<Ran> {
        let log = self.session.log();
        let mut at = self.turns.first().map_or(log.len(), |t| t.from);
        let mut undone: Vec<u64> = Vec::new();
        let mut restored: Vec<u64> = Vec::new();
        let mut line = Vec::new();
        let mut note = |rec: &Record, undone: &mut Vec<u64>| match rec.kind {
            Kind::Unrevert => restored.extend(rec.turn.iter().chain(&rec.turns)),
            Kind::Revert => {
                for &t in rec.turn.iter().chain(&rec.turns) {
                    match restored.iter().position(|&r| r == t) {
                        Some(k) => drop(restored.swap_remove(k)),
                        None => undone.push(t),
                    }
                }
            }
            _ => {}
        };
        while at > 0 {
            // 往前找一轮的收尾那一条。
            let mut end = None;
            while at > 0 && end.is_none() {
                at -= 1;
                log.read(at, &mut line).ok()?;
                let rec = Record::parse(&line, true).ok()?;
                note(&rec, &mut undone);
                if rec.kind == Kind::End {
                    end = Some(at);
                }
            }
            let end = end?;
            // 再往前到上一轮的收尾为止，最早那一句你说的话（或者清空、压缩那一条）开了这一轮。
            let mut first = None;
            while at > 0 {
                log.read(at - 1, &mut line).ok()?;
                let rec = Record::parse(&line, true).ok()?;
                note(&rec, &mut undone);
                match rec.kind {
                    Kind::End => break,
                    Kind::User => first = Some(at - 1),
                    Kind::Compact if first.is_none() && rec.trigger != "auto" => {
                        first = Some(at - 1)
                    }
                    _ => {}
                }
                at -= 1;
            }
            let from = first?;
            let id = from as u64 + 1;
            if !undone.contains(&id) {
                return Some(Ran {
                    id,
                    from,
                    to: end + 1,
                    holes: Vec::new(),
                    known: false,
                    reverted: false,
                });
            }
        }
        None
    }
}

/// 撤的那几段开头的那几句你说的话（头一条回答以前的；撤一轮中途的话时是那一句和同一次请求带上的几句），连同附的图、收成块的
/// 粘贴（RI-1）；头一句不是你说的话、是人用 `!` 打的命令的是 `None`（不能重做）。
fn said_in(session: &Session, skips: &[(usize, usize)]) -> Option<Vec<Edited>> {
    let mut buf = Vec::new();
    let mut said = Vec::new();
    for i in skips.iter().flat_map(|&(a, b)| a..b) {
        session.read(i, &mut buf).ok()?;
        let rec = Record::parse(&buf, true).ok()?;
        match rec.kind {
            Kind::User if rec.shell.is_none() => said.push(Edited {
                text: rec.text,
                images: rec.images,
                pasted: rec.pasted,
            }),
            Kind::User => return None,
            _ => break,
        }
    }
    Some(said)
}

/// 第 `line` 行开了它那一轮（同 `earlier` 认一轮的办法：上一轮的收尾以后最早那一句没撤的话，或者清空、手动压缩那一条）。
fn opens_turn(session: &Session, line: usize) -> bool {
    let log = session.log();
    let mut buf = Vec::new();
    for i in (0..line).rev() {
        if log.read(i, &mut buf).is_err() {
            return true;
        }
        let Ok(rec) = Record::parse(&buf, true) else {
            return true;
        };
        match rec.kind {
            Kind::End => return true,
            Kind::User if !log.skipped(i) => return false,
            Kind::Compact if rec.trigger != "auto" && !log.skipped(i) => return false,
            _ => {}
        }
    }
    true
}

/// 打开旧会话时还能恢复的几次撤回：日志末尾连着的几条 `revert`（中间只隔着退回排队话的），减去后来恢复了的，照先后。
pub(super) fn trailing(session: &Session) -> Vec<(u64, Vec<(usize, usize)>)> {
    let log = session.log();
    let mut buf = Vec::new();
    let mut restored: Vec<u64> = Vec::new();
    let mut found = Vec::new();
    for i in (0..log.len()).rev() {
        if log.read(i, &mut buf).is_err() {
            break;
        }
        let Ok(rec) = Record::parse(&buf, true) else {
            break;
        };
        match rec.kind {
            Kind::Unrevert => restored.extend(rec.turn),
            // 一次撤几轮的（旧程序的）这里恢复不了：停在它这里。
            Kind::Revert if rec.cause.is_none() && rec.turns.is_empty() => {
                let Some(t) = rec.turn else { continue };
                match restored.iter().position(|&r| r == t) {
                    Some(k) => drop(restored.swap_remove(k)),
                    None => found.push((t, rec.skip)),
                }
            }
            Kind::Withdraw => {}
            _ => break,
        }
    }
    found.reverse();
    found
}

#[cfg(test)]
#[path = "undo_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "redo_tests.rs"]
mod redo_tests;
