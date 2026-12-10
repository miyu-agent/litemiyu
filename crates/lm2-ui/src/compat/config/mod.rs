//! 配置的结构（替旧内核 `lm-kernel/src/config/`，阶段 2 块一 1a）：配置界面、启动时读的几项要的值 [`Value`]、一份最终值
//! [`Values`]、每一项的来源 [`Resolved`]，一项的声明 [`Item`]（`item.rs`）和登记的那一张表（`items.rs`），键的写法（`key.rs`）、
//! 密钥的引用（`secret.rs`）、人敲的字怎么读（`edit.rs`）、`config.toml` 怎么读成「键 → 值」（`read.rs`）。
//!
//! 只做界面用的那一种：旧的有系统、项目两层，界面只读系统这一层（`config.toml`）合出来的结果和文件里写了的；项目配置、信任、
//! 生成 JSON Schema、参考文件都不搬。在配置的字上改一行（旧 `edit::apply`）在 `lm2_core::toml::edit`。

pub mod edit;
mod item;
mod items;
pub mod key;
pub mod problems;
pub mod read;
pub mod secret;

use std::borrow::Cow;
use std::collections::BTreeMap;

pub use item::{Applies, Control, Item, Kind, Layer, Ui};
pub use items::ITEMS;
use secret::Reference;

/// 一项的值（旧 `config/value.rs` 的 `Value`）：字、开关、密钥的引用、整数、列表、小数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// 字（选项、网址、名字、引用、文字、时长）。
    Text(Cow<'static, str>),
    /// 开关。
    Bool(bool),
    /// 密钥的引用（`{ secret = … }`、`{ env = … }`）。
    Secret(Reference),
    /// 整数。
    Int(i64),
    /// 列表。
    List(Cow<'static, [Value]>),
    /// 小数。
    Float(Number),
}

/// 小数（旧 `config/value.rs` 的 `Number`）：照位比较，好放进 `Eq` 的值里。
#[derive(Debug, Clone, Copy)]
pub struct Number(f64);

impl Number {
    /// 包一个小数。
    #[optimize(size)]
    pub fn new(number: f64) -> Number {
        Number(number)
    }

    /// 取出来。
    #[optimize(size)]
    pub fn get(self) -> f64 {
        self.0
    }
}

impl PartialEq for Number {
    #[optimize(size)]
    fn eq(&self, other: &Number) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for Number {}

impl Value {
    /// 写成 TOML 的样子（旧 `Value::toml`）：界面上不是字的值照它写。
    #[optimize(size)]
    pub fn toml(&self) -> String {
        match self {
            Value::Text(text) => quoted(text),
            Value::Bool(on) => on.to_string(),
            Value::Secret(reference) => reference.toml(),
            Value::Int(number) => number.to_string(),
            Value::Float(number) => {
                let text = number.get().to_string();
                match text.contains(['.', 'e', 'E']) {
                    true => text,
                    false => format!("{text}.0"),
                }
            }
            Value::List(values) => {
                let values: Vec<String> = values.iter().map(Value::toml).collect();
                format!("[{}]", values.join(", "))
            }
        }
    }
}

/// TOML 的基本字符串（旧 `value.rs` 的 `quoted`，`lm2_core::toml::quoted`）。
pub(crate) use lm2_core::toml::quoted;

/// 一份最终值：真的键到值（旧 `config/value.rs` 的 `Values`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Values {
    map: BTreeMap<String, Value>,
}

impl Values {
    /// 有值的键，照键排。
    #[optimize(size)]
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.map.keys().map(String::as_str)
    }

    /// 一个键的值。
    #[optimize(size)]
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.map.get(key)
    }
}

/// 一项的值从哪来（旧 `config/merge.rs` 的 `Origin`）：只有系统这一层，不记行号。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// 默认值。
    Default,
    /// `config.toml`。
    System,
    /// 环境变量压过的（只有带 `env` 的项）。
    Env,
}

impl Origin {
    /// 给人看的那一层的名字：`default`、`system`、`env`。
    #[optimize(size)]
    pub fn layer_name(&self) -> &'static str {
        match self {
            Origin::Default => "default",
            Origin::System => "system",
            Origin::Env => "env",
        }
    }
}

/// 每一项的最终值和来源（旧 `config/merge.rs` 的 `Resolved`，只留界面用的 `get`、`values`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resolved {
    entries: BTreeMap<String, (Value, Origin)>,
}

impl Resolved {
    /// 照 `items` 合：先是默认值，再是配置里写了的 `written`，带 `env` 的项照 `env` 取到的压过（旧 `merge` 只算系统层的那一段）。
    #[optimize(size)]
    pub fn merge(
        items: &[Item],
        written: &BTreeMap<String, Value>,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Resolved {
        let mut entries: BTreeMap<String, (Value, Origin)> = items
            .iter()
            .filter(|item| !item.is_pattern())
            .filter_map(|item| {
                Some((
                    item.key.to_string(),
                    (item.default.clone()?, Origin::Default),
                ))
            })
            .collect();
        for (key, value) in written {
            entries.insert(key.clone(), (value.clone(), Origin::System));
        }
        for item in items {
            let Some(name) = item.env else {
                continue;
            };
            if let Some(value) = env(name).and_then(|text| item.kind.env_value(&text)) {
                entries.insert(item.key.to_string(), (value, Origin::Env));
            }
        }
        Resolved { entries }
    }

    /// 一项的最终值和来源。
    #[optimize(size)]
    pub fn get(&self, key: &str) -> Option<&(Value, Origin)> {
        self.entries.get(key)
    }

    /// 只要值的那一份。
    #[optimize(size)]
    pub fn values(&self) -> Values {
        Values {
            map: self
                .entries
                .iter()
                .map(|(key, (value, _))| (key.clone(), value.clone()))
                .collect(),
        }
    }
}
