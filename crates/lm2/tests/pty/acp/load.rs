//! `acp.rs` 的第二截（旧文件第 466～724 行，原样挪来）：载入旧会话、提问、改文件。

use serde_json::{Value, json};

use super::{Editor, kinds, prompt};
use crate::cli::{Home, serve, stream};
use crate::replies::{calls, says};

#[test]
fn loading_a_session_replays_it_in_order_and_the_talk_goes_on() {
    let server = serve(vec![
        stream(calls("read", r#"{"file_path":"notes.txt"}"#)),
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

/// 模型问两道题（一道单选、一道自己写），再说一句。
fn ask_then_say() -> Vec<lm2_testkit::Reply> {
    let asked = r#"{"questions":[{"question":"用哪种颜色？","header":"颜色","options":[{"label":"紫色"},{"label":"绿色"}]},{"question":"叫什么名字？"}]}"#;
    vec![stream(calls("ask_user", asked)), stream(says(&["好。"]))]
}

#[test]
fn questions_become_a_form_when_the_editor_can_show_one() {
    let server = serve(ask_then_say());
    let home = Home::new(Some(&server.base_url));
    let mut editor = Editor::start(&home);
    let id = editor.request(
        "initialize",
        json!({"protocolVersion": 1, "clientCapabilities": {"elicitation": {"form": {}}}}),
    );
    editor.answer(id);
    let id = editor.request(
        "session/new",
        json!({"cwd": home.work.display().to_string(), "mcpServers": []}),
    );
    let session = editor.answer(id)["result"]["sessionId"]
        .as_str()
        .expect("有会话编号")
        .to_string();
    let id = editor.request("session/prompt", prompt(&session, "问我"));
    let asked = editor.asked("elicitation/create");
    let params = &asked["params"];
    assert_eq!(params["sessionId"], session.as_str());
    assert_eq!(params["mode"], "form");
    assert_eq!(params["message"], "请回答下面几个问题");
    let fields = &params["requestedSchema"]["properties"];
    assert_eq!(fields["q1"]["enum"], json!(["紫色", "绿色"]), "{asked}");
    assert_eq!(fields["q1"]["title"], "颜色");
    assert_eq!(fields["q1"]["description"], "用哪种颜色？");
    assert_eq!(fields["q1_other"]["type"], "string", "有选项的也能自己写");
    assert_eq!(fields["q2"]["type"], "string");
    assert!(fields["q2"].get("enum").is_none() && fields.get("q2_other").is_none());
    editor.write(&json!({
        "jsonrpc": "2.0",
        "id": asked["id"],
        "result": {"action": "accept", "content": {"q1": "紫色", "q2": "小明"}}
    }));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let talks = server.talks();
    assert!(
        talks[1].contains("紫色") && talks[1].contains("小明"),
        "答的交回给模型：{}",
        talks[1]
    );
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn questions_go_unanswered_when_the_editor_has_no_forms_or_the_form_is_declined() {
    // 编辑器没说能弹表单：不发 elicitation/create，每道题都不答，这一轮照常结束。
    let server = serve(ask_then_say());
    let home = Home::new(Some(&server.base_url));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "问我"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    assert!(
        editor
            .seen
            .iter()
            .all(|seen| seen["method"] != "elicitation/create"),
        "没说能弹的不发"
    );
    assert!(!server.talks()[1].contains("小明"));
    assert_eq!(editor.close(), Some(0));
    // 能弹、人关掉了：也照没答交，不卡住。
    let server = serve(ask_then_say());
    let home = Home::new(Some(&server.base_url));
    let mut editor = Editor::start(&home);
    let id = editor.request(
        "initialize",
        json!({"protocolVersion": 1, "clientCapabilities": {"elicitation": {"form": {}}}}),
    );
    editor.answer(id);
    let id = editor.request(
        "session/new",
        json!({"cwd": home.work.display().to_string(), "mcpServers": []}),
    );
    let session = editor.answer(id)["result"]["sessionId"]
        .as_str()
        .expect("有会话编号")
        .to_string();
    let id = editor.request("session/prompt", prompt(&session, "问我"));
    let asked = editor.asked("elicitation/create");
    editor.write(&json!({"jsonrpc": "2.0", "id": asked["id"], "result": {"action": "decline"}}));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn file_tools_report_the_file_and_edits_report_the_change() {
    let edit = r#"{"file_path":"notes.txt","edits":[{"old_string":"hello","new_string":"world"}]}"#;
    let write = r#"{"file_path":"new.txt","content":"abc\n"}"#;
    let server = serve(vec![
        stream(calls("read", r#"{"file_path":"notes.txt"}"#)),
        stream(calls("edit", edit)),
        stream(calls("write", write)),
        stream(says(&["改好了。"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    std::fs::write(home.work.join("notes.txt"), "hello\n").expect("写得进");
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "把 hello 改成 world"));
    // 改文件、写文件要不要确认照会话的权限走：问了的都允许这一次。
    let done = loop {
        let value = editor.read();
        if value["method"] == "session/request_permission" {
            editor.write(&json!({
                "jsonrpc": "2.0",
                "id": value["id"],
                "result": {"outcome": {"outcome": "selected", "optionId": "allow_once"}}
            }));
        } else if value.get("method").is_none() && value["id"] == id {
            break value;
        } else {
            editor.seen.push(value);
        }
    };
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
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
    assert_eq!(
        std::fs::read_to_string(home.work.join("notes.txt")).expect("读得出"),
        "world\n"
    );
    assert_eq!(editor.close(), Some(0));
}
