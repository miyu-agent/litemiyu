//! `apply_patch` 的测试（CT-2）：`edit/tests.rs` 的每一条改写成补丁的样子（断言的意思照旧，报错的字是补丁的那几句）；多文件、
//! 新增、删除、改名、定位行、写到一半失败这些在 `tests_more.rs`，峰值在 `tests_peak.rs`。

use std::path::Path;

use crate::fs::tests::Scratch;
use crate::tools::{Done, run_in};

/// 字照 JSON 的字符串写。
pub(super) fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// 在 `dir` 里照 `patch` 改（没读过任何文件）。
pub(super) fn patch(dir: &Path, patch: &str) -> Done {
    let args = format!("{{\"patch\":{}}}", quoted(patch));
    run_in("apply_patch", &args, dir, &|| false, None)
}

pub(super) fn bytes(dir: &Path, name: &str) -> Vec<u8> {
    std::fs::read(dir.join(name)).expect("读得出")
}

pub(super) fn key(done: &Done) -> (&str, Vec<(&str, &str)>) {
    let said = done.said.as_ref().expect("有说法");
    (
        said.key,
        said.fields.iter().map(|(k, v)| (*k, v.as_str())).collect(),
    )
}

/// 一个文件改一块的补丁。
pub(super) fn update(path: &str, hunk: &str) -> String {
    format!("*** Begin Patch\n*** Update File: {path}\n{hunk}*** End Patch\n")
}

#[test]
fn line_endings_bom_and_encoding_stay_as_they_were() {
    let s = Scratch::new("patch-styles");
    // CRLF 的文件：补丁照 LF 写，新加的行是 CRLF；别的地方混着的换行一个不动。
    std::fs::write(s.0.join("crlf.txt"), b"a\r\nb\r\nc\nd\r\n").unwrap();
    let done = patch(&s.0, &update("crlf.txt", "@@\n b\n+b2\n"));
    assert!(done.ok, "{}", done.output);
    assert_eq!(bytes(&s.0, "crlf.txt"), b"a\r\nb\r\nb2\r\nc\nd\r\n");
    for (name, old, want) in [
        (
            "bom.txt",
            &b"\xEF\xBB\xBFx = 1\n"[..],
            &b"\xEF\xBB\xBFx = 2\n"[..],
        ),
        (
            "utf16.txt",
            b"\xFF\xFEx\x001\x00\n\x00",
            b"\xFF\xFEx\x002\x00\n\x00",
        ),
        (
            "utf16be.txt",
            b"\xFE\xFF\x00x\x001\x00\r\x00\n",
            b"\xFE\xFF\x00x\x002\x00\r\x00\n",
        ),
    ] {
        std::fs::write(s.0.join(name), old).unwrap();
        let hunk = match name {
            "bom.txt" => "-x = 1\n+x = 2\n",
            _ => "-x1\n+x2\n",
        };
        let done = patch(&s.0, &update(name, hunk));
        assert!(done.ok, "{name}: {}", done.output);
        assert_eq!(bytes(&s.0, name), want, "{name}");
    }
}

#[test]
fn a_loose_match_replaces_only_what_it_matched() {
    let s = Scratch::new("patch-loose");
    let old = "print(\u{201C}hi\u{201D})   \nkeep\u{00A0}this\n";
    std::fs::write(s.0.join("a.py"), old).unwrap();
    let done = patch(
        &s.0,
        &update("a.py", "-print(\"hi\")\n+print(\"hello\")\n keep this\n"),
    );
    assert!(done.ok, "{}", done.output);
    assert_eq!(
        String::from_utf8(bytes(&s.0, "a.py")).expect("UTF-8"),
        "print(\"hello\")\nkeep\u{00A0}this\n",
        "删掉的那一行整行换了，上下文行（不换行空格）照旧"
    );
}

