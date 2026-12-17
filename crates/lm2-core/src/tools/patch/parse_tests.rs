//! 读补丁的测试（CT-2）：照 Codex `parser.rs`、`streaming_parser.rs` 的测试用例改写（路径、行号、报的是哪一种）。

use super::{Bad, Chunk, Op, Why, parse};

fn bad(why: Why, line: usize, text: &str) -> Bad<'_> {
    Bad { why, line, text }
}

#[test]
fn boundaries() {
    assert_eq!(parse("bad"), Err(bad(Why::Begin, 1, "bad")));
    assert_eq!(parse("*** Begin Patch\nbad"), Err(bad(Why::End, 2, "bad")));
    // 头尾两边的空白不算。
    assert_eq!(
        parse("*** Begin Patch \n*** Add File: foo\n+hi\n *** End Patch"),
        Ok(vec![Op::Add {
            path: "foo",
            lines: vec!["hi"]
        }])
    );
    assert_eq!(parse("*** Begin Patch\n*** End Patch"), Ok(vec![]));
    // `<<'EOF'` 包着的去掉这一层；行号照原文数。
    assert_eq!(
        parse("<<'EOF'\n*** Begin Patch\n*** Delete File: a\n*** End Patch\nEOF"),
        Ok(vec![Op::Delete { path: "a" }])
    );
    assert_eq!(
        parse("<<EOF\n*** Begin Patch\n*** Nope: a\n*** End Patch\nEOF"),
        Err(bad(Why::Header, 3, "*** Nope: a"))
    );
    // 结尾后面还有字的不认。
    assert_eq!(
        parse("*** Begin Patch\n*** End Patch\nx\n*** End Patch"),
        Err(bad(Why::End, 3, "x"))
    );
}

#[test]
fn every_kind_of_section() {
    let ops = parse(
        "*** Begin Patch\n*** Add File: path/add.py\n+abc\n+def\n*** Delete File: path/delete.py\n\
         *** Update File: path/update.py\n*** Move to: path/update2.py\n@@ def f():\n-    pass\n+    return 123\n\
         *** End Patch",
    );
    assert_eq!(
        ops,
        Ok(vec![
            Op::Add {
                path: "path/add.py",
                lines: vec!["abc", "def"]
            },
            Op::Delete {
                path: "path/delete.py"
            },
            Op::Update {
                path: "path/update.py",
                to: Some("path/update2.py"),
                chunks: vec![Chunk {
                    context: Some("def f():"),
                    old: vec!["    pass"],
                    new: vec!["    return 123"],
                    keep: vec![],
                    eof: false,
                }],
            },
        ])
    );
    // 第一块可以不写 `@@`；空行是一行空的上下文；`*** End of File`。
    let ops = parse(
        "*** Begin Patch\n*** Update File: file2.py\n import foo\n\n+bar\n*** End of File\n*** End Patch",
    );
    assert_eq!(
        ops,
        Ok(vec![Op::Update {
            path: "file2.py",
            to: None,
            chunks: vec![Chunk {
                context: None,
                old: vec!["import foo", ""],
                new: vec!["import foo", "", "bar"],
                keep: vec![(0, 0), (1, 1)],
                eof: true,
            }],
        }])
    );
}

#[test]
fn what_is_rejected() {
    assert_eq!(
        parse("*** Begin Patch\n*** Update File: test.py\n*** End Patch"),
        Err(bad(Why::UpdateEmpty, 2, "*** End Patch"))
    );
    assert_eq!(
        parse("*** Begin Patch\n*** Update File: a\n@@\n*** End Patch"),
        Err(bad(Why::HunkEmpty, 4, "*** End Patch"))
    );
    assert_eq!(
        parse("*** Begin Patch\n*** Update File: a\n@@\n@@\n+x\n*** End Patch"),
        Err(bad(Why::HunkLine, 4, "@@"))
    );
    assert_eq!(
        parse("*** Begin Patch\n*** Update File: a\n-x\nbad line\n*** End Patch"),
        Err(bad(Why::HunkLine, 4, "bad line"))
    );
    assert_eq!(
        parse("*** Begin Patch\n*** Add File: a\nx\n*** End Patch"),
        Err(bad(Why::AddLine, 3, "x"))
    );
    assert_eq!(
        parse("*** Begin Patch\n*** Delete File: a\n+x\n*** End Patch"),
        Err(bad(Why::Header, 3, "+x"))
    );
    assert_eq!(
        parse("*** Begin Patch\n*** Update File: a\n+x\n*** End of File\n-y\n*** End Patch"),
        Err(bad(Why::HunkLine, 5, "-y"))
    );
}
