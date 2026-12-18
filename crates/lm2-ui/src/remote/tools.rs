//! 随程序装的工具的列表和开关（AD-107，`_litemiyu/tools/list`、`tools/set`）：手机应用的设置里列出随应用带的工具（例如联网的
//! `web`）、开关一个。规则是终端设置的工具页那一份（`settings/extras.rs` 的 `tools_list`、`switch`）：列的是随程序装的那一级里
//! 有的几件（Android 上是应用经 [`lm2_core::tooldir::BUNDLED_ENV`] 指的目录），照名字排；开关是配置里的 `features.<名字>`，没写的
//! 照改名以前的 `features.skill-<名字>`，都没写的算开；写的时候写新的键，旧的键一起去掉（[`Remote::commit`]）。对全部会话下一轮
//! 生效（同终端：核心每一轮照配置看一次）。全局、项目级工具目录里的工具不归开关管，不在这里列。

use crate::compat::config::Value;
use crate::compat::config::key::fill;
use crate::compat::settings::{Edit, Snapshot};

use super::{Refused, Remote};

/// 随程序装的一件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    /// 名字（文件名、开关的编号里的那一段）。
    pub name: String,
    /// 给人看的名字（照语言；`web` 是设置界面的「联网」，别的同 `name`）。
    pub shown: String,
    /// 一句说明（照语言；`web` 是设置界面的那一句，别的是空的）。
    pub summary: String,
    pub on: bool,
}

impl Remote {
    /// 随程序装的目录（Android 上照 [`lm2_core::tooldir::BUNDLED_ENV`]，经门面的环境变量取，测试里给假的）。
    fn bundled_tools_dir(&self) -> Option<std::path::PathBuf> {
        lm2_core::tooldir::bundled_from(self.env(lm2_core::tooldir::BUNDLED_ENV).map(Into::into))
    }

    /// 随程序装的几件的名字（照名字排；没设目录的是空的）。预设的各项也照它列（[`Remote::preset_page`]）。
    pub(super) fn bundled_tool_names(&self) -> Vec<String> {
        self.bundled_tools_dir()
            .map(|dir| lm2_core::tooldir::bundled_names(&dir))
            .unwrap_or_default()
    }

    /// 随程序装的几件（照名字排）。
    ///
    /// # Errors
    ///
    /// 配置读不懂。
    pub fn tools(&self) -> Result<Vec<Tool>, Refused> {
        let snapshot = self.read()?;
        let names = self.bundled_tool_names();
        let texts = &self.texts.extras;
        let tools = names
            .into_iter()
            .map(|name| {
                let on = switched_on(&snapshot, &name);
                let (shown, summary) = match name.as_str() {
                    lm2_core::presets::WEB => (texts.web[0].clone(), texts.web[1].clone()),
                    _ => (name.clone(), String::new()),
                };
                Tool {
                    name,
                    shown,
                    summary,
                    on,
                }
            })
            .collect();
        Ok(tools)
    }

    /// 开、关随程序装的 `name`（同终端工具页按 `Enter`：写 `features.<名字>`，去掉旧的 `features.skill-<名字>`），交回改完的那一件。
    ///
    /// # Errors
    ///
    /// 没有这一件（`unknown_tool`）；配置读不懂；写不进。
    pub fn set_tool(&self, name: &str, on: bool) -> Result<Tool, Refused> {
        let unknown = || Refused::new("name", "unknown_tool", None);
        if !self.tools()?.iter().any(|t| t.name == name) {
            return Err(unknown());
        }
        let snapshot = self.read()?;
        // 键照配置里的写法拼（名字不是字母、数字、`-`、`_` 的加双引号），同配置里读出来的键对得上。
        let mut edits = vec![Edit::Set(fill("features.<name>", &[name]), Value::Bool(on))];
        let old = fill("features.<name>", &[&format!("skill-{name}")]);
        if snapshot.written.contains_key(&old) {
            edits.push(Edit::Unset(old));
        }
        self.commit(&snapshot, edits, None, "on")?;
        let now = self.tools()?;
        now.into_iter().find(|t| t.name == name).ok_or_else(unknown)
    }
}

/// 随程序装的 `name` 在工具页上开不开：写了 `features.<名字>` 的照它，没写的照改名以前的 `features.skill-<名字>`，都没写的算开
/// （同终端工具页；不看预设、不看 `features."*"`）。
pub(super) fn switched_on(snapshot: &Snapshot, name: &str) -> bool {
    let off = |key: String| matches!(snapshot.written.get(&key), Some(Value::Bool(false)));
    let new = fill("features.<name>", &[name]);
    match snapshot.written.contains_key(&new) {
        true => !off(new),
        false => !off(fill("features.<name>", &[&format!("skill-{name}")])),
    }
}
