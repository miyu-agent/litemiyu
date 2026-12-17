//! CT-11：总的 `tool --help` 后面写工具文件的约定，两级目录写这个会话实际的路径。会话的工作目录是有 `.git` 的目录（名字带中文、
//! 空格）下面的子目录：项目级写的是有 `.git` 的那一层，不是工作目录；全局级是数据目录（`LITEMIYU_HOME`）的配置目录下的 `tools`。

use crate::cli::{Home, Input, config, run, serve, stream};
use crate::replies::{calls, says};

#[test]
fn tool_help_names_this_session_s_tools_directories() {
    let server = serve(vec![
        stream(calls(
            "shell",
            &serde_json::json!({"command": r#""$LITEMIYU_BIN" tool --help; echo "exit=$?""#, "description": "看说明"})
                .to_string(),
        )),
        stream(says(&["好了😀"])),
    ]);
    let home = Home::new(None);
    home.write_config(&config(&server.base_url));
    let root = home.work.join("我的 项目");
    let deep = root.join("src").join("子目录");
    std::fs::create_dir_all(&deep).expect("建得了");
    std::fs::write(root.join(".git"), "gitdir: /nonexistent\n").expect("写得进");
    let mut cmd = home.command(&["ask", "--yes", "看看工具"]);
    cmd.current_dir(&deep);
    let out = run(&mut cmd, Input::Null);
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
    let project = root.join(".litemiyu/tools");
    let global = home.data.join("config/tools");
    assert!(
        got.contains(&format!(
            "is a command named after the file.\n  {} (this project)\n  the absolute paths in LITEMIYU_TOOL_PATH, separated by colons (empty for this session)\n  {} (all projects)\nWhen two commands share a name,",
            project.display(),
            global.display()
        )),
        "{got}"
    );
    assert!(
        !got.contains(&deep.join(".litemiyu").display().to_string()),
        "{got}"
    );
    assert!(got.contains("exit=0"), "{got}");
}
