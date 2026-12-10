//! 抽屉上的字（`resources/text/zh.json` 的 `drawer`，蓝图「确认和提问的抽屉」）。

use crate::config::texts;

texts! {
    /// 抽屉上的字和记号。
    #[derive(Debug, Clone)]
    pub struct Texts {
        /// 抽屉第一行「谁在问」里子代理的写法，`{name}` 是它的名字（主会话问的不写这一行）。
        pub agent: String,
        /// 抽屉第一行「谁在问」，`{who}`。
        pub asking: String,
        /// 选项预览面板第一行。
        pub preview: String,
        /// 答过的标签后面接的。
        pub answered_tab: String,
        /// 最后一个标签：「确认」页。
        pub review_tab: String,
        /// 选中的那一项行首。
        pub pointer: String,
        /// 能多选的：没勾、勾上。
        pub unchecked: String,
        /// 见 `unchecked`。
        pub checked: String,
        /// 提问的最后一项。
        pub other: String,
        /// 能多选的再往下一行：交这一道。
        pub submit: String,
        /// 补充那一行打头的。
        pub notes_label: String,
        /// 旧日志里问过人的确认不允许、没写理由的那一行（要人确认的那一套 2026-12-05 去掉了，RM-1）。
        pub denied: String,
        /// 预览能滚时按键提示里多的那一项。
        pub keys_scroll_preview: String,
        /// 预览放不下时「预览」后面写的：下面还有几行，`{n}`。
        pub preview_below: String,
        /// 「确认」页、留下的引用块里没答的那道。
        pub unanswered: String,
        /// 按键提示：提问单选、提问多选、「确认」页、编辑时；几道题时提问的后面再接 `keys_tabs`。
        pub keys: String,
        /// 见 `keys`。
        pub keys_multi: String,
        /// 见 `keys`。
        pub keys_review: String,
        /// 见 `keys`。
        pub keys_edit: String,
        /// 见 `keys`。
        pub keys_tabs: String,
        /// 回答了以后正文里那一块的第一行，`{n}`：「你回答了 N 个问题」（`ui/answered_rows.rs`）。
        pub answered_head: String,
        /// 回答那一行，`{answer}`：「→ 答案」，写在问题原文下面（DR-2；`{answer}` 前面那一截也是画的时候认回答的记号）。
        pub answered_line: String,
        /// 补充的话接在那一行后面，`{notes}`。
        pub notes_suffix: String,
        /// 按过一下 `Esc` 以后，按键提示那一行换成的。
        pub cancel_hint: String,
        /// 旧日志里问过人的确认不允许并写了理由，`{reason}`。
        pub denied_with: String,
    }
}
