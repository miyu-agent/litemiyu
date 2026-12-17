//! CT-9k（2026-12-15）：配置里模型只写了默认的思考程度（`effort = "high"`）、没写有哪几档（`reasoning = [...]`），模型目录里也
//! 没有这个模型时，以前请求不带思考程度、`/effort` 说没有可选的，用户以为设了其实没设。现在档位照接口的常见几档（OpenAI Chat 是
//! `low`、`medium`、`high`），写的那一档照样发、照样显示、照样能换。全屏、`ask`、子代理在这里，ACP 在 `acp/effort.rs`。数据在
//! 临时目录，供应商是本机的假服务器，不取模型目录。

use crate::agents_effort::{fake, main_sent, other, reported, sent};
use crate::cli::{Home, Input};
use crate::replies::says;
use crate::support::{Session, served, served_by_streams};

/// `fake/m1`、`other/small` 两个模型都只写默认的那一档（`m1` 写 `m1`、`small` 写 `small`），不写有哪几档。
pub(crate) fn written_only(fake: &str, other: &str, m1: &str, small: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{fake}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\neffort = \"{m1}\"\n\n\
         [providers.other]\ndriver = \"openai-chat\"\nbase_url = \"{other}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.other.models.\"small\"]\nwindow = 32000\neffort = \"{small}\"\n\n\
         [models]\nchat = \"fake/m1\"\nlite = \"other/small\"\n\n[ui]\nlanguage = \"zh\"\n\n[tui]\nkeys = \"arrows\"\n"
    )
}

/// 说 `text` 的那一次请求的请求体。
fn body_of(bodies: &[Vec<u8>], text: &str) -> String {
    bodies
        .iter()
        .rev()
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .find(|b| b.contains(text))
        .unwrap_or_else(|| panic!("没有说「{text}」的那次请求"))
}

/// 底栏那一行：输入框下边框的下一行。
fn footer(screen: &str) -> String {
    let lines: Vec<&str> = screen.lines().collect();
    lines
        .iter()
        .rposition(|l| l.contains('╰'))
        .and_then(|at| lines.get(at + 1))
        .map_or_else(String::new, |l| (*l).to_owned())
}

#[test]
fn a_written_effort_without_levels_is_sent_shown_and_offered_in_the_full_screen() {
    let server = served(vec![says(&["一。"]), says(&["二。"])]);
    let text = written_only(&server.base_url, "http://127.0.0.1:9/v1", "high", "low");
    let session = Session::launch(Some(&text), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("头一句 😀");
    session.press_enter();
    session.wait_done("一。", "答完");
    let first = body_of(&server.received(), "头一句");
    assert!(
        first.contains("\"reasoning_effort\":\"high\""),
        "配置里写的 high 照样发：{first}"
    );
    // 底栏、`/status` 写这一档。
    session.wait_until("底栏写 high", |s| footer(&s.screen()).contains("· high"));
    session.type_text("/status");
    session.press_enter();
    let screen = session.wait_for("会话 ID", "状态框");
    assert!(screen.contains("思考 high"), "{screen}");
    session.press(b"\x1b");
    session.wait_until("Esc 关", |s| !s.screen().contains("会话 ID"));
    // `/effort` 列出常见的三档，不说没有可选的；选 low 按 `s`，下一句照 low 发。
    session.type_text("/effort");
    session.press_enter();
    let screen = session.wait_for("medium", "列出几档");
    assert!(!screen.contains("没有可选的思考程度"), "{screen}");
    for level in ["low", "medium", "high"] {
        assert!(screen.contains(level), "有 {level}：{screen}");
    }
    assert!(!screen.contains("max"), "OpenAI Chat 没有 max：{screen}");
    // 第 0 行「默认」，第 1 行 low。
    for _ in 0..4 {
        session.press(b"\x1b[A");
    }
    session.press(b"\x1b[B");
    session.press(b"s");
    session.wait_until("窗关了", |s| !s.screen().contains("─ 思考程度"));
    session.type_text("第二句");
    session.press_enter();
    session.wait_done("二。", "答完");
    let second = body_of(&server.received(), "第二句");
    assert!(
        second.contains("\"reasoning_effort\":\"low\""),
        "换成的 low：{second}"
    );
}

/// 配置写的那一档不在常见几档里（OpenAI Chat 没有 `max`）：照原来「不是这个模型有的一档」办，当没写，请求不带。
#[test]
fn a_written_effort_outside_the_common_levels_is_left_out() {
    let server = served(vec![says(&["一。"])]);
    let home = Home::new(None);
    home.write_config(&written_only(
        &server.base_url,
        "http://127.0.0.1:9/v1",
        "max",
        "low",
    ));
    let out = home.run(&["ask", "头一句"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let first = body_of(&server.received(), "头一句");
    assert!(!first.contains("reasoning_effort"), "不带：{first}");
}

/// `ask` 发、它派的同一个模型的子代理跟着发；换了模型的照那个模型写的那一档（也没写有哪几档）。
#[test]
fn ask_and_its_subagents_send_a_written_effort_without_levels() {
    let tag = "[eg]";
    let home = Home::new(None);
    home.write_config(&written_only(
        &served_by_streams(fake),
        &served_by_streams(other),
        "high",
        "low",
    ));
    for (text, kind) in [("派普通", "plain"), ("派轻量", "lite")] {
        let out = home.run(&["ask", &format!("{tag} {text}")], Input::Null);
        assert_eq!(out.code, Some(0), "{out:?}");
        assert!(reported(tag, kind), "ask 等到了 {kind} 的回报：{out:?}");
    }
    assert_eq!(main_sent(tag), Some(Some("high".into())), "ask 照 high 发");
    assert_eq!(
        sent(tag, "plain"),
        Some(Some("high".into())),
        "普通子代理跟着 high"
    );
    assert_eq!(
        sent(tag, "lite"),
        Some(Some("low".into())),
        "换了模型的照 small 写的 low"
    );
}
