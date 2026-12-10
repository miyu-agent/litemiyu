//! `/model`、`/effort`、`/preset` 的框共用的规矩（PK-1，2026-12-05 项目主人：「回车是切换会话模型的同时切换默认模型，s 则是
//! 仅切换当前会话的，/effort 同理。基本都遵循这个设计。」）：
//!
//! - 「只切换」的键：`Ctrl+S` 三个框都认；`s` 在不能打字的框（`/effort`、`/preset`）里认，`/model` 里只在 Vim 键位下、没在打
//!   搜索的字时认（平常键位下打字就是搜索，`s` 是字）。正在打搜索的字时按 `Ctrl+S` 也是「只切换」（它不是字）。
//! - 回车记默认交给引擎写（[`crate::core::Command::ChatDefault`]、[`crate::core::Command::EffortDefault`]、
//!   [`crate::core::Command::PresetDefault`]），写完交回 [`crate::core::Update::DefaultWritten`]：写成了照 [`Waiting::said`]
//!   说（`/preset` 现成的两句；`/model`、`/effort` 换成了不提示，2026-10-01 项目主人定，PK-1 维持）；写不成的说「已切换，但默认
//!   没有保存：{原因}」，当前会话照常换过去，原因照 `why` 换成给人看的话。

use std::collections::VecDeque;

use crate::term::event::{KeyCode, KeyEvent, KeyModifiers};

use super::App;

/// `/model 名字`、`/effort 档位` 带了参数直接切换时算哪一种（PK-2）：`true` 同回车（切换并设为默认），`false` 同 `s`（只切换）。
/// 协调人照「回车是默认动作」推的，等项目主人确认；要换只改这一处。应急模式里两种一样，只管这一次。
pub const ARGUMENT_SETS_DEFAULT: bool = true;

/// 这一下是不是「只切换」：`Ctrl+S` 一律是；`s`（不带别的键）只在 `letters` 时是（不能打字的框，或者 `/model` 在 Vim 键位下
/// 没在打搜索的字）。
pub fn only_switch(key: KeyEvent, letters: bool) -> bool {
    match key.code {
        KeyCode::Char('s' | 'S') if key.modifiers.contains(KeyModifiers::CONTROL) => true,
        KeyCode::Char('s') => letters && key.modifiers.is_empty(),
        _ => false,
    }
}

/// 等引擎写完的一件默认。
#[derive(Debug)]
pub struct Waiting {
    /// 写成了说的那一句；不说的没有。
    pub said: Option<String>,
    /// 当前会话已经换过去了（写不成时说「已切换，但默认没有保存」；没换的只说「默认没有保存」）。
    pub switched: bool,
}

/// 等着的几件，照交给引擎的先后（引擎照先后办、照先后交回）。
#[derive(Debug, Default)]
pub struct Defaults {
    waiting: VecDeque<Waiting>,
}

impl App {
    /// 交了一件记默认给引擎：写完了照 `said`、`switched` 说。
    pub(super) fn default_asked(&mut self, said: Option<String>, switched: bool) {
        self.boxes
            .defaults
            .waiting
            .push_back(Waiting { said, switched });
    }

    /// 引擎写完了一件默认。
    pub(super) fn default_written(&mut self, written: Result<(), String>) {
        let waiting = self.boxes.defaults.waiting.pop_front();
        let switched = waiting.as_ref().is_some_and(|w| w.switched);
        match written {
            Ok(()) => {
                if let Some(said) = waiting.and_then(|w| w.said) {
                    self.hint(said, true);
                }
            }
            Err(why) => {
                let texts = self.config.text();
                let template = match switched {
                    true => &texts.default_not_saved_switched,
                    false => &texts.default_not_saved,
                };
                let said = template.replace("{why}", &texts.why(&why));
                self.hint(said, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::only_switch;
    use crate::term::event::{KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn ctrl_s_always_switches_only_and_s_only_where_letters_are_not_typed() {
        let ctrl = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        let plain = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE);
        let alt = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::ALT);
        assert!(only_switch(ctrl, false) && only_switch(ctrl, true));
        assert!(only_switch(plain, true));
        assert!(!only_switch(plain, false), "打字就是搜索的地方 s 是字");
        assert!(!only_switch(alt, true));
        assert!(!only_switch(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            true
        ));
    }
}
