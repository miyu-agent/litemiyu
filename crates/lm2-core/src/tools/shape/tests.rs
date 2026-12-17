//! 认得的写法规整成标准的（2026-11-27 帮手五十三）：每一种写法、每一种写成字的布尔规整成什么；读不懂的原样；标准写法的一个字节
//! 不变。CT-3b 删了 `read`、`write`、`edit`，旧日志里它们的调用照旧规整（界面照它画），真跑一遍的几处断言跟着删了。

use crate::tools::canonical;

fn edit(args: &str) -> Option<String> {
    canonical("edit", args)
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
}

#[test]
fn a_top_edit_with_only_one_side_is_not_an_edit() {
    // 只写了 `old_string`（`removed::edit_readable` 照旧程序也不当一处改）：不收进 `edits`，照旧说没有要改的。
    assert_eq!(edit(r#"{"file_path":"x","old_string":"a"}"#), None);
    assert_eq!(
        edit(r#"{"path":"x","old_string":"a"}"#).as_deref(),
        Some(r#"{"file_path":"x","old_string":"a"}"#)
    );
}
