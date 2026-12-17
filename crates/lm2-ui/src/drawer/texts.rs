//! 读回的问人了结以后正文里写的字（`resources/tui/text/zh.json` 的 `drawer`，蓝图「确认和提问的抽屉」第 6、7 条；抽屉本身 CT-3b
//! 随 `ask_user` 删了）。

use crate::config::texts;

texts! {
    /// 正文里写的那几句。
    #[derive(Debug, Clone)]
    pub struct Texts {
        /// 旧日志里问过人的确认不允许、没写理由的那一行（要人确认的那一套 2026-12-05 去掉了，RM-1）。
        pub denied: String,
        /// 留下的那一块里没答的那道。
        pub unanswered: String,
        /// 回答了以后正文里那一块的第一行，`{n}`：「你回答了 N 个问题」（`ui/answered_rows.rs`）。
        pub answered_head: String,
        /// 回答那一行，`{answer}`：「→ 答案」，写在问题原文下面（DR-2；`{answer}` 前面那一截也是画的时候认回答的记号）。
        pub answered_line: String,
        /// 补充的话接在那一行后面，`{notes}`。
        pub notes_suffix: String,
        /// 旧日志里问过人的确认不允许并写了理由，`{reason}`。
        pub denied_with: String,
    }
}
