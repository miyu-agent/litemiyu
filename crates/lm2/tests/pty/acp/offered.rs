//! ACP 的会话照默认预设开（`sessions.default`），预设里没有的工具模型硬调了也不跑（帮手四十五，2026-11-27；同旧内核照工具面查，
//! `offered.rs` 那几条的 ACP 版）。

use serde_json::json;

use super::{Editor, prompt};
use crate::cli::Home;
use crate::replies::{calls, says};
use crate::support::served_by;

/// 调 `shell` 建一个 `RAN`；看到工具结果的照它说 `refused` 或 `ran`。
fn shell_touch(body: &str) -> String {
    if !body.contains(r#""role":"tool""#) {
        return calls("shell", r#"{"command":"touch RAN","description":"Touch"}"#);
    }
    match body.contains(r#"There is no tool named \"shell\""#) {
        true => says(&["refused"]),
        false => says(&["ran"]),
    }
}

#[test]
fn a_bare_default_preset_keeps_the_model_from_running_a_command() {
    let base_url = served_by(shell_touch);
    let home = Home::new(Some(&base_url));
    home.write_config(&(crate::cli::config(&base_url) + "\n[sessions]\ndefault = \"bare\"\n"));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "go"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let updates = editor.updates();
    let said: String = updates
        .iter()
        .filter(|u| u["sessionUpdate"] == "agent_message_chunk")
        .filter_map(|u| u["content"]["text"].as_str())
        .collect();
    assert_eq!(said, "refused", "{updates:?}");
    let failed = updates
        .iter()
        .any(|u| u["sessionUpdate"] == "tool_call_update" && u["status"] == json!("failed"));
    assert!(failed, "那一步报成没做成：{updates:?}");
    assert!(!home.work.join("RAN").exists(), "命令没跑");
    assert_eq!(editor.close(), Some(0));
}
