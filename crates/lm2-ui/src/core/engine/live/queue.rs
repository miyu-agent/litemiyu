//! 排着、还没被听到的话退回来（`Ctrl+C`、点它撤回）：拼请求时跳过（日志里记一条），交「退回来了」，字放回输入框。

use lm2_core::record;

use super::super::push;
use super::{Ctx, Live};
use crate::core::Push;

impl Ctx {
    /// 第 `seq` 条是你打的话：别的会话、父会话发来的（带 `from`）不是，退回时跳过（WD-2）。读不了的照你打的算。
    pub(super) fn typed(&self, seq: u64) -> bool {
        let mut buf = Vec::new();
        if seq == 0 || self.log.read(seq as usize - 1, &mut buf).is_err() {
            return true;
        }
        lm2_core::record::Record::parse(&buf, true).map_or(true, |r| r.from.is_none())
    }

    /// 退回这几句排着、还没被听到的话：拼请求时跳过（日志里记一条），交「退回来了」（界面把字放回输入框）。
    pub(super) fn withdraw(&self, seqs: Vec<u64>) {
        if seqs.is_empty() {
            return;
        }
        let skips: Vec<(usize, usize)> =
            seqs.iter().map(|&s| (s as usize - 1, s as usize)).collect();
        for &(from, to) in &skips {
            self.log.skip(from, to);
        }
        // 记不下的：这一次运行里照样跳过，重开会话时它会回来（日志写不进去时别处也会报错）。
        let _ = self.log.append(&record::withdraw(&skips));
        push(&self.deliver, Push::Withdrawn(seqs));
    }
}

impl Live {
    /// 退回一句排着队、还没被听到的话：`None` 退最新的一条。一轮中途被在路上的请求带上了、这一次还一个字没回的也退得回
    /// （WD-1）：撤掉这一次、不带它重发（[`lm2_core::turn::Supersede::withdraw`]）。没有排着的、已经回了字的交回原因码。
    pub fn withdraw(&self, seq: Option<u64>) -> Result<(), &'static str> {
        let mut shared = self.ctx.shared();
        let at = match seq {
            Some(seq) => shared.unheard.iter().position(|&s| s == seq),
            // 最新的一条你打的（别的会话发来的不退，WD-2）。
            None => shared.unheard.iter().rposition(|&s| self.ctx.typed(s)),
        };
        if let Some(at) = at {
            let seq = shared.unheard.remove(at);
            self.ctx.withdraw(vec![seq]);
            return Ok(());
        }
        let sent = match seq {
            Some(seq) => shared.sent.iter().position(|&s| s == seq),
            None => shared.sent.iter().rposition(|&s| self.ctx.typed(s)),
        };
        // 已经退回了的（连着快点了两下，头一下的「退回来了」界面还没收到）：不再报「已经发出」。
        if seq.is_some_and(|s| s > 0 && self.ctx.log.skipped(s as usize - 1)) {
            return Ok(());
        }
        let Some(at) = sent else {
            return Err(if seq.is_some() {
                "already_heard"
            } else {
                "nothing_queued"
            });
        };
        let taken = shared.sent[at];
        let supersede = shared.supersede.clone();
        if !supersede.withdraw(|| self.ctx.withdraw(vec![taken])) {
            return Err("already_heard");
        }
        shared.sent.remove(at);
        Ok(())
    }
}

#[cfg(test)]
impl Live {
    /// 测试用：只有会话共用的那一份，没有会话线程（`relay/tests.rs` 试退回）。
    pub(in crate::core::engine) fn for_tests(ctx: std::sync::Arc<Ctx>) -> Live {
        let (jobs, _inbox) = lm2_core::mpsc::channel();
        Live {
            ctx,
            jobs,
            thread: None,
            muted: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            flight: super::super::open::Flight::new(),
            listener: None,
            wake: std::sync::Arc::new(std::sync::Mutex::new(None)),
        }
    }
}
