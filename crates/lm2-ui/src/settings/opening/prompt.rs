//! 开头的「AI 提示词」那一步（2026-11-30 项目主人：「oobe 在AI怎么认识你那一步前面加上一步：AI 提示词」）：排在配色方案后面、
//! 用户身份前面。一格「提示词」写着现在生效的提示词（一行里写，空的暗色写「空（不添加任何内容）」），回车开和配置界面「提示词」
//! 那一行同一个写几行字的窗（`settings/prompt.rs`），里面是现在生效的全文，写好就存；下面一行「下一步 →」。不想改的直接下一步，
//! 什么都不写。
//!
//! Miyu 的引导没有这一步（它的提示词写在建人格那一步的「具体人格提示词」里，同一种大编辑浮窗）；这一步的样子照 LiteMiyu 开头
//! 「用户身份」那一步（标题、说明、一格、「下一步 →」）。

use crate::term::event::{KeyCode, KeyEvent};

use super::super::Settings;
use super::nav::{self, Nav};
use super::{Move, Opening};
use crate::config::texts;

/// 光标停的两格。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptSlot {
    /// 「提示词」那一格。
    Field,
    /// 「下一步」。
    Next,
}

texts! {
    /// 「AI 提示词」那一步的字。
    #[derive(Debug, Clone)]
    pub struct PromptStepTexts {
        /// 标题。
        pub title: String,
        /// 说明。
        pub sub: String,
        /// 那一格的名字。
        pub field: String,
        /// 下一步。
        pub next: String,
    }
}

impl Settings {
    /// 这一步的按键：上下挪，「提示词」回车开窗，「下一步」往下走，`Esc` 上一步。
    #[optimize(size)]
    pub(in crate::settings) fn prompt_step_key(
        &mut self,
        opening: &mut Opening,
        key: KeyEvent,
    ) -> Move {
        match (nav::plain(key), key.code) {
            (Some(Nav::Up), _) => opening.prompt = PromptSlot::Field,
            (Some(Nav::Down), _) => opening.prompt = PromptSlot::Next,
            (None, KeyCode::Esc) => return Move::Back,
            (None, KeyCode::Enter) => match opening.prompt {
                PromptSlot::Next => return Move::Next,
                PromptSlot::Field => self.edit_prompt(),
            },
            _ => {}
        }
        Move::Stay
    }
}
