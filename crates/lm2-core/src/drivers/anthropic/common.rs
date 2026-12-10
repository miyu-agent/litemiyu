//! Anthropic、Responses 两种接口共用的：认记录里的几格（原文，不解码）、照解码后的字节数切一个 JSON 字符串的原文、`kept`
//! 的读写、工具说明、调用的参数、写一个 JSON 字符串。

use std::io::{self, Write};
use std::ops::Range;

use lm2_json::raw::{elements, fields};
use lm2_json::{Error, Reader, Writer};

/// 工具一个字都没回时写的那一句（旧程序 `DriverTexts::no_output`，带着资源文件结尾的换行，同旧程序发出的字节）。
pub(in crate::drivers) const NO_OUTPUT: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/drivers/no-output.txt"
));

/// 空的 JSON 字符串的原文。
pub(in crate::drivers) const EMPTY: &[u8] = br#""""#;

pub(in crate::drivers) fn bad(e: Error) -> io::Error {
    crate::record::unreadable::wrap(e)
}

/// 记录的种类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::drivers) enum Kind {
    User,
    Assistant,
    Tool,
}

/// 一条记录里编码要用的几格（值的原文）。
pub(in crate::drivers) struct Line<'a> {
    pub kind: Kind,
    pub text: Option<&'a [u8]>,
    pub context: Option<&'a [u8]>,
    pub images: Option<&'a [u8]>,
    pub reasoning: Option<&'a [u8]>,
    pub calls: Option<&'a [u8]>,
    pub kept: Option<&'a [u8]>,
    pub id: Option<&'a [u8]>,
    /// 工具结果算成了（没有 `ok` 的算成了）。
    pub ok: bool,
    pub output: Option<&'a [u8]>,
    /// 工具结果是哪几段接起来的（`[[起, 止], …]` 的原文，[`crate::record::tool_pieces`]）：一段写一块。
    pub pieces: Option<&'a [u8]>,
}

/// 认一条记录。
///
/// # Errors
///
/// 读不懂、种类不是 `user`、`assistant`、`tool`。
pub(in crate::drivers) fn line(raw: &[u8]) -> io::Result<Line<'_>> {
    let mut k: &[u8] = b"";
    let mut line = Line {
        kind: Kind::User,
        text: None,
        context: None,
        images: None,
        reasoning: None,
        calls: None,
        kept: None,
        id: None,
        ok: true,
        output: None,
        pieces: None,
    };
    fields(raw, &mut |key, v| {
        match key {
            "k" => k = v,
            "text" => line.text = Some(v),
            "context" => line.context = Some(v),
            "images" => line.images = Some(v),
            "reasoning" => line.reasoning = Some(v),
            "calls" => line.calls = Some(v),
            "kept" => line.kept = Some(v),
            "id" => line.id = Some(v),
            "ok" => line.ok = v != b"false",
            "output" => line.output = Some(v),
            "pieces" => line.pieces = Some(v),
            _ => {}
        }
        Ok(())
    })
    .map_err(bad)?;
    line.kind = match k {
        br#""user""# => Kind::User,
        br#""assistant""# => Kind::Assistant,
        br#""tool""# => Kind::Tool,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "日志里有一条认不出种类的记录",
            ));
        }
    };
    Ok(line)
}

/// 一次工具调用（值的原文）。
#[derive(Clone, Copy)]
pub(in crate::drivers) struct Call<'a> {
    pub id: &'a [u8],
    pub name: &'a [u8],
    pub args: &'a [u8],
}

/// 认 `calls` 那一格。
///
/// # Errors
///
/// 读不懂。
pub(in crate::drivers) fn calls(raw: Option<&[u8]>) -> io::Result<Vec<Call<'_>>> {
    let mut out = Vec::new();
    if let Some(raw) = raw {
        elements(raw, &mut |one| {
            let mut call = Call {
                id: EMPTY,
                name: EMPTY,
                args: br#""{}""#,
            };
            fields(one, &mut |key, v| {
                match key {
                    "id" => call.id = v,
                    "name" => call.name = v,
                    "args" => call.args = v,
                    _ => {}
                }
                Ok(())
            })?;
            out.push(call);
            Ok(())
        })
        .map_err(bad)?;
    }
    Ok(out)
}

