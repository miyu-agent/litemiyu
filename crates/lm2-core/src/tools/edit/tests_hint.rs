//! `edit` 报错里帮模型改对的两样（[`super::hint`]，2026-11-27 帮手六十）：每一种情况一条。

use crate::fs::tests::Scratch;
use crate::tools::{Done, Seen, run_in};

/// 在 `s` 里写好 `a.txt`（内容 `body`），照 `args` 调一次 `edit`；交回结果和调完以后文件的内容。
fn edit(s: &Scratch, body: &str, args: &str) -> (Done, String) {
    std::fs::write(s.0.join("a.txt"), body).unwrap();
    let done = run_in("edit", args, &s.0, &|| false, None, Some(&Seen::default()));
    let after = std::fs::read_to_string(s.0.join("a.txt")).unwrap();
    (done, after)
}

/// `a.txt` 里没找到第一处的那一句，和没有相近的行时接着的那一句。
const NOT_FOUND: &str = "Edit 1: old_string was not found in \"a.txt\".\n";
const NO_NEAR: &str = "No line in the file is similar to the first non-empty line of old_string: every line shares fewer than half of its two-character pairs, so old_string differs from the file by more than a few characters.\n";

fn key(done: &Done) -> (&str, Vec<(&str, &str)>) {
    let said = done.said.as_ref().expect("有说法");
    (
        said.key,
        said.fields.iter().map(|(k, v)| (*k, v.as_str())).collect(),
    )
}

/// 跑分里碰到的：`new_string` 被塞进了 `old_string` 的字里，只剩 `old_string`。说缺的是 `new_string`，列收到的两格，不回显内容。
#[test]
fn old_string_without_new_string_says_new_string_is_missing() {
    let s = Scratch::new("edit-hint-no-new");
    let (done, after) = edit(
        &s,
        "x = 1\n",
        r#"{"file_path":"a.txt","old_string":"x = 1\",\"new_string\":\"x = 2"}"#,
    );
    assert!(!done.ok);
    assert_eq!(
        done.output,
        "new_string is missing: old_string was given without it. Fields received: file_path, old_string.\n"
    );
    assert_eq!(key(&done), ("edit/no-edits", vec![]));
    assert_eq!(after, "x = 1\n");
}

/// 写了 `null` 的照没写算，收到的那几格里注明是 `null`；别名照规整过的标准名列（先后照规整过的参数）。
#[test]
fn a_null_new_string_counts_as_missing_and_is_listed_as_null() {
    let s = Scratch::new("edit-hint-null");
    let (done, _) = edit(
        &s,
        "x\n",
        r#"{"path":"a.txt","oldText":"x","new_string":null}"#,
    );
    assert_eq!(
        done.output,
        "new_string is missing: old_string was given without it. Fields received: file_path, new_string (null), old_string.\n"
    );
}

