//! ACP 主会话的定时醒来（CT-14）：`schedule_wakeup` 同全屏的「到点继续」——定下了回定下了的那一句、这一轮照常继续；到点时闲着
//! 的自己开一轮（报文同回报叫醒的那一轮，编辑器不用认新的形状），正忙的并进这一轮的下一次请求；一个会话只挂一个，再调换掉，带
//! `stop` 取消。取消、关会话、重开、进程退出见 `wakeup_end.rs`。
//!
//! 60 秒的下限照测试的口子 `LITEMIYU_TEST_WAKEUP_SECOND_MS` 换成 20 毫秒一秒（1.2 秒），不真等。

use std::time::{Duration, Instant};

use lm2_testkit::{Piece, Reply};
use serde_json::Value;

use super::{Editor, prompt};
use crate::cli::{Home, serve_by, stream};
use crate::replies::{calls, says};

/// 换掉「一秒」：60 秒的下限成了 1.2 秒。
pub(super) const SECOND_MS: (&str, &str) = ("LITEMIYU_TEST_WAKEUP_SECOND_MS", "20");

/// 到点那一轮答的。
pub(super) const WOKEN: &str = "醒来看过了✅";

/// 起 `acp`，「一秒」换成 20 毫秒。
pub(super) fn start(home: &Home) -> Editor {
    let mut command = home.command(&["acp"]);
    command.env(SECOND_MS.0, SECOND_MS.1);
    Editor::spawn(command)
}

/// 到点交给模型的那一句（同全屏逐字节）。
pub(super) fn task(id: &str, prompt: &str) -> String {
    format!("<scheduled-task id=\"{id}\">\n{prompt}\n</scheduled-task>\n")
}

/// 请求体里最后一条消息（角色、字）。
pub(super) fn last(body: &str) -> (String, String) {
    let v: Value = serde_json::from_str(body).expect("是 JSON");
    let m = v["messages"]
        .as_array()
        .and_then(|m| m.last())
        .cloned()
        .unwrap_or_default();
    let text = match &m["content"] {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    (m["role"].as_str().unwrap_or("").to_owned(), text)
}

/// 请求体里有几条工具结果。
pub(super) fn tool_results(body: &str) -> usize {
    let v: Value = serde_json::from_str(body).expect("是 JSON");
    v["messages"]
        .as_array()
        .map_or(0, |m| m.iter().filter(|m| m["role"] == "tool").count())
}

/// 到点交来的那一句是这一次请求的最后一条用户消息：闲着开的一轮前面可能带上变了的环境块（环境行的时刻十分钟一档，正好跨过去的
/// 那一次带，同全屏），别的什么都不多。
pub(super) fn assert_task(body: &str, id: &str, said: &str) {
    let (role, text) = last(body);
    assert_eq!(role, "user", "{body}");
    let want = task(id, said);
    assert!(text.ends_with(&want), "到点那一句：{text:?}");
    let before = &text[..text.len() - want.len()];
    assert!(before.is_empty() || before.starts_with("<env"), "{text:?}");
}

/// 读到这个会话说 `text` 的那一条为止，交回路上读到的每一行（含它）。
pub(super) fn read_until_said(editor: &mut Editor, text: &str) -> Vec<Value> {
    let mut lines = Vec::new();
    loop {
        let value = editor.read();
        let hit = value["params"]["update"]["sessionUpdate"] == "agent_message_chunk"
            && value["params"]["update"]["content"]["text"] == text;
        lines.push(value);
        if hit {
            return lines;
        }
    }
}

/// 等到假模型收到 `n` 次对话请求（最多 30 秒）。
pub(super) fn wait_talks(server: &crate::cli::Served, n: usize) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let talks = server.talks();
        if talks.len() >= n || Instant::now() >= deadline {
            return talks;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// 定一次（60 秒，`醒来看 CI 🚀`），定好了说一句，到点那一轮答 [`WOKEN`]。
fn plain(body: &str) -> Reply {
    if body.contains("<scheduled-task") {
        return stream(says(&[WOKEN]));
    }
    if tool_results(body) > 0 {
        return stream(says(&["定好了，先到这里。"]));
    }
    stream(calls(
        "schedule_wakeup",
        r#"{"delay_seconds":60,"prompt":"醒来看 CI 🚀","reason":"等 CI"}"#,
    ))
}

/// 目标 1：调了回定下了的那一句（`set.txt`），不是「用不了」；这一轮照常继续到说完。
#[test]
fn a_wakeup_in_an_acp_session_is_set_and_the_turn_goes_on() {
    let server = serve_by(plain);
    let home = Home::new(Some(&server.base_url));
    let mut editor = start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "十分钟以后看一下 CI"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let talks = server.talks();
    assert!(talks.len() >= 2, "{talks:#?}");
    let (role, result) = last(&talks[1]);
    assert_eq!(role, "tool");
    assert!(result.starts_with("Next iteration at "), "{result}");
    assert!(result.ends_with('.'), "{result}");
    let chunks: Vec<String> = editor
        .updates()
        .iter()
        .filter(|u| u["sessionUpdate"] == "agent_message_chunk")
        .filter_map(|u| u["content"]["text"].as_str().map(str::to_owned))
        .collect();
    assert!(
        chunks.iter().any(|c| c == "定好了，先到这里。"),
        "{chunks:?}"
    );
}

/// 目标 2：到点时闲着，自己开一轮：模型收到的最后一条是那一句（同全屏），回答照常推 `session/update`；这一轮只有通知，没有
/// 新的请求、回答（同回报叫醒的那一轮）。
#[test]
fn a_wakeup_due_while_idle_opens_a_turn_the_editor_sees() {
    let server = serve_by(plain);
    let home = Home::new(Some(&server.base_url));
    let mut editor = start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "十分钟以后看一下 CI"));
    assert_eq!(editor.answer(id)["result"]["stopReason"], "end_turn");
    let lines = read_until_said(&mut editor, WOKEN);
    for line in &lines {
        assert_eq!(line["method"], "session/update", "只有通知：{line}");
        assert!(line.get("id").is_none(), "{line}");
        assert_eq!(line["params"]["sessionId"], session.as_str(), "{line}");
    }
    let talks = server.talks();
    assert_eq!(talks.len(), 3, "到点开了一轮：{talks:#?}");
    assert_task(&talks[2], "t1", "醒来看 CI 🚀");
    assert_eq!(editor.close(), Some(0));
}

