//! 32 位的 Android 上看文件的类型和权限，不经 `rustix` 的 stat 一族，改经标准库（AD-11）。
//!
//! `rustix` 在 32 位的 Linux 内核上做 `fstat`、`statat` 时，为了 2038 年以后的时间先调 `statx`；bionic 里没有 `statx` 这个
//! 符号（API 30 起才有）时，它直接发原始的系统调用。Android 8～10 对应用进程的系统调用过滤不放行 `statx`，进程当场被
//! `SIGSYS` 杀掉，不是交回 `ENOSYS`，没法试了再退（2026-12-03 实测：x86 的核心在 API 28、29 的模拟器上，应用里一用文件工具
//! 就被杀，`seccomp prevented call to disallowed x86 system call 383`）。
//!
//! 标准库在 Android 上看描述符走 bionic 的 `fstat`（32 位上是 `fstat64`，老调用，过滤放行）。按目录加名字看的，先相对目录用
//! `O_PATH` 打开那一项（不要求能读，也不会卡在没人写的 FIFO 上），再看打开的描述符。文件工具只用类型和权限位，用不到时间，
//! 2038 年的问题碰不到这里。

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;

use rustix::fs::{AtFlags, FileType, Mode, OFlags, RawMode};
use rustix::io::Errno;

/// 打开了的描述符是什么（替 `rustix::fs::fstat` 后取类型）。描述符复制一份交给标准库看，看完关掉，原来的不动。
pub(super) fn kind(fd: &OwnedFd) -> io::Result<FileType> {
    let meta = File::from(fd.try_clone()?).metadata()?;
    Ok(FileType::from_raw_mode(meta.mode()))
}

/// 替 `rustix::fs::statat` 用的结果：文件工具只用得到权限位和类型。
pub(super) struct Stat {
    pub(super) st_mode: RawMode,
}

/// 目录 `dir` 里的 `name` 的类型和权限位，同 `rustix::fs::statat`：`flags` 是空的跟着链接看指到的东西，带
/// `SYMLINK_NOFOLLOW` 的看链接本身（`O_PATH` 带 `O_NOFOLLOW` 开出来的就是链接本身）。别的标记这里用不到，报 `EINVAL`，
/// 不悄悄当成没给。
pub(super) fn statat(dir: &OwnedFd, name: &OsStr, flags: AtFlags) -> rustix::io::Result<Stat> {
    let mut open = OFlags::PATH | OFlags::CLOEXEC;
    if flags.contains(AtFlags::SYMLINK_NOFOLLOW) {
        open |= OFlags::NOFOLLOW;
    }
    if !(flags - AtFlags::SYMLINK_NOFOLLOW).is_empty() {
        return Err(Errno::INVAL);
    }
    let fd = rustix::fs::openat(dir, name, open, Mode::empty())?;
    let meta = File::from(fd)
        .metadata()
        .map_err(|error| Errno::from_io_error(&error).unwrap_or(Errno::IO))?;
    Ok(Stat {
        st_mode: meta.mode(),
    })
}

#[cfg(test)]
mod tests;
