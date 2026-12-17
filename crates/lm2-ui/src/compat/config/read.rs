//! 读 `config.toml`（替旧 `lm-kernel/src/config/parse.rs` 里界面用的那一半）：用新主干的 TOML 读法（`lm2_core::toml`，摊平的
//! 「路径 → 值」）读，照登记的项（[`super::ITEMS`]）一项项认成「真的键 → 值」。认不出的键、类型不对、值不合的照旧不算（旧的
//! 记一条问题、不进最终值；界面不列这些问题，不记）。
//!
//! 行内表 `key = { secret = "x" }` 摊平以后是 `key.secret`：键是密钥、网址那一类的项、下面正好一格 `secret` 或 `env` 的，合回
//! 一个引用。

use std::collections::BTreeMap;

use lm2_core::toml;

use super::key::{items_of_segments, join};
use super::secret::Reference;
use super::{Item, Kind, Number, Value};

/// 读好的一份：真的键到值。
pub type Written = BTreeMap<String, Value>;

/// 读 `text`，照 `items` 认。
///
/// # Errors
///
/// TOML 写法不对：第几行、第几列。
#[optimize(size)]
pub fn parse(items: &[Item], text: &str) -> Result<Written, (usize, usize)> {
    let doc = toml::parse(text.trim_start_matches('\u{feff}'))
        .map_err(|error| (error.line, error.column))?;
    Ok(written(items, &doc.entries))
}

/// 摊平的几格照 `items` 认。
#[optimize(size)]
pub(crate) fn written(items: &[Item], entries: &[(Vec<String>, toml::Value)]) -> Written {
    let mut out = Written::new();
    for (path, value) in entries {
        if let Some(item) = items_of_segments(items, path) {
            if let Some(value) = value_of(item.kind, value)
                && item.kind.check(&value).is_ok()
            {
                out.insert(join(path), value);
            }
            continue;
        }
        // `key = { secret = … }` 摊平成 `key.secret`：合回引用。
        let Some((last, parent)) = path.split_last() else {
            continue;
        };
        let Some(item) = items_of_segments(items, parent) else {
            continue;
        };
        if !matches!(item.kind, Kind::Secret | Kind::Url) {
            continue;
        }
        let siblings = entries
            .iter()
            .filter(|(other, _)| other.len() == path.len() && other.starts_with(parent))
            .count();
        if let (1, toml::Value::Str(name)) = (siblings, value)
            && let Some(reference) = Reference::of(last, name)
        {
            out.insert(join(parent), Value::Secret(reference));
        }
    }
    out
}

/// 一格 TOML 的值照类型 `kind` 读（旧 `parse::read`）：小数也收整数；密钥、网址收行内表的引用。
#[optimize(size)]
pub fn value_of(kind: Kind, value: &toml::Value) -> Option<Value> {
    match (kind, value) {
        (
            Kind::Option(_)
            | Kind::Url
            | Kind::Name
            | Kind::Reference
            | Kind::Text { .. }
            | Kind::Lines { .. }
            | Kind::Header
            | Kind::Duration { .. },
            toml::Value::Str(text),
        ) => Some(Value::Text(text.clone().into())),
        (Kind::Float { .. }, toml::Value::Float(number)) => {
            Some(Value::Float(Number::new(*number)))
        }
        (Kind::Float { .. }, toml::Value::Int(number)) => {
            Some(Value::Float(Number::new(*number as f64)))
        }
        (Kind::Bool, toml::Value::Bool(on)) => Some(Value::Bool(*on)),
        (Kind::Int { .. }, toml::Value::Int(number)) => Some(Value::Int(*number)),
        (Kind::Secret | Kind::Url, toml::Value::Table(table)) => match table.as_slice() {
            [(path, toml::Value::Str(name))] if path.len() == 1 => {
                Reference::of(&path[0], name).map(Value::Secret)
            }
            _ => None,
        },
        (Kind::List(inner), toml::Value::Array(values)) => values
            .iter()
            .map(|value| value_of(*inner, value))
            .collect::<Option<Vec<_>>>()
            .map(|values| Value::List(values.into())),
        _ => None,
    }
}
