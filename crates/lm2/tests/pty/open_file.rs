//! 点正文里的本机文件、网址（OP-1，2026-12-08 项目主人：不再自己找桌面应用，Linux、BSD 直接交 `xdg-open`，macOS 交 `open`）：
//! 本机的文件直接交给打开程序，不问 `xdg-mime`、不起 `gio`、`gtk-launch`、不试 `$BROWSER`；打开程序没装的，界面说「没有能打开它的
//! 程序」。`PATH` 里只有假程序（都是记一笔的 `/bin/sh` 脚本），不起任何真的程序。macOS 上假的叫 `open`（没在 macOS 上实测）。

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::replies::says;
use crate::support::{Options, Session, served};

/// 打开程序的名字（`src/open.rs` 的 `OPENER`）。
const OPENER: &str = if cfg!(target_os = "macos") {
    "open"
} else {
    "xdg-open"
};

/// 这一条自己的临时目录。
fn scratch(tag: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "lm-open-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(dir.join("bin")).expect("建得了目录");
    dir
}

/// 在 `bin` 里放一个假程序：把自己的名字和参数记进 `log`。
fn fake(bin: &Path, name: &str, log: &Path) {
    let path = bin.join(name);
    std::fs::write(
        &path,
        format!("#!/bin/sh\necho \"{name} $*\" >> '{}'\n", log.display()),
    )
    .expect("写得进");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("改得了权限");
}

/// 起来、问一句，回答里是 `answer`；交回等到 `shown` 画出来的那一个，和 `shown` 那一行、第几列。
fn answered(options: &Options, answer: &str, shown: &str) -> (Session, u16, u16) {
    let server = served(vec![says(&[answer])]);
    let session = Session::start_with(&server.base_url, &[], options);
    session.wait_for("❯", "输入框");
    session.type_text("给个链接");
    session.press_enter();
    let screen = session.wait_for(shown, "回答里的链接");
    let (row, line) = screen
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(shown))
        .expect("链接那一行");
    let col = line[..line.find(shown).expect("在这一行")].chars().count();
    (
        session,
        u16::try_from(col + 4).expect("列"),
        u16::try_from(row).expect("行"),
    )
}

#[test]
fn a_clicked_local_file_goes_straight_to_the_opener() {
    let dir = scratch("file");
    let bin = dir.join("bin");
    let log = dir.join("log");
    // 原来会问、会试的几样都放上假的：点了以后一样都不该被起。
    for name in [OPENER, "xdg-mime", "gio", "gtk-launch", "fake-browser"] {
        fake(&bin, name, &log);
    }
    let note = dir.join("笔记🙂.md");
    std::fs::write(&note, "中文😀\n").expect("写得进");
    let options = Options {
        more_env: vec![
            ("PATH".into(), OsString::from(bin.as_os_str())),
            (
                "BROWSER".into(),
                OsString::from(bin.join("fake-browser").as_os_str()),
            ),
        ],
        ..Options::default()
    };
    // 链接前面只放 ASCII（照字数算列），链接的字够长，点在它开头往后几格。
    let answer = format!(
        "See [open the note file 打开笔记🙂]({}) 这一份。",
        note.display()
    );
    let (session, col, row) = answered(&options, &answer, "open the note file");
    session.click(col, row);
    session.wait_until("交给了打开程序", |_| {
        std::fs::read_to_string(&log).is_ok_and(|t| t.contains(&format!("{OPENER} ")))
    });
    // 界面照常响应按键。
    session.type_text("还能打字吗😀");
    session.wait_for("还能打字吗😀", "敲的字");
    let said = std::fs::read_to_string(&log).expect("读得了");
    assert_eq!(
        said.trim(),
        format!("{OPENER} {}", note.display()),
        "只交给打开程序、交的是文件的完整路径"
    );
    drop(session);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_an_opener_a_click_says_no_program_can_open_it() {
    // `PATH` 里什么都没有（不放 `/usr/bin`：测试机上可能装着真的 `xdg-open`）。
    let dir = scratch("none");
    let options = Options {
        more_env: vec![("PATH".into(), OsString::from(dir.join("bin").as_os_str()))],
        ..Options::default()
    };
    let (session, col, row) = answered(
        &options,
        "官网 https://example.invalid/page 在这里。",
        "https://example.invalid/page",
    );
    session.click(col, row);
    session.wait_for(
        "没有能打开它的程序：https://example.invalid/page",
        "打开程序没装：照实说",
    );
    drop(session);
    let _ = std::fs::remove_dir_all(&dir);
}
