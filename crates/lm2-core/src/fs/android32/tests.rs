//! 32 位的 Android 上替 `rustix` 的 stat 一族看文件（AD-11）：结果和标准库看到的一样。只在 32 位的 Android 上编；编成
//! `i686-linux-android` 的测试程序推进模拟器跑（adb shell 里没有应用的系统调用过滤，过滤的那一面要在应用里验）。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use super::*;

/// 临时目录里放好：`文件夹/`、`笔记😀.txt`（0640）、指向它的链接、指向不存在的东西的链接。
fn scratch() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lm2-android32-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("文件夹")).unwrap();
    fs::write(dir.join("笔记😀.txt"), "第一行\n内容😀").unwrap();
    fs::set_permissions(dir.join("笔记😀.txt"), fs::Permissions::from_mode(0o640)).unwrap();
    std::os::unix::fs::symlink(dir.join("笔记😀.txt"), dir.join("链接")).unwrap();
    std::os::unix::fs::symlink(dir.join("没有这个"), dir.join("断了的链接")).unwrap();
    dir
}

fn open_path(dir: &OwnedFd, name: &str, follow: bool) -> OwnedFd {
    let flags = if follow {
        OFlags::PATH | OFlags::CLOEXEC
    } else {
        OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC
    };
    rustix::fs::openat(dir, name, flags, Mode::empty()).unwrap()
}

#[test]
fn kind_tells_a_directory_a_file_and_a_link_and_leaves_the_descriptor_open() {
    let path = scratch();
    let dir = rustix::fs::open(
        &path,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .unwrap();
    let seen = [
        kind(&dir).unwrap(),
        kind(&open_path(&dir, "文件夹", false)).unwrap(),
        kind(&open_path(&dir, "笔记😀.txt", false)).unwrap(),
        kind(&open_path(&dir, "链接", false)).unwrap(),
        kind(&open_path(&dir, "链接", true)).unwrap(),
    ];
    // 看完以后原来的描述符还能用：相对它照样打得开。
    let again = rustix::fs::openat(
        &dir,
        "笔记😀.txt",
        OFlags::RDONLY | OFlags::CLOEXEC,
        Mode::empty(),
    );
    let _ = fs::remove_dir_all(&path);
    assert_eq!(
        seen,
        [
            FileType::Directory,
            FileType::Directory,
            FileType::RegularFile,
            FileType::Symlink,
            FileType::RegularFile,
        ]
    );
    assert!(again.is_ok(), "{again:?}");
}

#[test]
fn statat_follows_links_unless_told_not_to_like_rustix() {
    let path = scratch();
    let dir = rustix::fs::open(
        &path,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .unwrap();
    let file = statat(&dir, OsStr::new("笔记😀.txt"), AtFlags::empty()).map(|s| s.st_mode);
    let via = statat(&dir, OsStr::new("链接"), AtFlags::empty()).map(|s| s.st_mode);
    let link = statat(&dir, OsStr::new("链接"), AtFlags::SYMLINK_NOFOLLOW).map(|s| s.st_mode);
    let missing = statat(&dir, OsStr::new("没有这个"), AtFlags::empty()).map(|s| s.st_mode);
    let dangling = statat(&dir, OsStr::new("断了的链接"), AtFlags::empty()).map(|s| s.st_mode);
    let other = statat(&dir, OsStr::new("笔记😀.txt"), AtFlags::EMPTY_PATH).map(|s| s.st_mode);
    let std_mode = fs::metadata(path.join("笔记😀.txt")).unwrap().mode();
    let _ = fs::remove_dir_all(&path);
    assert_eq!(file, Ok(std_mode));
    assert_eq!(file.map(|mode| mode & 0o7777), Ok(0o640));
    assert_eq!(via, Ok(std_mode));
    assert_eq!(link.map(FileType::from_raw_mode), Ok(FileType::Symlink));
    assert_eq!(missing, Err(Errno::NOENT));
    assert_eq!(dangling, Err(Errno::NOENT));
    assert_eq!(other, Err(Errno::INVAL));
}
