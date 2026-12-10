//! 时间线的样子（`resources/timeline.json`、`text/<语言>.json` 的 `summary`，蓝图「时间线」）：工具的分类、转圈、预览几行、
//! 收起那一行的说法、哪几样默认铺开。

use std::collections::HashMap;

use crate::json::{Error, Fields, FromJson, Value};

use super::read::texts;

texts! {
    /// 时间线收起那一行的几种说法。两个的是 `[一个的写法, 几个的写法]`，`{count}` 是几个。
    #[derive(Debug, Clone)]
    pub struct Summary {
        /// 跑过命令：打头的那一格。
        pub ran: [String; 2],
        /// 没跑命令、用过别的工具：打头的那一格。
        pub used: [String; 2],
        /// 只编辑过：打头的那一格。
        pub made: [String; 2],
        /// 编辑。
        pub edits: [String; 2],
        /// 别的工具。
        pub tools: [String; 2],
        /// 思考。
        pub thoughts: [String; 2],
        /// 出错。
        pub errors: [String; 2],
        /// 一轮里来的回报，照 `ReportClass` 的先后：后台命令完成、后台任务完成、回报（Miyu 发版前 check 21）。
        pub reports: [[String; 2]; 3],
        /// 派过子代理：打头的那一格。
        pub spawned: [String; 2],
        /// 给子代理留过言：打头的那一格。
        pub messaged: [String; 2],
        /// 给别的会话留过言：打头、不打头都写这一格（核心 C-5）。
        pub messaged_sessions: [String; 2],
        /// 派子代理（不打头时）。
        pub agents: [String; 2],
        /// 留言（不打头时）。
        pub messages: [String; 2],
        /// 只想过：`{elapsed}` 是想了多久。
        pub thought_for: String,
    }
}

/// 时间线的样子：工具的分类、转圈、预览几行。头自己定的（`13-终端界面.md` 第三节的表：图标、连接行归终端界面）。
#[derive(Debug, Clone)]
pub struct Timeline {
    /// 哪几件工具算哪一类（`command`、`edit`），没写的算工具。图标在 `resources/icons/`（蓝图「图标」）。
    pub kinds: HashMap<String, ToolKind>,
    /// 对象是本机路径的几件工具：标题里的路径文件真在的，点了用系统的打开方式开（蓝图「时间线」第 7a 条）。
    pub path_tools: Vec<String>,
    /// 参数里会话编号叫什么：带着它的一步，对象后面跟「会话 短编号」（蓝图「时间线」第 8 条，核心 C-4 的 `history`）。
    pub session_arg: String,
    /// 转圈的一帧帧。
    pub spinner: Vec<String>,
    /// 转圈一帧多少毫秒。
    pub spinner_ms: u64,
    /// 命令的预览最多几行。
    pub preview_rows: usize,
    /// 思考滚着显示最后几行。
    pub thought_rows: usize,
    /// 步与步之间的连接线，预览行首的竖线也是它。
    pub line: String,
    /// 排着队、还没开始的步，转圈那一格写的（`tui.md`「时间线」第 19 条）。
    pub queued: String,
    /// 限制工具时间线滚动区域：进行中的那一段最多露一步完整思考、完整命令的高度，收起时不放开视口
    /// （蓝图「时间线」第 20 条）。关掉是全部展开、收起时放开一次视口。
    pub limit_live: bool,
    /// 预览放不下时那一行打头的符号。
    pub omitted: String,
    /// 一段做完要不要收成一行（蓝图「时间线」第 18 条）。
    pub fold: bool,
    /// 哪几样默认铺开全文。
    pub expand: Expand,
    /// 点开一步画什么，没写的画结果的原文（蓝图「时间线」第 8 条）。LM-3 删了 LiteMiyu 没有的记忆、知识库那几件，只剩留言。
    pub bodies: HashMap<String, Body>,
}

/// 点开一步画的东西（`timeline.json` 的 `bodies`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    /// 留言（`send_message`）：发给谁（会话的标题、子代理的名字）、完整的消息、附件。
    Message,
}

impl Timeline {
    /// 能配的那几样现在是什么：排版缓存的指纹带它，改了就重排。
    pub fn shape(&self) -> (bool, bool, bool, bool, bool) {
        (
            self.fold,
            self.expand.thought,
            self.expand.command,
            self.expand.edit,
            self.limit_live,
        )
    }
}

/// 一件工具在时间线上算哪一类：数收起那一行、画预览和差异照它。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    /// 执行命令：标题写短标题，下面预览命令。
    Command,
    /// 编辑、写入：标题写加减的行数，点开是差异。
    Edit,
    /// 派子代理：标题写任务编号和描述，点开是交代的活（`prompt`）（2026-09-30 项目主人：原来写结果那一句，点开是它）。
    Agent,
    /// 给子代理留言：画法和别的工具一样，收起那一行单算一类（`Messaged 1 agent`）。
    Message,
}

/// 时间线里哪几样默认铺开全文（`timeline.json` 的 `expand`，蓝图「时间线」第 18 条）。
#[derive(Debug, Clone)]
pub struct Expand {
    /// 思考。
    pub thought: bool,
    /// 执行命令。
    pub command: bool,
    /// 编辑、写入的差异。
    pub edit: bool,
}

/// `bodies` 缺了当空的（原来的 `#[serde(default)]`）；不认得的格不管。
impl FromJson for Timeline {
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct Timeline")?;
        Ok(Timeline {
            kinds: f.take("kinds")?,
            path_tools: f.take("path_tools")?,
            session_arg: f.take("session_arg")?,
            spinner: f.take("spinner")?,
            spinner_ms: f.take("spinner_ms")?,
            preview_rows: f.take("preview_rows")?,
            thought_rows: f.take("thought_rows")?,
            line: f.take("line")?,
            queued: f.take("queued")?,
            limit_live: f.take("limit_live")?,
            omitted: f.take("omitted")?,
            fold: f.take("fold")?,
            expand: f.take("expand")?,
            bodies: f.or_default("bodies")?,
        })
    }
}

/// 原来的 `rename_all = "snake_case"`。
impl FromJson for Body {
    fn from_json(value: Value) -> Result<Self, Error> {
        crate::json::variant(value, &[("message", Body::Message)])
    }
}

/// 原来的 `rename_all = "snake_case"`。
impl FromJson for ToolKind {
    fn from_json(value: Value) -> Result<Self, Error> {
        crate::json::variant(
            value,
            &[
                ("command", ToolKind::Command),
                ("edit", ToolKind::Edit),
                ("agent", ToolKind::Agent),
                ("message", ToolKind::Message),
            ],
        )
    }
}

/// 不认得的格报错（原来的 `deny_unknown_fields`）。
impl FromJson for Expand {
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct Expand")?;
        let expand = Expand {
            thought: f.take("thought")?,
            command: f.take("command")?,
            edit: f.take("edit")?,
        };
        f.deny_unknown()?;
        Ok(expand)
    }
}

#[cfg(test)]
mod tests {}
