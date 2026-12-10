//! 给人看的字（工具的显示名、说法的模板）：编译期从 `resources/core/human/`、`resources/tui/human/<包>/`
//! 压成静态表（`build/human.rs`），按语言直接指到静态只读切片，零运行时 JSON 解析、零堆拷贝。

use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::compat::event::Said;
use crate::compat::template::Template;
#[cfg(test)]
use crate::json::{Error, Fields, FromJson, Value};

#[cfg(test)]
use phrases::Phrases;

/// MCP 的工具名的开头：`mcp__<服务>__<工具>`。
const MCP: &str = "mcp__";

/// 一件工具给人看的样子（Miyu `miyu-store` 的 `human::Face`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Face {
    /// 显示名，例如「读取」。
    pub name: Cow<'static, str>,
    /// 显示名后面跟哪一个参数的值，例如 `file_path`。没有的只写显示名。
    pub subject: Option<Cow<'static, str>>,
    /// 写在最前面的符号，例如 `→`。没有的由界面定。
    pub icon: Option<Cow<'static, str>>,
    /// 标题下面还印一块什么。没有的只印标题。
    pub block: Option<FaceBlock>,
}

/// 标题下面的那一块。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceBlock {
    /// 执行命令：标题写成 `$ 命令`，不写显示名；下面印工具自己写的结果。
    Command,
    /// 改动：下面印参数 `edits` 里每一处改掉的、改成的。
    Edits,
}

#[cfg(test)]
impl FromJson for Face {
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct Face")?;
        let name: String = f.take("name")?;
        let subject: Option<String> = f.or_default("subject")?;
        let icon: Option<String> = f.or_default("icon")?;
        Ok(Face {
            name: Cow::Owned(name),
            subject: subject.map(Cow::Owned),
            icon: icon.map(Cow::Owned),
            block: f.or_default("block")?,
        })
    }
}

#[cfg(test)]
impl FromJson for FaceBlock {
    fn from_json(value: Value) -> Result<Self, Error> {
        crate::json::variant(
            value,
            &[("command", FaceBlock::Command), ("edits", FaceBlock::Edits)],
        )
    }
}

/// 编译期生成的静态语言表。
struct BuiltinTables {
    tools: &'static [(&'static str, Face)],
    phrases_text: &'static str,
    phrases_ends: &'static [[u32; 2]],
}

include!(concat!(env!("OUT_DIR"), "/human_generated.rs"));

#[derive(Debug, Clone, Default)]
enum Source {
    #[default]
    Empty,
    Builtin(&'static BuiltinTables),
    #[cfg(test)]
    Dynamic(Box<Tables>),
}

impl std::fmt::Debug for BuiltinTables {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuiltinTables")
            .field("tools", &self.tools.len())
            .field("phrases", &self.phrases_ends.len())
            .finish()
    }
}

/// 给人看的字。
#[derive(Debug, Clone, Default)]
pub struct Human {
    source: Source,
    /// 字段里引擎、系统的原话（`error`、`why`，路径说不清的 `reason`）换成句子用的那一种语言（LM-39，`why.rs`）；没有的照原话。
    why: Option<&'static str>,
}

/// 测试用动态表（`Human::from_reply`）。
#[cfg(test)]
#[derive(Debug, Clone, Default)]
struct Tables {
    tools: BTreeMap<String, Face>,
    said: Phrases,
}

impl Human {
    /// `language` 那一种的表；没有这种语言的照英文。只存一个静态表指针，零堆分配。
    pub fn load(language: &str) -> Human {
        let (table, why) = if language == "zh" {
            (&BUILTIN_ZH, "zh")
        } else {
            (&BUILTIN_EN, "en")
        };
        Human {
            source: Source::Builtin(table),
            why: Some(why),
        }
    }

    /// 照 `{"tools": …, "said": …}` 造：读不懂的那一件、那一句不要（测试用；程序里的照 [`Human::load`]）。
    #[cfg(test)]
    pub(crate) fn from_reply(reply: &Value) -> Human {
        Human {
            source: Source::Dynamic(Box::new(Tables::from_reply(reply))),
            why: None,
        }
    }

    /// 一件工具的样子；表里没有的是 `None`。
    pub fn tool(&self, name: &str) -> Option<&Face> {
        match &self.source {
            Source::Empty => None,
            Source::Builtin(t) => t
                .tools
                .binary_search_by_key(&name, |(k, _)| *k)
                .ok()
                .map(|i| &t.tools[i].1),
            #[cfg(test)]
            Source::Dynamic(t) => t.tools.get(name),
        }
    }

    /// 按键取说法模板原文。
    pub(crate) fn phrase(&self, key: &str) -> Option<&str> {
        match &self.source {
            Source::Empty => None,
            Source::Builtin(t) => phrases::lookup(t.phrases_text, t.phrases_ends, key),
            #[cfg(test)]
            Source::Dynamic(t) => t.said.get(key),
        }
    }

