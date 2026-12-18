//! 门面的一般设置、提示词：照设置界面画的那几项（字照 `resources/settings/<语言>.json`、校验照配置项清单、读人写的值照编辑窗），
//! 只列约定第 1 版的八项（原来九项，确认时限 `permission.confirm.timeout` 2026-12-05 随主线 RM-1 去掉了）；提示词照「提示词」页那一行。

use lm2_core::prompt::own;

use crate::compat::config::{ITEMS, Kind, Value};
use crate::compat::presets::DEFAULT;
use crate::compat::settings::Edit;
use crate::compat::settings::schema::{Schema, Shown, schema};

use super::{Input, Refused, Remote};

/// 约定第 1 版列的键（终端专有的 `tui.*` 这类不列）；列的先后照清单登记的先后。主线 RM-1 去掉了确认时限
/// `permission.confirm.timeout` 和它那一组「权限」，这里跟着去掉（同终端设置页）：旧配置里写着的不列、不收。
const KEYS: [&str; 8] = [
    "ui.language",
    "sessions.default",
    "jobs.max_running",
    "compaction.line",
    "compaction.prepare",
    "profile.name",
    "profile.preferred_reply_language",
    "profile.about",
];

/// 设置列表。配置读不懂的：`broken` 是原因，`items` 是空的。`ignored` 是被忽略的配置项，一行一句（同终端设置主菜单最下面那几行，
/// 2026-12-07 帮手一百一十四；读不懂的时候是空的）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    pub items: Vec<Setting>,
    pub broken: Option<String>,
    pub ignored: Vec<String>,
}

/// 一项设置。`kind` 是 `bool`、`int`、`choice`、`text`、`multiline`、`duration`；`min`、`max` 是整数的范围、时长的秒数；
/// `max_length` 是字的上限；`choices` 是选项的值和名字。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Setting {
    pub key: String,
    pub group: String,
    pub group_label: String,
    pub label: String,
    pub help: String,
    pub kind: &'static str,
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub max_length: Option<usize>,
    pub choices: Vec<(String, String)>,
    pub value: Option<Input>,
    pub default: Option<Input>,
    pub is_default: bool,
}

/// 现在生效的提示词；`builtin` 是用户没有自己的提示词文件。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prompt {
    pub text: String,
    pub builtin: bool,
}

impl Remote {
    /// 约定里的八项设置（不联网）。
    pub fn settings(&self) -> Settings {
        let snapshot = match self.read() {
            Ok(snapshot) => snapshot,
            Err(refused) => {
                return Settings {
                    broken: Some(refused.message.unwrap_or_default()),
                    ..Settings::default()
                };
            }
        };
        let Ok(schema) = schema(ITEMS, &self.language) else {
            return Settings::default();
        };
        let items = schema
            .items
            .iter()
            .filter(|shown| KEYS.contains(&shown.item.key))
            .map(|shown| self.setting(&schema, shown, &snapshot))
            .collect();
        let ignored = crate::settings::Settings::ignored_of(&self.texts.extras, &snapshot);
        Settings {
            items,
            broken: None,
            ignored,
        }
    }

