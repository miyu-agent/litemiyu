//! 开头的「选择预设」那一步（2026-11-30 项目主人：「oobe我觉得可以多一个预设相关的教程。叫“选择预设”」）：排在用户身份后面、
//! 完成前面（Miyu 的引导也把选预设排在「AI 怎么认识你」后面，`oobe/step.rs`）。说明下面两个选项：
//!
//! - 「使用默认预设」：默认预设是「全部功能」，进下一步。配置里本来就没写默认预设、或者写的就是全部功能的，什么都不写。
//! - 「新建自定义预设」：开配置界面预设页按 `a` 的那个填名字的窗（`presets/names.rs` 的 `ask_new`），填好以后开这个预设的窗
//!   （同预设页：建好就开它的窗，挑功能）；窗关上以后把它设成默认预设，进下一步。填名字的窗里取消的回到这一步，什么都不变。
//!
//! 重走开头时（配置里的默认预设不是全部功能），最上面多一行「保留现在的默认预设」（后面暗色写它的名字），光标停在这一行：
//! 直接回车不改默认预设，不会把人已经设好的默认悄悄改回全部功能。
//!
//! 和 Miyu 一样，停在一个预设上按空格开只看的窗看它开了哪些功能（Miyu 第 24 条；LiteMiyu 用 `/preset` 里按空格开的那个只看的
//! 窗）；空格、`Esc` 关。Miyu 这一步把每个预设列成一块、最后一块「自定义」；LiteMiyu 照项目主人定的两个选项。

use crate::compat::config::Value;
use crate::compat::presets::{DEFAULT, FULL};
use crate::compat::settings::Edit;
use crate::term::event::{KeyCode, KeyEvent};

use super::super::{Presets, Settings, writer};
use super::nav::{self, Nav};
use super::{Move, Opening, Step};
use crate::config::texts;

/// 这一步的一行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetRow {
    /// 保留现在的默认预设（只在它不是全部功能时有）。
    Keep,
    /// 使用默认预设（全部功能）。
    Full,
    /// 新建自定义预设。
    New,
}

texts! {
    /// 「选择预设」那一步的字。
    #[derive(Debug, Clone)]
    pub struct PresetStepTexts {
        /// 标题。
        pub title: String,
        /// 说明。
        pub sub: String,
        /// 保留现在的默认预设：名字、后面暗色的一句（`{name}`）。
        pub keep: [String; 2],
        /// 使用默认预设：名字、后面暗色的一句。
        pub full: [String; 2],
        /// 新建自定义预设：名字、后面暗色的一句。
        pub new: [String; 2],
    }
}

impl Settings {
    /// 这一步的几行：默认预设不是全部功能的，最上面多一行「保留」。
    #[optimize(size)]
    pub fn preset_rows(&self) -> Vec<PresetRow> {
        let listed = self.presets_listed();
        let mut rows = Vec::new();
        if listed.effective_default() != FULL {
            rows.push(PresetRow::Keep);
        }
        rows.extend([PresetRow::Full, PresetRow::New]);
        rows
    }

