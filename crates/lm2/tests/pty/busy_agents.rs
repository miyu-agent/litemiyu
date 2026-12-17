//! 子代理还在运行也算会话在运行（SA-1b，2026-12-09 帮手一百六十八）：一个会话派一个慢的子代理、这一轮结束了，子代理还没报完。
//!
//! - 另一个窗口（另一个进程）的 `/sessions` 里它写「在其他窗口运行中」、标题前面转圈；子代理报完以后不再是。
//! - 这个窗口 `/new` 换走（它留在后台）：列表里写「在后台运行中」、转圈（真的转，不只画第一帧）；在后台跑完了写「已完成」、
//!   画强调色的圆点；切过去看了、再换走，记号没了。
//!
//! herdr 那一条在 `herdr.rs`，用这里的假模型。原来 `busy` 只在一轮在跑时有，一轮结束、子代理还在跑的会话看着是空闲的。

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::replies::says;
use crate::support::{Session, served_by};

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";
/// 转圈的字形（`resources/tui/timeline.json`）。
pub(crate) const SPINNER: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

/// 每条测试一份：放子代理回答。
pub(crate) static RELEASE: [AtomicBool; 3] = [const { AtomicBool::new(false) }; 3];

/// 调一次 `subagent`，调用编号是 `id`。
fn spawn_call(id: &str) -> String {
    let arguments = serde_json::json!({
        "description": "Slow look",
        "prompt": "Look slowly.",
    })
    .to_string();
    let first = serde_json::json!({
        "choices": [{ "index": 0, "delta": {
            "role": "assistant",
            "tool_calls": [{
                "index": 0,
                "id": id,
                "type": "function",
                "function": { "name": "shell", "arguments": crate::replies::agent_shell(&arguments) }
            }]
        }, "finish_reason": null }]
    });
    format!(
        "data: {first}\n\ndata: {}\n\ndata: [DONE]\n\n",
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#
    )
}

/// 假模型（第 `N` 份）：起标题这类旁路回标题；子会话等 [`RELEASE`] 立起来（最多 60 秒）再答 `child: done`；主会话照最后一条
/// 消息回：人说的话派一个，派出去了说「派出去了。」（这一轮结束），回报叫醒的那一轮说「收到回报。」。
pub(crate) fn slow_agent<const N: usize>(body: &str) -> String {
    if !body.contains("\"tools\"") {
        return says(&["标题"]);
    }
    if body.contains(CHILD) {
        let until = Instant::now() + Duration::from_secs(60);
        while !RELEASE[N].load(Ordering::SeqCst) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        return says(&["child: done"]);
    }
    let body: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    if last["role"] == "tool" {
        return says(&["派出去了。"]);
    }
    if last.to_string().contains("subagent-report") {
        return says(&["收到回报。"]);
    }
    let spawned = messages.iter().filter(|m| m["role"] == "tool").count();
    spawn_call(&format!("call_{}", spawned + 1))
}

/// 屏幕上带 `text` 的那一行。
fn line_with(session: &Session, text: &str) -> Option<String> {
    session
        .screen()
        .lines()
        .find(|l| l.contains(text))
        .map(str::to_owned)
}

/// 那一行标题前面（`❯` 那一列）的记号：框的左边线以后第一个不是空白、不是 `❯` 的字。
fn mark_of(line: &str) -> Option<char> {
    let inside = line.split_once('│').map_or(line, |(_, rest)| rest);
    inside
        .trim_start()
        .trim_start_matches('❯')
        .trim_start()
        .chars()
        .next()
}

#[test]
fn another_window_sees_a_session_with_a_running_subagent_as_busy() {
    let base_url = served_by(slow_agent::<0>);
    let first = Session::start(&base_url, &[]);
    first.wait_for("❯", "输入框");
    first.type_text("派一个慢的");
    first.press_enter();
    first.wait_for("派出去了。", "这一轮结束了，子代理还在跑");
    let second = first.another(&[]);
    second.wait_for("❯", "输入框");
    second.type_text("/sessions");
    second.press_enter();
    second.wait_for("在其他窗口运行中", "一轮结束了，子代理还在跑：照样写在运行");
    let row = line_with(&second, "在其他窗口运行中").expect("有那一行");
    assert!(
        mark_of(&row).is_some_and(|c| SPINNER.contains(&c)),
        "标题前面转圈：{row}"
    );
    RELEASE[0].store(true, Ordering::SeqCst);
    first.wait_for("收到回报。", "子代理报完了，叫醒的那一轮也说完了");
    // 重列一次：不再写在运行。
    second.press(b"\x1b");
    second.wait_until("列表关了", |s| !s.screen().contains("在其他窗口运行中"));
    second.type_text("/sessions");
    second.press_enter();
    second.wait_for("已在其他窗口打开", "报完了：只是开着");
    assert!(!second.screen().contains("在其他窗口运行中"));
}

#[test]
fn a_background_session_spins_while_its_subagent_runs_and_is_marked_done_until_seen() {
    let base_url = served_by(slow_agent::<1>);
    let session = Session::start(&base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("派一个慢的");
    session.press_enter();
    session.wait_for("派出去了。", "这一轮结束了，子代理还在跑");
    // 换走：它留在后台（子代理还在跑）。
    session.type_text("/new");
    session.press_enter();
    session.wait_until("换到了新会话", |s| !s.screen().contains("派出去了。"));
    session.type_text("/sessions");
    session.press_enter();
    session.wait_for("在后台运行中", "后台的会话子代理还在跑：在后台运行中");
    // 转圈真的转：一秒里那一行的记号换过字形。
    let mut glyphs = Vec::new();
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until && glyphs.len() < 2 {
        if let Some(c) = line_with(&session, "在后台运行中").and_then(|l| mark_of(&l))
            && SPINNER.contains(&c)
            && !glyphs.contains(&c)
        {
            glyphs.push(c);
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    assert_eq!(glyphs.len(), 2, "转圈在转：{glyphs:?}");
    RELEASE[1].store(true, Ordering::SeqCst);
    session.wait_for("已完成", "后台跑完了：已完成");
    let row = line_with(&session, "已完成").expect("有那一行");
    assert_eq!(mark_of(&row), Some('●'), "强调色的圆点：{row}");
    session.shot("background-done");
    // 切过去看：回车打开它，回报叫醒的那一轮在正文里。
    session.press_enter();
    session.wait_for("收到回报。", "切过去看了");
    // 再换走：它闲着，关掉了，不再记「已完成」。
    session.type_text("/new");
    session.press_enter();
    session.wait_until("换到了新会话", |s| !s.screen().contains("收到回报。"));
    session.type_text("/sessions");
    session.press_enter();
    session.wait_for("未打开", "列表交回来了");
    let screen = session.screen();
    assert!(!screen.contains("已完成"), "看过了，记号没了：\n{screen}");
    assert!(!screen.contains('●'), "看过了，没有圆点：\n{screen}");
}
