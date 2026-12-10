//! 收终端事件、按一个键先分给谁（从 `settings/mod.rs` 拆出来，500 行的门禁）。

use crate::term::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use super::*;

/// 按下 `Ctrl+V` 时在配置界面的哪儿写字（`app/clip_wait.rs`：剪贴板读回来时对一下，换了地方的不贴）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastePlace {
    view: View,
    /// 首次引导走到哪一步、接模型那一步里是不是在写字。
    opening: Option<(opening::Step, bool)>,
    /// 开着窗、「供应商和模型」开着窗。
    popup: bool,
    models_popup: bool,
}

impl Settings {
    /// 现在在哪儿写字（[`PastePlace`]）。
    #[optimize(size)]
    pub fn paste_place(&self) -> PastePlace {
        PastePlace {
            view: self.view,
            opening: self.opening.as_ref().map(|o| (o.step, o.model.writing())),
            popup: self.popup.is_some(),
            models_popup: self.models.as_ref().is_some_and(|m| m.popup.is_some()),
        }
    }

    /// 收一个终端事件。
    #[optimize(size)]
    pub fn handle(&mut self, event: &Event) -> Outcome {
        let outcome = self.handle_event(event);
        if outcome == Outcome::Stay {
            self.opening_after();
        }
        outcome
    }

    #[optimize(size)]
    pub(super) fn handle_event(&mut self, event: &Event) -> Outcome {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => self.key(*key),
            Event::Mouse(mouse) => self.mouse(mouse),
            Event::Paste(text)
                if self.opening.is_some()
                    && self.popup.is_none()
                    && self.models.as_ref().is_none_or(|m| m.popup.is_none()) =>
            {
                self.opening_paste(text);
                Outcome::Stay
            }
            Event::Paste(text) if self.models.is_some() && self.popup.is_none() => {
                self.models_paste(text);
                Outcome::Stay
            }
            Event::Paste(text) => {
                match self.popup.as_mut().map(|popup| &mut popup.window) {
                    Some(Window::Edit(edit)) => edit.paste(text),
                    Some(Window::Sheet(sheet)) => sheet.paste(text),
                    _ => {}
                }
                Outcome::Stay
            }
            _ => Outcome::Stay,
        }
    }

    /// 按一个键：窗开着的归窗，不然照在看哪儿。
    #[optimize(size)]
    pub fn key(&mut self, key: KeyEvent) -> Outcome {
        // 同 Miyu（`app/settings.rs`、`settings/input.rs`）：`Ctrl+C`、`Ctrl+D` 照 `litemiyu config` 起来的退出、对话里打开的回
        // 对话（开头里的退出）；不在打字的窗里 `Ctrl+J`、`Ctrl+K` 同 `↓`、`↑`，按键模式是什么都一样；别的带 Ctrl 的不管（打字的
        // 窗自己认 `Ctrl+U`）。
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('c' | 'd') if self.opening.is_some() => return Outcome::Quit,
                KeyCode::Char('c' | 'd') => return self.leave,
                // 预设的窗里 `Ctrl+A` 全开、全关（`presets.rs`，同 Miyu `preset_key`）。
                KeyCode::Char('a' | 'A') if self.popup.is_none() && self.preset_window_open() => {
                    self.status = self.status.take().filter(|(_, tone)| *tone == Tone::Busy);
                    self.preset_toggle_all();
                    return Outcome::Stay;
                }
                _ if self.writing() => {}
                KeyCode::Char('j' | 'J') => {
                    return self.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
                }
                KeyCode::Char('k' | 'K') => {
                    return self.key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
                }
                _ => return Outcome::Stay,
            }
        }
        if key.code == KeyCode::Esc && self.stop_probe() {
            return Outcome::Stay;
        }
        if self.popup.is_some() {
            self.popup_key(key);
            // 从对话里的 `/preset` 框来新建、填名字的窗取消了：直接回对话（`presets.rs`）。
            return match self.presets_leaving() {
                true => Outcome::Back,
                false => Outcome::Stay,
            };
        }
        if self.models.as_ref().is_some_and(|m| m.popup.is_some()) {
            self.models_key(self.models_page(), key);
            return Outcome::Stay;
        }
        // 开头「选择预设」那一步开着预设的窗（新建的、只看的，`opening/preset.rs`）：按键归窗，同预设页。
        if self.opening.is_some() && self.preset_window_open() {
            self.status = self.status.take().filter(|(_, tone)| *tone == Tone::Busy);
            self.preset_form_key(key);
            return Outcome::Stay;
        }
        if self.opening.is_some() {
            return self.opening_key(key);
        }
        match self.view {
            View::Menu(at) => self.menu_key(at, key),
            View::Page { page, at } if self.extra(page) == Some(Extra::Presets) => {
                self.presets_key(page, at, key)
            }
            View::Page { page, at } if self.extra(page).is_some() => {
                if let Some(extra) = self.extra(page) {
                    self.extra_key(page, at, extra, key);
                }
                Outcome::Stay
            }
            View::Page { page, .. } if self.is_models(page) => {
                self.models_key(page, key);
                Outcome::Stay
            }
            View::Page { page, at } => {
                self.page_key(page, at, key);
                Outcome::Stay
            }
        }
    }
}
