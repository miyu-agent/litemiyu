//! 回报叫醒她（2026-11-27 帮手四十三，同旧程序：内核收到会叫醒她的回报，闲着的开一轮，回合交出的事照样报给编辑器）：后台命令、
//! 子代理的回报落了盘（`lm2_core::jobs::Notice`），会叫醒她的交给会话线程（[`super::Job::Woke`]）；闲着、这一次运行里最近一次
//! 请求还没带上它的，开一轮（不带新的话：回报已经在日志里），回答、步骤照常推 `session/update`。这一轮没有要回的请求；编辑器这时
//! 发来的 `session/prompt` 排在它后面（CT-9j，同全屏：以前照「还在忙」回），这一轮跑完接着答那一句，答完才回那个请求；再说一句的
//! 照「还在忙」回（同正在答一句时）。`session/cancel` 照样停它，连排着的那一句一起停。

use lm2_core::mpsc::Sender;
use std::sync::Arc;

use lm2_core::agents::wakeup::Timer;
use lm2_core::jobs::Jobs;
use lm2_core::store::Session;
use lm2_core::turn::{self, Cancel, Limits};

use super::{Job, Owner, State, state};
use crate::cli::acp::compaction::Compactions;
use crate::cli::acp::wire::Wire;

/// 会叫醒她的回报交给会话线程（`inbox` 那一头）。交回这张表：会话关的时候先 `forget_notice`，不然会话线程等不到「没人再交了」。
///
/// 也开这个会话的通道（CT-1，`lm2_core::door`）：命令交进来一问时叫醒会话线程（[`Job::Door`]；不算数的发送端，不拖住会话线程
/// 收尾）。也接上定时醒来（CT-14，`session/timer.rs`），交回它的定时器：关会话、歇下时取消。Android 上另照每一条结束了的发
/// 后台任务列表的通知（`jobs.rs`），在交给会话线程以前（应用先知道结束了，后看到叫醒的那一轮）。
pub fn wake_on(owner: &mut Owner, inbox: &Sender<Job>) -> (Option<Arc<Jobs>>, Arc<Timer>) {
    let timer = super::timer::arm(owner, inbox);
    let knock = inbox.downgrade();
    // 后台取成了模型目录也叫醒会话线程（`facts.rs`，只在 Android 上）。
    #[cfg(target_os = "android")]
    {
        owner.facts.knock = Some(Arc::new(inbox.downgrade()));
    }
    owner.session.open_door(Arc::new(move || {
        let _ = knock.send(Job::Door);
    }));
    // 循环和定时触发（`looping.rs`，只在 Android 上）：能开循环的会话换上它，`schedule_wakeup` 照它定（上面接的定时器不再用）。
    #[cfg(target_os = "android")]
    owner.equip_loop();
    let session: &Session = &owner.session;
    let Some(table) = session.jobs() else {
        return (None, timer);
    };
    let tell = inbox.clone();
    #[cfg(target_os = "android")]
    let board = super::jobs::attach(&owner.ctx, &owner.id, session).map(|b| Arc::downgrade(&b));
    #[cfg(target_os = "android")]
    let reports = Arc::clone(&owner.reports);
    table.on_notice(Arc::new(move |n| {
        #[cfg(target_os = "android")]
        if let Some(board) = board.as_ref().and_then(std::sync::Weak::upgrade) {
            board.noticed(&n);
        }
        if n.wakes {
            // 叫醒的一轮开始时照它写「因为什么醒的」（`woken.rs`，只在 Android 上）：当场记上，叫醒的一轮开始时已经落了盘的都在。
            #[cfg(target_os = "android")]
            super::woken::told(&reports, (n.seq, n.job.clone(), n.what.clone()));
            let _ = tell.send(Job::Woke(n.seq));
        }
    }));
    // 等收件目录的线程（`peers.rs`，只在 Android 上）：歇下、关掉时 `handle.rs` 放掉。
    #[cfg(target_os = "android")]
    {
        let listener = super::peers::listen(owner);
        super::state(&owner.state).listener = listener;
    }
    (Some(Arc::clone(table)), timer)
}

impl State {
    /// 编辑器这时说一句能不能排在在跑的那一轮后面（CT-9j）：在跑的是回报叫醒的、还没有排着的。
    pub fn can_queue(&self) -> bool {
        self.busy && self.woken && self.prompt.is_none()
    }

