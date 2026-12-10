//! ACP 载入一个收件目录里有信的会话（2026-11-28 帮手九十二，C-13）：下一句话以前把信收进日志、进这一次请求，信删掉。

use serde_json::json;

use super::{Editor, prompt};
use crate::cli::{Home, Input, serve, stream};
use crate::held::{letter_call, letters};
use crate::replies::says;

#[test]
fn a_loaded_session_reads_its_letters_before_the_next_prompt() {
    let server = serve(vec![stream(says(&["乙在"]))]);
    let home = Home::new(Some(&server.base_url));
    let out = home.run(&["ask", "我是乙"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let b = home.sessions().pop().expect("乙开好了");
    let server = serve(vec![
        stream(letter_call(&b)),
        stream(says(&["发了"])),
        stream(says(&["收到甲的话了"])),
    ]);
    home.write_config(&crate::cli::config(&server.base_url));
    let out = home.run(&["ask", "--yes", "给乙留一句"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(letters(&home, &b), 1, "信留在乙的收件目录里");

    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    editor.answer(id);
    let cwd = home.work.display().to_string();
    let id = editor.request(
        "session/load",
        json!({"sessionId": b, "cwd": cwd, "mcpServers": []}),
    );
    let loaded = editor.answer(id);
    assert!(loaded.get("result").is_some(), "{loaded}");
    let id = editor.request("session/prompt", prompt(&b, "接着说一句 🙂"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let talk = server.talks().pop().expect("乙说了");
    assert!(
        talk.contains("从甲来的话：CI 绿了 🎉\\n</session-message>\\n接着说一句 🙂"),
        "这一次请求里带着甲的话：{talk}"
    );
    assert_eq!(letters(&home, &b), 0, "读完的信删掉了");
    assert_eq!(editor.close(), Some(0));
}