    /// 这一步的按键：上下挪，回车照这一行办，空格看这一行的预设（只看），`Esc` 上一步。
    #[optimize(size)]
    pub(in crate::settings) fn preset_step_key(
        &mut self,
        opening: &mut Opening,
        key: KeyEvent,
    ) -> Move {
        // 默认预设在写：只认 `Esc`（同配色那一步）；在写的照旧写完，回来时不再替人往下走。
        if opening.preset_saving {
            if key.code == KeyCode::Esc {
                opening.preset_saving = false;
                return Move::Back;
            }
            return Move::Stay;
        }
        let rows = self.preset_rows();
        let at = opening.preset.min(rows.len() - 1);
        let row = rows[at];
        match (nav::plain(key), key.code) {
            (Some(Nav::Up), _) => opening.preset = at.saturating_sub(1),
            (Some(Nav::Down), _) => opening.preset = (at + 1).min(rows.len() - 1),
            (None, KeyCode::Esc) => return Move::Back,
            (None, KeyCode::Char(' ')) => {
                let listed = self.presets_listed();
                let name = match row {
                    PresetRow::Keep => listed.effective_default().to_string(),
                    PresetRow::Full => FULL.to_string(),
                    PresetRow::New => return Move::Stay,
                };
                self.presets = Some(Presets::default());
                self.open_preset_form(&name);
                if let Some(form) = self.presets.as_mut().and_then(|open| open.form.as_mut()) {
                    form.view = true;
                }
            }
            (None, KeyCode::Enter) => match row {
                PresetRow::Keep => return Move::Next,
                PresetRow::Full => {
                    // 本来就是全部功能（没写、写的就是 `full`）的什么都不写。
                    if self.presets_listed().default != FULL && self.set_default_preset(FULL) {
                        opening.preset_saving = true;
                        return Move::Stay;
                    }
                    return Move::Next;
                }
                PresetRow::New => {
                    if self.warn_broken() {
                        return Move::Stay;
                    }
                    self.presets = Some(Presets::default());
                    opening.preset_making = true;
                    self.ask_new(None);
                }
            },
            _ => {}
        }
        Move::Stay
    }

    /// 窗都关上以后看一眼（`steps.rs` 的 `opening_after`）：只看的窗关了的放下预设页的状态；新建的那一趟里填名字的窗取消了的
    /// 回到这一步、什么都不变，建好了、它的窗关了的把它设成默认预设，进完成那一屏。
    #[optimize(size)]
    pub(in crate::settings) fn preset_after(&mut self, opening: &mut Opening) {
        if opening.step != Step::Preset || self.popup.is_some() || self.preset_window_open() {
            return;
        }
        let Some(open) = self.presets.take() else {
            return;
        };
        if !std::mem::take(&mut opening.preset_making) {
            return;
        }
        let made = open.edited.filter(|name| {
            self.presets_listed()
                .custom
                .iter()
                .any(|pin| pin.name == *name)
        });
        if let Some(name) = made {
            self.status = None;
            if self.set_default_preset(&name) {
                opening.preset_saving = true;
            } else {
                Self::past_preset(opening);
            }
        }
    }

    /// 默认预设写完了（`steps.rs` 的 `opening_after`）：写成了的往下走，没写成的留在这一步、状态行照实说（同配色那一步；帮手
    /// 一百二十，2026-12-01：原来排给写线程就进了完成那一屏，盘上还没有，写不成的也已经走过去了）。
    #[optimize(size)]
    pub(in crate::settings) fn preset_saved(&mut self, opening: &mut Opening) {
        if opening.step != Step::Preset || !opening.preset_saving || self.writer.busy() {
            return;
        }
        opening.preset_saving = false;
        if !matches!(self.status, Some((_, crate::settings::Tone::Bad))) {
            self.status = None;
            Self::past_preset(opening);
        }
    }

    /// 选好预设以后的那一步：后面还有 shell 集成那一步的先到那一步（2026-11-30 帮手一百零五），没有的到完成那一屏。
    #[optimize(size)]
    fn past_preset(opening: &mut Opening) {
        opening.step = match opening.shell {
            Some(_) => Step::Shell,
            None => Step::Done,
        };
    }

    /// 把默认预设设成 `name`（不在状态行说，开头里当场看得见）。交回排给了写线程、还没写完（写完才往下走）。
    #[optimize(size)]
    fn set_default_preset(&mut self, name: &str) -> bool {
        let edit = Edit::Set(DEFAULT.to_string(), Value::Text(name.to_string().into()));
        if let Err(why) = self.save_edits(vec![edit], None, writer::After::Quiet) {
            let said = crate::settings::texts::fill(&self.texts.failed, &[("why", &why)]);
            self.status = Some((said, crate::settings::Tone::Bad));
            return false;
        }
        self.writer.busy()
    }
}
