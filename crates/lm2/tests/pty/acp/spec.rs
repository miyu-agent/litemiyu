//! 比旧程序多补的几样（规范 v1，schema 1.32.0，帮手十九）：`$/cancel_request` 取消在答的那一句、取消时收起开着的表单、
//! 没接上的 MCP 服务报成 `notice`、压缩报成 `compaction_update`（后两样只在编辑器握手时声明了才报）。以前照旧程序补的「权限
//! 确认到点没人答替人拒」随要人确认的那一套 2026-12-05 去掉了（RM-1）。

use serde_json::{Value, json};

use super::{Editor, kinds, prompt};
use crate::cli::{Home, serve, stream};
use crate::replies::says;

/// 握手（带着 `capabilities`）、开一个会话（带着 `servers`），交回会话编号。
fn open(editor: &mut Editor, home: &Home, capabilities: Value, servers: Value) -> String {
    let id = editor.request(
        "initialize",
        json!({"protocolVersion": 1, "clientCapabilities": capabilities}),
    );
    editor.answer(id);
    let id = editor.request(
        "session/new",
        json!({"cwd": home.work.display().to_string(), "mcpServers": servers}),
    );
    let made = editor.answer(id);
    made["result"]["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("有会话编号：{made}"))
        .to_string()
}

#[test]
fn cancel_request_on_the_prompt_ends_it_as_cancelled() {
    // 模型问人的一步停在等人答上（以前借的是对方 agent 要的确认，RM-1 去掉了）：编辑器用协议的 `$/cancel_request` 取消那个
    // `session/prompt`，不答表单。
    let asked = r#"{"questions":[{"question":"叫什么名字？😀"}]}"#;
    let server = serve(vec![
        stream(crate::replies::calls("ask_user", asked)),
        stream(says(&["好。"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let mut editor = Editor::start(&home);
    let forms = json!({"elicitation": {"form": {}}});
    let session = open(&mut editor, &home, forms, json!([]));
    let id = editor.request("session/prompt", prompt(&session, "问我"));
    editor.asked("elicitation/create");
    // 说的不是在答的请求的不理。
    editor.write(&json!({
        "jsonrpc": "2.0", "method": "$/cancel_request", "params": {"requestId": 999}
    }));
    editor.write(&json!({
        "jsonrpc": "2.0", "method": "$/cancel_request", "params": {"requestId": id}
    }));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "cancelled", "{done}");
    // 会话照常能说下一句。
    let id = editor.request("session/prompt", prompt(&session, "算了"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn cancelling_while_a_form_is_open_withdraws_the_form() {
    let asked = r#"{"questions":[{"question":"叫什么名字？"}]}"#;
    let server = serve(vec![
        stream(crate::replies::calls("ask_user", asked)),
        stream(says(&["好。"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let mut editor = Editor::start(&home);
    let forms = json!({"elicitation": {"form": {}}});
    let session = open(&mut editor, &home, forms, json!([]));
    let id = editor.request("session/prompt", prompt(&session, "问我"));
    let form = editor.asked("elicitation/create");
    editor.write(&json!({
        "jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}
    }));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "cancelled", "{done}");
    let withdrawn: Vec<&Value> = editor
        .seen
        .iter()
        .filter(|seen| seen["method"] == "$/cancel_request")
        .collect();
    assert_eq!(withdrawn.len(), 1, "{:?}", editor.seen);
    assert_eq!(withdrawn[0]["params"]["requestId"], form["id"]);
    assert!(withdrawn[0].get("id").is_none(), "是通知");
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn servers_that_are_not_connected_become_a_notice_only_when_the_editor_shows_notices() {
    let old = json!([{"type": "sse", "name": "old one", "url": "https://example.invalid/sse", "headers": []}]);
    let home = Home::new(Some("http://127.0.0.1:9/v1"));
    for shows in [true, false] {
        let mut editor = Editor::start(&home);
        let capabilities = match shows {
            true => json!({"session": {"notices": {}}}),
            false => json!({}),
        };
        open(&mut editor, &home, capabilities, old.clone());
        // 会话开好以后的几条通知（斜杠命令的清单在 `notice` 前面）。
        let mut updates = Vec::new();
        loop {
            let value = editor.read();
            let update = value["params"]["update"].clone();
            let commands = update["sessionUpdate"] == "available_commands_update";
            updates.push(update);
            if commands {
                break;
            }
        }
        if shows {
            let notice = editor.read();
            let update = &notice["params"]["update"];
            assert_eq!(update["sessionUpdate"], "notice", "{notice}");
            assert_eq!(update["severity"], "warning");
            assert!(
                update["title"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("old one"),
                "{notice}"
            );
        }
        let id = editor.request("session/list", json!({}));
        editor.answer(id);
        assert!(
            editor
                .seen
                .iter()
                .all(|seen| seen["params"]["update"]["sessionUpdate"] != "notice"),
            "没声明的不报，声明了的只报一条：{:?}",
            editor.seen
        );
        assert!(updates.iter().all(|u| u["sessionUpdate"] != "notice"));
        assert_eq!(editor.close(), Some(0));
    }
}

#[test]
fn compaction_is_reported_as_one_entry_when_the_editor_shows_compactions() {
    let server = serve(vec![
        stream(says(&["记住了。"])),
        stream(says(&["好。"])),
        stream(says(&["摘要"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let mut editor = Editor::start(&home);
    let capabilities = json!({"session": {"compaction": {}}});
    let session = open(&mut editor, &home, capabilities, json!([]));
    // 头一句很长（约 2 万 token，压缩要留下的最近那一截装不下它），第二句短：头一句压得掉。
    let long = format!("暗号是蓝莓。{}", "很长的一段话。".repeat(4000));
    for said in [long.as_str(), "好"] {
        let id = editor.request("session/prompt", prompt(&session, said));
        editor.answer(id);
    }
    editor.updates();
    let id = editor.request("session/prompt", prompt(&session, "/compact"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let updates = editor.updates();
    assert_eq!(
        kinds(&updates),
        [
            "compaction_update",
            "compaction_update",
            "agent_message_chunk"
        ],
        "{updates:?}"
    );
    assert_eq!(updates[0]["status"], "in_progress");
    assert_eq!(updates[1]["status"], "completed");
    assert_eq!(updates[0]["compactionId"], updates[1]["compactionId"]);
    assert!(updates[0]["compactionId"].is_string());
    assert_eq!(editor.close(), Some(0));
}
