//! 报完了的子代理歇下（2026-11-28 帮手七十五，审计第一批第 3 条；叫起来在 `live/rest.rs`）：会话线程办完一件、闲下来时看一眼，
//! 是派出来的子代理、回报交过了、什么都没在跑、没人切进去看着，就在它所在的那一张里登记歇下，收尾退出（锁、日志、连供应商要的
//! 跟着放掉）。
//!
//! 先后：登记在那一张的锁里办，父会话给它留言、人在里面说话也都在这把锁里交（`children.rs`），两边错开：留言在登记以前到的，
//! 它看得见要办的、不歇；在登记以后到的，看见它歇下了就叫起来。锁里再看一眼收件箱，有交来的先办。

use lm2_core::mpsc;
use std::sync::atomic::Ordering;

use super::super::children::{Role, locked};
use super::super::live::{Asleep, Job};
use super::Owner;

impl Owner {
    /// 该歇下就登记好、交回真（会话线程接着收尾退出）；收件箱里还有交来的放进 `next` 先办，交回假。
    pub(super) fn rest(&mut self, inbox: &mpsc::Receiver<Job>, next: &mut Option<Job>) -> bool {
        let Some(role) = self.ctx.role.clone() else {
            return false;
        };
        let Some(kids) = role.kids.upgrade() else {
            return false;
        };
        if !self.restful(&role) {
            return false;
        }
        let mut all = locked(&kids);
        let Some(kid) = all.iter_mut().find(|k| k.id == self.ctx.id) else {
            return false;
        };
        if kid.viewed.load(Ordering::SeqCst) || kid.live.is_none() || !self.restful(&role) {
            return false;
        }
        match inbox.try_recv() {
            Ok(job) => {
                *next = Some(job);
                return false;
            }
            Err(mpsc::TryRecvError::Disconnected) => return false,
            Err(mpsc::TryRecvError::Empty) => {}
        }
        // 测试里造的会话没有记模型：不歇（派出来的都记着）。
        let Some(model) = self.model.clone() else {
            return false;
        };
        let Some(live) = kid.live.take() else {
            return false;
        };
        let (tally, config_seen) = {
            let mut shared = self.ctx.shared();
            // 不再开新的一轮（收件箱里不会再有交来的：交事的一头在这把锁里，接着就放掉）。
            shared.closing = true;
            (shared.tally.clone(), shared.config_seen)
        };
        let turned = self
            .ctx
            .turned()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        kid.asleep = Some(Box::new(Asleep {
            // 这条线程自己的句柄：放手（不再 join），它收完尾退出时栈就拆掉；叫起来、停它时照收尾时放下的那一头等（TS-1）。
            thread: live.let_go().map(|(thread, gone)| {
                drop(thread);
                gone
            }),
            role: std::sync::Arc::clone(&role),
            paths: self.ctx.paths().clone(),
            model,
            effort: self.conn.session_effort().map(str::to_owned),
            cwd: self.ctx.cwd(),
            tally,
            turned,
            config_seen,
            carried: self.conn.carried(),
        }));
        true
    }

    /// 子代理向上报以前还要等的（CT-21 甲法）：还在跑的子代理、自己的后台命令，加上交来了、还没被哪一次请求带上的回报。
    pub(super) fn waiting(&self) -> usize {
        let jobs = self
            .session
            .jobs()
            .map_or(0, |j| j.agents_running() + j.commands_running());
        jobs + self.ctx.shared().wakers.len()
    }

    /// 歇得下：派出来的（往上报的）、回报交过了、这一轮没在跑、没有排着的话和回报、没有交来没办完的、没在等人答、
    /// 后台命令都结束了（回报都交出去了）、没派过子代理（歇下时任务表跟着关，它们就叫不着了）。
    fn restful(&self, role: &Role) -> bool {
        if role.upstream.is_none() || role.duty().owes() {
            return false;
        }
        let jobs = self
            .session
            .jobs()
            .is_none_or(|j| j.running() == 0 && !j.has_agents());
        let shared = self.ctx.shared();
        jobs && shared.cancel.is_none()
            && shared.unheard.is_empty()
            && shared.wakers.is_empty()
            && shared.deferred == 0
            && shared.switching == 0
            && !shared.closing
            && !shared.released
            && !shared.looping.active()
    }
}
