//! `/redo`、`/edit` 重来的那一句带着原来的图片和收成块的粘贴（RI-1）：原来引擎重来时只取原来那句的字、写回日志时不带图片和
//! 粘贴块，屏幕上那句还画着图片块，模型那一轮却看不到图；重开会话读回以后粘贴块展开成了原文。要的：重来的那一次请求里有图、
//! 有粘贴的原文；重开以后粘贴块照旧是块，接着说的请求里那张图还在；`/edit` 里删掉了图的照删掉的算。
//!
//! 剪贴板是假的（`attach.rs` 的 [`Clipboard`]），供应商是本机的假服务器，数据都在临时目录，不连外网。

use crate::attach::{Clipboard, config, png, posted};
use crate::support::{DONE, Options, Session, served};

/// 粘进去的十二行（超过十行收成一块）：每行带中文，最后一行表情结尾。
fn block() -> String {
    let mut text = String::new();
    for n in 1..=12 {
        text.push_str(&format!("第{n}行粘贴的字 line{n}"));
        text.push_str(if n == 12 { "🙂" } else { "\n" });
    }
    text
}

const LABEL: &str = "[已粘贴 12 行]";

/// 屏幕上回答了几次「你好！」。
fn replies(session: &Session) -> usize {
    session.screen().matches("你好！").count()
}

/// 起一个界面，说一句带图、带粘贴块、表情结尾的话，等它答完。
fn first_turn(server: &crate::support::Served, options: &Options) -> Session {
    let session = Session::launch_with(
        Some(&config("openai-chat", &server.base_url, true)),
        &[],
        &[],
        options,
    );
    session.wait_for("❯", "输入框");
    session.type_text("看看这张图 ");
    session.wait_for("看看这张图", "打的字");
    session.press(&[0x16]);
    session.wait_for("[图片 1]", "收成一块");
    session.type_text(" 和这一段：");
    session.wait_for("和这一段：", "打的字");
    let mut paste = b"\x1b[200~".to_vec();
    paste.extend_from_slice(block().as_bytes());
    paste.extend_from_slice(b"\x1b[201~");
    session.press(&paste);
    session.wait_for(LABEL, "粘贴收成一块");
    session.type_text("结尾😀");
    session.wait_for("结尾😀", "打的字");
    session.press_enter();
    session.wait_done("你好！", "第一轮答完");
    session
}

/// 第 `n` 次请求（从 0 数）带着图、带着粘贴的原文。
fn carries_both(sent: &[String], n: usize) {
    let body = &sent[n];
    assert!(
        body.contains("image_url"),
        "第 {n} 次请求里没有图：{}",
        &body[..body.len().min(2000)]
    );
    assert!(
        body.contains(r"第7行粘贴的字 line7\n第8行粘贴的字 line8"),
        "第 {n} 次请求里没有粘贴的原文：{}",
        &body[..body.len().min(2000)]
    );
}

/// 退出、`-c` 重开：重来的那句粘贴块照旧是块；接着说一句，请求里那张图还在。
fn reopened_keeps_both(session: Session, server: &crate::support::Served, options: &Options) {
    session.type_text("/exit");
    session.wait_for("/exit", "打了命令");
    session.press_enter();
    assert!(session.wait_exit(), "退出码 0");
    let again = session.another_with(&["-c"], options);
    again.wait_for("结尾😀", "补发了那一句");
    let screen = again.screen();
    assert!(
        screen.contains(LABEL) && !screen.contains("第7行粘贴的字"),
        "重开以后粘贴块照旧是块：\n{screen}"
    );
    again.type_text("第三句🙂");
    again.wait_for("第三句🙂", "打的字");
    again.press_enter();
    again.wait_until("第三句答了", |s| {
        posted(server).len() == 3 && s.screen().contains(DONE)
    });
    carries_both(&posted(server), 2);
}

#[test]
fn redo_keeps_the_picture_and_the_pasted_block() {
    let clipboard = Clipboard::holding("redo-image", "image/png\n", &png(16));
    let server = served(vec![crate::replies::says(&["你好", "！"]); 3]);
    let options = clipboard.options();
    let session = first_turn(&server, &options);
    session.type_text("/redo");
    session.press_enter();
    session.wait_until("重来答完", |s| {
        posted(&server).len() == 2 && replies(s) == 1 && s.screen().contains(DONE)
    });
    carries_both(&posted(&server), 1);
    reopened_keeps_both(session, &server, &options);
}

#[test]
fn edit_keeps_the_picture_and_the_pasted_block() {
    let clipboard = Clipboard::holding("edit-image", "image/png\n", &png(16));
    let server = served(vec![crate::replies::says(&["你好", "！"]); 3]);
    let options = clipboard.options();
    let session = first_turn(&server, &options);
    session.type_text("/edit");
    session.press_enter();
    session.wait_for("编辑上一条 · Esc 取消", "在编辑");
    session.type_text("，改过👍");
    session.wait_for("，改过👍", "打的字");
    session.press_enter();
    session.wait_until("照改过的重来答完", |s| {
        posted(&server).len() == 2 && replies(s) == 1 && s.screen().contains(DONE)
    });
    let sent = posted(&server);
    assert!(
        sent[1].contains("结尾😀，改过👍"),
        "照改过的发：{}",
        sent[1]
    );
    carries_both(&sent, 1);
    reopened_keeps_both(session, &server, &options);
}

#[test]
fn edit_that_deletes_the_picture_sends_none() {
    // 编辑时把图片块删了：重来的那一句不带图。
    let clipboard = Clipboard::holding("edit-drop", "image/png\n", &png(16));
    let server = served(vec![crate::replies::says(&["你好", "！"]); 2]);
    let session = Session::launch_with(
        Some(&config("openai-chat", &server.base_url, true)),
        &[],
        &[],
        &clipboard.options(),
    );
    session.wait_for("❯", "输入框");
    session.type_text("看看这张图 ");
    session.wait_for("看看这张图", "打的字");
    session.press(&[0x16]);
    session.wait_for("[图片 1]", "收成一块");
    session.press_enter();
    session.wait_done("你好！", "第一轮答完");
    assert!(posted(&server)[0].contains("image_url"), "头一次带着图");
    session.type_text("/edit");
    session.press_enter();
    session.wait_for("编辑上一条 · Esc 取消", "在编辑");
    // 光标在末尾：退格整块删掉图片块。
    session.press(b"\x7f");
    session.wait_until("图片块删了", |s| {
        let screen = s.columns(0, 160 - 38 - 1);
        screen.lines().any(|l| l.contains("❯ 看看这张图"))
            && !screen.contains("❯ 看看这张图 [图片 1]")
    });
    session.type_text("不看图了");
    session.wait_for("不看图了", "打的字");
    session.press_enter();
    session.wait_until("重来答完", |s| {
        posted(&server).len() == 2 && replies(s) == 1 && s.screen().contains(DONE)
    });
    let sent = posted(&server);
    assert!(sent[1].contains("不看图了"), "{}", sent[1]);
    assert!(!sent[1].contains("image_url"), "删掉的图不发：{}", sent[1]);
}
