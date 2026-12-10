//! 握手的回答（`initialize`），和编辑器交来的会话编号像不像编号（从 `mod.rs` 挪出来）。

use lm2_ui::json::Value;

use super::rpc::obj;

/// 这一版照的规范版本。编辑器报得更高的也回它（握手的规矩：不支持对方的版本就回自己支持的最高版本）。
const VERSION: u64 = 1;

/// 握手的回答：照的版本、有的能力（没写的一律是没有）、自己的名字。MCP 服务接标准输入输出的（规范里必须支持）、HTTP 的，
/// 不接 SSE 的（同旧程序）。能力里另带 `_meta.litemiyu.picture`：附图的大小（字节）、最长边（像素）上限；`history`：分段重放的
/// 约定的版本（`pages.rs`）。
pub fn hello() -> Value {
    let sessions = obj([
        ("list", obj([])),
        ("resume", obj([])),
        ("close", obj([])),
        ("delete", obj([])),
    ]);
    let prompts = obj([
        ("image", true.into()),
        ("audio", false.into()),
        ("embeddedContext", true.into()),
    ]);
    let mcp = obj([("http", true.into()), ("sse", false.into())]);
    // 人附的图的两个上限（PX-1，2026-12-08）：编辑器、手机应用照它先把图裁好、压好，超了的核心整句不发（`attachment_too_big`）。
    // 数和核心拦图用的是同一处（`lm2_core::picture`）。
    let picture = obj([
        ("maxBytes", lm2_core::picture::MAX_BYTES.into()),
        ("maxSide", u64::from(lm2_core::picture::MAX_SIDE).into()),
    ]);
    // 分段重放（PG-1，2026-12-09）：`session/load` 认 `_meta.litemiyu.replay`，另有 `_litemiyu/session/history`、
    // `_litemiyu/session/spoken`（`pages.rs`）。数是约定的版本。
    let meta = obj([(
        "litemiyu",
        obj([("picture", picture), ("history", 1u64.into())]),
    )]);
    obj([
        ("protocolVersion", VERSION.into()),
        (
            "agentCapabilities",
            obj([
                ("loadSession", true.into()),
                ("sessionCapabilities", sessions),
                ("promptCapabilities", prompts),
                ("mcpCapabilities", mcp),
                ("_meta", meta),
            ]),
        ),
        (
            "agentInfo",
            obj([
                ("name", "litemiyu".into()),
                ("title", "LiteMiyu".into()),
                ("version", lm2_core::prompt::VERSION.into()),
            ]),
        ),
        ("authMethods", Value::Array(Vec::new())),
    ])
}

/// 像不像会话编号（UUID 的写法：8-4-4-4-12 个十六进制字）。
pub fn looks_like_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts
            .iter()
            .all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
}
