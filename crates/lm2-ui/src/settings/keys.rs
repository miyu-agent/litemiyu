//! 主菜单、照清单画的一页的按键，和盖在上面的窗选好、填好了以后（从 `settings/mod.rs` 拆出来，500 行的门禁）。

use crate::term::event::{KeyCode, KeyEvent};

use crate::compat::config::{Control, Kind, Value};
use crate::compat::settings::Edit;

use super::texts::fill;
use super::{
    Choose, Extra, Outcome, Popup, Row, Settings, Target, Tone, View, Window, page, popup,
};

impl Settings {
    /// 主菜单：上下挪、`Enter` 进去、`Esc` `q` 照打开的方式回对话或退出。
    #[optimize(size)]
    pub(super) fn menu_key(&mut self, at: usize, key: KeyEvent) -> Outcome {
        let count = self.entries();
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => return self.leave,
            KeyCode::Down | KeyCode::Char('j') => {
                self.view = View::Menu((at + 1).min(count.saturating_sub(1)));
            }
            KeyCode::Up | KeyCode::Char('k') => self.view = View::Menu(at.saturating_sub(1)),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') if at < count => {
                if self.is_models(at) {
                    self.enter_models();
                    self.view = View::Page { page: at, at: 0 };
                    self.status = None;
                    return Outcome::Stay;
                }
                if let Some(extra) = self.extra(at) {
                    match extra {
                        Extra::Presets => self.enter_presets(),
                        _ => self.enter_extra(extra),
                    }
                    self.view = View::Page { page: at, at: 0 };
                    self.status = None;
                    return Outcome::Stay;
                }
                let rows = self.rows(at);
                let first = rows
                    .iter()
                    .position(|row| page::selectable(*row))
                    .unwrap_or(0);
                self.view = View::Page {
                    page: at,
                    at: first,
                };
                self.status = None;
            }
            _ => {}
        }
        Outcome::Stay
    }

    /// 一页：上下挪（跳过组名）、`Enter` 照控件改、`d` 恢复默认、`Esc` `q` `←` 回主菜单。
    #[optimize(size)]
    pub(super) fn page_key(&mut self, page: usize, at: usize, key: KeyEvent) {
        // 按一个键先清掉上一句，正在办的留着（Miyu `pages/keys.rs` 的 `section_key`）。
        self.status = self.status.take().filter(|(_, tone)| *tone == Tone::Busy);
        let rows = self.rows(page);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Left | KeyCode::Char('h') => {
                self.view = View::Menu(page);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let next = (at + 1..rows.len()).find(|&i| page::selectable(rows[i]));
                self.view = View::Page {
                    page,
                    at: next.unwrap_or(at),
                };
            }
            KeyCode::Up | KeyCode::Char('k') => {
                let before = (0..at).rev().find(|&i| page::selectable(rows[i]));
                self.view = View::Page {
                    page,
                    at: before.unwrap_or(at),
                };
            }
            KeyCode::Enter => match rows.get(at) {
                Some(Row::Item(item)) => self.change(*item),
                Some(Row::Prompt) => self.edit_prompt(),
                _ => {}
            },
            // 恢复默认先问一句（Miyu「恢复默认：名字？ / 移除此项的设置，恢复为默认的值」）；提示词那一行是恢复成内置的那一份。
            KeyCode::Char('d') => match rows.get(at) {
                Some(Row::Item(item)) => self.ask_unset(*item),
                Some(Row::Prompt) => self.ask_prompt_reset(),
                _ => {}
            },
            _ => {}
        }
    }

    /// `d` 恢复默认：配置里没写这一项的说一声；写了的先问（Miyu「恢复默认：名字？ / 移除此项的设置，恢复为默认的值」，
    /// 按钮「恢复」「取消」，停在「取消」）。
    #[optimize(size)]
    pub(super) fn ask_unset(&mut self, item: usize) {
        let key = self.schema.items[item].item.key;
        if !self.snapshot.written.contains_key(key) {
            self.status = Some((self.texts.not_set.clone(), Tone::Note));
            return;
        }
        let [ask, said, yes, no] = &self.texts.unset_ask;
        let name = &self.schema.items[item].words.name;
        let from = self
            .texts
            .origins
            .get("default")
            .cloned()
            .unwrap_or_default();
        let confirm = popup::Confirm {
            title: fill(ask, &[("name", name)]),
            lines: vec![fill(said, &[("from", &from)])],
            buttons: vec![(yes.clone(), true), (no.clone(), false)],
            at: 1,
        };
        self.popup = Some(Popup::new(Window::Confirm(confirm), Target::Unset(item)));
    }

    /// 改第 `item` 项：开关当场换、存；下拉开选择窗；别的开编辑窗。
    #[optimize(size)]
    pub(super) fn change(&mut self, item: usize) {
        if self.warn_broken() {
            return;
        }
        let shown = &self.schema.items[item];
        let key = shown.item.key.to_string();
        let value = self.value(&key).map(|(value, _)| value.clone());
        // 「提示词」页的回复语言、具体描述（`profile.rs`）。
        if self.change_profile(item, &key, value.as_ref()) {
            return;
        }
        let shown = &self.schema.items[item];
        match (shown.item.ui.control, shown.item.kind) {
            // 「默认预设」：照现在有的预设列（`presets.rs`）。
            _ if key == crate::compat::presets::DEFAULT => {
                let title = shown.words.name.clone();
                self.choose_default_preset(title);
            }
            (Control::Toggle, _) => {
                let on = matches!(value, Some(Value::Bool(true)));
                self.save(&[Edit::Set(key, Value::Bool(!on))], item);
            }
            (_, Kind::Option(options)) => {
                let names = options
                    .iter()
                    .map(|option| {
                        shown
                            .words
                            .options
                            .get(*option)
                            .cloned()
                            .unwrap_or_else(|| (*option).to_string())
                    })
                    .collect();
                let current = options
                    .iter()
                    .position(|option| matches!(&value, Some(Value::Text(text)) if text == option));
                let choose = Choose::new(shown.words.name.clone(), names, current);
                self.popup = Some(Popup::new(Window::Choose(choose), Target::Item(key)));
            }
            _ => {
                let text = page::editable(value.as_ref());
                let edit = popup::Edit::new(shown.words.name.clone(), text, false);
                self.popup = Some(Popup::new(Window::Edit(edit), Target::Item(key)));
            }
        }
    }

    /// 窗里按一个键：选好、填好了照写到哪交出去。
    #[optimize(size)]
    pub(super) fn popup_key(&mut self, key: KeyEvent) {
        // 写几行字的窗里 `Ctrl+G`：交给外部编辑器（`prompt.rs`，同 Miyu 大编辑浮窗）。
        if key.code == KeyCode::Char('g')
            && key
                .modifiers
                .contains(crate::term::event::KeyModifiers::CONTROL)
            && self.sheet_external()
        {
            return;
        }
        let Some(popup) = &mut self.popup else {
            return;
        };
        match popup.window.key(key) {
            popup::Done::Open => {}
            popup::Done::Cancel => {
                let target = popup.target.clone();
                self.popup = None;
                self.preset_cancelled(&target);
            }
            popup::Done::Accept => {
                let target = popup.target.clone();
                self.accept(target);
            }
        }
    }

    /// 窗里选好、填好了：照写到哪办。
    #[optimize(size)]
    pub(super) fn accept(&mut self, target: Target) {
        let chosen = match self.popup.as_ref().map(|popup| &popup.window) {
            Some(Window::Choose(choose)) => Some(choose.at),
            Some(Window::Confirm(confirm)) => Some(confirm.at),
            _ => None,
        };
        match target {
            Target::Item(key) => self.accept_item(&key),
            Target::PresetNew(base) => self.preset_new(base.as_deref()),
            Target::PresetRename(old) => self.preset_rename(&old),
            Target::PresetDelete(name) => self.preset_delete(&name, chosen),
            Target::Prompt => self.accept_prompt(),
            Target::PromptReset => self.prompt_reset(chosen),
            Target::Unset(item) => {
                self.popup = None;
                let key = self.schema.items[item].item.key.to_string();
                if chosen == Some(0) {
                    self.save(&[Edit::Unset(key)], item);
                }
            }
        }
    }

    /// 照清单画的一页里的一项选好、填好了：照这一项的类型读，存。填的不收的窗留着、状态行说一声。
    #[optimize(size)]
    pub(super) fn accept_item(&mut self, key: &str) {
        let Some(item) = self
            .schema
            .items
            .iter()
            .position(|shown| shown.item.key == key)
        else {
            self.popup = None;
            return;
        };
        if self.accept_profile(item, key) {
            return;
        }
        let shown = &self.schema.items[item];
        let edit = match (
            self.popup.as_ref().map(|popup| &popup.window),
            shown.item.kind,
        ) {
            // 「默认预设」的选择窗（`presets.rs`）：选的是第几个预设。
            (Some(Window::Choose(choose)), _) if key == crate::compat::presets::DEFAULT => {
                match self.default_preset_at(choose.at) {
                    Some(name) => Edit::Set(key.to_string(), Value::Text(name.into())),
                    None => return,
                }
            }
            (Some(Window::Choose(choose)), Kind::Option(options)) => {
                Edit::Set(key.to_string(), Value::Text(options[choose.at].into()))
            }
            (Some(Window::Edit(edit)), _) => match page::read_input(shown, &edit.text) {
                Ok(Some(value)) => Edit::Set(key.to_string(), value),
                Ok(None) => Edit::Unset(key.to_string()),
                // 读得成、不合这一项（超范围、写法不对）的：同 Miyu 交给核心、核心不收——窗关上，状态行说没存成（Miyu
                // `popup_keys.rs` → `write_setting`）。
                Err(())
                    if crate::compat::config::edit::input(shown.item.kind, edit.text.trim())
                        .is_some() =>
                {
                    let why = fill(&self.texts.bad_value, &[("name", &shown.words.name)]);
                    self.popup = None;
                    let said = fill(&self.texts.failed, &[("why", &why)]);
                    self.status = Some((said, Tone::Bad));
                    return;
                }
                // 读不成数的：红字写在窗里（Miyu「请输入数字」），窗留着。
                Err(()) => {
                    let said = match shown.item.kind {
                        Kind::Int { .. } | Kind::Float { .. } => {
                            self.texts.models.error("bad_number")
                        }
                        _ => fill(&self.texts.bad_value, &[("name", &shown.words.name)]),
                    };
                    if let Some(Popup {
                        window: Window::Edit(edit),
                        ..
                    }) = &mut self.popup
                    {
                        edit.error = Some(said);
                    }
                    return;
                }
            },
            _ => return,
        };
        self.popup = None;
        self.save(&[edit], item);
    }
}
