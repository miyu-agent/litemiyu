//! 子代理状态行的「运行中」、读秒和 token（SA-1a，2026-12-09 项目主人报）：
//!
//! - 「当我在子代理运行完成后的时候正在看它这个会话，然后我发送了一个消息主动触发了它，我回到主会话，那个子代理状态行就再也
//!   无法消失了，读秒一直在继续。」人在报完的子会话里说一句，它答完、回主会话，状态行收起。
//! - 「当我从一个有子代理会话切到别的会话再切回来，子代理状态行的读秒和 token 计数就异常了，似乎被重置了。」派一个慢的，切到
//!   别的会话再切回来，读秒、token 都不比切走前少。
//!
//! 子会话等的是工作目录里一个文件（数着最多等 60 秒，测试中途失败也自己退出，不留进程）。

use crate::replies::says;
use crate::support::{Session, served_by};

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";

/// 侧边栏从第几列起（160 列宽的伪终端，侧边栏 38 列，同 `recent.rs`）。
const SIDE: u16 = 160 - 38;

/// 等 `go` 的那一条命令。
const WAIT_GO: &str = r#"{"command":"sh -c 'i=0; until [ -e go ] || [ $i -ge 1200 ]; do sleep 0.05; i=$((i+1)); done'","description":"Wait for go"}"#;

/// 调一次 `name`（参数是 JSON 的原文），报用量 120 + 12。
fn calls_used(name: &str, arguments: &str) -> String {
    let first = serde_json::json!({
        "choices": [{ "index": 0, "delta": {
            "role": "assistant",
            "tool_calls": [{
                "index": 0,
                "id": "call_1",
                "type": "function",
                "function": { "name": name, "arguments": arguments }
            }]
        }, "finish_reason": null }]
    });
    format!(
        "data: {first}\n\ndata: {}\n\ndata: [DONE]\n\n",
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":120,"completion_tokens":12,"total_tokens":132}}"#
    )
}

/// 子会话先等 `go`，等到了说「child: first」；人在里面说「more please」答「child: more」。主会话派它（「Look」），派出去说一句，
/// 看到回报说一句；别的会话里说的「topic-other」答一句。
fn answer(body: &str) -> String {
    if body.contains(CHILD) {
        if body.contains("more please") {
            return says(&["child: more"]);
        }
        if body.contains(r#""role":"tool""#) {
            return says(&["child: first"]);
        }
        return calls_used("shell", WAIT_GO);
    }
    if body.contains("topic-other") {
        return says(&["answer-other"]);
    }
    if body.contains("<subagent-report") {
        return says(&["看到回报了。"]);
    }
    if body.contains(r#""role":"tool""#) {
        return says(&["派出去了。"]);
    }
    calls_used(
        "shell",
        &crate::replies::agent_shell(r#"{"description":"Look","prompt":"Wait for the go file."}"#),
    )
}

/// 子代理状态行里「Look」那一行（不在侧边栏里的那一截）。
fn look_row(session: &Session) -> Option<String> {
    session
        .columns(0, SIDE - 1)
        .lines()
        .find(|l| {
            let l = l.trim_start_matches([' ', '❯']);
            l.starts_with("○ Look") || l.starts_with("● Look")
        })
        .map(str::to_string)
}

/// 「Look」那一行右边写的 token 数和用时（秒）：`132 · 5s`、`1m 05s`。
fn stats(session: &Session) -> Option<(u64, u64)> {
    let row = look_row(session)?;
    let words: Vec<&str> = row.split_whitespace().collect();
    let secs = |w: &str, unit: char| w.strip_suffix(unit).and_then(|n| n.parse::<u64>().ok());
    let last = words.last()?;
    let mut clock = secs(last, 's')?;
    let mut at = words.len() - 1;
    if let Some(m) = words.get(at.wrapping_sub(1)).and_then(|w| secs(w, 'm')) {
        clock += m * 60;
        at -= 1;
    }
    let tokens = match words.get(at.wrapping_sub(1)) {
        Some(&"·") => words.get(at.wrapping_sub(2)).and_then(|w| w.parse().ok())?,
        _ => 0,
    };
    Some((tokens, clock))
}

#[test]
fn talking_in_a_reported_subagent_does_not_leave_its_row_running() {
    let base_url = served_by(answer);
    let session = Session::start(&base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("派个子代理等文件");
    session.press_enter();
    session.wait_for("派出去了。", "主会话派出去以后说的");
    // 派它的那条命令放在后台跑（`run_in_background`）：模型拿到「放到后台了」就答「派出去了。」，命令里的 `tool agent` 这时
    // 可能还没起来、子代理还没派出去，状态行里它那一行随后才有（FL-9：机器很忙时整套跑、单跑都见过先后倒过来）。等它出来再点。
    session.wait_for("○ Look", "状态行里它那一行");
    let row = session.row_of(0, "○ Look").expect("状态行里它那一行");
    session.click(10, row);
    session.wait_for("子代理 · Look", "切进去了");
    std::fs::write(session.work().join("go"), "").expect("写得进");
    session.wait_for("● Look  完成", "它报完了");
    // 人在报完的子会话里说一句：它开一轮、答完，不欠父会话回报。
    session.type_text("more please");
    session.press_enter();
    session.wait_for("child: more", "它答了");
    session.wait_for("● Look  完成", "这一轮完了，又写完成");
    // 它报完了：输入框空着按 Esc 回主会话。
    session.press(b"\x1b");
    session.wait_until("回到主会话", |s| !s.screen().contains("子代理 · Look"));
    session.wait_until("状态行里它那一行收起", |s| look_row(s).is_none());
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(
        look_row(&session).is_none(),
        "过一会儿也不回来：\n{}",
        session.screen()
    );
}

#[test]
fn switching_away_and_back_keeps_a_subagents_clock_and_tokens() {
    let base_url = served_by(answer);
    let session = Session::start(&base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("派个慢的子代理");
    session.press_enter();
    session.wait_for("派出去了。", "主会话派出去以后说的");
    session.wait_until("它跑了几秒、用了 token", |s| {
        stats(s).is_some_and(|(tokens, secs)| tokens > 0 && secs >= 3)
    });
    let (tokens, secs) = stats(&session).expect("读得出");
    session.type_text("/new");
    session.press_enter();
    session.wait_until("回到首页", |s| look_row(s).is_none());
    session.type_text("topic-other");
    session.press_enter();
    session.wait_for("answer-other", "别的会话答了");
    let row = session
        .row_of(SIDE, "派个慢的子代理")
        .expect("最近会话里列着原来那个");
    session.click(SIDE + 4, row);
    session.wait_for("派出去了。", "切回来了");
    session.wait_until("状态行里它那一行回来了", |s| stats(s).is_some());
    // 切回来以后再等 token 补上（另一条线程算的那一回）。
    session.wait_until("token 接着原来的", |s| {
        stats(s).is_some_and(|(t, _)| t >= tokens)
    });
    let (after_tokens, after_secs) = stats(&session).expect("读得出");
    assert!(
        after_secs >= secs,
        "读秒接着原来的：切走前 {secs}s，切回来 {after_secs}s\n{}",
        session.screen()
    );
    assert!(after_tokens >= tokens, "token 接着原来的");
    std::fs::write(session.work().join("go"), "").expect("写得进");
    session.wait_for("看到回报了。", "它报完了");
}
