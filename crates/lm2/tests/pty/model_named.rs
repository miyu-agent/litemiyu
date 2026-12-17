//! 全屏里 `/model 名字`、`/effort 档位`（PK-2，2026-12-05 项目主人：照 `shell.md` 写的做）：名字只对上一个的不开框、直接换
//! （同回车：也设为默认），不提示，底栏写成新的；对不上、对上多个的开框，`/model` 把这个词带进搜索；一轮正在跑时带名字换，同框里
//! 选的一样，下一句话起用新的；应急模式里只管这一次运行。数据在临时目录，供应商是本机的假服务器。

use std::ffi::OsString;
use std::time::Duration;

use lm2_testkit::{Piece, Received, Reply};

use crate::replies::says;
use crate::support::paths::Paths;
use crate::support::{Session, served, served_replies};

/// 两家：`fake` 有 `m1`（默认，三档思考程度）、`m2`、`深度😀`；`other` 也有一个 `m1`。
fn config(base_url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\nreasoning = [\"low\", \"medium\", \"high\"]\n\n\
         [providers.fake.models.\"m2\"]\nwindow = 64000\n\n[providers.fake.models.\"深度😀\"]\nwindow = 32000\n\n\
         [providers.other]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.other.models.\"m1\"]\nwindow = 128000\n\n[models]\nchat = \"fake/m1\"\n\n[tui]\nkeys = \"arrows\"\n"
    )
}

fn written(session: &Session) -> String {
    std::fs::read_to_string(Paths::under(session.data()).config_file()).expect("读得了")
}

fn model_of(requests: &[Received], text: &str) -> String {
    let body = requests
        .iter()
        .rev()
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .find(|body| body.contains(text) && body.contains("\"tools\""))
        .unwrap_or_else(|| panic!("没有说「{text}」的那次请求"));
    let json: serde_json::Value = serde_json::from_str(&body).expect("请求体是 JSON");
    json["model"].as_str().unwrap_or_default().to_string()
}

fn say(session: &Session, text: &str, reply: &str) {
    session.type_text(text);
    session.press_enter();
    session.wait_done(reply, reply);
}

fn command(session: &Session, line: &str) {
    session.type_text(line);
    session.press_enter();
}

/// 底栏写成了 `name`：还没说过话的在输入框下面那一行开头，说过话的在最下面几行（工作区路径里的 `lm2` 不算）。
fn footer(session: &Session, name: &str) {
    let at = format!("{name} ");
    session.wait_until(&format!("底栏写成 {name}"), |s| {
        let screen = s.screen();
        screen.lines().any(|l| l.trim_start().starts_with(&at))
            || screen
                .lines()
                .rev()
                .take(3)
                .any(|l| l.contains(name) && !l.contains("lm2"))
    });
}

