//! 随程序装的工具的列表和开关（`_litemiyu/tools/list`、`tools/set`，AD-107）。形状照技能的那两个（`skills.rs`）。

use super::{bad_value, obj};
use crate::json::Value;
use crate::remote::tools::Tool;
use crate::remote::{Refused, Remote};

fn tool(t: &Tool) -> Value {
    obj([
        ("name", t.name.as_str().into()),
        ("shown", t.shown.as_str().into()),
        ("summary", t.summary.as_str().into()),
        ("on", t.on.into()),
    ])
}

/// `tools/list`：`{tools: [...]}`。
pub(super) fn list(remote: &Remote) -> Result<Value, Refused> {
    let tools: Vec<Value> = remote.tools()?.iter().map(tool).collect();
    Ok(obj([("tools", tools.into())]))
}

/// `tools/set`：`{name, on}`，回改完的那一件 `{tool}`。
pub(super) fn set(remote: &Remote, params: &Value) -> Result<Value, Refused> {
    let name = params["name"]
        .as_str()
        .filter(|n| !n.is_empty())
        .ok_or_else(|| bad_value("name"))?;
    let on = params["on"].as_bool().ok_or_else(|| bad_value("on"))?;
    let done = remote.set_tool(name, on)?;
    Ok(obj([("tool", tool(&done))]))
}
