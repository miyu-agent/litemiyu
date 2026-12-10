//! TOML 的读法本身（从 `toml.rs` 拆出来，阶段 2 块五）：一个字节一个字节往前读。给了 [`Layout`] 的，顺手记下每个表头、每一格
//! 在原文的第几个字节（改一项要的，`edit.rs`）。

use super::layout::{Entry, Header, Layout};
use super::{Doc, Error, Value};

/// 读 `text`；给了 `layout` 的另记每一格的位置。
pub(super) fn parse(text: &str, mut layout: Option<&mut Layout>) -> Result<Doc, Error> {
    let mut p = Parser {
        s: text.as_bytes(),
        text,
        i: 0,
        line: 1,
        depth: 0,
    };
    let mut doc = Doc::default();
    let mut table: Vec<String> = Vec::new();
    let mut arrays: Vec<(Vec<String>, usize)> = Vec::new();
    // 写过的 `[表头]`：同一张表写两次的指到后一次的表名（同旧程序用的 `toml_edit`，「第 14 行第 2 列」）。
    let mut tables: Vec<Vec<String>> = Vec::new();
    loop {
        p.blank_lines()?;
        if p.i >= p.s.len() {
            return Ok(doc);
        }
        if p.peek() == Some(b'[') {
            let start = p.i;
            let double = p.s.get(p.i + 1) == Some(&b'[');
            p.i += if double { 2 } else { 1 };
            p.spaces();
            let name_at = p.i;
            let mut path = p.key()?;
            p.spaces();
            if !p.eat(b']') || (double && !p.eat(b']')) {
                return Err(p.err("表头没有用 ] 收尾"));
            }
            // 数组表下面的子表（`[[a]]` 后面的 `[a.b]`）每一节可以再写一次，不比。
            if !double && !arrays.iter().any(|(k, _)| path.starts_with(k)) {
                if tables.contains(&path) {
                    return Err(p.err_at(name_at, "同一张表写了两次"));
                }
                tables.push(path.clone());
            }
            let base = path.clone();
            if double {
                let n = match arrays.iter_mut().find(|(k, _)| *k == path) {
                    Some((_, n)) => {
                        *n += 1;
                        *n
                    }
                    None => {
                        arrays.push((path.clone(), 0));
                        0
                    }
                };
                path.push(n.to_string());
            }
            if let Some(layout) = layout.as_deref_mut() {
                layout.headers.push(Header {
                    path: path.clone(),
                    base,
                    array: double,
                    span: start..p.i,
                });
            }
            table = path;
            p.end_of_line()?;
            continue;
        }
        let key_start = p.i;
        let key = p.key()?;
        p.spaces();
        if !p.eat(b'=') {
            return Err(p.err("键后面要有 ="));
        }
        p.spaces();
        let value_start = p.i;
        let value = p.value()?;
        if let Some(layout) = layout.as_deref_mut() {
            layout.entries.push(Entry {
                table: table.clone(),
                key: key.clone(),
                key_start,
                value: value_start..p.i,
                inline: matches!(value, Value::Table(_)),
            });
        }
        let mut path = table.clone();
        path.extend(key);
        insert(&mut doc.entries, path, value, &p, key_start)?;
        p.end_of_line()?;
    }
}

fn insert(
    entries: &mut Vec<(Vec<String>, Value)>,
    path: Vec<String>,
    value: Value,
    p: &Parser,
    key_start: usize,
) -> Result<(), Error> {
    if let Value::Table(inner) = value {
        for (k, v) in inner {
            let mut full = path.clone();
            full.extend(k);
            insert(entries, full, v, p, key_start)?;
        }
        return Ok(());
    }
    if entries.iter().any(|(k, _)| *k == path) {
        return Err(p.err_at(key_start, "同一个键写了两次"));
    }
    entries.push((path, value));
    Ok(())
}

pub(super) struct Parser<'a> {
    pub(super) s: &'a [u8],
    pub(super) text: &'a str,
    pub(super) i: usize,
    pub(super) line: usize,
    /// 现在在几层数组、行内表里（[`DEPTH`]）。
    pub(super) depth: usize,
}

/// 数组、行内表最多套几层（2026-11-28 帮手八十八）：读法一层递归一次，坏文件套上千层时会把小栈的线程（256 KiB）撑爆，单进程里
/// 就是整个程序结束。再深的照读不懂报。人写的配置用不到几层。
const DEPTH: usize = 64;

