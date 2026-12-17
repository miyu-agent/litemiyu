//! 固定考题里白白失败的几种写法（CT-15，84 次真模型运行里程序回错的 35 条）：`tool describe|info|show <名>`、`tool call|run <名>`、
//! 会话里顶层少写了 `tool`、一整个 JSON 对象当参数、原生调用叫了一个其实是 `tool` 命令的名字。会话里真有叫这个名字的命令时真命令
//! 优先；不在会话里的一个字都不变。

use crate::cli::{Home, Input, serve, stream};
use crate::replies::{calls, says};

/// 配置：一家假供应商、一个模型。
fn config(url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\ninputs = [\"text\", \"image\"]\n\n[models]\nchat = \"fake/m1\"\n"
    )
}

/// 工作目录当项目根（放一个指向不存在的地方的 `.git` 文件），项目级 tools 目录里放一件可执行的 `name`，内容 `body`。
fn tool_file(home: &Home, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::write(home.work.join(".git"), "gitdir: /nonexistent/ct15\n").expect("写得进");
    let dir = home.work.join(".litemiyu/tools");
    std::fs::create_dir_all(&dir).expect("建得了");
    let path = dir.join(name);
    std::fs::write(&path, body).expect("写得进");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("改得了");
}

/// 跑一遍 `ask --yes`：模型依次做 `steps` 里的每一步（一次调用），最后说一句；交回每一步之后那次请求里最后一条工具结果。
fn results(home: &Home, steps: &[(&str, String)]) -> Vec<String> {
    let mut replies: Vec<_> = steps
        .iter()
        .map(|(name, args)| stream(calls(name, args)))
        .collect();
    replies.push(stream(says(&["好了😀"])));
    let server = serve(replies);
    home.write_config(&config(&server.base_url));
    let out = home.run(&["ask", "--yes", "试几种写法"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    assert_eq!(talks.len(), steps.len() + 1, "{talks:?}");
    talks[1..]
        .iter()
        .map(|talk| {
            let body: serde_json::Value = serde_json::from_str(talk).expect("请求是 JSON");
            let messages = body["messages"].as_array().expect("有 messages");
            let tool = messages.iter().rev().find(|m| m["role"] == "tool");
            tool.expect("有工具结果")["content"]
                .as_str()
                .expect("结果是字")
                .to_owned()
        })
        .collect()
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

/// 一条命令（`"$B"` 后面的那一段）连标准错误、退出码一起包在标记里。
fn wrapped(name: &str, args: &str) -> String {
    format!(r#"echo "<{name}>"; "$B" {args} 2>&1; echo "code=$?"; echo "</{name}>"; "#)
}

/// 两条命令的输出（连标准错误）一样、不空的，印 `<名>=same`。
fn same(name: &str, a: &str, b: &str) -> String {
    format!(
        r#"x=$("$B" {a} 2>&1); y=$("$B" {b} 2>&1); [ -n "$x" ] && [ "$x" = "$y" ] && echo "{name}=same"; "#
    )
}

#[test]
fn describe_call_and_names_without_tool_work_as_tool_does() {
    let home = Home::new(None);
    // 叫 `run` 的工具文件：真命令优先，`tool run` 跑它，不当成别名。
    tool_file(&home, "run", "#!/bin/sh\necho \"real run: $*\"\n");
    let mut command = String::from(r#"B="$LITEMIYU_BIN"; "#);
    for (name, a, b) in [
        ("describe", "tool describe jobs", "tool jobs --help"),
        ("info", "tool info agent", "tool agent --help"),
        ("show", "tool show jobs", "tool jobs --help"),
        ("describeall", "tool describe", "tool --help"),
        ("callhelp", "tool call --help", "tool --help"),
        ("barehelp", "jobs --help", "tool jobs --help"),
        ("bareagent", "agent --help", "tool agent --help"),
        ("askhelp", "ask --help", "help ask"),
    ] {
        command.push_str(&same(name, a, b));
    }
    for (name, args) in [
        ("call", "tool call jobs"),
        ("calljson", r#"tool call jobs '{"action":"list"}'"#),
        ("runfile", "tool run jobs 😀"),
        ("bare", "jobs"),
        ("outside", "jobs"),
    ] {
        let one = wrapped(name, args);
        command.push_str(&match name {
            "outside" => one.replace(r#""$B" jobs"#, r#"env -u LITEMIYU_TOOL_SOCK "$B" jobs"#),
            _ => one,
        });
    }
    let shell = serde_json::json!({"command": command, "description": "写法"}).to_string();
    let got = results(&home, &[("shell", shell)]).remove(0);

    for name in [
        "describe",
        "info",
        "show",
        "describeall",
        "callhelp",
        "barehelp",
        "bareagent",
        "askhelp",
    ] {
        assert!(got.contains(&format!("{name}=same")), "{name}: {got}");
    }
    assert_eq!(part(&got, "call"), "No jobs yet.\ncode=0\n", "{got}");
    assert_eq!(part(&got, "calljson"), "No jobs yet.\ncode=0\n", "{got}");
    assert_eq!(
        part(&got, "runfile"),
        "real run: jobs 😀\ncode=0\n",
        "{got}"
    );
    assert_eq!(part(&got, "bare"), "No jobs yet.\ncode=0\n", "{got}");
    let outside = part(&got, "outside");
    assert!(
        outside.contains("未知命令 'jobs'") && outside.ends_with("code=2\n"),
        "不在会话里照旧：{got}"
    );
    // 会话外面直接跑：照旧是未知命令。
    let out = home.run(&["jobs"], Input::Null);
    assert_eq!(out.code, Some(2), "{out:?}");
    assert!(out.stderr.contains("未知命令 'jobs'"), "{out:?}");
}

#[test]
fn a_command_called_as_a_direct_tool_says_how_to_run_it() {
    let home = Home::new(None);
    tool_file(&home, "hello", "#!/bin/sh\necho 你好😀\n");
    let got = results(
        &home,
        &[
            ("jobs", "{}".to_owned()),
            ("hello", "{}".to_owned()),
            ("agent", "{}".to_owned()),
            ("frob", "{}".to_owned()),
        ],
    );
    for (i, name) in ["jobs", "hello", "agent"].into_iter().enumerate() {
        assert_eq!(
            got[i],
            format!(
                "\"{name}\" is a command of \"$LITEMIYU_BIN\" tool, not a tool called directly. Run \"$LITEMIYU_BIN\" tool {name} --help\n"
            ),
            "{got:?}"
        );
    }
    assert_eq!(got[3], "There is no tool named \"frob\".\n", "{got:?}");
}