/// 定一次，接着前台睡 3 秒（到点落在这中间），看到那一句的说一句。
fn busy(body: &str) -> Reply {
    if body.contains("<scheduled-task") {
        return stream(says(&[WOKEN]));
    }
    match tool_results(body) {
        0 => stream(calls(
            "schedule_wakeup",
            r#"{"delay_seconds":60,"prompt":"顺便看一下日志","reason":"r"}"#,
        )),
        1 => stream(calls(
            "shell",
            r#"{"command":"sleep 3","description":"Wait a bit"}"#,
        )),
        _ => stream(says(&["没看到。"])),
    }
}

/// 目标 3：到点时这一轮还在跑：那一句并进这一轮的下一次请求（排在工具结果后面），不另开一轮。
#[test]
fn a_wakeup_due_during_a_turn_joins_its_next_request() {
    let server = serve_by(busy);
    let home = Home::new(Some(&server.base_url));
    let mut editor = start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "等一会儿"));
    assert_eq!(editor.answer(id)["result"]["stopReason"], "end_turn");
    let talks = server.talks();
    assert_eq!(talks.len(), 3, "{talks:#?}");
    assert_task(&talks[2], "t1", "顺便看一下日志");
    let v: Value = serde_json::from_str(&talks[2]).expect("JSON");
    let messages = v["messages"].as_array().expect("有消息");
    assert_eq!(
        messages[messages.len() - 2]["role"],
        "tool",
        "排在工具结果后面"
    );
    // 不另开一轮：再等过到点以后一阵，没有第四次请求。
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(server.talks().len(), 3, "没有另开一轮");
    assert_eq!(editor.close(), Some(0));
}

