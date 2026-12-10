//! 后台任务表的查、停（阶段 3 P2）：`jobs` 工具和后台面板经这里列、读、停；撤掉一轮停它派的；会话停下时有计划地停下。

use crate::mpsc;
use std::time::{Duration, Instant};

use super::{Entry, Jobs, RECENT, STOP_WAIT, Why, locked, render, run};

/// 等一条结束时（[`Jobs::wait_end`]）隔多久看一眼打断了没有。
const STOP_EVERY: Duration = Duration::from_millis(20);

/// 读不了、停不了。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobError {
    /// 这个会话没有这个任务。
    Unknown,
    /// 已经结束了。
    Ended,
}

/// 列出来的一个任务（`jobs list`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub job: String,
    /// `command`、`agent`（阶段 3 P1）。
    pub what: &'static str,
    pub title: String,
    /// 结束了的原因；还在跑的是 `None`。
    pub ended: Option<&'static str>,
    pub took_ms: u64,
}

impl Jobs {
    /// 停一个：人停的（`by_model` 假，叫醒她）、她用 `jobs` 停的（不叫醒）。等它收好尾（回报落了盘）才交回。
    pub fn stop(&self, job: &str, by_model: bool) -> Result<(), JobError> {
        let control = {
            let state = self.state();
            let entry = state
                .entries
                .iter()
                .find(|e| e.id == job)
                .ok_or(JobError::Unknown)?;
            if entry.agent.is_some() {
                drop(state);
                return self.stop_agent(job, "stopped", by_model);
            }
            entry.control.clone().ok_or(JobError::Ended)?
        };
        let (done, wait) = mpsc::channel();
        if control
            .send(run::Ctl::Stop(Why::Stopped { by_model }, Some(done)))
            .is_err()
        {
            return Err(JobError::Ended);
        }
        // 等的线程收完尾回一声；它刚好自己退出了的，回报已经是退出的那一条，照样算停了。
        let _ = wait.recv_timeout(STOP_WAIT);
        Ok(())
    }

    /// 撤掉日志第 `from` 到 `to` 行（半开）那一轮：在它里面派出去、还在跑的停掉（`undone`，不叫醒她，回报不进请求），交回停了
    /// 几条（同旧程序施工 7-8）。
    pub fn undo(&self, from: usize, to: usize) -> usize {
        let controls: Vec<mpsc::Sender<run::Ctl>> = {
            let mut state = self.state();
            state
                .entries
                .iter_mut()
                .filter(|e| e.line.is_some_and(|l| (from..to).contains(&l)))
                .filter_map(|e| {
                    e.hidden = true;
                    e.control.clone()
                })
                .collect()
        };
        for control in &controls {
            let (done, wait) = mpsc::channel();
            if control
                .send(run::Ctl::Stop(Why::Undone, Some(done)))
                .is_ok()
            {
                let _ = wait.recv_timeout(STOP_WAIT);
            }
        }
        controls.len()
    }

    /// 撤掉日志第 `from` 到 `to` 行那一轮时还在跑的子代理有几个（阶段 3 P1：撤销的提示照它数，[`Jobs::undo_agents`] 撤完了再停）。
    pub fn agents_in(&self, from: usize, to: usize) -> usize {
        self.undone_agents(from, to).len()
    }

    /// 停掉那一轮派出去、还在跑的子代理（`undone`，不叫醒她，回报不进请求）：同旧程序，撤销落了盘以后再停，交回停了几个。
    pub fn undo_agents(&self, from: usize, to: usize) -> usize {
        self.undone_agents(from, to)
            .iter()
            .filter(|job| self.stop_agent(job, "undone", false).is_ok())
            .count()
    }

    fn undone_agents(&self, from: usize, to: usize) -> Vec<String> {
        self.state()
            .entries
            .iter()
            .filter(|e| e.agent.is_some() && e.ended.is_none())
            .filter(|e| e.line.is_some_and(|l| (from..to).contains(&l)))
            .map(|e| e.id.clone())
            .collect()
    }

    /// 派过子代理（报完了、停了的也算）：派它的会话歇不下（2026-11-28 帮手七十五：歇下时表跟着关，它们就叫不着了）。
    pub fn has_agents(&self) -> bool {
        self.state().entries.iter().any(|e| e.agent.is_some())
    }

    /// 有计划地停下：不再收新的，在跑的各记一条 `restarted`（不叫醒）、整组杀掉。交回停了几条。
    pub fn close(&self) -> usize {
        self.close_by(Instant::now() + STOP_WAIT)
    }