#[test]
fn new_string_without_old_string_says_old_string_is_missing() {
    let s = Scratch::new("edit-hint-no-old");
    let (done, after) = edit(&s, "x\n", r#"{"file_path":"a.txt","new_string":"y"}"#);
    assert_eq!(
        done.output,
        "old_string is missing: new_string was given without it. Fields received: file_path, new_string.\n"
    );
    assert_eq!(after, "x\n");
}

#[test]
fn an_empty_edits_list_says_so() {
    let s = Scratch::new("edit-hint-empty-list");
    let (done, _) = edit(&s, "x\n", r#"{"file_path":"a.txt","edits":[]}"#);
    assert_eq!(
        done.output,
        "edits is an empty list, so there is no old_string and new_string to apply. Fields received: file_path, edits.\n"
    );
    assert_eq!(key(&done), ("edit/no-edits", vec![]));
}

#[test]
fn nothing_to_edit_lists_what_was_received() {
    let s = Scratch::new("edit-hint-nothing");
    let (done, _) = edit(&s, "x\n", r#"{"file_path":"a.txt","content":"y"}"#);
    assert_eq!(
        done.output,
        "No edits were given: there is no edits list and no old_string or new_string. Fields received: file_path, content.\n"
    );
}

/// `edits` 里的一项缺必填的格：照旧是 serde 的那一句（不归这里管，一个字不变）。
#[test]
fn an_item_missing_a_field_keeps_the_serde_message() {
    let s = Scratch::new("edit-hint-item");
    let args = r#"{"file_path":"a.txt","edits":[{"old_string":"x"}]}"#;
    let (done, _) = edit(&s, "x\n", args);
    assert_eq!(
        done.output,
        "Bad arguments: data did not match any variant of untagged enum Edits at line 1 column 50.\n"
    );
    assert_eq!(key(&done).0, "common/bad-args");
}

/// 旧串里的换行写成了字面的 `\n`：换成真的换行唯一地对得上，直说对得上哪几行；文件不改。
#[test]
fn a_literal_backslash_n_that_matches_once_unescaped_is_pointed_out() {
    let s = Scratch::new("edit-hint-escaped");
    let body = "fn main() {\n    let a = 1;\n    let b = \"x\";\n}\n";
    let (done, after) = edit(
        &s,
        body,
        r#"{"file_path":"a.txt","old_string":"let a = 1;\\n    let b = \\\"x\\\";","new_string":"let a = 2;"}"#,
    );
    assert!(!done.ok);
    assert_eq!(
        done.output,
        "Edit 1: old_string was not found in \"a.txt\".\nold_string contains backslash escapes written out as two characters: \\n, \\\". Read as the characters they stand for, old_string matches lines 2-3.\n"
    );
    assert_eq!(
        key(&done),
        ("edit/not-found-near", vec![("index", "1"), ("line", "2")])
    );
    assert_eq!(after, body, "只说，不改文件");
}

/// 换过以后对得上好几处的：不说转义，照没有转义时的报错（没有相近的行，见
/// [`a_miss_with_no_similar_line_says_it_is_not_a_few_characters_off`]）。
#[test]
fn an_unescaped_match_that_is_not_unique_keeps_the_old_message() {
    let s = Scratch::new("edit-hint-many");
    let (done, _) = edit(
        &s,
        "a\nb\na\nb\n",
        r#"{"file_path":"a.txt","old_string":"a\\nb","new_string":"c"}"#,
    );
    assert_eq!(done.output, format!("{NOT_FOUND}{NO_NEAR}"));
    assert_eq!(key(&done), ("edit/not-found", vec![("index", "1")]));
}

/// 换过以后也对不上的：照没有转义时的报错。
#[test]
fn an_unescaped_miss_keeps_the_old_message() {
    let s = Scratch::new("edit-hint-miss");
    let (done, _) = edit(
        &s,
        "one\ntwo\n",
        r#"{"file_path":"a.txt","old_string":"zzz\\nqqq","new_string":"c"}"#,
    );
    assert_eq!(done.output, format!("{NOT_FOUND}{NO_NEAR}"));
    assert_eq!(key(&done), ("edit/not-found", vec![("index", "1")]));
}

/// 没找到、文件里也没有一行像旧串的第一行：说明不是差几个字（第 1.3 条第 2 处）。
#[test]
fn a_miss_with_no_similar_line_says_it_is_not_a_few_characters_off() {
    let s = Scratch::new("edit-hint-no-near");
    let (done, _) = edit(
        &s,
        "alpha\nbeta\n",
        r#"{"file_path":"a.txt","old_string":"zzzz qqqq","new_string":"c"}"#,
    );
    assert_eq!(done.output, format!("{NOT_FOUND}{NO_NEAR}"));
    assert_eq!(key(&done), ("edit/not-found", vec![("index", "1")]));
    // 文件是空的：没有一行可比，不说这一句。
    let (done, _) = edit(
        &s,
        "",
        r#"{"file_path":"a.txt","old_string":"zzzz qqqq","new_string":"c"}"#,
    );
    assert_eq!(done.output, NOT_FOUND);
    // 旧串全是空白的：同样不说。
    let (done, _) = edit(
        &s,
        "alpha\nbeta\n",
        r#"{"file_path":"a.txt","old_string":"  \n\t","new_string":"c"}"#,
    );
    assert_eq!(done.output, NOT_FOUND);
}

/// 多行的旧串：最接近的那几行后面说从旧串的第几行起对不上（第 1.3 条第 4 处）；缩进、行尾的空白不算不同。
#[test]
fn a_multi_line_miss_says_where_old_string_starts_to_differ() {
    let s = Scratch::new("edit-hint-differs");
    let body = "fn a() {\n    let x = 1;\n    let y = 2;\n    go(x, y);\n}\n";
    let (done, _) = edit(
        &s,
        body,
        r#"{"file_path":"a.txt","old_string":"let x = 1;  \nlet y = 2;\ngo(y, x);","new_string":"c"}"#,
    );
    assert_eq!(
        done.output,
        format!(
            "{NOT_FOUND}The closest text is at lines 2-4:\n2\t    let x = 1;\n3\t    let y = 2;\n4\t    go(x, y);\n\
             Lined up with these lines, old_string first differs at its line 3 (line 4 of the file).\n"
        )
    );
    // 一行的旧串不说（第一行就是那一行）。
    let (done, _) = edit(
        &s,
        body,
        r#"{"file_path":"a.txt","old_string":"let x = 3;","new_string":"c"}"#,
    );
    assert_eq!(
        done.output,
        format!("{NOT_FOUND}The closest text is at lines 2-2:\n2\t    let x = 1;\n")
    );
}

/// 两处重叠：各自对上的行（第 1.3 条第 1 处）；先后照编号，不照在文件里的先后。
#[test]
fn overlapping_edits_say_which_lines_each_matched() {
    let s = Scratch::new("edit-hint-overlap");
    let body = "one\ntwo\nthree\nfour\n";
    let (done, after) = edit(
        &s,
        body,
        r#"{"file_path":"a.txt","edits":[{"old_string":"three\nfour","new_string":"x"},{"old_string":"two\nthree","new_string":"y"}]}"#,
    );
    assert_eq!(
        done.output,
        "Edits 1 and 2 overlap in \"a.txt\": edit 1 matches lines 3-4 and edit 2 matches lines 2-3.\n"
    );
    assert_eq!(
        key(&done),
        ("edit/overlap", vec![("first", "1"), ("second", "2")])
    );
    assert_eq!(after, body);
}

/// `old_string` 是空的：说明 `edit` 换的是文件里已有的字（第 1.3 条第 3 处）。
#[test]
fn an_empty_old_string_says_edit_replaces_existing_text() {
    let s = Scratch::new("edit-hint-empty");
    let (done, _) = edit(
        &s,
        "x\n",
        r#"{"file_path":"a.txt","old_string":"","new_string":"y"}"#,
    );
    assert_eq!(
        done.output,
        "Edit 1: old_string is empty. edit replaces text that is already in the file, and old_string is that existing text. write creates files.\n"
    );
    assert_eq!(key(&done), ("edit/empty", vec![("index", "1")]));
}

/// 重叠的那一段结尾是多字节的字：行号照字的边界算，不切在字中间。
#[test]
fn overlap_lines_are_counted_on_character_boundaries() {
    let s = Scratch::new("edit-hint-overlap-wide");
    let (done, _) = edit(
        &s,
        "中文\n汉字，表情\n",
        r#"{"file_path":"a.txt","edits":[{"old_string":"汉字","new_string":"A"},{"old_string":"字，表情\n","new_string":"B"}]}"#,
    );
    assert_eq!(
        done.output,
        "Edits 1 and 2 overlap in \"a.txt\": edit 1 matches lines 2-2 and edit 2 matches lines 2-2.\n"
    );
}

/// 换过转义以后对上的那一段结尾是多字节的字（帮手六十第一批 TE-1 里这里会切在字中间、崩掉）。
#[test]
fn an_unescaped_match_ending_in_a_wide_character_does_not_panic() {
    let s = Scratch::new("edit-hint-escaped-wide");
    let (done, _) = edit(
        &s,
        "甲\n乙\n",
        r#"{"file_path":"a.txt","old_string":"甲\\n乙","new_string":"丙"}"#,
    );
    assert!(
        done.output.ends_with("old_string matches lines 1-2.\n"),
        "{}",
        done.output
    );
}
