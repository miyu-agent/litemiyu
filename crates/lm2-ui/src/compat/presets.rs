//! 预设的名字和列表：界面的命令列表、`/new <预设名>`、侧边栏照它写名字。名字、写法、读配置都用内核那一份（`lm2_core::presets`，
//! CL-2 起：原来这里另读一遍，名单里改过名的旧键不换成新键，和内核用的不一样）；这里只留界面要的 [`Listed`] 和它的几个问法。

use lm2_core::setup::Paths;
use lm2_core::toml;

pub use lm2_core::presets::{BARE, DEFAULT, FULL, NAME_CHARS, Pin, valid_name};

/// 配置里的预设（旧的 `Listed`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listed {
    /// 默认预设的名字（没写的是 `full`）。
    pub default: String,
    /// 自己定义的，照名字排。
    pub custom: Vec<Pin>,
}

impl Listed {
    /// 有这个名字的预设（连自带的两个）。
    #[optimize(size)]
    pub fn has(&self, name: &str) -> bool {
        name == FULL || name == BARE || self.custom.iter().any(|pin| pin.name == name)
    }

    /// 写的默认预设已经没了。
    #[optimize(size)]
    pub fn default_missing(&self) -> bool {
        !self.has(&self.default)
    }

    /// 实际用的默认预设：没了的照全部功能。
    #[optimize(size)]
    pub fn effective_default(&self) -> &str {
        match self.default_missing() {
            true => FULL,
            false => &self.default,
        }
    }

    /// 全部名字：自带的两个在前。
    #[optimize(size)]
    pub fn names(&self) -> impl Iterator<Item = &str> {
        [FULL, BARE]
            .into_iter()
            .chain(self.custom.iter().map(|pin| pin.name.as_str()))
    }
}

/// 照这一刻的 `config.toml` 列预设；读不了、写坏了的当没写（同旧的）。
#[optimize(size)]
pub fn read(paths: &Paths) -> Listed {
    let text = std::fs::read_to_string(paths.config_file()).unwrap_or_default();
    listed(text.trim_start_matches('\u{feff}'))
}

/// 照配置的原文列预设（内核的 `lm2_core::presets::listed`）；写坏了的当没写。
#[optimize(size)]
pub fn listed(text: &str) -> Listed {
    let Ok(doc) = toml::parse(text) else {
        return Listed {
            default: FULL.to_string(),
            custom: Vec::new(),
        };
    };
    let (default, custom) = lm2_core::presets::listed(&doc);
    Listed { default, custom }
}

#[cfg(test)]
mod tests {
    use super::{FULL, listed};

    #[test]
    fn presets_in_the_config_are_listed_by_name() {
        let text = "[sessions]\ndefault = \"x\"\n\n[presets.x]\nunlisted = \"off\"\nfeatures.shell = true\n\n[presets.y]\nfeatures.read = true\n";
        let found = listed(text);
        assert_eq!(found.default, "x");
        assert_eq!(found.custom.len(), 1, "没写 unlisted 的不算");
        assert_eq!(found.custom[0].features.get("shell"), Some(&true));
        assert_eq!(found.effective_default(), "x");
        assert_eq!(listed("[broken").effective_default(), FULL);
    }

    /// P1（CL-2）：界面列的预设和内核实际用的一样：名单里改过名的旧键（`edit`、`skill-web`、`env-memory`）照内核换成新键
    /// （`lm2_core::presets::renamed`）。
    #[test]
    fn presets_are_listed_as_the_core_uses_them() {
        let text = "[sessions]\ndefault = \"旧😀\"\n\n[presets.\"旧😀\"]\nunlisted = \"on\"\nfeatures.edit = false\nfeatures.skill-web = false\nfeatures.env-memory = false\nfeatures.view = true\n";
        let shown = listed(text);
        let doc = lm2_core::toml::parse(text).expect("读得懂");
        let (default, used) = lm2_core::presets::listed(&doc);
        assert_eq!(shown.default, default);
        let shown: Vec<_> = shown
            .custom
            .iter()
            .map(|pin| (&pin.name, pin.unlisted, &pin.features))
            .collect();
        let used: Vec<_> = used
            .iter()
            .map(|pin| (&pin.name, pin.unlisted, &pin.features))
            .collect();
        assert_eq!(shown, used, "界面列的和内核用的不一样");
    }

    #[test]
    fn an_unlisted_value_other_than_on_or_off_is_no_preset() {
        let text = "[presets.\"命令🐚\"]\nunlisted = \"maybe\"\nfeatures.shell = true\n";
        assert!(listed(text).custom.is_empty(), "写错 unlisted 的整份不算");
    }
}
