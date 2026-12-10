//! `/undo` 每次只撤回到你最近发出的那一句话之前（UN-1，2026-12-03 项目主人定）：一轮在跑时你插的一句被后来的请求带上了，第一次
//! `/undo` 只撤它和它以后的（这一轮开头那句话、它之前的调用和结果留着），它回到输入框；第二次才撤这一轮开头的那句话。`/restore`
//! 放回来以后，发给模型的和撤之前一样。撤到一轮中间以后接着说一句、关掉重开，照样对。
//!
//! 插话的办法：第一次请求调 `read`，结果出来、第二次请求一个字还没回的时候说一句（照「撤掉重发」那样带上它重发，`supersede.rs`）。

use std::time::Duration;

use lm2_testkit::{Piece, Reply};

use crate::cli::{Served, serve, serve_by, stream, until};
use crate::replies::{calls, says};
use crate::support::{Options, Session};

const A: &str = "先读一下 a.txt 🙂";
const B: &str = "顺便说说里面写了什么，中文结尾";
const B_SAID: &str = "插话以后的回答 🎉";
const C: &str = "换个说法：只要第一行 🐍";
const C_SAID: &str = "换了说法以后的回答 ✅";
const FILE: &str = "文件里的字😀";

/// 一次请求里的消息（不算系统提示）：(角色, 内容)；调工具的那一条内容写成调了什么。
fn messages(body: &str) -> Vec<(String, String)> {
    let json: serde_json::Value = serde_json::from_str(body).expect("请求体是 JSON");
    json["messages"]
        .as_array()
        .expect("有消息")
        .iter()
        .filter(|m| m["role"] != "system")
        .map(|m| {
            let content = match m["content"].as_str() {
                Some(text) => text.to_owned(),
                None => m["tool_calls"].to_string(),
            };
            (m["role"].as_str().unwrap_or_default().to_owned(), content)
        })
        .collect()
}

/// 一次请求的消息原样（JSON 的值，不算系统提示）。
fn raw(body: &str) -> Vec<serde_json::Value> {
    let json: serde_json::Value = serde_json::from_str(body).expect("请求体是 JSON");
    json["messages"].as_array().expect("有消息").clone()
}

