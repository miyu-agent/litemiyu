//! 用量的本地估算照旧程序内核的数法（`lm-kernel/src/kernel/estimate.rs`，阶段 3 补）：数的不是编好的请求体，是里面的字——
//! 一条消息的文字、思考、工具调用的名字和参数，UTF-8 字节加起来除以 4、向上取整（每条消息取一次整）；一张图照固定的 2000；
//! 工具面照它规范的 JSON（`{"name","description","parameters"}` 的数组，不带 OpenAI Chat 外面那一层）、系统提示照它的字节，各取
//! 一次整。JSON 的键、引号、转义、调用编号这些结构不算。
//!
//! 一条消息的字是从它编成的 OpenAI Chat 的那一条里数出来的（[`Content`]：边写边数，不另存一份），所以三种接口照同一个数法，同
//! 旧程序在内核的请求上数。旧程序给 DeepSeek 的图另有一套算法，这里没有搬（一律照 2000）。

use std::io::{self, Write};

/// 几个 UTF-8 字节算一个 token（同旧程序 `estimate::BYTES_PER_TOKEN`）。
pub(crate) const BYTES_PER_TOKEN: u64 = 4;

/// 一张图算多少 token（旧程序 `Flat` 的出厂值）：数字节时记成这么多字节的 4 倍，取整时正好是它。
pub(crate) const IMAGE_BYTES: u64 = 2000 * BYTES_PER_TOKEN;

/// 几个字节算几个 token：除以 4，向上取整。
pub(crate) fn tokens(bytes: u64) -> u64 {
    bytes.div_ceil(BYTES_PER_TOKEN)
}

/// 一段 JSON 字符串的原文（带引号）里有几个字节的字。
pub(crate) fn literal(text: &[u8]) -> u64 {
    // 没有转义的（平常的字都是这样）：引号里面的字节数就是字数，不用一个字节一个字节地走（2026-11-28 帮手六十四：估用量每条回答
    // 都要数一遍思考的原文）。
    if let [b'"', inner @ .., b'"'] = text
        && !inner.contains(&b'\\')
    {
        return inner.len() as u64;
    }
    let mut c = Content::text();
    // 数进内存不会出错。
    let _ = c.write_all(text);
    c.bytes
}

/// 工具面（OpenAI Chat 写法的数组）照旧程序规范的 JSON 算多少 token：每一件去掉外面的 `{"type":"function","function":…}`，
/// 接成数组。没有工具的是 0（不发）。
pub(crate) fn face(tools: &str) -> u64 {
    let mut inner = 0u64;
    let mut n = 0u64;
    let read = lm2_json::raw::elements(tools.as_bytes(), &mut |raw| {
        n += 1;
        let mut function = 0;
        lm2_json::raw::fields(raw, &mut |key, value| {
            if key == "function" {
                function = value.len();
            }
            Ok(())
        })?;
        inner += function as u64;
        Ok(())
    });
    if read.is_err() || n == 0 {
        return 0;
    }
    tokens(inner + (n - 1) + 2)
}

