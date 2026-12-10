//! 代码着色（蓝图 `tui.md`「代码着色」，照旧版 `render/code.rs` 起步）：词法上的近似，不做语法分析。认关键字、
//! 函数名、字符串、数字、注释、类型、常量、宏和属性、变量和参数、键、运算符、diff 的加减行。
//! 各语言认什么写在 `resources/code.json`；一个代码块从头到尾用一个 [`Highlighter`]，块注释、三引号字符串接到下一行。
//! 一行里怎么认在 `lexer.rs`。

mod lexer;

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::sync::OnceLock;

use crate::json::{Error, Fields, FromJson, Value};

use super::inline::Piece;
use crate::theme;

/// 代码着色的表（`code.json`，一种语言一条）。拿到手还没读：第一次照名字找时才切成一条条、读出每条的名字，哪一种语言第一次
/// 用到才解哪一种（LM-43：原来第一次排回答就把整张表解出来留着，堆上约 45 kB，一段对话用到的只有一两种语言）。
#[derive(Debug, Clone)]
pub struct Languages {
    /// 整张表的原文（编进程序的那一份）。
    text: &'static str,
    /// 切好的一条条。
    entries: OnceLock<Vec<Entry>>,
}

/// 表里的一条：名字先读出来，认什么留着原文、第一次用到才解。
#[derive(Debug, Clone)]
struct Entry {
    /// 名字和别名，都转成了小写。
    names: Vec<String>,
    /// 这一条的原文。
    raw: &'static str,
    /// 解出来的。
    language: OnceLock<Language>,
}

/// `code.json` 最外面一层：`languages` 的每一条先不解，只切出原文（原来 serde 的 `RawValue`）。对象里别的格不管。
///
/// # Errors
///
/// 不是对象、没有 `languages`、它不是一列。
fn shell(text: &str) -> Result<Vec<&str>, Error> {
    let mut languages = None;
    lm2_json::raw::fields(text.as_bytes(), &mut |key, raw| {
        if key == "languages" {
            languages = Some(raw);
        }
        Ok(())
    })
    .map_err(|e| Error::new(e.to_string()))?;
    let languages = languages.ok_or_else(|| Error::new("missing field `languages`"))?;
    let mut entries = Vec::new();
    lm2_json::raw::elements(languages, &mut |raw| {
        entries.push(raw);
        Ok(())
    })
    .map_err(|e| Error::new(e.to_string()))?;
    // 切出来的都在 `text` 里、从值的头到值的尾，还是 UTF-8。
    entries
        .into_iter()
        .map(|raw| std::str::from_utf8(raw).map_err(|e| Error::new(e.to_string())))
        .collect()
}

/// 一条里只读名字（别的格不解）。
///
/// # Errors
///
/// 不是对象、没有 `names`、它不是一列字。
fn names(raw: &str) -> Result<Vec<String>, Error> {
    let mut names = None;
    lm2_json::raw::fields(raw.as_bytes(), &mut |key, value| {
        if key == "names" {
            names = Some(value);
        }
        Ok(())
    })
    .map_err(|e| Error::new(e.to_string()))?;
    let names = names.ok_or_else(|| Error::new("missing field `names`"))?;
    crate::json::from_str(std::str::from_utf8(names).map_err(|e| Error::new(e.to_string()))?)
}

