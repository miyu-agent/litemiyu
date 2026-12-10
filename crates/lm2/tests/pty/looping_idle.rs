//! 她自己定节奏的循环的兜底（LP-1，2026-12-05 项目主人）：一轮结束了她没定下一次、也没停掉的，下一次在 25 分钟以后；出错、
//! 被 `Esc` 打断的那一轮也一样；只有明确的停（她带 `stop`、`/loop off`、`/stop`、关窗口）才结束。关掉窗口再开照旧只提示、
//! 不接着跑。
//!
//! 25 分钟照测试的口子 `LITEMIYU_TEST_LOOP_IDLE_MS` 换成一两秒（同 `LITEMIYU_TEST_IDLE_MS`），不真等。「没再跑」的照等过好几个
//! 兜底的时长、请求数没变认。

use std::time::Duration;

use lm2_testkit::{Piece, Reply};

use crate::cli::stream;
use crate::replies::{calls, says};
use crate::support::{Options, Session, served, served_replies};

/// 换掉 25 分钟的那个时长（毫秒）。
const IDLE_MS: &str = "1500";
/// 等这么久还没有下一个请求的，算兜底没再定下一次（兜底时长的好几倍）。
const QUIET: Duration = Duration::from_secs(5);
/// 输入框上面那一行的记号（后面跟着下一次的时刻）。
const CLOCK: &str = "\u{f017} ";

fn options() -> Options {
    with_idle(IDLE_MS)
}

fn with_idle(ms: &'static str) -> Options {
    Options {
        env: vec![("LITEMIYU_TEST_LOOP_IDLE_MS", ms)],
        ..Options::default()
    }
}

/// 输入框上面那一行写着下一次的时刻（钟的记号后面跟着数字；点开的那一步的图标也是这个钟，只认后面跟着时刻的）。
fn next_shown(session: &Session) -> bool {
    let screen = session.screen();
    screen.match_indices(CLOCK).any(|(at, mark)| {
        screen[at + mark.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
    })
}

/// 开一个她自己定节奏的循环，等第一轮回出 `answer`。
fn looping(base_url: &str, words: &str, answer: &str) -> Session {
    let session = Session::start_with(base_url, &[], &options());
    session.wait_for("❯", "输入框");
    session.type_text(&format!("/loop {words}"));
    session.press_enter();
    session.wait_for(answer, "第一轮她回了");
    session
}

#[test]
fn a_round_without_a_call_runs_again_after_the_idle_wait() {
    let server = served(vec![says(&["第一轮看过了😀"]), says(&["第二轮也看过了"])]);
    let session = looping(&server.base_url, "盯着部署🚀，好了告诉我", "第一轮看过了😀");
    session.wait_until("回执收了", |s| !s.screen().contains("已开始循环"));
    session.wait_for("第二轮也看过了", "没定下一次的：兜底的时长以后又跑了一轮");
    let screen = session.screen();
    assert!(
        screen.contains("循环 · 盯着部署🚀"),
        "时间线上那一行和她自己定的一样：{screen}"
    );
    let requests = server.received();
    let second = String::from_utf8_lossy(&requests[1]).into_owned();
    assert!(
        second.contains("<loop-wakeup") && second.contains("盯着部署🚀，好了告诉我"),
        "交进去的照 /loop 原来的话：{second}"
    );
    session.wait_until("下一次的时刻照常写着", next_shown);
    session.type_text("/loop off");
    session.press_enter();
    session.wait_for("已停止此会话的循环和定时触发。", "停了的回执");
}

#[test]
fn stop_from_the_ai_ends_the_loop() {
    let server = served(vec![
        calls("schedule_wakeup", r#"{"stop":true,"reason":"做完了"}"#),
        says(&["不用再看了。"]),
    ]);
    let session = looping(&server.base_url, "盯着部署", "不用再看了。");
    std::thread::sleep(QUIET);
    assert_eq!(server.received().len(), 2, "她带了 stop：不再兜底");
    session.wait_until("回执收了", |s| !s.screen().contains("已开始循环"));
    assert!(!next_shown(&session), "下一次的时刻没了");
}

/// 打 `command` 停掉以后不再跑。
fn stopped_by(command: &str) {
    let server = served(vec![says(&["第一轮看过了。"])]);
    let session = looping(&server.base_url, "盯着部署", "第一轮看过了。");
    session.type_text(command);
    session.press_enter();
    std::thread::sleep(QUIET);
    assert_eq!(server.received().len(), 1, "{command} 停掉了：不再兜底");
    session.wait_until("标记没了", |s| !next_shown(s));
}

#[test]
fn loop_off_ends_the_loop() {
    stopped_by("/loop off");
}

#[test]
fn stop_ends_the_loop() {
    stopped_by("/stop");
}

#[test]
fn a_round_that_failed_is_followed_by_the_next_one() {
    let server = served_replies(vec![
        Reply::error(
            400,
            &[("Content-Type", "application/json")],
            r#"{"error":{"message":"坏了一次"}}"#,
        ),
        stream(says(&["这一轮好了。"])),
    ]);
    let session = Session::start_with(&server.base_url, &[], &options());
    session.wait_for("❯", "输入框");
    session.type_text("/loop 盯着部署");
    session.press_enter();
    session.wait_for("这一轮好了。", "出错的那一轮以后照样兜底");
}

#[test]
fn a_round_interrupted_with_esc_is_followed_by_the_next_one() {
    let half =
        r#"data: {"choices":[{"index":0,"delta":{"content":"写到一半"},"finish_reason":null}]}"#;
    let server = served_replies(vec![
        Reply::stream(vec![
            Piece::Bytes(format!("{half}\n\n").into_bytes()),
            Piece::Stall,
        ]),
        stream(says(&["这一轮好了。"])),
    ]);
    let session = Session::start_with(&server.base_url, &[], &options());
    session.wait_for("❯", "输入框");
    session.type_text("/loop 盯着部署");
    session.press_enter();
    session.wait_for("写到一半", "第一轮在跑");
    session.press(b"\x1b");
    session.wait_for("再按一次 Esc 中断", "第一下只提示");
    session.press(b"\x1b");
    session.wait_for("已中断", "打断了");
    session.wait_until("下一次的时刻写着", next_shown);
    session.wait_for("这一轮好了。", "打断的那一轮以后照样兜底");
}

/// 兜底换成 8 秒：够关掉窗口（不到点），重开以后再等过它、不接着跑。
#[test]
fn closing_the_window_still_stops_it_and_reopening_does_not_resume() {
    let server = served(vec![says(&["第一轮看过了。"])]);
    let session = Session::start_with(&server.base_url, &[], &with_idle("8000"));
    session.wait_for("❯", "输入框");
    session.type_text("/loop 盯着部署");
    session.press_enter();
    session.wait_for("第一轮看过了。", "第一轮她回了");
    session.wait_until("下一次的时刻写着", next_shown);
    session.type_text("/exit");
    session.press_enter();
    assert!(session.wait_exit(), "/exit 退出");
    let again = session.another_with(&["-c"], &with_idle("8000"));
    again.wait_for(
        "上次关闭窗口时循环和定时触发已停止，输入 /loop 可以重新开始循环",
        "重开只提示",
    );
    std::thread::sleep(Duration::from_secs(10));
    assert_eq!(server.received().len(), 1, "重开以后不接着跑");
    assert!(!next_shown(&again), "输入框上面没有下一次的时刻");
}
