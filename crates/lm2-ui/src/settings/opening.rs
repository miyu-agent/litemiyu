//! 第一次运行的开头（照 Miyu 终端第一次打开的引导 `oobe/` 搬）：没有配置文件、或者上次没走完时起来就进这里。先后：
//! 操作方式 → 图标 → 模型 → AI 提示词（`opening/prompt.rs`，2026-11-30）→ 用户身份（`opening/profile.rs`，
//! 2026-11-28）→ 选择预设（`opening/preset.rs`，2026-11-30）→ shell 集成（`opening/shell.rs`，
//! 2026-11-30，只在能装又没装时出现）→ 完成，「按 Enter 开始对话」进对话。第一步按 `Esc` 退出程序，下次起来还从
//! 这里开始（状态目录里的记号，`startup::opening_mark`）。
//!
//! 不搬的步（Miyu 有、LiteMiyu 没有这些功能）：欢迎页（吉祥物、星点动画）、货币、人格、语义模型（预设那一步 2026-11-30 加上了）；完成那一屏的
//! 星点。Miyu 的「语言」「配色方案」两步 LiteMiyu 也不要（项目主人 2026-12-08，为了减小体积）：界面语言跟随系统，配色跟随终端
//! （读不到终端的颜色时用 Tokyo Night），两样都在配置界面里改。
//! 接模型那一步在 `opening/model.rs`；操作方式、图标照 Miyu `oobe/mod.rs` 的 `pick_key`。

mod field;
pub mod model;
pub mod more;
mod nav;
pub mod preset;
pub mod profile;
pub mod prompt;
pub mod shell;
mod start;
mod steps;
mod words;

use crate::term::event::{KeyCode, KeyEvent};

pub use field::{DOT, Field, unlink};
pub use model::{Form, ModelStep, Phase, Row, Slot};
use nav::Nav;
pub use words::{DoneTexts, KeyTexts};

use super::{Outcome, Settings};
use crate::config::texts;

/// 走到哪一步（Miyu `oobe/step.rs`，只留 LiteMiyu 有的）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// 你喜欢的操作方式。
    Keys,
    /// 图标。
    Icons,
    /// 接模型。
    Model,
    /// AI 提示词（可以不改）。
    Prompt,
    /// 用户身份（可以跳过）。
    Profile,
    /// 选择预设。
    Preset,
    /// shell 集成（只在能装又没装时出现，`opening/shell.rs`）。
    Shell,
    /// 完成。
    Done,
}

impl Step {
    /// 进度那一行里第几步；完成那一屏不画进度。
    #[optimize(size)]
    pub fn index(self) -> Option<usize> {
        match self {
            Step::Keys => Some(0),
            Step::Icons => Some(1),
            Step::Model => Some(2),
            Step::Prompt => Some(3),
            Step::Profile => Some(4),
            Step::Preset => Some(5),
            Step::Shell => Some(6),
            Step::Done => None,
        }
    }

    #[optimize(size)]
    fn next(self) -> Step {
        match self {
            Step::Keys => Step::Icons,
            Step::Icons => Step::Model,
            Step::Model => Step::Prompt,
            Step::Prompt => Step::Profile,
            Step::Profile => Step::Preset,
            Step::Preset => Step::Shell,
            Step::Shell | Step::Done => Step::Done,
        }
    }

    #[optimize(size)]
    fn previous(self) -> Step {
        match self {
            Step::Keys | Step::Icons => Step::Keys,
            Step::Model => Step::Icons,
            Step::Prompt => Step::Model,
            Step::Profile => Step::Prompt,
            Step::Preset => Step::Profile,
            Step::Shell => Step::Preset,
            Step::Done => Step::Shell,
        }
    }
}

/// 一步交回的（Miyu `Move`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    /// 留在这一步。
    Stay,
    /// 下一步。
    Next,
    /// 上一步。
    Back,
}

/// 选一行的一步（Miyu `oobe/pick.rs`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pick {
    /// 一行行。
    pub rows: Vec<String>,
    /// 选着第几行。
    pub selected: usize,
}

impl Pick {
    /// 这几行，选着第 `selected` 行（超出的停在最后一行）。
    #[optimize(size)]
    pub fn new(rows: Vec<String>, selected: usize) -> Self {
        let selected = selected.min(rows.len().saturating_sub(1));
        Self { rows, selected }
    }

