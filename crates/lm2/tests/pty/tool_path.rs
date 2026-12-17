//! `LITEMIYU_TOOL_PATH`（CT-27）：会话进程的环境里冒号隔开的几个目录，和 tools 目录同样对待，插在项目级和全局级之间、照书写的
//! 顺序；空项、相对路径跳过。命令那一头经通道向会话要目录（`list`、`--help`、运行都认），会话起的 shell 拿得到同一个值，经 `tool agent`
//! 派的子代理也查得到。目录名带空格、中文。

use std::path::Path;

use crate::cli::{Home, Input, run, serve, serve_by, stream};
use crate::replies::{calls, says};

/// 放一个工具：`--help` 印 `about`，运行时印 `say` 和收到的每个参数（方括号括起来）。
fn put(dir: &Path, name: &str, about: &str, say: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir).expect("建得了");
    let path = dir.join(name);
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\nif [ \"$1\" = --help ]; then echo '{about}'; exit 0; fi\nprintf '{say}'; for a in \"$@\"; do printf '[%s]' \"$a\"; done; echo\n"
        ),
    )
    .expect("写得进");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("改得了");
}

/// 最后一条工具结果。
fn last_result(raw: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(raw).expect("请求是 JSON");
    v["messages"]
        .as_array()
        .and_then(|m| m.iter().rev().find(|m| m["role"] == "tool"))
        .and_then(|m| m["content"].as_str())
        .unwrap_or_default()
        .to_owned()
}

const LOOK: &str = r#"t() { "$LITEMIYU_BIN" tool "$@"; }; t list; t 同名; t 先后 '参 数' --x; t 乙独有; t 相对; echo "exit=$?"; t --help | grep -A5 '^Tool files'; echo "变量=$LITEMIYU_TOOL_PATH""#;

#[test]
fn the_tool_path_adds_directories_between_the_project_and_the_global_level() {
    let server = serve(vec![
        stream(calls(
            "shell",
            &serde_json::json!({"command": LOOK, "description": "看工具"}).to_string(),
        )),
        stream(says(&["好了😀"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    std::fs::write(home.work.join(".git"), "gitdir: /nonexistent\n").expect("写得进");
    let project = home.work.join(".litemiyu/tools");
    let global = home.data.join("config/tools");
    let a = home.home.join("变量 目录 甲");
    let b = home.home.join("乙");
    put(&project, "同名", "项目级的同名", "项目级的同名");
    put(&a, "同名", "甲的同名", "甲的同名");
    put(&a, "先后", "甲的先后😀", "甲的先后");
    put(&b, "先后", "乙的先后", "乙的先后");
    put(&b, "乙独有", "只在乙里", "乙独有");
    put(&global, "先后", "全局的先后", "全局的先后");
    put(&global, "全局独有", "只在全局", "全局独有");
    put(&home.work.join("rel"), "相对", "相对路径里的", "相对");
    let value = format!("{}::rel:{}:{}", a.display(), b.display(), a.display());
    let mut cmd = home.command(&["ask", "--yes", "看看工具"]);
    cmd.env("LITEMIYU_TOOL_PATH", &value);
    let out = run(&mut cmd, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "{talks:?}");
    let got = last_result(&talks[1]);
    // `list`：各级独有的都在，同名的照先后取一件；相对路径里的不在。
    for line in [
        "同名: 项目级的同名\n",
        "先后: 甲的先后😀\n",
        "乙独有: 只在乙里\n",
        "全局独有: 只在全局\n",
    ] {
        assert!(got.contains(line), "{line} {got}");
    }
    assert!(!got.contains("相对路径里的"), "{got}");
    assert!(
        !got.contains("乙的先后\n") && !got.contains("全局的先后"),
        "{got}"
    );
    // 运行：照同样的先后，参数原样交过去。
    assert!(
        got.contains("项目级的同名\n甲的先后[参 数][--x]\n乙独有\n"),
        "{got}"
    );
    assert!(
        got.contains("this session has no command \"相对\""),
        "{got}"
    );
    assert!(got.contains("exit=2"), "{got}");
    // `--help`：实际的目录，照先后，每个一行（写了两遍的照写的列）。
    let listed = format!(
        "Tool files: a regular file with an execute permission bit in one of these directories is a command named after the file.\n  {} (this project)\n  {} (LITEMIYU_TOOL_PATH)\n  {} (LITEMIYU_TOOL_PATH)\n  {} (LITEMIYU_TOOL_PATH)\n  {} (all projects)\n",
        project.display(),
        a.display(),
        b.display(),
        a.display(),
        global.display()
    );
    assert!(got.contains(&listed), "{got}");
    // 会话起的 shell 拿得到同一个值。
    assert!(got.contains(&format!("变量={value}\n")), "{got}");
}

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";

/// 主会话派一个子代理；子代理列工具、跑变量目录里的那一件，把看到的报回来；主会话收到回报说一句。
fn answer(body: &str) -> String {
    if body.contains(CHILD) {
        return match body.contains("\"tool_call_id\"") {
            true => says(&[&format!("child saw: {}", last_result(body))]),
            false => calls(
                "shell",
                &serde_json::json!({
                    "command": r#""$LITEMIYU_BIN" tool list | grep 变量; "$LITEMIYU_BIN" tool 变量里的 😀"#,
                    "description": "看工具"
                })
                .to_string(),
            ),
        };
    }
    if body.contains("child saw:") {
        return says(&["收到回报。"]);
    }
    if body.contains("\"tool_call_id\"") {
        return says(&["派出去了。"]);
    }
    calls(
        "shell",
        &serde_json::json!({
            "command": r#""$LITEMIYU_BIN" tool agent --description 看工具 '列出工具'"#,
            "description": "派子代理"
        })
        .to_string(),
    )
}

#[test]
fn a_subagent_finds_the_tools_in_the_tool_path() {
    let server = serve_by(|body| stream(answer(body)));
    let home = Home::new(Some(&server.base_url));
    let dir = home.home.join("子代理 也看得到");
    put(&dir, "变量里的", "变量目录里的工具😀", "变量里的");
    let mut cmd = home.command(&["ask", "--yes", "派一个子代理"]);
    cmd.env("LITEMIYU_TOOL_PATH", &dir);
    let out = run(&mut cmd, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("收到回报。"), "{out:?}");
    let talks = server.talks();
    let report = talks
        .iter()
        .find(|t| t.contains(CHILD) && t.contains("\"tool_call_id\""))
        .map(|t| last_result(t))
        .expect("子代理跑过命令");
    assert!(
        report.contains("变量里的: 变量目录里的工具😀\n"),
        "{report}"
    );
    assert!(report.contains("变量里的[😀]\n"), "{report}");
}
