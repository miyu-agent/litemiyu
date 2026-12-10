//! 一份 TOML 里每个表头、每一格在原文的第几个字节（阶段 2 块五，改一项要的，`edit.rs`）：读的时候顺手记（`parser.rs`），
//! 只记位置和路径，不另存值。旧程序照 `toml_edit` 的文档树记；这里只记改一项、删一项用得上的几样。

use std::ops::Range;

use super::parser::{self, Parser};
use super::{Error, Value};

/// 一个表头：`[a.b]` 或者 `[[a.b]]`。
#[derive(Debug, Clone)]
pub(super) struct Header {
    /// 路径；表的数组带着第几个那一段。
    pub path: Vec<String>,
    /// 表头里写的路径（表的数组不带下标）。
    pub base: Vec<String>,
    /// 是表的数组（`[[…]]`）。
    pub array: bool,
    /// 从 `[` 到最后一个 `]`。
    pub span: Range<usize>,
}

/// 一行 `键 = 值`。
#[derive(Debug, Clone)]
pub(super) struct Entry {
    /// 写在哪张有表头的表里（最上面的是空的）。
    pub table: Vec<String>,
    /// 键（点号连着的几段）。
    pub key: Vec<String>,
    /// 键从第几个字节起。
    pub key_start: usize,
    /// 值从哪到哪（不带前后的空白、注释）。
    pub value: Range<usize>,
    /// 值是行内表。
    pub inline: bool,
}

impl Entry {
    /// 整条路径：表的路径接键。
    pub fn full(&self) -> Vec<String> {
        let mut full = self.table.clone();
        full.extend(self.key.iter().cloned());
        full
    }
}

/// 一份 TOML 的表头和格子，照在原文里的先后。
#[derive(Debug, Default)]
pub(super) struct Layout {
    pub headers: Vec<Header>,
    pub entries: Vec<Entry>,
}

/// 读 `text`，记下每个表头、每一格的位置。
pub(super) fn layout(text: &str) -> Result<Layout, Error> {
    let mut layout = Layout::default();
    parser::parse(text, Some(&mut layout))?;
    Ok(layout)
}

/// 行内表里的一格：键（几段）、键从第几个字节起、值从哪到哪。
#[derive(Debug, Clone)]
pub(super) struct Inner {
    pub key: Vec<String>,
    pub key_start: usize,
    pub value: Range<usize>,
}

/// 在 `span`（一个读得懂的行内表）里的每一格。读不懂的交回空的（调的一方已经整份读过一遍，不会走到）。
pub(super) fn inline_entries(text: &str, span: &Range<usize>) -> Vec<Inner> {
    let mut p = Parser {
        s: text.as_bytes(),
        text,
        i: span.start,
        line: 1,
        depth: 0,
    };
    let mut out = Vec::new();
    let read = (|| -> Result<(), Error> {
        if !p.eat(b'{') {
            return Ok(());
        }
        p.spaces();
        if p.eat(b'}') {
            return Ok(());
        }
        loop {
            p.spaces();
            let key_start = p.i;
            let key = p.key()?;
            p.spaces();
            if !p.eat(b'=') {
                return Err(p.err("行内表的键后面要有 ="));
            }
            p.spaces();
            let start = p.i;
            let _: Value = p.value()?;
            out.push(Inner {
                key,
                key_start,
                value: start..p.i,
            });
            p.spaces();
            if p.eat(b'}') || !p.eat(b',') {
                return Ok(());
            }
        }
    })();
    match read {
        Ok(()) => out,
        Err(_) => Vec::new(),
    }
}
