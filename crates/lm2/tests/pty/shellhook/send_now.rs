//! shell 集成里答话时按 `Ctrl+Enter`（SH-7，2026-12-07 项目主人：「我希望 shellhook 加上 ctrl+enter」）：同全屏，不等这一轮结束，
//! 打断当前的回答，把排着的话、正在打的那一行马上发出去。前台进原始模式时打开 kitty 键盘协议的头一档，认得的终端把它报成
//! `ESC [ 13 ; 5 u`；不认得的终端里它就是回车，照插话办（排着，这一轮答完再听到）。

use lm2_testkit::{Piece, Reply};

use super::{say, terminal};
use crate::cli::{Home, serve, stream, until};
use crate::replies::says;

/// 先说一截、停住不动的回答：不打断就一直不完。
fn stalled(said: &str) -> Reply {
    let whole = says(&[said]);
    let end = whole
        .rfind("data: {\"choices\":[{\"index\":0,\"delta\":{},")
        .expect("有收尾的那一条");
    Reply::stream(vec![
        Piece::Bytes(whole.as_bytes()[..end].to_vec()),
        Piece::Stall,
    ])
}

#[test]
fn ctrl_enter_during_the_answer_interrupts_and_sends_what_is_typed_now() {
    let server = serve(vec![
        stalled("说了一截🙂"),
        stream(says(&["马上听到了插的话"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let leftover = home.work.join("leftover");
    let said = say(
        &home,
        &home.work,
        ("说慢一点", &terminal("send-now"), None),
        &["--leftover", &leftover.to_string_lossy()],
        |keys, shown| {
            until("说了一截", || shown().contains("说了一截🙂"));
            keys.write_all("马上看看这个😀".as_bytes()).expect("敲得进");
            // kitty 键盘协议里的 `Ctrl+Enter`。
            keys.write_all(b"\x1b[13;5u").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "打断以后马上另开了一次请求");
    assert!(talks[1].contains("马上看看这个😀"), "{}", talks[1]);
    assert!(said.shown.contains("马上听到了插的话"), "{:?}", said.shown);
    assert!(!leftover.exists(), "发出去了的不回到命令行");
    // 前台进原始模式时打开、收工时关掉 kitty 键盘协议的头一档。
    let raw = String::from_utf8_lossy(&said.raw);
    let on = raw.find("\u{1b}[>1u").expect("打开了");
    let off = raw.rfind("\u{1b}[<1u").expect("关掉了");
    assert!(on < off, "{raw:?}");
}

#[test]
fn ctrl_enter_from_a_terminal_that_cannot_tell_it_is_a_plain_interjection() {
    // 认不出 `Ctrl+Enter` 的终端发来的就是回车：照插话办，这一轮照常答完、不打断，插的话下一次请求听到。
    let whole = says(&["前半截", "后半截"]);
    let cut = whole
        .find("后半截")
        .map_or(0, |at| whole[..at].rfind("data:").unwrap_or(0));
    let server = serve(vec![
        Reply::stream(vec![
            Piece::Bytes(whole.as_bytes()[..cut].to_vec()),
            Piece::Wait(std::time::Duration::from_millis(1500)),
            Piece::Bytes(whole.as_bytes()[cut..].to_vec()),
        ]),
        stream(says(&["听到了插的话"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let said = say(
        &home,
        &home.work,
        ("说慢一点", &terminal("send-now-plain"), None),
        &[],
        |keys, shown| {
            until("前半截印出来了", || shown().contains("前半截"));
            keys.write_all("顺便看看日期\r".as_bytes()).expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(
        said.shown.contains("后半截"),
        "没有打断，这一轮照常答完：{:?}",
        said.shown
    );
    let talks = server.talks();
    assert_eq!(talks.len(), 2);
    assert!(talks[1].contains("顺便看看日期"), "{}", talks[1]);
}
