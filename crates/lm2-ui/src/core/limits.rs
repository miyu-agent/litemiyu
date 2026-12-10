//! 会话的限额：窗口、压缩线。会话照它的模型算好交过来，界面照它画上下文的窗口，不自己照模型名查。

/// 会话的限额。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Limits {
    /// 上下文窗口，token；不知道的是 `None`。
    pub window: Option<u64>,
    /// 到多少 token 自动压缩；不知道的是 `None`。
    pub compaction_line: Option<u64>,
}
