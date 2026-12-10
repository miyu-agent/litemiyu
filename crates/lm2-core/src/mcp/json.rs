//! MCP 的消息用的一小份 JSON 值（[`J`]）：消息不大（一次调用的结果最多 64 MiB，是 base64 的图），读成一棵树再取用省事。
//! 读法用 `lm2-json`（不递归：嵌套照一个栈走，栈只跟着嵌套深度长）；写法照 serde_json 的规矩转义（旧程序经 serde_json 写，
//! 给模型看的工具说明、参数格式要一字不差）。
//!
//! [`J::canonical`] 照旧程序把服务给的参数格式交给模型时的写法：旧程序把它读成 `serde_json::Value`（没开 `preserve_order`，
//! 对象是 `BTreeMap`），再写成紧凑的一行。所以键照字节序排、同名的键留后一个、数字照 serde_json 的读法和 ryu 的写法换。

use std::io::BufRead;

use lm2_json::{Reader, Token};

/// 一个 JSON 值。数字留着原样的字面（[`J::canonical`] 才换写法）；对象照收到的先后，同名的键都留着（取的时候照后一个）。
#[derive(Clone, Debug, PartialEq)]
pub enum J {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

/// 一层还没收尾的容器：数组的元素，或者对象的字段和下一个值的键。
enum Open {
    Arr(Vec<J>),
    Obj(Vec<(String, J)>, Option<String>),
}

impl J {
    /// 读一整段（前后只许有空白）。
    #[optimize(size)]
    pub fn parse(bytes: &[u8]) -> Result<J, String> {
        let mut src = bytes;
        let mut reader = Reader::new(&mut src);
        let value = read(&mut reader)?;
        reader.finish().map_err(|e| e.to_string())?;
        Ok(value)
    }

    /// 从 `src` 读一个值（读完不核对后面的字节）。
    #[optimize(size)]
    pub fn read_from(src: &mut dyn BufRead) -> Result<J, String> {
        read(&mut Reader::new(src))
    }

    #[optimize(size)]
    pub fn obj() -> J {
        J::Obj(Vec::new())
    }

    #[optimize(size)]
    pub fn str_of(text: &str) -> J {
        J::Str(text.to_owned())
    }

    /// 对象里的一格：同名的照后一个（同 serde_json 读成 `Map` 时）。不是对象、没有的是 `None`。
    #[optimize(size)]
    pub fn get(&self, key: &str) -> Option<&J> {
        match self {
            J::Obj(fields) => fields.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// 对象里放一格：已经有的换掉。不是对象的不动。
    #[optimize(size)]
    pub fn set(&mut self, key: &str, value: J) {
        if let J::Obj(fields) = self {
            match fields.iter_mut().rev().find(|(k, _)| k == key) {
                Some((_, v)) => *v = value,
                None => fields.push((key.to_owned(), value)),
            }
        }
    }

    /// 带上一格，交回自己（拼消息用）。
    #[optimize(size)]
    pub fn with(mut self, key: &str, value: J) -> J {
        self.set(key, value);
        self
    }

    /// 拿走一格。
    #[optimize(size)]
    pub fn take(&mut self, key: &str) -> Option<J> {
        match self {
            J::Obj(fields) => {
                let at = fields.iter().rposition(|(k, _)| k == key)?;
                let (_, value) = fields.remove(at);
                fields.retain(|(k, _)| k != key);
                Some(value)
            }
            _ => None,
        }
    }

    #[optimize(size)]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            J::Str(s) => Some(s),
            _ => None,
        }
    }

