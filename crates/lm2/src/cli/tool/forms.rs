//! 模型照别处的习惯写的几种 `tool` 写法（CT-15）：别名让给会话里真有的同名命令（[`real`]）；会话起的 shell 里少写了 `tool` 的
//! `litemiyu <名> …`（[`as_command`]）。

use std::process::ExitCode;

use lm2_core::door;

use super::{dir, finish, run, specs};

/// 会话里有叫 `name` 的命令：自带的、MCP 的，或者 tools 目录里没被盖住的（CT-15，别名让给它）。连不上会话的算没有。
pub(super) fn real(name: &str) -> bool {
    let Ok(specs) = specs() else {
        return false;
    };
    specs.iter().any(|s| s.name == name)
        || dir::found(&specs).is_ok_and(|(found, _)| {
            found
                .iter()
                .any(|f| f.tool.name == name && !f.shadowed && !f.covered)
        })
}

/// 会话里跑 `litemiyu <名> …`、`<名>` 不是程序自己的顶层命令（CT-15，`cli/mod.rs` 不认的才走到这里）：`<名>` 是这个会话的命令的，
/// 照 `litemiyu tool <名> …` 办，交回退出码；连不上会话的、会话里没有这件命令的是 `None`，照旧报未知命令。
pub fn as_command(args: &[String]) -> Option<ExitCode> {
    let name = args.first()?;
    let set = |key| std::env::var_os(key).is_some_and(|v| !v.is_empty());
    if name.starts_with('-') || !set(door::SOCK) || !set(door::TOKEN) || !real(name) {
        return None;
    }
    Some(finish(run(args)))
}
