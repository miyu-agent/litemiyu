//! 每个终端各一个会话（坑 P11、P12）：这个终端说过话的会话记在状态目录的 `shellhook/<终端的记号>` 里，一行，会话编号。
//! 只打开终端不记，说了话才记。
//!
//! 终端的记号是脚本起来时定的（`<shell 的进程号>-<随机数>`，`resources/shellhook/hook.*`）：只照进程号认的话，进程号被以后的
//! shell 重用时会接上别人的会话。shell 退出了的那几份在下一次说话时顺手清掉。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use lm2_core::setup::Paths;

/// 一个终端的那一份记录。
#[derive(Debug)]
pub struct Terminal {
    path: PathBuf,
}

impl Terminal {
    /// 记号是 `token` 的终端。记号只许字母、数字、`-`（它要当文件名）；不是的、空的认不出。
    #[optimize(size)]
    pub fn of(paths: &Paths, token: &str) -> Option<Terminal> {
        let plain = !token.is_empty()
            && token.len() <= 64
            && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        plain.then(|| Terminal {
            path: dir(paths).join(token),
        })
    }

    /// 这个终端的会话：记着、会话的目录还在的才算（删掉了的照没说过话）。
    #[optimize(size)]
    pub fn session(&self, paths: &Paths) -> Option<String> {
        let text = fs::read_to_string(&self.path).ok()?;
        let id = text.trim();
        let dir = lm2_core::store::root(&paths.data).join(id);
        (crate::session_id::looks_like_session(id) && dir.is_dir()).then(|| id.to_string())
    }

