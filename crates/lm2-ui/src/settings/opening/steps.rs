//! 开头里选好一项以后、走完、每一下以后看一眼（从 `settings/opening.rs` 拆出来，500 行的门禁）。

use crate::term::event::{KeyCode, KeyEvent};

use crate::compat::config::Value;

use super::super::{Outcome, Settings, Tone};
use super::*;

impl Settings {
    /// 操作方式、图标那两步（Miyu `pick_key`）：回车写这一项、往下走。
    #[optimize(size)]
    pub(in crate::settings) fn opening_pick_key(
        &mut self,
        opening: &mut Opening,
        key: KeyEvent,
    ) -> Move {
        let step = opening.step;
        let pick = match step {
            Step::Keys => &mut opening.keys,
            _ => &mut opening.icons,
        };
        if pick.key(key) {
            return Move::Stay;
        }
        let at = pick.selected;
        match key.code {
            KeyCode::Esc => Move::Back,
            KeyCode::Enter if step == Step::Keys => {
                let mode = KEY_MODES[at.min(KEY_MODES.len() - 1)];
                self.set_quietly("tui.keys", Value::Text(mode.into()));
                Move::Next
            }
            KeyCode::Enter => {
                let set = ICON_SETS[at.min(ICON_SETS.len() - 1)];
                self.set_quietly("tui.icons", Value::Text(set.into()));
                Move::Next
            }
            _ => Move::Stay,
        }
    }

    /// 完成那一屏回车：删记号、进对话。
    #[optimize(size)]
    pub(in crate::settings) fn opening_done(&mut self) -> Outcome {
        // 删不掉的（本来就没写成、目录只读）：有配置文件了，下次照样直接进对话。
        let mark = crate::settings::startup::opening_mark(self.service.paths());
        std::fs::remove_file(&mark).unwrap_or_default();
        self.status = None;
        self.opening = None;
        Outcome::Back
    }

    /// 窗、编辑窗关上以后、写完了以后看一眼：接模型那一步存完了的往下走。
    #[optimize(size)]
    pub(in crate::settings) fn opening_after(&mut self) {
        let Some(mut opening) = self.opening.take() else {
            return;
        };
        let closed = self.popup.is_none() && self.models.as_ref().is_none_or(|m| m.popup.is_none());
        if opening.step == Step::Model
            && closed
            && matches!(opening.model.phase, Phase::Saving(_))
            && self.model_saved(&mut opening)
        {
            opening.step = Step::Prompt;
            // 换步时把接模型那一步留下的话清掉（写完以后在后台拉列表的「正在获取…」，2026-11-30）。
            self.status = None;
        }
        // 选择预设那一步：新建的预设建好了、只看的窗关了（`preset.rs`）；默认预设写完了往下走。
        self.preset_after(&mut opening);
        self.preset_saved(&mut opening);
        self.opening = Some(opening);
    }

    /// 粘贴：给接模型那一步光标那一格。
    #[optimize(size)]
    pub(in crate::settings) fn opening_paste(&mut self, text: &str) {
        if let Some(opening) = &mut self.opening
            && opening.step == Step::Model
        {
            Settings::model_paste(opening, text);
        }
    }

    /// 开头里正在打字（接模型那一步的格子、搜模型）：`Ctrl` 那几个键归格子。
    #[optimize(size)]
    pub(in crate::settings) fn opening_writing(&self) -> bool {
        self.opening
            .as_ref()
            .is_some_and(|o| o.step == Step::Model && o.model.writing())
    }

    /// 完成那一屏的那一行（Miyu `summary_line`）：照 ` · ` 分的几段，值是空的那一段整段不写。LiteMiyu 没有人格，Miyu 的「人格」那一段
    /// 从字里去掉了（2026-11-30 帮手一百零五）。
    #[optimize(size)]
    pub fn opening_summary(&self, opening: &Opening) -> String {
        let model = opening.model.chosen.clone().unwrap_or_default();
        // 预设写默认预设的名字（同 Miyu 好了那一屏写选好的预设）。
        let preset = self.preset_shown(self.presets_listed().effective_default());
        let values = [("{model}", model.as_str()), ("{preset}", preset.as_str())];
        self.texts
            .opening
            .done
            .summary
            .split(" · ")
            .filter(|part| {
                !values
                    .iter()
                    .any(|(key, value)| part.contains(key) && value.is_empty())
            })
            .map(|part| {
                values.iter().fold(part.to_string(), |text, (key, value)| {
                    text.replace(key, value)
                })
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// 开头的字。
    #[optimize(size)]
    pub fn opening_texts(&self) -> &OpeningTexts {
        &self.texts.opening
    }

    /// 配置里现在的一项（选项）；不是字的是空的。
    #[optimize(size)]
    pub fn text_value(&self, key: &str) -> String {
        match self.value(key) {
            Some((Value::Text(text), _)) => text.to_string(),
            _ => String::new(),
        }
    }

    /// 存一项，状态行不说（开头里改了当场看得见）。
    #[optimize(size)]
    pub(in crate::settings) fn set_quietly(&mut self, key: &str, value: Value) {
        if !self.schema.items.iter().any(|shown| shown.item.key == key) {
            return;
        }
        let edit = crate::compat::settings::Edit::Set(key.to_string(), value);
        if let Err(why) = self.save_edits(vec![edit], None, crate::settings::writer::After::Quiet) {
            let said = crate::settings::texts::fill(&self.texts.failed, &[("why", &why)]);
            self.status = Some((said, Tone::Bad));
        }
    }
}
