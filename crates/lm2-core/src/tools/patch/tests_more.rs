//! `apply_patch`：多文件、新增、删除、改名、定位行、文件末尾、写到一半失败还原、中文和表情结尾（CT-2）。

use super::{bytes, key, patch, update};
use crate::fs::tests::Scratch;

#[test]
fn one_patch_adds_updates_moves_and_deletes() {
    let s = Scratch::new("patch-multi");
    std::fs::write(s.0.join("keep.txt"), "一\n二\n三\n").unwrap();
    std::fs::write(s.0.join("old.txt"), "gone\n").unwrap();
    std::fs::write(s.0.join("from.txt"), "a\nb\n").unwrap();
    let done = patch(
        &s.0,
        "*** Begin Patch\n\
         *** Add File: new/dir/hello.txt\n+你好\n+世界😀\n\
         *** Update File: keep.txt\n@@\n 一\n-二\n+贰\n 三\n\
         *** Delete File: old.txt\n\
         *** Update File: from.txt\n*** Move to: moved/to.txt\n@@\n a\n-b\n+B\n\
         *** End Patch",
    );
    assert!(done.ok, "{}", done.output);
    assert_eq!(
        bytes(&s.0, "new/dir/hello.txt"),
        "你好\n世界😀\n".as_bytes()
    );
    assert_eq!(bytes(&s.0, "keep.txt"), "一\n贰\n三\n".as_bytes());
    assert!(!s.0.join("old.txt").exists());
    assert!(!s.0.join("from.txt").exists());
    assert_eq!(bytes(&s.0, "moved/to.txt"), b"a\nB\n");
    assert_eq!(
        done.output,
        "Added \"new/dir/hello.txt\".\nUpdated \"keep.txt\": 1 hunk.\nDeleted \"old.txt\".\nMoved \"from.txt\" to \"moved/to.txt\": 1 hunk.\n"
    );
    // 删掉的 old.txt 原来有 1 行，记在给人看的那一格里（CT-7a3）。
    assert_eq!(
        key(&done),
        (
            "apply_patch/done",
            vec![("count", "5"), ("gone", "1\told.txt\n")]
        )
    );
    // 记下的是改好的几份（删掉的不记）。
    assert_eq!(done.files().len(), 3);
}

/// 一个文件对不上，别的文件一个都不写。
#[test]
fn a_miss_in_one_file_writes_none() {
    let s = Scratch::new("patch-none");
    std::fs::write(s.0.join("a.txt"), "a\n").unwrap();
    std::fs::write(s.0.join("b.txt"), "b\n").unwrap();
    let done = patch(
        &s.0,
        "*** Begin Patch\n*** Update File: a.txt\n-a\n+A\n*** Add File: c.txt\n+c\n\
         *** Delete File: b.txt\n*** Update File: b.txt\n-nope\n+x\n*** End Patch\n",
    );
    assert!(!done.ok);
    assert!(
        done.output.ends_with("No file was changed.\n"),
        "{}",
        done.output
    );
    assert_eq!(bytes(&s.0, "a.txt"), b"a\n");
    assert_eq!(bytes(&s.0, "b.txt"), b"b\n");
    assert!(!s.0.join("c.txt").exists());
    // 先删后改同一个文件：改的时候它已经不在了。
    assert!(matches!(
        key(&done).0,
        "common/missing" | "common/missing-similar"
    ));
}

