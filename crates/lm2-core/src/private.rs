//! LiteMiyu 自己建的目录、文件只给自己（2026-11-28 帮手八十四，审计清单丙 1，照旧版 `lm-engine/src/store/durable.rs` 的
//! `make_one`、`store/journal.rs`）：新建的目录 0700（路上缺的每一层都是），新建的文件 0600，建的时候就是这几位（再照 umask 收，
//! umask 只会收得更紧）。会话日志是全部对话的原文，命令的输出、崩溃记录、输入历史里也可能有人的字和 key：照系统默认建成
//! 0755、0644 的，在家目录对别人开着的机器上（Debian 12 及更早的默认、很多服务器）同一台机器上的别的用户都读得到。
//!
//! 这一步以前建的（0755 的数据目录、0644 的日志）不一个个改：数据目录那一层收紧到 0700（[`tighten`]，开会话、列会话、建会话时
//! 顺手看一眼），里面的谁都进不来了。配置这类人自己建、自己改的文件只管新建的那一次（0600），已经有的照原样（`conf.rs` 的
//! `Mode::Keep`）。

use std::fs::{DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

/// 目录的权限位。
pub const DIR: u32 = 0o700;
/// 文件的权限位。
pub const FILE: u32 = 0o600;

/// 同 `fs::create_dir_all`：缺的每一层照 [`DIR`] 建，已经有的不动。
///
/// # Errors
///
/// 建不了（该是目录的地方是个文件、没有权限）。
pub fn dirs(dir: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(DIR).create(dir)
}

/// 只建这一层（上一层要已经有）：同 `fs::create_dir`，已经有了的报 `AlreadyExists`。
///
/// # Errors
///
/// 同 `fs::create_dir`。
pub fn dir(dir: &Path) -> io::Result<()> {
    DirBuilder::new().mode(DIR).create(dir)
}

/// 打开文件的选项：新建的照 [`FILE`]（已经有的文件不改它的权限位）。读、写、建、截照调的一方再设。
pub fn options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.mode(FILE);
    options
}

/// 同 `File::create`（写、没有的建、有的截空），新建的照 [`FILE`]。
///
/// # Errors
///
/// 同 `File::create`。
pub fn create(path: &Path) -> io::Result<File> {
    options().write(true).create(true).truncate(true).open(path)
}

/// 同 `fs::write`，新建的照 [`FILE`]。
///
/// # Errors
///
/// 同 `fs::write`。
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    create(path)?.write_all(bytes)
}

/// 已经有的目录 `dir` 对组、别人开着的收紧到 [`DIR`]（这一步以前照 umask 建的数据目录）。没有、不是自己的、改不了的不管：
/// 只是少挡一层。
pub fn tighten(dir: &Path) {
    if let Ok(meta) = std::fs::metadata(dir)
        && meta.is_dir()
        && meta.permissions().mode() & 0o077 != 0
        && std::fs::set_permissions(dir, std::fs::Permissions::from_mode(DIR)).is_err()
    {}
}

/// 打开着的文件 `file` 对组、别人开着的去掉那几位（这一步以前照 umask 建的、之后一直接着追加的记录，例如 `crash.log`）。改不了的
/// 不管。
pub fn tighten_file(file: &File) {
    if let Ok(meta) = file.metadata()
        && meta.permissions().mode() & 0o077 != 0
        && file
            .set_permissions(std::fs::Permissions::from_mode(
                meta.permissions().mode() & 0o7700,
            ))
            .is_err()
    {}
}

#[cfg(test)]
mod tests;