/// 一个 JSON 字符串的原文去掉两边的引号；没有的是空的。
pub(in crate::drivers) fn inner(literal: Option<&[u8]>) -> &[u8] {
    match literal {
        Some(l) if l.len() >= 2 => &l[1..l.len() - 1],
        _ => b"",
    }
}

/// 照解码以后的字节数一截一截地切一个 JSON 字符串的原文（去掉引号的，[`inner`]）：`kept` 里记的长度是解码以后的。
pub(in crate::drivers) struct Cursor<'a> {
    pub s: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(literal: Option<&'a [u8]>) -> Cursor<'a> {
        Cursor {
            s: inner(literal),
            at: 0,
        }
    }

    /// 往下切解码以后 `n` 个字节的那一截，交回它在原文里的位置；落不到一个字（或者一个转义）的边上、不够长的交回 `None`。
    pub fn take(&mut self, n: usize) -> Option<Range<usize>> {
        let s = self.s;
        let start = self.at;
        let mut left = n;
        let mut i = start;
        while left > 0 {
            let (raw, decoded) = match *s.get(i)? {
                b'\\' => match *s.get(i + 1)? {
                    b'u' => {
                        let cp = hex4(s.get(i + 2..i + 6)?)?;
                        let low = s
                            .get(i + 6..i + 12)
                            .filter(|t| t.starts_with(b"\\u"))
                            .and_then(|t| hex4(&t[2..]));
                        match (cp, low) {
                            (0xD800..=0xDBFF, Some(0xDC00..=0xDFFF)) => (12, 4),
                            (0..=0x7F, _) => (6, 1),
                            (0x80..=0x7FF, _) => (6, 2),
                            _ => (6, 3),
                        }
                    }
                    _ => (2, 1),
                },
                _ => (1, 1),
            };
            if decoded > left {
                return None;
            }
            left -= decoded;
            i += raw;
        }
        self.at = i;
        Some(start..i)
    }

    /// 剩下的那一截。
    pub fn rest(&mut self) -> Range<usize> {
        let r = self.at..self.s.len();
        self.at = self.s.len();
        r
    }
}

fn hex4(t: &[u8]) -> Option<u32> {
    let t = std::str::from_utf8(t).ok()?;
    u32::from_str_radix(t, 16).ok()
}

