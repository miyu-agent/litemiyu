//! 设置扩展的那一层 JSON（2026-12-03 帮手五写在 `lm2` 的 `cli/acp/ext/`，帮手十一挪到这里）：`_litemiyu/…` 请求的参数拆成门面
//! 要的、结果拼成约定（「LiteMiyu 的 ACP 扩展方法：设置」第 1 版）里的样子，不收的照约定写成错误码、`data`、给人看的话。
//!
//! 只有 Android 的程序编它（门面整个模块只在 Android 上编，桌面的 ACP 不认这组方法）；放在这里而不放在 `lm2` 的薄壳里，是为了
//! 桌面上 `lm2-ui` 的单元测试照样守着它（`remote/tests/`）。薄壳（`lm2` 的 `cli/acp/ext.rs`）只管哪几个放到别的线程、取消、把
//! [`Answer`] 写到标准输出上。
//!
//! 给人看的话：门面交来设置界面现成的那一句；没有现成的照 `resources/acp-ext/<语言>.json`（[`said`]）。密钥的值只进不出。

mod models;
mod presets;
mod providers;
mod settings;
mod skills;
mod tools;

use lm2_core::turn::Cancel;

pub use presets::touched;

use super::{Refused, Remote};
use crate::json::{Map, Value};

/// 设置扩展的方法名都以它开头。
pub const PREFIX: &str = "_litemiyu/";

/// 没有这个方法（JSON-RPC）。
pub const NO_METHOD: i64 = -32601;
/// 参数不对（JSON-RPC）。
const INVALID_PARAMS: i64 = -32602;
/// 办的时候出了错：读写文件出错（JSON-RPC）。
const INTERNAL: i64 = -32603;
/// 联网失败（约定：`-32050`，`data.reason` 是 `network`、`timeout`、`http`；ACP 规范里 `-32000` 是「需要认证」，不用它）。
const FAILED: i64 = -32050;
/// 应用用 `$/cancel_request` 取消了的（约定、ACP 规范：「请求被取消」），不带 `data`。
const CANCELLED: i64 = -32800;

/// 一个方法怎么办：当场回（不联网），还是放到别的线程上（联网）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    AtOnce,
    Networked,
}

/// 办完的样子：成了的 `result`，或者 JSON-RPC 的错误（码、给人看的话、`data`）。
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Done(Value),
    Failed {
        code: i64,
        message: String,
        data: Option<Value>,
    },
}

/// 去掉 [`PREFIX`] 以后的方法名 `name` 怎么办；不认得的是 `None`（回「没有这个方法」）。
pub fn kind(name: &str) -> Option<Kind> {
    match name {
        "providers/list" | "providers/remove" | "models/default" | "settings/list"
        | "settings/set" | "prompt/get" | "prompt/set" | "models/add" | "models/update"
        | "models/remove" | "skills/list" | "skills/set" | "tools/list" | "tools/set"
        | "presets/tree" | "presets/create" | "presets/rename" | "presets/delete"
        | "presets/set" | "presets/all" => Some(Kind::AtOnce),
        "providers/add" | "providers/update" | "providers/refresh" | "providers/test"
        | "providers/catalog" => Some(Kind::Networked),
        _ => None,
    }
}

/// 办去掉 [`PREFIX`] 以后叫 `name` 的请求（联网的在调的线程上做完，照 `cancel` 停）。
pub fn answer(remote: &Remote, name: &str, params: &Value, cancel: &Cancel) -> Answer {
    let done = match name {
        "providers/list" => Ok(providers::list(remote)),
        "providers/remove" => providers::remove(remote, params),
        "models/default" => providers::defaults(remote, params),
        "settings/list" => Ok(settings::list(remote)),
        "settings/set" => settings::set(remote, params),
        "prompt/get" => Ok(settings::prompt(&remote.prompt())),
        "prompt/set" => settings::set_prompt(remote, params),
        "models/add" => models::add(remote, params),
        "models/update" => models::update(remote, params),
        "models/remove" => models::remove(remote, params),
        "skills/list" => skills::list(remote),
        "skills/set" => skills::set(remote, params),
        "tools/list" => tools::list(remote),
        "tools/set" => tools::set(remote, params),
        "presets/tree" => presets::tree(remote, params),
        "presets/create" => presets::create(remote, params),
        "presets/rename" => presets::rename(remote, params),
        "presets/delete" => presets::delete(remote, params),
        "presets/set" => presets::set(remote, params),
        "presets/all" => presets::all(remote, params),
        "providers/add" => providers::add(remote, params, cancel),
        "providers/update" => providers::update(remote, params, cancel),
        "providers/refresh" => providers::refresh(remote, params, cancel),
        "providers/test" => providers::test(remote, params, cancel),
        "providers/catalog" => providers::catalog(remote, params, cancel),
        _ => {
            return Answer::Failed {
                code: NO_METHOD,
                message: "Method not found".to_string(),
                data: None,
            };
        }
    };
    match done {
        Ok(result) => Answer::Done(result),
        Err(refused) => failed(&remote.language, &refused),
    }
}

