//! 「提示词」页「AI 提示词」那一行和首次引导的「AI 提示词」那一步（2026-11-30 项目主人：「自始至终都在编辑同一个提示词」）：
//! 回车开写几行字的窗（[`Sheet`]，同 Miyu 的大编辑浮窗），里面是现在生效的全文（没改过的是内置的那一份，改过的是改过的那一份，
//! [`lm2_core::prompt::own`]）；`Esc` 写好就存，存下的就是以后生效的全文。`d` 恢复成内置的（先问一句）。
//!
//! 写几行字的窗里 `Ctrl+G` 交给外部编辑器（同 Miyu `settings/pages/textarea.rs` 的 `hand_out`、`sheet_back`）：窗先收起来，编辑器
//! 退出以后换上写回来的字、放回去接着写；没取回来的照原样放回去。「具体描述」的窗也一样。

use lm2_core::prompt::own;

use super::popup::{Confirm, Sheet};
use super::texts::fill;
use super::{Popup, Settings, Target, Tone, Window};

impl Settings {
    /// 「提示词」那一行（首次引导「AI 提示词」那一步那一格）回车：开写几行字的窗，里面是现在生效的全文。
    #[optimize(size)]
    pub(super) fn edit_prompt(&mut self) {
        let now = own::current(&self.prompt_dir);
        let sheet = Sheet::new(self.texts.prompt.name.clone(), now.trim_end());
        self.popup = Some(Popup::new(Window::Sheet(sheet), Target::Prompt));
    }

    /// 窗里写好了（`Esc`）：和现在生效的一样的不存、不说；不一样的存下，状态行说新会话开始用，存不成的说为什么。
    #[optimize(size)]
    pub(super) fn accept_prompt(&mut self) {
        let Some(Popup {
            window: Window::Sheet(sheet),
            ..
        }) = self.popup.take()
        else {
            return;
        };
        let Some(stored) = store(&self.prompt_dir, &sheet.text()) else {
            return;
        };
        // 首次引导里还没有会话：只说「提示词已保存」（2026-11-30）；配置界面里照旧说新会话开始使用。
        let saved = match self.opening.is_some() {
            true => &self.texts.prompt.saved_opening,
            false => &self.texts.prompt.saved,
        };
        let said = match stored {
            Ok(()) => (saved.clone(), Tone::Good),
            Err(error) => (self.failed_because(&error), Tone::Bad),
        };
        self.status = Some(said);
    }

    /// `d`：没改过的说一句现在用的就是内置的；改过的先问（按钮「恢复」「取消」，停在「取消」，同恢复默认）。
    #[optimize(size)]
    pub(super) fn ask_prompt_reset(&mut self) {
        if !own::changed(&self.prompt_dir) {
            self.status = Some((self.texts.prompt.builtin.clone(), Tone::Note));
            return;
        }
        let [title, said] = &self.texts.prompt.reset_ask;
        let [_, _, yes, no] = &self.texts.unset_ask;
        let confirm = Confirm {
            title: title.clone(),
            lines: vec![said.clone()],
            buttons: vec![(yes.clone(), true), (no.clone(), false)],
            at: 1,
        };
        self.popup = Some(Popup::new(Window::Confirm(confirm), Target::PromptReset));
    }

    /// 问过了：选了「恢复」的去掉改过的那一份。
    #[optimize(size)]
    pub(super) fn prompt_reset(&mut self, chosen: Option<usize>) {
        self.popup = None;
        if chosen != Some(0) {
            return;
        }
        let said = match own::reset(&self.prompt_dir) {
            Ok(()) => (self.texts.prompt.reset.clone(), Tone::Good),
            Err(error) => (self.failed_because(&error), Tone::Bad),
        };
        self.status = Some(said);
    }

    /// 那一行右边写的：现在生效的全文写成一行（[`Settings::prompt_line`]）；是空的写「空（不添加任何内容）」。
    #[optimize(size)]
    pub fn prompt_state(&self) -> String {
        let line = self.prompt_line();
        if line.is_empty() {
            return self.texts.prompt.blank.clone();
        }
        line
    }

    /// 现在生效的全文写成一行：前后的空白去掉，换行、制表写成空格；是空的交回空的。
    #[optimize(size)]
    pub fn prompt_line(&self) -> String {
        own::current(&self.prompt_dir)
            .trim()
            .replace(['\n', '\r', '\t'], " ")
    }

    /// 写几行字的窗里按了 `Ctrl+G`：窗收起来，里面的字交给外部编辑器（界面拿走 [`Settings::editing`] 去开）。不是写几行字的窗的
    /// 交回假。
    #[optimize(size)]
    pub(super) fn sheet_external(&mut self) -> bool {
        let Some(Popup {
            window: Window::Sheet(sheet),
            ..
        }) = &self.popup
        else {
            return false;
        };
        self.editing = Some(sheet.text());
        self.sheet_out = self.popup.take();
        true
    }

    /// 外部编辑器退出了：写回来的字（末尾的空白去掉）换进收起来的那个窗，放回去接着写；没取回来的（`None`）照原样放回去，
    /// `why` 是给人看的为什么，写在状态行。
    #[optimize(size)]
    pub fn sheet_back(&mut self, text: Option<&str>, why: Option<String>) {
        let Some(mut popup) = self.sheet_out.take() else {
            return;
        };
        if let (Some(text), Window::Sheet(sheet)) = (text, &mut popup.window) {
            *sheet = Sheet::new(sheet.title.clone(), text.trim_end());
        }
        self.popup = Some(popup);
        if let Some(why) = why {
            self.status = Some((why, Tone::Bad));
        }
    }

    /// 「没存成：原因」。
    #[optimize(size)]
    fn failed_because(&self, error: &std::io::Error) -> String {
        fill(
            &self.texts.failed,
            &[("why", &self.why(&error.to_string()))],
        )
    }
}

/// 存写好的提示词（从 [`Settings::accept_prompt`] 抽出来，ACP 的设置扩展也照它存，`crate::remote`）：和现在生效的一样（末尾的空白
/// 不算）的不存，交回 `None`；不一样的存下，交回存没存成。
#[optimize(size)]
pub(crate) fn store(dir: &std::path::Path, text: &str) -> Option<std::io::Result<()>> {
    if text.trim_end() == own::current(dir).trim_end() {
        return None;
    }
    Some(own::save(dir, text))
}
