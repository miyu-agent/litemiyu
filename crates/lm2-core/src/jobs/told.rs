//! 别处来的一条交给会话那一头，同后台任务的回报一条路（2026-12-04 帮手六十五，AD-54，只在 Android 的程序和本机的测试里编）：ACP
//! 的会话在 Android 上起等收件目录的线程（`lm2 cli/acp/session/peers.rs`），读到别的会话发来的话、「空了」的通知照终端落盘以后，
//! 照回报那样告诉会话那一头（[`Jobs::on_notice`]：闲着的开一轮，在跑的下一次请求带上）。

use super::{Jobs, Notice};

/// 停命令时连另开了会话的子孙一起停（AD-55）。
#[path = "tree.rs"]
pub(super) mod tree;

impl Jobs {
    /// 把 `record` 写进这个会话的日志，照 `notice`（`seq` 由这里填）告诉会话那一头。
    pub fn tell(&self, record: &[u8], notice: Notice) {
        self.deliver(record, notice);
    }
}

/// 人往子代理的对话里说话（只在 Android 上，2026-12-07 帮手一百二十一，`agents/runner/control.rs`）：报完了的子代理因此又跑起来时
/// 照在跑算，那一轮完了、不欠父会话回报的回到原来的结束（原来没有这一步，任务表里一直算它在跑，它上一级等它的回报也一直等）。
impl Jobs {
    /// 报完了（`done`、`aborted`）的子代理 `job` 照在跑算（同 [`Jobs::agent_resumed`]），交回原来的结束；别的是 `None`。
    pub fn agent_heard(&self, job: &str) -> Option<(&'static str, std::time::Duration)> {
        let mut state = self.state();
        let entry = state.entries.iter_mut().find(|e| e.id == job)?;
        match entry.ended {
            Some(("done" | "aborted", _)) => entry.ended.take(),
            _ => None,
        }
    }

    /// 人说的那一轮完了：还照在跑算的 `job` 回到原来的结束 `was`（这时停了的、又交了回报的不动）。
    pub fn agent_restored(&self, job: &str, was: (&'static str, std::time::Duration)) {
        let mut state = self.state();
        if let Some(entry) = state.entries.iter_mut().find(|e| e.id == job)
            && entry.ended.is_none()
        {
            entry.ended = Some(was);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Notice, What};
    use std::sync::{Arc, Mutex};

    /// 落了盘、交给回调的 `seq` 是写进的那一行（从 1 数），中文、表情原样。
    #[test]
    fn a_told_record_lands_and_is_noticed() {
        let dir = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/jobs-told"
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let session = crate::store::create(&dir, "s1", &dir, "p/m").expect("建得了");
        let log = Arc::clone(session.log());
        let jobs = super::super::Jobs::new(Arc::clone(&log), session.dir(), None, None);
        let got = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&got);
        jobs.on_notice(Arc::new(move |n| seen.lock().expect("锁得上").push(n)));
        let what = What::Message {
            text: "你好😀".into(),
            session: "abc".into(),
        };
        let notice = Notice {
            seq: 0,
            job: String::new(),
            wakes: true,
            what: what.clone(),
        };
        jobs.tell(
            b"{\"k\":\"user\",\"text\":\"\xe4\xbd\xa0\xe5\xa5\xbd\"}\n",
            notice,
        );
        let got = got.lock().expect("锁得上");
        assert_eq!(got.len(), 1);
        assert_eq!(
            (got[0].seq, got[0].wakes, &got[0].what),
            (log.len() as u64, true, &what)
        );
    }

    /// 人往报完了的子代理说话（帮手一百二十一）：说的那一轮里照在跑算（`agents_running` 算它），完了回到原来的结束、用时不变；
    /// 在跑的、停了的不管。
    #[test]
    fn a_reported_agent_talked_to_runs_then_rests_as_it_was() {
        let dir = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/jobs-told-heard"
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let session = crate::store::create(&dir, "s1", &dir, "p/m").expect("建得了");
        let jobs = super::super::Jobs::new(Arc::clone(session.log()), session.dir(), None, None);
        let link = || super::super::AgentLink {
            session: "kid🧒".into(),
            log: Box::new(|| None),
            stop: Box::new(|| {}),
            tell: Box::new(|_| true),
            pulse: Arc::default(),
        };
        jobs.add_agent("j1", "聊天🗨️", "c1", link());
        assert_eq!(jobs.agent_heard("j1"), None, "在跑的不管");
        let report = crate::jobs::Report {
            reason: "done",
            text: "答完了✅".into(),
            ..Default::default()
        };
        jobs.agent_reported("j1", &report);
        let ended = |jobs: &super::super::Jobs| {
            jobs.list()
                .into_iter()
                .find(|l| l.job == "j1")
                .and_then(|l| l.ended)
        };
        assert_eq!(ended(&jobs), Some("done"));
        let was = jobs.agent_heard("j1").expect("报完了的照在跑算");
        assert_eq!((ended(&jobs), jobs.agents_running()), (None, 1));
        assert_eq!(jobs.agent_heard("j1"), None, "已经在跑了");
        jobs.agent_restored("j1", was);
        assert_eq!((ended(&jobs), jobs.agents_running()), (Some("done"), 0));
        assert_eq!(
            jobs.list()
                .into_iter()
                .find(|l| l.job == "j1")
                .map(|l| l.took_ms),
            Some(was.1.as_millis() as u64)
        );
        // 说的那一轮里被停了的：不改回去。
        let was = jobs.agent_heard("j1").expect("又照在跑算");
        jobs.stop("j1", false).expect("停得了");
        jobs.agent_restored("j1", was);
        assert_eq!(ended(&jobs), Some("stopped"));
    }
}
