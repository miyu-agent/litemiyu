//! 闲着的会话歇下、要用时叫起来（LM-24，2026-11-28 帮手八十九；从 `mod.rs` 分出来）。原来一个会话只在编辑器发 `session/close`、
//! `session/delete` 时才放：每开一个对话留一条会话线程、锁、日志、连接、编辑器带来的 MCP 服务，编辑器开一整天越积越多（规范没要求
//! 编辑器关对话时发 `session/close`，旧程序也是一直留着）。现在同时最多醒着 [`AWAKE`] 个，多出来的里面最久没用、闲着的歇下
//! （`handle.rs`）；编辑器再对它说话（`session/prompt`、`session/set_config_option`、再载入、接上）时照日志重开，接着用。做法同帮手
//! 七十五给子代理做的（`lm2_core::agents::runner` 的歇下、叫起来）：照日志重开会话、照开会话时的做法备连供应商要的，换回照日志重建
//! 不出来的那两样（`turn::Carried`）。

use lm2_core::mpsc;
use lm2_ui::json::Value;
use std::sync::Arc;

use super::handle::{Kept, Life};
use super::rpc;
use super::session::{Job, state};
use super::{AWAKE, Server, Unopened};

impl Server {
    /// 第 `at` 个会话交事的口子：歇下了的先照日志重开（同 `session/load`，不重放、不回），再让别的闲着的歇下（[`Server::settle`]）。
    /// 重开不了的回请求 `id` 的错（没有这个会话、被别的窗口开着……），交回 `None`。
    pub(super) fn wake(
        &mut self,
        at: usize,
        id: &Value,
        params: &Value,
    ) -> Option<mpsc::Sender<Job>> {
        self.uses += 1;
        self.sessions[at].used = self.uses;
        if let Some(jobs) = self.sessions[at].jobs() {
            return Some(jobs.clone());
        }
        let handle = &self.sessions[at];
        let opened = match self.reopen(&handle.id) {
            Ok(opened) => opened,
            Err(Unopened::Missing) => {
                self.not_found(id, params);
                return None;
            }
            Err(Unopened::Other(message)) => {
                self.rpc().error(id, rpc::INTERNAL, &message, None);
                return None;
            }
        };
        let (paths, model, mut conn, session) = opened;
        conn.hand_mcp(handle.handed.clone());
        let kept =
            match std::mem::replace(&mut self.sessions[at].life, Life::Asleep(Kept::default())) {
                Life::Asleep(kept) => kept,
                awake @ Life::Awake(_) => {
                    self.sessions[at].life = awake;
                    return self.sessions[at].jobs().cloned();
                }
            };
        let handle = &self.sessions[at];
        let missed = {
            let mut s = state(&handle.state);
            s.resting = false;
            s.missed.take()
        };
        let owner = (paths, model, conn, session, handle.cwd.clone(), Vec::new());
        let woke = (Arc::clone(&handle.state), Some(kept));
        match self.start(owner, woke, Job::Rewoken) {
            Ok((_, awake)) => {
                if let Some(seq) = missed {
                    let _ = awake.jobs.send(Job::Woke(seq));
                }
                let jobs = awake.jobs.clone();
                self.sessions[at].life = Life::Awake(awake);
                self.settle(at);
                Some(jobs)
            }
            Err(message) => {
                self.rpc().error(id, rpc::INTERNAL, &message, None);
                None
            }
        }
    }

    /// 醒着的多过 [`AWAKE`] 个：多出来的里面最久没用、闲着的歇下（第 `keep` 个刚用，不动）。在跑的、有后台任务、子代理的不歇。
    pub(super) fn settle(&mut self, keep: usize) {
        while self.sessions.iter().filter(|h| h.awake()).count() > AWAKE {
            let Some(at) = (self.sessions.iter().enumerate())
                .filter(|(i, h)| *i != keep && h.idle())
                .min_by_key(|(_, h)| h.used)
                .map(|(i, _)| i)
            else {
                return;
            };
            self.sessions[at].rest(&self.ctx.rpc);
        }
    }
}
