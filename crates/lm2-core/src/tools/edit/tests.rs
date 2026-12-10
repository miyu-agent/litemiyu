//! `edit`：照旧程序 `lm-engine/tests/basesystem/edit.rs` 搬来的几条（2026-11-27 帮手四十一）：断言照搬，说法的编号去掉
//! `software/basesystem/`，结果里的路径照这台机器写（同旧程序的 `quoted`）。另有 `write` 核对看过的、前台命令改了的照新的算两条。

use std::path::Path;

use crate::fs::tests::Scratch;
use crate::tools::{Done, Seen, run_in};

/// 在 `dir` 里写一个文件，她读过了：交回她看过的。
fn seen_file(dir: &Path, name: &str, bytes: &[u8]) -> Seen {
    std::fs::write(dir.join(name), bytes).unwrap();
    let mut seen = Seen::default();
    seen.note(&[(
        crate::fs::real_path(&dir.join(name)).unwrap(),
        crate::drivers::media::sha256(bytes),
    )]);
    seen
}

fn bytes(dir: &Path, name: &str) -> Vec<u8> {
    std::fs::read(dir.join(name)).expect("读得出")
}

fn call(name: &str, dir: &Path, args: &str, seen: &Seen) -> Done {
    run_in(name, args, dir, &|| false, None, Some(seen))
}

fn edit(dir: &Path, args: &str, seen: &Seen) -> Done {
    call("edit", dir, args, seen)
}

fn key(done: &Done) -> (&str, Vec<(&str, &str)>) {
    let said = done.said.as_ref().expect("有说法");
    (
        said.key,
        said.fields.iter().map(|(k, v)| (*k, v.as_str())).collect(),
    )
}

