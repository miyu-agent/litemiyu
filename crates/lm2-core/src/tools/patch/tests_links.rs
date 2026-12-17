//! `apply_patch` 碰到不是普通文件的路径（2026-12-14 CT-3d）：FIFO、目录、链接（指向文件、指向目录、指向不存在处）。CT-3b 删
//! `write`、`edit` 时，它们这几条（`tools/files/tests.rs` 的 FIFO、目录、跟链接改）跟着删了；`apply_patch` 查路径、读、写用的是
//! 同一层（`files::place`、`files::contents`、`crate::fs::replace`），这几条照原来 `write`、`edit` 的说法补上：FIFO、目录明确报错、
//! 不卡住，指向文件的链接改它指的那一份、链接留着，指向目录的照目录报，指向不存在处的不跟、照「说不清指到哪里」拒，都不写一个字节。
//!
//! `*** Delete File:` 的最后一段是链接的删链接本身（照 Codex，CT-3d）：指向文件、目录、不存在处的三种都只删链接，它指的那一份
//! 一个字节不动；同一个补丁里删了链接再建同名文件的，建的是一个普通文件；写到一半失败的，删过的链接照原来指的重建。
//!
//! FIFO、链接都只在测试自己的临时目录里造（[`Scratch`]）。

use std::os::unix::fs::FileTypeExt;
use std::path::Path;
use std::time::Duration;

use super::{bytes, key, patch, update};
use crate::fs::tests::Scratch;
use crate::tools::Done;

/// 在另一条线程里跑一次补丁，最多等 5 秒：卡在打开 FIFO 上的算红，不把整个测试卡死。
fn briefly(dir: &Path, text: String) -> Done {
    let (tx, rx) = crate::mpsc::channel();
    let dir = dir.to_path_buf();
    std::thread::Builder::new()
        .spawn(move || {
            let _ = tx.send(patch(&dir, &text));
        })
        .unwrap();
    rx.recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|_| panic!("apply_patch 5 秒还没回来（卡在打开上）"))
}

fn fifo(at: &Path) {
    let made = std::process::Command::new("mkfifo")
        .arg(at)
        .status()
        .unwrap();
    assert!(made.success());
}

/// 报错是 `first` 那一句，接着「一个文件都没改」。
fn refused(done: &Done, first: &str) {
    assert!(!done.ok, "{}", done.output);
    assert_eq!(done.output, format!("{first}\nNo file was changed.\n"));
}

fn add(path: &str, line: &str) -> String {
    format!("*** Begin Patch\n*** Add File: {path}\n+{line}\n*** End Patch\n")
}

fn delete(path: &str) -> String {
    format!("*** Begin Patch\n*** Delete File: {path}\n*** End Patch\n")
}

fn is_link(at: &Path) -> bool {
    std::fs::symlink_metadata(at)
        .unwrap()
        .file_type()
        .is_symlink()
}

#[test]
fn a_fifo_is_neither_read_nor_written_nor_waited_on() {
    let s = Scratch::new("patch-fifo");
    fifo(&s.0.join("pipe"));
    for text in [
        update("pipe", "-a\n+b\n"),
        add("pipe", "中文😀"),
        delete("pipe"),
    ] {
        let done = briefly(&s.0, text);
        refused(&done, "\"pipe\" is not a regular file.");
        assert!(
            std::fs::symlink_metadata(s.0.join("pipe"))
                .unwrap()
                .file_type()
                .is_fifo()
        );
    }
}

#[test]
fn a_directory_says_it_is_one() {
    let s = Scratch::new("patch-dir");
    std::fs::create_dir(s.0.join("d")).unwrap();
    std::fs::write(s.0.join("d/inner.txt"), "留着\r\n").unwrap();
    for text in [update("d", "-a\n+b\n"), add("d", "x"), delete("d")] {
        let done = briefly(&s.0, text);
        refused(&done, "\"d\" is a directory.");
        assert!(s.0.join("d").is_dir());
        assert_eq!(bytes(&s.0, "d/inner.txt"), "留着\r\n".as_bytes());
    }
}

