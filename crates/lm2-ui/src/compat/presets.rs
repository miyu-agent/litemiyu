//! 预设的名字和列表（旧 `lm-engine/src/presets.rs`、`lm-kernel/src/policy/preset.rs` 的 `PresetPin`）：预设是阶段 3 的功能
//! （P7），界面的命令列表、`/new <预设名>`、侧边栏照它写名字。这里只留界面读的：自带的两个名字、默认预设那一项的键、列出
//! 配置里写的预设。读法照旧：`[presets.<名字>]` 的 `unlisted`（`"on"` 是不列出的工具也开）和 `features.<名字>`（开关）。

use std::collections::BTreeMap;

use lm2_core::setup::Paths;
use lm2_core::toml;

/// 全部功能（自带）。
pub const FULL: &str = "full";
/// 无功能（自带）。
pub const BARE: &str = "bare";
/// 默认预设的键。
pub const DEFAULT: &str = "sessions.default";
/// 预设名最长几个字（旧 `lm-engine/src/presets.rs` 的 `NAME_CHARS`）。
pub const NAME_CHARS: usize = 32;

/// 一个自己定义的预设（旧内核 `policy/preset.rs` 的 `PresetPin`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetPin {
    /// 名字。
    pub name: String,
    /// 没列出的功能也开。
    pub unlisted: bool,
    /// 列出来的功能：编号到开关。
    pub features: BTreeMap<String, bool>,
}

/// 配置里的预设（旧的 `Listed`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listed {
    /// 默认预设的名字（没写的是 `full`）。
    pub default: String,
    /// 自己定义的，照名字排。
    pub custom: Vec<PresetPin>,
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

/// 预设名写得对：不空、不太长、不以 `-` 开头、没有点和空白、不是自带的两个。
#[optimize(size)]
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= NAME_CHARS
        && !name.starts_with('-')
        && !name
            .chars()
            .any(|c| c == '.' || c.is_whitespace() || c.is_control())
        && name != FULL
        && name != BARE
}

/// 照这一刻的 `config.toml` 列预设；读不了、写坏了的当没写（同旧的）。
#[optimize(size)]
pub fn read(paths: &Paths) -> Listed {
    let text = std::fs::read_to_string(paths.config_file()).unwrap_or_default();
    listed(text.trim_start_matches('\u{feff}'))
}

/// 照配置的原文列预设。
#[optimize(size)]
pub fn listed(text: &str) -> Listed {
    let Ok(doc) = toml::parse(text) else {
        return Listed {
            default: FULL.to_string(),
            custom: Vec::new(),
        };
    };
    let default = doc
        .str(&["sessions", "default"])
        .unwrap_or(FULL)
        .to_string();
    let mut found: BTreeMap<String, (Option<bool>, BTreeMap<String, bool>)> = BTreeMap::new();
    for (path, value) in &doc.entries {
        match (path.as_slice(), value) {
            ([presets, name, unlisted], toml::Value::Str(text))
                if presets == "presets" && unlisted == "unlisted" =>
            {
                // 同旧程序（`ON_OFF`）：只认 `on`、`off`；别的值这一项当没写，整份预设不算。
                let on = match text.as_str() {
                    "on" => Some(true),
                    "off" => Some(false),
                    _ => None,
                };
                found.entry(name.clone()).or_default().0 = on;
            }
            ([presets, name, features, feature], toml::Value::Bool(on))
                if presets == "presets" && features == "features" =>
            {
                found
                    .entry(name.clone())
                    .or_default()
                    .1
                    .insert(feature.clone(), *on);
            }
            _ => {}
        }
    }
    let custom = found
        .into_iter()
        .filter(|(name, _)| valid_name(name))
        .filter_map(|(name, (unlisted, features))| {
            Some(PresetPin {
                name,
                unlisted: unlisted?,
                features,
            })
        })
        .collect();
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

    #[test]
    fn an_unlisted_value_other_than_on_or_off_is_no_preset() {
        let text = "[presets.\"命令🐚\"]\nunlisted = \"maybe\"\nfeatures.shell = true\n";
        assert!(listed(text).custom.is_empty(), "写错 unlisted 的整份不算");
    }
}
