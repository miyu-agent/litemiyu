//! 会话推给界面的一件事（[`Push`]）和它带的几样。
//!
//! 旧程序在这里另有把旧内核的一条事件读成 [`Push`] 的转接（`read`、`resent`、`images`，`push/transient.rs`、`push/replay.rs`）
//! 和它们的测试（10 条）：那是缝下面的东西，不搬，新主干的那一侧直接交 [`Push`]。旧内核的类型
//! 换成 `crate::compat::event` 的替身。

mod compaction;
mod jobs;
mod shell;
mod usage;

use crate::compat::event::{
    ApprovalDecided, ApprovalRequested, QuestionAnswered, QuestionAsked, Said,
};

pub use compaction::Compaction;
pub use jobs::{ChildEnd, JobEnd, JobStart};
pub use shell::ShellRan;
pub use usage::Usage;

use super::Limits;
use super::kinds::{EndReason, ToolStatus};

/// 一次请求出的错（`model.called` 的 `error`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallError {
    /// 分类，例如 `auth`。
    pub class: String,
    /// 原话。
    pub message: String,
    /// HTTP 状态码；没有状态的（连不上、流里报的、内核自己造的）没有。
    pub status: Option<u16>,
    /// 还要等多久才恢复，毫秒（供应商的 retry-after、原话里的 try again in，池全在冷却的是最早恢复的那个）。
    pub retry_after_ms: Option<u64>,
}

/// 一块的种类：增量开头那一条的 `start`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// 回答。
    Text,
    /// 思考。
    Reasoning,
    /// 调一件工具，带着工具名。
    ToolCall(String),
}

/// 确认、提问的一条事件：界面照它开、收抽屉，正文里写结果。读成抽屉的形状在 `drawer/event.rs`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asking {
    /// `question.asked`：她问的几道题。
    Asked(QuestionAsked),
    /// `tool.approval_requested`：要确认的一次调用。
    Approval(ApprovalRequested),
    /// `question.answered`：答了。
    Answered(QuestionAnswered),
    /// `tool.approval_decided`：确认定了。
    Decided(ApprovalDecided),
}

