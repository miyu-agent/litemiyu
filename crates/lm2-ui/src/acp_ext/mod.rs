//! ACP 扩展里预设、MCP 的几个 `_litemiyu/…` 方法（2026-12-07 帮手一百一十四）：列预设（`presets/list`）、开会话时指定预设
//! （`session/new` 的 `_meta.litemiyu.preset`）、会话里换预设要的字、MCP 服务的列表和开关。同设置扩展的那一组（供应商、设置项、
//! 技能……，[`crate::remote`]，AD-13）只有 Android 的程序和本机的单元测试编（帮手一百一十四做成过电脑上也有，2026-12-07 帮手
//! 一百二十收回：电脑上不要）；这一处不依赖 `remote`，主线以后要的话能单独摘。
//!
//! 规则都是终端的那一份：列预设照 `/preset` 的框（[`crate::compat::presets`]：自带的两个在前，自己定义的照名字排），名字照
//! 终端写的（自带的照界面语言），没有这个预设的那一句照 `/new <名字>` 的。给人看的话照这一刻配置里的 `ui.language`（`zh`、
//! `en`），没选、读不懂的照调的一方起来时认的语言（同设置扩展，`remote/mod.rs` 的 `Remote::with_env`）。
//!
//! 这一层只拆参数、拼回答、定错误码；`lm2` 的 `cli/acp/general.rs` 把回答写到标准输出上。

pub mod mcp;
pub mod presets;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use lm2_core::setup::Paths;

use crate::config::{Config, Texts};
use crate::json::{Map, Value};
use crate::language::LanguageTable;

/// 方法名都以它开头。
pub const PREFIX: &str = "_litemiyu/";
/// 参数不对（JSON-RPC）。
const INVALID_PARAMS: i64 = -32602;
/// 办的时候出了错（JSON-RPC）。
const INTERNAL: i64 = -32603;

/// 不收、做不成：JSON-RPC 的错误码、给人看的话、`data`（`{"field", "reason"}`，`reason` 是约定里固定的英文代号）。
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub code: i64,
    pub message: String,
    pub data: Value,
}

impl Refusal {
    /// 参数 `field` 不收，代号 `reason`。
    #[optimize(size)]
    fn params(field: &str, reason: &str, message: String) -> Refusal {
        Refusal {
            code: INVALID_PARAMS,
            message,
            data: obj([("field", field.into()), ("reason", reason.into())]),
        }
    }

    /// 读不了、写不进（`data.reason` 是 `internal`），`raw` 是原因。
    #[optimize(size)]
    #[must_use]
    pub fn internal(raw: &str) -> Refusal {
        Refusal {
            code: INTERNAL,
            message: raw.to_owned(),
            data: obj([("reason", "internal".into())]),
        }
    }
}

/// 去掉 [`PREFIX`] 以后的 `name` 是不是这里办的。
#[optimize(size)]
#[must_use]
pub fn knows(name: &str) -> bool {
    matches!(name, "presets/list" | "mcp/list" | "mcp/set")
}

/// 办去掉 [`PREFIX`] 以后叫 `name` 的请求（都不联网，当场办完）。`language` 是调的一方起来时认的语言（`zh`、`en`）。
///
/// # Errors
///
/// 参数不对、读不了界面的字（安装坏了）；不是这里办的方法（调的一方先问 [`knows`]）照「读不了」回。
#[optimize(size)]
pub fn answer(paths: &Paths, language: &str, name: &str, params: &Value) -> Result<Value, Refusal> {
    let language = chosen_language(paths, language);
    match name {
        "presets/list" => {
            let texts = texts(language)?;
            Ok(presets::list(paths, &texts))
        }
        "mcp/list" => mcp::list(paths, language),
        "mcp/set" => mcp::set(paths, language, params),
        other => Err(Refusal::internal(&format!("no such method: {other}"))),
    }
}

/// 握手里声明这几样：`agentCapabilities._meta.litemiyu.presets = 1`（列预设、开会话时指定预设）、`mcp = 1`（MCP 服务的列表
/// 和开关）。往已有的 `_meta.litemiyu` 里添（Android 上设置扩展先写了的）；没有的照这里新起一个。
#[optimize(size)]
#[must_use]
pub fn declared(mut capabilities: Value) -> Value {
    if let Some(caps) = capabilities.as_object_mut() {
        let meta = caps
            .entry("_meta".to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(meta) = meta.as_object_mut() {
            let mine = meta
                .entry("litemiyu".to_owned())
                .or_insert_with(|| Value::Object(Map::new()));
            if let Some(mine) = mine.as_object_mut() {
                mine.insert("presets".to_owned(), presets::VERSION.into());
                mine.insert("mcp".to_owned(), mcp::VERSION.into());
            }
        }
    }
    capabilities
}

/// 给人看的话用哪种语言：这一刻配置里的 `ui.language`（`zh`、`en`）；没选、读不懂的照 `fallback`（调的一方起来时认的）。
#[optimize(size)]
fn chosen_language<'a>(paths: &Paths, fallback: &'a str) -> &'a str {
    let chosen = lm2_core::setup::config(paths)
        .ok()
        .flatten()
        .and_then(|doc| match doc.str(&["ui", "language"]) {
            Some("zh") => Some("zh"),
            Some("en") => Some("en"),
            _ => None,
        });
    chosen.unwrap_or(fallback)
}

/// 终端界面的字（照语言 `code`，认不得的照英文）。
///
/// # Errors
///
/// 编进程序的那几份读不懂（安装坏了才会有）。
#[optimize(size)]
fn texts(code: &str) -> Result<Arc<Texts>, Refusal> {
    let table = LanguageTable::builtin().map_err(|e| Refusal::internal(&e))?;
    let language = (table.find(code))
        .or_else(|| table.find("en"))
        .ok_or_else(|| Refusal::internal("languages.json has no English"))?;
    let config = Config::load(&language, false).map_err(|e| Refusal::internal(&e))?;
    Ok(config.text_shared())
}

/// 「「`field`」的值不对」（`bad_value` 的那一句，照 `language`）：`lm2` 的会话方法（`session/preset.rs`）拼参数不对的错误用。
#[optimize(size)]
#[must_use]
pub fn said_bad_value(language: &str, field: &str) -> String {
    said(language, "bad_value", field)
}

/// 设置界面没有现成的话的那几个代号（`reason`）给人看的一句（`resources/acp-ext/<语言>.json`，同设置扩展），`{field}` 换成字段名；
/// 不是中文的照英文，表里没有的照 `acp.ext.<代号>`。
#[optimize(size)]
fn said(language: &str, reason: &str, field: &str) -> String {
    let text = match language {
        "zh" => include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/acp-ext/zh.json"
        )),
        _ => include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/acp-ext/en.json"
        )),
    };
    let table: Value = crate::json::from_str(text).unwrap_or(Value::Null);
    match table["texts"][reason].as_str() {
        Some(line) => line.replace("{field}", field),
        None => format!("acp.ext.{reason}"),
    }
}

/// 照 `[(键, 值)]` 造一个对象。
#[optimize(size)]
fn obj<const N: usize>(pairs: [(&str, Value); N]) -> Value {
    let mut map = Map::new();
    for (k, v) in pairs {
        map.insert(k.to_owned(), v);
    }
    Value::Object(map)
}