/// 同原来的 `edit`：改的是链接指的那一份，链接留着；文件原来的 CRLF、表情结尾照旧。
#[test]
fn a_link_to_a_file_changes_the_file_and_the_link_stays() {
    let s = Scratch::new("patch-link-file");
    std::fs::write(s.0.join("real.txt"), "一\r\n二😀\r\n").unwrap();
    std::os::unix::fs::symlink(s.0.join("real.txt"), s.0.join("via.txt")).unwrap();
    let done = briefly(&s.0, update("via.txt", "-二😀\n+贰🙂\n"));
    assert!(done.ok, "{}", done.output);
    assert_eq!(bytes(&s.0, "real.txt"), "一\r\n贰🙂\r\n".as_bytes());
    assert!(is_link(&s.0.join("via.txt")));
    assert_eq!(
        std::fs::read_link(s.0.join("via.txt")).unwrap(),
        s.0.join("real.txt")
    );
}

#[test]
fn a_link_to_a_directory_says_it_is_a_directory() {
    let s = Scratch::new("patch-link-dir");
    std::fs::create_dir(s.0.join("d")).unwrap();
    std::os::unix::fs::symlink(s.0.join("d"), s.0.join("via")).unwrap();
    for text in [update("via", "-a\n+b\n"), add("via", "x")] {
        let done = briefly(&s.0, text);
        refused(&done, "\"via\" is a directory.");
        assert!(is_link(&s.0.join("via")));
        assert_eq!(std::fs::read_dir(s.0.join("d")).unwrap().count(), 0);
    }
}

/// 指向不存在处的链接不跟：不在它指的地方新建文件，也不把链接换成文件。
#[test]
fn a_dangling_link_is_not_followed() {
    let s = Scratch::new("patch-link-dangling");
    std::os::unix::fs::symlink(s.0.join("nowhere/target.txt"), s.0.join("ghost.txt")).unwrap();
    for text in [add("ghost.txt", "中文😀"), update("ghost.txt", "-a\n+b\n")] {
        let done = briefly(&s.0, text);
        assert!(!done.ok, "{}", done.output);
        assert!(
            done.output
                .starts_with("Can't tell where \"ghost.txt\" points: "),
            "{}",
            done.output
        );
        assert!(
            done.output.ends_with("No file was changed.\n"),
            "{}",
            done.output
        );
        assert!(is_link(&s.0.join("ghost.txt")));
        assert!(!s.0.join("nowhere").exists());
    }
}

/// 不跟链接地看：`at` 还在不在（悬空的链接也算在）。
fn present(at: &Path) -> bool {
    std::fs::symlink_metadata(at).is_ok()
}

/// 删指向文件的链接：删的是链接，它指的文件（CRLF、表情结尾）一个字节不动。写到一半失败的，删过的链接照原来指的重建。
#[test]
fn deleting_a_link_to_a_file_removes_only_the_link() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new("patch-del-link-file");
    std::fs::write(s.0.join("real.txt"), "一\r\n二😀\r\n").unwrap();
    std::os::unix::fs::symlink(s.0.join("real.txt"), s.0.join("via.txt")).unwrap();
    let done = briefly(&s.0, delete("via.txt"));
    assert!(done.ok, "{}", done.output);
    assert_eq!(done.output, "Deleted \"via.txt\".\n");
    assert!(!present(&s.0.join("via.txt")));
    assert_eq!(bytes(&s.0, "real.txt"), "一\r\n二😀\r\n".as_bytes());

    // 同一个补丁里后面那个文件写不进（一个写位都没有的不写，root 也一样）：链接重建，指的还是原来那一份。
    std::os::unix::fs::symlink("real.txt", s.0.join("again.txt")).unwrap();
    std::fs::write(s.0.join("ro.txt"), "只读😀\n").unwrap();
    std::fs::set_permissions(s.0.join("ro.txt"), std::fs::Permissions::from_mode(0o444)).unwrap();
    let done = briefly(
        &s.0,
        "*** Begin Patch\n*** Delete File: again.txt\n*** Update File: ro.txt\n-只读😀\n+改过\n*** End Patch\n"
            .to_owned(),
    );
    assert!(!done.ok, "{}", done.output);
    assert_eq!(key(&done).0, "apply_patch/rolled-back", "{}", done.output);
    assert!(is_link(&s.0.join("again.txt")));
    assert_eq!(
        std::fs::read_link(s.0.join("again.txt")).unwrap(),
        Path::new("real.txt")
    );
    assert_eq!(bytes(&s.0, "real.txt"), "一\r\n二😀\r\n".as_bytes());
    assert_eq!(bytes(&s.0, "ro.txt"), "只读😀\n".as_bytes());
}

