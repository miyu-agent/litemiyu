//! 编辑器带来的 MCP 服务（`session/new`、`session/load`、`session/resume` 的 `mcpServers`，照 litemiyu `02f0b081` 的 AC-5 中）：
//! 换成配置里的写法（`lm2_core::mcp::editor::read`），交给这个会话的 `Conn`（[`lm2_core::turn::Conn::hand_mcp`]），和配置里的
//! 一起读（排在配置里的后面，重名的不要）。不合规矩的那几个不接，在标准错误上说一声（只说编辑器给的名字和哪一格不对，不带值），
//! 会话照开；编辑器握手时说它能显示提示（`clientCapabilities.session.notices`）的，开好会话以后另报一条 `notice`。
//!
//! 握手报 `mcpCapabilities: {http: true, sse: false}`（同旧程序）：标准输入输出的、Streamable HTTP 的接，SSE 的不接。

use lm2_core::mcp::McpServer;
use lm2_ui::json::Value;

use super::rpc::{Rpc, obj};
use crate::cli::words::{Words, clean};

/// 编辑器带来的那一串（`given` 是参数里 `mcpServers` 那一格；没带、不是数组的照一个都没有办）：收下的服务，和没收的那几条
/// 给人看的话（已经印在标准错误上了，开好会话以后照它报 `notice`）。
pub fn handed(words: &Words, given: &Value) -> (Vec<McpServer>, Vec<String>) {
    if given.as_array().is_none_or(Vec::is_empty) {
        return (Vec::new(), Vec::new());
    }
    let (taken, refused) = lm2_core::mcp::editor::read(given.to_string().as_bytes());
    let said: Vec<String> = refused
        .iter()
        .map(|(name, why)| {
            let name = clean(name);
            let fields = [("name", name.as_str()), ("why", why.as_str())];
            words.say("acp.mcp_refused", &fields)
        })
        .collect();
    for line in &said {
        words.warn(line, None);
    }
    (taken, said)
}

/// 一条给人看的提示（`notice`，规范的「一轮对话」一节：编辑器握手时声明了 `session.notices` 才发；不是会话历史，重放时不发）。
pub fn notice(rpc: &Rpc, session: &str, severity: &str, title: &str) {
    let update = obj([
        ("sessionUpdate", "notice".into()),
        ("severity", severity.into()),
        ("title", title.into()),
    ]);
    rpc.update(session, update);
}
