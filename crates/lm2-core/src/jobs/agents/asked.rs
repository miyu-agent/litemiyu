//! 子代理留言等回复（CT-3，2026-12-14 项目主人定）：子代理给父会话留了言、还没等到回复的，这一轮结束照 `waiting` 报。子代理
//! 定了下一次醒来的照 `scheduled` 报（CT-4c），表里认它的几样也在这里。从 `agents.rs` 挪出来：那一份超了 500 行。

use super::super::{Entry, Jobs};

impl Jobs {
    /// 子代理 `job` 给这个会话留过言、还没等到回复（CT-3，项目主人 12-14 定）：交回真，记号去掉。子代理那一轮结束时照它报
    /// `waiting`、接着欠着回报（[`crate::agents::Duty::asked`]）。
    pub fn agent_asked(&self, job: &str) -> bool {
        let mut state = self.state();
        let at = state.asked.iter().position(|j| j == job);
        at.map(|i| state.asked.remove(i)).is_some()
    }

    /// 这个会话给子代理 `job` 回了话：它留言等的回复到了，去掉 [`Jobs::agent_asked`] 的记号。
    pub fn agent_answered(&self, job: &str) {
        self.state().asked.retain(|j| j != job);
    }

    /// 子代理 `job` 最近一份回报是 `scheduled`（CT-4c）：报过了、闲着，定着下一次自己醒来。
    pub fn agent_scheduled(&self, job: &str) -> bool {
        self.state()
            .entries
            .iter()
            .find(|e| e.id == job)
            .is_some_and(|e| matches!(e.ended, Some(("scheduled", _))))
    }

    /// 最近一份回报是 `scheduled` 的子代理有几个（CT-4c）：`ask` 照它接着等最后那一份回报（到点它自己接着做，不用父会话发话）。
    pub fn agents_scheduled(&self) -> usize {
        self.scheduled_ids().len()
    }

    /// 最近一份回报是 `scheduled` 的子代理的编号（CT-4c）：全停（`/stop`）时同在跑的一起停，定时一起取消。
    pub fn scheduled_ids(&self) -> Vec<String> {
        self.state()
            .entries
            .iter()
            .filter(|e| scheduled(e))
            .map(|e| e.id.clone())
            .collect()
    }
}

/// 子代理最近一份回报是 `scheduled`（CT-4c）：报过了，还定着下一次醒来，停它的照在跑的停。
pub(in crate::jobs) fn scheduled(entry: &Entry) -> bool {
    entry.agent.is_some() && matches!(entry.ended, Some(("scheduled", _)))
}
