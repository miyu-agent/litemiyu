//! 回报叫醒她（2026-11-27 帮手四十三，同旧程序：内核收到会叫醒她的回报，闲着的开一轮，回合交出的事照样报给编辑器）：后台命令、
//! 子代理的回报落了盘（`lm2_core::jobs::Notice`），会叫醒她的交给会话线程（[`super::Job::Woke`]）；闲着、这一次运行里最近一次
//! 请求还没带上它的，开一轮（不带新的话：回报已经在日志里），回答、步骤照常推 `session/update`。这一轮没有要回的请求；编辑器这时
//! 发来的 `session/prompt` 照「还在忙」回（同正在答一句时），`session/cancel` 照样停它。

use lm2_core::mpsc::Sender;
use std::sync::Arc;

use lm2_core::store::Session;
use lm2_core::turn::{self, Cancel, Limits};

use super::{Job, Owner, state};
use crate::cli::acp::compaction::Compactions;
use crate::cli::acp::wire::{Asker, Wire};

/// 会叫醒她的回报交给会话线程（`inbox` 那一头）。交回这张表：会话关的时候先 `forget_notice`，不然会话线程等不到「没人再交了」。
pub fn wake_on(session: &Session, inbox: &Sender<Job>) -> Option<Arc<lm2_core::jobs::Jobs>> {
    let table = session.jobs()?;
    let tell = inbox.clone();
    table.on_notice(Arc::new(move |n| {
        if n.wakes {
            let _ = tell.send(Job::Woke(n.seq));
        }
    }));
    Some(Arc::clone(table))
}

impl Owner {
    /// 日志第 `seq` 行的回报叫醒她：在忙的、已经带上了的不开。
    pub(super) fn woke(&mut self, seq: u64) {
        let cancel = {
            let mut s = state(&self.state);
            if s.resting {
                // 正在歇下（LM-24）：不开一轮，叫起来以后再交。
                s.missed = Some(s.missed.map_or(seq, |m| m.max(seq)));
                return;
            }
            if s.busy || seq <= s.heard {
                return;
            }
            s.busy = true;
            let cancel = Cancel::new();
            s.cancel = Some(cancel.clone());
            cancel
        };
        let ctx = Arc::clone(&self.ctx);
        let line = std::cell::Cell::new(self.session.len());
        let told = std::cell::RefCell::new(Vec::new());
        let mut wire = Wire {
            rpc: &ctx.rpc,
            session: &self.id,
            cwd: &self.cwd,
            human: &ctx.human,
            steps: Vec::new(),
            replies: Vec::new(),
            line: &line,
            compactions: Compactions::new(&ctx.rpc, &self.id, &ctx.words, &ctx.compaction),
            told: &told,
        };
        let mut asker = Asker {
            rpc: &ctx.rpc,
            session: &self.id,
            words: &ctx.words,
            forms: ctx.forms.load(std::sync::atomic::Ordering::SeqCst),
            cancel: &cancel,
            line: &line,
        };
        self.session.mark_busy(true);
        let _ = turn::run_gated(
            &mut self.session,
            &self.conn,
            &self.cwd,
            None,
            &Limits::default(),
            &cancel,
            &mut |e| wire.event(e),
            Some(&mut asker),
        );
        self.session.mark_busy(false);
        wire.compactions.finish(cancel.is_cancelled(), None);
        for usage in &std::mem::take(&mut wire.replies) {
            self.add_spent(usage);
        }
        self.session.meta.turns += 1;
        let _ = self.session.save_meta();
        {
            let mut s = state(&self.state);
            s.heard = line.get() as u64;
            s.busy = false;
            s.cancel = None;
        }
        self.usage();
    }
}
