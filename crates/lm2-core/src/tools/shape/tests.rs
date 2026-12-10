//! 认得的写法规整成标准的（2026-11-27 帮手五十三）：每一种写法、每一种写成字的布尔规整成什么，改得对不对；读不懂的原样、报错照旧；
//! 标准写法的一个字节不变。

use crate::fs::tests::Scratch;
use crate::tools::{canonical, run};

fn edit(args: &str) -> Option<String> {
    canonical("edit", args)
}

fn out(name: &str, dir: &std::path::Path, args: &str) -> String {
    run(name, args, dir, &|| false).output
}

#[test]
fn the_standard_shape_is_left_byte_for_byte() {
    for (name, args) in [
        (
            "edit",
            r#"{"file_path": "a", "edits": [{"old_string": "x", "new_string": "y", "replace_all": true}]}"#,
        ),
        (
            "edit",
            r#"{"edits":[{"old_string":"x","new_string":"y"}],"file_path":"a"}"#,
        ),
        ("write", r#"{"file_path": "a", "content": "x"}"#),
        ("read", r#"{"file_path": "a", "offset": 2}"#),
        ("shell", r#"{"command": "ls", "description": "List"}"#),
        ("session_usage", ""),
        ("mcp__web__echo", r#"{"path": "a"}"#),
    ] {
        assert_eq!(canonical(name, args), None, "{name} {args}");
    }
    assert_eq!(canonical("read", "[1]"), None, "不是对象的照原文");
}

#[test]
fn a_single_edit_written_at_the_top_goes_into_edits() {
    let want = r#"{"edits":[{"new_string":"b","old_string":"a"}],"file_path":"x"}"#;
    assert_eq!(
        edit(r#"{"file_path":"x","old_string":"a","new_string":"b"}"#).as_deref(),
        Some(want)
    );
    assert_eq!(
        edit(r#"{"file_path":"x","old_string":"a","new_string":"b","edits":null}"#).as_deref(),
        Some(want),
        "写了 null 的 edits 照没写"
    );
    assert_eq!(
        edit(r#"{"path":"x","oldText":"a","newText":"b","replaceAll":"true"}"#).as_deref(),
        Some(
            r#"{"edits":[{"new_string":"b","old_string":"a","replace_all":true}],"file_path":"x"}"#
        )
    );
}

#[test]
fn strings_that_say_a_boolean_are_restored_wherever_the_edit_is_written() {
    // `restore` 认的范围：去掉前后空白以后不分大小写的 `true`、`false`。
    for (said, value) in [
        ("true", "true"),
        ("True", "true"),
        (" TRUE ", "true"),
        ("false", "false"),
        ("False", "false"),
        ("\tfalse\n", "false"),
    ] {
        let said = said.replace('\t', "\\t").replace('\n', "\\n");
        let one = format!(
            r#"{{"edits":[{{"new_string":"b","old_string":"a","replace_all":{value}}}],"file_path":"x"}}"#
        );
        for args in [
            format!(
                r#"{{"file_path":"x","old_string":"a","new_string":"b","replace_all":"{said}"}}"#
            ),
            format!(
                r#"{{"file_path":"x","edits":{{"old_string":"a","new_string":"b","replace_all":"{said}"}}}}"#
            ),
            format!(
                r#"{{"file_path":"x","edits":[{{"old_string":"a","new_string":"b","replaceAll":"{said}"}}]}}"#
            ),
            format!(
                r#"{{"file_path":"x","edits":[{{"old_string":"a","new_string":"b","replace_all":"{said}"}}]}}"#
            ),
        ] {
            assert_eq!(edit(&args).as_deref(), Some(one.as_str()), "{args}");
        }
    }
}

#[test]
fn the_ignored_top_replace_all_stays_ignored_and_is_dropped() {
    let want = r#"{"edits":[{"new_string":"b","old_string":"a"}],"file_path":"x"}"#;
    for top in [r#""true""#, "true", r#"" False ""#, "null"] {
        let args = format!(
            r#"{{"file_path":"x","replace_all":{top},"edits":[{{"old_string":"a","new_string":"b"}}]}}"#
        );
        assert_eq!(edit(&args).as_deref(), Some(want), "{args}");
    }
    // 跑出来也是只改一处：两处都对得上的照旧说不唯一（顶层的 `replace_all` 不算数，同规整以前）。
    let s = Scratch::new("shape-ignored");
    std::fs::write(s.0.join("a.txt"), "a\na\n").unwrap();
    let plain = r#"{"file_path":"a.txt","edits":[{"old_string":"a","new_string":"b"}]}"#;
    let extra = r#"{"file_path":"a.txt","replace_all":"true","edits":[{"old_string":"a","new_string":"b"}]}"#;
    assert_eq!(out("edit", &s.0, extra), out("edit", &s.0, plain));
    assert!(out("edit", &s.0, plain).contains("matches 2 places"));
    assert_eq!(
        std::fs::read_to_string(s.0.join("a.txt")).unwrap(),
        "a\na\n"
    );
}

#[test]
fn every_accepted_shape_edits_the_file_the_same_way() {
    let s = Scratch::new("shape-run");
    for args in [
        r#"{"file_path":"a.txt","old_string":"a","new_string":"b","replace_all":"true"}"#,
        r#"{"file_path":"a.txt","edits":[{"old_string":"a","new_string":"b"}],"replace_all":"true","x":1}"#,
        r#"{"file_path":"a.txt","edits":{"old_string":"a","new_string":"b","replace_all":"True"}}"#,
        r#"{"filePath":"a.txt","edits":[{"oldString":"a","newString":"b","replaceAll":" true "}]}"#,
        r#"{"path":"a.txt","edits":[{"oldText":"a","newText":"b","replaceAll":true}]}"#,
    ] {
        std::fs::write(s.0.join("a.txt"), "a\nb\n").unwrap();
        // 第二种只有一处对得上：`b` 不会被当成要改的。别的每一种都是 `a` 换成 `b`。
        assert_eq!(out("edit", &s.0, args), "Edited \"a.txt\".\n", "{args}");
        assert_eq!(
            std::fs::read_to_string(s.0.join("a.txt")).unwrap(),
            "b\nb\n",
            "{args}"
        );
    }
    std::fs::write(s.0.join("a.txt"), "a\na\n").unwrap();
    let all = r#"{"path":"a.txt","old_string":"a","new_string":"c","replace_all":"TRUE"}"#;
    assert_eq!(out("edit", &s.0, all), "Edited \"a.txt\".\n");
    assert_eq!(
        std::fs::read_to_string(s.0.join("a.txt")).unwrap(),
        "c\nc\n"
    );
}

#[test]
fn write_and_read_aliases_become_file_path() {
    for (name, args, want) in [
        (
            "write",
            r#"{"path":"a","content":"x"}"#,
            r#"{"content":"x","file_path":"a"}"#,
        ),
        (
            "write",
            r#"{"filePath":"a","content":"x"}"#,
            r#"{"content":"x","file_path":"a"}"#,
        ),
        ("read", r#"{"path":"a"}"#, r#"{"file_path":"a"}"#),
        (
            "read",
            r#"{"filePath":"a","offset":"2"}"#,
            r#"{"file_path":"a","offset":2}"#,
        ),
    ] {
        assert_eq!(
            canonical(name, args).as_deref(),
            Some(want),
            "{name} {args}"
        );
    }
    let s = Scratch::new("shape-write");
    assert_eq!(
        out("write", &s.0, r#"{"filePath":"w.txt","content":"x\n"}"#),
        "Created \"w.txt\".\n"
    );
    assert_eq!(out("read", &s.0, r#"{"path":"w.txt"}"#), "1\tx\n");
}

#[test]
fn what_the_tool_cannot_read_is_left_as_it_was() {
    for (name, args) in [
        // 同一格标准名、别名都写了：照旧报重复（serde 的 `alias` 也是这样）。
        ("write", r#"{"path":"a","file_path":"b","content":"x"}"#),
        ("read", r#"{"file_path":"a","filePath":"b"}"#),
        (
            "edit",
            r#"{"file_path":"x","edits":[{"old_string":"a","oldText":"c","new_string":"b"}]}"#,
        ),
        (
            "edit",
            r#"{"file_path":"x","old_string":"a","oldString":"c","new_string":"b"}"#,
        ),
        // 还原不了的字、种类真不对的、缺字段的。
        (
            "edit",
            r#"{"file_path":"x","old_string":"a","new_string":"b","replace_all":"yes"}"#,
        ),
        (
            "edit",
            r#"{"file_path":"x","edits":{"old_string":"a","new_string":"b","replaceAll":"1"}}"#,
        ),
        ("edit", r#"{"path":"x","edits":[{"old_string":"a"}]}"#),
        ("edit", r#"{"path":"x","old_string":3,"new_string":"b"}"#),
        ("edit", r#"{"path":"x","edits":"nope"}"#),
        ("write", r#"{"path":"a"}"#),
        ("read", r#"{"path":["a"]}"#),
    ] {
        assert_eq!(canonical(name, args), None, "{name} {args}");
    }
    // 报错的字和规整以前一样（发行版的写法）。
    let s = Scratch::new("shape-bad");
    // 重复的那一句的列号这里不钉：现在报在值的末尾，发行版报在名字的末尾（规整以前就是这样，另记）。
    assert!(
        out(
            "write",
            &s.0,
            r#"{"path":"a","file_path":"b","content":"x"}"#
        )
        .starts_with("Bad arguments: duplicate field `file_path` at line 1 column ")
    );
    assert_eq!(
        out(
            "edit",
            &s.0,
            r#"{"file_path":"x","old_string":"a","new_string":"b","replace_all":"yes"}"#
        ),
        "Bad arguments: invalid type: string \\u0022yes\\u0022, expected a boolean at line 1 column 70.\n"
    );
}

#[test]
fn a_top_edit_with_only_one_side_is_not_an_edit() {
    // 只写了 `old_string`（`edit::args` 不当一处改）：不收进 `edits`，照旧说没有要改的。
    assert_eq!(edit(r#"{"file_path":"x","old_string":"a"}"#), None);
    assert_eq!(
        edit(r#"{"path":"x","old_string":"a"}"#).as_deref(),
        Some(r#"{"file_path":"x","old_string":"a"}"#)
    );
}

/// 审计 L-4（2026-12-04）：很大的 `write` 参数照标准写法来的，进来的路上不整份抄树、不整份解几格（原来抄树、写两遍原文来比、
/// 再解一份几格，32 MB 的参数执行时到 14 倍）；写出来的一个字节不差。有别名的照旧规整。
#[test]
fn a_big_write_is_not_copied_on_the_way_in() {
    let dir = Scratch::new("shape-big-write");
    let content = "中文内容😀\n".repeat(64 * 1024) + "结尾🙂";
    let path = dir.0.join("big.txt");
    let args = format!(
        r#"{{"file_path": "{}", "content": "{}"}}"#,
        path.display(),
        content.replace('\n', "\\n")
    );
    super::COPIED.with(|c| c.set(0));
    let said = out("write", &dir.0, &args);
    assert_eq!(
        super::COPIED.with(std::cell::Cell::get),
        0,
        "标准写法的参数不整份抄：{said}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), content.as_bytes());
    let other = dir.0.join("other.txt");
    let aliased = format!(r#"{{"path": "{}", "content": "别名😀"}}"#, other.display());
    super::COPIED.with(|c| c.set(0));
    let _ = out("write", &dir.0, &aliased);
    assert!(
        super::COPIED.with(std::cell::Cell::get) > 0,
        "有别名的照旧规整"
    );
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "别名😀");
}
