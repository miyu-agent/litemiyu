//! 照旧程序的有效历史认撤回、恢复、退回排队的话各拿走了哪几条（旧内核 `kernel/history/undo.rs`、`history.rs` 的 `withdraw`）。
//! 第一遍读的时候一条条记下每条事件的骨架（[`Mini`]，几十个字节，不留内容），碰到撤回就照旧程序的规矩算它拿走的序号；恢复
//! 放回最近一次撤回拿走的那几条。新日志里撤回记成跳过的几段行（[`crate::convert`] 照这里算出的序号换成行号）。

use std::collections::HashMap;

/// 一条事件的骨架：撤回时旧程序看的只有这几样。
#[derive(Clone, Copy, Debug, Default)]
pub struct Mini {
    pub kind: Kind,
    pub turn: Option<u64>,
    pub person: bool,
    /// 命令编号的哈希（没有的是 0）：重做一次发的几句同一个命令。
    pub cause: u64,
    /// `turn.started` 的触发。
    pub trigger: Option<u64>,
    /// `model.called`、`message.assistant` 看到第几条（暂停着没发出去的那一次不算，记 `None`）。
    pub seen: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    User,
    Started,
    Ended,
    Called,
    Reply,
    /// 不带回合编号、能开一轮的几种别处来的：后台命令结束、监视的行、子代理的回报、等的会话空了。
    Report,
    #[default]
    Other,
}

/// 有效历史里还在的几条（照序号）和放在一边、还能恢复的几次撤回。
#[derive(Debug, Default)]
pub struct History {
    /// 第一条的序号减一（fork 的子会话从分叉点的下一条起）。
    before: u64,
    events: Vec<Mini>,
    present: Vec<bool>,
    undone: Vec<(u64, Vec<u64>)>,
    /// 撤回（`turn.reverted` 的序号）拿走的序号，照先后。
    pub reverted: HashMap<u64, Vec<u64>>,
    /// 恢复（`turn.unreverted` 的序号）放回的是哪一次撤回。
    pub restored: HashMap<u64, u64>,
    /// 退回排着的话（`message.withdrawn` 的序号）拿走的那几句。
    pub withdrawn: HashMap<u64, Vec<u64>>,
}

impl History {
    /// 记下第 `seq` 条（照先后）。头一条定下从哪个序号起。
    pub fn note(&mut self, seq: u64, mini: Mini) {
        if self.events.is_empty() {
            self.before = seq.saturating_sub(1);
        }
        self.events.push(mini);
        self.present.push(true);
    }

    fn index(&self, seq: u64) -> Option<usize> {
        usize::try_from(seq.checked_sub(self.before + 1)?).ok()
    }

    fn get(&self, seq: u64) -> Option<&Mini> {
        let k = self.index(seq)?;
        self.present
            .get(k)
            .copied()
            .unwrap_or(false)
            .then(|| &self.events[k])
    }

    fn set(&mut self, seq: u64, on: bool) {
        if let Some(k) = self.index(seq)
            && let Some(p) = self.present.get_mut(k)
        {
            *p = on;
        }
    }

    fn drop_seq(&mut self, seq: u64) {
        self.set(seq, false);
    }

    /// 下标 `k` 那一条的序号。
    fn seq_of(&self, k: usize) -> u64 {
        self.before + k as u64 + 1
    }

    /// 还在不在有效历史里。
    pub fn present(&self, seq: u64) -> bool {
        self.get(seq).is_some()
    }

    /// 第 `at` 条撤回了 `turns` 这几轮：算拿走的序号，放在一边。
    pub fn revert(&mut self, at: u64, turns: &[u64]) {
        let mut taken = self.taken_over(turns);
        for (k, m) in self.events.iter().enumerate() {
            if self.present[k] && m.turn.is_some_and(|t| turns.contains(&t)) {
                taken.push(self.seq_of(k));
            }
        }
        taken.sort_unstable();
        taken.dedup();
        for &seq in &taken {
            self.drop_seq(seq);
        }
        self.undone.push((at, taken.clone()));
        self.reverted.insert(at, taken);
    }

    /// 第 `at` 条恢复了最近一次撤回。
    pub fn unrevert(&mut self, at: u64) {
        if let Some((from, back)) = self.undone.pop() {
            for &seq in &back {
                self.set(seq, true);
            }
            self.restored.insert(at, from);
        }
    }

