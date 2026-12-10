//! 路上一层链接都不跟地打开（照 litemiyu `fs/nofollow/tests.rs` 搬，断言没改）：普通的打得开；路上、最后一层有链接的报 `ELOOP`；一层一层打开那条路
//! （Linux 上 `openat2` 用不了时退回的，BSD 上一直走的）单独测。

use std::fs;
use std::io::Read;
use std::path::PathBuf;

use super::*;

/// 临时目录（[`crate::fs::tests::Scratch`]）里放好 `real/f.txt`，`via` 指向 `real`。
struct Scratch(
    PathBuf,
    #[allow(dead_code, reason = "放下时删目录")] crate::fs::tests::Scratch,
);

impl Scratch {
    fn new() -> Scratch {
        let scratch = crate::fs::tests::Scratch::new("nofollow");
        let dir = scratch.0.clone();
        fs::create_dir_all(dir.join("real")).unwrap();
        fs::write(dir.join("real/f.txt"), "f").unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("via")).unwrap();
        Scratch(dir, scratch)
    }
}

fn is_loop(error: &io::Error) -> bool {
    error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error())
}

#[test]
fn a_plain_path_opens() {
    let scratch = Scratch::new();
    let mut text = String::new();
    open_read(&scratch.0.join("real/f.txt"))
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "f");
    assert!(open_dir(&scratch.0.join("real")).is_ok());
}

#[test]
fn a_link_on_the_way_or_at_the_end_is_refused() {
    let scratch = Scratch::new();
    let error = open_read(&scratch.0.join("via/f.txt")).unwrap_err();
    assert!(is_loop(&error), "{error}");
    let error = open_dir(&scratch.0.join("via")).unwrap_err();
    assert!(is_loop(&error), "{error}");
}

/// 一层一层打开的那条路 macOS 上没有（`O_NOFOLLOW_ANY`）。
#[cfg(not(target_os = "macos"))]
#[test]
fn opening_layer_by_layer_refuses_links_too() {
    let scratch = Scratch::new();
    let read = OFlags::RDONLY | OFlags::NONBLOCK;
    let mut text = String::new();
    File::from(by_components(&scratch.0.join("real/f.txt"), read).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "f");
    let error = by_components(&scratch.0.join("via/f.txt"), read).unwrap_err();
    assert!(is_loop(&error), "{error}");
    let error = by_components(&scratch.0.join("via"), dir_flags()).unwrap_err();
    assert!(is_loop(&error), "{error}");
    let error = by_components(Path::new("real/f.txt"), read).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "相对的不收");
    let error = by_components(&scratch.0.join("real/f.txt"), dir_flags()).unwrap_err();
    assert_eq!(
        error.raw_os_error(),
        Some(rustix::io::Errno::NOTDIR.raw_os_error()),
        "要的是目录，开出来是文件：{error}"
    );
}

/// 路上有一层只能进、不能列的目录（Android 的 `/data` 就是 `drwxrwx--x root system`，shell 和应用都只能进）：照样打得开、
/// 照样能当上级目录用。Linux、Android 一层一层都只要走得进去（`O_PATH`）。临时目录照 `TMPDIR`（Android 上编译机的路径不在，
/// 不用 [`crate::fs::tests::Scratch`]）。
#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn a_directory_we_may_pass_but_not_list_is_no_obstacle() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("lm2-nofollow-pass-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let gate = dir.join("只能进的目录");
    fs::create_dir_all(gate.join("里面")).unwrap();
    fs::write(gate.join("里面/f.txt"), "你好🙂").unwrap();
    fs::set_permissions(&gate, fs::Permissions::from_mode(0o311)).unwrap();
    let opened = open_read(&gate.join("里面/f.txt")).map(|mut file| {
        let mut text = String::new();
        file.read_to_string(&mut text).map(|_| text)
    });
    let parent = open_dir(&gate.join("里面"));
    fs::set_permissions(&gate, fs::Permissions::from_mode(0o755)).unwrap();
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(opened.unwrap().unwrap(), "你好🙂");
    assert!(parent.is_ok(), "{parent:?}");
}

/// Android 应用进程的系统调用过滤（2026-12-03 真机实测：arm64、Android 13）不放行 `openat2`（437），调了整个进程被 `SIGSYS` 杀掉，
/// 不是交回 `ENOSYS`，试了再退来不及：Android 上一次都不调，直接一层一层用 `O_PATH` 开。模拟器（API 37）放行它，所以只看结果
/// 红不出来，这里另数调没调过。路上照样有只能进、不能列的一层，中文文件名，内容带表情。
#[cfg(target_os = "android")]
#[test]
fn android_never_calls_openat2_and_still_opens_through_a_pass_only_directory() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::Ordering;
    let dir = std::env::temp_dir().join(format!("lm2-nofollow-android-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let gate = dir.join("只能进");
    fs::create_dir_all(gate.join("文件夹")).unwrap();
    fs::write(gate.join("文件夹/笔记.txt"), "内容😀").unwrap();
    fs::set_permissions(&gate, fs::Permissions::from_mode(0o311)).unwrap();
    let opened = open_read(&gate.join("文件夹/笔记.txt")).map(|mut file| {
        let mut text = String::new();
        file.read_to_string(&mut text).map(|_| text)
    });
    let parent = open_dir(&gate.join("文件夹"));
    fs::set_permissions(&gate, fs::Permissions::from_mode(0o755)).unwrap();
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(opened.unwrap().unwrap(), "内容😀");
    assert!(parent.is_ok(), "{parent:?}");
    assert_eq!(
        super::OPENAT2_TRIED.load(Ordering::SeqCst),
        0,
        "Android 上调了 openat2"
    );
}

/// 别的 Linux 照旧先试 `openat2`（内核没有、被容器挡掉的才退回一层一层开）。
#[cfg(target_os = "linux")]
#[test]
fn linux_still_tries_openat2_first() {
    let scratch = Scratch::new();
    assert!(open_read(&scratch.0.join("real/f.txt")).is_ok());
    assert!(super::OPENAT2_TRIED.load(std::sync::atomic::Ordering::SeqCst) > 0);
}