/// 一条回答里编成的 OpenAI Chat 那一条以外、旧程序内核另外数进去的字有几个字节（`estimate.rs` 的 `blocks_of`）：
///
/// - 思考的字（记录的 `reasoning`）：旧程序一律数，不管这一家回不回传、写回哪一格（2026-11-28 帮手六十四：Anthropic、Responses
///   带着 `kept` 的回答编成 OpenAI Chat 时不写思考，原来一个字都没算）。
/// - 每次调用的编号（帮手四十九）：OpenAI Chat、Anthropic 记成 `{"id":"…"}`，Responses 记成 `{"call_id":"…"}`。
/// - 思考的私有数据（`kept`，帮手六十四）：Anthropic 每块思考的签名 `{"signature":"…"}`、加密的思考 `{"redacted":"…"}`；
///   Responses 每项加密的思考 `{"id":"…","encrypted_content":"…"}`、带 `phase` 的正文 `{"phase":"…"}`（施工 PH-1，同 Miyu
///   ME-2 照正文块私有数据的 JSON 算）；OpenAI Chat 有思考的记思考从哪一格来
///   （`{"field":"reasoning_content"}`）。
///
/// 是哪一家的照 `kept` 的 `family`；没有 `kept` 的照现在连着的 `driver`（同帮手四十九）。
pub(crate) fn private(line: &[u8], driver: crate::drivers::Driver) -> u64 {
    use crate::drivers::Driver;
    let (mut ids, mut id_bytes, mut words) = (0u64, 0u64, 0u64);
    let (mut field, mut family, mut kept_bytes) = (None::<&[u8]>, None::<Driver>, 0u64);
    let mut reasoning = false;
    let read = lm2_json::raw::fields(line, &mut |key, value| {
        match key {
            "calls" => lm2_json::raw::elements(value, &mut |call| {
                lm2_json::raw::fields(call, &mut |key, value| {
                    if key == "id" {
                        ids += 1;
                        id_bytes += value.len() as u64;
                    }
                    Ok(())
                })
            })?,
            "reasoning" => {
                reasoning = value.len() > 2;
                words = literal(value);
            }
            "kept" => lm2_json::raw::fields(value, &mut |key, value| {
                match key {
                    "family" => {
                        family = match value {
                            br#""openai-chat""# => Some(Driver::Chat),
                            br#""anthropic""# => Some(Driver::Anthropic),
                            br#""openai-responses""# => Some(Driver::Responses),
                            _ => None,
                        }
                    }
                    "field" => field = Some(value),
                    "blocks" | "items" => kept_bytes = kept_private(value)?,
                    _ => {}
                }
                Ok(())
            })?,
            _ => {}
        }
        Ok(())
    });
    if read.is_err() {
        return 0;
    }
    let from = family.unwrap_or(driver);
    let id_shape = match from {
        Driver::Responses => br#"{"call_id":}"#.len() as u64,
        _ => br#"{"id":}"#.len() as u64,
    };
    let mut bytes = words + ids * id_shape + id_bytes + kept_bytes;
    if reasoning && from == Driver::Chat {
        let field = field.map_or(br#""reasoning_content""#.len(), <[u8]>::len) as u64;
        bytes += br#"{"field":}"#.len() as u64 + field;
    }
    bytes
}

/// `kept` 里每一块（Anthropic 的 `blocks`、Responses 的 `items`）照旧程序记成私有数据的样子有几个字节：签名
/// `{"signature":<签名>}`、加密的思考 `{"redacted":<data>}`、`{"id":<id>,"encrypted_content":<加密的思考>}`（旧程序只在两样都有
/// 时记）、正文的 `{"phase":<phase>}`（施工 PH-1）。原文照记录里的（同旧程序用 JSON 写出来的一样，都是带引号、转义过的字符串）。
fn kept_private(list: &[u8]) -> Result<u64, lm2_json::Error> {
    let mut bytes = 0u64;
    lm2_json::raw::elements(list, &mut |entry| {
        let (mut id, mut encrypted) = (None::<usize>, None::<usize>);
        lm2_json::raw::fields(entry, &mut |key, value| {
            match key {
                "signature" => bytes += br#"{"signature":}"#.len() as u64 + value.len() as u64,
                "redacted" => bytes += br#"{"redacted":}"#.len() as u64 + value.len() as u64,
                "phase" => bytes += br#"{"phase":}"#.len() as u64 + value.len() as u64,
                "id" => id = Some(value.len()),
                "encrypted_content" => encrypted = Some(value.len()),
                _ => {}
            }
            Ok(())
        })?;
        if let (Some(id), Some(encrypted)) = (id, encrypted) {
            bytes += (br#"{"id":,"encrypted_content":}"#.len() + id + encrypted) as u64;
        }
        Ok(())
    })?;
    Ok(bytes)
}

/// 正在读的那一段是什么。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    /// 要数的字：`content`、`text`、`reasoning_content`、调用的 `arguments`、`function` 里的 `name`。
    Counted,
    /// 一张图（`image_url`）：进去时记 [`IMAGE_BYTES`]。
    Image,
    Other,
}

/// 一层：对象（下一个字符串是不是键、这一层的键是什么）或数组（它挂在哪个键下面）。
#[derive(Clone, Copy)]
struct Level {
    object: bool,
    want_key: bool,
    key: Key,
    /// 这一层是 `function` 对象（里面的 `name` 要数）。
    function: bool,
}

/// 边写边数一条 OpenAI Chat 消息（或者一段 JSON 字符串的原文）里的字（模块文档）。不分配，跨几次 `write` 也接得上。
pub(crate) struct Content {
    pub bytes: u64,
    stack: Vec<Level>,
    /// 在字符串里：是不是键、要不要数。
    string: Option<(bool, bool)>,
    /// 反斜杠后面：`\uXXXX` 还差几位、攒着的值。
    escape: Option<(u8, u32)>,
    /// 键攒着的字（只认几个短的）。
    key: [u8; 20],
    key_len: usize,
    /// 刚读完的键是什么、是不是 `function`。
    pending: (Key, bool),
    /// 只数一段字符串的原文（[`literal`]）。
    text_only: bool,
}

impl Content {
    pub(crate) fn new() -> Content {
        Content {
            bytes: 0,
            stack: Vec::with_capacity(8),
            string: None,
            escape: None,
            key: [0; 20],
            key_len: 0,
            pending: (Key::Other, false),
            text_only: false,
        }
    }

    fn text() -> Content {
        Content {
            text_only: true,
            ..Content::new()
        }
    }

    /// 接下来的值挂在哪个键下面（对象里是刚读完的键，数组里是数组挂着的那个键）。
    fn value_key(&self) -> (Key, bool) {
        match self.stack.last() {
            _ if self.text_only => (Key::Counted, false),
            Some(l) if l.object => self.pending,
            Some(l) => (l.key, false),
            None => (Key::Other, false),
        }
    }

    fn key_done(&mut self) {
        let k = &self.key[..self.key_len];
        let in_function = self.stack.last().is_some_and(|l| l.function);
        let kind = match k {
            // 思考不在这里数（回传与否、写进哪一格照这一家的写法，旧程序一律数）：[`private`] 照记录里的原文数。
            b"content" | b"text" | b"arguments" => Key::Counted,
            b"name" if in_function => Key::Counted,
            b"image_url" => Key::Image,
            _ => Key::Other,
        };
        self.pending = (kind, k == b"function");
    }

    fn byte(&mut self, b: u8) {
        if let Some((is_key, counted)) = self.string {
            if let Some((left, value)) = self.escape {
                if left == 0 {
                    // 反斜杠后面那一个：`u` 接四位十六进制，别的一个字节。
                    if b == b'u' {
                        self.escape = Some((4, 0));
                    } else {
                        self.escape = None;
                        self.one(is_key, counted, b'?', 1);
                    }
                    return;
                }
                let digit = (b as char).to_digit(16).unwrap_or(0);
                let value = value * 16 + digit;
                if left > 1 {
                    self.escape = Some((left - 1, value));
                    return;
                }
                self.escape = None;
                // 一对代理项照四个字节算在前一半上。
                let n = match value {
                    0..=0x7f => 1,
                    0x80..=0x7ff => 2,
                    0xd800..=0xdbff => 4,
                    0xdc00..=0xdfff => 0,
                    _ => 3,
                };
                self.one(is_key, counted, b'?', n);
                return;
            }
            match b {
                b'\\' => self.escape = Some((0, 0)),
                b'"' => {
                    self.string = None;
                    if is_key {
                        self.key_done();
                    }
                }
                _ => self.one(is_key, counted, b, 1),
            }
            return;
        }
        match b {
            b'"' => {
                let is_key = self.stack.last().is_some_and(|l| l.object && l.want_key);
                let counted = !is_key && self.value_key().0 == Key::Counted;
                if is_key {
                    self.key_len = 0;
                }
                self.string = Some((is_key, counted));
            }
            b'{' | b'[' => {
                let (key, function) = self.value_key();
                if b == b'{' && key == Key::Image {
                    self.bytes += IMAGE_BYTES;
                }
                if let Some(l) = self.stack.last_mut() {
                    l.want_key = false;
                }
                self.stack.push(Level {
                    object: b == b'{',
                    want_key: b == b'{',
                    key,
                    function,
                });
            }
            b'}' | b']' => {
                self.stack.pop();
            }
            b':' => {
                if let Some(l) = self.stack.last_mut() {
                    l.want_key = false;
                }
            }
            b',' => {
                if let Some(l) = self.stack.last_mut()
                    && l.object
                {
                    l.want_key = true;
                }
            }
            _ => {}
        }
    }

    /// 字符串里的一个字（`n` 个字节）：键攒下 `b`（键里不认转义，转义出来的字记成 `?`；太长的键认不出来），值要数的数上。
    fn one(&mut self, is_key: bool, counted: bool, b: u8, n: u64) {
        if is_key {
            match self.key.get_mut(self.key_len) {
                Some(slot) => {
                    *slot = b;
                    self.key_len += 1;
                }
                None => self.key[0] = b'?',
            }
        } else if counted {
            self.bytes += n;
        }
    }
}

impl Write for Content {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        for &b in buf {
            self.byte(b);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
