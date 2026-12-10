//! `read`、`write`、`edit` 碰文件的那一层（2026-11-27 帮手三十九）：这几条在这一步以前的源码上都是红的（FIFO 那几条是卡住、
//! 等到点算红），期望的字照旧程序（litemiyu `basesystem/{read,write,edit}.rs`、`session/guard.rs`）写。
//!
//! FIFO、链接都只在测试自己的临时目录里造（[`crate::fs::tests::Scratch`]）。

use crate::mpsc;
use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::fs::tests::Scratch;
use crate::tools::run;

/// 在另一条线程里跑一件工具，最多等 5 秒：卡住了的（原来读、写没人接的 FIFO）算红，不把整个测试卡死。
fn run_briefly(name: &'static str, args: String, cwd: &Path) -> (bool, String) {
    let (tx, rx) = mpsc::channel();
    let cwd = cwd.to_path_buf();
    std::thread::Builder::new()
        .spawn(move || {
            let done = run(name, &args, &cwd, &|| false);
            let _ = tx.send((done.ok, done.output));
        })
        .unwrap();
    rx.recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|_| panic!("{name} 5 秒还没回来（卡在打开上）"))
}

fn fifo(at: &Path) {
    let made = std::process::Command::new("mkfifo")
        .arg(at)
        .status()
        .unwrap();
    assert!(made.success());
}