    /// 改一项（`None` 恢复默认），交回改完的那一项。值照设置界面的编辑窗读（字的去掉前后空白、空的是恢复默认），校验照清单；
    /// 「默认预设」只收现有的预设。
    ///
    /// # Errors
    ///
    /// 不在约定的八项里；值不收；配置读不懂；写不进。
    pub fn set(&self, key: &str, value: Option<Input>) -> Result<Setting, Refused> {
        let unknown = || Refused::new("key", "unknown_key", None);
        if !KEYS.contains(&key) {
            return Err(unknown());
        }
        let schema = schema(ITEMS, &self.language).map_err(|_| unknown())?;
        let shown = (schema.items.iter())
            .find(|shown| shown.item.key == key)
            .ok_or_else(unknown)?;
        let snapshot = self.read()?;
        let bad = || self.bad_value("value", &shown.words.name);
        let read = match value {
            None => None,
            Some(Input::Text(text)) => {
                crate::settings::read_input(shown, &text).map_err(|()| bad())?
            }
            Some(Input::Int(n)) => Some(Value::Int(n)),
            Some(Input::Bool(on)) => Some(Value::Bool(on)),
        };
        if let Some(value) = &read {
            shown.item.kind.check(value).map_err(|_| bad())?;
        }
        let edit = match read {
            Some(Value::Text(name)) if key == DEFAULT => {
                if !crate::settings::listed_presets(&snapshot.resolved.values()).has(&name) {
                    return Err(bad());
                }
                Edit::Set(key.to_string(), Value::Text(name))
            }
            Some(value) => Edit::Set(key.to_string(), value),
            None => Edit::Unset(key.to_string()),
        };
        self.commit(&snapshot, vec![edit], None, "value")?;
        let now = self.read()?;
        Ok(self.setting(&schema, shown, &now))
    }

    /// 现在生效的提示词。
    pub fn prompt(&self) -> Prompt {
        let dir = &self.paths().config;
        Prompt {
            text: own::current(dir),
            builtin: !own::changed(dir),
        }
    }

    /// 存提示词（同「提示词」页：和现在生效的一样的不存）；`None` 恢复成内置的。交回存完的样子。
    ///
    /// # Errors
    ///
    /// 写不进、去不掉。
    pub fn set_prompt(&self, text: Option<&str>) -> Result<Prompt, Refused> {
        let dir = &self.paths().config;
        let done = match text {
            Some(text) => crate::settings::store_prompt(dir, text).unwrap_or(Ok(())),
            None => own::reset(dir),
        };
        done.map_err(|error| {
            Refused::new("text", "internal", Some(self.failed(&error.to_string())))
        })?;
        Ok(self.prompt())
    }

    /// 一项写成约定里的样子。
    fn setting(
        &self,
        schema: &Schema,
        shown: &Shown,
        snapshot: &crate::compat::settings::Snapshot,
    ) -> Setting {
        let item = &shown.item;
        let group = item.ui.group;
        let mut out = Setting {
            key: item.key.to_string(),
            group: group.to_string(),
            group_label: schema
                .groups
                .iter()
                .find(|g| g.id == group)
                .map(|g| g.name.clone())
                .unwrap_or_default(),
            label: shown.words.name.clone(),
            help: super::wire::help(&self.language, item.key)
                .unwrap_or_else(|| shown.words.description.clone()),
            default: item.default.as_ref().map(Input::of),
            ..Setting::default()
        };
        let resolved = snapshot.resolved.get(item.key);
        out.value = resolved.map(|(value, _)| Input::of(value));
        out.is_default = resolved.is_none_or(|(_, origin)| origin.layer_name() == "default");
        let int = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
        out.kind = match item.kind {
            _ if item.key == DEFAULT => {
                let listed = crate::settings::listed_presets(&snapshot.resolved.values());
                out.choices = listed
                    .names()
                    .map(|name| {
                        (
                            name.to_string(),
                            crate::settings::shown_preset(&self.texts, name),
                        )
                    })
                    .collect();
                "choice"
            }
            Kind::Bool => "bool",
            Kind::Int { min, max } => {
                (out.min, out.max) = (Some(min), Some(max));
                "int"
            }
            Kind::Option(options) => {
                out.choices = options
                    .iter()
                    .map(|o| {
                        let label = shown.words.options.get(*o).cloned();
                        ((*o).to_string(), label.unwrap_or_else(|| (*o).to_string()))
                    })
                    .collect();
                "choice"
            }
            Kind::Text { max } => {
                out.max_length = Some(max);
                "text"
            }
            Kind::Lines { max } => {
                out.max_length = Some(max);
                "multiline"
            }
            Kind::Duration { min, max } => {
                (out.min, out.max) = (Some(int(min)), Some(int(max)));
                "duration"
            }
            _ => "text",
        };
        out
    }
}
