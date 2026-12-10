//! 界面里原来照 `serde_json` 用的那一小截（serde 换成 `lm2-json`）：一棵 [`Value`]、读写、
//! [`json!`](crate::json!)，和替 `#[derive(Deserialize)]` 的手写读法（[`FromJson`]、[`Fields`]）。
//!
//! 照 `serde_json` 1.0（不开 `preserve_order`：对象的键照字典序，旧程序也是这样）的行为：读法只认 RFC 8259；对象重了的键
//! 后一个算数；整数放得下 `u64`、`i64` 的照整数存，别的当 `f64`；写法紧凑、不转义非 ASCII，`\b`、`\f`、`\n`、`\r`、`\t`
//! 写短的，别的控制字符写 `\u00XX`；浮点写得读回来一位不差，整数形式的带 `.0`。
//!
//! 读字表、状态文件用的结构不再派生：每一个手写 [`FromJson`]，规矩同 serde 派生出来的（缺了 `Option` 的格当 `None`、带
//! `#[serde(default)]` 的当默认，别的缺了报错；不认得的格默认不管，原来写了 `deny_unknown_fields` 的报错）。

// 照 `serde_json` 的接口留全：有几样（`to_string`、`is_*` 等）现在只有测试在用。
#![allow(dead_code, unused_imports, unused_macros)]

mod macros;
mod text;
mod value;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::fmt;

pub(crate) use macros::{json, json_array, json_object, json_value};
pub use text::quote;
pub use value::{Number, Value};

/// 对象：照键的字典序（同 `serde_json` 不开 `preserve_order`）。
pub type Map<K = String, V = Value> = BTreeMap<K, V>;

/// 读写出的错：一句话。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl Error {
    /// 一句话的错。
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// 读成一棵树，或者照 [`FromJson`] 读成一个类型（同 `serde_json::from_str`）。
///
/// # Errors
///
/// 不是合法的 JSON，或者读不成 `T`。
pub fn from_str<T: FromJson>(text: &str) -> Result<T, Error> {
    T::from_json(text::parse(text)?)
}

/// 照 [`FromJson`] 把一棵树读成一个类型（同 `serde_json::from_value`）。
///
/// # Errors
///
/// 读不成 `T`。
pub fn from_value<T: FromJson>(value: Value) -> Result<T, Error> {
    T::from_json(value)
}

/// 写成紧凑的 JSON（同 `serde_json::to_string`）。
///
/// # Errors
///
/// 不会出错；留着 `Result` 是照 `serde_json` 的样子，调的一方不用改。
pub fn to_string<T: ToJson + ?Sized>(value: &T) -> Result<String, Error> {
    Ok(value.to_json().to_string())
}

/// 写成紧凑的 JSON，接在 `out` 后面（同 [`to_string`]，不另分配：调的一方可以一直用同一块）。
pub fn write_into(value: &Value, out: &mut String) {
    text::write(value, out);
}

/// 换成一棵树（同 `serde_json::to_value`）。
///
/// # Errors
///
/// 不会出错（同 [`to_string`]）。
pub fn to_value<T: ToJson + ?Sized>(value: &T) -> Result<Value, Error> {
    Ok(value.to_json())
}

/// 能从一棵 JSON 读出来的（替 `serde::Deserialize`）。
pub trait FromJson: Sized {
    /// 读 `value`。
    ///
    /// # Errors
    ///
    /// 类型不对、缺了要的格。
    fn from_json(value: Value) -> Result<Self, Error>;
}

/// 能写成一棵 JSON 的（替 `serde::Serialize`）。
pub trait ToJson {
    /// 写成一棵树。
    fn to_json(&self) -> Value;
}

impl FromJson for Value {
    fn from_json(value: Value) -> Result<Self, Error> {
        Ok(value)
    }
}

impl FromJson for String {
    fn from_json(value: Value) -> Result<Self, Error> {
        match value {
            Value::String(text) => Ok(text),
            other => Err(wrong("a string", &other)),
        }
    }
}

impl FromJson for bool {
    fn from_json(value: Value) -> Result<Self, Error> {
        value.as_bool().ok_or_else(|| wrong("a boolean", &value))
    }
}

impl FromJson for u64 {
    fn from_json(value: Value) -> Result<Self, Error> {
        value.as_u64().ok_or_else(|| wrong("u64", &value))
    }
}

impl FromJson for i64 {
    fn from_json(value: Value) -> Result<Self, Error> {
        value.as_i64().ok_or_else(|| wrong("i64", &value))
    }
}

impl FromJson for u32 {
    fn from_json(value: Value) -> Result<Self, Error> {
        value
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| wrong("u32", &value))
    }
}

impl FromJson for u16 {
    fn from_json(value: Value) -> Result<Self, Error> {
        value
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .ok_or_else(|| wrong("u16", &value))
    }
}

