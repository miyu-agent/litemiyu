//! 子代理这一刻在做什么，父会话看得清（XM-1，2026-12-08 帮手一百六十六）：子代理的交代很长（上下文大），它的头一次请求假模型
//! 故意晚回；这时父会话连发两条留言，再 `jobs output` 看它，读到的是「在等模型回答」「还有 2 条没读」，不是光秃秃的「还在跑」。
//! 子代理回了、下一次请求带上两条留言、报回来以后再读（带 `wait`），留言是 0 条、它报完歇下了。全屏界面和 `ask` 各一遍。
//!
//! 原来模型看到的只有「Message sent」和「still running」，以为子代理卡死了。

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::cli::{Home, Input};
use crate::replies::says;
use crate::support::{Session, served_by};

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";

/// 两遍各一份：子代理的头一次请求到了、放它回答、父会话读到的两次 `jobs output` 和两次留言的结果。
static ASKING: [AtomicBool; 2] = [const { AtomicBool::new(false) }; 2];
static RELEASE: [AtomicBool; 2] = [const { AtomicBool::new(false) }; 2];
static SEEN: [Mutex<Vec<String>>; 2] = [const { Mutex::new(Vec::new()) }; 2];

/// 调一次 `name`，调用编号是 `id`。
fn call(id: &str, name: &str, arguments: &serde_json::Value) -> String {
    let first = serde_json::json!({
        "choices": [{ "index": 0, "delta": {
            "role": "assistant",
            "tool_calls": [{
                "index": 0,
                "id": id,
                "type": "function",
                "function": { "name": name, "arguments": arguments.to_string() }
            }]
        }, "finish_reason": null }]
    });
    format!(
        "data: {first}\n\ndata: {}\n\ndata: [DONE]\n\n",
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#
    )
}

/// 请求里第 `id` 次调用的结果（没有的是 `None`）。
fn result(body: &str, id: &str) -> Option<String> {
    let body: serde_json::Value = serde_json::from_str(body).ok()?;
    body["messages"].as_array()?.iter().find_map(|m| {
        (m["role"] == "tool" && m["tool_call_id"] == id)
            .then(|| m["content"].as_str().unwrap_or_default().to_owned())
    })
}

/// 等 `flag` 立起来，最多 `secs` 秒。
fn wait_for(flag: &AtomicBool, secs: u64) {
    let until = Instant::now() + Duration::from_secs(secs);
    while !flag.load(Ordering::SeqCst) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// 子会话：头一次请求先等父会话看过它（最多 30 秒）再调一次 `jobs`；下一次请求（带上了两条留言）答 `child: done`。
/// 主会话：派一个交代很长的；等子代理的头一次请求到了，连发两条留言；`jobs output` 看它；放子代理回答，带 `wait` 再看它；
/// 说「看完了」。之后报回来叫醒的一轮说「好」。
fn answer<const N: usize>(body: &str) -> String {
    if body.contains(CHILD) {
        if body.contains("留言二") || body.contains(r#""tool_call_id""#) {
            return says(&["child: done"]);
        }
        ASKING[N].store(true, Ordering::SeqCst);
        wait_for(&RELEASE[N], 30);
        return call("c_1", "jobs", &serde_json::json!({ "action": "list" }));
    }
    let seen = |id: &str| result(body, id);
    if body.contains("看完了") {
        return says(&["好"]);
    }
    if let Some(out) = seen("call_5") {
        SEEN[N].lock().unwrap().push(out);
        return says(&["看完了"]);
    }
    if let Some(out) = seen("call_4") {
        SEEN[N].lock().unwrap().push(out);
        RELEASE[N].store(true, Ordering::SeqCst);
        let args = serde_json::json!({ "action": "output", "id": "j1", "wait": 60 });
        return call("call_5", "jobs", &args);
    }
    if let Some(out) = seen("call_3") {
        SEEN[N].lock().unwrap().push(out);
        let args = serde_json::json!({ "action": "output", "id": "j1" });
        return call("call_4", "jobs", &args);
    }
    if let Some(out) = seen("call_2") {
        SEEN[N].lock().unwrap().push(out);
        // 第二条另订「空了告诉我」：子代理不用订，照实说它报完了会叫醒她，留言照样送到。
        let args = serde_json::json!({ "to": "j1", "message": "留言二", "notify_when_idle": true });
        return call("call_3", "send_message", &args);
    }
    if seen("call_1").is_some() {
        wait_for(&ASKING[N], 20);
        let args = serde_json::json!({ "to": "j1", "message": "留言一" });
        return call("call_2", "send_message", &args);
    }
    // 交代很长：子代理的上下文大（真实的那一次是 25 万 token、等了 135 秒才出第一个字）。
    let prompt = format!("大活。{}", "上下文很长的交代。".repeat(20_000));
    let args = serde_json::json!({ "description": "Big", "prompt": prompt });
    call("call_1", "subagent", &args)
}

/// 父会话读到的：两条留言的结果、在跑时的 `jobs output`、报回来以后带 `wait` 的那一次。
fn check(n: usize) {
    let seen = SEEN[n].lock().unwrap().clone();
    assert_eq!(seen.len(), 4, "{seen:#?}");
    let busy = "Message sent to j1. j1 is busy and reads it with its next request. \
                Its report wakes you when it finishes.\n";
    assert_eq!(seen[0], busy, "留言说清它在忙");
    assert_eq!(
        seen[1],
        format!(
            "{busy}notify_when_idle works only for other sessions.\n\
             A subagent's report wakes you when it finishes.\n"
        ),
        "子代理不另订，照实说它的回报会叫醒她"
    );
    let running = &seen[2];
    assert!(
        running.starts_with("No output.\n(j1 is still running.)\n(j1 has waited "),
        "在等模型回答：{running}"
    );
    assert!(
        running.ends_with(
            " seconds for the model's reply.)\n(j1 has not read 2 of your messages yet.)\n"
        ),
        "两条留言没读：{running}"
    );
    assert_eq!(
        seen[3], "child: done\n(j1 has reported and is idle. A message wakes it.)\n",
        "回完了留言都读了、报完歇下"
    );
}

#[test]
fn the_parent_sees_a_slow_subagent_waiting_for_the_model_with_unread_messages() {
    let base_url = served_by(answer::<0>);
    let session = Session::start(&base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("派一个子代理");
    session.press_enter();
    session.wait_for("看完了", "父会话看过子代理两回");
    check(0);
}

#[test]
fn ask_sees_a_slow_subagent_waiting_for_the_model_with_unread_messages() {
    let base_url = served_by(answer::<1>);
    let home = Home::new(Some(&base_url));
    let out = home.run(&["ask", "派一个子代理"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("看完了"), "{out:?}");
    check(1);
}
