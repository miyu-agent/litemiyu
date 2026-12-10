//! 技能（替旧 `lm-engine/src/skills.rs`、`skills/switches.rs`，旧内核 `policy/skill.rs` 的 `SkillHead`、`feature_id`）：配置界面的
//! 技能页、预设的窗要列找得到的技能。找技能、读 `SKILL.md` 的开头是主干的 [`lm2_core::skills`]（阶段 3 的 P10），这里换成界面用的
//! 几格。技能、MCP 的全局开关（配置里的 `features.<编号>`）是读配置，照旧读（[`switches`]）。

use std::collections::BTreeMap;
use std::path::PathBuf;

use lm2_core::setup::Paths;

/// 技能的开头（旧 `SkillHead` 里界面用的几格）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillHead {
    /// 名字。
    pub name: String,
    /// 一句说明。
    pub description: String,
    /// 各语言的说明：语言到字。
    pub summary: BTreeMap<String, String>,
    /// 各语言给人看的名字。
    pub display_name: BTreeMap<String, String>,
}

/// 找到的一个技能。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    /// 开头。
    pub head: SkillHead,
    /// 是不是自带的。
    pub shipped: bool,
}

/// 读不成的一个。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// 在哪。
    pub path: PathBuf,
}

/// 找技能（[`lm2_core::skills::find`]）：人自己放的、自带的，照名字排；读不成的、撞了名的另列。自带的只认缓存目录里已经有的那一份
/// （开会话时写的；同旧程序，配置界面不写）。
#[optimize(size)]
pub fn find(paths: &Paths) -> (Vec<Skill>, Vec<Skipped>) {
    let (found, skipped) = lm2_core::skills::find(paths);
    let found = found
        .into_iter()
        .map(|skill| Skill {
            head: SkillHead {
                name: skill.head.name,
                description: skill.head.description,
                summary: skill.head.summary,
                display_name: skill.head.display_name,
            },
            shipped: skill.shipped,
        })
        .collect();
    let skipped = skipped
        .into_iter()
        .map(|one| Skipped { path: one.path })
        .collect();
    (found, skipped)
}

/// 技能的功能编号：`skill-<名字>`。
#[optimize(size)]
pub fn feature_id(name: &str) -> String {
    format!("skill-{name}")
}

/// 技能、MCP 的全局开关（旧 `skills/switches.rs`）。
pub mod switches {
    use std::collections::BTreeMap;

    use crate::compat::config::key::{fit, split};
    use crate::compat::config::{Value, Values};

    /// 开关那一项的样子。
    const FEATURE: &str = "features.<name>";

    /// 「没写的」那一格。
    pub const REST: &str = "*";

    /// 全局开关管的几类功能编号的开头。
    const SWITCHABLE: [&str; 2] = ["skill-", "mcp-"];

    /// 功能编号是不是全局开关管的那几类。
    #[optimize(size)]
    pub fn switchable(feature: &str) -> bool {
        SWITCHABLE.iter().any(|kind| feature.starts_with(kind))
    }

    /// 最终值里写了的开关：功能编号到开不开（只认全局开关管的那几类，同旧的）。
    #[optimize(size)]
    pub fn of(values: &Values) -> BTreeMap<String, bool> {
        let mut switches = BTreeMap::new();
        for real in values.keys() {
            let Some(Value::Bool(on)) = values.get(real) else {
                continue;
            };
            let Some(segments) = split(real) else {
                continue;
            };
            if let Some(names) = fit(FEATURE, &segments) {
                switches.extend(
                    names
                        .into_iter()
                        .filter(|feature| switchable(feature))
                        .map(|feature| (feature, *on)),
                );
            }
        }
        switches
    }

    /// 功能 `feature` 这时开不开：没写的照 [`REST`]，那一格也没有的算开。
    #[optimize(size)]
    pub fn on(switches: &BTreeMap<String, bool>, feature: &str) -> bool {
        switches
            .get(feature)
            .or_else(|| switches.get(REST))
            .copied()
            .unwrap_or(true)
    }
}
