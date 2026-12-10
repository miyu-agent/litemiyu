//! 本机套接字放在哪（SK-1，2026-12-07）：窗口之间的门铃（[`super::bell`]）和 shell 集成留下来的进程（`lm2-ui` 的
//! `shellhook/spot.rs`）共用这一套，不各写一份。
//!
//! - 地址最长多少（[`MAX_PATH`]）：Linux、Android 的 `sun_path` 是 108 字节、macOS 和 BSD 是 104 字节，都含结尾的 0。超过的不绑，
//!   换下一处。
//! - 名字（[`hex`]）：照一串字节算的 FNV-1a 64 位，写成 16 位十六进制，长度固定，不跟着进程号、随机数变。
//! - 运行时目录（[`runtime`]）：`$XDG_RUNTIME_DIR`，要是绝对路径、属主是自己、别人没有任何权限（照它指的查）。
//! - 自己的目录（[`folder`]）：`<底>/litemiyu-<uid>`，底是 `/tmp` 这类大家都能写的目录，所以要防人事先放好东西：没有就照 0700
//!   建；建了的、本来有的都照不跟链接的打开（`O_NOFOLLOW`）拿到那个目录本身，再看它的属主是自己、别人没有任何权限，不对就不用
//!   （[`Refused`] 说为什么）。只有最后一层不跟链接：macOS 的 `/tmp` 本身是 `/private/tmp` 的链接，照常走得进去。`/tmp` 带粘滞
//!   位，核对过的目录别人改不了名、删不掉，里面的东西只有自己建得了。

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;

/// 套接字地址最长多少字节（不含结尾的 0）：Linux、Android 的 `sun_path` 是 108 字节。
#[cfg(any(target_os = "linux", target_os = "android"))]
pub const MAX_PATH: usize = 107;
/// 套接字地址最长多少字节（不含结尾的 0）：macOS、BSD 的 `sun_path` 是 104 字节。
#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub const MAX_PATH: usize = 103;

/// 自己的目录用不了的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// 没有（不建的时候）、建不了、打不开。
    Missing,
    /// 是符号链接（有人事先放的）。
    Link,
    /// 不是目录。
    NotDir,
    /// 属主不是自己。
    Owner,
    /// 别人有权限（组或者其他人能读、写、进）。
    Open,
}

/// 现在的有效用户号。
pub fn euid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// `bytes` 的 FNV-1a 64 位，写成 16 位小写十六进制。
pub fn hex(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// 地址放得下（[`MAX_PATH`]）。
pub fn fits(path: &Path) -> bool {
    path.as_os_str().len() <= MAX_PATH
}

/// 这个目录只有自己能进：是目录、属主是 `uid`、组和别人没有任何权限。
pub fn private(meta: &fs::Metadata, uid: u32) -> bool {
    judge(meta.is_dir(), meta.uid(), meta.mode(), uid).is_ok()
}

/// 照是不是目录、属主、权限位定用不用得了。
fn judge(dir: bool, owner: u32, mode: u32, uid: u32) -> Result<(), Refused> {
    if !dir {
        return Err(Refused::NotDir);
    }
    if owner != uid {
        return Err(Refused::Owner);
    }
    if mode & 0o077 != 0 {
        return Err(Refused::Open);
    }
    Ok(())
}

/// 合用的运行时目录：`$XDG_RUNTIME_DIR` 是绝对路径、照它指的查是只有自己能进的目录（同旧程序 `store/paths.rs`）。
pub fn runtime(uid: u32) -> Option<PathBuf> {
    let run = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty())?);
    (run.is_absolute() && fs::metadata(&run).is_ok_and(|m| private(&m, uid))).then_some(run)
}

