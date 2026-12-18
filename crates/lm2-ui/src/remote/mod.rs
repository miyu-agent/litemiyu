//! 设置的门面（2026-12-03 帮手五，`litemiyu acp` 的设置扩展 `_litemiyu/…` 用；手机应用经它配供应商、默认模型、一般的设置、
//! 提示词）。公开的只有这一个模块：几个函数、几个朴素的参数和结果类型（清单见 `facade-plan.md`）。
//!
//! 不另写一份规则：编号怎么起、什么时候写 `catalog`、密钥名怎么起、哪一家能不能用、模型列表怎么合并，都调终端设置界面的那一份
//! （`crate::settings`、`crate::compat`）。加、改一家照设置页的编辑窗算（造同一个 [`crate::settings::models::forms::Form`]，
//! 填好、交给 `apply`）；写照写线程的那一件（`crate::settings::write_edits`）。给人看的话照设置界面的字（`ui.language`）；
//! 设置界面没有现成的那一句的，[`Refused::message`] 是 `None`，由调的一方补。
//!
//! 联网的几个（[`Remote::fetch_models`]、[`Remote::test`]、[`Remote::catalog`]）在调的线程上做完，调的一方放到别的线程；
//! 照 `lm2_core::turn::Cancel` 停。

pub mod agents;
pub mod catalog;
mod edit;
pub mod jobs;
pub mod live;
pub mod looping;
mod models;
mod net;
pub mod preset;
// 编辑预设（`_litemiyu/presets/tree` 等，帮手一百二十五）。
pub mod presets;
mod providers;
pub mod rename;
pub mod replayed;
mod settings;
pub mod skills;
// 随程序装的工具的开关（AD-107）。
pub mod tools;
pub mod undo;
pub mod usage;
pub mod wire;

#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::sync::Arc;

use lm2_core::setup::Paths;

use crate::compat::config::Value;
use crate::compat::config::secret::Secret;
use crate::compat::settings::{Edit, SetError, Settings as Service, Snapshot};
use crate::settings::texts::{Texts, fill};

pub use edit::{NewProvider, ProviderChange};
pub use models::{Item, Items, ModelChange};
pub use net::{Catalog, Tested, Vendor};
pub use providers::{Model, Provider, Providers};
pub use settings::{Prompt, Setting, Settings};

/// 环境变量照什么取（平常是这个进程的环境；测试给一张假的，测试里不改进程的环境）。
type Env = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// 设置的门面：数据在哪、给人看的话用哪种语言、环境变量照什么取。
pub struct Remote {
    service: Service,
    texts: Texts,
    language: String,
    env: Env,
}

/// 不收、做不成：哪个字段、约定里的固定代号（联网的是 `network`、`timeout`、`http`，叫停了的是 `cancelled`；读写文件出错的是 `internal`）、
/// 状态码（`http` 的）、给人看的话（设置界面没有现成的那一句的是 `None`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub field: &'static str,
    pub reason: &'static str,
    pub status: Option<u16>,
    pub message: Option<String>,
}

/// 设置项的值（进、出都用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Bool(bool),
    Int(i64),
    Text(String),
}

impl Input {
    /// 配置里的一个值写成这样：字、开关、整数照原样，别的照 TOML 的写法。
    fn of(value: &Value) -> Input {
        match value {
            Value::Bool(on) => Input::Bool(*on),
            Value::Int(n) => Input::Int(*n),
            Value::Text(text) => Input::Text(text.to_string()),
            other => Input::Text(other.toml()),
        }
    }
}

impl Refused {
    fn new(field: &'static str, reason: &'static str, message: Option<String>) -> Refused {
        Refused {
            field,
            reason,
            status: None,
            message,
        }
    }
}

impl Remote {
    /// 数据在 `paths`，给人看的话照配置里选的语言，没选、读不懂的照 `language`（`zh`、`en`；别的照英文）。不碰网。
    ///
    /// # Errors
    ///
    /// 设置界面的字表读不进来。
    pub fn open(paths: Paths, language: &str) -> Result<Remote, String> {
        Remote::with_env(paths, language, Arc::new(|name| std::env::var(name).ok()))
    }

