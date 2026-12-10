//! 配置界面的「预设」页要的几样（旧 `lm-engine/src/presets.rs` 的 `NAME_CHARS`、`TOOLS`、`custom`、`unlisted_key`、`feature_key`、
//! `written`、`removed`，旧内核 `policy/preset.rs` 的 `PresetPin::on`）。预设本身（名字、列表）在 [`crate::compat::presets`]。

use std::collections::BTreeMap;

use crate::compat::presets::{DEFAULT, PresetPin, valid_name};

/// 预设名最长几个字：预设页填名字的窗照它说（同 `valid_name` 查的那一个）。
pub use crate::compat::presets::NAME_CHARS;

/// 内置工具的编号（旧 `TOOLS`，预设的窗照它列内置工具那一组）。
pub const TOOLS: [&str; 12] = [
    "read",
    "write",
    "edit",
    "shell",
    "jobs",
    "ask_user",
    "subagent",
    "schedule_wakeup",
    "history",
    "sessions",
    "send_message",
    "session_usage",
];

impl PresetPin {
    /// 这个预设里功能 `feature` 开不开：名单里写了的照写的，没写的照 `unlisted`；「注入环境信息」那一组的（[`FACTS`]）和「记忆」
    /// （[`MEMORY`]）没写的一律开着（`lm2_core::presets::Pin::tells`、`remembers`，不跟 `unlisted`）。
    #[optimize(size)]
    pub fn on(&self, feature: &str) -> bool {
        let unlisted = self.unlisted || FACTS.contains(&feature) || feature == MEMORY;
        self.features.get(feature).copied().unwrap_or(unlisted)
    }
}

/// 「记忆」那一项的键，和这一步以前「注入环境信息」里「记忆的索引」的旧键（2026-11-30，读进来当成新的，[`custom`]）。
pub use lm2_core::presets::{MEMORY, OLD_MEMORY};

/// 「注入环境信息」那一组的几项的键（`lm2_core::presets::Fact::ALL` 的 `key`，照它的先后）。
pub const FACTS: [&str; 7] = [
    lm2_core::presets::Fact::ALL[0].key(),
    lm2_core::presets::Fact::ALL[1].key(),
    lm2_core::presets::Fact::ALL[2].key(),
    lm2_core::presets::Fact::ALL[3].key(),
    lm2_core::presets::Fact::ALL[4].key(),
    lm2_core::presets::Fact::ALL[5].key(),
    lm2_core::presets::Fact::ALL[6].key(),
];

/// 照最终值列自己定义的预设（旧 `custom`；同 [`listed`] 的读法，没写 `unlisted` 的不算）。名单里旧的键 [`OLD_MEMORY`] 换成
/// [`MEMORY`]（同引擎 `lm2_core::presets::listed`），窗里改这一项时去掉旧的键（[`memory_edits`]）。
#[optimize(size)]
pub fn custom(values: &crate::compat::config::Values) -> Vec<PresetPin> {
    use crate::compat::config::Value;
    use crate::compat::config::key::{fit, split};
    let mut found: BTreeMap<String, (Option<bool>, BTreeMap<String, bool>)> = BTreeMap::new();
    for real in values.keys() {
        let Some(segments) = split(real) else {
            continue;
        };
        match (fit("presets.<name>.unlisted", &segments), values.get(real)) {
            (Some(mut names), Some(Value::Text(text))) => {
                if let Some(name) = names.pop() {
                    found.entry(name).or_default().0 = Some(text.as_ref() == "on");
                }
                continue;
            }
            (Some(_), _) => continue,
            _ => {}
        }
        if let (Some(names), Some(Value::Bool(on))) = (
            fit("presets.<name>.features.<name>", &segments),
            values.get(real),
        ) && let [name, feature] = names.as_slice()
        {
            found
                .entry(name.clone())
                .or_default()
                .1
                .insert(feature.clone(), *on);
        }
    }
    found
        .into_iter()
        .filter(|(name, _)| valid_name(name))
        .filter_map(|(name, (unlisted, mut features))| {
            lm2_core::presets::renamed(&mut features);
            Some(PresetPin {
                name,
                unlisted: unlisted?,
                features,
            })
        })
        .collect()
}

/// 预设 `name` 的 `unlisted` 那一项的键。
#[optimize(size)]
pub fn unlisted_key(name: &str) -> String {
    crate::compat::config::key::fill("presets.<name>.unlisted", &[name])
}

/// 预设 `name` 里功能 `feature` 那一项的键。
#[optimize(size)]
pub fn feature_key(name: &str, feature: &str) -> String {
    crate::compat::config::key::fill("presets.<name>.features.<name>", &[name, feature])
}

/// 写一个预设要改的几项。
#[optimize(size)]
pub fn written(pin: &PresetPin) -> Vec<crate::compat::settings::Edit> {
    use crate::compat::config::Value;
    use crate::compat::settings::Edit;
    let unlisted = if pin.unlisted { "on" } else { "off" };
    std::iter::once(Edit::Set(
        unlisted_key(&pin.name),
        Value::Text(unlisted.into()),
    ))
    .chain(
        pin.features
            .iter()
            .map(|(feature, on)| Edit::Set(feature_key(&pin.name, feature), Value::Bool(*on))),
    )
    .collect()
}

/// 删掉一个预设要改的几项：它是默认预设（`default`）的，默认预设那一项也删掉。记忆那一项连旧的键一起删（[`custom`] 换过名）。
#[optimize(size)]
pub fn removed(pin: &PresetPin, default: &str) -> Vec<crate::compat::settings::Edit> {
    use crate::compat::settings::Edit;
    let mut edits: Vec<Edit> = pin
        .features
        .keys()
        .map(|feature| Edit::Unset(feature_key(&pin.name, feature)))
        .collect();
    if pin.features.contains_key(MEMORY) {
        edits.push(Edit::Unset(feature_key(&pin.name, OLD_MEMORY)));
    }
    edits.push(Edit::Unset(unlisted_key(&pin.name)));
    if default == pin.name {
        edits.push(Edit::Unset(DEFAULT.to_string()));
    }
    edits
}

/// 预设 `name` 的「记忆」改成 `on` 要改的几项：开着的去掉这一项（没写的开着），关着的写 `false`；旧的键一起去掉（2026-11-30）。
#[optimize(size)]
pub fn memory_edits(name: &str, on: bool) -> Vec<crate::compat::settings::Edit> {
    use crate::compat::config::Value;
    use crate::compat::settings::Edit;
    let key = feature_key(name, MEMORY);
    vec![
        match on {
            true => Edit::Unset(key),
            false => Edit::Set(key, Value::Bool(false)),
        },
        Edit::Unset(feature_key(name, OLD_MEMORY)),
    ]
}