    #[optimize(size)]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            J::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// 整数（不带小数点、指数的字面，放得下 `u64` 的）。
    #[optimize(size)]
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            J::Num(n) => n.parse().ok(),
            _ => None,
        }
    }

    #[optimize(size)]
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            J::Num(n) => n.parse().ok(),
            _ => None,
        }
    }

    #[optimize(size)]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            J::Num(n) => n.parse().ok(),
            _ => None,
        }
    }

    #[optimize(size)]
    pub fn as_array(&self) -> Option<&[J]> {
        match self {
            J::Arr(items) => Some(items),
            _ => None,
        }
    }

    #[optimize(size)]
    pub fn is_object(&self) -> bool {
        matches!(self, J::Obj(_))
    }

    /// 一段字（取不到的是 `None`）：`self.get(key)?.as_str()` 的简写。
    #[optimize(size)]
    pub fn text(&self, key: &str) -> Option<&str> {
        self.get(key)?.as_str()
    }

    /// 照收到的先后写成紧凑的一行（同名的键照写）。
    #[optimize(size)]
    pub fn write(&self, out: &mut Vec<u8>) {
        match self {
            J::Null => out.extend_from_slice(b"null"),
            J::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
            J::Num(n) => out.extend_from_slice(n.as_bytes()),
            J::Str(s) => quote(out, s),
            J::Arr(items) => {
                out.push(b'[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    item.write(out);
                }
                out.push(b']');
            }
            J::Obj(fields) => {
                out.push(b'{');
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    quote(out, k);
                    out.push(b':');
                    v.write(out);
                }
                out.push(b'}');
            }
        }
    }

    /// 写成紧凑的一行，交回字。
    #[optimize(size)]
    pub fn to_text(&self) -> String {
        let mut out = Vec::new();
        self.write(&mut out);
        String::from_utf8(out).unwrap_or_default()
    }

    /// 照 serde_json 的 `Value::to_string` 写（见模块的说明）：键照字节序排、同名的留后一个，数字换成 serde_json 的写法。
    /// 数字大到放不进 `f64` 的（serde_json 读不成）交回 `false`。
    #[optimize(size)]
    pub fn canonical(&self, out: &mut Vec<u8>) -> bool {
        match self {
            J::Num(n) => match number(n) {
                Some(text) => {
                    out.extend_from_slice(text.as_bytes());
                    true
                }
                None => false,
            },
            J::Arr(items) => {
                out.push(b'[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    if !item.canonical(out) {
                        return false;
                    }
                }
                out.push(b']');
                true
            }
            J::Obj(fields) => {
                // 同名的留后一个（LM-37）：倒着排进来再稳定地排序，同名的几个挨着、原来靠后的在前，每一串留头一个。原来每个键和后面的
                // 键挨个比，键多的对象要平方级的时间（10 万个键十几秒），会话线程上跑、Esc 停不下。排出来的先后和原来一样。
                let mut kept: Vec<&(String, J)> = fields.iter().rev().collect();
                kept.sort_by(|a, b| {
                    #[cfg(test)]
                    KEY_COMPARES.with(|n| n.set(n.get() + 1));
                    a.0.as_bytes().cmp(b.0.as_bytes())
                });
                kept.dedup_by(|later, kept| {
                    #[cfg(test)]
                    KEY_COMPARES.with(|n| n.set(n.get() + 1));
                    later.0 == kept.0
                });
                out.push(b'{');
                for (i, (k, v)) in kept.into_iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    quote(out, k);
                    out.push(b':');
                    if !v.canonical(out) {
                        return false;
                    }
                }
                out.push(b'}');
                true
            }
            other => {
                other.write(out);
                true
            }
        }
    }
}

/// 读一个值，不递归。
#[optimize(size)]
fn read(r: &mut Reader<'_>) -> Result<J, String> {
    let mut stack: Vec<Open> = Vec::new();
    loop {
        let token = r
            .next()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "这里要一个值".to_owned())?;
        let done = match token {
            Token::BeginArray => {
                stack.push(Open::Arr(Vec::new()));
                continue;
            }
            Token::BeginObject => {
                stack.push(Open::Obj(Vec::new(), None));
                continue;
            }
            Token::Key => {
                if let Some(Open::Obj(_, key)) = stack.last_mut() {
                    *key = Some(r.text().to_owned());
                }
                continue;
            }
            Token::EndArray | Token::EndObject => match stack.pop() {
                Some(Open::Arr(items)) => J::Arr(items),
                Some(Open::Obj(fields, _)) => J::Obj(fields),
                None => return Err("多了一个收尾".to_owned()),
            },
            Token::Str => J::Str(r.text().to_owned()),
            Token::Number => J::Num(r.text().to_owned()),
            Token::True => J::Bool(true),
            Token::False => J::Bool(false),
            Token::Null => J::Null,
        };
        match stack.last_mut() {
            None => return Ok(done),
            Some(Open::Arr(items)) => items.push(done),
            Some(Open::Obj(fields, key)) => fields.push((key.take().unwrap_or_default(), done)),
        }
    }
}

/// 照 serde_json 的规矩写一段带引号的字：`"`、`\`、`\b`、`\t`、`\n`、`\f`、`\r` 写短的，别的控制字符写 `\u00xx`，别的原样。
#[optimize(size)]
pub fn quote(out: &mut Vec<u8>, text: &str) {
    out.push(b'"');
    let bytes = text.as_bytes();
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let short: &[u8] = match b {
            b'"' => b"\\\"",
            b'\\' => b"\\\\",
            0x08 => b"\\b",
            b'\t' => b"\\t",
            b'\n' => b"\\n",
            0x0c => b"\\f",
            b'\r' => b"\\r",
            0..=0x1f => b"",
            _ => continue,
        };
        out.extend_from_slice(&bytes[start..i]);
        if short.is_empty() {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            out.extend_from_slice(b"\\u00");
            out.push(HEX[(b >> 4) as usize]);
            out.push(HEX[(b & 15) as usize]);
        } else {
            out.extend_from_slice(short);
        }
        start = i + 1;
    }
    out.extend_from_slice(&bytes[start..]);
    out.push(b'"');
}

