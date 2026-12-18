//! 叫醒的一轮的开始、结束（2026-12-04 帮手四十，约定「核心经 ACP 补报的几样」第二节）：后台命令、子代理的回报叫醒会话、核心自己开
//! 一轮时（`woke.rs`），这一轮没有 `session/prompt` 请求，原来应用不知道它开始了、结束了。现在开始、结束各发一条扩展通知
//! `_litemiyu/session/woke`：开始的带轮号和叫醒它的几条回报（终端正文那一行的字，[`lm2_ui::remote::live::cause`]），结束的带同
//! `session/prompt` 回答一样的停下原因。这一轮里又说的一句排在它后面（原来是这里另排的，2026-12-15 变基到主线 f69ef29 时换成主线 CT-9j
//! 的排法，电脑、手机一样）。
//!
//! 只有 Android 的程序编它（`session.rs` 里 `cfg(target_os = "android")`）：电脑上的 ACP、别的编辑器照旧。

use std::sync::{Mutex, PoisonError};

use lm2_core::jobs::What;
use lm2_core::turn::{End, Outcome};
use lm2_ui::json::Value;
use lm2_ui::remote::live::{Cause, cause};

use super::super::rpc::{obj, put};
use super::Owner;

/// 通知的方法名。
pub const METHOD: &str = "_litemiyu/session/woke";

/// 约定的版本：`agentCapabilities._meta.litemiyu.woke`。
const VERSION: u64 = 1;

/// 握手的能力里加上 `_meta.litemiyu.woke`（已经有 `_meta.litemiyu` 的接在里面）。
pub fn declared(capabilities: &mut Value) {
    if capabilities["_meta"]["litemiyu"].is_null() {
        put(capabilities, "_meta", obj([("litemiyu", obj([]))]));
    }
    put(
        &mut capabilities["_meta"]["litemiyu"],
        "woke",
        VERSION.into(),
    );
}

/// 会叫醒她的一条回报：日志的第几行（从 1 数）、任务编号、落了盘的是什么（[`told`]）。
pub type Told = (u64, String, What);

/// 任务表的回调：一条会叫醒她的回报落了盘，记上（会话线程的 [`Owner::reports`]）。
pub fn told(reports: &Mutex<Vec<Told>>, one: Told) {
    reports
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(one);
}

/// 全部停下以前落的（日志的前 `hushed` 行里的）不再算进叫醒的原因（`woke.rs`）。
pub fn forget(reports: &Mutex<Vec<Told>>, hushed: u64) {
    let mut reports = reports.lock().unwrap_or_else(PoisonError::into_inner);
    reports.retain(|r| r.0 > hushed);
}

impl Owner {
    /// 叫醒的一轮开始：这一次运行里最近一次请求（日志的前 `heard` 行）以后落的回报就是叫醒它的，写成终端那一行，报 `started`。
    /// 交回轮号（最早的那一条回报的行号，上一轮收尾以后还有更早的不叫醒的回报的照最早那一条；`seq` 是交来叫醒的那一条）。
    pub(super) fn woke_started(&mut self, seq: u64, heard: u64) -> u64 {
        // 开了新的一轮：以前的撤回恢复不了了（`looping.rs`）。
        self.loop_started();
        let reports =
            std::mem::take(&mut *self.reports.lock().unwrap_or_else(PoisonError::into_inner));
        let fresh: Vec<Told> = reports.into_iter().filter(|r| r.0 > heard).collect();
        let turn = fresh.iter().map(|r| r.0).min().map_or(seq, |m| m.min(seq));
        // 上一轮收尾以后落的不叫醒的回报算进这一轮；落在上一轮里、它没带上的从这一条起（同重放认的轮号，`undo::woke_opened_at`）。
        let log = self.session.log();
        let turn = lm2_ui::remote::undo::woke_opened_at(log, turn.saturating_sub(1) as usize);
        let listed = self.session.jobs().map(|t| t.list()).unwrap_or_default();
        let causes: Vec<Value> = match &self.ctx.usage {
            Some(words) => fresh
                .iter()
                .filter_map(|(at, job, what)| {
                    // 到点交进来的（`looping.rs`）：照落了盘的那一行写；一轮在跑时人敲 `/loop` 开的那一次（`loop/start`）照你说的话，
                    // 不算原因（帮手一百二十一）。
                    if job == lm2_ui::remote::looping::LOOP {
                        return super::looping::cause(self.session.log(), words, *at);
                    }
                    // 别的会话来的话、空了的通知（`peers.rs`）。
                    if let Some(c) = super::peers::cause(words, &self.paths.data, (*at, job, what))
                    {
                        return Some(c);
                    }
                    let one = listed.iter().find(|l| l.job == *job);
                    let one = one.map(|l| (l.title.as_str(), l.took_ms));
                    Some(cause(words, (*at, job, what), one))
                })
                .map(|c: Cause| c.json())
                .collect(),
            None => Vec::new(),
        };
        let params = obj([
            ("sessionId", self.id.as_str().into()),
            ("state", "started".into()),
            ("turn", turn.into()),
            ("causes", causes.into()),
        ]);
        self.ctx.rpc.notify(METHOD, params);
        turn
    }

    /// 叫醒的一轮结束：`ended`，停下的原因同 `session/prompt` 的回答（出错的是 `error`，另带同那个错误的 `message`、`data`）。
    pub(super) fn woke_ended(&self, turn: u64, outcome: &Outcome, cancelled: bool) {
        let stop = match outcome.end {
            _ if cancelled => "cancelled",
            End::Interrupted | End::TimedOut => "cancelled",
            End::MaxSteps => "max_turn_requests",
            End::Completed => "end_turn",
            End::Failed => "error",
        };
        let mut params = obj([
            ("sessionId", self.id.as_str().into()),
            ("state", "ended".into()),
            ("turn", turn.into()),
            ("stopReason", stop.into()),
        ]);
        if stop == "error" {
            let (_, message, data) = self.failed(outcome.failure.as_ref());
            let mut error = obj([("message", message.into())]);
            if let Some(data) = data {
                put(&mut error, "data", data);
            }
            put(&mut params, "error", error);
        }
        self.ctx.rpc.notify(METHOD, params);
    }
}