    /// 一件工具给人看的名字：表里有的照表；MCP 的照 `服务 · 工具`；别的照原名。
    pub fn tool_name(&self, name: &str) -> String {
        if let Some(face) = self.tool(name) {
            return face.name.clone().into_owned();
        }
        name.strip_prefix(MCP)
            .and_then(|rest| rest.split_once("__"))
            .filter(|(service, tool)| !service.is_empty() && !tool.is_empty())
            .map_or_else(
                || name.to_string(),
                |(service, tool)| format!("{service}{}{tool}", crate::sheet::sep()),
            )
    }

    /// 时间线上一步的名字：调用那一刻记下的显示名照界面语言 `lang` 挑，挑不到照英文、中文；都没有的照这一刻的表。
    pub fn step_name(&self, name: &str, display: &BTreeMap<String, String>, lang: &str) -> String {
        [lang, "en", "zh"]
            .iter()
            .find_map(|l| display.get(*l))
            .cloned()
            .unwrap_or_else(|| self.tool_name(name))
    }

    /// 照说法换出字；表里没有这一句、模板坏了、字段不够的是 `None`。
    pub fn say(&self, said: &Said) -> Option<String> {
        let template = Template::parse(self.phrase(&said.key)?).ok()?;
        let said_why: Vec<(&str, String)> = match self.why.map(why::table) {
            Some(table) => said
                .fields
                .iter()
                .filter(|(field, _)| {
                    matches!(field.as_str(), "error" | "why")
                        || (field.as_str() == "reason"
                            && said.key.ends_with("permissions/unresolvable"))
                })
                .map(|(field, value)| (field.as_str(), table.say(value)))
                .collect(),
            None => Vec::new(),
        };
        let mut fields: BTreeMap<&str, &str> = BTreeMap::new();
        for (field, value) in &said.fields {
            fields.insert(field.as_str(), value.as_str());
        }
        for (field, value) in &said_why {
            fields.insert(field, value.as_str());
        }
        template.fill(&fields, clean).ok()
    }
}

#[cfg(test)]
fn tables(
    language: &str,
) -> (
    crate::json::Map<String, Value>,
    crate::json::Map<String, Value>,
) {
    const SOURCES: [(&str, &str, &str); 6] = [
        (
            "zh",
            "core",
            include_str!(concat!(env!("OUT_DIR"), "/core/human/zh.json")),
        ),
        (
            "zh",
            "software/basesystem",
            tui_json!("human/basesystem/zh.json"),
        ),
        ("zh", "software/loop", tui_json!("human/loop/zh.json")),
        (
            "en",
            "core",
            include_str!(concat!(env!("OUT_DIR"), "/core/human/en.json")),
        ),
        (
            "en",
            "software/basesystem",
            tui_json!("human/basesystem/en.json"),
        ),
        ("en", "software/loop", tui_json!("human/loop/en.json")),
    ];
    let language = if SOURCES.iter().any(|(code, ..)| *code == language) {
        language
    } else {
        "en"
    };
    let mut tools = crate::json::Map::new();
    let mut said = crate::json::Map::new();
    for (_, prefix, text) in SOURCES.iter().filter(|(code, ..)| *code == language) {
        let Ok(table) = crate::json::from_str::<Value>(text) else {
            continue;
        };
        if let Some(faces) = table["tools"].as_object() {
            tools.extend(faces.clone());
        }
        for (key, source) in table["said"].as_object().into_iter().flatten() {
            said.insert(format!("{prefix}/{key}"), source.clone());
        }
    }
    let singular: Vec<(String, Value)> = said
        .iter()
        .filter(|(key, _)| !key.ends_with("/one") && !said.contains_key(&format!("{key}/one")))
        .map(|(key, source)| (format!("{key}/one"), source.clone()))
        .collect();
    said.extend(singular);
    (tools, said)
}

#[cfg(test)]
impl Tables {
    fn from_reply(reply: &Value) -> Tables {
        let mut tools = BTreeMap::new();
        for (name, face) in reply["tools"].as_object().into_iter().flatten() {
            if let Ok(face) = crate::json::from_value(face.clone()) {
                tools.insert(name.clone(), face);
            }
        }
        Tables {
            tools,
            said: Phrases::from_said(&reply["said"]),
        }
    }
}

/// 给人看的字段：控制字符换成 `�`，别的照原样（Miyu `miyu-store` 的 `human::clean`）。
fn clean(value: &str) -> String {
    value
        .chars()
        .map(|c| if c.is_control() { '\u{FFFD}' } else { c })
        .collect()
}

mod phrases;
#[cfg(test)]
mod tests;
pub mod why;