/// 定一次以后，这一轮最后一次请求的回答等 2.5 秒才来：到点落盘发生在这一次请求发出以后，那一句没被任何请求带上。
fn late(body: &str) -> Reply {
    if body.contains("<scheduled-task") {
        return stream(says(&[WOKEN]));
    }
    if tool_results(body) > 0 {
        let answer = says(&["这一轮说完了。"]).into_bytes();
        return Reply::stream(vec![
            Piece::HoldHead(Duration::from_millis(2500)),
            Piece::Bytes(answer),
        ]);
    }
    stream(calls(
        "schedule_wakeup",
        r#"{"delay_seconds":60,"prompt":"别丢了这一句","reason":"r"}"#,
    ))
}

/// 目标 3 的边角：到点落盘在这一轮最后一次请求发出以后：这一轮结束后补开一轮，那一句不丢。
#[test]
fn a_wakeup_due_after_the_last_request_of_a_turn_opens_one_more() {
    let server = serve_by(late);
    let home = Home::new(Some(&server.base_url));
    let mut editor = start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "定一下"));
    assert_eq!(editor.answer(id)["result"]["stopReason"], "end_turn");
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "这一轮只有两次请求：{talks:#?}");
    assert!(!talks[1].contains("<scheduled-task"), "那一句没被带上");
    read_until_said(&mut editor, WOKEN);
    let talks = server.talks();
    assert_eq!(talks.len(), 3, "{talks:#?}");
    assert_task(&talks[2], "t1", "别丢了这一句");
    assert_eq!(editor.close(), Some(0));
}

/// 没挂着时不带 `prompt` 调、带 `甲` 定 60 秒、再带 `乙` 改成 120 秒，说一句。
fn twice(body: &str) -> Reply {
    if body.contains("<scheduled-task") {
        return stream(says(&[WOKEN]));
    }
    let args = match tool_results(body) {
        0 => r#"{"delay_seconds":60,"reason":"r"}"#,
        1 => r#"{"delay_seconds":60,"prompt":"甲","reason":"r"}"#,
        2 => r#"{"delay_seconds":120,"prompt":"乙","reason":"r"}"#,
        _ => return stream(says(&["定了两次。"])),
    };
    stream(calls("schedule_wakeup", args))
}

/// 目标 4：一个会话只挂一个：再调一次换时刻、换那句话，只到点一次；没挂着时不带 `prompt` 回 `prompt is required…`（同全屏）。
#[test]
fn one_wakeup_per_acp_session_and_the_next_call_replaces_it() {
    let server = serve_by(twice);
    let home = Home::new(Some(&server.base_url));
    let mut editor = start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "定两次"));
    assert_eq!(editor.answer(id)["result"]["stopReason"], "end_turn");
    let talks = server.talks();
    assert_eq!(
        last(&talks[1]).1,
        "prompt is required when no loop is running in this session."
    );
    read_until_said(&mut editor, WOKEN);
    let talks = server.talks();
    assert_eq!(talks.len(), 5, "{talks:#?}");
    assert_task(&talks[4], "t1", "乙");
    std::thread::sleep(Duration::from_millis(1500));
    let talks = server.talks();
    assert_eq!(talks.len(), 5, "只到点一次");
    assert!(!talks.iter().any(|b| b.contains("甲\\n</scheduled-task>")));
    assert_eq!(editor.close(), Some(0));
}

/// 定 60 秒，再带 `stop` 取消，说一句。
fn stopped(body: &str) -> Reply {
    if body.contains("<scheduled-task") {
        return stream(says(&[WOKEN]));
    }
    match tool_results(body) {
        0 => stream(calls(
            "schedule_wakeup",
            r#"{"delay_seconds":60,"prompt":"丙","reason":"r"}"#,
        )),
        1 => stream(calls("schedule_wakeup", r#"{"stop":true}"#)),
        _ => stream(says(&["取消了。"])),
    }
}

/// 目标 4：带 `stop` 取消：回 `Loop stopped.`，到点以后什么都不来。
#[test]
fn stop_cancels_the_wakeup_of_an_acp_session() {
    let server = serve_by(stopped);
    let home = Home::new(Some(&server.base_url));
    let mut editor = start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "定了又取消"));
    assert_eq!(editor.answer(id)["result"]["stopReason"], "end_turn");
    let talks = server.talks();
    assert_eq!(talks.len(), 3, "{talks:#?}");
    assert_eq!(last(&talks[2]).1, "Loop stopped.");
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(server.talks().len(), 3, "取消了的不再到点");
    assert_eq!(editor.close(), Some(0));
}
