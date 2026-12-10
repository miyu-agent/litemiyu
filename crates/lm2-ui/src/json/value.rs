//! 一棵 JSON（同 `serde_json::Value`、`Number` 界面用到的那几样）。和原文互换在 `text.rs`。

use std::fmt;
use std::ops::{Index, IndexMut};

use super::Map;

/// 一个 JSON 的值。
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Value {
    /// `null`。
    #[default]
    Null,
    /// `true`、`false`。
    Bool(bool),
    /// 数。
    Number(Number),
    /// 字。
    String(String),
    /// 一列。
    Array(Vec<Value>),
    /// 对象。
    Object(Map),
}

/// 一个数：放得下的整数照整数存（同 `serde_json`：`1` 和 `1.0` 不相等）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Number(N);

#[derive(Debug, Clone, Copy, PartialEq)]
enum N {
    Pos(u64),
    Neg(i64),
    Float(f64),
}

// 同 `serde_json`：树里的浮点都是有限的（读不进、造不出 NaN），比相等是全序的。
impl Eq for Number {}

impl Eq for Value {}

impl Number {
    /// 不小于 0 的整数。
    pub fn as_u64(&self) -> Option<u64> {
        match self.0 {
            N::Pos(n) => Some(n),
            _ => None,
        }
    }

    /// 放得下 `i64` 的整数。
    pub fn as_i64(&self) -> Option<i64> {
        match self.0 {
            N::Pos(n) => i64::try_from(n).ok(),
            N::Neg(n) => Some(n),
            N::Float(_) => None,
        }
    }

    /// 都换成 `f64`。
    pub fn as_f64(&self) -> Option<f64> {
        Some(match self.0 {
            N::Pos(n) => n as f64,
            N::Neg(n) => n as f64,
            N::Float(f) => f,
        })
    }

    /// 有限的浮点数；不是有限的（NaN、无穷）是 `None`（同 `serde_json::Number::from_f64`）。
    pub fn from_f64(f: f64) -> Option<Number> {
        f.is_finite().then_some(Number(N::Float(f)))
    }

    /// 是不是整数里的 `u64`。
    pub fn is_u64(&self) -> bool {
        matches!(self.0, N::Pos(_))
    }

    /// 是不是浮点数。
    pub fn is_f64(&self) -> bool {
        matches!(self.0, N::Float(_))
    }

    /// 读到的带负号的整数照原样存（读法用，`text.rs`；`-0` 也照负的存）。
    pub(super) fn negative(n: i64) -> Number {
        Number(N::Neg(n))
    }
}

impl fmt::Display for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            N::Pos(n) => write!(f, "{n}"),
            N::Neg(n) => write!(f, "{n}"),
            N::Float(x) => write!(f, "{x:?}"),
        }
    }
}

impl From<u64> for Number {
    fn from(n: u64) -> Self {
        Number(N::Pos(n))
    }
}

impl From<i64> for Number {
    fn from(n: i64) -> Self {
        match u64::try_from(n) {
            Ok(n) => Number(N::Pos(n)),
            Err(_) => Number(N::Neg(n)),
        }
    }
}

macro_rules! from_int {
    ($($t:ty => $via:ty),*) => {$(
        impl From<$t> for Value {
            fn from(n: $t) -> Self {
                Value::Number(Number::from(n as $via))
            }
        }
    )*};
}

from_int!(u8 => u64, u16 => u64, u32 => u64, u64 => u64, usize => u64, i8 => i64, i16 => i64, i32 => i64,
    i64 => i64, isize => i64);

impl From<f64> for Value {
    fn from(f: f64) -> Self {
        Number::from_f64(f).map_or(Value::Null, Value::Number)
    }
}

impl From<f32> for Value {
    fn from(f: f32) -> Self {
        Value::from(f64::from(f))
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}

impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::String(s)
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::String(s.to_string())
    }
}

impl From<Map> for Value {
    fn from(map: Map) -> Self {
        Value::Object(map)
    }
}