    /// 记下编辑器说的这一句（请求 `id`）：会话在忙，能排的排在叫醒的那一轮后面（取消放进 `queued`），不然当场开答。交回是不是
    /// 排着的。
    pub fn take_prompt(&mut self, id: &lm2_ui::json::Value) -> bool {
        let behind = self.can_queue();
        self.busy = true;
        self.prompt = Some(id.clone());
        match behind {
            true => self.queued = Some(Cancel::new()),
            false => self.cancel = Some(Cancel::new()),
        }
        behind
    }

    /// 交不到会话线程：撤掉 [`State::take_prompt`] 记下的。
    pub fn drop_prompt(&mut self, behind: bool) {
        self.prompt = None;
        match behind {
            true => self.queued = None,
            false => self.busy = false,
        }
    }

    /// 要停的：在跑的那一轮和排着的那一句（`session/cancel`、关会话）；`queued_only` 的（`$/cancel_request` 说的是排着的那一句）
    /// 有排着的只停它。
    pub fn cancels(&self, queued_only: bool) -> Vec<Cancel> {
        match (&self.queued, queued_only) {
            (Some(queued), true) => vec![queued.clone()],
            _ => self.cancel.iter().chain(&self.queued).cloned().collect(),
        }
    }
}

impl Owner {
    /// 日志第 `seq` 行的回报叫醒她：在忙的、已经带上了的不开。
    pub(super) fn woke(&mut self, seq: u64) {
        #[cfg(target_os = "android")]
        let heard;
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
            // 全部停下以前落的回报不叫醒她（`jobs.rs` 的 `stop_all`），也不算进下一次叫醒的原因。
            #[cfg(target_os = "android")]
            if seq <= s.hushed {
                let hushed = s.hushed;
                super::woken::forget(&self.reports, hushed);
                return;
            }
            #[cfg(target_os = "android")]
            {
                heard = s.heard;
            }
            s.busy = true;
            s.woken = true;
            let cancel = Cancel::new();
            s.cancel = Some(cancel.clone());
            cancel
        };
        // 告诉应用这一轮开始了、因为什么醒的（`woken.rs`，只在 Android 上）。
        #[cfg(target_os = "android")]
        let turn_no = self.woke_started(seq, heard);
        let ctx = Arc::clone(&self.ctx);
        let line = std::cell::Cell::new(self.session.len());
        let told = std::cell::RefCell::new(Vec::new());
        #[cfg(target_os = "android")]
        let prep = crate::cli::acp::live::Shared::default();
        let mut wire = Wire {
            rpc: &ctx.rpc,
            session: &self.id,
            cwd: &self.cwd,
            human: &ctx.human,
            steps: Vec::new(),
            line: &line,
            compactions: Compactions::new(&ctx.rpc, &self.id, &ctx.words, &ctx.compaction),
            told: &told,
            #[cfg(target_os = "android")]
            book: (self.book.as_ref(), &self.model),
            #[cfg(target_os = "android")]
            live: (&prep, ctx.usage.as_deref()),
        };
        #[cfg(target_os = "android")]
        if let Some(book) = &self.book {
            book.borrow_mut().start();
        }
        self.session.mark_busy(true);
        let outcome = turn::run(
            &mut self.session,
            &self.conn,
            &self.cwd,
            None,
            &Limits::default(),
            &cancel,
            &mut |e| wire.event(e),
        );
        #[cfg(target_os = "android")]
        crate::cli::acp::live::settle(&prep, &ctx.rpc, &self.id);
        #[cfg(not(target_os = "android"))]
        drop(outcome);
        #[cfg(target_os = "android")]
        let turn = (self.book.as_ref()).and_then(|b| b.borrow_mut().finish(Some(&outcome)));
        self.session.mark_busy(false);
        wire.compactions.finish(cancel.is_cancelled(), None);
        self.session.meta.turns += 1;
        let _ = self.session.save_meta();
        {
            let mut s = state(&self.state);
            s.heard = line.get() as u64;
            s.woken = false;
            // 排着一句的照旧在忙，换上那一句的取消，会话线程接着办它（`Job::Prompt` 已经在后面排着）。
            match s.queued.take() {
                Some(next) => s.cancel = Some(next),
                None => {
                    s.busy = false;
                    s.cancel = None;
                }
            }
        }
        #[cfg(not(target_os = "android"))]
        self.usage();
        // 结束的通知、这一轮的用量明细（`woken.rs`，只在 Android 上）；这一轮里排着的那一句照主线 CT-9j 由会话线程接着办。
        #[cfg(target_os = "android")]
        {
            self.woke_ended(turn_no, &outcome, cancel.is_cancelled());
            self.turn_usage(turn);
        }
    }
}