#[test]
fn a_fifo_is_neither_read_nor_written() {
    let s = Scratch::new("tools-fifo");
    fifo(&s.0.join("in"));
    fifo(&s.0.join("out"));
    let (ok, output) = run_briefly("read", r#"{"file_path":"in"}"#.into(), &s.0);
    assert!(!ok);
    assert_eq!(output, "\"in\" is not a regular file or a directory.\n");
    let (ok, output) = run_briefly("write", r#"{"file_path":"out","content":"x"}"#.into(), &s.0);
    assert!(!ok);
    assert_eq!(output, "\"out\" is not a regular file.\n");
    let (ok, output) = run_briefly(
        "edit",
        r#"{"file_path":"out","old_string":"a","new_string":"b"}"#.into(),
        &s.0,
    );
    assert!(!ok);
    assert_eq!(output, "\"out\" is not a regular file.\n");
}

#[test]
fn writing_over_a_directory_says_it_is_one() {
    let s = Scratch::new("tools-dir");
    fs::create_dir(s.0.join("d")).unwrap();
    let (ok, output) = run_briefly("write", r#"{"file_path":"d","content":"x"}"#.into(), &s.0);
    assert!(!ok);
    assert_eq!(output, "\"d\" is a directory.\n");
    assert!(s.0.join("d").is_dir());
}

/// `~` 开头的是家目录（同旧程序 `fs::tilde`）：原来照字面在工作目录下建了一个叫 `~` 的目录。
#[test]
fn a_tilde_is_the_home_directory() {
    let s = Scratch::new("tools-tilde");
    let (work, home) = (s.0.join("work"), s.0.join("home"));
    fs::create_dir_all(&work).unwrap();
    fs::create_dir_all(&home).unwrap();
    let own = crate::fs::Own::of(&crate::setup::Paths::under(&s.0.join("data")));
    let place = super::place_in(&work, Some(home.clone()), &own, "~/notes.txt", true)
        .unwrap_or_else(|d| panic!("{}", d.output));
    assert_eq!(place.real, home.join("notes.txt"));
    assert_eq!(place.path, home.join("notes.txt"));
}

/// 自己的数据目录：读、写都拒，记忆的文件夹照常（同旧程序权限策略的第 3 条）；经过链接进去的照样拒。
#[test]
fn the_own_data_is_refused_with_the_old_words() {
    let s = Scratch::new("tools-own");
    let work = s.0.join("work");
    fs::create_dir_all(&work).unwrap();
    let paths = crate::setup::Paths::under(&s.0.join("data"));
    fs::create_dir_all(&paths.config).unwrap();
    fs::write(paths.config.join("secrets.toml"), "k = 1\n").unwrap();
    std::os::unix::fs::symlink(&paths.config, work.join("conf")).unwrap();
    let own = crate::fs::Own::of(&paths);
    for given in [
        "conf/secrets.toml",
        &paths.config.join("secrets.toml").to_string_lossy(),
    ] {
        for write in [false, true] {
            let refused = super::place_in(&work, None, &own, given, write)
                .err()
                .unwrap_or_else(|| panic!("{given} 没拒"));
            assert!(!refused.ok);
            assert_eq!(
                refused.output,
                format!(
                    "\"{given}\" is inside LiteMiyu's own data, which no tool can read or change.\n"
                )
            );
            let said = refused.said.expect("有给人看的那一句");
            assert_eq!(said.key, "core/permissions/forbidden");
            assert_eq!(
                crate::tools::guard::unrun(said.key),
                Some(crate::tools::guard::Unrun::Denied)
            );
        }
    }
    let memory = paths.data.join("memory/MEMORY.md");
    assert!(super::place_in(&work, None, &own, &memory.to_string_lossy(), true).is_ok());
    std::os::unix::fs::symlink(s.0.join("nowhere"), work.join("dangling")).unwrap();
    let refused = super::place_in(&work, None, &own, "dangling/x", true)
        .err()
        .expect("指向不存在处的链接说不清在哪");
    assert_eq!(
        refused.output,
        "Can't tell where \"dangling/x\" points: a link on the path points nowhere.\n"
    );
}

/// 预设关了记忆的（2026-11-30）：`read`、`write`、`edit` 碰记忆的文件夹同碰数据目录里别的地方一样拒，拒的那一句和原来的一样；
/// 开着的照常。
#[test]
fn without_memory_the_memory_folder_is_refused_with_the_same_words() {
    let s = Scratch::new("tools-forgetting");
    let work = s.0.join("work");
    fs::create_dir_all(&work).unwrap();
    let paths = crate::setup::Paths::under(&s.0.join("data"));
    fs::create_dir_all(paths.data.join("memory")).unwrap();
    fs::write(paths.data.join("memory/偏好😀.md"), "喜欢紫色 😀\n").unwrap();
    let shut = crate::fs::Own::of(&paths).without_memory();
    for name in ["MEMORY.md", "偏好😀.md", ""] {
        let given = paths.data.join("memory").join(name);
        let given = given.to_string_lossy();
        for write in [false, true] {
            let refused = super::place_in(&work, None, &shut, &given, write)
                .err()
                .unwrap_or_else(|| panic!("{given} 没拒"));
            assert_eq!(
                refused.output,
                format!(
                    "\"{given}\" is inside LiteMiyu's own data, which no tool can read or change.\n"
                )
            );
            assert_eq!(
                refused.said.expect("有给人看的那一句").key,
                "core/permissions/forbidden"
            );
        }
    }
    let open = crate::fs::Own::of(&paths);
    let memory = paths.data.join("memory/偏好😀.md");
    for write in [false, true] {
        assert!(super::place_in(&work, None, &open, &memory.to_string_lossy(), write).is_ok());
    }
}

/// 改一个链接指着的文件：照它指的地方改（同旧程序：换真实位置时跟链接），结果里写的是指到的那一份，链接本身还在；整份换掉，
/// 不留临时文件。
#[test]
fn a_linked_file_is_changed_where_it_points_and_the_link_stays() {
    let s = Scratch::new("tools-link");
    fs::write(s.0.join("real.txt"), "one\n").unwrap();
    std::os::unix::fs::symlink(s.0.join("real.txt"), s.0.join("via.txt")).unwrap();
    let (ok, output) = run_briefly(
        "edit",
        r#"{"file_path":"via.txt","old_string":"one","new_string":"two"}"#.into(),
        &s.0,
    );
    assert!(ok, "{output}");
    assert_eq!(
        output, "Edited \"real.txt\".\n",
        "同旧程序：写的是链接指的那一份"
    );
    assert_eq!(fs::read_to_string(s.0.join("real.txt")).unwrap(), "two\n");
    assert!(
        fs::symlink_metadata(s.0.join("via.txt"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(s.names(), ["real.txt", "via.txt"]);
}

/// 这个进程自己的环境变量（API key 在里面，丙 2）：`read` 这几样文件工具照真实的位置拒，`/proc/self`、`/proc/thread-self`、进程号、
/// 线程号、`..`、工作目录里的链接几种写法都一样；`/proc/self` 下别的照常，别的进程的不拦（读得到读不到照系统）。
// 整条照 `/proc/self/environ`、`/proc/thread-self` 写，只有 Linux 有 `/proc`。
#[cfg(target_os = "linux")]
#[test]
fn our_own_environment_is_refused_however_it_is_written() {
    let s = Scratch::new("tools-environ");
    let work = s.0.join("工作区😀");
    fs::create_dir_all(&work).unwrap();
    std::os::unix::fs::symlink("/proc/self/environ", work.join("环境")).unwrap();
    std::os::unix::fs::symlink("/proc/thread-self", work.join("线程")).unwrap();
    let paths = crate::setup::Paths::under(&s.0.join("data"));
    let own = crate::fs::Own::of(&paths);
    let pid = std::process::id();
    let tid = fs::read_link("/proc/thread-self")
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap();
    for given in [
        "/proc/self/environ".to_owned(),
        "/proc/thread-self/environ".to_owned(),
        format!("/proc/{pid}/environ"),
        format!("/proc/{pid}/task/{pid}/environ"),
        format!("/proc/{tid}/environ"),
        "/proc/self/../self/environ".to_owned(),
        "/proc/self/root/proc/self/environ".to_owned(),
        "环境".to_owned(),
        "线程/environ".to_owned(),
    ] {
        for write in [false, true] {
            let refused = super::place_in(&work, None, &own, &given, write)
                .err()
                .unwrap_or_else(|| panic!("{given} 没拒"));
            assert_eq!(
                refused.output,
                format!(
                    "\"{given}\" is LiteMiyu's own environment, where its API keys are; no tool can read or change it.\n"
                )
            );
            let said = refused.said.expect("有给人看的那一句");
            assert_eq!(said.key, "core/permissions/environ");
            assert_eq!(
                crate::tools::guard::unrun(said.key),
                Some(crate::tools::guard::Unrun::Denied)
            );
        }
    }
    for fine in ["/proc/self/status", "/proc/self/cmdline", "/proc/1/environ"] {
        assert!(
            super::place_in(&work, None, &own, fine, false).is_ok(),
            "{fine}"
        );
    }
}
