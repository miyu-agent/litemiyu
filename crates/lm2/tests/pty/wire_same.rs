//! 发给模型的请求和发行版 2026.11.2 一样（新写的，不是搬来的；帮手二十四拿同一个假模型、同样的按键和发行版逐字节比过，
//! 下面期望的字就是发行版发出去的）：
//!
//! - 回答流式收着的时候插的话排在这一条回答后面（发行版是「你 / 回答 / 插话」，最后一条是你说的）。
//! - `shell` 的结果：输出以换行结尾，接 `Exit status 2` 和换行（不是空一行、末尾不带换行）。
//! - 换了模型（全屏 `/model`、`ask -c --model`）以后的下一句前面带一行 `<model …/>`；`ask -c` 换了目录接着说不带环境那一行、
//!   照旧在会话自己的目录里办，也沿用上一次换的模型。
//! - 两下 Esc 打断以后的下一句前面带「这一轮被打断了」那一句。

use std::time::Duration;

use lm2_testkit::{Piece, Reply};

use crate::cli::{Home, Input, serve, stream};
use crate::replies::{calls, says};
use crate::support::{Session, served};

/// 第 `n` 次对话请求里的消息（不算系统提示）：(角色, 内容)。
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

fn config(base_url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\n\n[providers.fake.models.\"m2\"]\nwindow = 64000\n\n[models]\nchat = \"fake/m1\"\n\n\
         [tui]\nkeys = \"arrows\"\n"
    )
}

/// 回答分两截、中间停 `wait`：前一截画出来以后有空插话、按 Esc。
fn slow_reply(first: &str, second: &str, wait: Duration) -> Reply {
    let body = says(&[first, second]);
    let cut = body
        .find(second)
        .map_or(0, |at| body[..at].rfind("data:").unwrap_or(0));
    Reply::stream(vec![
        Piece::Bytes(body.as_bytes()[..cut].to_vec()),
        Piece::Wait(wait),
        Piece::Bytes(body.as_bytes()[cut..].to_vec()),
    ])
}

