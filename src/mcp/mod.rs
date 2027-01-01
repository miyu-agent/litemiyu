//! 帮手的两头。属于 mcp 层，和 config 并列，在最上面，下面几层都可以用，它们不认识这里。
//!
//! - **命令那一头**（[`cli`]）：`mi tool` 遇到归这里的名字，换成这个程序来运行。读配置（[`conf`]）和工具的目录（[`book`]）、认参数（[`args`]）、印结果
//!   （[`show`]），要用到服务时从会话的门要来通往另一头的连接。
//! - **帮手那一头**（[`aide`]）：由核心起，跟着它运行。起服务、握手、转交调用（[`serve`]，网址的经 [`net`]），服务留着，两次调用之间的状态就留着。
//!
//! - **给人用的**（[`login`]）：`mi mcp` 换成的，登录网址的服务。规范里的几步在 [`oauth`]，文案在 [`say`]。不经过帮手。帮手要续登录时另起一份去办，见 [`renew`]。
//!
//! 前两头之间一行一句 JSON。连上了，帮手先说自己是哪一版（`{"version":"…"}`），命令说要什么（`{"server":"…"}` 是要工具的目录，多一个 `tool`、`args` 是调用），
//! 帮手答一句就断开：`{"book":…}`、`{"result":…}`（服务交来的原文）、`{"code":…,"message":"…"}`（服务报的错）、`{"said":"…"}`（没有办成，写好的一句）；服务重新起过的，前面多一格 `note`，是给模型看的一句。
use crate::base::split::lean;
mod aide;
mod args;
mod book;
mod cli;
mod conf;
mod login;
mod net;
mod oauth;
mod renew;
#[allow(dead_code)] // 主程序那几样取法，这里只用到两种
mod say;
mod serve;
mod show;

use std::path::{Path, PathBuf};

/// 看门的那一份本程序的参数，不给人用。
#[cfg_attr(test, allow(dead_code))]
pub const GUARD: &core::ffi::CStr = c"--guard";
/// 一行最多多少字节：服务交来的、命令交来的都是。
const LINE: usize = 64 << 20;

/// 没有参数的是核心起的帮手，头一个词是 `mcp` 的是 `mi mcp` 换成的，是 [`renew::WORD`] 的是帮手起来续登录的，别的是 `mi tool` 换成的。交回退出码。
#[cold]
#[cfg_attr(test, allow(dead_code))]
pub fn run(list: &[String]) -> i32 {
    match list {
        [] => aide::run(),
        [first, rest @ ..] if first == "mcp" => login::run(rest),
        [first, rest @ ..] if first == renew::WORD => renew::run(rest),
        _ => cli::run(list),
    }
}

/// 会话的目录是 `dir` 的，数据目录（`…/data/sessions/<编号>` 往上三层）里的 `sub`。
#[cold]
fn place(dir: &Path, sub: &str) -> Option<PathBuf> {
    Some(dir.ancestors().nth(3)?.join(sub))
}

/// 会话记着的预设 `worn` 让不让用服务 `name`：没有写的，照名单外的算。
#[lean]
fn lets(worn: &str, name: &str) -> bool {
    use crate::base::json::get;
    let of = #[cold] |path: &[&str]| get(worn, path).map(#[cold] |v| v.0 == "true");
    if get(worn, &["name"]).is_some_and(#[cold] |n| n.0 == "\"bare\"") {
        return false;
    }
    of(&["features", &["mcp-", name].concat()]).or_else(#[cold] || of(&["unlisted"])).unwrap_or(true)
}

/// 外来的字给人、给模型看以前：控制字符去掉，换行、制表符留着，`\r\n` 当一个换行。
#[lean]
fn clean(text: &str) -> String {
    text.chars().filter(#[cold] |&c| matches!(c, '\n' | '\t') || !crate::base::fmt::barred(c)).collect()
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