impl Parser<'_> {
    pub(super) fn err(&self, what: &'static str) -> Error {
        self.err_at(self.i, what)
    }

    /// 指到第 `at` 个字节的错（行照现在读到的那一行）。
    pub(super) fn err_at(&self, at: usize, what: &'static str) -> Error {
        let before = self.text.get(..at).unwrap_or(self.text);
        let line_start = before.rfind('\n').map_or(0, |n| n + 1);
        Error {
            line: self.line,
            column: before[line_start..].chars().count() + 1,
            what,
        }
    }

    pub(super) fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    pub(super) fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    pub(super) fn spaces(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.i += 1;
        }
    }

    fn comment(&mut self) {
        if self.peek() == Some(b'#') {
            while !matches!(self.peek(), None | Some(b'\n')) {
                self.i += 1;
            }
        }
    }

    fn newline(&mut self) -> bool {
        if self.peek() == Some(b'\r') && self.s.get(self.i + 1) == Some(&b'\n') {
            self.i += 1;
        }
        if self.eat(b'\n') {
            self.line += 1;
            true
        } else {
            false
        }
    }

    fn blank_lines(&mut self) -> Result<(), Error> {
        loop {
            self.spaces();
            self.comment();
            if !self.newline() {
                return Ok(());
            }
        }
    }

    fn end_of_line(&mut self) -> Result<(), Error> {
        self.spaces();
        self.comment();
        if self.i >= self.s.len() || self.newline() {
            Ok(())
        } else {
            Err(self.err("这一行后面还有多余的字"))
        }
    }

    /// 键（可以点分）：各段是裸键或者带引号的。
    pub(super) fn key(&mut self) -> Result<Vec<String>, Error> {
        let mut out = Vec::new();
        loop {
            self.spaces();
            let part = match self.peek() {
                Some(b'"') => self.basic_string()?,
                Some(b'\'') => self.literal_string()?,
                _ => {
                    let start = self.i;
                    while matches!(self.peek(), Some(c) if c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
                    {
                        self.i += 1;
                    }
                    if start == self.i {
                        return Err(self.err("这里要一个键"));
                    }
                    self.text[start..self.i].to_owned()
                }
            };
            out.push(part);
            self.spaces();
            if !self.eat(b'.') {
                return Ok(out);
            }
        }
    }

    pub(super) fn value(&mut self) -> Result<Value, Error> {
        match self.peek() {
            Some(b'"') => Ok(Value::Str(self.basic_string()?)),
            Some(b'\'') => Ok(Value::Str(self.literal_string()?)),
            Some(b'[' | b'{') if self.depth >= DEPTH => Err(self.err("数组、行内表套得太深")),
            Some(b'[') => self.nested(Self::array),
            Some(b'{') => self.nested(Self::inline_table),
            Some(b't') if self.s[self.i..].starts_with(b"true") => {
                self.i += 4;
                Ok(Value::Bool(true))
            }
            Some(b'f') if self.s[self.i..].starts_with(b"false") => {
                self.i += 5;
                Ok(Value::Bool(false))
            }
            Some(_) => self.number(),
            None => Err(self.err("= 后面没有值")),
        }
    }

    /// 读一层数组、行内表：层数加一，读完减回去。
    fn nested(&mut self, read: fn(&mut Self) -> Result<Value, Error>) -> Result<Value, Error> {
        self.depth += 1;
        let got = read(self);
        self.depth -= 1;
        got
    }

    fn number(&mut self) -> Result<Value, Error> {
        let start = self.i;
        while matches!(self.peek(), Some(c) if c.is_ascii_alphanumeric() || matches!(c, b'_' | b'+' | b'-' | b'.'))
        {
            self.i += 1;
        }
        let raw: String = self.text[start..self.i]
            .chars()
            .filter(|&c| c != '_')
            .collect();
        let bad = || self.err_at(start, "认不出的值（数、字符串、布尔、数组、行内表以外的）");
        match raw.as_str() {
            "inf" | "+inf" => return Ok(Value::Float(f64::INFINITY)),
            "-inf" => return Ok(Value::Float(f64::NEG_INFINITY)),
            "nan" | "+nan" | "-nan" => return Ok(Value::Float(f64::NAN)),
            _ => {}
        }
        for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
            if let Some(digits) = raw.strip_prefix(prefix) {
                return i64::from_str_radix(digits, radix)
                    .map(Value::Int)
                    .map_err(|_| bad());
            }
        }
        if raw.contains(['.', 'e', 'E']) && !raw.starts_with(['.']) {
            return raw.parse::<f64>().map(Value::Float).map_err(|_| bad());
        }
        raw.parse::<i64>().map(Value::Int).map_err(|_| bad())
    }

    fn array(&mut self) -> Result<Value, Error> {
        self.i += 1;
        let mut out = Vec::new();
        loop {
            self.blank_lines()?;
            if self.eat(b']') {
                return Ok(Value::Array(out));
            }
            out.push(self.value()?);
            self.blank_lines()?;
            if self.eat(b']') {
                return Ok(Value::Array(out));
            }
            if !self.eat(b',') {
                return Err(self.err("数组的元素之间要有逗号"));
            }
        }
    }

    fn inline_table(&mut self) -> Result<Value, Error> {
        self.i += 1;
        let mut out = Vec::new();
        self.spaces();
        if self.eat(b'}') {
            return Ok(Value::Table(out));
        }
        loop {
            let key_start = self.i;
            let key = self.key()?;
            self.spaces();
            if !self.eat(b'=') {
                return Err(self.err("行内表的键后面要有 ="));
            }
            self.spaces();
            let value = self.value()?;
            insert(&mut out, key, value, self, key_start)?;
            self.spaces();
            if self.eat(b'}') {
                return Ok(Value::Table(out));
            }
            if !self.eat(b',') {
                return Err(self.err("行内表的项之间要有逗号"));
            }
            self.spaces();
        }
    }

    pub(super) fn literal_string(&mut self) -> Result<String, Error> {
        if self.s[self.i..].starts_with(b"'''") {
            self.i += 3;
            self.newline();
            let start = self.i;
            while !self.s[self.i..].starts_with(b"'''") {
                if self.i >= self.s.len() {
                    return Err(self.err("多行字面字符串没有收尾"));
                }
                if self.s[self.i] == b'\n' {
                    self.line += 1;
                }
                self.i += 1;
            }
            let out = self.text[start..self.i].to_owned();
            self.i += 3;
            return Ok(out);
        }
        self.i += 1;
        let start = self.i;
        while self.peek() != Some(b'\'') {
            if matches!(self.peek(), None | Some(b'\n')) {
                return Err(self.err("字面字符串没有收尾"));
            }
            self.i += 1;
        }
        let out = self.text[start..self.i].to_owned();
        self.i += 1;
        Ok(out)
    }

    pub(super) fn basic_string(&mut self) -> Result<String, Error> {
        let multi = self.s[self.i..].starts_with(b"\"\"\"");
        self.i += if multi { 3 } else { 1 };
        if multi {
            self.newline();
        }
        let mut out = String::new();
        loop {
            let Some(c) = self.peek() else {
                return Err(self.err("字符串没有收尾"));
            };
            if multi && self.s[self.i..].starts_with(b"\"\"\"") {
                self.i += 3;
                return Ok(out);
            }
            if !multi && c == b'"' {
                self.i += 1;
                return Ok(out);
            }
            if c == b'\n' {
                if !multi {
                    return Err(self.err("单行字符串里不能换行"));
                }
                self.line += 1;
            }
            if c == b'\\' {
                self.i += 1;
                let e = self.peek().ok_or_else(|| self.err("字符串没有收尾"))?;
                self.i += 1;
                match e {
                    b'n' => out.push('\n'),
                    b't' => out.push('\t'),
                    b'r' => out.push('\r'),
                    b'b' => out.push('\u{8}'),
                    b'f' => out.push('\u{c}'),
                    b'e' => out.push('\u{1b}'),
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'u' | b'U' => {
                        let n = if e == b'u' { 4 } else { 8 };
                        let hex = self
                            .text
                            .get(self.i..self.i + n)
                            .ok_or_else(|| self.err("\\u 后面的位数不够"))?;
                        let code = u32::from_str_radix(hex, 16)
                            .map_err(|_| self.err("\\u 后面不是十六进制"))?;
                        out.push(char::from_u32(code).ok_or_else(|| self.err("\\u 不是合法的字"))?);
                        self.i += n;
                    }
                    b'\n' | b' ' | b'\t' | b'\r' if multi => {
                        // 行尾的反斜杠：吃掉换行和下一行开头的空白。
                        self.i -= 1;
                        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
                            if self.peek() == Some(b'\n') {
                                self.line += 1;
                            }
                            self.i += 1;
                        }
                    }
                    _ => return Err(self.err("认不出的转义")),
                }
                continue;
            }
            let ch = self.text[self.i..]
                .chars()
                .next()
                .ok_or_else(|| self.err("字符串没有收尾"))?;
            out.push(ch);
            self.i += ch.len_utf8();
        }
    }
}
