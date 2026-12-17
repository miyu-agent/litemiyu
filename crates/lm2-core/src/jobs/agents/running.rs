//! 子代理在不在跑（SA-1a，2026-12-09 项目主人报：人在报完的子会话里说话、回主会话，子代理状态行再也收不起来）：报完了的子代理
//! 又在跑了（父会话留言叫醒、人切进去说话）、不欠回报的那一轮跑完又歇着了，表里照它算，各告诉会话那一头一次
//! （[`What::Running`]，不落盘、不叫醒父会话）。全屏界面的子代理状态行只照它和「派出去了」「报回来了」算「运行中」。

use super::super::{Jobs, Notice, What};
use super::agent_session;

impl Jobs {
    /// 子代理又干活了（父会话发话叫醒了它，阶段 3 P3；人切进去说话、它开了一轮，SA-1a）：表里照在跑算，告诉会话那一头
    /// （[`What::Running`]）。停了的不算（报回来过的 `done`、`waiting`、`scheduled`、`aborted` 才算）。
    pub fn agent_resumed(&self, job: &str) {
        let session = {
            let mut state = self.state();
            match state.entries.iter_mut().find(|e| e.id == job) {
                Some(entry) if matches!(entry.ended, Some((r, _)) if super::reported(r)) => {
                    entry.ended = None;
                    agent_session(entry)
                }
                _ => return,
            }
        };
        self.running_notice(job, session, true);
        self.recount();
    }

    /// 子代理不欠回报的那一轮跑完了（人切进去说话开的，SA-1a）：表里照报完了算（`done`，用时照现在），告诉会话那一头。
    /// 欠着回报的不走这里（照 [`Jobs::agent_reported`] 报）；已经结束了的不管。
    pub fn agent_rested(&self, job: &str) {
        let session = {
            let mut state = self.state();
            match state.entries.iter_mut().find(|e| e.id == job) {
                Some(entry) if entry.agent.is_some() && entry.ended.is_none() => {
                    entry.ended = Some(("done", entry.started.elapsed()));
                    agent_session(entry)
                }
                _ => return,
            }
        };
        self.running_notice(job, session, false);
        self.recount();
    }

    /// 告诉会话那一头子代理 `job` 在不在跑（不落盘）。
    fn running_notice(&self, job: &str, session: String, running: bool) {
        let notify = super::super::locked(&self.notify).clone();
        if let Some(notify) = notify {
            notify(Notice {
                seq: 0,
                job: job.to_owned(),
                wakes: false,
                what: What::Running { session, running },
            });
        }
    }

    /// 表里的子代理（以前的运行里派的也算）：编号、子会话、在不在跑。界面切回会话时照它补子代理状态行（SA-1a）。
    pub fn agents_now(&self) -> Vec<(String, String, bool)> {
        self.state()
            .entries
            .iter()
            .filter_map(|e| {
                let session = match (&e.agent, &e.was_agent) {
                    (Some(link), _) => link.session.clone(),
                    (None, Some(session)) => session.clone(),
                    (None, None) => return None,
                };
                Some((e.id.clone(), session, e.ended.is_none()))
            })
            .collect()
    }
}