    /// 记下这个终端的会话是 `id`。
    ///
    /// # Errors
    ///
    /// 写不进。
    #[optimize(size)]
    pub fn remember(&self, id: &str) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            lm2_core::private::dirs(dir)?;
        }
        lm2_core::private::write(&self.path, format!("{id}\n").as_bytes())
    }

    /// `Ctrl+V` 贴进这个终端命令行的块记在哪（SP-1，`paste.rs`）。名字开头也是 shell 的进程号，shell 退出了的一样被清掉（[`sweep`]）。
    #[optimize(size)]
    pub fn pasted(&self) -> PathBuf {
        let mut name = self.path.clone().into_os_string();
        name.push(".pasted");
        PathBuf::from(name)
    }

    /// 「有要印的」那个标记在哪：留着的进程在没有前台接着的时候有了新的东西（后台任务结束了、被叫醒开了一轮、在等
    /// 确认）就放上它、给 shell 发信号；脚本跑 `shellhook report` 时先看它在不在。名字开头也是 shell 的进程号，shell 退出
    /// 了的一样被清掉。
    #[optimize(size)]
    pub fn pending(&self) -> PathBuf {
        let mut name = self.path.file_name().unwrap_or_default().to_os_string();
        name.push(".pending");
        self.path.with_file_name(name)
    }

    /// 这个终端放不下套接字、留不下进程的那一句说过没有（SK-1：每个终端只说一次）：没说过的放上标记、交回真。标记名字开头
    /// 也是 shell 的进程号，shell 退出了的一样被清掉；放不上的照没说过（下一句再试）。
    #[optimize(size)]
    pub fn first_unkept(&self) -> bool {
        let mut name = self.path.file_name().unwrap_or_default().to_os_string();
        name.push(".unkept");
        let marker = self.path.with_file_name(name);
        if let Some(dir) = marker.parent()
            && lm2_core::private::dirs(dir).is_err()
        {
            return true;
        }
        lm2_core::private::options()
            .write(true)
            .create_new(true)
            .open(&marker)
            .is_ok()
    }

    /// 这个终端没有会话了（`/new`）：下一句新开。本来就没记的不算错。
    ///
    /// # Errors
    ///
    /// 删不掉。
    #[optimize(size)]
    pub fn forget(&self) -> io::Result<()> {
        match fs::remove_file(&self.path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// 这个终端留下来的进程的套接字放在哪（`wire.rs`：同一个终端再说一句、印回报时先连它）。放在只有自己进得去的目录里
/// （`spot.rs` 的三处）；`create` 的没有那个目录就建。记号不合规矩、三处都不合用的是 `None`：那样的终端不留下来。
#[optimize(size)]
pub fn socket(paths: &Paths, token: &str, create: bool) -> Option<PathBuf> {
    socket_or_why(paths, token, create).ok().flatten()
}

/// 同 [`socket`]，三处都不合用的交回为什么（[`super::spot::Missed`]，好跟人说）；记号不合规矩的是 `Ok(None)`。
///
/// # Errors
///
/// 三处都不合用。
#[optimize(size)]
pub fn socket_or_why(
    paths: &Paths,
    token: &str,
    create: bool,
) -> Result<Option<PathBuf>, super::spot::Missed> {
    if Terminal::of(paths, token).is_none() {
        return Ok(None);
    }
    super::spot::private_spot(&name(token), create).map(Some)
}

/// 套接字的名字（SK-1）：照记号算的 16 位十六进制（`shellhook-<16 位>`），长度固定，不跟着进程号、随机数变；同一个终端的前台、
/// 留下来的进程照同一个记号算出一样的。两个终端的记号算出同一个名字的机会是 2⁻⁶⁴ 量级；真撞上了，后起的那个进程见地址上已经
/// 有人在听，不抢（`run.rs` 的 `listen`），照「不留」办。
#[optimize(size)]
fn name(token: &str) -> String {
    format!("shellhook-{}", lm2_core::peers::spot::hex(token.as_bytes()))
}

/// 前台找留着的进程时挨着试的地址（不建目录）：先是现在的名字（[`name`]），再是升级以前的名字 `shellhook-<记号>`——升级时开着的
/// 终端里，旧版留下来的进程还在旧名字上听，新版的前台照旧连得上它（不然会另起一个进程去开同一个会话）。记号不合规矩的是空的。
#[optimize(size)]
pub fn sockets(paths: &Paths, token: &str) -> Vec<PathBuf> {
    if Terminal::of(paths, token).is_none() {
        return Vec::new();
    }
    let mut out = super::spot::spots(&name(token));
    out.extend(super::spot::spots(&format!("shellhook-{token}")));
    out
}

/// 记录都在哪。
#[optimize(size)]
fn dir(paths: &Paths) -> PathBuf {
    paths.state.join("shellhook")
}

/// 清掉 shell 已经退出的那几份记录（文件名开头是 shell 的进程号），连同它们留下的套接字文件（拿着会话的进程平常退出时自己删，
/// 崩了、被强行结束的来不及删，文件就一直留在运行时目录里；2026-11-23 看到：崩过两次，留下两个）。套接字的名字是照记号算的
/// （SK-1），照记录里的记号找回来删：现在的名字、升级以前的名字都删（[`sockets`]）。读不了目录的不清。
#[optimize(size)]
pub fn sweep(paths: &Paths) {
    let Ok(entries) = fs::read_dir(dir(paths)) else {
        return;
    };
    for entry in entries.flatten() {
        if !gone(&entry.path()) {
            continue;
        }
        let name = entry.file_name();
        if let Some(token) = name.to_str().filter(|name| !name.contains('.')) {
            for socket in sockets(paths, token) {
                drop(fs::remove_file(socket));
            }
        }
        drop(fs::remove_file(entry.path()));
    }
}

/// 这份记录的 shell 不在了：文件名认不出进程号的也算（不是这里写的样子）。
#[optimize(size)]
fn gone(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(dead)
        .unwrap_or(true)
}

/// 记号 `token`（开头是 shell 的进程号）的那个 shell 不在了没有；认不出进程号的是 `None`。
#[optimize(size)]
fn dead(token: &str) -> Option<bool> {
    let pid = token
        .split('-')
        .next()
        .and_then(|pid| pid.parse::<i32>().ok())
        .and_then(rustix::process::Pid::from_raw)?;
    // 没有这个进程（`ESRCH`）才算不在；没权限发信号的（别人的进程）是在。
    Some(rustix::process::test_kill_process(pid) == Err(rustix::io::Errno::SRCH))
}

#[cfg(test)]
mod tests {
    use super::name;

    /// SK-1：套接字的名字长度固定，不跟着记号（进程号、随机数）的长短变；同一个记号算出来一样，不同的不一样。
    #[test]
    fn the_socket_name_has_a_fixed_length() {
        let short = name("1-1");
        let long = name("4194304-3276732767");
        assert_eq!(short.len(), "shellhook-".len() + 16);
        assert_eq!(long.len(), short.len());
        assert_eq!(name("4194304-3276732767"), long);
        assert_ne!(short, long);
    }
}
