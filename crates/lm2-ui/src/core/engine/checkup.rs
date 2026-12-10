//! 第一句话发出去以后交「已忽略」的几样（阶段 3 的 P12；旧程序 `core/engine.rs` 的 `tell_ignored`、`lm-engine/src/checkup.rs`）：
//! 配置里不认识的、写错的项，写错了整个不收的 MCP 服务，读不成的、撞了名的技能。起来时、空闲时什么都不查；一次运行只交一次。
//!
//! 旧程序在引擎本来要读配置、找技能、读 MCP 服务的时候顺手记下；新主干这几样分在会话那一头的几处（回合开始找技能、读 MCP 服务），
//! 这里在第一句话落了盘以后照同样的认法另看一遍（读一次配置、列一层技能目录），只在一次运行的头一句话以后做一次。`secrets.toml`
//! 里写错的那几行旧程序也算进配置项，新主干读密钥文件的那一套不交出写错的行，没有算进来。

use lm2_core::setup::Paths;

use super::{Engine, Update};
use crate::compat::checkup::Ignored;
use crate::compat::config::{ITEMS, problems, read};

impl Engine {
    /// 第一句话发出去了：有被忽略的交 [`Update::Ignored`]，界面弹一条提示（`app/checkup.rs`；应急模式不弹）。交过的不再交。
    pub(super) fn tell_ignored(&self) {
        // 应急模式不提示被忽略的几样（只说这一次要说的话），也就不另读配置、列技能目录。
        if std::mem::replace(&mut *self.told_ignored.borrow_mut(), true) || lm2_core::rescue::on() {
            return;
        }
        let Ok(paths) = Paths::from_env() else {
            return;
        };
        let mut ignored = ignored(&paths);
        // 默认预设写的名字现在没有（阶段 3 P7，照全部功能开了）：同旧程序 `note_ignored`。
        if self.default_missing {
            ignored.settings.push(lm2_core::presets::DEFAULT.to_owned());
        }
        if !ignored.is_empty() {
            self.report(Update::Ignored(ignored));
        }
    }
}

/// 这时被忽略的几样，各照在文件里、目录里的先后。
fn ignored(paths: &Paths) -> Ignored {
    let text = std::fs::read_to_string(paths.config_file()).unwrap_or_default();
    let settings = match lm2_core::toml::parse(text.trim_start_matches('\u{feff}')) {
        Ok(doc) => {
            let written = read::parse(ITEMS, &text).unwrap_or_default();
            problems::problems(ITEMS, &doc.entries, &written)
                .into_iter()
                .map(|p| p.key)
                .collect()
        }
        Err(_) => Vec::new(),
    };
    let mcp = lm2_core::mcp::config::configured(&text)
        .1
        .into_iter()
        .filter_map(|p| p.server)
        .collect();
    let skills = lm2_core::skills::find(paths)
        .1
        .iter()
        .map(lm2_core::skills::Skipped::name)
        .collect();
    Ignored {
        settings,
        mcp,
        skills,
    }
}