#[test]
fn line_endings_bom_and_encoding_stay_as_they_were() {
    let s = Scratch::new("edit-styles");
    // CRLF 的文件：她照读到的 LF 写，新加的行是 CRLF；别的地方混着的换行一个不动。
    let crlf = b"a\r\nb\r\nc\nd\r\n";
    let seen = seen_file(&s.0, "crlf.txt", crlf);
    let done = edit(
        &s.0,
        r#"{"file_path": "crlf.txt", "old_string": "b\n", "new_string": "b\nb2\n"}"#,
        &seen,
    );
    assert!(done.ok, "{}", done.output);
    assert_eq!(bytes(&s.0, "crlf.txt"), b"a\r\nb\r\nb2\r\nc\nd\r\n");
    for (name, old, want) in [
        (
            "bom.txt",
            &b"\xEF\xBB\xBFx = 1\n"[..],
            &b"\xEF\xBB\xBFx = 2\n"[..],
        ),
        ("utf16.txt", b"\xFF\xFEx\x001\x00", b"\xFF\xFEx\x002\x00"),
    ] {
        let seen = seen_file(&s.0, name, old);
        let done = edit(
            &s.0,
            &format!(r#"{{"file_path": "{name}", "old_string": "1", "new_string": "2"}}"#),
            &seen,
        );
        assert!(done.ok, "{name}: {}", done.output);
        assert_eq!(bytes(&s.0, name), want, "{name}");
    }
}

#[test]
fn a_loose_match_replaces_only_what_it_matched() {
    let s = Scratch::new("edit-loose");
    let old = "print(\u{201C}hi\u{201D})   \nkeep\u{00A0}this\n";
    let seen = seen_file(&s.0, "a.py", old.as_bytes());
    let done = edit(
        &s.0,
        r#"{"file_path": "a.py", "old_string": "print(\"hi\")", "new_string": "print(\"hello\")"}"#,
        &seen,
    );
    assert!(done.ok, "{}", done.output);
    assert_eq!(
        String::from_utf8(bytes(&s.0, "a.py")).expect("UTF-8"),
        "print(\"hello\")   \nkeep\u{00A0}this\n",
        "对上的那一段换了，行尾的空白、别处的不换行空格照旧"
    );
}

#[test]
fn a_miss_shows_the_closest_lines_and_many_matches_show_where() {
    let s = Scratch::new("edit-closest");
    let content = b"fn main() {\n    let total = count(items);\n    show(total);\n}\n";
    let seen = seen_file(&s.0, "main.rs", content);
    let done = edit(
        &s.0,
        r#"{"file_path": "main.rs", "old_string": "    let totals = count(item);", "new_string": "x"}"#,
        &seen,
    );
    assert!(!done.ok);
    assert_eq!(
        done.output,
        "Edit 1: old_string was not found in \"main.rs\".\nThe closest text is at lines 2-2:\n2\t    let total = count(items);\n"
    );
    assert_eq!(
        key(&done),
        ("edit/not-found-near", vec![("index", "1"), ("line", "2")])
    );
    let seen = seen_file(&s.0, "many.txt", b"x\ny\nx\n");
    let done = edit(
        &s.0,
        r#"{"file_path": "many.txt", "old_string": "x", "new_string": "z"}"#,
        &seen,
    );
    assert!(!done.ok);
    assert_eq!(
        done.output,
        "Edit 1: old_string matches 2 places in \"many.txt\", at lines 1, 3. Add surrounding lines to pick one, or set replace_all.\n"
    );
    assert_eq!(
        key(&done),
        ("edit/not-unique", vec![("index", "1"), ("count", "2")])
    );
    // replace_all：每一处都换。
    let done = edit(
        &s.0,
        r#"{"file_path": "many.txt", "old_string": "x", "new_string": "z", "replace_all": true}"#,
        &seen,
    );
    assert!(done.ok, "{}", done.output);
    assert_eq!(bytes(&s.0, "many.txt"), b"z\ny\nz\n");
    assert_eq!(key(&done), ("edit/edited", vec![("count", "2")]));
}

/// 没读过的也照改：`old_string` 对得上就行，对不上的照旧报没找到。
#[test]
fn edits_what_she_has_not_read() {
    let s = Scratch::new("edit-unread");
    std::fs::write(s.0.join("a.txt"), "a\n").unwrap();
    let none = Seen::default();
    let done = edit(
        &s.0,
        r#"{"file_path": "a.txt", "old_string": "a", "new_string": "b"}"#,
        &none,
    );
    assert!(done.ok, "{}", done.output);
    assert_eq!(bytes(&s.0, "a.txt"), b"b\n");
    let done = edit(
        &s.0,
        r#"{"file_path": "a.txt", "old_string": "zzz", "new_string": "c"}"#,
        &none,
    );
    assert!(!done.ok);
    assert_eq!(bytes(&s.0, "a.txt"), b"b\n");
}

#[test]
fn what_is_not_edited() {
    let s = Scratch::new("edit-not");
    // 读过以后被改了的不改（没读过的照改，见 edits_what_she_has_not_read）。
    std::fs::write(s.0.join("a.txt"), "a\n").unwrap();
    let mut stale = Seen::default();
    stale.note(&[(
        crate::fs::real_path(&s.0.join("a.txt")).unwrap(),
        crate::drivers::media::sha256(b"older\n"),
    )]);
    let args = r#"{"file_path": "a.txt", "old_string": "a", "new_string": "b"}"#;
    let done = edit(&s.0, args, &stale);
    assert_eq!(key(&done).0, "common/stale");
    assert_eq!(
        done.output,
        "\"a.txt\" has changed since it was last read. Read it again first.\n"
    );
    // `write` 也照它拦。
    let done = call(
        "write",
        &s.0,
        r#"{"file_path":"a.txt","content":"x"}"#,
        &stale,
    );
    assert_eq!(key(&done).0, "common/stale");
    assert_eq!(bytes(&s.0, "a.txt"), b"a\n");
    // 不存在的，带上相近的名字；目录；不是文本。
    let none = Seen::default();
    let done = edit(
        &s.0,
        r#"{"file_path": "b.txt", "old_string": "a", "new_string": "b"}"#,
        &none,
    );
    assert!(matches!(
        key(&done).0,
        "common/missing" | "common/missing-similar"
    ));
    std::fs::create_dir_all(s.0.join("dir")).unwrap();
    let done = edit(
        &s.0,
        r#"{"file_path": "dir", "old_string": "a", "new_string": "b"}"#,
        &none,
    );
    assert_eq!(key(&done).0, "common/directory");
    let seen = seen_file(&s.0, "bin", b"a\xFF\xFEb");
    let done = edit(
        &s.0,
        r#"{"file_path": "bin", "old_string": "a", "new_string": "b"}"#,
        &seen,
    );
    assert_eq!(key(&done).0, "edit/not-text");
    // `old_string` 空的、改前改后一样的。
    let seen = seen_file(&s.0, "c.txt", b"c\n");
    let done = edit(
        &s.0,
        r#"{"file_path": "c.txt", "old_string": "", "new_string": "x"}"#,
        &seen,
    );
    assert_eq!(key(&done), ("edit/empty", vec![("index", "1")]));
    let done = edit(
        &s.0,
        r#"{"file_path": "c.txt", "old_string": "c", "new_string": "c"}"#,
        &seen,
    );
    assert_eq!(key(&done), ("edit/same", vec![("index", "1")]));
    assert_eq!(bytes(&s.0, "c.txt"), b"c\n");
}

/// 空白兜底：她写的缩进和文件的不一样，不管行首空白才对上唯一一处的照样改，新的那几行照文件的缩进、换行，结果里说一句。
#[test]
fn a_mismatched_indentation_is_forgiven_and_the_new_text_follows_the_file() {
    let s = Scratch::new("edit-indent");
    let original = b"fn a() {\r\n    if x {\r\n        go();\r\n    }\r\n}\r\n";
    let seen = seen_file(&s.0, "a.rs", original);
    let done = edit(
        &s.0,
        r#"{"file_path": "a.rs", "old_string": "if x {\n  go();\n}", "new_string": "if y {\n  stop();\n}"}"#,
        &seen,
    );
    assert!(done.ok, "{}", done.output);
    assert_eq!(
        String::from_utf8(bytes(&s.0, "a.rs")).expect("UTF-8"),
        "fn a() {\r\n    if y {\r\n        stop();\r\n    }\r\n}\r\n"
    );
    assert_eq!(
        done.output,
        "Edited \"a.rs\".\nEdit 1 matched only after ignoring indentation; its new_string was re-indented to the file.\n"
    );
}

/// 前台命令改了她看过的文件：跑完重读、记新的哈希（同旧程序 `shell/touched.rs`），之后 `edit` 不拦。
#[test]
fn a_foreground_command_that_changes_a_seen_file_counts_as_hers() {
    let s = Scratch::new("edit-shell-seen");
    let seen = seen_file(&s.0, "n.txt", b"one\n");
    let done = call(
        "shell",
        &s.0,
        r#"{"command":"sleep 0.01; printf 'two\\n' >> n.txt","description":"x"}"#,
        &seen,
    );
    assert!(done.ok, "{}", done.output);
    let real = crate::fs::real_path(&s.0.join("n.txt")).unwrap();
    assert_eq!(
        done.files(),
        [(real, crate::drivers::media::sha256(b"one\ntwo\n"))]
    );
    let mut after = seen.clone();
    after.note(done.files());
    let done = edit(
        &s.0,
        r#"{"file_path":"n.txt","old_string":"two","new_string":"2"}"#,
        &after,
    );
    assert!(done.ok, "{}", done.output);
}

/// `replace_all` 在大文件里改很多处、新旧串长短不同（LM-39，数法照审计 v9）：数拼的时候挪动、拷进去了多少字节，不看毫秒。原来倒着
/// 一处一处换，每换一处把后面整段挪一遍，挪的量是「处数 × 文件长度」（审计在三档规模上量到改好的内容的 500、2000、8000 倍）；现在一遍
/// 拼完，不超过改好的内容的 4 倍。改出来的和照字面全部替换的逐字节一样，变长、变短、换表情都试。
#[test]
fn replace_all_moves_bytes_linear_in_the_file_size() {
    let s = Scratch::new("edit-many");
    let line = "INSERT INTO 用户 VALUES (1,'张三🙂','北京');\n";
    for lines in [1_000usize, 4_000, 16_000] {
        let text = line.repeat(lines);
        for (old, new) in [("用户", "应用用户"), ("用户", "u"), ("张三🙂", "李四😀😀")]
        {
            let seen = seen_file(&s.0, "dump.sql", text.as_bytes());
            let args = format!(
                r#"{{"file_path":"dump.sql","old_string":"{old}","new_string":"{new}","replace_all":true}}"#
            );
            super::splice::SHIFTED.with(|n| n.set(0));
            let done = edit(&s.0, &args, &seen);
            assert!(done.ok, "{}", done.output);
            let after = bytes(&s.0, "dump.sql");
            assert!(
                after == text.replace(old, new).as_bytes(),
                "{lines} 行，{old} → {new}"
            );
            let moved = super::splice::SHIFTED.with(std::cell::Cell::get);
            assert!(
                moved <= 4 * after.len(),
                "{lines} 行，{old} → {new}：改好的内容 {} 字节，挪动拷贝了 {moved} 字节",
                after.len()
            );
        }
    }
}
