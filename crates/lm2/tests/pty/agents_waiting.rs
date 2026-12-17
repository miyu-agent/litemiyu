//! 子代理给父会话留言、等它回复（CT-3，2026-12-14 项目主人定）：子代理这一轮给父会话留了言、说完了，照 `waiting` 报。CT-9f2 起
//! 前台的 `litemiyu tool agent` 派出去就返回（打印派出去的那一句），`waiting` 那一份同原生派的一样作为一句别处来的话到父会话；
//! 父会话看到留言和这一份、回了话，子代理接着做完，做完的那一份同样作为一句话到父会话、叫醒它。`ask` 跑完整个来回、正常退出。
//!
//! 数据目录、家目录都在临时目录里，模型是本机的假服务器（照请求现回，`served_by`）。

use std::sync::Mutex;

use crate::cli::{Home, Input};
use crate::replies::{agent_front, calls, runs, says};
use crate::support::served_by;

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";

/// 子代理问父会话的那一句、父会话回的那一句。
const QUESTION: &str = "用哪种颜色？😀";
const REPLY: &str = "紫色🟣";

/// 主会话每一次请求的请求体（照先后）。
static MAIN: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn answer(body: &str) -> String {
    let tools = body.matches(r#""role":"tool""#).count();
    if body.contains(CHILD) {
        return match (body.contains(REPLY), tools) {
            (true, _) => says(&["child: 用紫色做完了。"]),
            (false, 0) => runs(
                "send_message",
                &serde_json::json!({ "to": "parent", "message": QUESTION }).to_string(),
            ),
            (false, _) => says(&["child: 等你回复。"]),
        };
    }
    MAIN.lock().unwrap().push(body.to_owned());
    if body.contains("child: 用紫色做完了。") {
        return says(&["收到最终报告。"]);
    }
    if tools == 0 {
        return calls(
            "shell",
            &agent_front(
                r#"{"description":"问颜色","prompt":"问一下用哪种颜色，再照它做。"}"#,
                "Ask the child",
            ),
        );
    }
    // 留言和 `waiting` 那一份都到了、还没回过话的：回话。别的（刚派出去、只到了留言、回过话了）等着。
    let waiting = body.contains(r#"reason=\"waiting\""#);
    match (body.contains(QUESTION) && waiting, body.contains(REPLY)) {
        (true, false) => runs(
            "send_message",
            &serde_json::json!({ "to": "j1", "message": REPLY }).to_string(),
        ),
        _ => says(&["等它。"]),
    }
}

#[test]
fn a_waiting_report_and_the_final_report_both_come_as_messages() {
    let base_url = served_by(answer);
    let home = Home::new(Some(&base_url));
    let started = std::time::Instant::now();
    let out = home.run(&["ask", "派一个会问话的子代理"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(60),
        "没有互相等着：{out:?}"
    );
    assert!(out.stdout.contains("收到最终报告。"), "{out:?}");
    let main = MAIN.lock().unwrap().clone();
    // 第二次请求：前台的 `tool agent` 派出去就返回了，结果是派出去的那一句，不是报告。
    let second = main.get(1).unwrap_or_else(|| panic!("{main:#?}"));
    assert!(
        second.contains(r#"Started subagent j1: \"问颜色\". When it finishes, its report arrives as a message, which starts a new turn if this turn has ended; a reply given before then is followed by that turn."#),
        "{second}"
    );
    assert!(!second.contains("<subagent-report"), "{second}");
    // `waiting` 那一份到了，带着子代理那一轮最后说的（命令的结果里没有报告，见上）。
    let waiting = main
        .iter()
        .find(|b| b.contains(r#"reason=\"waiting\""#))
        .unwrap_or_else(|| panic!("{main:#?}"));
    assert!(waiting.contains("child: 等你回复。"), "{waiting}");
    assert!(
        main.iter().any(|b| b.contains(QUESTION)),
        "子代理的留言到了父会话：{main:#?}"
    );
    // 最后一次请求：做完的那一份作为一句别处来的话到了（不是哪一步的结果）。
    let last = main.last().expect("有");
    assert!(
        last.contains("<subagent-message") || last.contains(r#"reason=\"done\""#),
        "{last}"
    );
    assert!(last.contains("child: 用紫色做完了。"), "{last}");
}
