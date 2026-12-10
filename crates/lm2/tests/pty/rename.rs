//! `/rename`（Miyu 终端 `app/session.rs` 的 `rename`）：带标题的改名、`/rename -` 去掉标题，改成了弹一句；还没开会话的当场说；
//! 太长的不发。只打 `/rename` 弹一句用法（MV-3 以前是让模型重起一个）。

use crate::replies::says;
use crate::support::{Session, served};

#[test]
fn rename_sets_and_removes_the_title_and_the_session_list_shows_it() {
    let server = served(vec![says(&["第一句的回答"])]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    // 还没开会话：当场说，不去开一个。
    session.type_text("/rename 早了");
    session.press_enter();
    session.wait_for("会话尚未创建，无法重命名", "还没开会话");
    session.type_text("头一句话");
    session.press_enter();
    session.wait_for("第一句的回答", "第一轮答完");
    session.type_text("/rename   回文测试标题  ");
    session.press_enter();
    session.wait_for("已改名：回文测试标题", "改成了");
    // 会话列表里写的是新名字。
    session.type_text("/sessions");
    session.press_enter();
    session.wait_until("列表里是新名字", |s| {
        let screen = s.screen();
        screen.contains("─ 会话") && screen.contains("回文测试标题  #")
    });
    session.press(b"\x1b");
    session.wait_until("列表关了", |s| !s.screen().contains("─ 会话"));
    // 去掉标题。
    session.type_text("/rename -");
    session.press_enter();
    session.wait_for("已清除标题", "去掉了");
}

#[test]
fn a_too_long_title_is_not_sent_and_a_bare_rename_shows_the_usage() {
    let server = served(vec![says(&["第一句的回答"])]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("头一句话");
    session.press_enter();
    session.wait_for("第一句的回答", "第一轮答完");
    let long = "长".repeat(201);
    session.type_text(&format!("/rename {long}"));
    session.press_enter();
    session.wait_for("标题最多 200 个字", "太长不发");
    // 只打 `/rename`：弹一句用法，不发请求、不改标题（MV-3：以前是让模型照最近的对话重起一个）。
    session.type_text("/rename");
    session.press_enter();
    session.wait_for("用法：/rename <新名字>，/rename - 清除标题", "弹用法");
    session.type_text("/sessions");
    session.press_enter();
    // 标题没变：列表里写的还是第一句话（没起过标题的会话的预览）。
    session.wait_until("会话列表写第一句话", |s| {
        let screen = s.screen();
        screen.contains("─ 会话") && screen.contains("头一句话")
    });
    assert_eq!(server.requests().len(), 1, "只有第一句的那一次请求");
}