    /// 同 [`Jobs::close`]，等在跑的收好尾最多等到 `deadline`（[`super::stop_all`] 几张表共用一个期限）。已经停下过的表不再停、
    /// 不再等（界面那一头收过的，程序退出前兜底的那一遍不等第二回）。
    pub(super) fn close_by(&self, deadline: Instant) -> usize {
        if self.state().closed {
            return 0;
        }
        // 子代理（阶段 3 P1）：停下子会话，各记一条不叫醒的 `aborted`（同旧程序重开父会话时补的那一份）。
        let agents: Vec<String> = {
            let mut state = self.state();
            state.closed = true;
            state
                .entries
                .iter()
                .filter(|e| e.agent.is_some() && e.ended.is_none())
                .map(|e| e.id.clone())
                .collect()
        };
        let stopped = agents
            .iter()
            .filter(|job| self.stop_agent(job, "aborted", true).is_ok())
            .count();
        // 报完了、闲着的子会话也停下（线程退出、放开锁），不再记什么。
        let idle: Vec<std::sync::Arc<super::AgentLink>> = self
            .state()
            .entries
            .iter()
            .filter(|e| !agents.contains(&e.id))
            .filter_map(|e| e.agent.clone())
            .collect();
        for link in idle {
            (link.stop)();
        }
        let controls: Vec<mpsc::Sender<run::Ctl>> = {
            let mut state = self.state();
            state.closed = true;
            state
                .entries
                .iter()
                .filter_map(|e| e.control.clone())
                .collect()
        };
        let mut waits = Vec::new();
        for control in &controls {
            let (done, wait) = mpsc::channel();
            if control
                .send(run::Ctl::Stop(Why::Restarted, Some(done)))
                .is_ok()
            {
                waits.push(wait);
            }
        }
        for wait in waits {
            let _ = wait.recv_timeout(deadline.saturating_duration_since(Instant::now()));
        }
        // 结果没落盘就停下的（写不进去了）：扣着的也写下，不丢回报。
        let held = std::mem::take(&mut self.state().held);
        for (_, record, notice) in held {
            self.deliver(&record, notice);
        }
        controls.len() + stopped
    }

    /// 还在跑的有几条：记了结束、回报还没交出去的照在跑算（这时看到 0 的，回报都已经扣下或者交给会话那一头了）。
    pub fn running(&self) -> usize {
        let state = self.state();
        state.entries.iter().filter(|e| e.ended.is_none()).count() + state.reporting
    }

    /// 还在跑的编号。
    pub fn running_ids(&self) -> Vec<String> {
        self.state()
            .entries
            .iter()
            .filter(|e| e.ended.is_none())
            .map(|e| e.id.clone())
            .collect()
    }

    /// 列出来的（`jobs list`）：还在跑的全部，和最近结束的 [`RECENT`] 个，照编号排。
    pub fn list(&self) -> Vec<Listed> {
        let state = self.state();
        let now = Instant::now();
        let mut ended: Vec<&Entry> = state.entries.iter().filter(|e| e.ended.is_some()).collect();
        ended.sort_by_key(|e| e.started + e.ended.map_or(Duration::ZERO, |(_, t)| t));
        let recent: Vec<&str> = ended
            .iter()
            .rev()
            .take(RECENT)
            .map(|e| e.id.as_str())
            .collect();
        let mut listed: Vec<Listed> = state
            .entries
            .iter()
            .filter(|e| e.ended.is_none() || recent.contains(&e.id.as_str()))
            .map(|e| Listed {
                job: e.id.clone(),
                what: what(e),
                title: e.title.clone(),
                ended: e.ended.map(|(r, _)| r),
                took_ms: e
                    .ended
                    .map_or_else(|| now.duration_since(e.started), |(_, t)| t)
                    .as_millis() as u64,
            })
            .collect();
        listed.sort_by(|a, b| render::job_order(&a.job, &b.job));
        listed
    }

    /// 等 `job` 结束（2026-11-28 帮手六十九，`jobs output` 的 `wait`）：结束了、回报交出去了当场交回真（等它的线程记结束、交回报时叫醒这里，
    /// [`Jobs::settled`]，不轮询它）；到了 `until`、`stop` 交回真（人按了 Esc、Ctrl+C）的交回假。没有这一条的、已经结束了的当场交回真。
    /// 等的时候隔 [`STOP_EVERY`] 看一眼 `stop`（同前台命令看打断）：只在一轮里调，闲着时不会有这一下。
    pub fn wait_end(&self, job: &str, until: Instant, stop: &dyn Fn() -> bool) -> bool {
        let mut state = self.state();
        loop {
            // 结束了、回报也交出去了（表里记着交回报的 `reporting` 是 0）才算：回报先进日志，下一次请求带上它，答完了不会再被它叫醒。
            if state.reporting == 0
                && state
                    .entries
                    .iter()
                    .find(|e| e.id == job)
                    .is_none_or(|e| e.ended.is_some())
            {
                return true;
            }
            let now = Instant::now();
            if now >= until || stop() {
                return false;
            }
            let slice = until.saturating_duration_since(now).min(STOP_EVERY);
            state = self
                .settled
                .wait_timeout(state, slice)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }

    /// 一个任务在不在、还在不在跑：没有的 `None`。
    pub fn known(&self, job: &str) -> Option<bool> {
        self.state()
            .entries
            .iter()
            .find(|e| e.id == job)
            .map(|e| e.ended.is_none())
    }

    /// 一条后台命令输出的末尾一截（后台面板）：没有这一条、读不了的是 `None`。
    pub fn output_tail(&self, job: &str) -> Option<String> {
        self.known(job)?;
        run::tail_bytes(&self.output_place(job))
    }

    /// 一个任务的标题（派它时的 `description`）。
    pub fn title(&self, job: &str) -> Option<String> {
        self.state()
            .entries
            .iter()
            .find(|e| e.id == job)
            .map(|e| e.title.clone())
    }
}

/// 写在 `jobs list` 那一行里的种类（同旧程序 `JobKind`）。
fn what(entry: &Entry) -> &'static str {
    match entry.agent.is_some() || entry.was_agent.is_some() {
        true => "agent",
        false => "command",
    }
}

/// 表放下了（会话关了）：还在跑的整组杀掉（不记回报；有计划地停下的已经 [`Jobs::close`] 过了）。
impl Drop for Jobs {
    fn drop(&mut self) {
        let state = locked(&self.state);
        for control in state.entries.iter().filter_map(|e| e.control.as_ref()) {
            let _ = control.send(run::Ctl::Drop);
        }
    }
}
