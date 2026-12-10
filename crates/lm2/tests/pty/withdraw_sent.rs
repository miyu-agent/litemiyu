//! 带上了但模型还没回字的话可以退回（WD-1，2026-12-04 项目主人定）：一轮在跑时你说的一句被下一次请求带上了，那次请求一个字还没回
//! （界面上它还排着、写着「点击撤回」），点那一行、`Ctrl+C`、`/undo` 都退得回：它回到输入框，日志里记一条退回，在路上的请求撤掉、
//! 不带它重发，回答照常出来。那次请求已经回了字的，它已经挪进正文，不再有「点击撤回」。
//!
//! 怎么让它被下一次请求带上：头一次请求先回半句话、停一下再调 `read`，这时说的话排着（已经回了字的请求不撤掉重发）；结果出来以后
//! 的下一次请求带上它，这一次先不回字。另一种是项目主人截图里的：在等模型、一个字没回的时候说一句（撤掉重发带上它）。

use std::time::Duration;

use lm2_testkit::{Piece, Reply};

use crate::cli::{Served, serve, stream, until};
use crate::replies::{says, says_then_calls};
use crate::support::{Options, Session};

const A: &str = "先读一下 a.txt 🙂";
const B: &str = "不用做手机版，中文结尾";
const B2: &str = "顺便看看测试 🐍";
const SAID: &str = "照常的回答 ✅";
const C: &str = "换一句说 🎉";

/// 先回半句话、停 3 秒，再调 `read`。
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

/// 先 40 秒一个字不回（退回时撤掉它）。
fn silent() -> Reply {
    Reply::stream(vec![
        Piece::Wait(Duration::from_secs(40)),
        Piece::Bytes(says(&["不该出现的回答"]).into_bytes()),
    ])
}

fn narrow() -> Options {
    Options {
        cols: Some(100),
        ..Options::default()
    }
}

/// 说 A；她回了半句话、还没调工具时说 `words`（排着）；结果以后的那次请求带上它们、一个字不回。交回假模型和窗口。
fn carried(words: &[&str], more: Vec<Reply>) -> (Served, Session) {
    let mut replies = vec![slow_call(), silent()];
    replies.extend(more);
    let server = serve(replies);
    let session = Session::start_with(&server.base_url, &[("a.txt", "文件里的字😀\n")], &narrow());
    session.wait_for("❯", "输入框");
    session.type_text(A);
    session.press_enter();
    session.wait_for("我先看看", "头一次请求回了半句");
    for w in words {
        session.type_text(w);
        session.press_enter();
        session.wait_for(&format!("↳ {w}"), "排着");
    }
    until("结果以后的那次请求带上了", || {
        server
            .talks()
            .get(1)
            .is_some_and(|t| words.iter().all(|w| t.contains(w)))
    });
    for w in words {
        session.wait_for(&format!("↳ {w}"), "带上了、还没回字：照旧排着");
    }
    (server, session)
}

/// 点排着的那一行。
fn click_queued(session: &Session, words: &str) {
    let screen = session.screen();
    let row = screen
        .lines()
        .position(|l| l.contains(&format!("↳ {words}")))
        .expect("排着的那一行在屏幕上");
    let col = screen
        .lines()
        .nth(row)
        .and_then(|l| l.find('↳'))
        .unwrap_or(0);
    let col = screen
        .lines()
        .nth(row)
        .map_or(0, |l| l[..col].chars().count());
    session.click(
        u16::try_from(col + 2).expect("列"),
        u16::try_from(row).expect("行"),
    );
}

fn back_in_input(session: &Session, words: &str) {
    session.wait_until("那一句回到输入框、不再排着", |s| {
        let screen = s.screen();
        screen.lines().any(|l| l.contains(&format!("❯ {words}")))
            && !screen.contains(&format!("↳ {words}"))
    });
    assert!(
        !session.screen().contains("无法撤回"),
        "没有「已经发出，无法撤回」：\n{}",
        session.screen()
    );
}

