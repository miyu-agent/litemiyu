//! 读 `config.toml`：自己写的 TOML 读法，不带泛型、不用 serde。
//!
//! 认的写法：注释、`[表]`、`[[表的数组]]`（照出现的次序在路径上加一段下标）、裸键和带引号的键、点分键；值：基本字符串（带
//! 转义）、字面字符串、两种多行字符串、整数（带 `_`、`0x`/`0o`/`0b`）、浮点数、布尔、数组（可以跨行、带尾逗号和注释）、行内表。
//! 日期时间不认（litemiyu 的配置里没有），读到算错。
//!
//! 读好的是一排「路径 → 值」：行内表、子表都摊平成更长的路径，数组原样留着（元素里的行内表是 [`Value::Table`]）。
//!
//! 读法本身在 `parser.rs`；记下每一格在第几个字节（改一项要的）在 `layout.rs`；在原来的字上改一项、删一项在 [`edit`]
//! （阶段 2 块五）。

use std::fmt;

pub mod edit;
mod layout;
mod parser;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    Array(Vec<Value>),
    /// 数组里的行内表：摊平的「路径 → 值」。
    Table(Vec<(Vec<String>, Value)>),
}

/// 读好的配置：摊平的「路径 → 值」，照在文件里出现的次序。
#[derive(Debug, Default)]
pub struct Doc {
    pub entries: Vec<(Vec<String>, Value)>,
}

impl Doc {
    pub fn get(&self, path: &[&str]) -> Option<&Value> {
        self.entries
            .iter()
            .find(|(p, _)| p.len() == path.len() && p.iter().zip(path).all(|(a, b)| a == b))
            .map(|(_, v)| v)
    }

    pub fn str(&self, path: &[&str]) -> Option<&str> {
        match self.get(path) {
            Some(Value::Str(s)) => Some(s),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct Error {
    pub line: usize,
    /// 第几列（从 1 数，数的是字符）：写坏了的配置照旧程序报「第几行第几列」。指到的地方尽量
    /// 同旧程序用的 `toml_edit`：没收尾的字符串指到行尾，认不出的值指到值的开头，写了两次的键指到后一次的键。
    pub column: usize,
    pub what: &'static str,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "第 {} 行：{}", self.line, self.what)
    }
}

pub fn parse(text: &str) -> Result<Doc, Error> {
    parser::parse(text, None)
}

/// 每个表头、每一行 `键 = 值` 的整条路径和它在第几行（从 1 数），照在原文里的先后：报错时指出写在哪一行（阶段 3 的 MCP 服务，
/// 同旧程序照 `toml_edit` 记下的位置算行号）。行内表里的键算在那一行 `键 = 值` 上。读不懂的是空的。
pub fn lines(text: &str) -> Vec<(Vec<String>, usize)> {
    let Ok(layout) = layout::layout(text) else {
        return Vec::new();
    };
    let mut at: Vec<(usize, Vec<String>)> = layout
        .headers
        .iter()
        .map(|h| (h.span.start, h.path.clone()))
        .chain(layout.entries.iter().map(|e| (e.key_start, e.full())))
        .collect();
    at.sort_by_key(|(start, _)| *start);
    at.into_iter()
        .map(|(start, path)| (path, text[..start].matches('\n').count() + 1))
        .collect()
}

/// TOML 的基本字符串（同旧程序 `value.rs` 的 `quoted`）：`"`、`\`、换行、回车、制表符照转义写，别的控制字符写成 `\uXXXX`。
pub fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// 几段接成点号连着的键：只有字母、数字、`-`、`_` 的一段裸着写，别的写成带双引号的一段（同旧程序 `key::join`）。
pub fn join<S: AsRef<str>>(segments: &[S]) -> String {
    segments
        .iter()
        .map(|segment| {
            let segment = segment.as_ref();
            let bare = !segment.is_empty()
                && segment
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
            match bare {
                true => segment.to_owned(),
                false => quoted(segment),
            }
        })
        .collect::<Vec<_>>()
        .join(".")
}

#[cfg(test)]
mod tests;
