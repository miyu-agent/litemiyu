//! 设置扩展的一般设置、提示词：参数拆成门面要的，结果拼成约定里的样子（2026-12-03 帮手五写在 `lm2` 的 `cli/acp/ext/`，帮手十一
//! 原样挪过来）。

use super::{bad_value, obj, put};
use crate::json::Value;
use crate::remote::{Input, Prompt, Refused, Remote, Setting};

/// `_litemiyu/settings/list`：约定里的八项、配置读不懂的原因。
pub(super) fn list(remote: &Remote) -> Value {
    let listed = remote.settings();
    let items: Vec<Value> = listed.items.iter().map(item).collect();
    let ignored: Vec<Value> = listed.ignored.into_iter().map(Value::from).collect();
    obj([
        ("items", items.into()),
        ("broken", listed.broken.into()),
        ("ignored", ignored.into()),
    ])
}

/// `_litemiyu/settings/set`：`{"key", "value"}`，`value` 给 `null` 是恢复默认。回改完的那一项。
pub(super) fn set(remote: &Remote, params: &Value) -> Result<Value, Refused> {
    let key = params["key"].as_str().ok_or_else(|| bad_value("key"))?;
    let value = match &params["value"] {
        Value::Null => None,
        Value::Bool(on) => Some(Input::Bool(*on)),
        Value::String(text) => Some(Input::Text(text.clone())),
        number => Some(Input::Int(
            number.as_i64().ok_or_else(|| bad_value("value"))?,
        )),
    };
    remote.set(key, value).map(|set| item(&set))
}

/// `_litemiyu/prompt/get` 的回答。
pub(super) fn prompt(prompt: &Prompt) -> Value {
    obj([
        ("text", prompt.text.as_str().into()),
        ("builtin", prompt.builtin.into()),
    ])
}

/// `_litemiyu/prompt/set`：`{"text"}` 存，`{"reset": true}` 恢复成内置的。
pub(super) fn set_prompt(remote: &Remote, params: &Value) -> Result<Value, Refused> {
    let saved = match (params["text"].as_str(), params["reset"].as_bool()) {
        (Some(text), None | Some(false)) => remote.set_prompt(Some(text))?,
        (None, Some(true)) => remote.set_prompt(None)?,
        _ => return Err(bad_value("text")),
    };
    Ok(prompt(&saved))
}

/// 一个值写成 JSON。
fn input(value: Option<&Input>) -> Value {
    match value {
        None => Value::Null,
        Some(Input::Bool(on)) => (*on).into(),
        Some(Input::Int(n)) => (*n).into(),
        Some(Input::Text(text)) => text.as_str().into(),
    }
}

/// 约定里的「设置项」（编辑预设的回答里「默认预设」那一项也照它，`presets.rs`）。
pub(super) fn item(s: &Setting) -> Value {
    let mut out = obj([
        ("key", s.key.as_str().into()),
        ("group", s.group.as_str().into()),
        ("groupLabel", s.group_label.as_str().into()),
        ("label", s.label.as_str().into()),
        ("help", s.help.as_str().into()),
        ("kind", s.kind.into()),
        ("value", input(s.value.as_ref())),
        ("default", input(s.default.as_ref())),
        ("isDefault", s.is_default.into()),
    ]);
    if let (Some(min), Some(max)) = (s.min, s.max) {
        put(&mut out, "min", min.into());
        put(&mut out, "max", max.into());
    }
    if let Some(length) = s.max_length {
        put(&mut out, "maxLength", length.into());
    }
    if s.kind == "choice" {
        let choices: Vec<Value> = s
            .choices
            .iter()
            .map(|(value, label)| {
                obj([
                    ("value", value.as_str().into()),
                    ("label", label.as_str().into()),
                ])
            })
            .collect();
        put(&mut out, "choices", choices.into());
    }
    out
}
