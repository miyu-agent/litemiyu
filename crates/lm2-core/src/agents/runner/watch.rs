//! 看着子代理跑的那一头（只在 Android 上，`runner.rs` 的 [`super::Spawner`] 照它报）。

use std::sync::Arc;

use crate::store::Log;
use crate::turn;

impl super::Spawner {
    /// 它派的子代理每一轮的开始、回合交出的事、结束都交给 `watch`（只在 Android 上）；子代理再派的（孙辈）交给同一个
    /// （2026-12-06 帮手九十八，`runner.rs` 的 `run` 里照这个备）。从 `runner.rs` 挪过来（2026-12-09 帮手一百三十六：主线 XM-1 以后那个文件过了 500 行）。
    #[must_use]
    pub fn watched(mut self, watch: Arc<dyn Watch>) -> super::Spawner {
        self.watch = Some(watch);
        self
    }

    /// 子代理再派的（孙辈）交给看着它的同一个；没人看着的照原样。
    pub(super) fn watched_as(self, watch: Option<&Arc<dyn Watch>>) -> super::Spawner {
        match watch {
            Some(w) => self.watched(Arc::clone(w)),
            None => self,
        }
    }
}

/// 有人看着就告诉它这一轮开始了（`runner.rs` 的 `run` 里调；同下面的 [`event`]，挪过来是因为主线 CI-4 以后那个文件又过了 500 行）。
pub(super) fn began(watch: Option<&Arc<dyn Watch>>, kid: &Kid<'_>) {
    if let Some(w) = watch {
        w.began(kid);
    }
}

/// 有人看着就把回合交出的一件事交给它。
pub(super) fn event(watch: Option<&Arc<dyn Watch>>, kid: &Kid<'_>, e: &turn::Event<'_>) {
    if let Some(w) = watch {
        w.event(kid, e);
    }
}

/// 看着子代理跑的那一头（2026-12-04 帮手六十，只在 Android 上）：手机应用经 ACP 看子代理在做什么、切进去看它的对话，照终端的
/// 子会话推给界面的那一套（全屏界面的子会话在界面自己的会话线程上，事件经 `relay` 交给界面）。都在子代理的线程上调，调的时候
/// 子会话正跑着回合（日志能读，别的拿不到）。
pub trait Watch: Send + Sync {
    /// 一轮开始了（交代、留言、回报已经写进它的日志）。
    fn began(&self, kid: &Kid<'_>);
    /// 回合交出的一件事。
    fn event(&self, kid: &Kid<'_>, e: &turn::Event<'_>);
    /// 一轮结束了（回答、结果都写进了日志）。
    fn ended(&self, kid: &Kid<'_>);
    /// 人说话叫起来的那一轮完了，任务表里它回到了报完了（2026-12-07 帮手一百二十一，`control.rs`）：列表跟着报。
    fn rested(&self, kid: &Kid<'_>);
    /// 它的任务表落了盘一条（它派的后台命令、子代理结束了……；`job` 是它自己的任务编号）：父会话的列表连孙辈一起报
    /// （2026-12-06 帮手九十八）。在落盘的那条线程上调。
    fn noticed(&self, job: &str, notice: &crate::jobs::Notice);
}

/// [`Watch`] 看的是哪一个：父会话的任务编号、它自己的会话编号、它开着的日志、工作目录、它自己的任务表（它派的后台命令、
/// 子代理记在这里）。
pub struct Kid<'a> {
    pub job: &'a str,
    pub session: &'a str,
    pub log: &'a Arc<Log>,
    pub cwd: &'a std::path::Path,
    pub jobs: &'a Arc<crate::jobs::Jobs>,
}