impl FromJson for u8 {
    fn from_json(value: Value) -> Result<Self, Error> {
        value
            .as_u64()
            .and_then(|n| u8::try_from(n).ok())
            .ok_or_else(|| wrong("u8", &value))
    }
}

impl FromJson for usize {
    fn from_json(value: Value) -> Result<Self, Error> {
        value
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| wrong("usize", &value))
    }
}

impl FromJson for f64 {
    fn from_json(value: Value) -> Result<Self, Error> {
        value.as_f64().ok_or_else(|| wrong("f64", &value))
    }
}

impl<T: FromJson> FromJson for Option<T> {
    fn from_json(value: Value) -> Result<Self, Error> {
        match value {
            Value::Null => Ok(None),
            other => T::from_json(other).map(Some),
        }
    }
}

impl<T: FromJson> FromJson for Vec<T> {
    fn from_json(value: Value) -> Result<Self, Error> {
        match value {
            Value::Array(items) => items.into_iter().map(T::from_json).collect(),
            other => Err(wrong("a sequence", &other)),
        }
    }
}

impl<T: FromJson> FromJson for BTreeMap<String, T> {
    fn from_json(value: Value) -> Result<Self, Error> {
        match value {
            Value::Object(map) => map
                .into_iter()
                .map(|(k, v)| T::from_json(v).map(|v| (k, v)))
                .collect(),
            other => Err(wrong("a map", &other)),
        }
    }
}

impl<T: FromJson> FromJson for HashMap<String, T> {
    fn from_json(value: Value) -> Result<Self, Error> {
        match value {
            Value::Object(map) => map
                .into_iter()
                .map(|(k, v)| T::from_json(v).map(|v| (k, v)))
                .collect(),
            other => Err(wrong("a map", &other)),
        }
    }
}

/// 一个字：正好一个字的字串（同 serde 的 `char`）。
impl FromJson for char {
    fn from_json(value: Value) -> Result<Self, Error> {
        let one = value.as_str().and_then(|text| {
            let mut chars = text.chars();
            chars.next().filter(|_| chars.next().is_none())
        });
        one.ok_or_else(|| match value.as_str() {
            Some(text) => Error(format!(
                "invalid value: string {text:?}, expected a character"
            )),
            None => wrong("a character", &value),
        })
    }
}

/// 键是一个字的表（同 serde 的 `HashMap<char, T>`：键得正好一个字）。
impl<T: FromJson> FromJson for HashMap<char, T> {
    fn from_json(value: Value) -> Result<Self, Error> {
        match value {
            Value::Object(map) => map
                .into_iter()
                .map(|(k, v)| Ok((char::from_json(Value::String(k))?, T::from_json(v)?)))
                .collect(),
            other => Err(wrong("a map", &other)),
        }
    }
}

/// 两个一对：一列正好两个（同 serde 的元组）。
impl<A: FromJson, B: FromJson> FromJson for (A, B) {
    fn from_json(value: Value) -> Result<Self, Error> {
        match value {
            Value::Array(items) if items.len() == 2 => {
                let mut items = items.into_iter();
                let (Some(a), Some(b)) = (items.next(), items.next()) else {
                    return Err(Error::new("invalid length, expected a tuple of size 2"));
                };
                Ok((A::from_json(a)?, B::from_json(b)?))
            }
            Value::Array(items) => Err(Error(format!(
                "invalid length {}, expected a tuple of size 2",
                items.len()
            ))),
            other => Err(wrong("a tuple of size 2", &other)),
        }
    }
}

/// 定长的一列：正好 `N` 个（同 serde 的 `[T; N]`）。
impl<T: FromJson, const N: usize> FromJson for [T; N] {
    fn from_json(value: Value) -> Result<Self, Error> {
        let items: Vec<T> = match value {
            Value::Array(items) if items.len() == N => items
                .into_iter()
                .map(T::from_json)
                .collect::<Result<_, _>>()?,
            Value::Array(items) => {
                return Err(Error(format!(
                    "invalid length {}, expected an array of length {N}",
                    items.len()
                )));
            }
            other => return Err(wrong(&format!("an array of length {N}"), &other)),
        };
        items
            .try_into()
            .map_err(|_| Error(format!("expected an array of length {N}")))
    }
}

/// 不带数据的枚举（serde 派生的单元变体）：读一个字，照 `table` 认成哪一个。同 serde，`{"名字": null}` 也认。
///
/// # Errors
///
/// 不是字、`table` 里没有。
pub fn variant<T: Clone>(value: Value, table: &[(&str, T)]) -> Result<T, Error> {
    let name = match value {
        Value::String(name) => name,
        Value::Object(map) if map.len() == 1 && map.values().all(Value::is_null) => {
            map.into_keys().next().unwrap_or_default()
        }
        other => return Err(wrong("a unit variant", &other)),
    };
    table
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, v)| v.clone())
        .ok_or_else(|| {
            let known: Vec<String> = table.iter().map(|(k, _)| format!("`{k}`")).collect();
            Error(format!(
                "unknown variant `{name}`, expected one of {}",
                known.join(", ")
            ))
        })
}

