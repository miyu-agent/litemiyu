//! `write` 盖一个已经在了的文件（2026-11-28 帮手八十五，审计丁 1 选乙）：这个会话里没看过的不写、叫她先读；`read` 读过任何一段、
//! 自己写过的、前台命令跑完重记的照写；不在的照常新建。这几条在底（`1c4d7d0`）上头三条是红的（照写了）。

use std::path::Path;

use crate::fs::tests::Scratch;
use crate::tools::{Done, Seen, run_in};

fn call(name: &str, dir: &Path, args: &str, seen: &Seen) -> Done {
    run_in(name, args, dir, &|| false, None, Some(seen))
}

fn key(done: &Done) -> &str {
    done.said.as_ref().expect("有说法").key
}

const UNREAD: &str =
    "\"笔记🙂.txt\" already exists and has not been read in this session. Read it first.\n";

/// 没读过的已有文件（内容、名字里有中文和表情）：不写，一个字节不动，交回那一句。
#[test]
fn an_unread_existing_file_is_not_overwritten() {
    let s = Scratch::new("write-unread");
    let old = "🙂人写的：甲\n中间🎉\n末尾是表情🙂".as_bytes();
    std::fs::write(s.0.join("笔记🙂.txt"), old).unwrap();
    let done = call(
        "write",
        &s.0,
        r#"{"file_path":"笔记🙂.txt","content":"盖掉🎉"}"#,
        &Seen::default(),
    );
    assert!(!done.ok);
    assert_eq!(key(&done), "common/not-read");
    assert_eq!(done.output, UNREAD);
    assert!(done.files().is_empty(), "没写，不记看过的");
    assert_eq!(std::fs::read(s.0.join("笔记🙂.txt")).unwrap(), old);
}

/// 空文件也算已经在了。
#[test]
fn an_empty_file_counts_as_existing() {
    let s = Scratch::new("write-unread-empty");
    std::fs::write(s.0.join("笔记🙂.txt"), b"").unwrap();
    let done = call(
        "write",
        &s.0,
        r#"{"file_path":"笔记🙂.txt","content":"x"}"#,
        &Seen::default(),
    );
    assert_eq!(key(&done), "common/not-read");
    assert_eq!(std::fs::read(s.0.join("笔记🙂.txt")).unwrap(), b"");
}

/// 不调就没有表（只有测试、库的 `run`）的也照同一条规矩：没表就是什么都没看过。
#[test]
fn without_a_seen_table_nothing_counts_as_read() {
    let s = Scratch::new("write-unread-none");
    std::fs::write(s.0.join("a.txt"), "甲\n").unwrap();
    let done = crate::tools::run(
        "write",
        r#"{"file_path":"a.txt","content":"乙"}"#,
        &s.0,
        &|| false,
    );
    assert_eq!(key(&done), "common/not-read");
    assert_eq!(std::fs::read(s.0.join("a.txt")).unwrap(), "甲\n".as_bytes());
}

/// 只读了头一行也算读过（和别家一样：读过就算）；读过以后照写。
#[test]
fn reading_any_part_lets_it_be_written() {
    let s = Scratch::new("write-read-part");
    std::fs::write(s.0.join("笔记🙂.txt"), "🙂一\n二🎉\n三\n").unwrap();
    let mut seen = Seen::default();
    let read = call(
        "read",
        &s.0,
        r#"{"file_path":"笔记🙂.txt","limit":1}"#,
        &seen,
    );
    assert!(read.ok, "{}", read.output);
    assert!(!read.files().is_empty(), "读的那一段记进看过的");
    seen.note(read.files());
    let done = call(
        "write",
        &s.0,
        r#"{"file_path":"笔记🙂.txt","content":"新的🎉\n"}"#,
        &seen,
    );
    assert!(done.ok, "{}", done.output);
    assert_eq!(key(&done), "write/updated");
    assert_eq!(
        std::fs::read_to_string(s.0.join("笔记🙂.txt")).unwrap(),
        "新的🎉\n"
    );
}

/// 不在的照常新建；自己写出来的、改出来的，再整份写照写。
#[test]
fn new_files_and_her_own_writes_go_through() {
    let s = Scratch::new("write-own");
    let mut seen = Seen::default();
    let made = call(
        "write",
        &s.0,
        r#"{"file_path":"新/文件🙂.txt","content":"一\n"}"#,
        &seen,
    );
    assert!(made.ok, "{}", made.output);
    assert_eq!(key(&made), "write/created");
    seen.note(made.files());
    let again = call(
        "write",
        &s.0,
        r#"{"file_path":"新/文件🙂.txt","content":"二\n"}"#,
        &seen,
    );
    assert!(again.ok, "{}", again.output);
    seen.note(again.files());
    let edited = call(
        "edit",
        &s.0,
        r#"{"file_path":"新/文件🙂.txt","old_string":"二","new_string":"三🎉"}"#,
        &seen,
    );
    assert!(edited.ok, "{}", edited.output);
    seen.note(edited.files());
    let last = call(
        "write",
        &s.0,
        r#"{"file_path":"新/文件🙂.txt","content":"四\n"}"#,
        &seen,
    );
    assert!(last.ok, "{}", last.output);
    // 没读过、`edit` 改过的也算看过（`edit` 本来不要求先读）。
    std::fs::write(s.0.join("b.txt"), "甲\n").unwrap();
    let mut other = Seen::default();
    let edited = call(
        "edit",
        &s.0,
        r#"{"file_path":"b.txt","old_string":"甲","new_string":"乙"}"#,
        &other,
    );
    assert!(edited.ok, "{}", edited.output);
    other.note(edited.files());
    let done = call(
        "write",
        &s.0,
        r#"{"file_path":"b.txt","content":"丙\n"}"#,
        &other,
    );
    assert!(done.ok, "{}", done.output);
}

/// 命令新建的文件不在看过的表里（`after_shell` 只重看她看过的）：要先读；目录、链接到目录照旧先报是目录。
#[test]
fn a_file_a_command_made_must_be_read_and_directories_say_so_first() {
    let s = Scratch::new("write-shell-made");
    let seen = Seen::default();
    let ran = call(
        "shell",
        &s.0,
        r#"{"command":"printf '命令写的🙂\\n' > c.txt","description":"x"}"#,
        &seen,
    );
    assert!(ran.ok, "{}", ran.output);
    assert!(ran.files().is_empty(), "命令新建的不记");
    let done = call(
        "write",
        &s.0,
        r#"{"file_path":"c.txt","content":"x"}"#,
        &seen,
    );
    assert_eq!(key(&done), "common/not-read");
    std::fs::create_dir(s.0.join("目录")).unwrap();
    let done = call(
        "write",
        &s.0,
        r#"{"file_path":"目录","content":"x"}"#,
        &seen,
    );
    assert_eq!(key(&done), "common/directory");
}
