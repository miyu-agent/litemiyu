//! `read`、`write`、`edit` 碰文件以前的那一层（2026-11-27 帮手三十九，照 litemiyu 的权限策略 `session/guard.rs` 第 3 条和
//! `basesystem/{read,write,edit}.rs` 的打开法，做法在 [`crate::fs`]）：
//!
//! 1. 模型给的路径换成真实的位置（[`crate::fs::resolve`]）；换不成的照旧程序的权限策略拒：`permissions/unresolvable`。
//! 2. 落在 LiteMiyu 自己的数据目录里的拒（[`crate::fs::forbidden`]）：`permissions/forbidden`。这两句给人看的是
//!    `core/permissions/…`，算被拒（[`super::guard::unrun`]），同旧程序 `Verdict::Deny`。
//! 3. 打开照换出来的位置，路上一层链接都不跟（[`crate::fs::open_file`]、[`crate::fs::replace`]）。目录、FIFO、设备这些不当
//!    文件读写，照旧程序那几句说。
//!
//! 给模型看的路径：出错的几句里写的是模型给的原样（`path`，同旧程序）；成了的那一句照 [`super::common::Shown`] 写。
//!
//! 记忆的目录 `MEMORY.md`（[`index_lock`]，2026-11-27 帮手四十一照旧程序 `common/index_lock.rs` 搬）：`write`、`edit` 写它时拿
//! 记忆文件夹里 `.MEMORY.md.lock` 的排他 `flock`，锁里读、改、写当成一步。

use std::path::{Path, PathBuf};

use super::{Done, failed, said, say};

/// 换好的位置：`path` 是照工作目录接上的（`~` 换成了家目录），结果里写路径照它（[`super::shown`]）；`real` 是真实的位置，
/// 打开、写照它。
pub(super) struct Place {
    /// 测试里核对；结果里的路径另照 [`super::common::Shown`] 写。
    #[cfg_attr(not(test), allow(dead_code))]
    pub path: PathBuf,
    pub real: PathBuf,
}

/// 照工作目录 `cwd` 换模型给的 `given`，查过不是自己的数据目录（要写的 `write` 是真）。拒了的交回给模型的那一句。`memory` 是假的
/// （预设关了记忆，2026-11-30）：记忆的文件夹同数据目录里别的地方一样拒。
pub(super) fn place(cwd: &Path, given: &str, write: bool, memory: bool) -> Result<Place, Done> {
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from);
    let own = match memory {
        true => crate::fs::Own::from_env(),
        false => crate::fs::Own::from_env().without_memory(),
    };
    place_in(cwd, home, &own, given, write)
}

/// 同 [`place`]，家目录、自己的几处由调的一方给（测试里不改环境变量）。
fn place_in(
    cwd: &Path,
    home: Option<PathBuf>,
    own: &crate::fs::Own,
    given: &str,
    write: bool,
) -> Result<Place, Done> {
    let real =
        crate::fs::resolve(cwd, home.as_deref(), given).map_err(|e| unresolvable(given, &e))?;
    if crate::fs::forbidden(own, &real, write) {
        return Err(forbidden(given));
    }
    if own_environ(&real) {
        return Err(environ(given));
    }
    let path = match crate::fs::tilde(given) {
        Some(rest) => home.map_or_else(|| cwd.join(given), |h| h.join(rest)),
        None => cwd.join(given),
    };
    Ok(Place { path, real })
}

fn forbidden(path: &str) -> Done {
    let template = include_str!("../../../../resources/core/permissions/forbidden.txt");
    failed(
        say(template, &[("path", path)]),
        said("core/permissions/forbidden", &[("path", path.to_owned())]),
    )
}

