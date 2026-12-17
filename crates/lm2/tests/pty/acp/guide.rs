//! ACP 的会话（EG-1）：默认预设下头一句前面也有「工具使用教学」那一块，原文同 `tool_guide.rs` 的 [`GUIDE`]，接在模型那一行后面。

use super::{Editor, prompt};
use crate::cli::{Home, serve, stream};
use crate::replies::says;
use crate::tool_guide::GUIDE;

#[test]
fn an_acp_session_gets_the_guide() {
    let server = serve(vec![stream(says(&["在。"])), stream(says(&["标题"]))]);
    let home = Home::new(Some(&server.base_url));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "你好😀"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let body: serde_json::Value = serde_json::from_str(&server.talks()[0]).expect("是 JSON");
    let said = body["messages"]
        .as_array()
        .and_then(|all| all.iter().find(|m| m["role"] == "user"))
        .and_then(|m| m["content"].as_str())
        .expect("有一句 user")
        .to_owned();
    assert_eq!(said.matches(GUIDE).count(), 1, "{said}");
    assert!(
        said.contains(&format!(
            "<model provider=\"fake\" name=\"m1\" effort=\"default\"/>\n{GUIDE}<memory folder=\""
        )),
        "{said}"
    );
    assert_eq!(editor.close(), Some(0));
}

/// 预设关了 `shell`（EG-2）：ACP 的会话里也没有那一块。
#[test]
fn an_acp_session_without_the_shell_has_no_guide() {
    let server = serve(vec![stream(says(&["在。"])), stream(says(&["标题"]))]);
    let home = Home::new(None);
    home.write_config(&format!(
        "{}\n[sessions]\ndefault = \"x\"\n\n[presets.x]\nunlisted = \"on\"\n\n[presets.x.features]\nshell = false\n",
        crate::cli::config(&server.base_url)
    ));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "你好😀"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let body: serde_json::Value = serde_json::from_str(&server.talks()[0]).expect("是 JSON");
    let said = body["messages"]
        .as_array()
        .and_then(|all| all.iter().find(|m| m["role"] == "user"))
        .and_then(|m| m["content"].as_str())
        .expect("有一句 user")
        .to_owned();
    assert!(!said.contains(GUIDE), "{said}");
    assert!(
        said.ends_with("<model provider=\"fake\" name=\"m1\" effort=\"default\"/>\n你好😀"),
        "{said}"
    );
    assert_eq!(editor.close(), Some(0));
}