    /// 第 `at` 条退回了排着的 `messages`。
    pub fn withdraw(&mut self, at: u64, messages: &[u64]) {
        let gone: Vec<u64> = messages
            .iter()
            .copied()
            .filter(|&s| self.present(s))
            .collect();
        for &seq in &gone {
            self.drop_seq(seq);
        }
        self.withdrawn.insert(at, gone);
    }

    /// 旧程序 `taken_over`：这几轮接过去的、人亲口说的话。
    fn taken_over(&self, turns: &[u64]) -> Vec<u64> {
        let mut taken = Vec::new();
        for (k, started) in self.events.iter().enumerate() {
            if !self.present[k] || started.kind != Kind::Started {
                continue;
            }
            if !started.turn.is_some_and(|t| turns.contains(&t)) {
                continue;
            }
            let Some((tseq, trigger)) = started.trigger.and_then(|s| self.get(s).map(|m| (s, *m)))
            else {
                continue;
            };
            let previous = match trigger.kind {
                Kind::User if trigger.turn.is_some() => trigger.turn,
                Kind::User | Kind::Report => self.ended_before(self.seq_of(k)),
                _ => continue,
            };
            if trigger.kind == Kind::User && trigger.person {
                taken.push(tseq);
                if trigger.turn.is_none() && trigger.cause != 0 {
                    taken.extend(self.resent_with(trigger.cause));
                }
            }
            if let Some(previous) = previous.filter(|t| !turns.contains(t)) {
                taken.extend(self.left_queued(previous));
            }
        }
        taken
    }

    /// 紧挨着第 `started` 条结束的那一轮。
    fn ended_before(&self, started: u64) -> Option<u64> {
        let m = self.get(started.checked_sub(1)?)?;
        (m.kind == Kind::Ended).then_some(m.turn).flatten()
    }

    /// 和这一句同一个命令一起发的、没有回合编号的人的话。
    fn resent_with(&self, cause: u64) -> Vec<u64> {
        self.seqs(|m| m.turn.is_none() && m.cause == cause && m.kind == Kind::User && m.person)
    }

    /// 回合 `turn` 结束时还排着的、人说的话：它的请求一次都没看到过的。
    fn left_queued(&self, turn: u64) -> Vec<u64> {
        let heard = self
            .events
            .iter()
            .enumerate()
            .filter(|(k, m)| self.present[*k] && m.turn == Some(turn))
            .filter(|(_, m)| matches!(m.kind, Kind::Called | Kind::Reply))
            .filter_map(|(_, m)| m.seen)
            .max();
        self.seqs(|m| m.turn == Some(turn) && m.kind == Kind::User && m.person)
            .into_iter()
            .filter(|&s| heard.is_none_or(|h| s > h))
            .collect()
    }

    fn seqs(&self, want: impl Fn(&Mini) -> bool) -> Vec<u64> {
        self.events
            .iter()
            .enumerate()
            .filter(|(k, m)| self.present[*k] && want(m))
            .map(|(k, _)| self.seq_of(k))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(turn: Option<u64>) -> Mini {
        Mini {
            kind: Kind::User,
            turn,
            person: true,
            ..Mini::default()
        }
    }

    #[test]
    fn a_revert_takes_the_turn_and_its_trigger_and_a_restore_puts_them_back() {
        let mut h = History::default();
        // 1 句话，2 开头，3 回答，4 结束；5 句话，6 开头，7 回答，8 结束。
        for m in [
            user(None),
            Mini {
                kind: Kind::Started,
                turn: Some(2),
                trigger: Some(1),
                ..Mini::default()
            },
            Mini {
                kind: Kind::Reply,
                turn: Some(2),
                seen: Some(2),
                ..Mini::default()
            },
            Mini {
                kind: Kind::Ended,
                turn: Some(2),
                ..Mini::default()
            },
            user(None),
            Mini {
                kind: Kind::Started,
                turn: Some(6),
                trigger: Some(5),
                ..Mini::default()
            },
            Mini {
                kind: Kind::Reply,
                turn: Some(6),
                seen: Some(6),
                ..Mini::default()
            },
            Mini {
                kind: Kind::Ended,
                turn: Some(6),
                ..Mini::default()
            },
        ]
        .into_iter()
        .enumerate()
        {
            h.note(m.0 as u64 + 1, m.1);
        }
        h.note(9, Mini::default());
        h.revert(9, &[6]);
        assert_eq!(h.reverted[&9], [5, 6, 7, 8]);
        assert!(!h.present(5) && h.present(4));
        h.note(10, Mini::default());
        h.unrevert(10);
        assert_eq!(h.restored[&10], 9);
        assert!(h.present(5));
    }
}
