//! 一轮里调了两次 `shell`，只有第一次的结果写进了日志（第二次跑着时会话被切走、程序没了）。再回这个会话说「继续」：请求里每个
//! 调用都要有结果。假服务器照 OpenAI Chat 的规矩查，缺了的回 400（同真的供应商），以前这个会话从此每一句都是 400。

use crate::cli::{Home, Input, serve_by, stream};
use crate::replies::says;

/// 一次回答调两个 `shell`（`call_1`、`call_2`）。
fn two_calls() -> String {
    let call = |index: u32, text: &str| {
        serde_json::json!({
            "index": index,
            "id": format!("call_{}", index + 1),
            "type": "function",
            "function": {
                "name": "shell",
                "arguments": serde_json::json!({"command": format!("echo {text}"), "description": text}).to_string()
            }
        })
    };
    let first = serde_json::json!({
        "choices": [{ "index": 0, "delta": { "role": "assistant", "tool_calls": [call(0, "one"), call(1, "two")] }, "finish_reason": null }]
    });
    format!(
        "data: {first}\n\ndata: {}\n\ndata: [DONE]\n\n",
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#
    )
}

/// 带 `tool_calls` 的那一条后面要有每个调用的结果（OpenAI Chat 回 400 的那一条规矩）。
fn every_call_answered(body: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else {
        return false;
    };
    let messages = value["messages"].as_array().cloned().unwrap_or_default();
    messages.iter().enumerate().all(|(at, m)| {
        let Some(calls) = m["tool_calls"].as_array() else {
            return true;
        };
        let answered: Vec<&str> = messages[at + 1..]
            .iter()
            .take_while(|n| n["role"] == "tool")
            .filter_map(|n| n["tool_call_id"].as_str())
            .collect();
        calls
            .iter()
            .all(|c| c["id"].as_str().is_some_and(|id| answered.contains(&id)))
    })
}

fn pick(body: &str) -> lm2_testkit::Reply {
    if !every_call_answered(body) {
        return lm2_testkit::Reply::error(
            400,
            &[("Content-Type", "application/json")],
            r#"{"error":{"message":"An assistant message with 'tool_calls' must be followed by tool messages responding to each 'tool_call_id'.","type":"invalid_request_error"}}"#,
        );
    }
    if body.contains("继续") {
        stream(says(&["接着做完了"]))
    } else if body.contains(r#""role":"tool""#) {
        stream(says(&["两件做完了"]))
    } else {
        stream(two_calls())
    }
}

#[test]
fn a_session_whose_second_call_has_no_result_can_go_on() {
    let server = serve_by(pick);
    let home = Home::new(Some(&server.base_url));
    let out = home.run(&["ask", "做两件事"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "两件做完了\n");
    let id = home.sessions().remove(0);
    // 日志停在第二个调用的结果以前：那一条、后面的回答和一轮结束都没写进去。
    let log = home.data.join("data/sessions").join(&id).join("log.jsonl");
    let text = std::fs::read_to_string(&log).expect("读得了日志");
    let cut = text
        .find(r#"{"k":"tool","id":"call_2""#)
        .expect("日志里有第二个调用的结果");
    std::fs::write(&log, &text[..cut]).expect("写得进");
    for _ in 0..2 {
        let out = home.run(&["ask", "-s", &id, "继续"], Input::Null);
        assert_eq!(out.code, Some(0), "{out:?}");
        assert_eq!(out.stdout, "接着做完了\n");
    }
    let talks = server.talks();
    let last = talks.last().expect("发了");
    assert!(every_call_answered(last), "{last}");
    assert!(last.contains("has no recorded result"), "{last}");
}