/// 会话日志里有一条退回。
fn logged_withdraw(session: &Session) -> bool {
    let sessions = crate::support::paths::Paths::under(session.data()).sessions();
    std::fs::read_dir(sessions)
        .into_iter()
        .flatten()
        .flatten()
        .any(|dir| {
            std::fs::read_to_string(dir.path().join("log.jsonl"))
                .is_ok_and(|log| log.lines().any(|l| l.starts_with(r#"{"k":"withdraw""#)))
        })
}

#[test]
fn clicking_words_carried_by_a_request_that_said_nothing_yet_takes_them_back() {
    let (server, session) = carried(&[B], vec![stream(says(&[SAID]))]);
    click_queued(&session, B);
    back_in_input(&session, B);
    session.wait_done(SAID, "不带它重发的那一次照常答完");
    assert!(logged_withdraw(&session), "日志里记了退回");
    let talks = server.talks();
    let last = talks.last().expect("有请求");
    assert!(!last.contains(B), "真正被回答的那次请求里没有它：{last}");
    assert!(last.contains("文件里的字"), "结果照旧带着：{last}");
}

#[test]
fn ctrl_c_takes_back_words_carried_by_a_request_that_said_nothing_yet() {
    let (server, session) = carried(&[B], vec![stream(says(&[SAID]))]);
    session.press(b"\x03");
    back_in_input(&session, B);
    assert!(logged_withdraw(&session), "日志里记了退回");
    // 这一轮被打断了；接着说一句，请求里没有退回的那一句。
    session.wait_for("已中断", "这一轮打断了");
    // 放回输入框的那一句用 `Ctrl+C` 清掉（不在回答时 `Ctrl+C` 清空输入框）。
    session.press(b"\x03");
    session.wait_until("输入框清空了", |s| {
        !s.screen().lines().any(|l| l.contains(&format!("❯ {B}")))
    });
    session.type_text(C);
    session.press_enter();
    session.wait_done(SAID, "接着说的一句答完");
    let last = server.talks().last().expect("有请求").clone();
    assert!(!last.contains(B) && last.contains(C), "{last}");
}

#[test]
fn undo_takes_back_words_carried_by_a_request_that_said_nothing_yet() {
    let (server, session) = carried(&[B], vec![stream(says(&[SAID]))]);
    session.type_text("/undo");
    session.press_enter();
    back_in_input(&session, B);
    session.wait_done(SAID, "不带它重发的那一次照常答完");
    assert!(logged_withdraw(&session), "日志里记了退回");
    let last = server.talks().last().expect("有请求").clone();
    assert!(!last.contains(B), "{last}");
}

#[test]
fn of_two_carried_sentences_one_is_taken_back_and_the_other_stays() {
    let (server, session) = carried(&[B, B2], vec![stream(says(&[SAID]))]);
    click_queued(&session, B2);
    back_in_input(&session, B2);
    session.wait_done(SAID, "带着另一句重发的那一次答完");
    let last = server.talks().last().expect("有请求").clone();
    assert!(
        last.contains(B) && !last.contains(B2),
        "留一句、退一句：{last}"
    );
}

#[test]
fn words_carried_while_waiting_for_the_first_reply_come_back_too() {
    // 项目主人截图里的：一轮在等模型、一个字没回的时候说一句，撤掉重发带上它；这时点它。
    let server = serve(vec![silent(), silent(), stream(says(&[SAID]))]);
    let session = Session::start_with(&server.base_url, &[], &narrow());
    session.wait_for("❯", "输入框");
    session.type_text(A);
    session.press_enter();
    until("头一次请求发出去了", || server.talks().len() == 1);
    session.type_text(B);
    session.press_enter();
    until("撤掉重发、带上了它", || {
        server.talks().get(1).is_some_and(|t| t.contains(B))
    });
    session.wait_for(&format!("↳ {B}"), "带上了、还没回字：照旧排着");
    click_queued(&session, B);
    back_in_input(&session, B);
    session.wait_done(SAID, "不带它重发的那一次照常答完");
    let talks = server.talks();
    assert_eq!(talks.len(), 3, "开轮、带上它的一次、退回以后重发的一次");
    assert!(
        talks[2].contains(A) && !talks[2].contains(B),
        "{}",
        talks[2]
    );
}

#[test]
fn words_carried_by_a_request_that_already_spoke_are_in_the_conversation() {
    // 带上它的那次请求先回了半句：它挪进正文，没有排着的那一行，也就没有「点击撤回」。
    let speaking = {
        let body = says(&["回了一半 🙂", "说完了 ✅"]);
        let cut = body
            .find("说完了")
            .map_or(0, |at| body[..at].rfind("data:").unwrap_or(0));
        Reply::stream(vec![
            Piece::Bytes(body.as_bytes()[..cut].to_vec()),
            Piece::Wait(Duration::from_secs(3)),
            Piece::Bytes(body.as_bytes()[cut..].to_vec()),
        ])
    };
    let server = serve(vec![slow_call(), speaking]);
    let session = Session::start_with(&server.base_url, &[("a.txt", "文件里的字😀\n")], &narrow());
    session.wait_for("❯", "输入框");
    session.type_text(A);
    session.press_enter();
    session.wait_for("我先看看", "头一次请求回了半句");
    session.type_text(B);
    session.press_enter();
    session.wait_for("回了一半", "带上它的那次回了字");
    let screen = session.screen();
    assert!(!screen.contains(&format!("↳ {B}")), "不再排着：\n{screen}");
    assert!(
        screen.lines().any(|l| l.contains(B) && !l.contains('❯')),
        "在正文里：\n{screen}"
    );
    session.wait_done("说完了", "答完");
    assert!(server.talks()[1].contains(B));
}
