//! 撤掉重发（同发行版 2026.11.3 的 `supersede.rs`，项目主人 2026-10-14 定；2026-11-28 帮手九十一，功能核对 D-8）：全屏里第一句发出去、
//! 模型一个字都还没回的时候又说一句，撤掉这一次请求、两句一起重发，模型一次就看到两句；已经开始回字的照旧排着，等这一次答完。

use std::time::Duration;

use lm2_testkit::{Piece, Reply};

use crate::cli::{serve, stream, until};
use crate::replies::says;
use crate::support::Session;

/// 一次请求里的消息（不算系统提示）：(角色, 内容)。
fn messages(body: &str) -> Vec<(String, String)> {
    let json: serde_json::Value = serde_json::from_str(body).expect("请求体是 JSON");
    json["messages"]
        .as_array()
        .expect("有消息")
        .iter()
        .filter(|m| m["role"] != "system")
        .map(|m| {
            (
                m["role"].as_str().unwrap_or_default().to_owned(),
                m["content"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

#[test]
fn a_second_sentence_before_any_reply_is_sent_together_with_the_first() {
    let server = serve(vec![
        Reply::stream(vec![
            Piece::Wait(Duration::from_secs(4)),
            Piece::Bytes(says(&["第一次的回答"]).into_bytes()),
        ]),
        stream(says(&["两句一起答 🙂"])),
    ]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("先写个脚本");
    session.press_enter();
    until("第一次请求发出去了", || server.talks().len() == 1);
    session.type_text("对了，用 Python 写 🐍");
    session.press_enter();
    session.wait_for("两句一起答", "撤掉重发的那一次的回答");
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "撤掉的一次、重发的一次");
    let second = messages(&talks[1]);
    let roles: Vec<&str> = second.iter().map(|(r, _)| r.as_str()).collect();
    assert_eq!(roles, ["user"], "重发的那一次只有一条 user：{second:?}");
    assert!(
        second[0].1.ends_with("先写个脚本\n对了，用 Python 写 🐍"),
        "{second:?}"
    );
    std::thread::sleep(Duration::from_millis(4500));
    assert!(
        !session.screen().contains("第一次的回答"),
        "撤掉的那一次的回答不画"
    );
    assert_eq!(server.talks().len(), 2, "不再另起一轮");
}

#[test]
fn a_sentence_after_the_reply_has_begun_waits_for_it() {
    let body = says(&["前半截", "后半截"]);
    let cut = body
        .find("后半截")
        .map_or(0, |at| body[..at].rfind("data:").unwrap_or(0));
    let server = serve(vec![
        Reply::stream(vec![
            Piece::Bytes(body.as_bytes()[..cut].to_vec()),
            Piece::Wait(Duration::from_millis(2500)),
            Piece::Bytes(body.as_bytes()[cut..].to_vec()),
        ]),
        stream(says(&["听到了 👂"])),
    ]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("说慢一点");
    session.press_enter();
    session.wait_for("前半截", "回答的前一截");
    session.type_text("顺便看看日期");
    session.press_enter();
    session.wait_for("听到了", "插的话那一轮");
    let second = messages(&server.talks()[1]);
    let roles: Vec<&str> = second.iter().map(|(r, _)| r.as_str()).collect();
    assert_eq!(roles, ["user", "assistant", "user"], "{second:?}");
    assert_eq!(second[1].1, "前半截后半截");
}