#[test]
fn words_said_while_the_answer_streams_in_come_after_the_answer() {
    let server = serve(vec![
        slow_reply("前半截", "后半截", Duration::from_millis(2500)),
        stream(says(&["听到了"])),
    ]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("说慢一点");
    session.press_enter();
    session.wait_for("前半截", "回答的前一截");
    session.type_text("顺便看看日期");
    session.press_enter();
    session.wait_for("听到了", "插的话那一轮");
    let talks = server.talks();
    let second = messages(&talks[1]);
    let roles: Vec<&str> = second.iter().map(|(r, _)| r.as_str()).collect();
    assert_eq!(roles, ["user", "assistant", "user"], "{second:?}");
    assert_eq!(second[1].1, "前半截后半截");
    assert_eq!(second[2].1, "顺便看看日期", "最后一条是插的话");
}

#[test]
fn a_failed_command_ends_with_its_exit_code_line_in_the_full_screen() {
    let server = served(vec![
        calls(
            "shell",
            r#"{"command":"echo x; exit 2","description":"Fail"}"#,
        ),
        says(&["好"]),
    ]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("跑一下");
    session.press_enter();
    session.wait_for(crate::support::DONE, "这一轮结束");
    let second = server
        .received()
        .into_iter()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .filter(|b| b.contains("\"tools\""))
        .nth(1)
        .expect("带着结果的那一次请求");
    let json: serde_json::Value = serde_json::from_str(&second).expect("JSON");
    let tool = json["messages"]
        .as_array()
        .expect("有消息")
        .iter()
        .find(|m| m["role"] == "tool")
        .expect("有工具的结果");
    assert_eq!(tool["content"], "x\nExit status 2\n");
}

#[test]
fn the_next_sentence_after_a_model_switch_carries_the_model_line() {
    let server = served(vec![says(&["第一句的回答"]), says(&["第二句的回答"])]);
    let session = Session::launch(Some(&config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("头一句话");
    session.press_enter();
    session.wait_done("第一句的回答", "头一句答完");
    session.type_text("/model");
    session.press_enter();
    session.wait_for("m2", "列出两个模型");
    session.type_text("m2");
    session.wait_until("筛成一个", |s| s.screen().contains("1 个"));
    session.press_enter();
    session.wait_until("窗关了", |s| !s.screen().contains("─ 模型"));
    session.type_text("第二句话");
    session.press_enter();
    session.wait_for("第二句的回答", "第二句答完");
    let bodies: Vec<String> = server
        .received()
        .into_iter()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .filter(|b| b.contains("\"tools\""))
        .collect();
    let second = messages(&bodies[1]);
    // 两句话之间正好跨过环境说明里那个十分钟的时间格时，第二句前面另带一行新的 `<env …/>`（公开仓库的 CI 上撞到过一次）：
    // 有这一行就先拿掉，后面的照旧逐字比。
    let last = second.last().map(|(_, c)| c.as_str());
    let last = last.map(|c| match c.split_once('\n') {
        Some((env, rest)) if env.starts_with("<env ") => rest,
        _ => c,
    });
    assert_eq!(
        last,
        Some("<model provider=\"fake\" name=\"m2\" effort=\"default\"/>\n第二句话")
    );
    assert!(
        !second[0].1.contains("name=\\\"m2\\\""),
        "头一句的环境说明照旧"
    );
}

#[test]
fn the_sentence_after_two_escapes_says_the_turn_was_interrupted() {
    let server = serve(vec![
        slow_reply("前半截", "后半截", Duration::from_secs(8)),
        stream(says(&["好"])),
    ]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("说个没完");
    session.press_enter();
    session.wait_for("前半截", "回答的前一截");
    session.press(b"\x1b");
    session.wait_for("再按一次 Esc", "第一下只提示");
    session.press(b"\x1b");
    session.wait_until("打断了", |s| !s.screen().contains("再按一次 Esc"));
    session.type_text("算了");
    session.press_enter();
    session.wait_for("好", "下一句答完");
    let talks = server.talks();
    let second = messages(&talks[1]);
    assert_eq!(second[1], ("assistant".to_owned(), "前半截".to_owned()));
    assert_eq!(
        second[2].1,
        "<turn-ended reason=\"interrupted\">The user interrupted this turn.</turn-ended>\n算了"
    );
}

#[test]
fn ask_ends_a_failed_command_with_its_exit_code_line() {
    let server = serve(vec![
        stream(calls(
            "shell",
            r#"{"command":"echo x; exit 2","description":"Fail"}"#,
        )),
        stream(says(&["好"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    assert_eq!(home.run(&["ask", "跑一下"], Input::Null).code, Some(0));
    let json: serde_json::Value = serde_json::from_str(&server.talks()[1]).expect("请求体是 JSON");
    let tool = json["messages"]
        .as_array()
        .expect("有消息")
        .iter()
        .find(|m| m["role"] == "tool")
        .expect("有工具的结果");
    assert_eq!(tool["content"], "x\nExit status 2\n");
}

#[test]
fn ask_continuing_with_another_model_carries_the_model_line_and_keeps_the_session_place() {
    let server = serve(vec![
        stream(says(&["一"])),
        stream(says(&["二"])),
        stream(says(&["三"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    home.write_config(&config(&server.base_url));
    assert_eq!(home.run(&["ask", "第一句"], Input::Null).code, Some(0));
    let out = home.run(&["ask", "-c", "--model", "fake/m2", "第二句"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    // 换了目录接着说：照旧在会话自己的目录里办，不带环境那一行；沿用上一次换的模型。
    let elsewhere = home.home.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("建得了");
    let out = crate::cli::run(
        home.command(&["ask", "-c", "第三句"])
            .current_dir(&elsewhere),
        Input::Null,
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    let second = messages(&talks[1]);
    assert_eq!(
        second.last().map(|(_, c)| c.as_str()),
        Some("<model provider=\"fake\" name=\"m2\" effort=\"default\"/>\n第二句")
    );
    let third: serde_json::Value = serde_json::from_str(&talks[2]).expect("JSON");
    assert_eq!(third["model"], "m2", "沿用换过的模型");
    let third = messages(&talks[2]);
    assert_eq!(
        third.last().map(|(_, c)| c.as_str()),
        Some("第三句"),
        "什么都没变，不带"
    );
}
