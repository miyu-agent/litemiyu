//! MCP 服务的列表和开关（`_litemiyu/mcp/list`、`mcp/set`，2026-12-07 帮手一百一十四）：照终端设置的 MCP 页
//! （`settings/extras.rs`）：照配置里的 `[mcp.<名字>]` 一个服务一行，名字、开关（`features.mcp-<名字>`，没写的算开）、状态
//! （「命令 …」「网址 …」加「上次获取到 n 个工具」或「尚未启动过」，同一个 `settings::Settings::mcp_state`）；写错的照行号一行
//! 一句。开关写进配置（同终端按 `Enter`：照设置界面的写法，配置里原有的别的字一个不变），下一轮生效。
//!
//! 密钥不出：命令另给的环境变量、网址的令牌和请求头都不给（终端也只写命令和网址）。终端也看不到服务在不在跑，这里同样没有。

use lm2_core::setup::Paths;

use super::{Refusal, obj, said};
use crate::compat::config::Value as Setting;
use crate::compat::settings::{Edit, Settings as Service, Snapshot};
use crate::json::Value;
use crate::settings::texts::{Texts, fill};
use lm2_core::mcp::{McpServer, Reach, configured, remembered_tools};

/// 能力号 `_meta.litemiyu.mcp`。
pub const VERSION: u64 = 1;

/// `mcp/list`：`{"servers": [一个服务…], "broken": [一行一句…]}`。
///
/// # Errors
///
/// 配置读不懂（`config_broken`）、读不了设置界面的字。
#[optimize(size)]
pub(super) fn list(paths: &Paths, language: &str) -> Result<Value, Refusal> {
    let texts = texts(language)?;
    let snapshot = read(paths, &texts, language)?;
    let (servers, problems) = configured(&snapshot.text);
    let servers: Vec<Value> = (servers.iter())
        .map(|server| shown(paths, &texts, &snapshot, server))
        .collect();
    let broken: Vec<Value> = (problems.iter())
        .map(|problem| {
            let line = (problem.line).map_or_else(String::new, |line| line.to_string());
            let why = crate::human::why::table(language).say(problem.code.as_str());
            fill(&texts.extras.mcp_broken, &[("line", &line), ("why", &why)]).into()
        })
        .collect();
    Ok(obj([
        ("servers", Value::Array(servers)),
        ("broken", Value::Array(broken)),
    ]))
}

/// `mcp/set`：`{"name", "on"}`，写 `features.mcp-<名字>`，回改完的那一个 `{"server": …}`。
///
/// # Errors
///
/// 参数不对（`bad_value`）、配置里没有这个服务（`unknown_server`）、配置读不懂（`config_broken`）、写不进（`internal`）。
#[optimize(size)]
pub(super) fn set(paths: &Paths, language: &str, params: &Value) -> Result<Value, Refusal> {
    let bad = |field: &str| Refusal::params(field, "bad_value", said(language, "bad_value", field));
    let name = (params["name"].as_str())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| bad("name"))?;
    let on = params["on"].as_bool().ok_or_else(|| bad("on"))?;
    let texts = texts(language)?;
    let snapshot = read(paths, &texts, language)?;
    let (servers, _) = configured(&snapshot.text);
    let Some(server) = servers.iter().find(|s| s.name == name) else {
        let message = said(language, "unknown_server", "name");
        return Err(Refusal::params("name", "unknown_server", message));
    };
    let service = Service::new(paths.clone(), |name| std::env::var(name).ok());
    let key = format!("features.{}", server.feature_id());
    let edits = vec![Edit::Set(key, Setting::Bool(on))];
    let failed = |error: &dyn std::fmt::Display| {
        let why = crate::human::why::table(language).say(&error.to_string());
        Refusal::internal(&fill(&texts.failed, &[("why", &why)]))
    };
    service
        .preview(&snapshot, &edits, &[])
        .map_err(|e| failed(&e))?;
    crate::settings::write_edits(&service, edits, None).map_err(|e| failed(&e))?;
    let now = read(paths, &texts, language)?;
    Ok(obj([("server", shown(paths, &texts, &now, server))]))
}

/// 一个服务：`{"name", "reach": "command"|"url", "what": 命令行或网址, "tools": 上次列到几件（没起过的 null）, "on", "state"}`。
#[optimize(size)]
fn shown(paths: &Paths, texts: &Texts, snapshot: &Snapshot, server: &McpServer) -> Value {
    let (reach, what) = match &server.reach {
        Reach::Command { command, .. } => ("command", command.join(" ")),
        Reach::Url { url, .. } => ("url", url.clone()),
    };
    let tools = remembered_tools(&paths.cache, server)
        .map_or(Value::Null, |n| u64::try_from(n).unwrap_or(u64::MAX).into());
    let feature = format!("features.{}", server.feature_id());
    let on = !matches!(snapshot.written.get(&feature), Some(Setting::Bool(false)));
    let state = crate::settings::Settings::mcp_state(&texts.extras, &paths.cache, server);
    obj([
        ("name", server.name.as_str().into()),
        ("reach", reach.into()),
        ("what", what.into()),
        ("tools", tools),
        ("on", on.into()),
        ("state", state.into()),
    ])
}

/// 设置界面的字（照语言）。
#[optimize(size)]
fn texts(language: &str) -> Result<Texts, Refusal> {
    Texts::load(language).map_err(|e| Refusal::internal(&e))
}

/// 读一次配置：读不了、整份读不懂的照「配置读不懂」拒（同设置扩展）。
#[optimize(size)]
fn read(paths: &Paths, texts: &Texts, language: &str) -> Result<Snapshot, Refusal> {
    let service = Service::new(paths.clone(), |name| std::env::var(name).ok());
    let broken = |message: String| Refusal::params("config", "config_broken", message);
    let snapshot = service.read().map_err(|error| {
        let why = crate::human::why::table(language).say(&error.to_string());
        broken(fill(&texts.failed, &[("why", &why)]))
    })?;
    if let Some((line, column)) = snapshot.broken {
        let (line, column) = (line.to_string(), column.to_string());
        return Err(broken(fill(
            &texts.broken,
            &[("line", &line), ("column", &column)],
        )));
    }
    Ok(snapshot)
}