/// 办不了（开不了门面、起不了线程）：`-32603`，`data.reason` 是 `internal`，话是原话。
pub fn internal(raw: &str) -> Answer {
    Answer::Failed {
        code: INTERNAL,
        message: raw.to_string(),
        data: Some(obj([("reason", "internal".into())])),
    }
}

/// 不收的照约定写成错误：参数不对 `-32602`（`data` 是 `field`、`reason`），联网失败 `-32050`（`data.reason`，`http` 的另带
/// `status`），取消了 `-32800`（不带 `data`），读写文件出错 `-32603`。
fn failed(language: &str, refused: &Refused) -> Answer {
    let message = refused
        .message
        .clone()
        .unwrap_or_else(|| said(language, refused.reason, refused.field));
    if refused.reason == "cancelled" {
        return Answer::Failed {
            code: CANCELLED,
            message,
            data: None,
        };
    }
    let (code, data) = match refused.reason {
        "network" | "timeout" | "http" => {
            let mut data = obj([("reason", refused.reason.into())]);
            if let Some(status) = refused.status {
                put(&mut data, "status", status.into());
            }
            (FAILED, data)
        }
        "internal" => (INTERNAL, obj([("reason", refused.reason.into())])),
        reason => (
            INVALID_PARAMS,
            obj([("field", refused.field.into()), ("reason", reason.into())]),
        ),
    };
    Answer::Failed {
        code,
        message,
        data: Some(data),
    }
}

/// 编进 Android 程序的话：语言、`resources/acp-ext/<语言>.json`（`texts` 是错误代号的话，`help` 是设置项换用的说明，`notes` 是
/// 另写的注）。
const SAID: [(&str, &str); 2] = [
    (
        "zh",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/acp-ext/zh.json"
        )),
    ),
    (
        "en",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/acp-ext/en.json"
        )),
    ),
];

/// 设置界面没有现成的话的那几个代号（`reason`）给人看的一句，`{field}` 换成字段名。`language` 不是中文的照英文；表里没有的照
/// `acp.ext.<代号>` 原样（同命令行的字表）。
pub(super) fn said(language: &str, reason: &str, field: &str) -> String {
    match table(language)["texts"][reason].as_str() {
        Some(line) => line.replace("{field}", field),
        None => format!("acp.ext.{reason}"),
    }
}

/// 设置项 `key` 在手机上换用的说明（终端的说法手机用户用不上，例如「界面语言」按哪几个环境变量认系统的语言）；没有的交回
/// `None`，照设置界面的说明。`language` 不是中文的照英文。
pub(super) fn help(language: &str, key: &str) -> Option<String> {
    table(language)["help"][key].as_str().map(str::to_string)
}

/// 设置界面没有现成的、手机上另写的一处注（`notes`，例如预设页里随程序装的工具在工具页关掉了的 `tool_off`）；没有的交回 `None`。
/// `language` 不是中文的照英文。
pub(super) fn note(language: &str, key: &str) -> Option<String> {
    table(language)["notes"][key].as_str().map(str::to_string)
}

/// `language` 那一份话（不是中文的照英文）。
fn table(language: &str) -> Value {
    let text = SAID
        .iter()
        .find(|(code, _)| *code == language)
        .unwrap_or(&SAID[1])
        .1;
    crate::json::from_str(text).unwrap_or(Value::Null)
}

/// 照 `[(键, 值)]` 造一个对象。
pub(crate) fn obj<const N: usize>(pairs: [(&str, Value); N]) -> Value {
    let mut map = Map::new();
    for (key, value) in pairs {
        map.insert(key.to_string(), value);
    }
    Value::Object(map)
}

/// 往对象里放一格（不是对象的不放）。
fn put(target: &mut Value, key: &str, value: Value) {
    if let Some(map) = target.as_object_mut() {
        map.insert(key.to_string(), value);
    }
}

/// 参数里的一格字：没给的是 `None`，给 `null` 的是 `Some(None)`，给字的是 `Some(Some(…))`；别的写法不收。
fn optional(params: &Value, field: &'static str) -> Result<Option<Option<String>>, Refused> {
    match params.get(field) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(text)) => Ok(Some(Some(text.clone()))),
        Some(_) => Err(bad_value(field)),
    }
}

/// 参数的写法不对（门面没有现成的话，照 `bad_value` 那一句说）。
fn bad_value(field: &'static str) -> Refused {
    Refused::new(field, "bad_value", None)
}

/// 叫停了：回 `-32800`。
fn cancelled() -> Refused {
    Refused::new("", "cancelled", None)
}

/// 参数里的一格字：没给的、给 `null` 的是 `None`；别的写法不收。
fn string(params: &Value, field: &'static str) -> Result<Option<String>, Refused> {
    optional(params, field).map(Option::flatten)
}

/// 参数里的一个开关：没给的、给 `null` 的是假；别的写法不收。
fn flag(params: &Value, field: &'static str) -> Result<bool, Refused> {
    match params.get(field) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(on)) => Ok(*on),
        Some(_) => Err(bad_value(field)),
    }
}