/// 写到一半失败：前面写过的还原成原来的样子，新建的删掉。
#[cfg(unix)]
#[test]
fn a_failed_write_restores_what_was_written() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new("patch-rollback");
    std::fs::write(s.0.join("a.txt"), "原来的😀").unwrap();
    std::fs::create_dir_all(s.0.join("ro")).unwrap();
    std::fs::set_permissions(s.0.join("ro"), std::fs::Permissions::from_mode(0o555)).unwrap();
    let done = patch(
        &s.0,
        "*** Begin Patch\n*** Update File: a.txt\n-原来的😀\n+改过的\n*** Add File: b.txt\n+b\n\
         *** Add File: ro/c.txt\n+c\n*** End Patch\n",
    );
    std::fs::set_permissions(s.0.join("ro"), std::fs::Permissions::from_mode(0o755)).unwrap();
    if done.ok {
        // 照样写得进只读目录的（root）：这一条量不出来。
        return;
    }
    assert_eq!(key(&done).0, "apply_patch/rolled-back", "{}", done.output);
    assert!(
        done.output.starts_with("Could not write \"ro/c.txt\": "),
        "{}",
        done.output
    );
    assert!(done.output.ends_with(
        "The files written before the failure were restored, so no file was changed.\n"
    ));
    assert_eq!(bytes(&s.0, "a.txt"), "原来的😀".as_bytes());
    assert!(!s.0.join("b.txt").exists());
}

/// `@@` 定位行：从它后面找；只加不删的块加在它后面（Codex 加在文件末尾，见模块文档）。
#[test]
fn the_at_line_anchors_the_hunk() {
    let s = Scratch::new("patch-at");
    let text = "def a():\n    return 1\n\ndef b():\n    return 1\n";
    std::fs::write(s.0.join("m.py"), text).unwrap();
    let done = patch(
        &s.0,
        &update("m.py", "@@ def b():\n-    return 1\n+    return 2\n"),
    );
    assert!(done.ok, "{}", done.output);
    assert_eq!(
        bytes(&s.0, "m.py"),
        b"def a():\n    return 1\n\ndef b():\n    return 2\n"
    );
    let done = patch(&s.0, &update("m.py", "@@ def a():\n+    \"\"\"doc\"\"\"\n"));
    assert!(done.ok, "{}", done.output);
    assert!(
        String::from_utf8(bytes(&s.0, "m.py"))
            .unwrap()
            .starts_with("def a():\n    \"\"\"doc\"\"\"\n    return 1\n")
    );
    // 定位行找不到。
    let done = patch(&s.0, &update("m.py", "@@ def c():\n-x\n+y\n"));
    assert!(!done.ok);
    assert!(
        done.output.starts_with(
            "\"m.py\", hunk 1: the @@ line was not found at or after line 1: def c():\n"
        ),
        "{}",
        done.output
    );
    // 没有定位行的只加不删：加在文件末尾。
    let done = patch(&s.0, &update("m.py", "@@\n+# end\n"));
    assert!(done.ok, "{}", done.output);
    assert!(
        String::from_utf8(bytes(&s.0, "m.py"))
            .unwrap()
            .ends_with("    return 2\n# end\n")
    );
}

/// `*** End of File`：落在文件末尾的那一处；文件最后一行没有换行的，改完照旧没有。中文、表情结尾。
#[test]
fn end_of_file_and_a_missing_final_newline() {
    let s = Scratch::new("patch-eof");
    std::fs::write(s.0.join("t.txt"), "x\ny\nx\n结尾😀").unwrap();
    let done = patch(
        &s.0,
        &update("t.txt", "@@\n x\n-结尾😀\n+末尾🙂\n*** End of File\n"),
    );
    assert!(done.ok, "{}", done.output);
    assert_eq!(bytes(&s.0, "t.txt"), "x\ny\nx\n末尾🙂".as_bytes());
    // 加在没有换行的最后一行后面：先补一个换行，最后一行照旧不带。
    let done = patch(&s.0, &update("t.txt", "@@\n 末尾🙂\n+又一行😀\n"));
    assert!(done.ok, "{}", done.output);
    assert_eq!(bytes(&s.0, "t.txt"), "x\ny\nx\n末尾🙂\n又一行😀".as_bytes());
    // 删掉最后一行。
    let done = patch(&s.0, &update("t.txt", "@@\n-又一行😀\n"));
    assert!(done.ok, "{}", done.output);
    assert_eq!(bytes(&s.0, "t.txt"), "x\ny\nx\n末尾🙂\n".as_bytes());
}

