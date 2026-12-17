//! 模型给的参数读成一棵带位置的树（2026-11-27 帮手四十一）：每个值在原文里从哪个字节起、到哪个字节为止。CT-18 起参数不对的
//! 那一句不再带 serde_json 的写法和位置（`common.rs`）。另照旧程序内核的 `repair`（`lm-kernel/src/kernel/tool.rs`）照参数格式
//! 修正写成字符串的整数、布尔、数组、对象：改过的照 serde_json 的 `Value::to_string()` 重写一遍（键照字母排，没有空白），工具照
//! 重写的原文读。

/// 一个值。
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Val {
    Null,
    Bool(bool),
    /// 数的原文。
    Num(String),
    Str(String),
    Arr(Vec<Node>),
    Obj(Vec<(String, Node)>),
}

/// 一个值和它在原文里的位置：从第几个字节起、到第几个字节为止（不含）。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Node {
    pub v: Val,
    pub start: usize,
    pub end: usize,
}

/// 读整段原文：读不成一个 JSON 值的（多了字、没收尾）是 `None`。
pub(super) fn parse(text: &str) -> Option<Node> {
    let mut p = Parser {
        s: text.as_bytes(),
        i: 0,
    };
    let node = p.value(0)?;
    p.ws();
    (p.i == p.s.len()).then_some(node)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(|b| b" \t\r\n".contains(b)) {
            self.i += 1;
        }
    }

    fn value(&mut self, depth: usize) -> Option<Node> {
        if depth > 128 {
            return None;
        }
        self.ws();
        let start = self.i;
        let v = match *self.s.get(self.i)? {
            b'{' => {
                self.i += 1;
                let mut fields = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b'}') {
                    self.i += 1;
                } else {
                    loop {
                        self.ws();
                        let Val::Str(key) = self.string()? else {
                            return None;
                        };
                        self.ws();
                        (self.s.get(self.i) == Some(&b':')).then_some(())?;
                        self.i += 1;
                        let value = self.value(depth + 1)?;
                        fields.push((key, value));
                        self.ws();
                        match self.s.get(self.i)? {
                            b',' => self.i += 1,
                            b'}' => {
                                self.i += 1;
                                break;
                            }
                            _ => return None,
                        }
                    }
                }
                Val::Obj(fields)
            }
            b'[' => {
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b']') {
                    self.i += 1;
                } else {
                    loop {
                        items.push(self.value(depth + 1)?);
                        self.ws();
                        match self.s.get(self.i)? {
                            b',' => self.i += 1,
                            b']' => {
                                self.i += 1;
                                break;
                            }
                            _ => return None,
                        }
                    }
                }
                Val::Arr(items)
            }
            b'"' => self.string()?,
            b't' => self.word(b"true", Val::Bool(true))?,
            b'f' => self.word(b"false", Val::Bool(false))?,
            b'n' => self.word(b"null", Val::Null)?,
            _ => self.number()?,
        };
        Some(Node {
            v,
            start,
            end: self.i,
        })
    }

    fn word(&mut self, w: &[u8], v: Val) -> Option<Val> {
        self.s.get(self.i..self.i + w.len()).filter(|s| *s == w)?;
        self.i += w.len();
        Some(v)
    }

    fn number(&mut self) -> Option<Val> {
        let start = self.i;
        if self.s.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        let digits = |p: &mut Self| {
            let from = p.i;
            while p.s.get(p.i).is_some_and(u8::is_ascii_digit) {
                p.i += 1;
            }
            p.i > from
        };
        digits(self).then_some(())?;
        if self.s.get(self.i) == Some(&b'.') {
            self.i += 1;
            digits(self).then_some(())?;
        }
        if self.s.get(self.i).is_some_and(|b| *b == b'e' || *b == b'E') {
            self.i += 1;
            if self.s.get(self.i).is_some_and(|b| *b == b'+' || *b == b'-') {
                self.i += 1;
            }
            digits(self).then_some(())?;
        }
        Some(Val::Num(
            String::from_utf8_lossy(&self.s[start..self.i]).into_owned(),
        ))
    }

    fn hex4(&mut self) -> Option<u32> {
        let h = std::str::from_utf8(self.s.get(self.i..self.i + 4)?).ok()?;
        self.i += 4;
        u32::from_str_radix(h, 16).ok()
    }

    fn string(&mut self) -> Option<Val> {
        (self.s.get(self.i) == Some(&b'"')).then_some(())?;
        self.i += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let b = *self.s.get(self.i)?;
            self.i += 1;
            match b {
                b'"' => return String::from_utf8(out).ok().map(Val::Str),
                b'\\' => {
                    let e = *self.s.get(self.i)?;
                    self.i += 1;
                    let c = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hi = self.hex4()?;
                            let code = if (0xD800..0xDC00).contains(&hi)
                                && self.s.get(self.i..self.i + 2) == Some(b"\\u")
                            {
                                self.i += 2;
                                let lo = self.hex4()?;
                                0x1_0000 + ((hi - 0xD800) << 10) + (lo.checked_sub(0xDC00)?)
                            } else {
                                hi
                            };
                            char::from_u32(code)?
                        }
                        _ => return None,
                    };
                    let mut buf = [0; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
                b if b < 0x20 => return None,
                b => out.push(b),
            }
        }
    }
}