/// 说 A，她调 `read`；结果出来、下一次请求还没回字时插一句 B（撤掉重发，带上 B），她答完。交回假模型和窗口。
fn insert_b(enter: &[u8], more: Vec<Reply>) -> (Served, Session) {
    let mut replies = vec![
        stream(calls("read", r#"{"file_path":"a.txt"}"#)),
        // 第二次请求：插话时撤掉（一个字都还没回）。
        Reply::stream(vec![
            Piece::Wait(Duration::from_secs(6)),
            Piece::Bytes(says(&["撤掉的那一次的回答"]).into_bytes()),
        ]),
        stream(says(&[B_SAID])),
    ];
    replies.extend(more);
    let server = serve(replies);
    let session = insert_b_with(&server, enter);
    (server, session)
}

/// 同 [`insert_b`]，假模型由调的一方起好。
fn insert_b_with(server: &Served, enter: &[u8]) -> Session {
    let session = Session::start_with(
        &server.base_url,
        &[("a.txt", &format!("{FILE}\n"))],
        &narrow(),
    );
    session.wait_for("❯", "输入框");
    session.type_text(A);
    session.press_enter();
    until("结果出来、第二次请求发出去了", || {
        server.talks().len() == 2
    });
    session.type_text(B);
    session.press(enter);
    session.wait_done(B_SAID, "插话以后这一轮答完");
    session
}

/// 照请求的内容回（AF-4）：`Ctrl+Enter` 插话时，撤掉重发的那一次和打断以后另开的一轮都可能带上 B，忙的机器上哪一次先到、
/// 哪一次被打断了不一定；照先后回的话，「插话以后的回答」会被被打断的那一次拿走，另开的一轮拿到的是给 C 的那一份。
fn by_content(body: &str) -> Reply {
    if body.contains(C) {
        stream(says(&[C_SAID]))
    } else if body.contains(B) {
        stream(says(&[B_SAID]))
    } else if body.contains(r#""role":"tool""#) {
        // 第二次请求：插话时撤掉（一个字都还没回）。
        Reply::stream(vec![
            Piece::Wait(Duration::from_secs(6)),
            Piece::Bytes(says(&["撤掉的那一次的回答"]).into_bytes()),
        ])
    } else {
        stream(calls("read", r#"{"file_path":"a.txt"}"#))
    }
}

/// 没有侧边栏的宽度：侧边栏的「跳转消息」也列你说的话，屏幕上只留正文和输入框里的。
fn narrow() -> Options {
    Options {
        cols: Some(100),
        ..Options::default()
    }
}

/// 输入框里放回的是 `text`（全选着）。
fn put_back(session: &Session, text: &str, what: &str) {
    session.wait_until(what, |s| {
        s.screen().lines().any(|l| l.contains(&format!("❯ {text}")))
    });
}

fn undo(session: &Session, said: &str) {
    session.type_text("/undo");
    session.press_enter();
    session.wait_for(
        &format!("↶ 已撤回 · /restore 恢复 · {said}"),
        "撤销说明那一行",
    );
    put_back(session, said, "那一句放回输入框");
}

#[test]
fn undo_takes_back_the_words_said_mid_turn_first_then_the_turn() {
    let (server, session) = insert_b(b"\r", vec![stream(says(&[C_SAID]))]);
    let talks = server.talks();
    assert_eq!(talks.len(), 3, "开轮、撤掉的一次、带上插话重发的一次");
    let heard = messages(&talks[2]);
    assert!(
        heard
            .last()
            .is_some_and(|(r, c)| r == "user" && c.ends_with(B)),
        "插话是这一轮中途被带上的：{heard:?}"
    );
    undo(&session, B);
    session.wait_until("插话以后的回答藏起来了", |s| {
        !s.screen().contains(B_SAID)
    });
    let screen = session.screen();
    assert!(screen.contains(A), "这一轮开头那句话留着：\n{screen}");
    // 第二次：撤这一轮开头的那句话（放回输入框的 B 全选着，打 `/undo` 换掉它）。
    undo(&session, A);
    session.wait_until("这一轮整个藏起来了", |s| {
        let screen = s.screen();
        !screen
            .lines()
            .any(|l| l.contains(A) && !l.contains('❯') && !l.contains("已撤回"))
    });
    // 接着说一句：前面什么都没有了。
    session.press(b"\x15");
    session.type_text(C);
    session.press_enter();
    session.wait_done(C_SAID, "新的一句答完");
    let last = messages(server.talks().last().expect("有请求"));
    assert_eq!(last.len(), 1, "两次撤回以后只剩新的一句：{last:?}");
    assert!(last[0].1.ends_with(C), "{last:?}");
}

#[test]
fn after_undoing_mid_turn_the_next_words_follow_the_result_and_she_answers() {
    let (server, session) = insert_b(b"\r", vec![stream(says(&[C_SAID]))]);
    undo(&session, B);
    // 换一句说：请求里有 A、调用和结果，接着就是新的一句；没有 B，也没有 B 以后的回答。
    session.press(b"\x15");
    session.type_text(C);
    session.press_enter();
    session.wait_done(C_SAID, "接着说的一句答完");
    let talks = server.talks();
    assert_eq!(talks.len(), 4, "{talks:?}");
    let sent = messages(&talks[3]);
    let roles: Vec<&str> = sent.iter().map(|(r, _)| r.as_str()).collect();
    assert_eq!(roles, ["user", "assistant", "tool", "user"], "{sent:?}");
    assert!(sent[0].1.ends_with(A), "{sent:?}");
    assert!(sent[1].1.contains("a.txt"), "调用留着：{sent:?}");
    assert!(sent[2].1.contains(FILE), "结果留着：{sent:?}");
    assert!(sent[3].1.ends_with(C), "{sent:?}");
    assert!(
        !talks[3].contains(B) && !talks[3].contains(B_SAID),
        "插话和它以后的都不发了：{sent:?}"
    );
    // 撤到这里的那一段（A、调用、结果）和插话那次请求里 B 之前的一样。
    let before = raw(&talks[2]);
    let now = raw(&talks[3]);
    assert_eq!(now[..now.len() - 1], before[..before.len() - 1]);
}

#[test]
fn restore_after_undoing_mid_turn_sends_exactly_what_was_there() {
    let (server, session) = insert_b(b"\r", vec![stream(says(&[C_SAID]))]);
    undo(&session, B);
    session.type_text("/restore");
    session.press_enter();
    session.wait_for(B_SAID, "插话以后的回答回来了");
    session.wait_until("撤销说明那一行去掉了", |s| {
        !s.screen().contains("↶ 已撤回")
    });
    session.type_text(C);
    session.press_enter();
    session.wait_done(C_SAID, "接着说的一句答完");
    let talks = server.talks();
    // 恢复以后的这一次：插话那次请求的消息原样，接着她那次的回答，再是新的一句。
    let before = raw(&talks[2]);
    let now = raw(&talks[3]);
    assert_eq!(now.len(), before.len() + 2, "{now:?}");
    assert_eq!(now[..before.len()], before[..], "恢复以后前面一个字都不差");
    assert_eq!(now[before.len()]["content"], B_SAID);
    // 系统提示、工具说明这些（消息以外的）也一样。
    let strip = |body: &str| {
        let mut json: serde_json::Value = serde_json::from_str(body).expect("JSON");
        json["messages"] = serde_json::Value::Null;
        json
    };
    assert_eq!(strip(&talks[3]), strip(&talks[2]));
}

#[test]
fn undo_mid_turn_then_reopen_draws_what_was_there_at_undo() {
    let (_server, session) = insert_b(b"\r", Vec::new());
    undo(&session, B);
    session.wait_until("插话以后的回答藏起来了", |s| {
        !s.screen().contains(B_SAID)
    });
    let kept = |screen: &str| -> Vec<String> {
        screen
            .lines()
            .filter(|l| !l.contains('❯'))
            .filter(|l| l.contains(A) || l.contains("已撤回") || l.contains("a.txt"))
            .map(|l| l.trim_end().to_owned())
            .collect()
    };
    let at_undo = kept(&session.screen());
    assert!(at_undo.iter().any(|l| l.contains(A)), "{at_undo:?}");
    // 放回输入框的那一句全选着：打 `/exit` 换掉它。
    session.type_text("/exit");
    session.wait_for("❯ /exit", "打进去了");
    session.press_enter();
    assert!(session.wait_exit(), "/exit 退出");
    let again = session.another_with(&["-c"], &narrow());
    again.wait_for(A, "重开以后画出那一轮");
    again.wait_for("↶ 已撤回", "撤销说明那一行");
    let screen = again.screen();
    assert!(
        !screen.contains(B_SAID)
            && !screen
                .lines()
                .any(|l| l.contains(B) && !l.contains("已撤回")),
        "插话和它以后的照旧藏着：\n{screen}"
    );
    assert_eq!(
        kept(&screen),
        at_undo,
        "重开以后和撤回当时画的一样：\n{screen}"
    );
}

#[test]
fn ctrl_enter_words_come_back_first_too() {
    let server = serve_by(by_content);
    let session = insert_b_with(&server, b"\x1b[13;5u");
    undo(&session, B);
    session.wait_until("插话以后的回答藏起来了", |s| {
        !s.screen().contains(B_SAID)
    });
    session.press(b"\x15");
    session.type_text(C);
    session.press_enter();
    session.wait_done(C_SAID, "接着说的一句答完");
    let sent = server.talks().last().expect("有请求").clone();
    let got = messages(&sent);
    assert!(got[0].1.ends_with(A), "{got:?}");
    assert!(sent.contains(FILE), "调用和结果留着：{got:?}");
    assert!(!sent.contains(B) && !sent.contains(B_SAID), "{got:?}");
    assert!(got.last().is_some_and(|(_, c)| c.ends_with(C)), "{got:?}");
}