/// 「要的是 `wanted`，读到的是 …」（同 serde 的说法）。
pub fn wrong(wanted: &str, got: &Value) -> Error {
    let got = match got {
        Value::Null => "null".to_string(),
        Value::Bool(b) => format!("boolean `{b}`"),
        Value::Number(n) => format!("number `{n}`"),
        Value::String(s) => format!("string {s:?}"),
        Value::Array(_) => "a sequence".to_string(),
        Value::Object(_) => "a map".to_string(),
    };
    Error(format!("invalid type: {got}, expected {wanted}"))
}

/// 一个对象的格，照名字一格格取（手写的 [`FromJson`] 用）。
pub struct Fields {
    map: Map,
}

impl Fields {
    /// `value` 得是对象；`what` 是报错时说要的是什么。
    ///
    /// # Errors
    ///
    /// 不是对象。
    pub fn of(value: Value, what: &str) -> Result<Self, Error> {
        match value {
            Value::Object(map) => Ok(Self { map }),
            other => Err(wrong(what, &other)),
        }
    }

    /// 要的格：缺了的报错（`Option` 的格缺了当 `None`，同 serde）。
    ///
    /// # Errors
    ///
    /// 缺了、读不成。
    pub fn take<T: FromJson>(&mut self, name: &str) -> Result<T, Error> {
        match self.map.remove(name) {
            Some(value) => T::from_json(value).map_err(|e| Error(format!("{name}: {e}"))),
            None => T::from_json(Value::Null).map_err(|_| Error(format!("missing field `{name}`"))),
        }
    }

    /// 带 `#[serde(default)]` 的格：缺了的当默认。
    ///
    /// # Errors
    ///
    /// 写了但读不成。
    pub fn or_default<T: FromJson + Default>(&mut self, name: &str) -> Result<T, Error> {
        match self.map.remove(name) {
            Some(value) => T::from_json(value).map_err(|e| Error(format!("{name}: {e}"))),
            None => Ok(T::default()),
        }
    }

    /// 要有、值不管的格（同 `serde::de::IgnoredAny` 的格）。
    ///
    /// # Errors
    ///
    /// 缺了。
    pub fn ignore(&mut self, name: &str) -> Result<(), Error> {
        match self.map.remove(name) {
            Some(_) => Ok(()),
            None => Err(Error(format!("missing field `{name}`"))),
        }
    }

    /// 读完了：原来写了 `deny_unknown_fields` 的，还剩下格就报错。
    ///
    /// # Errors
    ///
    /// 还剩下不认得的格。
    pub fn deny_unknown(self) -> Result<(), Error> {
        match self.map.keys().next() {
            Some(name) => Err(Error(format!("unknown field `{name}`"))),
            None => Ok(()),
        }
    }
}

impl ToJson for Value {
    fn to_json(&self) -> Value {
        self.clone()
    }
}

impl ToJson for str {
    fn to_json(&self) -> Value {
        Value::String(self.to_string())
    }
}

impl ToJson for String {
    fn to_json(&self) -> Value {
        Value::String(self.clone())
    }
}

impl ToJson for bool {
    fn to_json(&self) -> Value {
        Value::Bool(*self)
    }
}

macro_rules! to_json_number {
    ($($t:ty),*) => {$(
        impl ToJson for $t {
            fn to_json(&self) -> Value {
                Value::from(*self)
            }
        }
    )*};
}

to_json_number!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize, f32, f64);

impl<T: ToJson + ?Sized> ToJson for &T {
    fn to_json(&self) -> Value {
        (**self).to_json()
    }
}

impl<T: ToJson> ToJson for Option<T> {
    fn to_json(&self) -> Value {
        self.as_ref().map_or(Value::Null, ToJson::to_json)
    }
}

impl<T: ToJson> ToJson for [T] {
    fn to_json(&self) -> Value {
        Value::Array(self.iter().map(ToJson::to_json).collect())
    }
}

impl<T: ToJson, const N: usize> ToJson for [T; N] {
    fn to_json(&self) -> Value {
        self.as_slice().to_json()
    }
}

impl<T: ToJson> ToJson for Vec<T> {
    fn to_json(&self) -> Value {
        self.as_slice().to_json()
    }
}

impl<T: ToJson> ToJson for BTreeMap<String, T> {
    fn to_json(&self) -> Value {
        Value::Object(self.iter().map(|(k, v)| (k.clone(), v.to_json())).collect())
    }
}
