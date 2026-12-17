//! ACP 主会话的定时醒来什么时候没了（CT-14，同全屏）：`session/cancel` 同全屏按 `Esc` 打断这一轮，不取消挂着的唤醒；关会话、
//! 进程退出时挂着的唤醒跟着没了，定时器不拖住进程退出；重开的会话不恢复（同全屏关了窗口再开）。挂着唤醒的会话不歇下（LM-24），
//! 到点照常开一轮。

use std::time::{Duration, Instant};

use lm2_testkit::Reply;
use serde_json::json;

use super::prompt;
use super::wakeup::{
    WOKEN, assert_task, last, read_until_said, start, task, tool_results, wait_talks,
};
use crate::cli::{Home, serve_by, stream};
use crate::replies::{calls, says};

/// 定 60 秒（`丁`），接着前台睡 20 秒（等编辑器取消）。
fn long(body: &str) -> Reply {
    if body.contains("<scheduled-task") {
        return stream(says(&[WOKEN]));
    }
    match tool_results(body) {
        0 => stream(calls(
            "schedule_wakeup",
            r#"{"delay_seconds":60,"prompt":"丁","reason":"r"}"#,
        )),
        1 => stream(calls(
            "shell",
            r#"{"command":"sleep 20","description":"Long wait"}"#,
        )),
        _ => stream(says(&["睡完了。"])),
    }
}

/// 目标 5：`session/cancel` 只停这一轮（回 `cancelled`），挂着的唤醒照常到点、开一轮（同全屏按 `Esc`）。
#[test]
fn session_cancel_stops_the_turn_but_keeps_the_wakeup() {
    let server = serve_by(long);
    let home = Home::new(Some(&server.base_url));
    let mut editor = start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "定一下再等着"));
    // 第二次请求回了 `sleep 20`：等它跑起来再取消。
    let talks = wait_talks(&server, 2);
    assert_eq!(talks.len(), 2, "{talks:#?}");
    std::thread::sleep(Duration::from_millis(300));
    editor.write(
        &json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}}),
    );
    assert_eq!(editor.answer(id)["result"]["stopReason"], "cancelled");
    read_until_said(&mut editor, WOKEN);
    // 同全屏按 `Esc` 以后到点的那一次（h254 笔记第三节 E1）：打断的那一条记号和到点那一句一起交给模型。
    let talks = server.talks();
    assert_eq!(talks.len(), 3, "{talks:#?}");
    let (role, text) = last(&talks[2]);
    assert_eq!(role, "user");
    let interrupted =
        "<turn-ended reason=\"interrupted\">The user interrupted this turn.</turn-ended>\n";
    assert!(
        text.ends_with(&format!("{interrupted}{}", task("t1", "丁"))),
        "{text:?}"
    );
    assert_eq!(editor.close(), Some(0));
}

/// 定 `delay` 秒（`戊`），说一句。
fn after(body: &str, delay: u64) -> Reply {
    if body.contains("<scheduled-task") {
        return stream(says(&[WOKEN]));
    }
    if tool_results(body) > 0 {
        return stream(says(&["定好了。"]));
    }
    let args = format!(r#"{{"delay_seconds":{delay},"prompt":"戊","reason":"r"}}"#);
    stream(calls("schedule_wakeup", &args))
}

fn after_120(body: &str) -> Reply {
    after(body, 120)
}

fn after_300(body: &str) -> Reply {
    after(body, 300)
}

/// 目标 5、6：`session/close` 以后挂着的唤醒没了；同一个进程里再载入这个会话也不恢复：过了到点都没有请求。
#[test]
fn closing_an_acp_session_drops_its_wakeup_and_loading_it_again_does_not_restore_it() {
    let server = serve_by(after_120);
    let home = Home::new(Some(&server.base_url));
    let mut editor = start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "两分钟以后叫我"));
    assert_eq!(editor.answer(id)["result"]["stopReason"], "end_turn");
    let scheduled = Instant::now();
    let id = editor.request("session/close", json!({"sessionId": session}));
    assert!(editor.answer(id)["result"].is_object());
    let params =
        json!({"sessionId": session, "cwd": home.work.display().to_string(), "mcpServers": []});
    let id = editor.request("session/load", params);
    let loaded = editor.answer(id);
    assert!(loaded["result"].is_object(), "{loaded}");
    // 原来 2.4 秒以后到点：等过 3.5 秒。
    std::thread::sleep(Duration::from_millis(3500).saturating_sub(scheduled.elapsed()));
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "关了、再载入的都不到点：{talks:#?}");
    assert_eq!(editor.close(), Some(0));
}

/// 目标 5、6：挂着唤醒时进程照常退出（定时器不拖住收尾）；另起一个进程载入这个会话，过了原来到点的时刻也没有请求。
#[test]
fn the_process_exits_with_a_wakeup_pending_and_a_reopened_session_does_not_restore_it() {
    let server = serve_by(after_300);
    let home = Home::new(Some(&server.base_url));
    let mut editor = start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "五分钟以后叫我"));
    assert_eq!(editor.answer(id)["result"]["stopReason"], "end_turn");
    let scheduled = Instant::now();
    assert_eq!(editor.close(), Some(0));
    assert!(
        scheduled.elapsed() < Duration::from_secs(5),
        "退出没被定时器拖住：{:?}",
        scheduled.elapsed()
    );
    let mut editor = start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    editor.answer(id);
    let params =
        json!({"sessionId": session, "cwd": home.work.display().to_string(), "mcpServers": []});
    let id = editor.request("session/load", params);
    assert!(editor.answer(id)["result"].is_object());
    // 原来 6 秒以后到点：等过 7.5 秒。
    std::thread::sleep(Duration::from_millis(7500).saturating_sub(scheduled.elapsed()));
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "重开的不恢复：{talks:#?}");
    assert_eq!(editor.close(), Some(0));
}

/// 目标 5：挂着唤醒的会话闲着也不歇下（同子代理定着下一次时不歇）：再开 9 个会话（最多醒着 8 个），它照常到点开一轮。
#[test]
fn a_session_with_a_wakeup_pending_does_not_rest_and_wakes_on_time() {
    let server = serve_by(after_300);
    let home = Home::new(Some(&server.base_url));
    let mut editor = start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "五分钟以后叫我"));
    assert_eq!(editor.answer(id)["result"]["stopReason"], "end_turn");
    let new = json!({"cwd": home.work.display().to_string(), "mcpServers": []});
    for _ in 0..9 {
        let id = editor.request("session/new", new.clone());
        assert!(editor.answer(id)["result"]["sessionId"].is_string());
    }
    let lines = read_until_said(&mut editor, WOKEN);
    assert_eq!(
        lines.last().expect("有")["params"]["sessionId"],
        session.as_str()
    );
    let talks = server.talks();
    assert_eq!(talks.len(), 3, "{talks:#?}");
    assert_task(&talks[2], "t1", "戊");
    assert_eq!(editor.close(), Some(0));
}
