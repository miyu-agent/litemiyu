//! 交给会话线程的事（从 `live.rs` 挪出来：那一份超了 500 行）。

use lm2_core::mpsc;
use std::path::PathBuf;

use lm2_core::setup;

/// `/edit` 编辑过的那一句（RI-1）：字、附的图（存好了的）、收成块的粘贴，同 [`Job::Say`]。
#[derive(Debug, Default)]
pub(in crate::core::engine) struct Edited {
    pub text: String,
    pub images: Vec<lm2_core::drivers::media::Image>,
    pub pasted: Vec<(usize, usize, String)>,
}

/// 交给会话线程的事，照先后办。
pub(in crate::core::engine) enum Job {
    /// 看看有没有排着、还没被听到的话：有就开一轮（说的话引擎线程已经落了盘）。
    Wake,
    /// 说一句话（连同附的图，存好了的）：会话线程落盘（前面有 `!` 命令还没跑的，照先后排在它后面）。
    Say(
        String,
        Vec<lm2_core::drivers::media::Image>,
        Vec<(usize, usize, String)>,
    ),
    /// 人用 `!` 打的一条命令：跑完、落盘，接着交给模型。
    Shell(String),
    /// 全停以后（`/stop`）：这一轮收了尾再交「用了一条命令」，界面照它把留着的排队话放进正文。
    Stop,
    /// 撤掉最近一轮（`/undo`、还没开口就打断的那一轮）。
    Revert,
    /// 改名（`/rename 名字`，空的是去掉标题）。
    Title(String),
    /// 恢复最近一次撤回（`/restore`，阶段 2 块三）。
    Unrevert,
    /// 重做最后一轮（`/redo`、`/edit`：给了的是编辑过的那一句）。
    Redo(Option<Edited>),
    /// 清空上下文（`/clear`）。
    Clear,
    /// 现在就压缩（`/compact`，带着人附的要求）。
    Compact(Option<String>),
    /// 换这个会话的模型（`/model`，阶段 2 块四）：下一轮起用它，日志记一条、`meta.json` 跟着改。
    Configure(Box<setup::Model>),
    /// 配置界面存过了（`Command::Reconfigure`）：照新配置重新解析在用的模型，排在在跑的那一轮后面、在接着说的话前面（同换模型）。
    Reconfigure,
    /// 换这个会话的思考强度（`/effort`）：`None` 回到跟着配置。
    Effort(Option<String>),
    /// 当场换这个会话的预设（`/preset`，2026-11-30）：换成的那一张、是不是回车按的、怎么换（[`crate::core::Switch`]）。
    Preset(Box<lm2_core::presets::Chosen>, bool, crate::core::Switch),
    /// 工作目录（shell 集成，`Command::Workspace`）：和 `meta.json` 记的不一样的跟着改。
    Workspace(PathBuf),
    /// 栅栏（`Command::Barrier`）：办到它时前面交来的都办完了（连同接着开的几轮），回一声。
    Barrier(mpsc::Sender<()>),
    /// 重开的会话最后一轮是有计划地停下的（阶段 3 P5）：接着做完它（不另说一句话）。
    Resume,
}
