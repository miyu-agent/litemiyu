//! 后台任务的几种事件（Miyu 终端 `core/push/jobs.rs`，蓝图 `tui.md`「后台命令、子代理和侧边栏」）：工具结果 `effects` 里的
//! `job.started`，`job.reported`、`child.reported`。这里只留界面要的形状，读事件的那一层在缝下面。

/// 派出去一个任务（`job.started`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobStart {
    /// 派它的那一步的调用编号：后台命令照那一步 `shell` 的参数写命令。
    pub call_id: String,
    /// 任务编号，`j2`、`j2.1` 这样的。
    pub job: String,
    /// 是子代理；不是的是后台命令。
    pub agent: bool,
    /// 调用时写的 `description`。
    pub title: String,
    /// 子代理的会话；后台命令没有。
    pub session: Option<String>,
    /// fork 出来的子代理（LM-18，照 Miyu 终端 `core/push/jobs.rs`）：子代理状态行名字前面画分叉记号。
    pub fork: bool,
    /// 派出去的那一刻（毫秒）：读回日志的照记着的（SA-1a，切回来、重开读秒接着原来的）；当场派的没有，照收到的时刻。
    pub at: Option<u64>,
}

/// 后台命令结束了（`job.reported`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobEnd {
    /// 任务编号。
    pub job: String,
    /// 为什么结束：`exited`、`stopped`、`undone`、`restarted`、`aborted`、`timed_out`、`too_large`、`too_chatty`。
    pub reason: String,
    /// 退出码；被信号杀掉的没有。
    pub exit_code: Option<i32>,
    /// 杀掉它的信号。
    pub signal: Option<u32>,
    /// 跑了多久，毫秒；没有的照收到的时刻算。
    pub duration_ms: Option<u64>,
}

/// 子代理报回来了（`child.reported`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildEnd {
    /// 任务编号。
    pub job: String,
    /// 子会话。
    pub session: String,
    /// 为什么报：`done`、`stopped`、`undone`、`aborted`。
    pub reason: String,
    /// 它交回来的回答。
    pub text: String,
    /// 报回来的那一刻（毫秒）：读回日志的照记着的（SA-1a）；当场报的没有，照收到的时刻。
    pub at: Option<u64>,
}
