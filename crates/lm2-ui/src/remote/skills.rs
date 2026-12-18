//! 技能的列表和开关（2026-12-05 帮手七十二，约定「设置扩展」第二十一节）：手机应用的设置里列出全部技能、开关一个。规则是终端设置
//! 的技能页那一份（`settings/extras.rs`）：照 [`crate::compat::skills::find`] 找（人放的在配置目录的 `skills/`，自带的在缓存目录的
//! `skills/`），给人看的名字、一句说明照语言挑（`metadata.display_name_<语言>`、`summary_<语言>`，没写的照英文、照名字和给 AI
//! 的说明）；开关是配置里的 `features.skill-<名字>`（没写的算开），写照设置界面的那一件（[`Remote::commit`]）。对全部会话下一轮
//! 生效（同终端：每一轮开始照配置看一次）。

use std::collections::BTreeMap;

use crate::compat::config::Value;
use crate::compat::settings::Edit;
use crate::compat::skills;

use super::{Refused, Remote};
use crate::settings::texts::fill;

/// 一个技能。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    /// 名字（文件夹名、开关的编号里的那一段）。
    pub name: String,
    /// 给人看的名字（照语言；没写的同 `name`）。
    pub shown: String,
    /// 一句说明（照语言；没写的是给 AI 看的 `description`）。
    pub summary: String,
    /// 从哪来：`builtin`（程序自带的 `skill-creator`）、`bundled`（应用随应用带的，装在自带的目录里）、`user`（人放的）。
    pub source: &'static str,
    pub on: bool,
}

/// 技能页那一份：能开关的几个，读不成的（一行一句，照语言写好）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Skills {
    pub skills: Vec<Skill>,
    pub broken: Vec<String>,
}

impl Remote {
    /// 全部技能（照找到的先后：人放的、自带的，各自照名字排；同名的人放的赢，同终端）。
    ///
    /// # Errors
    ///
    /// 配置读不懂。
    pub fn skills(&self) -> Result<Skills, Refused> {
        let snapshot = self.read()?;
        let (found, skipped) = skills::find(self.paths());
        let pick = |table: &BTreeMap<String, String>| {
            (table.get(&self.language))
                .or_else(|| table.get("en"))
                .cloned()
        };
        let skills = found
            .into_iter()
            .map(|skill| {
                let head = skill.head;
                let source = match skill.shipped {
                    false => "user",
                    true if lm2_core::skills::built_in(&head.name) => "builtin",
                    true => "bundled",
                };
                let feature = format!("features.{}", skills::feature_id(&head.name));
                Skill {
                    on: !matches!(snapshot.written.get(&feature), Some(Value::Bool(false))),
                    shown: pick(&head.display_name).unwrap_or_else(|| head.name.clone()),
                    summary: pick(&head.summary).unwrap_or(head.description),
                    name: head.name,
                    source,
                }
            })
            .collect();
        let unreadable = &self.texts.extras.unreadable;
        let broken = skipped
            .into_iter()
            .map(|one| fill(unreadable, &[("what", &one.path.display().to_string())]))
            .collect();
        Ok(Skills { skills, broken })
    }

    /// 开、关技能 `name`（同终端技能页按 `Enter`：写 `features.skill-<名字>`），交回改完的那一个。
    ///
    /// # Errors
    ///
    /// 没有这个技能（`unknown_skill`）；配置读不懂；写不进。
    pub fn set_skill(&self, name: &str, on: bool) -> Result<Skill, Refused> {
        let listed = self.skills()?;
        if !listed.skills.iter().any(|s| s.name == name) {
            return Err(Refused::new("name", "unknown_skill", None));
        }
        let snapshot = self.read()?;
        let key = format!("features.{}", skills::feature_id(name));
        self.commit(&snapshot, vec![Edit::Set(key, Value::Bool(on))], None, "on")?;
        let now = self.skills()?;
        let skill = now.skills.into_iter().find(|s| s.name == name);
        skill.ok_or_else(|| Refused::new("name", "unknown_skill", None))
    }
}
