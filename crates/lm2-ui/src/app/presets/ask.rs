//! `/preset` 里说过话的会话当场换预设（2026-11-30 项目主人）：有可压缩的内容的先问一句，换成了以后的提示；空格看一个预设的
//! 详细内容。
//!
//! 问的那一句画在 `/preset` 的框的位置（照 Miyu 终端改了正在用的预设时问的那一个框：框不写标题，放不下的折行，下面一行一个
//! 选项，光标停在头一个，`j`、`k` 也挪）：「会话中切换预设会导致缓存断裂，确认要继续吗？」，三个选项「确认」「压缩并切换」
//! 「取消」。有没有可压缩的内容由会话线程照 `/compact` 的同一个判断定（`core/engine/session/switch.rs`）：没有的不问、当场换，
//! 有的交回 [`Update::PresetAsk`](crate::core::Update::PresetAsk)，这里开这个框。`Enter` 选光标那一项（点一下同），`Esc` 同「取消」：
//! 回到列表，什么都不变（回车按的连默认预设也不改）。
//!
//! 空格：开配置界面「预设」那一页的窗，只看不改（Miyu 第一次引导里「选择预设」那一步空格开的浮窗：开着的 `[*]`、关着的
//! `[ ]` 暗着，`j` `k` 上下，空格、`Esc` 关）；关了回到这个框，光标停在原来那一行。

use crate::term::event::{KeyCode, KeyEvent};

use super::{App, Command, Panel, PresetList, Switch};

/// 在问要不要当场换。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asking {
    /// 要换成的预设。
    pub name: String,
    /// 回车按的（换成了以后设成默认预设）。
    pub default: bool,
    /// 光标停在第几个选项：确认、压缩并切换、取消。
    pub selected: usize,
}

/// 几个选项。
pub const CHOICES: usize = 3;

impl App {
    /// 会话线程说这个会话有可压缩的内容：在 `/preset` 的框的位置问（框关着的重新开）。
    pub(super) fn preset_ask(&mut self, name: String, default: bool) {
        let kept = self.boxes.presets.take().unwrap_or_default();
        self.boxes.presets = Some(PresetList {
            asking: Some(Asking {
                name,
                default,
                selected: 0,
            }),
            ..kept
        });
        self.boxes.panel = Some(Panel::Presets);
    }

    /// 当场换成了：回车按的接着设成默认预设，写成了才提示（`defaults.rs`，PK-1）；`s` 的当场提示一句（正文那一行旁白由推送写）。
    pub(super) fn preset_switched(&mut self, name: &str, default: bool) {
        let texts = &self.config.text().presets;
        let said = match default {
            true => &texts.default_set_switched,
            false => &texts.switched,
        };
        let said = said.replace("{name}", &self.preset_shown(name));
        if default {
            self.link
                .core
                .send(Command::PresetDefault(name.to_string()));
            return self.default_asked(Some(said), true);
        }
        self.hint(said, true);
    }

    /// 问着的时候的按键：上下挪，`Enter` 选，`Esc` 同「取消」。
    pub(super) fn asking_key(&mut self, key: KeyEvent) {
        let Some(asking) = self.boxes.presets.as_mut().and_then(|l| l.asking.as_mut()) else {
            return;
        };
        match key.code {
            KeyCode::Up => asking.selected = asking.selected.saturating_sub(1),
            KeyCode::Down => asking.selected = (asking.selected + 1).min(CHOICES - 1),
            KeyCode::Enter => self.asking_choose(),
            KeyCode::Esc => self.asking_cancel(),
            _ => {}
        }
    }

    /// 选了光标那一项：「确认」当场换，「压缩并切换」先压再换（都关框，交引擎），「取消」回到列表。
    pub(super) fn asking_choose(&mut self) {
        let Some(asking) = self.boxes.presets.as_ref().and_then(|l| l.asking.clone()) else {
            return;
        };
        let how = match asking.selected {
            0 => Switch::Now,
            1 => Switch::Compact,
            _ => return self.asking_cancel(),
        };
        self.boxes.panel = None;
        self.boxes.presets = None;
        self.link.core.send(Command::PresetSwitch {
            name: asking.name,
            default: asking.default,
            how,
        });
    }

    /// 「取消」、`Esc`：不换，回到列表，光标停在问的那一个上（列表重新要一次）。
    fn asking_cancel(&mut self) {
        let name = self
            .boxes
            .presets
            .as_mut()
            .and_then(|l| l.asking.take())
            .map(|a| a.name);
        self.open_presets_at(name);
    }

    /// 空格：看选中的那一个的详细内容（配置界面「预设」那一页的窗，只看不改）。
    pub(super) fn preset_view(&mut self) {
        let Some(name) = self.boxes.presets.as_ref().and_then(PresetList::picked) else {
            return;
        };
        self.open_preset_page(crate::embed::Page::PresetView(name));
    }
}