    /// 同 [`Remote::open`]，环境变量照 `env` 取（配置里 `{ env = … }` 的地址、key，压过配置的环境变量）。
    ///
    /// 给人看的话照这一刻配置里的 `ui.language`（`zh`、`en`，同命令行认语言的那一步）：改了语言下一个请求就换；配置读不懂、
    /// 没选、选了 `auto` 的照 `language`（调的一方起来时认的那一种）。
    fn with_env(paths: Paths, language: &str, env: Env) -> Result<Remote, String> {
        let chosen = lm2_core::setup::config(&paths)
            .ok()
            .flatten()
            .and_then(|doc| match doc.str(&["ui", "language"]) {
                Some("zh") => Some("zh"),
                Some("en") => Some("en"),
                _ => None,
            });
        let language = chosen.unwrap_or(language);
        let service_env = Arc::clone(&env);
        Ok(Remote {
            service: Service::new(paths, move |name| service_env(name)),
            texts: Texts::load(language)?,
            language: language.to_string(),
            env,
        })
    }

    /// 这一刻的环境变量 `name`。
    fn env(&self, name: &str) -> Option<String> {
        (self.env)(name)
    }

    fn paths(&self) -> &Paths {
        self.service.paths()
    }

    /// 引擎、系统的原话换成句子（同设置界面的 `why`）。
    fn why(&self, raw: &str) -> String {
        crate::human::why::table(&self.language).say(raw)
    }

    /// 「没存成：为什么」（设置界面的 `failed`）。
    fn failed(&self, raw: &str) -> String {
        fill(&self.texts.failed, &[("why", &self.why(raw))])
    }

    /// 读一次配置：读不了、读不懂的照「配置读不懂」拒（这时会写的方法都不做）。
    fn read(&self) -> Result<Snapshot, Refused> {
        let snapshot = self.service.read().map_err(|error| {
            Refused::new(
                "config",
                "config_broken",
                Some(self.failed(&error.to_string())),
            )
        })?;
        if let Some((line, column)) = snapshot.broken {
            let said = fill(
                &self.texts.broken,
                &[("line", &line.to_string()), ("column", &column.to_string())],
            );
            return Err(Refused::new("config", "config_broken", Some(said)));
        }
        Ok(snapshot)
    }

    /// 「这一项的值不收」（设置界面的 `bad_value`），`field` 是约定里的字段，`name` 换进话里。
    fn bad_value(&self, field: &'static str, name: &str) -> Refused {
        let said = fill(&self.texts.bad_value, &[("name", name)]);
        Refused::new(field, "bad_value", Some(said))
    }

    /// 改几项：照 `snapshot` 先在内存里算（同设置界面：键不认得、值不对、文件读不懂的不收），再照写线程的那一件写（`secret` 是
    /// 新存的 key：编号、预计存成的名字、明文）。
    fn commit(
        &self,
        snapshot: &Snapshot,
        edits: Vec<Edit>,
        secret: Option<(String, String, Secret)>,
        field: &'static str,
    ) -> Result<(), Refused> {
        let names: Vec<String> = secret.iter().map(|(_, name, _)| name.clone()).collect();
        self.service
            .preview(snapshot, &edits, &names)
            .map_err(|error| self.set_error(&error, field))?;
        crate::settings::write_edits(&self.service, edits, secret)
            .map(|_| ())
            .map_err(|error| self.set_error(&error, field))
    }

    /// 配置服务的错换成约定里的代号。
    fn set_error(&self, error: &SetError, field: &'static str) -> Refused {
        match error {
            SetError::UnknownKey(_) => Refused::new(field, "unknown_key", None),
            // 地址写得不对的照约定说 `bad_url`（话照测试连接的那一句）；供应商的几项照它自己的字段报。
            SetError::Invalid(key, _) if key.ends_with(".base_url") => {
                Refused::new("baseUrl", "bad_url", Some(self.texts.probe.bad_url.clone()))
            }
            SetError::Invalid(key, _) if key.starts_with("providers.") => {
                let leaf = key.rsplit('.').next().unwrap_or_default();
                let field = match leaf {
                    "driver" => "driver",
                    "name" => "name",
                    "key" => "key",
                    "inputs" => "inputs",
                    "window" => "window",
                    "max_output" => "maxOutput",
                    "effort" => "effort",
                    "temperature" => "temperature",
                    _ => field,
                };
                self.bad_value(field, self.texts.models.field(leaf))
            }
            SetError::Invalid(key, _) => self.bad_value(field, key),
            SetError::Broken(_) => Refused::new(
                "config",
                "config_broken",
                Some(self.failed(&error.to_string())),
            ),
            SetError::Conflict | SetError::Io(_) => {
                Refused::new("config", "internal", Some(self.failed(&error.to_string())))
            }
        }
    }
}

/// 一段字写成配置里的字。
fn text(value: &str) -> Value {
    Value::Text(Cow::Owned(value.to_string()))
}
