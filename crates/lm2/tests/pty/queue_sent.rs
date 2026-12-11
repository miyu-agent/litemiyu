//! 排着的话随请求发出的那一刻就进正文（QV-1，2026-12-11 项目主人：「排队的消息已经发出去了，那么就不应该还是排队的样子了」）：
//! 回答时排一句，下一次请求带上它、模型还一个字没回的时候，输入框上方的排队区已经没有它，正文里有；这时按 `Ctrl+Enter` 不打断，
//! 回答照常出来。带上以后按 `Ctrl+C`，它照旧回到输入框。

use std::time::Duration;

use lm2_testkit::{Piece, Reply};

use crate::cli::{serve, stream, until};
use crate::replies::{says, says_then_calls};
use crate::support::{Options, Session};

const A: &str = "先读一下 a.txt 🙂";
const B: &str = "不用做手机版，中文结尾";
const SAID: &str = "照常的回答 ✅";

fn narrow() -> Options {
    Options {
        cols: Some(100),
        ..Options::default()
    }
}

/// 先回半句话、停 3 秒，再调 `read`：这时说的话排着（已经回了字的请求不撤掉重发），结果以后的那次请求带上它。
fn slow_call() -> Reply {
    let body = says_then_calls("我先看看 🙂", "read", r#"{"file_path":"a.txt"}"#);
    let cut = body.find("data:").map_or(0, |first| {
        body[first + 5..]
            .find("data:")
            .map_or(0, |at| first + 5 + at)
    });
    Reply::stream(vec![
        Piece::Bytes(body.as_bytes()[..cut].to_vec()),
        Piece::Wait(Duration::from_secs(3)),
        Piece::Bytes(body.as_bytes()[cut..].to_vec()),
    ])
}

/// 先 `secs` 秒一个字不回，再答。
fn late(secs: u64, said: &str) -> Reply {
    Reply::stream(vec![
        Piece::Wait(Duration::from_secs(secs)),
        Piece::Bytes(says(&[said]).into_bytes()),
    ])
}

/// 说 A；她回了半句话时排一句 B；等结果以后的那次请求带上 B（`second` 是那一次的回答）。
fn carried(second: Reply) -> (crate::cli::Served, Session) {
    let server = serve(vec![slow_call(), second, stream(says(&["不该有这一次"]))]);
    let session = Session::start_with(&server.base_url, &[("a.txt", "文件里的字😀\n")], &narrow());
    session.wait_for("❯", "输入框");
    session.type_text(A);
    session.press_enter();
    session.wait_for("我先看看", "头一次请求回了半句");
    session.type_text(B);
    session.press_enter();
    session.wait_for(&format!("↳ {B}"), "还没被带上：排着");
    until("结果以后的那次请求带上了 B", || {
        server.talks().get(1).is_some_and(|t| t.contains(B))
    });
    session.wait_until("随请求发出：排队区没有它，正文里有", |s| {
        let screen = s.screen();
        !screen.contains('↳') && screen.lines().any(|l| l.contains(B) && !l.contains('❯'))
    });
    (server, session)
}

#[test]
fn words_sent_with_a_request_leave_the_queue_before_the_model_answers_发出去就不再排着() {
    let (server, session) = carried(late(6, SAID));
    // 模型还没出字（还在等它的第一个字）：正文里 B 在回答前面那段时间线后面。
    let screen = session.screen();
    assert!(!screen.contains(SAID), "模型还没回字：\n{screen}");
    let row = |needle: &str| {
        screen
            .lines()
            .position(|l| l.contains(needle) && !l.contains('❯'))
            .unwrap_or_else(|| panic!("屏幕上有「{needle}」：\n{screen}"))
    };
    assert!(row("我先看看") < row(B), "接在前面的回答后面：\n{screen}");
    // 输入框空着、都已经发出：`Ctrl+Enter` 不打断，回答照常出来。
    session.press(b"\x1b[13;5u");
    session.wait_done(SAID, "带上它的那次照常答完");
    let screen = session.screen();
    assert!(!screen.contains("已中断"), "没有打断：\n{screen}");
    assert_eq!(server.talks().len(), 2, "没有另起一次请求");
}

#[test]
fn ctrl_c_after_the_request_carried_the_words_returns_them_to_the_input_带上以后ctrl_c回到输入框() {
    let (server, session) = carried(late(40, "不该等到这一份"));
    session.press(b"\x03");
    session.wait_until("回到输入框、正文里撤掉", |s| {
        let screen = s.screen();
        screen.lines().any(|l| l.contains(&format!("❯ {B}")))
            && !screen.lines().any(|l| l.contains(B) && !l.contains('❯'))
    });
    session.wait_for("已中断", "这一轮打断了");
    assert!(
        server.talks().iter().skip(2).all(|t| !t.contains(B)),
        "退回以后的请求里没有它"
    );
}
