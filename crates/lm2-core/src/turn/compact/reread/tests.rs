//! 压完重读（`reread.rs`，2026-11-27 帮手四十一）：照旧程序内核 `kernel/session/rebuild.rs` 的规矩挑，期望的字照发行版压缩以后
//! 发出去的那一块写（`<file path="a.txt">…</file>`，「Too large to show again: …」）。

use std::path::{Path, PathBuf};

use super::restored as pieces;

/// 「太大没重读的」那一句接上重读的几份（压缩那一条里两段中间另夹着「摘要没看到的那一段」，这里没有）。
fn restored(
    conn: &Conn,
    s: &store::Session,
    paths: &[String],
    upto: usize,
    room: Option<u64>,
) -> String {
    let (named, blocks) = pieces(conn, s, paths, upto, room);
    named + &blocks
}
use crate::record;
use crate::setup::{Model, Paths};
use crate::store;
use crate::turn::Conn;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/compact-reread"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("work")).unwrap();
    dir
}

fn conn(root: &Path, window: u64) -> Conn {
    let model = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        window: Some(window),
        ..Model::default()
    };
    Conn::new(&Paths::under(root), &model).expect("备得好")
}

/// 工作目录里写一个文件，日志里记一条读过它的工具结果。
fn read_line(s: &store::Session, work: &Path, name: &str, text: &[u8]) {
    std::fs::write(work.join(name), text).unwrap();
    let real = crate::fs::real_path(&work.join(name)).unwrap();
    let files = [(real, crate::drivers::media::sha256(text))];
    s.append(&record::tool_with(
        "c",
        "read",
        true,
        "x",
        None,
        false,
        &[],
        &files,
    ))
    .expect("写得进");
}

#[test]
fn files_touched_before_the_cut_are_read_again_and_the_big_ones_named() {
    let root = scratch("pick");
    let work = root.join("work");
    let paths = Paths::under(&root);
    let s = store::create(&paths.data, "s1", &work, "p/m").expect("建得了");
    read_line(&s, &work, "a.txt", b"alpha\n</file>\n");
    read_line(&s, &work, "big.txt", &vec![b'x'; 20_001]);
    let upto = s.len();
    let got = restored(
        &conn(&root, 400_000),
        &s,
        &["big.txt".into(), "a.txt".into()],
        upto,
        Some(1_000_000),
    );
    assert_eq!(
        got,
        "Too large to show again: big.txt\n<file path=\"a.txt\">\nalpha\n<\\/file>\n\n</file>\n"
    );
    // 窗口不到 32000 的、没有压缩线的不重读。
    assert_eq!(
        restored(
            &conn(&root, 20_000),
            &s,
            &["a.txt".into()],
            upto,
            Some(1_000_000)
        ),
        ""
    );
    assert_eq!(
        restored(&conn(&root, 400_000), &s, &["a.txt".into()], upto, None),
        ""
    );
    // 放不下的（超出压缩线一半剩下的）也写进太大的那一句。
    assert_eq!(
        restored(&conn(&root, 400_000), &s, &["a.txt".into()], upto, Some(1)),
        "Too large to show again: a.txt\n"
    );
}

#[test]
fn files_touched_again_in_the_tail_are_not_read_again() {
    let root = scratch("tail");
    let work = root.join("work");
    let paths = Paths::under(&root);
    let s = store::create(&paths.data, "s1", &work, "p/m").expect("建得了");
    read_line(&s, &work, "a.txt", b"alpha\n");
    let upto = s.len();
    read_line(&s, &work, "a.txt", b"alpha\n");
    assert_eq!(
        restored(
            &conn(&root, 400_000),
            &s,
            &["a.txt".into()],
            upto,
            Some(1_000_000)
        ),
        ""
    );
}

#[test]
fn one_file_written_two_ways_is_read_again_once() {
    // CT-6：`view` 的参数常写绝对位置，旧会话的 `read`、`edit` 写相对的，`apply_patch` 照真实位置认；同一个文件只重读一份，取最近的写法。
    let root = scratch("twice");
    let work = root.join("work");
    let paths = Paths::under(&root);
    let s = store::create(&paths.data, "s1", &work, "p/m").expect("建得了");
    read_line(&s, &work, "a.txt", "第一行\r\n结尾😀".as_bytes());
    let upto = s.len();
    let real = crate::fs::real_path(&work.join("a.txt")).unwrap();
    let full = real.to_string_lossy().into_owned();
    assert_eq!(
        restored(
            &conn(&root, 400_000),
            &s,
            &[full.clone(), "a.txt".into()],
            upto,
            Some(1_000_000)
        ),
        format!("<file path=\"{full}\">\n第一行\r\n结尾😀\n</file>\n")
    );
}

#[test]
fn a_shell_command_in_the_tail_does_not_keep_a_file_from_being_read_again() {
    // CT-3b 起前台命令跑完不再补记它改了的文件（`seen.rs` 删了），尾巴里命令的结果没有 `files`。命令的输出里没有文件的原文，
    // 压完照现在的内容重读一份（CT-6 定下的做法）。
    let root = scratch("shell-tail");
    let work = root.join("work");
    let paths = Paths::under(&root);
    let s = store::create(&paths.data, "s1", &work, "p/m").expect("建得了");
    read_line(&s, &work, "a.txt", b"alpha\n");
    let upto = s.len();
    std::fs::write(work.join("a.txt"), "改过了 😀\n").unwrap();
    s.append(&record::tool("c2", "shell", true, ""))
        .expect("写得进");
    assert_eq!(
        restored(
            &conn(&root, 400_000),
            &s,
            &["a.txt".into()],
            upto,
            Some(1_000_000)
        ),
        "<file path=\"a.txt\">\n改过了 😀\n\n</file>\n"
    );
}
