//! `/stop` 照用户文档停掉这个会话里所有正在进行的（ST-1）：当前这一轮（`commands.rs`）、循环（`looping.rs`）以外，后台命令整组
//! 停掉、派出去还在跑的子代理停掉，停法同后台面板里按 `x`。
//!
//! 主会话放一条 `sh -c 'sleep 27'` 到后台，再派一个子代理；子代理在前台跑 `sh -c 'sleep 28'`。两样都在跑的时候 `/stop`：两个
//! 进程都没了，底栏「N 个后台命令」那一处没了，子代理不再往下请求模型。跑的只是 30 秒以内自己退出的 `sleep`（修坏了也不留进程）。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::ending::{alive, ours};
use crate::replies::says;
use crate::support::{Session, served_by};

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";

/// 子代理请求过几次模型。
static CHILD_ASKED: AtomicUsize = AtomicUsize::new(0);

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

/// 子会话：跑一条要 28 秒的命令（停了以后不该再来请求）。主会话：放一条到后台、派一个子代理、说一句；`/stop` 以后再说一句时答
/// 「收到😀」。
fn answer(body: &str) -> String {
    if body.contains(CHILD) {
        CHILD_ASKED.fetch_add(1, Ordering::SeqCst);
        if body.contains("\"tool_call_id\"") {
            return says(&["子代理：命令跑完了。"]);
        }
        let args = serde_json::json!({
            "command": "sh -c 'sleep 28'", "description": "Hold", "timeout": 600_000
        });
        return call("call_c1", "shell", &args);
    }
    if body.contains("停了以后再说一句") {
        return says(&["收到😀"]);
    }
    if body.contains(r#""tool_call_id":"call_2""#) {
        return says(&["都派出去了。"]);
    }
    if body.contains(r#""tool_call_id":"call_1""#) {
        let args = serde_json::json!({ "description": "Hold", "prompt": "Run the command." });
        return call("call_2", "shell", &crate::replies::agent_json(&args));
    }
    let args = serde_json::json!({
        "command": "sh -c 'sleep 27'", "description": "Hold", "run_in_background": true
    });
    call("call_1", "shell", &args)
}

/// 这个窗口起的 `sleep 27`、`sleep 28`。
fn sleeps(session: &Session) -> Vec<(u32, String)> {
    let pid = session.pid().expect("窗口有进程号");
    ours(pid, &session.work())
        .into_iter()
        .filter(|(p, l)| *p != pid && (l.contains("sleep 27") || l.contains("sleep 28")))
        .collect()
}

#[test]
fn stop_ends_the_background_commands_and_the_running_subagents() {
    let session = Session::start(&served_by(answer), &[]);
    session.wait_for("❯", "输入框");
    session.type_text("派活😀");
    session.press_enter();
    session.wait_for("都派出去了。", "放到后台、派了子代理");
    session.wait_for("1 个后台命令", "底栏写着后台命令");
    let deadline = Instant::now() + Duration::from_secs(30);
    let found = loop {
        let found = sleeps(&session);
        if found.len() >= 2 {
            break found;
        }
        assert!(
            Instant::now() < deadline,
            "30 秒内没有两条 sleep：{found:?}\n{}",
            session.screen()
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    let asked = CHILD_ASKED.load(Ordering::SeqCst);
    session.type_text("/stop");
    session.press_enter();
    let deadline = Instant::now() + Duration::from_secs(10);
    let left = loop {
        let left: Vec<_> = found.iter().filter(|(p, _)| alive(*p)).cloned().collect();
        if left.is_empty() || Instant::now() >= deadline {
            break left;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(
        left.is_empty(),
        "/stop 以后后台命令、子代理的命令还在：{left:?}"
    );
    session.wait_until("底栏的后台命令那一处没了", |s| {
        !s.screen().contains("个后台命令")
    });
    session.type_text("停了以后再说一句");
    session.press_enter();
    session.wait_for("收到😀", "停了以后照常说话");
    assert_eq!(
        CHILD_ASKED.load(Ordering::SeqCst),
        asked,
        "/stop 以后子代理不再请求模型"
    );
}