/// 真实的位置是这个进程自己的环境变量（2026-11-28 帮手八十四，丙 2：API key 在里面）：`/proc/<自己>/environ`、
/// `/proc/<自己>/task/<线程>/environ`，`<自己>` 也可以是这个进程的哪一个线程（`/proc/self`、`/proc/thread-self` 换成真实的位置
/// 就是这几种；经链接、`..` 绕过去的换出来也是）。别的进程的不拦：同一个用户的命令读得到父进程的那一份（`cat /proc/$PPID/environ`），
/// 这里不是安全边界，只挡住随手一读。
fn own_environ(real: &Path) -> bool {
    let Ok(rest) = real.strip_prefix("/proc") else {
        return false;
    };
    let parts: Vec<&std::ffi::OsStr> = rest.iter().collect();
    let ours = |n: &std::ffi::OsStr| {
        n.to_str()
            .and_then(|n| n.parse::<u32>().ok())
            .is_some_and(|n| {
                n == std::process::id() || Path::new("/proc/self/task").join(n.to_string()).exists()
            })
    };
    match parts.as_slice() {
        [pid, last] => last.to_str() == Some("environ") && ours(pid),
        [pid, task, _, last] => {
            task.to_str() == Some("task") && last.to_str() == Some("environ") && ours(pid)
        }
        _ => false,
    }
}

fn environ(path: &str) -> Done {
    let template = include_str!("../../../../resources/core/permissions/environ.txt");
    failed(
        say(template, &[("path", path)]),
        said("core/permissions/environ", &[("path", path.to_owned())]),
    )
}

fn unresolvable(path: &str, error: &crate::fs::ResolveError) -> Done {
    let template = include_str!("../../../../resources/core/permissions/unresolvable.txt");
    let reason = error.to_string();
    failed(
        say(template, &[("path", path), ("reason", &reason)]),
        said(
            "core/permissions/unresolvable",
            &[("path", path.to_owned()), ("reason", reason)],
        ),
    )
}

/// 要写、要改的 `path` 是个目录（旧程序 `common.directory`）。
pub(super) fn directory(path: &str) -> Done {
    failed(
        say(text!("common/directory.txt"), &[("path", path)]),
        said("common/directory", &[]),
    )
}

/// 要写、要改的 `path` 不是普通文件：FIFO、设备这类（旧程序 `common.not_regular`）。
pub(super) fn not_regular(path: &str) -> Done {
    failed(
        say(text!("common/not-a-regular-file.txt"), &[("path", path)]),
        said("common/not-a-regular-file", &[]),
    )
}

/// 要读的 `path` 不是普通文件、也不是目录（旧程序 `read` 的 `not_a_file`）。
pub(super) fn not_a_file(path: &str) -> Done {
    failed(
        say(text!("read/not-a-file.txt"), &[("path", path)]),
        said("read/not-a-file", &[("path", path.to_owned())]),
    )
}

/// 一份已经在了的文件整份的内容（旧程序 `common::contents`）：照 [`crate::fs::open_file`] 开，没有的是 `None`。
pub(super) fn contents(real: &Path) -> Result<Option<Vec<u8>>, crate::fs::OpenError> {
    use std::io::Read;
    let mut file = match crate::fs::open_file(real) {
        Ok(file) => file,
        Err(crate::fs::OpenError::NotFound) => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(crate::fs::OpenError::Io)?;
    Ok(Some(bytes))
}

/// 真实位置 `real` 是记忆的目录（`<数据目录>/memory/MEMORY.md`）的：拿上锁交回（放下就解开），等别的窗口写完；别的文件、锁文件
/// 开不了的交回 `None`（照常写，只是少了几个窗口之间的这一道）。`edit` 拿着锁的不核对「读过以后变了」（锁里照这时的内容找）。
pub(super) fn index_lock(real: &Path) -> Option<std::fs::File> {
    if real.file_name()? != "MEMORY.md" {
        return None;
    }
    let paths = crate::setup::Paths::from_env().ok()?;
    let folder = std::fs::canonicalize(paths.data.join("memory")).ok()?;
    if real.parent()? != folder {
        return None;
    }
    let file = crate::private::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join(".MEMORY.md.lock"))
        .ok()?;
    rustix::fs::flock(&file, rustix::fs::FlockOperation::LockExclusive).ok()?;
    Some(file)
}

#[cfg(test)]
mod tests;