    /// 上下挪（vim 的 `j` `k` 也认）：挪了交回真，别的键交回假。
    #[optimize(size)]
    pub fn key(&mut self, key: KeyEvent) -> bool {
        let last = self.rows.len().saturating_sub(1);
        match nav::plain(key) {
            Some(Nav::Up) => self.selected = self.selected.saturating_sub(1),
            Some(Nav::Down) => self.selected = (self.selected + 1).min(last),
            _ => return false,
        }
        true
    }
}

/// 操作方式那一步的两行（`tui.keys`，Miyu `KEY_MODES`）。
pub const KEY_MODES: [&str; 2] = ["arrows", "vim"];

/// 图标那一步的两行（`tui.icons`，Miyu `ICON_SETS`）。
pub const ICON_SETS: [&str; 2] = ["nerd", "plain"];

/// 开头走到哪。
#[derive(Debug)]
pub struct Opening {
    /// 第几步。
    pub step: Step,
    /// 操作方式那一步。
    pub keys: Pick,
    /// 图标那一步。
    pub icons: Pick,
    /// 接模型那一步。
    pub model: ModelStep,
    /// AI 提示词那一步光标在哪一格。
    pub prompt: prompt::PromptSlot,
    /// 用户身份那一步光标在哪一格。
    pub profile: profile::ProfileSlot,
    /// 选择预设那一步光标在第几行（[`Settings::preset_rows`]）。
    pub preset: usize,
    /// 选择预设那一步在新建预设（填名字的窗、这个预设的窗开着）。
    pub preset_making: bool,
    /// 选择预设那一步把默认预设排给写线程了、还没写完（Miyu `oobe/preset.rs` 等 `config.set` 回来才往下走）：写完才进下一步。
    pub preset_saving: bool,
    /// shell 集成那一步（`opening/shell.rs`）：不出现的是 `None`。
    pub shell: Option<shell::ShellPick>,
}

texts! {
    /// 操作方式那一步的字。
    #[derive(Debug, Clone)]
    pub struct ControlsTexts {
        /// 标题。
        pub title: String,
        /// 说明。
        pub sub: String,
        /// 方向键。
        pub arrows: String,
        /// 方向键后面暗色的一句。
        pub arrows_note: String,
        /// Vim。
        pub vim: String,
        /// Vim 后面暗色的一句。
        pub vim_note: String,
    }
}

texts! {
    /// 图标那一步的字。
    #[derive(Debug, Clone)]
    pub struct IconsTexts {
        /// 标题。
        pub title: String,
        /// 说明。
        pub sub: String,
        /// 看得到图标。
        pub yes: String,
        /// 是方块或者乱码。
        pub no: String,
    }
}

