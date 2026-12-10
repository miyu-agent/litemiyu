//! 「提示词」页的「用户提示词」那一组（2026-11-28，Miyu 的 `profile`，`lm2_core::prompt::profile`）：三项里两项不照一般的编辑窗。
//!
//! - 「期望回复语言」（`profile.preferred_reply_language`）：同 Miyu 的下拉加「其他」手写（`settings/pages/combo.rs`）。选择窗
//!   第一行「不设」（去掉这一项），中间是建议的几种语言，最后一行「其他…」开一行字的编辑窗自己写。
//! - 「具体描述」（`profile.about`）：几行字，开写几行字的窗（[`Sheet`]，同 Miyu 的大编辑浮窗），`Esc` 收起时写进去；写空了的
//!   去掉这一项。

use crate::compat::config::Value;
use crate::compat::settings::Edit;

use super::popup::{self, Choose, Sheet};
use super::texts::fill;
use super::{Popup, Settings, Target, Tone, Window, page};

/// 回复语言那一项的键。
pub const LANGUAGE: &str = "profile.preferred_reply_language";
/// 具体描述那一项的键。
pub const ABOUT: &str = "profile.about";

impl Settings {
    /// 改第 `item` 项（键 `key`，现在的值 `value`）：是这两项的开对应的窗，交回真；别的交回假，照一般的办。
    #[optimize(size)]
    pub(super) fn change_profile(&mut self, item: usize, key: &str, value: Option<&Value>) -> bool {
        let title = self.schema.items[item].words.name.clone();
        let now = match value {
            Some(Value::Text(text)) => text.to_string(),
            _ => String::new(),
        };
        let window = match key {
            ABOUT => Window::Sheet(Sheet::new(title, &now)),
            LANGUAGE => {
                let words = &self.texts.profile;
                let mut names = vec![words.unset.clone()];
                names.extend(words.suggestions.iter().cloned());
                names.push(words.other.clone());
                let current = match words.suggestions.iter().position(|s| *s == now) {
                    Some(at) => at + 1,
                    None if now.is_empty() => 0,
                    None => names.len() - 1,
                };
                Window::Choose(Choose::new(title, names, Some(current)))
            }
            _ => return false,
        };
        self.popup = Some(Popup::new(window, Target::Item(key.to_string())));
        true
    }

    /// 这两项的窗选好、写好了：存（「其他…」换成一行字的编辑窗，接着开着）。是这两项的交回真。
    #[optimize(size)]
    pub(super) fn accept_profile(&mut self, item: usize, key: &str) -> bool {
        let shown = &self.schema.items[item];
        let edit = match (key, self.popup.as_ref().map(|popup| &popup.window)) {
            (ABOUT, Some(Window::Sheet(sheet))) => match page::read_input(shown, &sheet.text()) {
                Ok(Some(value)) => Edit::Set(key.to_string(), value),
                Ok(None) => Edit::Unset(key.to_string()),
                // 超了上限、带着不收的控制字符：窗关上，状态行说没存成（同一般的编辑窗）。
                Err(()) => {
                    let why = fill(&self.texts.bad_value, &[("name", &shown.words.name)]);
                    self.popup = None;
                    let said = fill(&self.texts.failed, &[("why", &why)]);
                    self.status = Some((said, Tone::Bad));
                    return true;
                }
            },
            (LANGUAGE, Some(Window::Choose(choose))) => {
                let suggestions = &self.texts.profile.suggestions;
                match choose.at {
                    0 => Edit::Unset(key.to_string()),
                    at if at <= suggestions.len() => Edit::Set(
                        key.to_string(),
                        Value::Text(suggestions[at - 1].clone().into()),
                    ),
                    _ => {
                        // 「其他…」：原来写的不在建议里的留着接着改。
                        let now = match self.value(key).map(|(value, _)| value) {
                            Some(Value::Text(text)) if !suggestions.iter().any(|s| s == text) => {
                                text.to_string()
                            }
                            _ => String::new(),
                        };
                        let edit = popup::Edit::new(shown.words.name.clone(), now, false);
                        self.popup = Some(Popup::new(Window::Edit(edit), Target::Item(key.into())));
                        return true;
                    }
                }
            }
            _ => return false,
        };
        self.popup = None;
        self.save(&[edit], item);
        true
    }
}
