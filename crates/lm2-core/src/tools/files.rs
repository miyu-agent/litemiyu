//! `read`、`write`、`edit` 碰文件以前的那一层（2026-11-27 帮手三十九，照 litemiyu 的权限策略 `session/guard.rs` 第 3 条和
//! `basesystem/{read,write,edit}.rs` 的打开法，做法在 [`crate::fs`]）：
//!
//! 1. 模型给的路径换成真实的位置（[`crate::fs::resolve`]）；换不成的照旧程序的权限策略拒：`permissions/unresolvable`。
//!    这一句给人看的是 `core/permissions/unresolvable`，算被拒（[`super::guard::unrun`]），同旧程序 `Verdict::Deny`。
//! 2. 别的位置都不拦（OP-1，2026-12-17 项目主人：「可以碰啊，为什么不能碰。允许。」）：LiteMiyu 自己的数据、配置、缓存目录，
//!    这个进程自己的环境变量（`/proc/self/environ`；`shell` 里 `cat /proc/$PPID/environ` 本来就读得到，原来那一道不是安全边界），
//!    都照普通文件读写。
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

/// 照工作目录 `cwd` 换模型给的 `given`。换不成的交回给模型的那一句。
pub(super) fn place(cwd: &Path, given: &str) -> Result<Place, Done> {
    place_in(cwd, home(), given)
}

/// 家目录（`~` 照它换）。
fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// 照工作目录接上模型给的路径（`~` 换成家目录，没有家目录的照原样接），不换真实的位置。
fn joined(cwd: &Path, home: Option<&Path>, given: &str) -> PathBuf {
    match crate::fs::tilde(given) {
        Some(rest) => home.map_or_else(|| cwd.join(given), |h| h.join(rest)),
        None => cwd.join(given),
    }
}

/// `given` 的最后一段是一个链接时，链接自己的位置：上级目录换成真实的位置，最后一段不跟（`apply_patch` 删的是链接本身，照
/// Codex，2026-12-14 CT-3d）。最后一段不是链接的是 `None`，照 [`place`] 办。
pub(super) fn link_place(cwd: &Path, given: &str) -> Result<Option<PathBuf>, Done> {
    link_place_in(cwd, home().as_deref(), given)
}

/// 同 [`link_place`]，家目录由调的一方给。
fn link_place_in(cwd: &Path, home: Option<&Path>, given: &str) -> Result<Option<PathBuf>, Done> {
    let path = joined(cwd, home, given);
    let link = std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink());
    // 以 `..` 结尾的没有最后一段的名字；以 `/`、`/.` 结尾的照上面跟着链接看，不是链接。
    let (true, Some(dir), Some(name)) = (link, path.parent(), path.file_name()) else {
        return Ok(None);
    };
    let real = crate::fs::real_path(dir)
        .map_err(|e| unresolvable(given, &e))?
        .join(name);
    Ok(Some(real))
}

/// 同 [`place`]，家目录由调的一方给（测试里不改环境变量）。
fn place_in(cwd: &Path, home: Option<PathBuf>, given: &str) -> Result<Place, Done> {
    let real =
        crate::fs::resolve(cwd, home.as_deref(), given).map_err(|e| unresolvable(given, &e))?;
    let path = joined(cwd, home.as_deref(), given);
    Ok(Place { path, real })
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

/// 真实位置 `real` 是记忆的目录（`<数据目录>/memory/MEMORY.md`，或者项目记忆的 `<数据目录>/projects/<键>/memory/MEMORY.md`）的：拿上锁交回（放下就解开），等别的窗口写完；别的文件、锁文件
/// 开不了的交回 `None`（照常写，只是少了几个窗口之间的这一道）。`edit` 拿着锁的不核对「读过以后变了」（锁里照这时的内容找）。
pub(super) fn index_lock(real: &Path) -> Option<std::fs::File> {
    if real.file_name()? != "MEMORY.md" {
        return None;
    }
    let paths = crate::setup::Paths::from_env().ok()?;
    let folder = real.parent()?;
    let global = std::fs::canonicalize(paths.data.join("memory")).ok();
    // 项目记忆的目录（PM-1）：`<数据目录>/projects/<键>/memory/MEMORY.md`；文件夹还没建的（头一次写）没有锁。
    let project = || {
        folder.file_name() == Some(std::ffi::OsStr::new("memory"))
            && folder.parent().and_then(Path::parent).is_some_and(|up| {
                std::fs::canonicalize(paths.data.join("projects")).is_ok_and(|p| p == up)
            })
    };
    if global.as_deref() != Some(folder) && !project() {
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