/// 一种语言认什么。没写的都是不认。
#[derive(Debug, Clone)]
pub struct Language {
    /// 关键字。
    pub keywords: Vec<String>,
    /// 关键字不分大小写（SQL、Dockerfile）。
    pub ignore_case: bool,
    /// 内建类型（`i32`、`str`、`int`）。
    pub types: Vec<String>,
    /// 常量（`true`、`None`、`nil`）。
    pub constants: Vec<String>,
    /// 大写开头、带小写的名字当类型（`Vec`、`String`）。
    pub capital_types: bool,
    /// 行注释的记号；空的是没有。
    pub comment: String,
    /// 块注释的头和尾（`/*`、`*/`），能跨行。
    pub block_comment: Option<[String; 2]>,
    /// 单引号括起来的也是字符串。
    pub single_quote_strings: bool,
    /// 反引号括起来的也是字符串。
    pub backtick_strings: bool,
    /// 三引号字符串（Python），能跨行。
    pub triple_quote_strings: bool,
    /// `名字!` 是宏（Rust）。
    pub macros: bool,
    /// `#[…]` 是属性（Rust）。
    pub attributes: bool,
    /// 一行打头的 `#名字` 是预处理指令（C/C++ 的 `#include`、`#define`）。
    pub preprocessor: bool,
    /// `@名字` 是装饰器、注解。
    pub decorators: bool,
    /// `$名字`、`${…}`、`$(…)` 是变量（shell、PHP、Makefile）。
    pub variables: bool,
    /// `-v`、`--force` 是命令的参数（shell）。
    pub flags: bool,
    /// 键和值之间的记号（`:`、`=`）：一行打头（或 `{`、`,`、`-` 后面）紧跟这个记号的名字、字符串是键。空的是不认键。
    pub keys: String,
    /// 一行只有 `[段]` 的是段名（TOML、INI）。
    pub sections: bool,
    /// `<标签 属性="…">`（HTML、XML）。
    pub tags: bool,
    /// diff：`+` 开头的行是加的、`-` 开头的是删的。
    pub diff: bool,
}

/// 没写的都是不认（原来每格 `#[serde(default)]`）；`names`（名字和别名，找的时候照切表时读好的那一份，[`Languages::find`]）
/// 要有、这里不读；不认得的格报错（原来的 `deny_unknown_fields`）。
impl FromJson for Language {
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct Language")?;
        f.ignore("names")?;
        let language = Language {
            keywords: f.or_default("keywords")?,
            ignore_case: f.or_default("ignore_case")?,
            types: f.or_default("types")?,
            constants: f.or_default("constants")?,
            capital_types: f.or_default("capital_types")?,
            comment: f.or_default("comment")?,
            block_comment: f.or_default("block_comment")?,
            single_quote_strings: f.or_default("single_quote_strings")?,
            backtick_strings: f.or_default("backtick_strings")?,
            triple_quote_strings: f.or_default("triple_quote_strings")?,
            macros: f.or_default("macros")?,
            attributes: f.or_default("attributes")?,
            preprocessor: f.or_default("preprocessor")?,
            decorators: f.or_default("decorators")?,
            variables: f.or_default("variables")?,
            flags: f.or_default("flags")?,
            keys: f.or_default("keys")?,
            sections: f.or_default("sections")?,
            tags: f.or_default("tags")?,
            diff: f.or_default("diff")?,
        };
        f.deny_unknown()?;
        Ok(language)
    }
}

impl Languages {
    /// 拿着 `code.json` 的原文，这时不读。
    pub const fn new(text: &'static str) -> Self {
        Self {
            text,
            entries: OnceLock::new(),
        }
    }

    /// 照代码块开头写的语言找；没写语言、没登记的是 `None`。没写语言的不去读表。
    ///
    /// # Panics
    ///
    /// 编进程序的 `code.json` 读不懂：安装坏了才会有，测试把每一条都解一遍守着（`code/tests.rs`）。
    pub fn find(&self, name: &str) -> Option<&Language> {
        let name = name.trim().to_lowercase();
        if name.is_empty() {
            return None;
        }
        let entry = self
            .entries()
            .iter()
            .find(|entry| entry.names.contains(&name))?;
        Some(
            entry.language.get_or_init(|| {
                crate::json::from_str(entry.raw).expect("编进程序的 code.json 读得懂")
            }),
        )
    }

    /// 切好的一条条：第一次要时切。
    fn entries(&self) -> &[Entry] {
        self.entries.get_or_init(|| {
            shell(self.text)
                .expect("编进程序的 code.json 读得懂")
                .into_iter()
                .map(|raw| {
                    let names = names(raw).expect("编进程序的 code.json 读得懂");
                    Entry {
                        names: names.iter().map(|n| n.to_lowercase()).collect(),
                        raw,
                        language: OnceLock::new(),
                    }
                })
                .collect()
        })
    }