/// 编译期生成的工具参数格式（只保留 [`repair`] 用到的 `type`、`properties`、`items`）。
pub(super) enum Schema {
    Scalar(&'static str),
    Object(&'static [(&'static str, &'static Schema)]),
    Array(&'static Schema),
}

/// 照参数格式 `schema`（工具说明里的 `parameters`）修正：写成字符串的整数、数、布尔、数组、对象能还原的换掉，顺着
/// `properties`、`items` 往下修；什么都没改的是 `None`，改过的交回重写的原文（同旧程序内核 `repair`）。
pub(super) fn repair(schema: &Schema, args: &mut Node) -> Option<String> {
    let Schema::Object(props) = schema else {
        return None;
    };
    fix_object(args, props).then(|| text(&args.v))
}

fn fix_object(object: &mut Node, props: &[(&str, &Schema)]) -> bool {
    let Val::Obj(fields) = &mut object.v else {
        return false;
    };
    let mut repaired = false;
    for &(name, declared) in props {
        // serde_json 读进 Map 时同名的后一个算数。
        if let Some((_, value)) = fields.iter_mut().rev().find(|(k, _)| k == name) {
            repaired |= fix(value, declared);
        }
    }
    repaired
}

fn fix(value: &mut Node, declared: &Schema) -> bool {
    let kind = match declared {
        Schema::Scalar(k) => *k,
        Schema::Object(_) => "object",
        Schema::Array(_) => "array",
    };
    if kind.is_empty() {
        return false;
    }
    let mut repaired = false;
    if let Val::Str(text) = &value.v {
        let Some(restored) = restore(kind, text.trim()) else {
            return false;
        };
        value.v = restored;
        repaired = true;
    }
    let inner = match (&mut value.v, declared) {
        (Val::Obj(_), Schema::Object(props)) => fix_object(value, props),
        (Val::Arr(items), Schema::Array(each)) => items
            .iter_mut()
            .fold(false, |any, item| fix(item, each) | any),
        _ => false,
    };
    repaired | inner
}

/// 一个字照声明的种类（`integer`、`number`、`boolean`、`array`、`object`）还原；还原不了的是 `None`。`text` 是去掉前后空白的。
pub(super) fn restore(kind: &str, text: &str) -> Option<Val> {
    match kind {
        "array" if text.starts_with('[') => parse(text)
            .map(|n| n.v)
            .filter(|v| matches!(v, Val::Arr(_))),
        "object" if text.starts_with('{') => parse(text)
            .map(|n| n.v)
            .filter(|v| matches!(v, Val::Obj(_))),
        "integer" => text.parse::<i64>().ok().map(|n| Val::Num(n.to_string())),
        "number" => text
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .map(|n| Val::Num(float(n))),
        "boolean" => match text.to_ascii_lowercase().as_str() {
            "true" => Some(Val::Bool(true)),
            "false" => Some(Val::Bool(false)),
            _ => None,
        },
        _ => None,
    }
}

/// 一个浮点数照 serde_json（ryu）的写法：整数值带 `.0`。
fn float(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e16 {
        format!("{n:.1}")
    } else {
        format!("{n}")
    }
}

/// 一个值照 serde_json 的 `Value::to_string()` 写成原文（同 [`repair`] 改过以后重写的那一份）。
pub(super) fn text(v: &Val) -> String {
    let mut out = String::new();
    write(v, &mut out);
    out
}

/// 照 serde_json 的 `Value::to_string()` 写：键照字母排、同名的后一个算数，没有空白；字照它的转义。
fn write(v: &Val, out: &mut String) {
    match v {
        Val::Null => out.push_str("null"),
        Val::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Val::Num(raw) => out.push_str(&number_text(raw)),
        Val::Str(s) => lm2_json::quote(out, s),
        Val::Arr(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(&item.v, out);
            }
            out.push(']');
        }
        Val::Obj(fields) => {
            let mut sorted: Vec<&(String, Node)> = Vec::new();
            for f in fields {
                match sorted.iter().position(|(k, _)| *k == f.0) {
                    Some(at) => sorted[at] = f,
                    None => sorted.push(f),
                }
            }
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            out.push('{');
            for (i, (k, node)) in sorted.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                lm2_json::quote(out, k);
                out.push(':');
                write(&node.v, out);
            }
            out.push('}');
        }
    }
}

/// serde_json 读进来再写出去的数：整数照原样，带小数、指数的照浮点数写。
fn number_text(raw: &str) -> String {
    if raw.bytes().all(|b| b.is_ascii_digit() || b == b'-')
        && (raw.parse::<i64>().is_ok() || raw.parse::<u64>().is_ok())
    {
        return raw.to_owned();
    }
    raw.parse::<f64>().map_or_else(|_| raw.to_owned(), float)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_keep_where_they_end() {
        let text = r#"{"file_path":3, "x":[1,{"a":"é"}]}"#;
        let node = parse(text).expect("读得懂");
        let Val::Obj(fields) = &node.v else {
            panic!("是对象")
        };
        assert_eq!(fields[0].1.end, 14);
        assert!(parse("{\"a\":1} x").is_none());
        assert!(parse("[1,]").is_none());
    }

    #[test]
    fn strings_are_restored_to_the_declared_type_and_rewritten_sorted() {
        const SCHEMA: Schema = Schema::Object(&[
            ("offset", &Schema::Scalar("integer")),
            ("file_path", &Schema::Scalar("string")),
            (
                "edits",
                &Schema::Array(&Schema::Object(&[(
                    "replace_all",
                    &Schema::Scalar("boolean"),
                )])),
            ),
        ]);
        let mut args =
            parse(r#"{"offset":" 2 ","file_path":"7","edits":"[{\"replace_all\":\"True\"}]"}"#)
                .expect("参数");
        assert_eq!(
            repair(&SCHEMA, &mut args).as_deref(),
            Some(r#"{"edits":[{"replace_all":true}],"file_path":"7","offset":2}"#)
        );
        let mut same = parse(r#"{"offset":2}"#).expect("参数");
        assert_eq!(repair(&SCHEMA, &mut same), None, "没改的照原文");
    }
}