/// 记录的 `kept` 里的一项（原文）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::drivers) enum Entry<'a> {
    /// 一块思考：占 `reasoning` 里解码以后的 `len` 个字节；Anthropic 的签名，Responses 的 `id`、`encrypted_content`。
    Reasoning {
        len: usize,
        signature: Option<&'a [u8]>,
        id: Option<&'a [u8]>,
        encrypted: Option<&'a [u8]>,
    },
    /// Anthropic 加密的思考（`redacted_thinking` 的 `data`）。
    Redacted(&'a [u8]),
    /// 一块正文：占 `text` 里解码以后的 `len` 个字节。
    Text(usize),
    /// 一块带 `phase` 的正文（Responses，施工 PH-1）：同 [`Entry::Text`]，另有 `phase` 的原文（不空的 JSON 字符串）。
    Phased(usize, &'a [u8]),
    /// `calls` 里的第几次调用。
    Call(usize),
}

/// 读 `kept`：`family` 是这一种接口的才读（换了接口的当没有），交回 `list` 那一格里的每一项；读不懂的也当没有。
pub(in crate::drivers) fn kept<'a>(
    raw: Option<&'a [u8]>,
    family: &str,
    list: &str,
) -> Option<Vec<Entry<'a>>> {
    let raw = raw?;
    let (mut mine, mut items) = (false, None);
    fields(raw, &mut |key, v| {
        match key {
            "family" => mine = inner(Some(v)) == family.as_bytes(),
            k if k == list => items = Some(v),
            _ => {}
        }
        Ok(())
    })
    .ok()?;
    if !mine {
        return None;
    }
    let mut out = Vec::new();
    let mut broken = false;
    elements(items?, &mut |one| {
        let (mut len, mut text, mut call, mut phase) = (None, None, None, None);
        let (mut signature, mut id, mut encrypted, mut redacted) = (None, None, None, None);
        fields(one, &mut |key, v| {
            match key {
                "reasoning" => len = count(v),
                "text" => text = count(v),
                "call" => call = count(v),
                "signature" => signature = Some(v),
                "id" => id = Some(v),
                "encrypted_content" => encrypted = Some(v),
                "redacted" => redacted = Some(v),
                // 不是字符串的、空的当没有。
                "phase" if v.starts_with(b"\"") && v.len() > 2 => phase = Some(v),
                _ => {}
            }
            Ok(())
        })?;
        out.push(match (len, text, call, redacted) {
            (Some(len), ..) => Entry::Reasoning {
                len,
                signature,
                id,
                encrypted,
            },
            (_, Some(n), ..) => match phase {
                Some(phase) => Entry::Phased(n, phase),
                None => Entry::Text(n),
            },
            (_, _, Some(k), _) => Entry::Call(k),
            (_, _, _, Some(data)) => Entry::Redacted(data),
            _ => {
                broken = true;
                return Ok(());
            }
        });
        Ok(())
    })
    .ok()?;
    (!broken).then_some(out)
}

fn count(v: &[u8]) -> Option<usize> {
    std::str::from_utf8(v).ok()?.parse().ok()
}

/// 解码器记下的一项（[`Entry`] 的另一面，写进 [`crate::openai::Reply::kept`]）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::drivers) enum Kept {
    Reasoning {
        len: usize,
        signature: String,
        id: String,
        encrypted: String,
    },
    Redacted(String),
    Text(usize),
    /// 带 `phase` 的正文（Responses，施工 PH-1）：长度、收到的 `phase`（不空）。
    Phased(usize, String),
    Call(usize),
}

/// 写 `kept`：`{"family":<family>,<list>:[…]}`；空的格不写。
pub(in crate::drivers) fn kept_json(family: &str, list: &str, entries: &[Kept]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut w = Writer::new(&mut out);
    // 写进 Vec 不会出错。
    let _ = (|| -> io::Result<()> {
        w.begin_object()?;
        w.key("family")?;
        w.string(family)?;
        w.key(list)?;
        w.begin_array()?;
        for e in entries {
            w.begin_object()?;
            match e {
                Kept::Reasoning {
                    len,
                    signature,
                    id,
                    encrypted,
                } => {
                    w.key("reasoning")?;
                    w.u64(*len as u64)?;
                    for (k, v) in [
                        ("signature", signature),
                        ("id", id),
                        ("encrypted_content", encrypted),
                    ] {
                        if !v.is_empty() {
                            w.key(k)?;
                            w.string(v)?;
                        }
                    }
                }
                Kept::Redacted(data) => {
                    w.key("redacted")?;
                    w.string(data)?;
                }
                Kept::Text(n) => {
                    w.key("text")?;
                    w.u64(*n as u64)?;
                }
                Kept::Phased(n, phase) => {
                    w.key("text")?;
                    w.u64(*n as u64)?;
                    w.key("phase")?;
                    w.string(phase)?;
                }
                Kept::Call(k) => {
                    w.key("call")?;
                    w.u64(*k as u64)?;
                }
            }
            w.end_object()?;
        }
        w.end_array()?;
        w.end_object()
    })();
    out
}

