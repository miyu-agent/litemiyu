//! 派生的深度上限是五层（DP-1，2026-12-06 项目主人定：连主会话五层，`lm2_core::agents::DEPTH` 是 4）。
//!
//! - `ask` 里一层层派到第四层子代理：第四层的工具表里没有 `subagent`，它照样调的照「没有这件工具」回；五层一层层报回来，主会话
//!   收到最后的回报。哪一层少了什么，那一层的回答写 `BAD`，一路带到主会话那一句。
//! - 全屏界面里派到第四层，第四层等工作目录里的 `go` 文件（最多等 60 秒，测试中途失败也自己退出）：一层层切进去（TR-2：停在
//!   主会话时只有第一层），切进第四层时一路五层都列着；停掉第二层，下面两层跟着停，不用等 `go`。
//!
//! 数据目录、家目录都在临时目录里，模型是本机的假服务器（照请求现回，`served_by`）。

use crate::cli::{Home, Input};
use crate::replies::{calls, says};
use crate::support::{Session, served_by};

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";

/// 第四层的工具表里没有 `subagent`，它硬调的那一下回的那一句（`resources/core/tool-results/unknown.txt`，请求体里引号转义过）。
const NO_TOOL: &str = r#"There is no tool named \"subagent\"."#;

/// 请求是第几层子代理的（交代里写着 `[[L几]]`，是请求里头一处）；主会话的是 0。
fn level(body: &str) -> usize {
    if !body.contains(CHILD) {
        return 0;
    }
    body.split("[[L")
        .nth(1)
        .and_then(|rest| rest.split("]]").next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// 派下一层：交代里写它是第几层。
fn send(next: usize) -> String {
    calls(
        "subagent",
        &format!(r#"{{"description":"第{next}层😀","prompt":"[[L{next}]] 往下派。"}}"#),
    )
}

/// `ask` 那一条：每一层派下一层，收到回报照下一层说的写 OK 或 BAD；第四层没有 `subagent` 工具、硬调被拒才算 OK。
fn chain(body: &str) -> String {
    let tool = body.contains(r#""role":"tool""#);
    let report = body.contains("<subagent-report");
    match level(body) {
        4 if !tool && body.contains(r#""name":"subagent""#) => says(&["L4:BAD 有派的工具"]),
        4 if !tool => send(5),
        4 if body.contains(NO_TOOL) => says(&["L4:OK"]),
        4 => says(&["L4:BAD 没被拒"]),
        n if !tool => send(n + 1),
        n if report => {
            let ok = body.contains(&format!("L{}:OK", n + 1));
            match n {
                0 => says(&[if ok {
                    "全部报回来了：OK"
                } else {
                    "全部报回来了：BAD"
                }]),
                _ => says(&[&format!("L{n}:{}", if ok { "OK" } else { "BAD" })]),
            }
        }
        _ => says(&["派出去了。"]),
    }
}

#[test]
fn ask_sends_four_levels_down_and_the_fourth_cannot_send_more() {
    let base_url = served_by(chain);
    let home = Home::new(Some(&base_url));
    let out = home.run(&["ask", "一层层派下去"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(
        out.stdout.contains("全部报回来了：OK"),
        "五层一层层报回来、第四层派不出去：{out:?}"
    );
}

/// 全屏那一条：一层层派到第四层，第四层跑一条等 `go` 的命令。
fn waiting(body: &str) -> String {
    let tool = body.contains(r#""role":"tool""#);
    let report = body.contains("<subagent-report");
    match level(body) {
        4 if tool => says(&["L4 等到了。"]),
        4 => calls(
            "shell",
            r#"{"command":"sh -c 'i=0; until [ -e go ] || [ $i -ge 1200 ]; do sleep 0.05; i=$((i+1)); done'","description":"Wait for go"}"#,
        ),
        _ if report => says(&["收到回报。"]),
        _ if tool => says(&["派出去了。"]),
        n => send(n + 1),
    }
}

#[test]
fn five_levels_show_as_a_tree_and_stopping_the_second_stops_those_below() {
    let base_url = served_by(waiting);
    let session = Session::start(&base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("一层层派下去");
    session.press_enter();
    // 停在主会话（TR-2）：只有第一层，写它直接派的在跑的一个。一层层点进去，下一层才列出来。
    session.wait_for("○ 第1层😀（+1）", "第一层收着");
    for n in 1..=4 {
        let row = session
            .row_of(0, &format!("○ 第{n}层😀"))
            .unwrap_or_else(|| panic!("第 {n} 层那一行：\n{}", session.screen()));
        session.click(12, row);
        session.wait_for(&format!("子代理 · 第{n}层😀"), "切进了这一层");
        session.wait_for(&format!("● 第{n}层😀"), "正在看它");
    }
    let screen = session.screen();
    for n in 1..=4 {
        assert!(
            screen.contains(&format!("第{n}层😀")),
            "切进第四层：一路五层都列着（第 {n} 层）：\n{screen}"
        );
    }
    assert!(!screen.contains("（+"), "这一路都展开了：\n{screen}");
    session.shot("five-levels");
    // 切回第一层：第二层收着；键盘 ↓ 进状态行（主会话那一行），再 ↓ 两下到第二层，按 x 停掉它，下面两层跟着停，不再列。
    let first = session.row_of(0, "○ 第1层😀").expect("第一层那一行");
    session.click(12, first);
    session.wait_for("└ ○ 第2层😀（+1）", "切回第一层：第二层收着");
    session.press(b"\x1b[B");
    session.wait_for("❯ ○ 主会话", "焦点到了主会话那一行");
    session.press(b"\x1b[B");
    session.wait_for("❯ ● 第1层😀", "焦点到了第一层");
    session.press(b"\x1b[B");
    session.wait_for("❯ └ ○ 第2层😀", "焦点到了第二层");
    session.press(b"x");
    session.wait_until("第二层往下都停了", |s| {
        let screen = s.screen();
        !screen.contains("第2层😀") && !screen.contains("第3层😀") && !screen.contains("第4层😀")
    });
    assert!(
        !session.screen().contains("任务已结束"),
        "停得掉，不是不认得的任务"
    );
}
