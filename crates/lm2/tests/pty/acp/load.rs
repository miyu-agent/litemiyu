//! `acp.rs` 的第二截（旧文件第 466～724 行，原样挪来）：载入旧会话、提问、改文件。

use serde_json::{Value, json};

use super::{Editor, kinds, prompt};
use crate::cli::{Home, serve, stream};
use crate::replies::{calls, says};

#[test]
fn loading_a_session_replays_it_in_order_and_the_talk_goes_on() {
    let server = serve(vec![
        stream(calls("view", r#"{"path":"notes.txt"}"#)),
        stream(says(&["笔记里写着 hello。"])),
        stream(says(&["还是 hello。"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    std::fs::write(home.work.join("notes.txt"), "hello\n").expect("写得进");
    let mut first = Editor::start(&home);
    let session = first.session(&home);
    let id = first.request("session/prompt", prompt(&session, "看看 notes.txt"));
    first.answer(id);
    assert_eq!(first.close(), Some(0));

    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    let hello = editor.answer(id);
    assert_eq!(hello["result"]["agentCapabilities"]["loadSession"], true);
    let cwd = home.work.display().to_string();
    // 没有的会话照「找不到」回；编号不像编号的也是。
    for missing in ["01a207b5-c771-7633-99be-5508822ebe5c", "../../etc"] {
        let id = editor.request(
            "session/load",
            json!({"sessionId": missing, "cwd": cwd, "mcpServers": []}),
        );
        let bad = editor.answer(id);
        assert_eq!(bad["error"]["code"], -32002, "{bad}");
    }
    let id = editor.request(
        "session/load",
        json!({"sessionId": session, "cwd": cwd, "mcpServers": []}),
    );
    let loaded = editor.answer(id);
    assert_eq!(
        loaded["result"]["configOptions"][0]["id"], "model",
        "载入的回答里带着配置项：{loaded}"
    );
    let updates = editor.updates();
    assert_eq!(
        kinds(&updates),
        [
            "user_message_chunk",
            "tool_call",
            "tool_call_update",
            "agent_message_chunk"
        ],
        "回答以前就照先后重放完了：{updates:?}"
    );
    assert_eq!(updates[0]["content"]["text"], "看看 notes.txt");
    assert_eq!(updates[3]["content"]["text"], "笔记里写着 hello。");
    // 已经开在这条连接上的再载入一次：照样重放一遍，回空的结果（编辑器重画对话时会这样做）。
    let id = editor.request(
        "session/load",
        json!({"sessionId": session, "cwd": cwd, "mcpServers": []}),
    );
    let again = editor.answer(id);
    assert_eq!(
        again["result"]["configOptions"][0]["id"], "model",
        "{again}"
    );
    let updates = editor.updates();
    assert_eq!(
        kinds(&updates),
        [
            "user_message_chunk",
            "tool_call",
            "tool_call_update",
            "agent_message_chunk"
        ],
        "{updates:?}"
    );
    // 接着说：模型看得到以前说过的。
    let id = editor.request("session/prompt", prompt(&session, "再说一遍"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let talks = server.talks();
    let last = talks.last().expect("有请求");
    assert!(
        last.contains("看看 notes.txt") && last.contains("再说一遍"),
        "{last}"
    );
    assert_eq!(home.sessions().len(), 1, "还是那一个会话");
    assert_eq!(editor.close(), Some(0));
}

/// CT-3a 起模型没有原生的 `read`、`edit`、`write`（读文件用 `view` 或 shell，改文件走 `litemiyu tool apply_patch`，ACP 照内层调用
/// 报归 CT-5）：这里载入改前的程序照原来这一条真跑出来的会话（`old_files.rs` 的 [`crate::old_files::ACP`]：`read`、`edit`、
/// `write` 各一步），验重放时报的位置、对比照原样。
#[test]
fn file_tools_report_the_file_and_edits_report_the_change() {
    let server = serve(vec![]);
    let home = Home::new(Some(&server.base_url));
    // 旧会话跑完时工作目录里留下的那两个文件。
    std::fs::write(home.work.join("notes.txt"), "world\n").expect("写得进");
    std::fs::write(home.work.join("new.txt"), "abc\n").expect("写得进");
    crate::old_files::ACP.place(&home);
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    editor.answer(id);
    let cwd = home.work.display().to_string();
    let id = editor.request(
        "session/load",
        json!({"sessionId": crate::old_files::ACP.id, "cwd": cwd, "mcpServers": []}),
    );
    let loaded = editor.answer(id);
    assert!(loaded.get("error").is_none(), "{loaded}");
    let work = home.work.canonicalize().expect("在");
    let notes = work.join("notes.txt").display().to_string();
    let fresh = work.join("new.txt").display().to_string();
    let updates = editor.updates();
    let started: Vec<&Value> = updates
        .iter()
        .filter(|update| update["sessionUpdate"] == "tool_call")
        .collect();
    assert_eq!(started.len(), 3, "{updates:?}");
    let (read, edit, write) = (started[0], started[1], started[2]);
    assert_eq!(
        read["locations"],
        json!([{"path": notes}]),
        "相对路径补成了绝对的"
    );
    assert_eq!(read["rawInput"]["file_path"], "notes.txt", "参数原样交了");
    assert!(read.get("content").is_none(), "读文件没有对比");
    assert_eq!(edit["kind"], "edit");
    assert_eq!(edit["locations"], json!([{"path": notes}]));
    assert_eq!(
        edit["content"],
        json!([{"type": "diff", "path": notes, "oldText": "hello", "newText": "world"}])
    );
    assert_eq!(write["locations"], json!([{"path": fresh}]));
    assert_eq!(
        write["content"],
        json!([{"type": "diff", "path": fresh, "oldText": null, "newText": "abc\n"}])
    );
    // 做成了的那一步收尾时不带内容：带了会把开头报的对比整个换掉。
    let edited = updates
        .iter()
        .find(|update| {
            update["sessionUpdate"] == "tool_call_update"
                && update["toolCallId"] == edit["toolCallId"]
        })
        .expect("改的那一步有收尾");
    assert_eq!(edited["status"], "completed", "{updates:?}");
    assert!(edited.get("content").is_none(), "{edited}");
    assert!(server.talks().is_empty(), "载入不发请求");
    assert_eq!(editor.close(), Some(0));
}