/// 一个数字的字面照 serde_json 读、再写出来的样子：不带小数点和指数的、放得下 `u64`（正的）或 `i64`（负的）的照整数写；
/// 别的当 `f64`，照 serde_json 1.0.154 的写法（`1.0`、`0.00001`、`1e+30`、`1.5e-7`：版式同 ryu，正的指数带 `+`）。负的零是 `-0.0`（serde_json 照浮点读）。
#[optimize(size)]
fn number(literal: &str) -> Option<String> {
    let integral = !literal.contains(['.', 'e', 'E']);
    if integral {
        if let Some(digits) = literal.strip_prefix('-') {
            if let Ok(n) = digits.parse::<u64>() {
                let negated = (n as i64).wrapping_neg();
                if negated < 0 {
                    return Some(negated.to_string());
                }
            }
        } else if let Ok(n) = literal.parse::<u64>() {
            return Some(n.to_string());
        }
    }
    let value: f64 = literal.parse().ok()?;
    value.is_finite().then(|| ryu_like(value))
}

/// serde_json 写浮点数的版式（同 ryu 的 `format64`，正的指数前面多一个 `+`）：最短的那串数字，照指数摆小数点。
#[optimize(size)]
fn ryu_like(value: f64) -> String {
    let sign = if value.is_sign_negative() { "-" } else { "" };
    if value == 0.0 {
        return format!("{sign}0.0");
    }
    // `{:e}` 给的是最短的那串数字：`1.2345e3`、`5e-7`。
    let shortest = format!("{:e}", value.abs());
    let (mantissa, exponent) = shortest.split_once('e').unwrap_or((&shortest, "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let exponent: isize = exponent.parse().unwrap_or(0);
    let length = digits.len() as isize;
    // 同 ryu：`kk` 是小数点在第几个数字后面（10^(kk-1) <= v < 10^kk），`k` 是最后一个数字的指数。
    let kk = exponent + 1;
    let k = kk - length;
    let body = if 0 <= k && kk <= 16 {
        format!("{digits}{}.0", "0".repeat(k as usize))
    } else if 0 < kk && kk <= 16 {
        let (head, tail) = digits.split_at(kk as usize);
        format!("{head}.{tail}")
    } else if -5 < kk && kk <= 0 {
        format!("0.{}{digits}", "0".repeat((-kk) as usize))
    } else {
        let e = kk - 1;
        let e = if e > 0 {
            format!("+{e}")
        } else {
            e.to_string()
        };
        match length {
            1 => format!("{digits}e{e}"),
            _ => format!("{}.{}e{e}", &digits[..1], &digits[1..]),
        }
    };
    format!("{sign}{body}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canon(text: &str) -> String {
        let mut out = Vec::new();
        assert!(J::parse(text.as_bytes()).unwrap().canonical(&mut out));
        String::from_utf8(out).unwrap()
    }

    /// 和 serde_json（没开 `preserve_order`）读进来再 `to_string` 的结果逐字比过的几样（2026-11-25，serde_json 1.0.154）。
    #[test]
    fn canonical_matches_serde_json() {
        assert_eq!(
            canon(
                r#"{"type":"object","properties":{"b":{"type":"string"},"a":{"type":"integer","minimum":0}},"required":["b"]}"#
            ),
            r#"{"properties":{"a":{"minimum":0,"type":"integer"},"b":{"type":"string"}},"required":["b"],"type":"object"}"#
        );
        assert_eq!(canon(r#"{"a":1,"a":2}"#), r#"{"a":2}"#);
        assert_eq!(
            canon(
                "[1.0, 1.5, 100000.0, 1e16, 1e17, 0.0001, 0.00001, 1e30, 1.5e-7, -0, -0.0, 12345678901234567890, -5, 1e15, 123456789012345678, 0.000001, 1.25e21, 3.0e-5]"
            ),
            "[1.0,1.5,100000.0,1e+16,1e+17,0.0001,0.00001,1e+30,1.5e-7,-0.0,-0.0,12345678901234567890,-5,1000000000000000.0,123456789012345678,1e-6,1.25e+21,0.00003]"
        );
        assert_eq!(
            canon(r#""a\u0008b\u000cc\u0001d\u007f/é""#),
            "\"a\\bb\\fc\\u0001d\u{7f}/é\""
        );
        assert_eq!(canon(r#"{"é":1,"z":2,"A":3}"#), r#"{"A":3,"z":2,"é":1}"#);
        let mut out = Vec::new();
        assert!(!J::parse(b"1e400").unwrap().canonical(&mut out));
    }

    #[test]
    fn values_read_and_write_back() {
        let value = J::parse(br#" {"a": [1, true, null, "x\n"], "b": {"c": -2.5}} "#).unwrap();
        assert_eq!(value.get("a").unwrap().as_array().unwrap().len(), 4);
        assert_eq!(
            value.get("b").unwrap().get("c").unwrap().as_f64(),
            Some(-2.5)
        );
        assert_eq!(
            value.to_text(),
            r#"{"a":[1,true,null,"x\n"],"b":{"c":-2.5}}"#
        );
        assert!(J::parse(b"{} x").is_err());
        let deep = "[".repeat(100) + &"]".repeat(100);
        assert!(J::parse(deep.as_bytes()).is_ok(), "不递归，深的也读得了");
    }
}

#[cfg(test)]
thread_local! {
    /// 这条线程上 [`J::canonical`] 去重时比了多少次键（只在测试里编；审计 v8 的数法，LM-37）。
    pub(crate) static KEY_COMPARES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod many;
