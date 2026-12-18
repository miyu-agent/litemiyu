//! 后台任务表那一头（阶段 3 P2，`lm2_core::jobs`）：表写下回报、一批监视的行以后告诉这里，这里推给界面（`job.reported`、
//! `job.lines` 那两种推送），会叫醒她的记进还没被带上的（[`Shared::wakers`]），叫会话线程看一眼：闲着的由它开一轮（同旧程序
//! 内核的 `arrive`），正忙的下一次请求带上，回合结束还没带上的接着开一轮。界面的后台面板读输出、按 `x` 停也经这里。

use lm2_core::jobs::{Jobs, Notice, What};
use lm2_core::mpsc;
use std::sync::Arc;

use super::{Ctx, Job, Live, Shared};
use crate::core::{JobEnd, Push, Update};

/// 表落了盘的经 [`Ctx::notice`] 推给界面，再叫会话线程看一眼。
pub(in crate::core::engine) fn hook(ctx: &Arc<Ctx>, jobs: &Arc<Jobs>, wake: mpsc::Sender<Job>) {
    let weak = Arc::downgrade(ctx);
    jobs.on_notice(Arc::new(move |notice| {
        if let Some(ctx) = weak.upgrade() {
            ctx.notice(notice);
        }
        // 会话线程退出了的没处叫。
        if wake.send(Job::Wake).is_err() {}
    }));
}

impl Ctx {
    /// 一条回报、一批行落了盘：推给界面；会叫醒她的记下。
    ///
    /// 记下和推给界面在同一把锁里，先记后推：界面收到这一条的时候，会话线程一定看得到要叫醒她的那一条。shell 集成里拿着会话
    /// 的进程收到「后台命令结束了」、看着没有要等的了，就过一道栅栏（`shellhook/run/step.rs` 的 `barrier`）；原来先推后记，
    /// 栅栏碰上还没记下的那一下，会话线程办到栅栏时没有要开的一轮，它就停下会话退出，叫醒她的那一轮再也不开（2026-11-27 帮手
    /// 四十六：忙的机器上 `shellhook::stay::a_shell_whose_script_does_not_take_the_signal_is_never_signalled` 整套跑时红过）。
    /// 推还在叫会话线程看一眼之前：界面照旧先知道「结束了」，后看到被叫醒的那一轮。
    pub fn notice(&self, notice: Notice) {
        let push = match notice.what {
            What::Ended {
                reason,
                exit,
                signal,
                ms,
            } => Push::JobEnded(JobEnd {
                job: notice.job,
                reason: reason.to_owned(),
                exit_code: exit,
                signal: signal.and_then(|s| u32::try_from(s).ok()),
                duration_ms: ms,
            }),
            What::Lines { text, lines } => Push::JobLines {
                job: notice.job,
                text,
                lines,
            },
            // 子代理给她留言了（阶段 3 P1）：照别处来的话画。
            What::Message { text, session } => Push::Foreign {
                seq: notice.seq,
                from: session,
                text,
            },
            // 子代理报回来了（阶段 3 P1）。
            What::Agent {
                reason,
                text,
                session,
            } => Push::ChildEnded(crate::core::ChildEnd {
                job: notice.job,
                session,
                reason: reason.to_owned(),
                text,
                at: None,
            }),
            // 子代理又在跑了、又歇着了（SA-1a）：子代理状态行照它。
            What::Running { session, running } => Push::AgentRunning {
                job: notice.job,
                session,
                running,
            },
        };
        let mut shared = self.shared();
        if notice.wakes {
            shared.wakers.push(notice.seq);
        }
        super::push(&self.deliver, push);
    }
}

impl Ctx {
    /// 全停（`/stop`，会话线程办 `Job::Stop` 时）：这个会话还在跑的后台命令、派出去还在跑的子代理，一条条照后台面板里按 `x`
    /// 那样停（[`Jobs::stop`]，人停的：回报写「被人停了」、落盘、推给界面）；停完不叫醒她（全停就是不再往下跑，回报留在日志里，
    /// 下一次请求带上），同 `brake.rs` 的 `stop_now` 清掉会叫醒她的那几条。别的会话的表不碰。交回停了几条。
    pub(in crate::core::engine) fn stop_jobs(&self) -> usize {
        let Some(jobs) = self.jobs.as_ref() else {
            return 0;
        };
        let stopped = stop_running(jobs, |_| (), |()| ());
        self.shared().wakers.clear();
        stopped
    }
}

/// 全停里停任务的那一段（ST-1）：这张表里还在跑的后台命令、子代理（连定着下一次醒来的，CT-4c）一条条照后台面板里按 `x` 那样停（[`Jobs::stop`]，人停的）。
/// 每一条停以前交给 `before` 看一眼，停成了的把看到的交给 `stopped`；交回停了几条。终端 `/stop`（[`Ctx::stop_jobs`]，两个都是
/// 空的，编出来同主线原来那一段）和 Android 上 ACP 的「全部停下」（`lm2` 的 `cli/acp/session/jobs.rs`，照 `before` 分后台命令、
/// 子代理各停了几条，AD-47）共用这一段。
pub(crate) fn stop_running<T>(
    jobs: &Jobs,
    mut before: impl FnMut(&str) -> T,
    mut stopped: impl FnMut(T),
) -> usize {
    // 报了 `scheduled`、还定着下一次醒来的子代理（CT-4c）同在跑的一起停，定时一起取消。
    let ids: Vec<String> = (jobs.running_ids().into_iter())
        .chain(jobs.scheduled_ids())
        .collect();
    ids.iter()
        .filter(|job| {
            let seen = before(job);
            let ok = jobs.stop(job, false).is_ok();
            if ok {
                stopped(seen);
            }
            ok
        })
        .count()
}

/// 这一轮从哪一句开：最早那句还没被听到的话、还没被带上的回报。
pub(in crate::core::engine) fn first_due(shared: &Shared) -> Option<u64> {
    match (shared.unheard.first(), shared.wakers.first()) {
        (Some(&a), Some(&b)) => Some(a.min(b)),
        (a, b) => a.or(b).copied(),
    }
}

impl Live {
    /// 读一条后台命令输出的末尾一截（后台面板展开、正文里结束的那一行点开）：没有这一条的是 `None`。
    pub fn job_output(&self, job: &str) -> Option<String> {
        self.ctx.jobs.as_ref()?.output_tail(job)
    }

    /// 一条后台命令的输出因为一个会话的总量过了上限删掉了（2026-11-28 帮手八十五）。
    pub fn job_cleared(&self, job: &str) -> bool {
        self.ctx.jobs.as_ref().is_some_and(|jobs| jobs.cleared(job))
    }

    /// 人停掉一条（面板里按 `x`）：叫醒她。停不了的交回原因码（界面照它说「已经结束了」）。
    pub fn stop_job(&self, job: &str) -> Option<Update> {
        let jobs = self.ctx.jobs.as_ref()?;
        let reason = match jobs.stop(job, false) {
            Ok(()) => return None,
            Err(lm2_core::jobs::JobError::Ended) => "job_ended",
            Err(lm2_core::jobs::JobError::Unknown) => "unknown_job",
        };
        Some(Update::StopRefused {
            reason: reason.to_owned(),
        })
    }
}
