//! 写法：逗号、冒号由它管，字符串照 JSON 的规矩转义。

use std::io::{self, Write};

/// 往 [`Write`] 里写 JSON。逗号、冒号由它管：调用的一方只管照顺序叫 `begin_object`、`key`、值……
///
/// 写错了顺序（例如对象里没给键就写值、没开就关）是调用的一方的毛病：调试版 `debug_assert!` 拦住，发版不查。
///
/// 每个记号一次 `write_all`，`out` 最好带缓冲（例如 [`std::io::BufWriter`]）。
pub struct Writer<'a> {
    out: &'a mut dyn Write,
    /// 下一个值或键前面要不要逗号（这一层已经写过东西了）。
    comma: bool,
    /// 上一个写的是键，下一个该是它的值。
    after_key: bool,
    /// 嵌套几层（只给 `debug_assert!` 用）。
    depth: u32,
    /// 每层一位，1 是对象；最低位是最里面一层（只给 `debug_assert!` 用，超过 128 层的不核对）。
    kinds: u128,
}

impl<'a> Writer<'a> {
    pub fn new(out: &'a mut dyn Write) -> Writer<'a> {
        Writer {
            out,
            comma: false,
            after_key: false,
            depth: 0,
            kinds: 0,
        }
    }

    fn in_object(&self) -> bool {
        self.depth > 0 && self.kinds & 1 == 1
    }

    /// 一个值的前面：核对顺序，补逗号。
    fn pre(&mut self) -> io::Result<()> {
        debug_assert!(
            if self.depth == 0 {
                !self.comma
            } else {
                !self.in_object() || self.after_key
            },
            "JSON 写的顺序不对：顶层只许一个值，对象里的值前面要有键"
        );
        if self.comma {
            self.out.write_all(b",")?;
        }
        self.after_key = false;
        Ok(())
    }

    /// 一个值写完了。
    fn post(&mut self) -> io::Result<()> {
        self.comma = true;
        Ok(())
    }

    fn scalar(&mut self, text: &[u8]) -> io::Result<()> {
        self.pre()?;
        self.out.write_all(text)?;
        self.post()
    }

    fn begin(&mut self, obj: bool) -> io::Result<()> {
        self.pre()?;
        self.out.write_all(if obj { b"{" } else { b"[" })?;
        self.kinds = (self.kinds << 1) | obj as u128;
        self.depth += 1;
        self.comma = false;
        Ok(())
    }

    fn end(&mut self, obj: bool) -> io::Result<()> {
        debug_assert!(
            self.depth > 0 && self.in_object() == obj && !self.after_key,
            "JSON 写的顺序不对：收尾和开头对不上"
        );
        self.out.write_all(if obj { b"}" } else { b"]" })?;
        self.kinds >>= 1;
        self.depth = self.depth.saturating_sub(1);
        self.post()
    }

    pub fn begin_object(&mut self) -> io::Result<()> {
        self.begin(true)
    }
    pub fn end_object(&mut self) -> io::Result<()> {
        self.end(true)
    }
    pub fn begin_array(&mut self) -> io::Result<()> {
        self.begin(false)
    }
    pub fn end_array(&mut self) -> io::Result<()> {
        self.end(false)
    }
    /// 对象里的一个键。
    pub fn key(&mut self, key: &str) -> io::Result<()> {
        debug_assert!(
            self.in_object() && !self.after_key,
            "JSON 写的顺序不对：键只能写在对象里、值的前面"
        );
        if self.comma {
            self.out.write_all(b",")?;
        }
        self.out.write_all(b"\"")?;
        escape(self.out, key)?;
        self.out.write_all(b"\":")?;
        self.after_key = true;
        self.comma = false;
        Ok(())
    }
    pub fn string(&mut self, value: &str) -> io::Result<()> {
        self.pre()?;
        self.out.write_all(b"\"")?;
        escape(self.out, value)?;
        self.out.write_all(b"\"")?;
        self.post()
    }
    /// 一个已经是 JSON 的值，原样写进去（例如日志里存着的工具参数）。不核对。
    pub fn raw(&mut self, json: &str) -> io::Result<()> {
        self.scalar(json.as_bytes())
    }
    pub fn u64(&mut self, value: u64) -> io::Result<()> {
        self.pre()?;
        write!(self.out, "{value}")?;
        self.post()
    }
    pub fn i64(&mut self, value: i64) -> io::Result<()> {
        self.pre()?;
        write!(self.out, "{value}")?;
        self.post()
    }
    /// 不是有限的数（NaN、无穷）写成 `null`。
    ///
    /// 有限的数照 Rust 的 `{:?}` 写：读回来一位不差，整数形式的带 `.0`（`3.0`），很大很小的用指数（`1e300`、`1e-7`），
    /// 都是合法的 JSON。
    pub fn f64(&mut self, value: f64) -> io::Result<()> {
        if !value.is_finite() {
            return self.null();
        }
        self.pre()?;
        write!(self.out, "{value:?}")?;
        self.post()
    }
    pub fn bool(&mut self, value: bool) -> io::Result<()> {
        self.scalar(if value { b"true" } else { b"false" })
    }
    pub fn null(&mut self) -> io::Result<()> {
        self.scalar(b"null")
    }
}

/// 把 `text` 照 JSON 字符串的规矩转义（不带两边的引号）写进 `out`：`"`、`\`、控制字符转义，别的原样（不转 `\u` 非 ASCII）。
///
/// `\n`、`\r`、`\t` 写短的，别的控制字符写 `\u00XX`。
///
/// 要转义的字节照读法找字符串里停下来的字节的那一个找（`reader/scan.rs` 的 `stop_at`，一次看 8 个字节；2026-11-28 帮手六十六），
/// 原来逐字节比。要转义的正是那几个字节（引号、反斜杠、小于 0x20 的），写出来的一个字节不变。
pub fn escape(out: &mut dyn Write, text: &str) -> io::Result<()> {
    let bytes = text.as_bytes();
    let mut start = 0;
    while let Some(k) = crate::reader::stop_at(&bytes[start..]) {
        let i = start + k;
        let b = bytes[i];
        let short: &[u8] = match b {
            b'"' => b"\\\"",
            b'\\' => b"\\\\",
            b'\n' => b"\\n",
            b'\r' => b"\\r",
            b'\t' => b"\\t",
            _ => b"",
        };
        out.write_all(&bytes[start..i])?;
        if short.is_empty() {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            out.write_all(&[
                b'\\',
                b'u',
                b'0',
                b'0',
                HEX[(b >> 4) as usize],
                HEX[(b & 15) as usize],
            ])?;
        } else {
            out.write_all(short)?;
        }
        start = i + 1;
    }
    out.write_all(&bytes[start..])
}

/// 照 `serde_json` 写一段带两边引号的字，接在 `out` 后面：`"`、`\`、`\b`、`\t`、`\n`、`\f`、`\r` 写短的，别的控制字符写
/// `\u00xx`，别的原样。和 [`escape`] 不同的是 `\b`、`\f` 也写短的（写出的字节要和 `serde_json` 一字不差的地方用：界面的状态文件、
/// MCP 的请求、工具参数照原样写回）。CL-2 起三处共用这一份（原来界面 `json/text.rs`、主干 `mcp/json.rs`、`tools/json.rs` 各写一份）。
pub fn quote(out: &mut String, text: &str) {
    quoted(text, &mut |piece| out.push_str(piece));
}

/// 同 [`quote`]，写进字节。
pub fn quote_bytes(out: &mut Vec<u8>, text: &str) {
    quoted(text, &mut |piece| out.extend_from_slice(piece.as_bytes()));
}

fn quoted(text: &str, put: &mut dyn FnMut(&str)) {
    put("\"");
    let bytes = text.as_bytes();
    let mut start = 0;
    // 要转义的都是单个 ASCII 字节（引号、反斜杠、小于 0x20 的），切开的地方一定在字的边界上。
    while let Some(k) = crate::reader::stop_at(&bytes[start..]) {
        let i = start + k;
        put(&text[start..i]);
        let b = bytes[i];
        match b {
            b'"' => put("\\\""),
            b'\\' => put("\\\\"),
            0x08 => put("\\b"),
            b'\t' => put("\\t"),
            b'\n' => put("\\n"),
            0x0c => put("\\f"),
            b'\r' => put("\\r"),
            _ => {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                let code = [
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX[(b >> 4) as usize],
                    HEX[(b & 15) as usize],
                ];
                put(std::str::from_utf8(&code).unwrap_or_default());
            }
        }
        start = i + 1;
    }
    put(&text[start..]);
    put("\"");
}