impl<T: Into<Value>> From<Vec<T>> for Value {
    fn from(items: Vec<T>) -> Self {
        Value::Array(items.into_iter().map(Into::into).collect())
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(item: Option<T>) -> Self {
        item.map_or(Value::Null, Into::into)
    }
}

impl Value {
    /// 是字的话借出来。
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    /// 不小于 0 的整数。
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Value::Number(n) => n.as_u64(),
            _ => None,
        }
    }

    /// 放得下 `i64` 的整数。
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Number(n) => n.as_i64(),
            _ => None,
        }
    }

    /// 数都换成 `f64`。
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Number(n) => n.as_f64(),
            _ => None,
        }
    }

    /// `true`、`false`。
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// 一列。
    pub fn as_array(&self) -> Option<&Vec<Value>> {
        match self {
            Value::Array(items) => Some(items),
            _ => None,
        }
    }

    /// 一列，能改。
    pub fn as_array_mut(&mut self) -> Option<&mut Vec<Value>> {
        match self {
            Value::Array(items) => Some(items),
            _ => None,
        }
    }

    /// 对象。
    pub fn as_object(&self) -> Option<&Map> {
        match self {
            Value::Object(map) => Some(map),
            _ => None,
        }
    }

    /// 对象，能改。
    pub fn as_object_mut(&mut self) -> Option<&mut Map> {
        match self {
            Value::Object(map) => Some(map),
            _ => None,
        }
    }

    /// 是 `null`。
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// 是对象。
    pub fn is_object(&self) -> bool {
        matches!(self, Value::Object(_))
    }

    /// 是字。
    pub fn is_string(&self) -> bool {
        matches!(self, Value::String(_))
    }

    /// 是一列。
    pub fn is_array(&self) -> bool {
        matches!(self, Value::Array(_))
    }

    /// 是数。
    pub fn is_number(&self) -> bool {
        matches!(self, Value::Number(_))
    }

    /// 是 `true`、`false`。
    pub fn is_boolean(&self) -> bool {
        matches!(self, Value::Bool(_))
    }

    /// 对象里的一格、一列里的第几个；没有的是 `None`。
    pub fn get<I: Key>(&self, index: I) -> Option<&Value> {
        index.find(self)
    }

    /// 同 [`Value::get`]，能改。
    pub fn get_mut<I: Key>(&mut self, index: I) -> Option<&mut Value> {
        index.find_mut(self)
    }

    /// 拿走，原处留 `null`。
    pub fn take(&mut self) -> Value {
        std::mem::take(self)
    }

    /// 照 JSON Pointer（RFC 6901）找。
    pub fn pointer(&self, pointer: &str) -> Option<&Value> {
        if pointer.is_empty() {
            return Some(self);
        }
        let rest = pointer.strip_prefix('/')?;
        rest.split('/')
            .map(|part| part.replace("~1", "/").replace("~0", "~"))
            .try_fold(self, |at, part| match at {
                Value::Object(map) => map.get(&part),
                Value::Array(items) => part.parse::<usize>().ok().and_then(|i| items.get(i)),
                _ => None,
            })
    }
}

/// 能拿来找一格的：键（字）或者第几个（数）。
pub trait Key {
    /// 找。
    fn find<'v>(&self, value: &'v Value) -> Option<&'v Value>;
    /// 找，能改。
    fn find_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value>;
}

impl Key for usize {
    fn find<'v>(&self, value: &'v Value) -> Option<&'v Value> {
        value.as_array().and_then(|items| items.get(*self))
    }
    fn find_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
        value.as_array_mut().and_then(|items| items.get_mut(*self))
    }
}

impl Key for str {
    fn find<'v>(&self, value: &'v Value) -> Option<&'v Value> {
        value.as_object().and_then(|map| map.get(self))
    }
    fn find_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
        value.as_object_mut().and_then(|map| map.get_mut(self))
    }
}

impl Key for String {
    fn find<'v>(&self, value: &'v Value) -> Option<&'v Value> {
        Key::find(self.as_str(), value)
    }
    fn find_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
        self.as_str().find_mut(value)
    }
}

impl<T: Key + ?Sized> Key for &T {
    fn find<'v>(&self, value: &'v Value) -> Option<&'v Value> {
        (**self).find(value)
    }
    fn find_mut<'v>(&self, value: &'v mut Value) -> Option<&'v mut Value> {
        (**self).find_mut(value)
    }
}

/// 找不到时交出去的 `null`（同 `serde_json` 的 `value["没有"]`）。
static NULL: Value = Value::Null;

impl<I: Key> Index<I> for Value {
    type Output = Value;
    fn index(&self, index: I) -> &Value {
        index.find(self).unwrap_or(&NULL)
    }
}

impl IndexMut<&str> for Value {
    /// 同 `serde_json`：`null` 当空对象，对象里没有的键先插一个 `null`；不是对象的崩。
    fn index_mut(&mut self, key: &str) -> &mut Value {
        if self.is_null() {
            *self = Value::Object(Map::new());
        }
        match self {
            Value::Object(map) => map.entry(key.to_string()).or_insert(Value::Null),
            _ => panic!("cannot access key {key:?} in JSON that is not an object"),
        }
    }
}

impl IndexMut<usize> for Value {
    /// 同 `serde_json`：越界的、不是一列的崩。
    fn index_mut(&mut self, index: usize) -> &mut Value {
        match self {
            Value::Array(items) => {
                let len = items.len();
                items
                    .get_mut(index)
                    .unwrap_or_else(|| panic!("index {index} out of bounds for an array of {len}"))
            }
            _ => panic!("cannot access index {index} of JSON that is not an array"),
        }
    }
}

impl PartialEq<str> for Value {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == Some(other)
    }
}

impl PartialEq<&str> for Value {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == Some(*other)
    }
}

impl PartialEq<String> for Value {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == Some(other.as_str())
    }
}

impl PartialEq<bool> for Value {
    fn eq(&self, other: &bool) -> bool {
        self.as_bool() == Some(*other)
    }
}

impl PartialEq<u64> for Value {
    fn eq(&self, other: &u64) -> bool {
        self.as_u64() == Some(*other)
    }
}

impl PartialEq<i64> for Value {
    fn eq(&self, other: &i64) -> bool {
        self.as_i64() == Some(*other)
    }
}

impl PartialEq<i32> for Value {
    fn eq(&self, other: &i32) -> bool {
        self.as_i64() == Some(i64::from(*other))
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = String::new();
        super::text::write(self, &mut out);
        f.write_str(&out)
    }
}
