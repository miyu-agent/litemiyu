//! 人敲的字照一项的类型读成值（替旧 `lm-kernel/src/config/edit.rs` 的 `input`）。旧 `edit.rs` 的另一半（在配置的字上改一行、
//! 删一行，`apply`）在 `lm2_core::toml::edit`。

use lm2_core::toml;

use super::read::value_of;
use super::secret::Reference;
use super::{Kind, Value};

/// 照 `kind` 读人敲的 `text`（已经去掉前后空白）：开关认 `true`、`false`；字照原样（整个带双引号的照 TOML 的字读）；
/// 密钥要 `{ secret = "…" }` 或 `{ env = "…" }`；网址也收 `{ env = "…" }`；整数、小数、列表照 TOML 的值读。读不成的是 `None`。
#[optimize(size)]
pub fn input(kind: Kind, text: &str) -> Option<Value> {
    match kind {
        Kind::Bool => match text {
            "true" => Some(Value::Bool(true)),
            "false" => Some(Value::Bool(false)),
            _ => None,
        },
        Kind::Option(_)
        | Kind::Name
        | Kind::Reference
        | Kind::Text { .. }
        | Kind::Lines { .. }
        | Kind::Header
        | Kind::Duration { .. } => Some(Value::Text(unquoted(text).into())),
        Kind::Url => reference(text)
            .map(Value::Secret)
            .or_else(|| Some(Value::Text(unquoted(text).into()))),
        Kind::Secret => reference(text).map(Value::Secret),
        Kind::Int { .. } | Kind::Float { .. } | Kind::List(_) => value_of(kind, &single(text)?),
    }
}

/// `v = <text>` 读成一格（整数、小数、数组；行内表摊平成几格的不是这几种，读不成）。
#[optimize(size)]
fn single(text: &str) -> Option<toml::Value> {
    let doc = toml::parse(&format!("v = {text}")).ok()?;
    match doc.entries.as_slice() {
        [(path, value)] if path.len() == 1 => Some(value.clone()),
        _ => None,
    }
}

/// 人敲的 TOML 行内表 `{ secret = "deepseek" }`。
#[optimize(size)]
fn reference(text: &str) -> Option<Reference> {
    let doc = toml::parse(&format!("v = {text}")).ok()?;
    match doc.entries.as_slice() {
        [(path, toml::Value::Str(name))] if path.len() == 2 => Reference::of(&path[1], name),
        _ => None,
    }
}

/// 整个带双引号的照 TOML 的字读（去掉引号、认转义），别的照原样。
#[optimize(size)]
fn unquoted(text: &str) -> String {
    let quoted = text.len() >= 2 && text.starts_with('"') && text.ends_with('"');
    let read = quoted
        .then(|| toml::parse(&format!("v = {text}")).ok())
        .flatten()
        .and_then(|doc| match doc.entries.as_slice() {
            [(path, toml::Value::Str(text))] if path.len() == 1 => Some(text.clone()),
            _ => None,
        });
    read.unwrap_or_else(|| text.to_string())
}
