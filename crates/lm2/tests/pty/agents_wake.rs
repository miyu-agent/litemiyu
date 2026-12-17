//! 报完了、歇下的子代理照样叫得起来（2026-11-28 审计第一批第 3 条的修法：报完的子代理不再一直开着，`send_message` 写它的编号时
//! 照日志重开）：主会话派一个子代理，它报回来；主会话过一会儿（这时它已经歇下）给它留言，它接着答、再报一份，主会话看到第二份。
//! 全屏界面（界面自己的会话线程）和 `ask`（`lm2_core::agents::runner`）各一遍。

use std::time::Duration;

use crate::cli::{Home, Input};
use crate::replies::says;
use crate::support::{Session, served_by};

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";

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

/// 子会话：头一回答 `child: first`，收到留言答 `child: second`。主会话：派一个；派出去说一句；看到头一份回报先等一秒（子代理
/// 这时已经歇下了）再给它留言；留了言说一句；看到第二份回报说「看到第二份回报。」。
fn answer(body: &str) -> String {
    if body.contains(CHILD) {
        return match body.contains("第二个问题") {
            true => says(&["child: second"]),
            false => says(&["child: first"]),
        };
    }
    if body.contains("child: second") {
        return says(&["看到第二份回报。"]);
    }
    if body.contains("第二个问题") {
        return says(&["留了言。"]);
    }
    if body.contains("child: first") {
        std::thread::sleep(Duration::from_secs(1));
        let args = serde_json::json!({ "to": "j2", "message": "第二个问题" });
        return call(
            "call_2",
            "shell",
            &crate::replies::tool_json("send_message", &args),
        );
    }
    if body.contains("\"tool_call_id\"") {
        return says(&["派出去了。"]);
    }
    let args = serde_json::json!({ "description": "Look", "prompt": "Say done." });
    call("call_1", "shell", &crate::replies::agent_json(&args))
}

#[test]
fn a_subagent_that_has_reported_and_rested_still_answers_a_message() {
    let base_url = served_by(answer);
    let session = Session::start(&base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("派一个子代理");
    session.press_enter();
    session.wait_for("看到第二份回报。", "歇下的子代理收到留言、又报了一份");
}

#[test]
fn ask_wakes_a_subagent_that_has_reported_and_rested() {
    let base_url = served_by(answer);
    let home = Home::new(Some(&base_url));
    let out = home.run(&["ask", "派一个子代理"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(
        out.stdout.contains("看到第二份回报。"),
        "歇下的子代理收到留言、又报了一份：{out:?}"
    );
}
