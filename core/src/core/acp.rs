//! 核心对外的唯一事件类型。字段和名字与 ACP 的 `session/update` 一一对应；进程内传借用的引用，
//! 要写成 JSON 是头的事。

use super::log::Usage;
pub use super::fault::class;
pub use super::fault::status;

#[derive(Debug, Clone, Copy)]
pub enum ToolKind {
    Read,
    Execute,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolStatus {
    InProgress,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    EndTurn,
    Cancelled,
    /// 说好的请求次数用完了（[`Core::single_turn`](super::Core::single_turn)）。
    MaxRequests,
}

/// 人说的话（ACP 的 `session/prompt`）。`pasted` 是其中贴进来的几段，各从第几个字节到第几个：头把贴的收成一块显示，退回去时照着
/// 收成原来的样子；第三个数是哪一种，见 [`WORDS`]。`images` 是贴的图，日志里 `images` 那一格方括号里面的原文；每张的名字在话里写成 `[名字]`。`bang` 的不是话，是人自己要运行的
/// 命令（输入框里前面有 `!`，`text` 里没有）：先运行它，输出跟着下一次请求交给模型。
/// `row` 在还给人的时候看：一直在等、没有写过的是 [`UNSENT`]；写在日志第几行（从 1 起），后来知道没有写成；别的（开循环的那一句、当时就没有
/// 写成的）是 0。
#[derive(Default)]
pub struct Said {
    pub text: String,
    pub bang: bool,
    pub row: u32,
    pub pasted: Vec<(usize, usize, u8)>,
    pub images: String,
}

/// 见 [`Said::row`]。
pub const UNSENT: u32 = u32::MAX;

/// [`Said::pasted`] 的一段是什么：长的字；一个文件、一个文件夹的路径（有空白的加引号，见 [`fmt::unquoted`](crate::base::fmt::unquoted)），收成的块上写它的名字。
pub const WORDS: u8 = 0;
pub const FILE: u8 = 1;
pub const FOLDER: u8 = 2;

/// 收一张图的结果，见 `Core::attach`。
pub enum Picture {
    /// 存好了：[`Said::images`] 里的一项，少了开头的 `{"name":"…"`，由头起名。
    Kept(String),
    /// 超出限制，至多多少 MB、边长至多多少像素。
    Big(u32, u32),
    /// 不是图；存不下来。
    Unknown,
    Lost,
}

/// 日志写不进去的回合，[`Update::TurnEnd`] 的 `error`。
pub const NO_LOG: &str = "cannot write the session log; check disk space and directory permissions";
/// 日志一时读不了，或者哪里不对：一会儿再打开，接着读。
pub const NOT_READ: &str = "cannot read the session log";
/// 会话开在别的进程里：可能是一个窗口的后台，可以请它放手（[`super::Core::beg`]）。
pub const ELSEWHERE: &str = "the session is open in another window";
/// 人要的压缩没有压：没有可压的，或者压完不会变短；短得不多的，后面接着百分之几。
pub const NO_FOLD: &str = "nothing to compact";
pub const POOR_FOLD: &str = "not compacted: it would save only ";
/// 没有可清空的（[`super::session::Core::clear`]）。
pub const NO_CONTEXT: &str = "the context is empty";

#[derive(Debug)]
pub enum Update<'a> {
    /// 待送的话、别处交进会话的话（到点的 `schedule_wakeup`）写进日志的那一刻发（空闲时说的、马上受理的那一句不发，
    /// 头自己知道）。会话空闲时由它开的回合，这是头收到的第一条更新。
    UserMessageChunk { text: &'a str },
    AgentMessageChunk { text: &'a str },
    AgentThoughtChunk { text: &'a str },
    /// 第一次见到这个调用时发；`status` 固定 `in_progress`。`raw_input` 是参数原文里已经到了的那一段（多半不是完整的 JSON）。
    ToolCall { id: &'a str, name: &'a str, title: &'a str, kind: ToolKind, raw_input: &'a str },
    /// - 参数还在流式生成：`delta` 是新到的那一段参数原文（**增量**，界面自己接；核心不重发全量）。
    /// - 参数到齐、马上要跑：`title` 是显示名称，`raw_input` 是完整的参数（只发这一次）。
    /// - shell 跑着：`text` 是新读到的一段输出（增量）。
    /// - 结束：`status` 是 `Completed`/`Failed`，`text` 是交给模型的完整结果。
    ToolCallUpdate {
        id: &'a str,
        status: ToolStatus,
        title: Option<&'a str>,
        raw_input: Option<&'a str>,
        delta: Option<&'a str>,
        text: Option<&'a str>,
    },
    UsageUpdate { used: u64, size: u64 },
    /// 前面的历史换成了更短的一份，记在日志第 `line` 行；以前、以后各占多少 token。ACP 的 `compaction_update`，只报压完了。
    Compacted { line: u32, before: u64, after: u64 },
    /// 编号是 `job` 的后台命令有了新输出，或者结束了（`over`）。只报有这回事：输出是多少要画的时候
    /// 才向核心读（`Core::job_output`）。对应 ACP 里那次调用的又一条 `tool_call_update`。
    JobUpdate { job: u32, over: bool },
    // 下面四个在 ACP 里不是 update：TurnEnd 对应 `session/prompt` 的回复，TurnMeta 是每次请求的用量（对方没报的都是 0）、花费和用时，Retry 是这次请求
    // 出错了（`message`）、过 `wait_ms` 毫秒第 `attempt` 次重试（最多 `limit` 次），Unseen 是默认多模态模型没有看成一张图，回合照常往下走。
    TurnEnd { stop: StopReason, error: Option<&'a str> },
    TurnMeta { model: &'a str, ms: u64, usage: Usage, first_ms: u64 },
    Retry { attempt: u32, limit: u32, wait_ms: u64, message: &'a str },
    Unseen { message: &'a str },
    /// 接下来的思考是对方写的摘要，见 [`super::api::Reply::summary`]。在头一段思考前面发一次。
    Summary,
}
