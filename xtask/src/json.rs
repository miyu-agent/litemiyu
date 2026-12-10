//! 读 `cargo metadata` 和 npm 的 `package.json` 用的一棵小的 JSON 树，架在 `lm2-json` 的拉取式读法上（旧 xtask 用 serde_json，
//! 搬过来以后不为它引第三方包）。只有 xtask 用：读的是 cargo 自己印的、或者仓库里的模板，几 MB 以内，整份读进内存没关系。
//!
//! 取值的写法照 serde_json 的 `Value`：`json["键"]`、`json["键"][0]` 没有的交回 [`Value::Null`]，不 panic。

use std::ops::Index;

use lm2_json::{Reader, Token};

/// 一个 JSON 值。数字留原样的字面（cargo metadata 里用不到数字）；对象照出现的先后留着键。
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

static NULL: Value = Value::Null;

impl Value {
    /// 解析一整份 JSON：顶层一个值，后面只许有空白。
    ///
    /// # Errors
    ///
    /// 不是合法的 JSON、嵌套太深。
    pub fn parse(bytes: &[u8]) -> Result<Value, String> {
        let mut src = bytes;
        let mut reader = Reader::new(&mut src);
        let value = read(&mut reader)?;
        reader.finish().map_err(|e| e.to_string())?;
        Ok(value)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&Vec<Value>> {
        match self {
            Value::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&Vec<(String, Value)>> {
        match self {
            Value::Object(fields) => Some(fields),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// 对象里这个键的值（键重复的取第一个）；不是对象、没有这个键的交回 `None`。
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.as_object()?
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }
}

impl Index<&str> for Value {
    type Output = Value;

    fn index(&self, key: &str) -> &Value {
        self.get(key).unwrap_or(&NULL)
    }
}

impl Index<usize> for Value {
    type Output = Value;

    fn index(&self, at: usize) -> &Value {
        self.as_array()
            .and_then(|items| items.get(at))
            .unwrap_or(&NULL)
    }
}

impl PartialEq<&str> for Value {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == Some(*other)
    }
}

impl PartialEq<str> for Value {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == Some(other)
    }
}

/// 读下一个值。
fn read(reader: &mut Reader<'_>) -> Result<Value, String> {
    let token = reader
        .next()
        .map_err(|e| e.to_string())?
        .ok_or("这里要一个值")?;
    value_from(reader, token)
}

fn value_from(reader: &mut Reader<'_>, token: Token) -> Result<Value, String> {
    Ok(match token {
        Token::Null => Value::Null,
        Token::True => Value::Bool(true),
        Token::False => Value::Bool(false),
        Token::Number => Value::Number(reader.text().to_owned()),
        Token::Str => Value::String(reader.text().to_owned()),
        Token::BeginArray => {
            let mut items = Vec::new();
            loop {
                match reader.next().map_err(|e| e.to_string())? {
                    Some(Token::EndArray) => break,
                    Some(token) => items.push(value_from(reader, token)?),
                    None => return Err("数组没有收尾".to_owned()),
                }
            }
            Value::Array(items)
        }
        Token::BeginObject => {
            let mut fields = Vec::new();
            loop {
                match reader.next().map_err(|e| e.to_string())? {
                    Some(Token::EndObject) => break,
                    Some(Token::Key) => {
                        let key = reader.text().to_owned();
                        let value = read(reader)?;
                        fields.push((key, value));
                    }
                    _ => return Err("对象里要的是键".to_owned()),
                }
            }
            Value::Object(fields)
        }
        Token::EndArray | Token::EndObject | Token::Key => {
            return Err("这里要一个值".to_owned());
        }
    })
}

#[cfg(test)]
mod tests {
    use super::Value;

    #[test]
    fn values_nest_and_missing_keys_read_as_null() {
        let json = Value::parse(
            br#"{"a": [1, "x", null, true, {"b": "c\u00e9"}], "n": -1.5e3, "e": {}, "a": "second"}"#,
        )
        .unwrap();
        assert_eq!(json["a"][1], "x");
        assert!(json["a"][2].is_null());
        assert_eq!(json["a"][3], Value::Bool(true));
        assert_eq!(json["a"][4]["b"], "cé");
        assert_eq!(json["n"], Value::Number("-1.5e3".to_owned()));
        assert_eq!(json["e"].as_object().map(Vec::len), Some(0));
        assert!(json["missing"]["deeper"][3].is_null(), "没有的一路是 null");
        assert_eq!(
            json["a"].as_array().map(Vec::len),
            Some(5),
            "重复的键取第一个"
        );
    }

    #[test]
    fn broken_json_is_an_error() {
        for bad in [&b"{"[..], b"[1,]", b"{\"a\" 1}", b"1 2", b""] {
            assert!(
                Value::parse(bad).is_err(),
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
    }
}
