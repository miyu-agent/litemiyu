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

/// CT-9j 回报叫醒的那一轮在等模型时等的文件、测试放的文件（在工作目录里）。
const WOKEN: &str = "woken-queue";
const GO: &str = "go-queue";

/// 跑一下：后台跑一条一秒后结束的命令（这一句答完以后才结束，好叫醒一轮）；命令结束叫醒的那一轮先放一个文件、等测试放文件再答；「第二句」照常答。
fn queued_fake(body: &str) -> Vec<crate::support::Stream> {
    use crate::support::Stream;
    let json: Value = serde_json::from_str(body).unwrap_or_default();
    let last = json["messages"]
        .as_array()
        .and_then(|m| m.last())
        .cloned()
        .unwrap_or_default();
    let text = last["content"].to_string();
    let work = crate::agents_effort::cwd(body);
    if last["role"] == "tool" {
        return vec![Stream::Send(says(&["派出去了。"]))];
    }
    if text.contains("第二句") {
        return vec![Stream::Send(says(&["第二句答了。"]))];
    }
    if text.contains("<command-ended") {
        let mut streams = Vec::new();
        if let Some(work) = work {
            streams.push(Stream::Touch(work.join(WOKEN)));
            streams.push(Stream::Until(work.join(GO)));
        }
        streams.push(Stream::Send(says(&["回报收到了。"])));
        return streams;
    }
    vec![Stream::Send(calls(
        "shell",
        r#"{"command":"sleep 1; echo hi","description":"Quick","run_in_background":true}"#,
    ))]
}

/// CT-9j：回报叫醒的那一轮还在跑时编辑器说的话不回「还在忙」，排在那一轮后面（同全屏）：那一轮答完接着答这一句，这一句答完
/// 才回 `session/prompt`。以前回 -32600「这个会话的上一句还没有答完」。
#[test]
fn a_prompt_during_a_woken_turn_waits_for_it_and_is_answered_after() {
    let home = Home::new(Some(&crate::support::served_by_streams(queued_fake)));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "跑一下"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    // 等到叫醒的那一轮的请求到了假服务器、正等着。
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !home.work.join(WOKEN).exists() {
        assert!(std::time::Instant::now() < deadline, "等到叫醒的那一轮");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let id = editor.request("session/prompt", prompt(&session, "第二句 😀"));
    std::fs::write(home.work.join(GO), "").expect("放得下");
    let answered = editor.answer(id);
    assert_eq!(
        answered["result"]["stopReason"], "end_turn",
        "排着答完才回，不回还在忙：{answered}"
    );
    let chunks: Vec<String> = editor
        .updates()
        .iter()
        .filter(|u| u["sessionUpdate"] == "agent_message_chunk")
        .filter_map(|u| u["content"]["text"].as_str().map(str::to_owned))
        .collect();
    let at = |t: &str| chunks.iter().position(|c| c == t);
    assert!(
        at("回报收到了。").is_some() && at("回报收到了。") < at("第二句答了。"),
        "先答完叫醒的那一轮，再答这一句：{chunks:?}"
    );
    assert_eq!(editor.close(), Some(0));
}

/// 第三句请求的原文（看排着又停下的那一句后来有没有发给模型）、模型有没有单独收到过第二句。
const THIRD: &str = "third-body";
const ASKED: &str = "asked-second";

/// 同 [`queued_fake`]，另记第二句、第三句的请求。
fn cancel_fake(body: &str) -> Vec<crate::support::Stream> {
    use crate::support::Stream;
    let json: Value = serde_json::from_str(body).unwrap_or_default();
    let last = json["messages"]
        .as_array()
        .and_then(|m| m.last())
        .cloned()
        .unwrap_or_default();
    let text = last["content"].to_string();
    let work = crate::agents_effort::cwd(body);
    if text.contains("第三句") {
        if let Some(work) = &work {
            std::fs::write(work.join(THIRD), body).expect("写得进");
        }
        return vec![Stream::Send(says(&["第三句答了。"]))];
    }
    if text.contains("第二句")
        && let Some(work) = &work
    {
        std::fs::write(work.join(ASKED), body).expect("写得进");
    }
    queued_fake(body)
}

/// 叫醒的那一轮被停下（`session/cancel`）时排着的那一句（AD-105 钉住现在的样子）：两个一起停，那一句回 `cancelled`，模型没有为它
/// 单独答过；它照一句被取消的话写进会话（后面跟一条 `interrupted` 的收尾），下一句的请求里带着它。会话照常接着答下一句。
#[test]
fn stopping_a_woken_turn_also_stops_the_queued_prompt() {
    let home = Home::new(Some(&crate::support::served_by_streams(cancel_fake)));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "跑一下"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !home.work.join(WOKEN).exists() {
        assert!(std::time::Instant::now() < deadline, "等到叫醒的那一轮");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let id = editor.request("session/prompt", prompt(&session, "第二句 😀"));
    editor.write(&serde_json::json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}}));
    let answered = editor.answer(id);
    std::fs::write(home.work.join(GO), "").expect("放得下");
    assert_eq!(answered["result"]["stopReason"], "cancelled", "{answered}");
    assert!(!home.work.join(ASKED).exists(), "模型没有为第二句单独答过");
    let id = editor.request("session/prompt", prompt(&session, "第三句🎯"));
    let third = editor.answer(id);
    assert_eq!(third["result"]["stopReason"], "end_turn", "{third}");
    let body = std::fs::read_to_string(home.work.join(THIRD)).expect("第三句发给了模型");
    assert!(
        body.contains("第二句 😀"),
        "排着又停下的那一句在会话里，下一句的请求带着它"
    );
    assert!(!body.contains("回报收到了。"), "叫醒的那一轮停下了，没有答");
    let log = std::fs::read_dir(home.data.join("data/sessions"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("log.jsonl")).ok())
        .collect::<String>();
    let second: Vec<&str> = log.lines().filter(|l| l.contains("第二句 😀")).collect();
    assert_eq!(second.len(), 1, "{log}");
    assert!(second[0].starts_with(r#"{"k":"user""#), "{log}");
    let after = log
        .lines()
        .skip_while(|l| !l.contains("第二句 😀"))
        .nth(1)
        .unwrap_or_default();
    assert!(
        after.starts_with(r#"{"k":"end","reason":"interrupted""#),
        "后面紧跟这一句的收尾：{log}"
    );
    assert_eq!(editor.close(), Some(0));
}