/// 补丁写在 `<<'EOF'` 里的、行尾带 `\r` 的、多了一行空的上下文的，照 Codex 宽松地认。
#[test]
fn codex_leniencies() {
    let s = Scratch::new("patch-lenient");
    std::fs::write(s.0.join("a.txt"), "a\nb\n").unwrap();
    let done = patch(
        &s.0,
        "<<'EOF'\n*** Begin Patch\r\n*** Update File: a.txt\r\n-a\r\n+A\r\n*** End Patch\r\nEOF\n",
    );
    assert!(done.ok, "{}", done.output);
    assert_eq!(bytes(&s.0, "a.txt"), b"A\nb\n");
    // 末尾多写的一行空上下文：同 Codex，加在 b 后面。
    let done = patch(&s.0, &update("a.txt", " b\n\n+c\n"));
    assert!(done.ok, "{}", done.output);
    assert_eq!(bytes(&s.0, "a.txt"), b"A\nb\nc\n");
}

/// 新增盖掉已经在了的文件，照它原来的写法写（同 `write`）；CRLF 的 UTF-16 文件新加的行照它的换行。
#[test]
fn add_over_an_existing_file_keeps_its_style() {
    let s = Scratch::new("patch-add-over");
    std::fs::write(s.0.join("w.txt"), b"\xFF\xFEo\x00\r\x00\n\x00").unwrap();
    let done = patch(
        &s.0,
        "*** Begin Patch\n*** Add File: w.txt\n+n\n+中\n*** End Patch\n",
    );
    assert!(done.ok, "{}", done.output);
    assert_eq!(
        bytes(&s.0, "w.txt"),
        b"\xFF\xFEn\x00\r\x00\n\x00\x2d\x4e\r\x00\n\x00"
    );
}

/// 删掉的文件原来有几行（CT-7a3）：照原来的编码读成字再数，UTF-16、BOM、CRLF、中文和表情结尾、没有结尾换行的都对；空的是 0 行；
/// 读不成文字的不记。只记在给人看的那一格里，交给模型的那几行同原来。
#[test]
fn deleted_files_note_how_many_lines_they_had() {
    let s = Scratch::new("patch-gone");
    let mut utf16 = vec![0xFF, 0xFE];
    for unit in "第一行\r\n第二行\r\n结尾😀".encode_utf16() {
        utf16.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(s.0.join("十六.txt"), utf16).unwrap();
    std::fs::write(s.0.join("crlf.txt"), "一\r\n二\r\n").unwrap();
    std::fs::write(s.0.join("bom.txt"), "\u{feff}甲\n乙😀").unwrap();
    std::fs::write(s.0.join("empty.txt"), "").unwrap();
    std::fs::write(s.0.join("bin.dat"), [0u8, 159, 146, 150, 0, 255]).unwrap();
    let done = patch(
        &s.0,
        "*** Begin Patch\n\
         *** Delete File: 十六.txt\n\
         *** Delete File: crlf.txt\n\
         *** Delete File: bom.txt\n\
         *** Delete File: empty.txt\n\
         *** Delete File: bin.dat\n\
         *** End Patch",
    );
    assert!(done.ok, "{}", done.output);
    assert_eq!(
        key(&done),
        (
            "apply_patch/done",
            vec![
                ("count", "5"),
                (
                    "gone",
                    "3\t十六.txt\n2\tcrlf.txt\n2\tbom.txt\n0\tempty.txt\n"
                )
            ]
        )
    );
    assert_eq!(
        done.output,
        "Deleted \"十六.txt\".\nDeleted \"crlf.txt\".\nDeleted \"bom.txt\".\nDeleted \"empty.txt\".\nDeleted \"bin.dat\".\n"
    );
}