#[test]
fn a_miss_shows_the_closest_lines_and_nothing_is_written() {
    let s = Scratch::new("patch-closest");
    let content = b"fn main() {\n    let total = count(items);\n    show(total);\n}\n";
    std::fs::write(s.0.join("main.rs"), content).unwrap();
    let done = patch(
        &s.0,
        &update("main.rs", "-    let totals = count(item);\n+x\n"),
    );
    assert!(!done.ok);
    assert_eq!(
        done.output,
        "\"main.rs\", hunk 1: its context and removed lines were not found at or after line 1.\n\
         The closest text is at lines 2-2:\n2\t    let total = count(items);\n\
         Run \"$LITEMIYU_BIN\" tool apply_patch --help for the full format.\n\
         No file was changed.\n"
    );
    assert_eq!(
        key(&done),
        (
            "apply_patch/not-found",
            vec![("path", "main.rs"), ("index", "1")]
        )
    );
    assert_eq!(bytes(&s.0, "main.rs"), content);
    // 多行的：说从哪一行起对不上。
    let done = patch(
        &s.0,
        &update(
            "main.rs",
            " fn main() {\n-    let total = count(items);\n-    shew(total);\n+x\n",
        ),
    );
    assert!(!done.ok);
    assert!(
        done.output.contains(
            "Lined up with these lines, the hunk first differs at its line 3 (line 3 of the file).\n"
        ),
        "{}",
        done.output
    );
}

/// 对得上几处的：照 Codex 取游标后面的第一处，不要求唯一（`edit` 要求唯一）；后面的块从前一块后面接着找。
#[test]
fn several_matches_take_the_first_after_the_previous_hunk() {
    let s = Scratch::new("patch-many");
    std::fs::write(s.0.join("many.txt"), b"x\ny\nx\ny\nx\n").unwrap();
    let done = patch(&s.0, &update("many.txt", "@@\n-x\n+z\n@@\n y\n-x\n+w\n"));
    assert!(done.ok, "{}", done.output);
    assert_eq!(bytes(&s.0, "many.txt"), b"z\ny\nw\ny\nx\n");
    assert_eq!(done.output, "Updated \"many.txt\": 2 hunks.\n");
    assert_eq!(key(&done), ("apply_patch/done", vec![("count", "1")]));
}

/// 没读过的也照改；对不上的照旧报没找到、一个字节不动。
#[test]
fn patches_what_she_has_not_read() {
    let s = Scratch::new("patch-unread");
    std::fs::write(s.0.join("a.txt"), "a\n").unwrap();
    let done = patch(&s.0, &update("a.txt", "-a\n+b\n"));
    assert!(done.ok, "{}", done.output);
    assert_eq!(bytes(&s.0, "a.txt"), b"b\n");
    let done = patch(&s.0, &update("a.txt", "-zzz\n+c\n"));
    assert!(!done.ok);
    assert_eq!(bytes(&s.0, "a.txt"), b"b\n");
}

#[test]
fn what_is_not_patched() {
    let s = Scratch::new("patch-not");
    // 不存在的，带上相近的名字；目录；不是文本。
    std::fs::write(s.0.join("a.txt"), "a\n").unwrap();
    let done = patch(&s.0, &update("b.txt", "-a\n+b\n"));
    assert!(matches!(
        key(&done).0,
        "common/missing" | "common/missing-similar"
    ));
    assert!(
        done.output.ends_with("No file was changed.\n"),
        "{}",
        done.output
    );
    std::fs::create_dir_all(s.0.join("dir")).unwrap();
    let done = patch(&s.0, &update("dir", "-a\n+b\n"));
    assert_eq!(key(&done).0, "common/directory");
    std::fs::write(s.0.join("bin"), b"a\xFF\xFEb").unwrap();
    let done = patch(&s.0, &update("bin", "-a\n+b\n"));
    assert_eq!(key(&done).0, "apply_patch/not-text");
    assert_eq!(
        done.output,
        "\"bin\" is not UTF-8 or UTF-16 text.\nNo file was changed.\n"
    );
    assert_eq!(bytes(&s.0, "bin"), b"a\xFF\xFEb");
    // 读不懂的补丁：哪一行、为什么、正确的写法。
    let done = patch(
        &s.0,
        "*** Begin Patch\n*** Update File: a.txt\n~a\n*** End Patch\n",
    );
    assert_eq!(key(&done), ("apply_patch/invalid", vec![("line", "3")]));
    assert!(
        done.output.starts_with(
            "The patch is not valid at line 3.\n\"~a\" does not start with \" \" (context), \"-\" (removed) or \"+\" (added). A new hunk starts with \"@@\".\nThe expected form:\n*** Begin Patch\n"
        ),
        "{}",
        done.output
    );
    assert!(done.output.ends_with("No file was changed.\n"));
    let done = patch(&s.0, "*** Begin Patch\n*** End Patch\n");
    assert_eq!(key(&done).0, "apply_patch/no-files");
    assert_eq!(bytes(&s.0, "a.txt"), b"a\n");
}

