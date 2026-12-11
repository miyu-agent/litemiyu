//! shell 集成里排着的话随请求发出的那一刻就进正文（QV-1，2026-12-11 项目主人：「排队的消息已经发出去了，那么就不应该还是排队的
//! 样子了」）：答话时回车插的一句，被请求带上、模型还没回字时不再列在输入行上面（`↳`）；这时按 `Ctrl+Enter` 不打断，`Ctrl+C`
//! 照旧把它退回输入框（答完写回命令行），这一轮留着。

use std::time::Duration;

use lm2_testkit::{Piece, Reply};

use super::{say, terminal};
use crate::cli::{Home, serve, stream, until};
use crate::replies::says;

const B: &str = "顺便看看日期，中文结尾";

/// 一个字都不回，停住不动（插话时撤掉它、带上插的话重发）。
fn silent() -> Reply {
    Reply::stream(vec![Piece::Stall])
}

/// 先等 `secs` 秒一个字不回，再答 `said`。
fn late(secs: u64, said: &str) -> Reply {
    Reply::stream(vec![
        Piece::Wait(Duration::from_secs(secs)),
        Piece::Bytes(says(&[said]).into_bytes()),
    ])
}

/// 屏幕上有这一句、不是排着的样子。
fn in_conversation(shown: &str) -> bool {
    shown.contains(B) && !shown.contains(&format!("↳ {B}"))
}

#[test]
fn ctrl_enter_does_not_interrupt_for_words_already_sent_带上了的话进正文ctrl_enter不打断() {
    let server = serve(vec![silent(), late(8, "听到了插的话 ✅")]);
    let home = Home::new(Some(&server.base_url));
    let said = say(
        &home,
        &home.work,
        ("说慢一点", &terminal("carried-enter"), None),
        &[],
        |keys, shown| {
            until("头一次请求发出去了", || server.talks().len() == 1);
            keys.write_all(format!("{B}\r").as_bytes()).expect("敲得进");
            keys.flush().expect("敲得进");
            until("撤掉重发、带上了它", || {
                server.talks().get(1).is_some_and(|t| t.contains(B))
            });
            until("进了正文、不再排着", || in_conversation(&shown()));
            // 都已经发出：不打断。
            keys.write_all(b"\x1b[13;5u").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(said.shown.contains("听到了插的话 ✅"), "{:?}", said.shown);
    assert!(!said.shown.contains("已中断"), "没有打断：{:?}", said.shown);
    assert_eq!(server.talks().len(), 2, "没有另起一次请求");
}

#[test]
fn ctrl_c_returns_words_already_sent_带上了的话ctrl_c照旧退回() {
    let server = serve(vec![silent(), silent(), stream(says(&["不该有这一次"]))]);
    let home = Home::new(Some(&server.base_url));
    let leftover = home.work.join("leftover");
    let said = say(
        &home,
        &home.work,
        ("说慢一点", &terminal("carried-ctrl-c"), None),
        &["--leftover", &leftover.to_string_lossy()],
        |keys, shown| {
            until("头一次请求发出去了", || server.talks().len() == 1);
            keys.write_all(format!("{B}\r").as_bytes()).expect("敲得进");
            keys.flush().expect("敲得进");
            until("撤掉重发、带上了它", || {
                server.talks().get(1).is_some_and(|t| t.contains(B))
            });
            until("进了正文、不再排着", || in_conversation(&shown()));
            keys.write_all(b"\x03").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(
        said.code,
        Some(3),
        "被打断的照旧以 3 退出：{:?}",
        said.shown
    );
    let back = std::fs::read_to_string(&leftover).unwrap_or_default();
    assert!(back.contains(B), "退回来的话写回命令行：{back:?}");
    assert_eq!(home.sessions().len(), 1, "这一轮留着，会话没删");
    assert!(
        server.talks().iter().skip(2).all(|t| !t.contains(B)),
        "退回以后的请求里没有它"
    );
}