/// 界面关心的一件事。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Push {
    /// 会话起了名字（`session.meta_changed` 的 `title`）；`named`：是人起的（`by` 是人），不是内核自动起的。
    Title {
        /// 名字。
        title: String,
        /// 是人起的。
        named: bool,
    },
    /// 一轮开始了，带着回合编号（那一条 `turn.started` 的序号）和开这一轮的那条消息的序号（`trigger`）。
    TurnStarted(u64, Option<u64>),
    /// 你说的一句落了盘（`message.user`），带着它的序号。
    UserMessage(u64),
    /// 这几句排着队的话退回来了（`message.withdrawn`）：序号。
    Withdrawn(Vec<u64>),
    /// 撤掉了这几轮（`turn.reverted`）：回合编号、这一条的序号。改过的文件内核不改回（Miyu 核心 U-1），日志里没有
    /// `files.restored`，不读。
    Reverted {
        /// 回合编号。
        turns: Vec<u64>,
        /// 这一条的序号。
        seq: u64,
        /// 撤它的那个命令（`cause`）：重做的撤销后面跟着同一个命令重发的话（[`Push::Resent`]）。
        cause: Option<String>,
    },
    /// 一句你说的话是某个命令记的（`message.user` 带 `cause`）：和最近一次撤销是同一个命令的，是重做（`/redo`、`/edit`）重发
    /// 的那句，重做不留撤销说明（Miyu 终端 `core/replay.rs` 的 `undo_events`）。
    Resent(String),
    /// 这几轮恢复了（`turn.unreverted`）：回合编号。
    Unreverted(Vec<u64>),
    /// 用了一条斜杠命令（`command.ran`）：不画；`/stop` 留着的排队话照它放进正文。
    CommandRan,
    /// 上次关窗口时循环还开着、这次重开停了（引擎记的 `command.ran` 的 `loop`，`by` 是内核）：正文里写一行，要再 `/loop`。
    LoopStopped,
    /// tools 目录里多了（`added`）、少了一件工具（CT-4，核心的 `Event::ToolsChanged`）：正文里提一句，点开看是 `path`。不写进日志，
    /// 读回时没有。
    ToolsChanged {
        name: String,
        path: String,
        project: bool,
        added: bool,
    },
    /// 序号是这个的那句话是人用 `!` 打的命令（`message.user` 的 `shell`）：跟在那一句的推送后面。
    ShellAsked(u64),
    /// 人用 `!` 打的命令跑完了（`shell.ran`）。
    ShellRan(ShellRan),
    /// 人用 `!` 打的命令跑着，最近的输出（U-2，瞬时的，不落盘）：序号是 `message` 的那一句下面跟着刷新。原样的字，界面洗过再画。
    ShellLive {
        /// 跑命令的那句话的序号。
        message: u64,
        /// 最近的一截输出（至多 8 kB）。
        text: String,
    },
    /// 这一条是模型说的：哪个端点、哪个模型（事件的 `by`）。
    Model {
        /// 端点，例如 `deepseek`。
        endpoint: String,
        /// 模型名，例如 `deepseek-flash`。
        model: String,
    },
    /// 这一次请求带上了第几条为止（一块开头那一条增量的 `seen`）：排着队的话照它挪进正文。
    Heard(u64),
    /// 一句带斜杠命令的话落了盘（`message.user` 的 `command`）：序号、人打的那一行，照你说的画。
    Said {
        /// 落盘的序号。
        seq: u64,
        /// 说的字。
        text: String,
    },
    /// 循环、定时触发到点交进来的一句（`by: schedule`，LM-41）：正文里画成一行暗色的旁白「循环 · 那句话」，不画成你说的话。
    Woke {
        /// 落盘的序号。
        seq: u64,
        /// 到点交进来的那句话。
        text: String,
        /// 是循环的一次（真），还是 AI 自己定的到点继续（假）。
        looping: bool,
    },
    /// 一句你说的话带着图片（`message.user` 的 `image` 块，LM-28）：序号，和每一张原来在本机的哪儿（会话没记路径的是
    /// `None`：应急模式里贴的）。紧跟在那一句的 [`Push::UserMessage`]、[`Push::Said`] 后面。
    Images {
        /// 那一句落盘的序号。
        seq: u64,
        /// 每一张的路径，照先后。
        files: Vec<Option<String>>,
    },
    /// 补发、读回的你说的一句话里有收成块的粘贴（日志里记着，`lm2_core::record::user_pasted`）：序号，每一块在那一句的字里的
    /// 起止和块上写的字。紧跟在那一句的 [`Push::Said`]、[`Push::Images`] 后面；正文照看着发时那样收成块。
    Pasted {
        /// 那一句落盘的序号。
        seq: u64,
        /// 每一块：起止（字节）、块上写的字，照先后。
        blocks: Vec<(usize, usize, String)>,
    },
    /// 一块开始了。
    BlockStart {
        /// 这一块在这一次请求里的序号。
        index: u64,
        /// 什么块。
        block: Block,
    },
    /// 一块里的一段字。
    Delta {
        /// 哪一块。
        index: u64,
        /// 这一段字。
        text: String,
    },
    /// 一块收全了。
    BlockEnd(u64),
    /// 这一次请求里她调的工具，照先后的调用编号（`message.assistant` 里的 `tool_call` 块）。
    Calls(Vec<String>),
    /// 一件工具的结果。
    ToolResult {
        /// 调用编号。
        call_id: String,
        /// 状态。
        status: ToolStatus,
        /// 结果里的字。
        text: String,
        /// 给人看的那一句。
        said: Option<Said>,
        /// 调用那一刻的显示名：语言到名字（MCP 这类别处来的工具写的；自带的工具没有）。
        display: std::collections::BTreeMap<String, String>,
        /// 给人看的结构化结果（工具交的一个对象，形状由那件工具定，例如 `web_search` 的链接）：点开照它画。
        detail: Option<crate::json::Value>,
    },
    /// 经通道办的一次内层调用（CT-1d，模型在 shell 里跑的 `litemiyu tool …`）：在外层那一步下面照原生工具的样子画一步（CT-5）。
    Inner {
        /// 外层调用的编号；人用 `!` 打的命令里办的是空的。
        call: String,
        /// 人用 `!` 打的那一条命令的序号：`call` 是空的时候照它挂。
        shell: Option<u64>,
        /// 内层调用自己的编号（`<外层>.i<序号>`），跑完那一条照它找回这一步。
        id: String,
        /// 交给模型的工具名（`mcp__服务__工具` 这种，界面照命令里的写法写）。
        name: String,
        /// 参数原文（CT-5 以前的日志里没有，是空的：只写名字）。
        args: String,
        /// 调用时 shell 所在的目录（CT-9d，绝对路径）：补丁里的相对路径照它算。没记的（CT-9d 以前的日志、命令没交的）是空的，
        /// 照会话的工作目录。
        cwd: String,
    },
    /// 那一次内层调用跑完了（CT-5）：同 [`Push::ToolResult`]，外层、`!` 命令照 [`Push::Inner`] 找。
    InnerDone {
        /// 外层调用的编号；`!` 命令里的是空的。
        call: String,
        /// `!` 命令的序号。
        shell: Option<u64>,
        /// 内层调用的编号。
        id: String,
        /// 结果。
        status: ToolStatus,
        /// 结果的字。
        text: String,
        /// 结果那一句。
        said: Option<Said>,
    },
    /// 确认、提问。
    Asking(Asking),
    /// 派出去一个后台任务（工具结果效果里的 `job.started`）：跟在那一步的结果后面。
    JobStarted(JobStart),
    /// 后台命令结束了（`job.reported`）。
    JobEnded(JobEnd),
    /// 监视的后台命令（`shell` 写了 `watch`）出了一批行（`job.lines`）：哪一个、这一批的字、原来几行。
    JobLines {
        /// 任务编号。
        job: String,
        /// 这一批的字。
        text: String,
        /// 原来几行。
        lines: u64,
    },
    /// 子代理报回来了（`child.reported`）。
    ChildEnded(ChildEnd),
    /// 报完了的子代理又在跑了（`running`），或者不欠回报的那一轮跑完、又歇着了（SA-1a，引擎任务表的 `agent_resumed`、
    /// `agent_rested`）：子代理状态行的「运行中」只照它和「派出去了」「报回来了」。切回会话时照任务表补一遍在跑的。
    AgentRunning {
        /// 任务编号。
        job: String,
        /// 子会话。
        session: String,
        /// 在跑。
        running: bool,
    },
    /// 一次请求的用量（`model.called` 的 `usage`，供应商没报的没有这一条）。
    Usage(Usage),
    /// 辅助请求（摘要这类，`model.called` 带 `purpose`）的用量：算进累计，不算上下文、缓存、速度。
    AuxUsage(Usage),
    /// 一次请求花了多少（`model.called` 的 `cost`）：币种、金额；报了用量、模型没价格的是 `None`。紧跟在那一次的用量后面。
    /// 主会话的账照引擎 `Handle::meter` 拿（`engine/forward.rs`），这一条只给子代理的账一笔笔加（`app/meter.rs`）。
    Billed(Option<(String, crate::compat::event::Real)>),
    /// 会话换了模型（`session.policy_changed` 的 `model`，人换的，或者钉着的没了内核退回默认，`replaced` 是原来的）。
    ModelSet {
        /// 现在的引用。
        reference: String,
        /// 内核退回默认时原来的引用。
        replaced: Option<String>,
    },
    /// 会话自己定的思考程度换了（`session.policy_changed` 的 `effort`）：`None` 是回到跟着配置。
    EffortSet(Option<String>),
    /// 会话当中换了预设（2026-11-30，Miyu 的 `session.policy_changed` 的 `preset`）：换成的那一个的名字（自带的是 `full`、`bare`）。
    /// 正文记一行旁白；补发照日志里的那一条交。
    PresetSet(String),
    /// 会话换了模型（瞬时的 `model.changed`）：一轮开始时照配置换的，或者出错换到别的端点。
    ModelChanged {
        /// 端点。
        endpoint: Option<String>,
        /// 模型。
        model: Option<String>,
        /// 换了以后的限额。
        limits: Option<Limits>,
        /// 现在的引用。
        reference: Option<String>,
        /// 用的思考强度。
        effort: Option<String>,
    },
    /// 会话这时的限额（`Handle::limits`，`engine/forward.rs`）：订阅上时交一次（同 Miyu 订阅回应里的 `limits`），以后变了再交。
    /// 引擎只在回合开始头看得到的变了时推 `model.changed`，开会话时就定好的限额不会另推。
    Limits(Limits),
    /// 这一次请求发出去了（`model.called` 带 `request`）。
    Sent {
        /// 看到第几条为止（`seen`）。
        seen: u64,
        /// 前缀和上一次请求比变了（带 `first_difference`），不是只往后接着加。
        changed: bool,
        /// 是压缩的摘要请求。
        summary: bool,
    },
    /// 压缩的几样。
    Compaction(Compaction),
    /// 压完了（`context.compacted`）。
    Compacted {
        /// 是清空。
        clear: bool,
    },
    /// 撤回、恢复、重做以后上下文里现在装了多少（`engine/context.rs`）：不发请求、不报用量，界面照它当场改上下文那一格；累计、
    /// 花费不动。
    Context(u64),
    /// 这一次回答落定时内核截掉了的（`model.called` 的 `cut`，内核 FT-1：模型在回答后面编的「下一轮」）：第几块（同增量的
    /// `index`）、从那一块原文的第几个字节起不要。界面把流式攒的那一块截到这里。
    Cut(Vec<(u64, usize)>),
    /// 出字的速度。
    Speed {
        /// 输出的 token 数。
        output: u64,
        /// 出字花的毫秒数：总用时减去等第一个字的时间。
        ms: u64,
    },
    /// 一次请求出错了。
    CallFailed(CallError),
    /// 一次请求成了。
    CallOk,
    /// 出错了等一会再来（瞬时的 `status` 带 `retry`）。
    Retry {
        /// 第几次。
        attempt: u64,
        /// 最多几次。
        limit: u64,
        /// 出错的分类（`stalled` 的原话前面接人话，Miyu `transcript/failure.rs` 的 `retry_line`）。
        class: String,
        /// 原话。
        message: String,
    },
    /// 一轮结束了。
    TurnEnded(EndReason),
    /// 别的会话发来的话（`message.user`，`by` 是会话，设计第五节第 8 条）：序号、哪个会话（整个编号）、说的字。
    Foreign {
        /// 落盘的序号。
        seq: u64,
        /// 发话的会话。
        from: String,
        /// 说的字。
        text: String,
    },
    /// 订了「空了告诉我」的会话空下来了、等作废了、没了、没开着（`peer.idle`）。
    PeerIdle {
        /// 等的是哪个会话（整个编号）。
        session: String,
        /// 为什么来：`idle`、`expired`、`gone`、`closed`，新版本才有的原样。
        reason: String,
        /// `idle` 的才有：它最近那一轮最后一句回复的第一行。
        status: Option<String>,
    },
    /// 补发来的事件的时刻（`replay.rs`）：正文照它算用时、写时刻；`None` 是补完了，回到照现在。
    Clock(Option<crate::time::Timestamp>),
}
