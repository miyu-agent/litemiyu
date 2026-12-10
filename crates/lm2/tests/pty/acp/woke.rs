//! 后台命令的回报叫醒她（2026-11-27 帮手四十三，期望照发行版 2026.11.2 同一个场景）：这一句答完以后，派出去的命令报回来，
//! 不等编辑器再说话就开一轮，回答照常推 `agent_message_chunk`。

use serde_json::Value;

use super::{Editor, prompt};
use crate::cli::{Home, serve, stream};
use crate::replies::{calls, says};

#[test]
fn a_background_report_wakes_a_new_turn_and_its_answer_reaches_the_editor() {
    let server = serve(vec![
        stream(calls(
            "shell",
            r#"{"command":"sleep 1; echo hi","description":"Quick","run_in_background":true}"#,
        )),
        stream(says(&["派出去了。"])),
        stream(says(&["回报收到了。"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "跑一下"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    // 回报叫醒的那一轮没有请求要回：读到它的回答为止。
    let said = |u: &Value| {
        u["params"]["update"]["sessionUpdate"] == "agent_message_chunk"
            && u["params"]["update"]["content"]["text"] == "回报收到了。"
    };
    loop {
        let value = editor.read();
        if said(&value) {
            break;
        }
    }
    let talks = server.talks();
    assert_eq!(talks.len(), 3, "回报叫醒的那一轮发了请求");
    assert!(
        talks[2].contains(r#"<command-ended job=\"j1\" title=\"Quick\" reason=\"exited\">"#),
        "{}",
        talks[2]
    );
}
