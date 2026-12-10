//! 技能 `SKILL.md` 的开头（照 litemiyu `02f0b081` 的 `lm-kernel/src/policy/skill.rs` 搬，阶段 3 的 P10）：照公开的 Agent Skills
//! 格式读。第一行是 `---`，到下一个只有 `---` 的行之间是 YAML（读法在 [`super::front`]）：
//!
//! - `name`：1 到 64 个字，只用小写字母、数字、`-`，不在头尾、不连着两个，和技能的文件夹同名；
//! - `description`：给模型看的一句，不能空，超过 [`DESCRIPTION_CHARS`] 个字的截掉（格式的上限）；
//! - `metadata` 里的 `display_name`、`summary`：给人看的名字、一句说明；`_zh`、`_ja` 结尾的是那两种语言的；
//! - `disable-model-invocation`、`user-invocable`：谁能用：前者 `true` 的只能人点名用（不列进系统提示），后者 `false` 的只能她
//!   自己用；不是是非的照默认（都能）。
//!
//! 宽松地读（同旧程序，照 agentskills.io 接入指南的「Lenient validation」）：名字和文件夹不同名的照写的名字用；名字没写、写错的
//! 照文件夹的名字用，两个都不合写法的才不收；YAML 读不懂的，把没加引号、值里带冒号的单行当一整句字重读一次，还读不懂才不收。
//! 旧程序照收时另记的几条警告（给 Miyu 的 `miyu check` 看的）LiteMiyu 没有人看，没有搬。

use std::collections::BTreeMap;
use std::fmt;

use super::front::{self, Value};

/// 说明最多几个字（Unicode 字符）：格式的上限，超过的截到这么多。
pub const DESCRIPTION_CHARS: usize = 1024;

/// 名字最多几个字。
const NAME_CHARS: usize = 64;

/// 读好的开头。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    /// 名字。
    pub name: String,
    /// 给模型看的一句：并成一行，截过的。
    pub description: String,
    /// 给人看的名字，照语言：`metadata` 的 `display_name` 算 `en`，`display_name_zh`、`display_name_ja` 是另两种。
    pub display_name: BTreeMap<String, String>,
    /// 给人看的一句说明，照语言：`summary`、`summary_zh`、`summary_ja`。
    pub summary: BTreeMap<String, String>,
    /// 她自己能不能用：`disable-model-invocation: true` 的不能，不列进系统提示。
    pub model_invocable: bool,
    /// 人能不能点名用：`user-invocable: false` 的不能。
    pub user_invocable: bool,
}

/// 哪里不对（英文一句，同旧程序）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// 开头没有 `---` 包着的一段。
    NoFrontmatter,
    /// YAML 读不懂：读法的原话。
    Yaml(String),
    /// 没写 `name`，文件夹的名字也不合写法。
    NoName,
    /// `name` 不合写法，文件夹的名字也不合。
    BadName(String),
    /// 没写 `description`，或者是空的。
    NoDescription,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::NoFrontmatter => f.write_str("no front matter between --- lines"),
            Problem::Yaml(why) => write!(f, "front matter is not valid YAML: {why}"),
            Problem::NoName => {
                f.write_str("name is missing and the folder name is not a valid skill name")
            }
            Problem::BadName(name) => write!(
                f,
                "name {name:?} must be 1 to 64 lowercase letters, digits and single hyphens (the folder name is not valid either)"
            ),
            Problem::NoDescription => f.write_str("description is missing or empty"),
        }
    }
}

