//! `tool list` 和 `--help`（CT-9h，项目主人定的说明）：`tool list` 每件命令一行，只有说明的第一行；`--help` 是完整的说明。

use crate::cli::{Home, serve, stream};
use crate::replies::{calls, says};

/// 跑一遍 `ask --yes`：模型调一次 `shell` 跑 `command`，再说一句；交回那次 `shell` 交给模型的结果。
fn shell_result(home: &Home, command: &str) -> String {
    let server = serve(vec![
        stream(calls(
            "shell",
            &serde_json::json!({"command": command, "description": "列"}).to_string(),
        )),
        stream(says(&["好了😀"])),
    ]);
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\ninputs = [\"text\", \"image\"]\n\n[models]\nchat = \"fake/m1\"\n",
        server.base_url
    ));
    let out = home.run(&["ask", "--yes", "列一下工具"], crate::cli::Input::Null);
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

/// 两个标记之间的那一段。
fn between<'a>(text: &'a str, from: &str, to: &str) -> &'a str {
    let start = text
        .find(from)
        .unwrap_or_else(|| panic!("有 {from}: {text}"))
        + from.len();
    let len = text[start..]
        .find(to)
        .unwrap_or_else(|| panic!("有 {to}: {text}"));
    &text[start..start + len]
}

/// `tool list`：会话的每件命令一行，名字和说明的第一行，说明的第一行是一句话；原生的三件不在里面。`--help` 里是完整的说明。
#[test]
fn the_list_has_one_line_per_command_with_only_the_first_line() {
    let home = Home::new(None);
    let command = r#"B="$LITEMIYU_BIN"; echo "<list>"; "$B" tool list; echo "</list>"; echo "<send>"; "$B" tool send_message --help; echo "</send>"; echo "<agent>"; "$B" tool agent --help; echo "</agent>""#;
    let got = shell_result(&home, command);
    assert_eq!(
        between(&got, "<list>\n", "</list>"),
        "history: Search earlier parts of this conversation.\n\
         jobs: List, read or stop background jobs.\n\
         send_message: Send a message to another session.\n\
         session_usage: Show token usage, cost and context fill.\n\
         sessions: List your other sessions.\n\
         agent: Start a subagent.\n\
         apply_patch: Apply a patch to files.\n",
        "{got}"
    );
    let send = between(&got, "<send>\n", "</send>");
    assert!(
        send.contains(
            "\n\nSend a message to another session.\nAn idle session starts a turn with it; a closed one receives it when reopened.\n\nParameters:\n"
        ),
        "{send}"
    );
    let agent = between(&got, "<agent>\n", "</agent>");
    assert!(
        agent.contains(
            "\n\nStart a subagent.\nIt runs on its own and reports to this session when it finishes.\n\nParameters:\n"
        ),
        "{agent}"
    );
    assert!(
        agent.contains("  --fork <boolean>\n      Start from a copy of this conversation.\n"),
        "{agent}"
    );
}
