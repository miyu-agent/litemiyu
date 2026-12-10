//! 开头的「用户身份」那一步（2026-11-28，照 Miyu 引导的「AI 怎么认识你」`oobe/profile.rs`，排在配色方案后面、同 Miyu）：三格
//! 「用户名称」「期望回复语言」「具体描述」，和配置界面「提示词」页的三项是同一份（`profile.*`，`settings/profile.rs`），回车开
//! 同样的窗，选好、写好当场存。三格都可以跳过：三格都空着的时候「下一步」写成「跳过」，什么都不写（原来有的也不去掉，同 Miyu）。
//! 以后在配置界面的「提示词」页改。
//!
//! 和 Miyu 不同：Miyu 三格先记着、「下一步」一起存；这里每一格选好、写好就存（同配置界面），所以退回上一步、再走回来照写过的。
//! Miyu 回复语言排第一，这里照配置界面「提示词」页的先后（项目主人 2026-11-28 定的三项先后）。

use crate::term::event::{KeyCode, KeyEvent};

use super::super::{Popup, Settings, Target, Window, popup};
use super::nav::{self, Nav};
use super::{Move, Opening};
use crate::config::texts;

/// 三格的键，照画的先后。
pub const KEYS: [&str; 3] = [
    "profile.name",
    "profile.preferred_reply_language",
    "profile.about",
];

/// 光标停的几格：三格（[`KEYS`] 的下标）、「下一步」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileSlot {
    /// 第几格。
    Field(usize),
    /// 「下一步」（三格都空着时写「跳过」）。
    Next,
}

texts! {
    /// 「用户身份」那一步的字（Miyu `oobe.profile`）。
    #[derive(Debug, Clone)]
    pub struct ProfileStepTexts {
        /// 标题。
        pub title: String,
        /// 说明。
        pub sub: String,
        /// 三格的名字，照 [`KEYS`] 的先后。
        pub fields: [String; 3],
        /// 三格空着时暗色写的，照 [`KEYS`] 的先后。
        pub hints: [String; 3],
        /// 下一步。
        pub next: String,
        /// 跳过（三格都空着）。
        pub skip: String,
    }
}

impl Settings {
    /// 这一格现在写的（一行里写：换行写成空格）；没写的是空的。
    #[optimize(size)]
    pub fn profile_field(&self, at: usize) -> String {
        match KEYS.get(at).and_then(|key| self.value(key)) {
            Some((crate::compat::config::Value::Text(text), _)) => {
                text.replace(['\n', '\r', '\t'], " ")
            }
            _ => String::new(),
        }
    }

    /// 三格都空着（「下一步」写成「跳过」）。
    #[optimize(size)]
    pub fn profile_blank(&self) -> bool {
        (0..KEYS.len()).all(|at| self.profile_field(at).is_empty())
    }

    /// 这一步的按键：上下挪（停在三格、「下一步」上），三格回车开窗（同配置界面），「下一步」往下走，`Esc` 上一步。
    #[optimize(size)]
    pub(in crate::settings) fn profile_key(
        &mut self,
        opening: &mut Opening,
        key: KeyEvent,
    ) -> Move {
        let slots: Vec<ProfileSlot> = (0..KEYS.len())
            .map(ProfileSlot::Field)
            .chain([ProfileSlot::Next])
            .collect();
        let at = slots
            .iter()
            .position(|s| *s == opening.profile)
            .unwrap_or(slots.len() - 1);
        match (nav::plain(key), key.code) {
            (Some(Nav::Up), _) => opening.profile = slots[at.saturating_sub(1)],
            (Some(Nav::Down), _) => opening.profile = slots[(at + 1).min(slots.len() - 1)],
            (None, KeyCode::Esc) => return Move::Back,
            (None, KeyCode::Enter) => match opening.profile {
                ProfileSlot::Next => return Move::Next,
                ProfileSlot::Field(field) => self.open_profile_field(field),
            },
            _ => {}
        }
        Move::Stay
    }

    /// 第 `field` 格开窗：回复语言、具体描述同配置界面（`settings/profile.rs`），名称开一行字的编辑窗；写好了照配置界面的存。
    #[optimize(size)]
    fn open_profile_field(&mut self, field: usize) {
        let Some(key) = KEYS.get(field) else {
            return;
        };
        let Some(item) = self
            .schema
            .items
            .iter()
            .position(|shown| shown.item.key == *key)
        else {
            return;
        };
        let value = self.value(key).map(|(value, _)| value.clone());
        if self.change_profile(item, key, value.as_ref()) {
            return;
        }
        let title = self.schema.items[item].words.name.clone();
        let text = super::super::page::editable(value.as_ref());
        let edit = popup::Edit::new(title, text, false);
        self.popup = Some(Popup::new(Window::Edit(edit), Target::Item((*key).into())));
    }
}