texts! {
    /// 接模型那一步的字（Miyu `oobe.model`）。
    #[derive(Debug, Clone)]
    pub struct ModelTexts {
        /// 选一家：标题。
        pub title: String,
        /// 选一家：说明。
        pub sub: String,
        /// 找到了环境变量里的 key。
        pub found: String,
        /// 配置里已经有了。
        pub configured: String,
        /// 段名「其他」。
        pub other: String,
        /// 更多供应商…
        pub more: String,
        /// 「更多供应商…」浮窗的标题。
        pub more_title: String,
        /// 浮窗里搜索那一格空着、在搜时暗色写的。
        pub more_search: String,
        /// 浮窗里一家都对不上。
        pub no_match: String,
        /// 自定义…
        pub custom: String,
        /// 自定义后面暗色的一句。
        pub custom_note: String,
        /// 已经有主对话模型：标题。
        pub ready_title: String,
        /// 「已配置：{name}」。
        pub ready: String,
        /// 使用。
        pub keep: String,
        /// 更换。
        pub change: String,
        /// 密钥。
        pub key: String,
        /// 「来自环境变量 {env}」。
        pub key_env: String,
        /// 无需密钥。
        pub key_none: String,
        /// 请填写密钥。
        pub key_needed: String,
        /// ID。
        pub id: String,
        /// ID 写法不对。
        pub id_bad: String,
        /// ID 已有。
        pub id_taken: String,
        /// 仍然保存。
        pub save_anyway: String,
        /// 仍然保存前要填模型名。
        pub model_for_save: String,
        /// 模型名下面：会真发一句。
        pub cost: String,
        /// 选了一家：说明。
        pub key_sub: String,
        /// 显示名称。
        pub name: String,
        /// 显示名称空着时暗色写的。
        pub name_hint: String,
        /// 地址。
        pub url: String,
        /// 地址写法不对。
        pub url_bad: String,
        /// 接口。
        pub driver: String,
        /// 三种接口的名字。
        pub drivers: [String; 3],
        /// 正在连接…
        pub testing: String,
        /// 「连接成功，找到 {count} 个模型」。
        pub connected: String,
        /// 「连接成功：{model} 可以用」。
        pub connected_request: String,
        /// 选模型：说明。
        pub pick_sub: String,
        /// 列不出模型：请填模型名。
        pub no_list: String,
        /// 模型名。
        pub model_name: String,
        /// 模型名空着时暗色写的。
        pub model_example: String,
        /// 「连接失败（{stage}）：{message}」。
        pub failed: String,
        /// 搜索模型。
        pub search: String,
        /// 「/ 搜索」。
        pub search_cue: String,
        /// 「↑ 还有 {n} 个」。
        pub more_above: String,
        /// 「↓ 还有 {n} 个」。
        pub more_below: String,
        /// 正在保存…
        pub saving: String,
        /// 测试连接。
        pub test: String,
        /// 自定义：标题。
        pub custom_title: String,
        /// 自定义：说明。
        pub custom_sub: String,
        /// 没通在哪一步：获取模型列表、发送请求、配置。
        pub stages: [String; 3],
    }
}

texts! {
    /// 开头的字（照 Miyu 终端 `text/<语言>.json` 的 `oobe`）。
    #[derive(Debug, Clone)]
    pub struct OpeningTexts {
        /// 进度那一行的七步（shell 集成那一步不出现时不画最后一个）。
        pub steps: [String; 7],
        /// 操作方式。
        pub controls: ControlsTexts,
        /// 图标。
        pub icons: IconsTexts,
        /// 接模型。
        pub model: ModelTexts,
        /// AI 提示词。
        pub prompt: prompt::PromptStepTexts,
        /// 用户身份。
        pub profile: profile::ProfileStepTexts,
        /// 选择预设。
        pub preset: preset::PresetStepTexts,
        /// shell 集成。
        pub shell: shell::ShellStepTexts,
        /// 完成。
        pub done: DoneTexts,
        /// 按键提示。
        pub keys: KeyTexts,
    }
}

impl Settings {
    /// 开头里按一个键（窗都关着时）。
    #[optimize(size)]
    pub(super) fn opening_key(&mut self, key: KeyEvent) -> Outcome {
        let Some(mut opening) = self.opening.take() else {
            return Outcome::Stay;
        };
        let moved = match opening.step {
            Step::Keys | Step::Icons => self.opening_pick_key(&mut opening, key),
            Step::Model => self.model_key(&mut opening, key),
            Step::Prompt => self.prompt_step_key(&mut opening, key),
            Step::Profile => self.profile_key(&mut opening, key),
            Step::Preset => self.preset_step_key(&mut opening, key),
            Step::Shell => self.shell_step_key(&mut opening, key),
            Step::Done => {
                if key.code == KeyCode::Enter {
                    return self.opening_done();
                }
                Move::Stay
            }
        };
        if moved == Move::Back && opening.step == Step::Keys {
            return Outcome::Quit;
        }
        match moved {
            Move::Stay => {}
            Move::Next => opening.step = opening.step.next(),
            Move::Back => opening.step = opening.step.previous(),
        }
        // shell 集成那一步不出现的：往前、往后都跨过去。
        if opening.step == Step::Shell && opening.shell.is_none() {
            opening.step = match moved {
                Move::Back => Step::Preset,
                _ => Step::Done,
            };
        }
        if moved != Move::Stay {
            self.status = None;
        }
        // 走到接模型那一步（LM-9）：要用到目录了，缓存里没有、旧了的在后台取（在取、取完的那一句画在几家上面）。
        let model = opening.step == Step::Model;
        if self.opening.is_none() {
            self.opening = Some(opening);
        }
        if model {
            self.want_catalog();
        }
        Outcome::Stay
    }
}

#[cfg(test)]
mod tests;
