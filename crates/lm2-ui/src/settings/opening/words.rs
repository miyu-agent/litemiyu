//! 开头的完成那一屏、最下面一行按键提示的字（从 `settings/opening.rs` 挪出来，500 行的门禁，2026-11-30 帮手一百零五）。

use crate::config::texts;

texts! {
    /// 完成那一屏的字。
    #[derive(Debug, Clone)]
    pub struct DoneTexts {
        /// 标题。
        pub title: String,
        /// 「模型 {model} · 预设 {preset}」：值是空的那一段整段不写（Miyu `summary_line`）。
        pub summary: String,
        /// 按 Enter 开始对话。
        pub start: String,
    }
}

texts! {
    /// 最下面一行的按键提示（Miyu `oobe.keys`）。
    #[derive(Debug, Clone)]
    pub struct KeyTexts {
        /// 搜模型时。
        pub searching: String,
        /// 编辑一格时。
        pub editing: String,
        /// 停在「测试连接」。
        pub test: String,
        /// 停在「仍然保存」。
        pub anyway: String,
        /// 选一行的几屏。
        pub pick: String,
        /// 填的那一屏。
        pub form: String,
        /// 停在接口那一格。
        pub driver: String,
        /// 选模型。
        pub models: String,
        /// 「更多供应商…」窗（方向键）。
        pub more: String,
        /// 「更多供应商…」窗（Vim）。
        pub more_vim: String,
        /// AI 提示词、用户身份那两步停在一格上（键名照 Miyu 的配色方案那一步，LiteMiyu 没有那一步了）。
        pub theme: String,
        /// 选择预设那一步。
        pub preset: String,
        /// 停着的一格右端：Enter 编辑。
        pub enter_edit: String,
        /// 第一步（LiteMiyu 没有欢迎页：Esc 退出）。
        pub first: String,
    }
}
