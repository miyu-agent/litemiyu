//! 工具的结果和发行版 2026.11.2 一样（帮手二十四拿同一个假模型比过）：给模型看的字带着行尾的换行，参数读不懂、没有这件工具的照内核
//! 的那一句。CT-3b 删了 `read`、`write`、`edit`、`ask_user`，只测它们的几条、几处断言跟着删了，读文件的改经 `view`（同一份读法）。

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
        said("view", r#"{"file_path":"nope.txt"}"#, &dir),
        "There is no file or directory at \"nope.txt\".\n"
    );
    assert_eq!(
        said("nosuchtool", "{}", &dir),
        "There is no tool named \"nosuchtool\".\n"
    );
    std::fs::write(dir.join("empty.txt"), "").expect("写得进");
    assert_eq!(
        said("view", r#"{"file_path":"empty.txt"}"#, &dir),
        "(It is empty.)\n"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// 几件工具的参数种类不对时报参数不对（C-8、C-4、C-307），不当没写。CT-18 起那一句说哪一格、要什么、给的是什么，不再是 serde
/// 的原话和位置。`send_message`、`sessions`、`schedule_wakeup` 在这里没有会话那一头，读参数在那之前。
#[test]
fn wrong_kinds_of_arguments_are_said_like_the_old_program() {
    let dir = scratch("kinds");
    let cases: [(&str, &str, &str); 12] = [
        (
            "send_message",
            r#"{"to":5,"message":"你好😀"}"#,
            "Bad arguments: `to` takes a string; got the number `5`.\n",
        ),
        (
            "send_message",
            r#"{"to":"parent","message":5}"#,
            "Bad arguments: `message` takes a string; got the number `5`.\n",
        ),
        (
            "send_message",
            r#"{"to":"parent","notify_when_idle":"yes"}"#,
            "Bad arguments: `notify_when_idle` takes true or false; got the string `yes`.\n",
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
            "Bad arguments: `limit` takes an integer; got the number `1.5`.\n",
        ),
        (
            "sessions",
            r#"{"limit":true}"#,
            "Bad arguments: `limit` takes an integer; got `true`.\n",
        ),
        (
            "schedule_wakeup",
            r#"{"delay_seconds":"x","reason":"等😀"}"#,
            "Bad arguments: `delay_seconds` takes an integer; got the string `x`.",
        ),
        (
            "schedule_wakeup",
            r#"{"delay_seconds":60.5}"#,
            "Bad arguments: `delay_seconds` takes an integer; got the number `60.5`.",
        ),
        (
            "schedule_wakeup",
            r#"{"stop":"yes"}"#,
            "Bad arguments: `stop` takes true or false; got the string `yes`.",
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

/// 同名的格写了两遍（2026-11-30 帮手九十四核对，审计帮手六十八 H68-1 的同一类）：`jobs` 照旧程序 serde 的规矩，原文里重复的报
/// 参数不对（CT-18 起说那一格写了两遍）、不跑；照参数格式修正过的（有一格写成了字，重写的原文里同名的后一个算数，同旧程序内核 `repair` 读进 `Map`
/// 再写回）各处都照后一个，工具认的、真做的是同一份。原来还测 `read`、`write`、`edit`，CT-3b 删了这三件。
#[test]
fn a_field_written_twice_is_refused_unless_repaired_and_then_the_last_counts_everywhere() {
    let dir = scratch("twice");
    let refused = |name: &str, args: &str, field: &str| {
        let out = said(name, args, &dir);
        assert_eq!(
            out,
            format!("Bad arguments: `{field}` is written twice.\n"),
            "{name} {args}"
        );
    };
    refused("jobs", r#"{"action":"stop","action":"list"}"#, "action");
    // 修正过的：同名的后一个算数。
    assert_eq!(
        said(
            "jobs",
            r#"{"action":"stop","action":"list","offset":"5"}"#,
            &dir
        ),
        "No jobs yet.\n"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// `jobs` 没写 `action` 的照 `list`（CT-13：`tool jobs` 不带参数）；写了的照旧。
#[test]
fn jobs_without_an_action_lists() {
    let dir = scratch("jobs-default");
    assert_eq!(said("jobs", "{}", &dir), "No jobs yet.\n");
    assert_eq!(said("jobs", r#"{"action":"list"}"#, &dir), "No jobs yet.\n");
    assert_eq!(
        said("jobs", r#"{"action":"output"}"#, &dir),
        "Bad arguments: `id` is required.\n"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// 参数写错的那一句说哪个参数、要什么、给的是什么（CT-18）：只许几个值的列出能取的值，缺了的说缺哪个，写了两遍的说哪个；不带
/// 解析库的词（variant、invalid type、field）和位置（line、column）。原生的三件、经命令调的几件是同一套写法。
#[test]
fn wrong_arguments_say_which_parameter_and_what_it_takes() {
    let dir = scratch("ct18");
    let long = "长".repeat(50);
    let cases = [
        (
            "jobs",
            r#"{"action":"frob"}"#.to_owned(),
            "Bad arguments: `action` takes one of `list`, `output`, `read`, `stop`; got `frob`.\n".to_owned(),
        ),
        (
            "jobs",
            r#"{"action":3}"#.to_owned(),
            "Bad arguments: `action` takes one of `list`, `output`, `read`, `stop`; got the number `3`.\n".to_owned(),
        ),
        (
            "shell",
            r#"{"description":"no command"}"#.to_owned(),
            "Bad arguments: `command` is required.\n".to_owned(),
        ),
        (
            "shell",
            r#"{"command":"echo a","command":"echo b","description":"t"}"#.to_owned(),
            "Bad arguments: `command` is written twice.\n".to_owned(),
        ),
        (
            "shell",
            format!(r#"{{"command":"echo","description":"t","timeout":"{long}"}}"#),
            format!("Bad arguments: `timeout` takes a non-negative integer; got the string `{}…`.\n", "长".repeat(40)),
        ),
        (
            "view",
            "{}".to_owned(),
            "Bad arguments: `path` is required.\n".to_owned(),
        ),
        (
            "view",
            r#"{"path":"a.txt","limit":true}"#.to_owned(),
            "Bad arguments: `limit` takes an integer; got `true`.\n".to_owned(),
        ),
        (
            "schedule_wakeup",
            r#"{"delay_seconds":"soon"}"#.to_owned(),
            "Bad arguments: `delay_seconds` takes an integer; got the string `soon`.".to_owned(),
        ),
        (
            "send_message",
            r#"{"to":"parent"}"#.to_owned(),
            "Bad arguments: `message` is required.\n".to_owned(),
        ),
        (
            "subagent",
            r#"{"description":"d","prompt":"p","model":"huge"}"#.to_owned(),
            "Bad arguments: `model` takes one of `flagship`, `normal`, `lite`; got `huge`.\n".to_owned(),
        ),
    ];
    for (tool, args, wanted) in cases {
        let out = said(tool, &args, &dir);
        assert_eq!(out, wanted, "{tool} {args}");
        for word in ["variant", "invalid", "field", "line 1", "column"] {
            assert!(!out.contains(word), "{tool} {args}: {out}");
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// `jobs` 的说明写的是「List, read or stop」（CT-18）：`read` 同 `output`。
#[test]
fn jobs_read_is_the_same_action_as_output() {
    let dir = scratch("jobs-read");
    for args in [r#"{"action":"read"}"#, r#"{"action":"read","id":"j9"}"#] {
        assert_eq!(
            said("jobs", args, &dir),
            said("jobs", &args.replace("read", "output"), &dir),
            "{args}"
        );
    }
    assert_eq!(
        said("jobs", r#"{"action":"read"}"#, &dir),
        "Bad arguments: `id` is required.\n"
    );
    let _ = std::fs::remove_dir_all(dir);
}