/// 空白兜底：补丁的缩进和文件的不一样，不管行首空白才对上的照样改，新的那几行照文件的缩进、换行，结果里说一句。
#[test]
fn a_mismatched_indentation_is_forgiven_and_the_new_text_follows_the_file() {
    let s = Scratch::new("patch-indent");
    let original = b"fn a() {\r\n    if x {\r\n        go();\r\n    }\r\n}\r\n";
    std::fs::write(s.0.join("a.rs"), original).unwrap();
    let done = patch(
        &s.0,
        &update("a.rs", "-if x {\n-  go();\n-}\n+if y {\n+  stop();\n+}\n"),
    );
    assert!(done.ok, "{}", done.output);
    assert_eq!(
        String::from_utf8(bytes(&s.0, "a.rs")).expect("UTF-8"),
        "fn a() {\r\n    if y {\r\n        stop();\r\n    }\r\n}\r\n"
    );
    assert_eq!(
        done.output,
        "Updated \"a.rs\": 1 hunk.\nHunk 1 of \"a.rs\" matched only after ignoring indentation; its lines were re-indented to the file.\n"
    );
}

/// 补丁改了的文件记下新的哈希（压缩以后重读时认这一步碰过它；CT-3b 以前还看 `write` 拦不拦，`write` 删了）。
#[test]
fn a_patched_file_counts_as_seen() {
    let s = Scratch::new("patch-seen");
    std::fs::write(s.0.join("n.txt"), b"one\n").unwrap();
    let done = patch(&s.0, &update("n.txt", "-one\n+two\n"));
    assert!(done.ok, "{}", done.output);
    let real = crate::fs::real_path(&s.0.join("n.txt")).unwrap();
    assert_eq!(
        done.files(),
        [(real, crate::drivers::media::sha256(b"two\n"))]
    );
}

/// 很多块改一个大文件（同 `edit` 的 LM-39 那一条）：拼的时候挪动、拷进去的字节不超过改好的内容的 4 倍，改出来的和一处一处换的一样。
#[test]
fn many_hunks_move_bytes_linear_in_the_file_size() {
    let s = Scratch::new("patch-many-hunks");
    for lines in [1_000usize, 4_000] {
        let text: String = (0..lines)
            .map(|i| format!("INSERT INTO 用户 VALUES ({i},'张三🙂','北京');\n"))
            .collect();
        std::fs::write(s.0.join("dump.sql"), &text).unwrap();
        let mut hunks = String::new();
        let mut want = String::new();
        for (i, line) in text.lines().enumerate() {
            if i % 10 == 5 {
                hunks.push_str(&format!(
                    "@@\n-{line}\n+{}\n",
                    line.replace("张三🙂", "李四😀😀")
                ));
                want.push_str(&line.replace("张三🙂", "李四😀😀"));
            } else {
                want.push_str(line);
            }
            want.push('\n');
        }
        crate::tools::patch::splice::SHIFTED.with(|n| n.set(0));
        let done = patch(&s.0, &update("dump.sql", &hunks));
        assert!(done.ok, "{}", done.output);
        let after = bytes(&s.0, "dump.sql");
        assert!(after == want.as_bytes(), "{lines} 行");
        let moved = crate::tools::patch::splice::SHIFTED.with(std::cell::Cell::get);
        assert!(
            moved <= 4 * after.len(),
            "{lines} 行：挪动拷贝了 {moved} 字节"
        );
    }
}

#[path = "tests_links.rs"]
mod links;
#[path = "tests_more.rs"]
mod more;
// 照 `/proc/self/status` 的 `VmHWM`、`/proc/self/clear_refs` 量，只有 Linux 有。
#[cfg(target_os = "linux")]
#[path = "tests_peak.rs"]
mod peak;
