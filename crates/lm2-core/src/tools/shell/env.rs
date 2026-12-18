//! 命令拿得到的环境变量（照旧程序 `basesystem/shell/env.rs` 搬，阶段 3 的 P14 接上）：主程序的环境整份继承，只去掉名字像密钥的
//! （例如从终端带来的 `DEEPSEEK_API_KEY`）和 LiteMiyu 自己的 `LITEMIYU_*`（应急模式的 key、地址都在这里面；`LITEMIYU_TOOL_PATH`
//! 照传，CT-27）；另外设上几个，
//! 输出是给模型看的：不翻页、不上色，git 要密码时直接失败。
//!
//! 配置里引用到的环境变量（`key = { env = "DEEPSEEK" }` 这类，名字里不一定有 KEY，[`crate::named_env`]）也去掉（2026-11-28 帮手
//! 八十四，丙 2）。
//!
//! 这里只防不小心带出去，不是安全边界：同一个系统用户的命令读得到主程序的 `/proc/<pid>/environ`（`cat /proc/$PPID/environ`
//! 就有；文件工具读这个进程自己的那一份另外拦着，`tools/files.rs`）。
//!
//! 同旧程序，另外再告诉每条命令 `LITEMIYU_MODEL`、`LITEMIYU_EFFORT`、`LITEMIYU_SESSION_LOG`（这一轮的模型、思考强度、会话
//! 日志的目录）：那几个由 `shell.rs` 的 `told` 照这一轮给，在这里去掉主程序环境里的 `LITEMIYU_*` 以后设上。

use std::ffi::{OsStr, OsString};

#[cfg(test)]
mod tests;

/// 名字里有这几个词的（不分大小写）当密钥，不传：`AWS_ACCESS_KEY_ID`、`GH_TOKEN`、`PGPASSWORD` 都在里面。
const SECRET_WORDS: &[&str] = &["KEY", "SECRET", "TOKEN", "PASSWORD", "PASSWD", "CREDENTIAL"];

/// 名字这样开头的是 LiteMiyu 自己的，不传。
const OURS: &str = "LITEMIYU_";

/// `OURS` 里照样传的：另加 tools 目录的 `LITEMIYU_TOOL_PATH`（CT-27），命令里再起的 LiteMiyu 照同一个值找工具。
const PASSED_OURS: &[&str] = &[crate::tooldir::PATH_VAR];

/// 另外设上的，主程序环境里原来的那一份不要（`TERM=dumb`：有的程序只照终端的种类上色）。
pub(super) const SET: &[(&str, &str)] = &[
    ("GIT_TERMINAL_PROMPT", "0"),
    ("PAGER", "cat"),
    ("GIT_PAGER", "cat"),
    ("NO_COLOR", "1"),
    ("TERM", "dumb"),
];

/// 照 [`passed`] 改 `c` 的环境：去掉不传的、设上另外那几个。不整份清掉再给（`PATH` 照原样不碰）：标准库见到改过 `PATH` 就不用
/// `posix_spawn`、退回 `fork`，每条命令多花一截内核态（2026-11-26 量到拟真剧本 80 轮内核态的指令多 9%）。命令拿到的环境同
/// [`passed`]。
pub(crate) fn apply(
    c: &mut std::process::Command,
    vars: impl IntoIterator<Item = (OsString, OsString)>,
) {
    for (name, _) in vars {
        if !kept(&name) {
            c.env_remove(name);
        }
    }
    c.envs(SET.iter().copied());
}

/// 从主程序的环境 `vars` 里挑出命令拿得到的，再设上另外那几个（旧程序的写法；程序里照它改 `Command` 的是 [`apply`]，测试照它核）。
#[cfg(test)]
pub(crate) fn passed(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    let mut passed: Vec<(OsString, OsString)> =
        vars.into_iter().filter(|(name, _)| kept(name)).collect();
    passed.extend(
        SET.iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value))),
    );
    passed
}

/// `name` 传不传。不是 UTF-8 的名字照能读出来的那部分判。
fn kept(name: &OsStr) -> bool {
    let name = name.to_string_lossy();
    let upper = name.to_ascii_uppercase();
    let set = SET.iter().any(|(set, _)| name == *set);
    let ours = name.starts_with(OURS) && !PASSED_OURS.contains(&&*name);
    !(secret(&upper) || ours || set || crate::named_env::referenced(&name))
}

/// 大写了的名字 `upper` 像不像密钥。
fn secret(upper: &str) -> bool {
    SECRET_WORDS.iter().any(|word| upper.contains(word))
}