#[test]
fn a_name_that_matches_one_model_switches_at_once_and_sets_the_default() {
    let server = served(vec![says(&["一。"]), says(&["二。"]), says(&["三。"])]);
    let session = Session::launch(Some(&config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    say(&session, "头一句", "一。");
    // 全名、大小写不同。
    command(&session, "/model FAKE/M2");
    footer(&session, "m2");
    assert!(!session.screen().contains("─ 模型"), "没开框");
    say(&session, "第二句", "二。");
    assert_eq!(model_of(&server.requests(), "第二句"), "m2");
    assert!(
        written(&session).contains("chat = \"fake/m2\""),
        "同回车：也设为默认"
    );
    // 中文带表情的模型名，不带供应商。
    command(&session, "/model 深度😀");
    footer(&session, "深度😀");
    assert!(!session.screen().contains("─ 模型"), "没开框");
    say(&session, "第三句", "三。");
    assert_eq!(model_of(&server.requests(), "第三句"), "深度😀");
    let screen = session.screen();
    assert!(!screen.contains("已切换"), "换成了不提示：\n{screen}");
}

#[test]
fn a_name_that_matches_none_or_several_opens_the_box_with_it_in_the_search() {
    let server = served(vec![]);
    let session = Session::launch(Some(&config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    for (word, count) in [("m1", "2 个"), ("没有这个😀", "0 个")] {
        command(&session, &format!("/model {word}"));
        session.wait_until(&format!("框开了、带着「{word}」"), |s| {
            let screen = s.screen();
            screen.contains("─ 模型")
                && screen.contains(&format!("搜索：{word}"))
                && screen.contains(count)
        });
        session.press(b"\x1b");
        session.wait_until("框关了", |s| !s.screen().contains("─ 模型"));
    }
    assert!(
        written(&session).contains("chat = \"fake/m1\""),
        "什么都没换"
    );
}

#[test]
fn an_effort_level_switches_at_once_and_an_unknown_one_opens_the_box() {
    let server = served(vec![says(&["一。"])]);
    let session = Session::launch(Some(&config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    say(&session, "头一句", "一。");
    command(&session, "/effort HIGH");
    footer(&session, "high");
    assert!(!session.screen().contains("─ 思考程度"), "没开框");
    session.wait_until("写进了 m1 的默认", |s| {
        written(s).contains("effort = \"high\"")
    });
    command(&session, "/effort 最高😀");
    // 第一行「默认」（提示行里的「Enter 设默认」不算，CT-9c 改了名）。
    session.wait_until("对不上的开框", |s| {
        s.screen()
            .lines()
            .any(|l| l.contains("默认") && !l.contains("设默认"))
    });
    session.press(b"\x1b");
    session.wait_until("框关了", |s| !s.screen().contains("─ 思考程度"));
}

#[test]
fn while_a_turn_runs_the_new_model_takes_over_from_the_next_sentence() {
    // 第一句的回答等两秒才来：这当中带名字换模型，同在框里选的一样，这一轮照旧，下一句起用新的。
    let slow = Reply::stream(vec![
        Piece::Wait(Duration::from_secs(2)),
        Piece::Bytes(says(&["慢的。"]).into_bytes()),
    ]);
    let server = served_replies(vec![
        slow,
        Reply::stream(vec![Piece::Bytes(says(&["快的。"]).into_bytes())]),
    ]);
    let session = Session::launch(Some(&config(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    command(&session, "头一句");
    session.wait_until("在跑", |s| s.screen().contains("头一句"));
    command(&session, "/model m2");
    session.wait_done("慢的。", "这一轮照旧答完");
    footer(&session, "m2");
    say(&session, "第二句", "快的。");
    let requests = server.requests();
    // 头一句的那一次是第一次带工具的请求（后面的请求上文里也有「头一句」）。
    let first = requests
        .iter()
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .find(|body| body.contains("\"tools\""))
        .expect("发了头一句");
    let first: serde_json::Value = serde_json::from_str(&first).expect("请求体是 JSON");
    assert_eq!(first["model"], "m1", "这一轮照旧");
    assert_eq!(model_of(&requests, "第二句"), "m2");
}

#[test]
fn in_rescue_mode_a_name_switches_for_this_run_only() {
    let root = super::rescue::Root::new("model-named");
    let server = served(vec![says(&["一号。"]), says(&["新会话。"])]);
    let data = root.at("data");
    let file = Paths::under(&data).config_file();
    std::fs::create_dir_all(file.parent().expect("有上层")).expect("建得了");
    std::fs::write(&file, config(&server.base_url)).expect("写得进");
    root.freeze("data");
    let before = root.bytes();
    let env = vec![
        ("LITEMIYU_HOME".to_string(), OsString::from(&data)),
        ("HOME".to_string(), root.at("nohome").into()),
        ("LITEMIYU_TEST_KEY".to_string(), OsString::from("sk-test")),
    ];
    let session = super::rescue::launch(&root, env);
    session.wait_for("应急模式", "输入框上边框的标记");
    command(&session, "/model m2");
    footer(&session, "m2");
    say(&session, "头一句", "一号。");
    assert_eq!(model_of(&server.requests(), "头一句"), "m2");
    // 这一次运行里新开的会话也照它（同在框里选），配置一个字节没动。
    command(&session, "/new");
    footer(&session, "m2");
    say(&session, "新会话的一句", "新会话。");
    assert_eq!(root.bytes(), before, "一个字节没变");
    session.press(b"\x04");
    assert!(session.wait_exit(), "Ctrl+D 好好退出");
}
