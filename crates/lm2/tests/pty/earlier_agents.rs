//! 重开的主会话，底栏的累计加上以前派的子代理用掉的（2026-11-28 帮手九十二，C-104；2026-09-30 项目主人：子代理用的也算进主会话）：
//! `ask` 里派一个子代理，它报回来、歇下、又被留言叫起来再报一份；之后全屏重开这个主会话，底栏的 Σ 是主会话和子代理合起来的，
//! 歇下又叫起来的那一个不漏、不算两遍；再说一句只多这一句的。

use crate::cli::{Home, Input};
use crate::replies::says;
use crate::support::{Options, Session, served_by};

/// 子会话的 system 末尾接的那一段的开头。
const CHILD: &str = "You are a subagent, started by another session";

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

/// 同 `agents_wake.rs`：派一个、它报了以后给它留言、它再报一份。每一句话（`says`）报用量 120 + 12，调工具的不报。重开以后说的
/// 「再说一句」答一句。
fn answer(body: &str) -> String {
    if body.contains("再说一句 🙂") {
        return says(&["好的 ✅"]);
    }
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
        std::thread::sleep(std::time::Duration::from_secs(1));
        let args = serde_json::json!({ "to": "j1", "message": "第二个问题" });
        return call("call_2", "send_message", &args);
    }
    if body.contains("\"tool_call_id\"") {
        return says(&["派出去了。"]);
    }
    let args = serde_json::json!({ "description": "Look", "prompt": "Say done." });
    call("call_1", "subagent", &args)
}

/// 底栏的 Σ 后面那个数。
fn total(session: &Session) -> Option<u64> {
    let screen = session.screen();
    let line = screen.lines().rev().find(|l| l.contains('Σ'))?;
    let after = line.split('Σ').nth(1)?;
    after
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .ok()
}

#[test]
fn a_reopened_session_counts_its_earlier_subagents_once() {
    let base_url = served_by(answer);
    let home = Home::new(Some(&base_url));
    let out = home.run(&["ask", "派一个子代理"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("看到第二份回报。"), "{out:?}");
    let id = home.sessions().remove(0);
    // 主会话三句、子代理两句，每句 132。
    let session = Session::spawn_at(
        (home.data.clone(), home.home.clone(), home.work.clone()),
        &["-s", &id],
        &Options::default(),
    );
    session.wait_for("看到第二份回报。", "重开了");
    session.wait_until("底栏的累计连同子代理的", |s| {
        total(s) == Some(660)
    });
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!(total(&session), Some(660), "不算两遍：{}", session.screen());
    session.type_text("再说一句 🙂");
    session.press_enter();
    session.wait_for("好的 ✅", "答了");
    session.wait_until("只多这一句", |s| total(s) == Some(792));
}