/// `base` 下自己的目录 `litemiyu-<uid>`：`create` 的没有就照 0700 建；照不跟链接的打开核对（见模块说明），用不了的说为什么。
///
/// # Errors
///
/// 用不了的原因（[`Refused`]）。
pub fn folder(base: &Path, uid: u32, create: bool) -> Result<PathBuf, Refused> {
    let folder = base.join(format!("litemiyu-{uid}"));
    if create {
        match crate::private::dir(&folder) {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                return Err(Refused::Missing);
            }
            _ => {}
        }
    }
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = match rustix::fs::open(&folder, flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::LOOP) => return Err(Refused::Link),
        // 最后一层是链接、又要求是目录的，有的系统报「不是目录」：照 `lstat` 分清是哪一种。
        Err(Errno::NOTDIR) => {
            return Err(match fs::symlink_metadata(&folder) {
                Ok(meta) if meta.file_type().is_symlink() => Refused::Link,
                _ => Refused::NotDir,
            });
        }
        Err(_) => return Err(Refused::Missing),
    };
    let stat = rustix::fs::fstat(&fd).map_err(|_| Refused::Missing)?;
    let dir = rustix::fs::FileType::from_raw_mode(stat.st_mode) == rustix::fs::FileType::Directory;
    #[allow(clippy::useless_conversion, reason = "各系统 `st_mode` 的宽度不一样")]
    let mode = u32::from(stat.st_mode);
    judge(dir, stat.st_uid, mode, uid)?;
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::{MAX_PATH, Refused, euid, folder, hex, judge};
    use std::os::unix::fs::PermissionsExt;

    /// 一个测试自己的空目录（临时目录下），名字带中文和表情。
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("spot-{}-{name}-中文😀", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建得了");
        dir
    }

    #[test]
    fn names_have_a_fixed_length_and_follow_the_bytes() {
        let short = hex(b"1-1");
        let long = hex(b"4194304-3276732767");
        assert_eq!((short.len(), long.len()), (16, 16));
        assert_eq!(hex(b"1-1"), short, "同一串算出来的一样");
        assert_ne!(short, long);
    }

    #[test]
    fn the_address_limit_is_the_systems_own() {
        if cfg!(any(target_os = "linux", target_os = "android")) {
            assert_eq!(MAX_PATH, 107, "108 字节含结尾的 0");
        } else {
            assert_eq!(MAX_PATH, 103, "104 字节含结尾的 0");
        }
    }

    #[test]
    fn its_own_folder_is_made_private_and_used_again() {
        let base = scratch("made");
        let uid = euid();
        let made = folder(&base, uid, true).expect("建了能用");
        let mode = std::fs::metadata(&made).expect("在").permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        assert_eq!(folder(&base, uid, true), Ok(made.clone()), "本来有的照样用");
        assert_eq!(folder(&base, uid, false), Ok(made));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_missing_folder_is_not_made_when_only_looking() {
        let base = scratch("missing");
        assert_eq!(folder(&base, euid(), false), Err(Refused::Missing));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_link_put_there_beforehand_is_refused() {
        let base = scratch("link");
        let elsewhere = base.join("别处");
        std::fs::create_dir(&elsewhere).expect("建得了");
        std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o700))
            .expect("改得了");
        let uid = euid();
        std::os::unix::fs::symlink(&elsewhere, base.join(format!("litemiyu-{uid}")))
            .expect("链得了");
        assert_eq!(
            folder(&base, uid, true),
            Err(Refused::Link),
            "链接指着的目录再合用也不用"
        );
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_folder_open_to_others_or_not_a_folder_is_refused() {
        let base = scratch("open");
        let uid = euid();
        let place = base.join(format!("litemiyu-{uid}"));
        std::fs::create_dir(&place).expect("建得了");
        std::fs::set_permissions(&place, std::fs::Permissions::from_mode(0o755)).expect("改得了");
        assert_eq!(folder(&base, uid, true), Err(Refused::Open));
        std::fs::remove_dir(&place).expect("删得了");
        std::fs::write(&place, "").expect("写得进");
        assert_eq!(folder(&base, uid, true), Err(Refused::NotDir));
        let _ = std::fs::remove_dir_all(base);
    }

    /// 属主不是自己的造不出来（要别的用户），照判的那一步测。
    #[test]
    fn a_folder_owned_by_someone_else_is_refused() {
        assert_eq!(judge(true, 4242, 0o700, 1000), Err(Refused::Owner));
        assert_eq!(judge(true, 1000, 0o700, 1000), Ok(()));
        assert_eq!(judge(true, 1000, 0o750, 1000), Err(Refused::Open));
    }
}