/// 删指向目录的链接：删的是链接，目录和里面的文件都在。
#[test]
fn deleting_a_link_to_a_directory_removes_only_the_link() {
    let s = Scratch::new("patch-del-link-dir");
    std::fs::create_dir(s.0.join("d")).unwrap();
    std::fs::write(s.0.join("d/inner.txt"), "留着😀\r\n").unwrap();
    std::os::unix::fs::symlink(s.0.join("d"), s.0.join("via")).unwrap();
    let done = briefly(&s.0, delete("via"));
    assert!(done.ok, "{}", done.output);
    assert_eq!(done.output, "Deleted \"via\".\n");
    assert!(!present(&s.0.join("via")));
    assert!(s.0.join("d").is_dir());
    assert_eq!(bytes(&s.0, "d/inner.txt"), "留着😀\r\n".as_bytes());
}

/// 删指向不存在处的链接：删的是链接，不在它指的地方建任何东西。
#[test]
fn deleting_a_dangling_link_removes_the_link() {
    let s = Scratch::new("patch-del-link-dangling");
    std::os::unix::fs::symlink(s.0.join("nowhere/target.txt"), s.0.join("ghost.txt")).unwrap();
    let done = briefly(&s.0, delete("ghost.txt"));
    assert!(done.ok, "{}", done.output);
    assert_eq!(done.output, "Deleted \"ghost.txt\".\n");
    assert!(!present(&s.0.join("ghost.txt")));
    assert!(!s.0.join("nowhere").exists());
}

/// 同一个补丁里删了链接再建同名的文件：建的是一个普通文件（同 Codex 照先后在盘上做），它原来指的那一份不动；再删一次的照
/// 「没有这个文件」报。
#[test]
fn a_deleted_link_can_be_added_again_as_a_file() {
    let s = Scratch::new("patch-del-link-add");
    std::fs::write(s.0.join("real.txt"), "原来😀\r\n").unwrap();
    std::os::unix::fs::symlink(s.0.join("real.txt"), s.0.join("via.txt")).unwrap();
    let done = briefly(
        &s.0,
        "*** Begin Patch\n*** Delete File: via.txt\n*** Add File: via.txt\n+新的🙂\n*** End Patch\n".to_owned(),
    );
    assert!(done.ok, "{}", done.output);
    assert!(!is_link(&s.0.join("via.txt")));
    assert_eq!(bytes(&s.0, "via.txt"), "新的🙂\n".as_bytes());
    assert_eq!(bytes(&s.0, "real.txt"), "原来😀\r\n".as_bytes());

    std::os::unix::fs::symlink(s.0.join("real.txt"), s.0.join("twice.txt")).unwrap();
    let done = briefly(
        &s.0,
        "*** Begin Patch\n*** Delete File: twice.txt\n*** Delete File: twice.txt\n*** End Patch\n"
            .to_owned(),
    );
    assert!(!done.ok, "{}", done.output);
    assert!(is_link(&s.0.join("twice.txt")));
    assert_eq!(bytes(&s.0, "real.txt"), "原来😀\r\n".as_bytes());
}
