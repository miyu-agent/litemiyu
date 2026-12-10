//! `read`、`write`、`edit` 的结果和发行版 2026.11.2 一样（帮手二十四拿同一个假模型比过）：给模型看的字带着行尾的换行，参数读不懂、
//! 没有这件工具的照内核的那一句，旧的参数写法（`path`、顶层的 `old_string`）也认。

use std::path::PathBuf;

use super::run;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/tools"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("建得了");
    dir
}

fn said(name: &str, args: &str, cwd: &std::path::Path) -> String {
    run(name, args, cwd, &|| false).output
}

#[test]
fn texts_end_with_a_newline_like_the_release() {
    let dir = scratch("lines");
    assert_eq!(
        said("read", r#"{"file_path":"nope.txt"}"#, &dir),
        "There is no file or directory at \"nope.txt\".\n"
    );
    assert_eq!(
        said("read", "{not json", &dir),
        "The arguments for \"read\" are not a JSON object.\n"
    );
    assert_eq!(
        said("nosuchtool", "{}", &dir),
        "There is no tool named \"nosuchtool\".\n"
    );
    std::fs::write(dir.join("empty.txt"), "").expect("写得进");
    assert_eq!(
        said("read", r#"{"file_path":"empty.txt"}"#, &dir),
        "(It is empty.)\n"
    );
    std::fs::write(dir.join("a.txt"), "行\n行\n").expect("写得进");
    let edits = r#"{"file_path":"a.txt","edits":[{"old_string":"行","new_string":"x"}]}"#;
    assert_eq!(
        said("edit", edits, &dir),
        "Edit 1: old_string matches 2 places in \"a.txt\", at lines 1, 2. Add surrounding lines to pick one, or set replace_all.\n"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_old_argument_names_are_accepted() {
    let dir = scratch("alias");
    assert_eq!(
        said("write", r#"{"path":"a.txt","content":"x\n"}"#, &dir),
        "Created \"a.txt\".\n"
    );
    assert_eq!(said("read", r#"{"filePath":"a.txt"}"#, &dir), "1\tx\n");
    assert_eq!(
        said(
            "edit",
            r#"{"file_path":"a.txt","old_string":"x","new_string":"y"}"#,
            &dir
        ),
        "Edited \"a.txt\".\n"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("a.txt")).expect("读得了"),
        "y\n"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// 几件工具的参数种类不对时照旧程序的 serde 报（C-8、C-4、C-307）：给模型看的是 serde 的英文原话、带位置，和旧程序逐字一样；不当
/// 没写。`send_message`、`sessions`、`schedule_wakeup` 在这里没有会话那一头，读参数在那之前。
#[test]
fn wrong_kinds_of_arguments_are_said_like_the_old_program() {
    let dir = scratch("kinds");
    let cases: [(&str, &str, &str); 12] = [
        (
            "send_message",
            r#"{"to":5,"message":"你好😀"}"#,
            "Bad arguments: invalid type: integer `5`, expected a string at line 1 column 7.\n",
        ),
        (
            "send_message",
            r#"{"to":"parent","message":5}"#,
            "Bad arguments: invalid type: integer `5`, expected a string at line 1 column 26.\n",
        ),
        (
            "send_message",
            r#"{"to":"parent","notify_when_idle":"yes"}"#,
            "Bad arguments: invalid type: string \\u0022yes\\u0022, expected a boolean at line 1 column 39.\n",
        ),
        (
            "sessions",
            r#"{"offset":-1}"#,
            "Bad arguments: offset must not be negative, got -1.\n",
        ),
        (
            "sessions",
            r#"{"limit":-1}"#,
            "Bad arguments: limit must be a positive integer, got -1.\n",
        ),
        (
            "sessions",
            r#"{"limit":0}"#,
            "Bad arguments: limit must be a positive integer, got 0.\n",
        ),
        (
            "sessions",
            r#"{"limit":1.5}"#,
            "Bad arguments: invalid value: number, expected an integer at line 1 column 13.\n",
        ),
        (
            "sessions",
            r#"{"limit":true}"#,
            "Bad arguments: invalid type: boolean `true`, expected an integer at line 1 column 14.\n",
        ),
        (
            "schedule_wakeup",
            r#"{"delay_seconds":"x","reason":"等😀"}"#,
            "Bad arguments: invalid type: string \\u0022x\\u0022, expected i64 at line 1 column 20.",
        ),
        (
            "schedule_wakeup",
            r#"{"delay_seconds":60.5}"#,
            "Bad arguments: invalid type: floating point `60.5`, expected i64 at line 1 column 21.",
        ),
        (
            "schedule_wakeup",
            r#"{"stop":"yes"}"#,
            "Bad arguments: invalid type: string \\u0022yes\\u0022, expected a boolean at line 1 column 13.",
        ),
        // 没有开着的会话那一头（`ask`）：要停的说没有循环（同旧程序），不说这里用不了。
        (
            "schedule_wakeup",
            r#"{"stop":true}"#,
            "No loop is running in this session.",
        ),
    ];
    for (tool, args, wanted) in cases {
        assert_eq!(said(tool, args, &dir), wanted, "{tool} {args}");
    }
    // 写成字的整数照旧认；读得过的往下走（这里没有会话那一头：sessions 说一个都没有）。
    assert!(
        !said("sessions", r#"{"limit":"1","offset":" 0 "}"#, &dir).starts_with("Bad arguments")
    );
    assert_eq!(
        said("schedule_wakeup", r#"{"delay_seconds":60}"#, &dir),
        "Loops are not available in this session."
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// `ask_user` 先照旧程序的 serde 读（C-8）：选项缺 `label`、`header` 写成数的报参数不对，不照常问。
#[test]
fn ask_user_arguments_are_read_like_the_old_program() {
    let said = |args: &str| match super::ask_user::questions(args) {
        Ok(q) => format!("问 {} 道", q.len()),
        Err(done) => done.output,
    };
    assert_eq!(
        said(r#"{"questions":[{"question":"选哪个😀","options":[{"description":"x"}]}]}"#),
        "Bad arguments: missing field `label` at line 1 column 72.\n"
    );
    assert_eq!(
        said(r#"{"questions":[{"question":"选哪个😀","header":5}]}"#),
        "Bad arguments: invalid type: integer `5`, expected a string at line 1 column 52.\n"
    );
    assert_eq!(
        said(r#"{"questions":[{"question":"选哪个😀","options":[{"label":"甲"}]}]}"#),
        "问 1 道"
    );
}

/// 同名的格写了两遍（2026-11-30 帮手九十四核对，审计帮手六十八 H68-1 的同一类）：`read`、`write`、`edit`、`jobs` 照旧程序 serde 的
/// 规矩，原文里重复的报「duplicate field」、不跑；照参数格式修正过的（有一格写成了字，重写的原文里同名的后一个算数，同旧程序内核
/// `repair` 读进 `Map` 再写回）各处都照后一个，工具认的、真做的是同一份。
#[test]
fn a_field_written_twice_is_refused_unless_repaired_and_then_the_last_counts_everywhere() {
    let dir = scratch("twice");
    std::fs::write(dir.join("甲.txt"), "甲一\n甲二 😀\n").expect("写得进");
    std::fs::write(dir.join("乙.txt"), "乙一\n乙二 🎉\n").expect("写得进");
    let refused = |name: &str, args: &str, field: &str| {
        let out = said(name, args, &dir);
        assert!(
            out.starts_with(&format!(
                "Bad arguments: duplicate field `{field}` at line 1 column "
            )),
            "{name} {args}: {out}"
        );
    };
    refused(
        "read",
        r#"{"file_path":"甲.txt","file_path":"乙.txt"}"#,
        "file_path",
    );
    refused(
        "read",
        r#"{"path":"甲.txt","file_path":"乙.txt"}"#,
        "file_path",
    );
    refused(
        "write",
        r#"{"file_path":"新.txt","file_path":"另.txt","content":"x 🌱\n"}"#,
        "file_path",
    );
    refused(
        "edit",
        r#"{"file_path":"甲.txt","file_path":"乙.txt","edits":[{"old_string":"一","new_string":"壹"}]}"#,
        "file_path",
    );
    refused("jobs", r#"{"action":"stop","action":"list"}"#, "action");
    assert!(!dir.join("新.txt").exists() && !dir.join("另.txt").exists());
    // 修正过的：同名的后一个算数。
    assert_eq!(
        said(
            "read",
            r#"{"file_path":"甲.txt","file_path":"乙.txt","offset":"2"}"#,
            &dir
        ),
        "2\t乙二 🎉\n"
    );
    let edited = said(
        "edit",
        r#"{"file_path":"甲.txt","file_path":"乙.txt","edits":"[{\"old_string\":\"乙一\",\"new_string\":\"乙壹\"}]"}"#,
        &dir,
    );
    assert!(!edited.starts_with("Bad arguments"), "{edited}");
    assert_eq!(
        std::fs::read_to_string(dir.join("乙.txt")).expect("读得了"),
        "乙壹\n乙二 🎉\n"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("甲.txt")).expect("读得了"),
        "甲一\n甲二 😀\n",
        "前一个没动"
    );
    assert_eq!(
        said(
            "jobs",
            r#"{"action":"stop","action":"list","wait":"5"}"#,
            &dir
        ),
        "No jobs yet.\n"
    );
    let _ = std::fs::remove_dir_all(dir);
}
