//! 预设在引擎线程里的几件事（阶段 3 P7，照 litemiyu `02f0b081` 的 `core/engine/presets.rs`）：给 `/preset` 的框列预设、把一个
//! 记成默认预设、删掉一个；开会话时定下用哪个；告诉界面正在说话的会话钉着哪个预设。
//!
//! 列、写都照配置文件，不用先开会话（同列会话）：写用配置服务（[`crate::compat::settings`]，同配置界面），只动那几行。会话钉着的
//! 预设记在它的 `meta.json` 里（[`lm2_core::presets::Chosen`]），预设后来改了、删了，会话照旧，界面写「已修改」「已删除」。

use lm2_core::presets::{self, Chosen, Compared};
use lm2_core::setup::Paths;

use super::{Engine, Update};
use crate::compat::settings::{Edit, Settings};
use crate::core::{PinState, Pinned};

/// 配置文件读成的样子（读不了、写坏了的当没写，同旧程序）。
fn doc(paths: &Paths) -> lm2_core::toml::Doc {
    let text = std::fs::read_to_string(paths.config_file()).unwrap_or_default();
    lm2_core::toml::parse(text.trim_start_matches('\u{feff}')).unwrap_or_default()
}

/// 新会话用哪个：给了名字的照名字（`/new <名字>`、`--preset`；名字已经查过，这时没了的照全部功能），没给的照默认预设；交回它和
/// 「默认预设写的名字现在没有」（照全部功能开了，第一句话以后提示）。
pub(super) fn chosen_for(paths: &Paths, name: Option<&str>) -> (Chosen, bool) {
    // 应急模式不读配置（阶段 3 的 P14）：只有自带的两个，没给的是全部功能。
    if lm2_core::rescue::on() {
        let chosen = match name {
            Some(presets::BARE) => Chosen::Bare,
            _ => Chosen::Full,
        };
        return (chosen, false);
    }
    let doc = doc(paths);
    match name {
        Some(name) => (presets::choose(&doc, name).unwrap_or_default(), false),
        None => {
            let (chosen, missing) = presets::default_of(&doc);
            (chosen, missing.is_some())
        }
    }
}

impl Engine {
    /// 列预设：照这一刻的配置文件读，交回界面。
    pub(super) fn presets(&self) {
        // 应急模式不读不写配置、不说钉着哪个（同旧程序，阶段 3 的 P14）。
        if lm2_core::rescue::on() {
            return;
        }
        let listed = Paths::from_env()
            .map(|paths| crate::compat::presets::read(&paths))
            .unwrap_or_default();
        self.report(Update::Presets(listed));
    }

    /// 把预设 `name` 记成默认预设。
    pub(super) fn preset_default(&self, name: String) {
        let written = self.write_presets(move |_| {
            vec![Edit::Set(
                presets::DEFAULT.to_owned(),
                crate::compat::config::Value::Text(name.into()),
            )]
        });
        // 写成了界面才说「已设为默认」，写不成的照实说（PK-1：原来界面先说了设成了，写不成的另报「无法继续运行」）。
        self.report(Update::DefaultWritten(written));
    }

    /// 删掉自己定义的预设 `name`：它正好是默认预设的，默认预设回到全部功能。
    pub(super) fn preset_delete(&self, name: String) {
        let written = self.write_presets(move |listed| {
            listed
                .custom
                .iter()
                .find(|pin| pin.name == name)
                .map(|pin| crate::compat::settings::presets::removed(pin, &listed.default))
                .unwrap_or_default()
        });
        if let Err(why) = written {
            self.report(Update::Failed(why));
        }
    }

    /// 把说过话的会话当场换到预设 `name`（2026-11-30，`/preset` 的回车、`s`）：照这一刻的配置找到那一张，交给会话线程排在在跑的
    /// 那一轮后面办（同换模型，`session/switch.rs`）。配置里没有了的照「没有预设」拒；还没开会话的不办（界面那时走
    /// [`super::Command::New`]）。
    pub(super) fn preset_switch(&self, name: String, default: bool, how: crate::core::Switch) {
        let Some(live) = &self.live else {
            return;
        };
        let chosen = Paths::from_env()
            .ok()
            .and_then(|paths| presets::choose(&doc(&paths), &name));
        match chosen {
            Some(chosen) => live.hand_switch(super::Job::Preset(Box::new(chosen), default, how)),
            None => self.report(Update::Refused {
                reason: None,
                message: format!("no preset {name}"),
            }),
        }
    }

    /// 照这一刻的配置文件算出要改的几项、写进去，再交一次列表和会话钉着的那一个；交回写成了没有（写不成的带原因）。
    fn write_presets(
        &self,
        edits: impl FnOnce(&crate::compat::presets::Listed) -> Vec<Edit>,
    ) -> Result<(), String> {
        // 应急模式不读不写配置、不说钉着哪个（同旧程序，阶段 3 的 P14）。
        if lm2_core::rescue::on() {
            return Ok(());
        }
        let written = Paths::from_env().and_then(|paths| {
            let edits = edits(&crate::compat::presets::read(&paths));
            Settings::new(paths, |name| std::env::var(name).ok())
                .set(&edits)
                .map(|_| ())
                .map_err(|e| e.to_string())
        });
        self.presets();
        self.tell_preset();
        written
    }

    /// 告诉界面正在说话的会话钉着哪个预设：开了会话、打开了旧会话、改了预设以后各说一次。自己定义的和这一刻配置里同名的那一张
    /// 比：改过了、没有了的照实说。没有会话的不说。
    pub(super) fn tell_preset(&self) {
        // 应急模式不读不写配置、不说钉着哪个（同旧程序，阶段 3 的 P14）。
        if lm2_core::rescue::on() {
            return;
        }
        let (Some(live), Ok(paths)) = (&self.live, Paths::from_env()) else {
            return;
        };
        let chosen = live.ctx().preset();
        let state = match presets::compare(&chosen, &doc(&paths)) {
            Compared::Same => PinState::Same,
            Compared::Changed => PinState::Changed,
            Compared::Gone => PinState::Gone,
        };
        self.report(Update::Preset(Pinned {
            name: chosen.name().to_owned(),
            state,
        }));
    }
}
