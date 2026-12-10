//! JSON 的原文和一棵 [`Value`] 互换：读法架在 `lm2_json::Reader` 上，写法照 `serde_json`（紧凑、转义同它）。从 `value.rs`
//! 分出来（行数门禁），做法不变。

use std::fmt::Write as _;

use lm2_json::{Reader, Token};

use super::Error;
use super::Map;
use super::value::{Number, Value};

/// 写成紧凑的 JSON（同 `serde_json::to_string`）。
pub(super) fn write(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            let _ = write!(out, "{n}");
        }
        Value::String(s) => quote(s, out),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (i, (key, item)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                quote(key, out);
                out.push(':');
                write(item, out);
            }
            out.push('}');
        }
    }
}

/// 一个字串带引号写出来，转义照 `serde_json`。
pub fn quote(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// 读一整份 JSON（前后可以有空白，后面不许再有别的）。
pub(super) fn parse(text: &str) -> Result<Value, Error> {
    let mut src = text.as_bytes();
    let mut reader = Reader::new(&mut src);
    let first = reader.next().map_err(error)?;
    let value = build(&mut reader, first)?;
    reader.finish().map_err(error)?;
    Ok(value)
}

fn error(e: lm2_json::Error) -> Error {
    Error(e.to_string())
}

/// 从已经读到的 `token` 起读完一个值。
fn build(reader: &mut Reader<'_>, token: Option<Token>) -> Result<Value, Error> {
    let Some(token) = token else {
        return Err(Error::new("EOF while parsing a value"));
    };
    Ok(match token {
        Token::Null => Value::Null,
        Token::True => Value::Bool(true),
        Token::False => Value::Bool(false),
        Token::Str => Value::String(reader.text().to_string()),
        Token::Number => Value::Number(number(reader.text())?),
        Token::BeginArray => {
            let mut items = Vec::new();
            loop {
                match reader.next().map_err(error)? {
                    Some(Token::EndArray) => break,
                    next => items.push(build(reader, next)?),
                }
            }
            Value::Array(items)
        }
        Token::BeginObject => {
            let mut map = Map::new();
            loop {
                match reader.next().map_err(error)? {
                    Some(Token::EndObject) => break,
                    Some(Token::Key) => {
                        let key = reader.text().to_string();
                        let next = reader.next().map_err(error)?;
                        let item = build(reader, next)?;
                        map.insert(key, item);
                    }
                    _ => return Err(Error::new("expected a key")),
                }
            }
            Value::Object(map)
        }
        Token::Key | Token::EndArray | Token::EndObject => {
            return Err(Error::new("expected a value"));
        }
    })
}

/// 数的字面：整数放得下的照整数，别的当浮点（同 `serde_json`）。
fn number(text: &str) -> Result<Number, Error> {
    let integer = !text.contains(['.', 'e', 'E']);
    if integer {
        if let Ok(n) = text.parse::<u64>() {
            return Ok(Number::from(n));
        }
        if let Ok(n) = text.parse::<i64>() {
            return Ok(Number::negative(n));
        }
    }
    text.parse::<f64>()
        .ok()
        .and_then(Number::from_f64)
        .ok_or_else(|| Error(format!("number out of range: {text}")))
}
