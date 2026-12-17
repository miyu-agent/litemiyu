//! 模型照命令行的习惯写的几种 `tool` 写法（CT-13，314 次真模型运行里挖出来的白走的一步）：`tool jobs` 不带参数是列出；不带参数名
//! 的值照说明里参数的先后填进去；`tool list --json`；`tool help [<名>]`；原生的三件写成命令时回属实的一句。

use crate::cli::{Home, serve, stream};
use crate::replies::{calls, says};

/// 跑一遍 `ask --yes`：模型调一次 `shell` 跑 `command`，再说一句；交回那次 `shell` 交给模型的结果。
fn shell_result(home: &Home, command: &str) -> String {
    let server = serve(vec![
        stream(calls(
            "shell",
            &serde_json::json!({"command": command, "description": "写法"}).to_string(),
        )),
        stream(says(&["好了😀"])),
    ]);
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\ninputs = [\"text\", \"image\"]\n\n[models]\nchat = \"fake/m1\"\n",
        server.base_url
    ));
    let out = home.run(&["ask", "--yes", "试几种写法"], crate::cli::Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "{talks:?}");
    let body: serde_json::Value = serde_json::from_str(&talks[1]).expect("请求是 JSON");
    let messages = body["messages"].as_array().expect("有 messages");
    let tool = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "tool")
        .expect("有 shell 的结果");
    tool["content"].as_str().expect("结果是字").to_owned()
}

/// `<名>` 和 `</名>` 之间的那一段。
fn part<'a>(text: &'a str, name: &str) -> &'a str {
    let (from, to) = (format!("<{name}>\n"), format!("</{name}>"));
    let start = text
        .find(&from)
        .unwrap_or_else(|| panic!("有 {from}: {text}"))
        + from.len();
    let len = text[start..]
        .find(&to)
        .unwrap_or_else(|| panic!("有 {to}: {text}"));
    &text[start..start + len]
}

/// 一条命令连标准错误、退出码一起包在标记里。
fn wrapped(name: &str, args: &str) -> String {
    format!(r#"echo "<{name}>"; "$B" tool {args} 2>&1; echo "code=$?"; echo "</{name}>"; "#)
}

#[test]
fn the_forms_models_write_from_command_line_habits_work_or_say_what_is_true() {
    let home = Home::new(None);
    let mut command = String::from(r#"B="$LITEMIYU_BIN"; "#);
    for (name, args) in [
        ("jobs", "jobs"),
        ("jobslist", "jobs list"),
        ("jobsout", "jobs output j9"),
        ("list", "list"),
        ("listjson", "list --json"),
        ("listmore", "list jobs"),
        ("shell", "shell --command ls"),
        ("view", "view x.txt"),
        ("wake", "schedule_wakeup --delay_seconds 60"),
    ] {
        command.push_str(&wrapped(name, args));
    }
    command.push_str(
        r#"[ -n "$("$B" tool help)" ] && [ "$("$B" tool help)" = "$("$B" tool --help)" ] && echo "help=same"; [ -n "$("$B" tool help jobs)" ] && [ "$("$B" tool help jobs)" = "$("$B" tool jobs --help)" ] && echo "helpjobs=same""#,
    );
    let got = shell_result(&home, &command);

    assert_eq!(part(&got, "jobs"), "No jobs yet.\ncode=0\n", "{got}");
    assert_eq!(part(&got, "jobslist"), "No jobs yet.\ncode=0\n", "{got}");
    assert_eq!(
        part(&got, "jobsout"),
        "There is no job j9.\ncode=1\n",
        "{got}"
    );

    let list = part(&got, "list")
        .strip_suffix("code=0\n")
        .unwrap_or_else(|| panic!("{got}"));
    assert!(list.starts_with("history: "), "{got}");
    let json = part(&got, "listjson")
        .strip_suffix("\ncode=0\n")
        .unwrap_or_else(|| panic!("{got}"));
    assert!(!json.contains('\n'), "一行: {json}");
    let json: serde_json::Value = serde_json::from_str(json).expect("是 JSON");
    assert_eq!(json, serde_json::json!({"ok": true, "output": list}));

    assert_eq!(
        part(&got, "listmore"),
        "litemiyu tool: unexpected argument \"jobs\" for list. Usage: \"$LITEMIYU_BIN\" tool list [--json]\ncode=2\n",
        "{got}"
    );

    for (part_name, name) in [
        ("shell", "shell"),
        ("view", "view"),
        ("wake", "schedule_wakeup"),
    ] {
        assert_eq!(
            part(&got, part_name),
            format!(
                "litemiyu tool: \"{name}\" is a tool called directly, not a command of \"$LITEMIYU_BIN\" tool. Run \"$LITEMIYU_BIN\" tool list\ncode=2\n"
            ),
            "{got}"
        );
    }
    assert!(got.contains("help=same"), "{got}");
    assert!(got.contains("helpjobs=same"), "{got}");
}