/// 调用的参数（记录里 `args` 那个字符串的原文）是不是一个 JSON 对象：是的交回去掉前后空白的对象原文（旧程序照它原样嵌进
/// 请求），空的、坏的、别的值交回 `None`。
pub(in crate::drivers) fn object(args: &[u8]) -> Option<String> {
    let mut src = args;
    let text = Reader::new(&mut src).string().ok()?;
    let trimmed = text.trim_matches([' ', '\t', '\n', '\r']);
    let mut src = trimmed.as_bytes();
    let mut r = Reader::new(&mut src);
    if r.peek().ok()? != Some(lm2_json::Token::BeginObject) {
        return None;
    }
    r.skip().ok()?;
    r.finish().ok()?;
    Some(trimmed.to_owned())
}

/// 工具说明里的一件（值的原文）。
pub(in crate::drivers) struct Tool<'a> {
    pub name: &'a [u8],
    pub description: &'a [u8],
    pub parameters: &'a [u8],
}

/// 认 OpenAI Chat 写法的工具说明（[`crate::drivers::Frame::tools`]）。
///
/// # Errors
///
/// 读不懂。
pub(in crate::drivers) fn tools(raw: Option<&str>) -> io::Result<Vec<Tool<'_>>> {
    let mut out = Vec::new();
    let Some(raw) = raw else {
        return Ok(out);
    };
    elements(raw.as_bytes(), &mut |one| {
        let mut tool = Tool {
            name: EMPTY,
            description: EMPTY,
            parameters: b"{}",
        };
        fields(one, &mut |key, v| {
            if key != "function" {
                return Ok(());
            }
            fields(v, &mut |key, v| {
                match key {
                    "name" => tool.name = v,
                    "description" => tool.description = v,
                    "parameters" => tool.parameters = v,
                    _ => {}
                }
                Ok(())
            })
        })?;
        out.push(tool);
        Ok(())
    })
    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("工具说明读不懂：{e}")))?;
    Ok(out)
}

/// 写一个 JSON 字符串（带引号）。
pub(in crate::drivers) fn literal(out: &mut dyn Write, text: &str) -> io::Result<()> {
    out.write_all(b"\"")?;
    lm2_json::escape(out, text)?;
    out.write_all(b"\"")
}

/// 流里一个值的原文读成字（不是字符串的、读不懂的是空的）。
pub(in crate::drivers) fn string(v: &[u8]) -> String {
    let mut src = v;
    Reader::new(&mut src).string().unwrap_or_default()
}

/// 流里一个值的原文读成字接在 `out` 后面，交回接上的那一截从哪儿起。`null` 当空的（同旧程序 serde 的 `Option`，清单乙 1）。
///
/// # Errors
///
/// 不是字符串、也不是 `null`。
pub(in crate::drivers) fn append(v: &[u8], out: &mut String) -> Result<usize, Error> {
    let start = out.len();
    let mut src = v;
    let mut r = Reader::new(&mut src);
    if !r.null()? {
        r.string_into(out)?;
    }
    Ok(start)
}

/// 流里一格的原文：写成 `null` 的当没写（同旧程序 serde 的 `Option`、`Value` 上的读法，清单乙 1）。
pub(in crate::drivers) fn given(v: &[u8]) -> Option<&[u8]> {
    (v != b"null").then_some(v)
}

/// 工具结果那几段的范围（`[[起, 止], …]` 的原文，[`crate::record::tool_pieces`]）。
///
/// # Errors
///
/// 读不懂。
pub(in crate::drivers) fn ranges(raw: &[u8]) -> io::Result<Vec<(usize, usize)>> {
    let mut out = Vec::new();
    lm2_json::raw::elements(raw, &mut |pair| {
        let mut two = Vec::new();
        lm2_json::raw::elements(pair, &mut |n| {
            two.push(number(n).unwrap_or(0) as usize);
            Ok(())
        })?;
        if let [from, to] = two[..] {
            out.push((from, to));
        }
        Ok(())
    })
    .map_err(bad)?;
    Ok(out)
}

/// 流里一个值的原文读成非负整数（不是的交回 `None`）。
pub(in crate::drivers) fn number(v: &[u8]) -> Option<u64> {
    let mut src = v;
    Reader::new(&mut src).u64().ok()
}

#[cfg(test)]
mod tests;
