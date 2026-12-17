//! CT-28：`"$LITEMIYU_BIN" tool <命令> … -- <值> …`：单独的 `--` 以后的全部当成值，照 `--help` 的先后填，`--` 开头的、`--help` 也是值。
//! tools 目录里的命令照旧把参数原样交给那个程序（`--` 也交过去）。总的 `--help` 的用法行写着 `[--]`。

use crate::cli::{Home, Input, run, serve, stream};
use crate::replies::{calls, says};

const LOOK: &str = r#"t() { "$LITEMIYU_BIN" tool "$@"; }
t jobs -- output j9; echo "exit=$?"
t history -- --help | head -1; echo "exit=$?"
t send_message -- 没有这个会话 "--你好 😀"; echo "exit=$?"
t 原样 a -- --b; echo "exit=$?"
t --help | head -1"#;

#[test]
fn a_lone_double_dash_ends_the_parameter_names() {
    let server = serve(vec![
        stream(calls(
            "shell",
            &serde_json::json!({"command": LOOK, "description": "试 --"}).to_string(),
        )),
        stream(says(&["好了😀"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    std::fs::write(home.work.join(".git"), "gitdir: /nonexistent\n").expect("写得进");
    let tools = home.work.join(".litemiyu/tools");
    std::fs::create_dir_all(&tools).expect("建得了");
    let file = tools.join("原样");
    std::fs::write(
        &file,
        "#!/bin/sh\nfor a in \"$@\"; do printf '[%s]' \"$a\"; done; echo\n",
    )
    .expect("写得进");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).expect("改得了");
    }
    let out = run(&mut home.command(&["ask", "--yes", "试一下"]), Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "{talks:?}");
    let body: serde_json::Value = serde_json::from_str(&talks[1]).expect("请求体是 JSON");
    let got = body["messages"]
        .as_array()
        .and_then(|all| all.iter().rev().find(|m| m["role"] == "tool"))
        .and_then(|m| m["content"].as_str())
        .expect("有 shell 的结果")
        .to_owned();
    assert!(!got.contains("unknown parameter"), "{got}");
    // `jobs -- output j9`：照先后填进 --action、--id，交给会话。
    let jobs = got.split("exit=").next().unwrap_or_default();
    assert!(jobs.contains("There is no job j9."), "{got}");
    assert!(got.contains("exit=1\n"), "{got}");
    // `history -- --help`：`--help` 是要搜的字，不是要说明。
    assert!(
        !got.contains("Usage: \"$LITEMIYU_BIN\" tool history"),
        "{got}"
    );
    // `send_message -- 会话 "--你好 😀"`：`--` 开头的值照样交过去。
    assert!(
        got.contains("No session has the id \"没有这个会话\"."),
        "{got}"
    );
    // tools 目录里的：原样交给程序。
    assert!(got.contains("[a][--][--b]\nexit=0\n"), "{got}");
    assert!(
        got.contains(
            "Usage: \"$LITEMIYU_BIN\" tool <command> [--<parameter> <value> ...] [--json] [--] [<value> ...]\n"
        ),
        "{got}"
    );
}