    /// 表里每一条的头一个名字（测试用）。
    #[cfg(test)]
    pub(crate) fn firsts(&self) -> Vec<String> {
        self.entries()
            .iter()
            .filter_map(|entry| entry.names.first().cloned())
            .collect()
    }

    /// 解过的有几条（测试用）。
    #[cfg(test)]
    pub(crate) fn read(&self) -> usize {
        self.entries.get().map_or(0, |all| {
            all.iter().filter(|e| e.language.get().is_some()).count()
        })
    }

    /// 切过没有（测试用）。
    #[cfg(test)]
    pub(crate) fn opened(&self) -> bool {
        self.entries.get().is_some()
    }
}

/// 走到哪了：上一行留下的块注释、三引号字符串接到这一行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
    /// 平常。
    Code,
    /// 在块注释里。
    Comment,
    /// 在三引号字符串里，引号是哪种。
    Triple(char),
}

/// 一个代码块的着色：一行一行喂，记着上一行走到哪了。
pub struct Highlighter<'a> {
    language: Option<&'a Language>,
    keywords: HashSet<String>,
    types: HashSet<&'a str>,
    constants: HashSet<&'a str>,
    state: State,
}

impl<'a> Highlighter<'a> {
    /// 照这种语言着色；没登记的（`None`）不上色。
    pub fn new(language: Option<&'a Language>) -> Self {
        let fold = |w: &str| {
            if language.is_some_and(|l| l.ignore_case) {
                w.to_lowercase()
            } else {
                w.to_string()
            }
        };
        Self {
            language,
            keywords: language.map_or_else(HashSet::new, |l| {
                l.keywords.iter().map(|k| fold(k)).collect()
            }),
            types: language.map_or_else(HashSet::new, |l| {
                l.types.iter().map(String::as_str).collect()
            }),
            constants: language.map_or_else(HashSet::new, |l| {
                l.constants.iter().map(String::as_str).collect()
            }),
            state: State::Code,
        }
    }

    /// 走到哪了：回答流着时代码块里切开，后一截从这里接着走（`split.rs`）。只往前走：一行的颜色只看这一行和它开头时
    /// 的状态，后面来的行改不了前面的。
    pub(super) fn state(&self) -> State {
        self.state
    }

    /// 从 [`Highlighter::state`] 交回的那一处接着走。
    pub(super) fn set_state(&mut self, state: State) {
        self.state = state;
    }

    /// 一行着好色的片段，拼起来就是这一行。
    pub fn line(&mut self, line: &str) -> Vec<Piece> {
        // 没写语言、没登记的语言不上色（`tui.md`「代码着色」第 3 条）。
        if self.language.is_none() {
            return plain(line);
        }
        if self.language.is_some_and(|l| l.diff) {
            return diff_line(line);
        }
        self.scan(line)
    }

    /// 这个名字是不是关键字（照语言分不分大小写）。
    fn is_keyword(&self, word: &str) -> bool {
        if self.language.is_some_and(|l| l.ignore_case) {
            self.keywords.contains(&word.to_lowercase())
        } else {
            self.keywords.contains(word)
        }
    }
}

/// 不上色的一行：照原色。
fn plain(line: &str) -> Vec<Piece> {
    if line.is_empty() {
        return Vec::new();
    }
    vec![Piece {
        text: line.to_string(),
        style: ratatui::style::Style::new(),
        link: None,
    }]
}

/// diff 的一行：文件头和 `@@` 宏的颜色，`+` 加的颜色，`-` 删的颜色，别的原色。
fn diff_line(line: &str) -> Vec<Piece> {
    if line.is_empty() {
        return Vec::new();
    }
    let style = if line.starts_with("+++") || line.starts_with("---") || line.starts_with("@@") {
        theme::code_macro()
    } else if line.starts_with('+') {
        theme::added()
    } else if line.starts_with('-') {
        theme::removed()
    } else {
        ratatui::style::Style::new()
    };
    vec![Piece::new(line, style)]
}