/// 读文件夹 `dir` 里那份 `SKILL.md` 的字 `text`。
///
/// # Errors
///
/// 开头没有 YAML 那一段、宽松重读也读不懂、名字和文件夹的名字都不合写法、没有说明：见 [`Problem`]。
pub fn read(dir: &str, text: &str) -> Result<Head, Problem> {
    let front = split(text)
        .map(|(front, _)| front)
        .ok_or(Problem::NoFrontmatter)?;
    let doc = match front::parse(front) {
        Ok(doc) => doc,
        Err(error) => lenient(front)
            .and_then(|fixed| front::parse(&fixed).ok())
            .ok_or_else(|| Problem::Yaml(error.to_string()))?,
    };
    let field = |key| doc.get(key);
    let name = name(field("name").and_then(Value::as_str).map(str::trim), dir)?;
    let description = field("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if description.is_empty() {
        return Err(Problem::NoDescription);
    }
    let description = one_line(description);
    let metadata = field("metadata");
    Ok(Head {
        name,
        description: description.chars().take(DESCRIPTION_CHARS).collect(),
        display_name: phrases(metadata, "display_name"),
        summary: phrases(metadata, "summary"),
        model_invocable: field("disable-model-invocation").and_then(Value::as_bool) != Some(true),
        user_invocable: field("user-invocable").and_then(Value::as_bool) != Some(false),
    })
}

/// 照写的名字 `written`、文件夹的名字 `dir` 定技能叫什么：写的合写法照它；没写、写错的照文件夹的；两个都不合的不收。
fn name(written: Option<&str>, dir: &str) -> Result<String, Problem> {
    match written {
        Some(name) if valid_name(name) => Ok(name.to_string()),
        _ if valid_name(dir) => Ok(dir.to_string()),
        Some(name) => Err(Problem::BadName(name.to_string())),
        None => Err(Problem::NoName),
    }
}

/// 宽松重读：顶格的 `键: 值` 里，值没加引号、自己又带着 `: ` 或者以 `:` 结尾的，整个值加上双引号当一句字。改了的交回改好的；
/// 一行都没改的没有（重读也没用）。
fn lenient(front: &str) -> Option<String> {
    let mut changed = false;
    let lines: Vec<String> = front
        .lines()
        .map(|line| match quoted(line) {
            Some(fixed) => {
                changed = true;
                fixed
            }
            None => line.to_string(),
        })
        .collect();
    changed.then(|| lines.join("\n"))
}

/// 一行要加引号的：加好的那一行；不用加的没有。
fn quoted(line: &str) -> Option<String> {
    if line.starts_with([' ', '\t', '#', '-']) {
        return None;
    }
    let (key, value) = line.split_once(": ")?;
    let value = value.trim();
    let plain = key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    let opens_something = value.starts_with(['"', '\'', '|', '>', '[', '{', '&', '*', '!', '#']);
    let colon = value.contains(": ") || value.ends_with(':');
    (plain && !key.is_empty() && !opens_something && colon).then(|| {
        let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
        format!("{key}: \"{escaped}\"")
    })
}

/// `metadata` 里照语言写的一格：`<键>` 是 `en`，`<键>_zh`、`<键>_ja` 是另两种；没写的、空的不记。
fn phrases(metadata: Option<&Value>, key: &str) -> BTreeMap<String, String> {
    [("", "en"), ("_zh", "zh"), ("_ja", "ja")]
        .into_iter()
        .filter_map(|(suffix, language)| {
            metadata
                .and_then(|metadata| metadata.get(&format!("{key}{suffix}")))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(|text| (language.to_string(), text.to_string()))
        })
        .collect()
}

/// 开头 `---` 和下一个 `---` 之间的字，和收尾那一行 `---` 后面的全部；没有开头的没有。文件开头的 BOM 不算。
fn split(text: &str) -> Option<(&str, &str)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let first = lines.next()?;
    if first.trim_end() != "---" {
        return None;
    }
    let start = first.len();
    let mut end = start;
    for line in lines {
        if line.trim_end() == "---" {
            return Some((text.get(start..end)?, text.get(end + line.len()..)?));
        }
        end += line.len();
    }
    None
}

/// 名字合不合写法：1 到 64 个字，只用 `a-z`、`0-9`、`-`，不在头尾、不连着两个。
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= NAME_CHARS
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
}

/// 说明并成一行：连着的空白（换行、制表符这些）换成一个空格。
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
#[path = "head_tests.rs"]
mod tests;
