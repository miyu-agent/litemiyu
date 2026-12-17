//! `usage_update` 的 `cost`（SU-3）：和底栏、`session_usage` 同一个数，照核心的 `price::bill` 算。压缩的摘要请求、断了重来的
//! 那一次（日志里的 `spent`）、子代理用的都算进去，每一笔照那一次请求的模型的价；重开以后报的和对话进行中最后报的一样。
//! 没有这些情况的会话，整条报文和改前逐字节相同（[`a_plain_session_s_usage_updates_keep_their_bytes`] 的字面量是改前录的）。

use serde_json::{Value, json};

use super::{Editor, prompt};
use crate::cli::{Home, serve, stream};
use crate::replies::says;

/// 两个模型，价格不同（`says` 每次报输入 120、输出 12：`m1` 一次 0.36 美元，`m2` 一次 0.72 美元），窗口都知道。
fn priced(home: &Home, base_url: &str) {
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\nprice = {{ input = 2000.0, output = 10000.0 }}\n\n\
         [providers.fake.models.\"m2\"]\nwindow = 128000\nprice = {{ input = 4000.0, output = 20000.0 }}\n\n\
         [models]\nchat = \"fake/m1\"\n"
    ));
}

/// `m1` 一次请求（输入 `input`、输出 `output`）的价。
fn m1(input: f64, output: f64) -> f64 {
    input * 2000.0 / 1e6 + output * 10000.0 / 1e6
}

/// 握手、开会话（`session/load` 的带上会话编号），交回会话编号。
fn open(editor: &mut Editor, home: &Home, load: Option<&str>) -> String {
    let Some(session) = load else {
        return editor.session(home);
    };
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    editor.answer(id);
    let cwd = home.work.display().to_string();
    let id = editor.request(
        "session/load",
        json!({"sessionId": session, "cwd": cwd, "mcpServers": []}),
    );
    let loaded = editor.answer(id);
    assert!(loaded["error"].is_null(), "{loaded}");
    session.to_owned()
}

/// 说一句（或者斜杠命令），读到它的回答以后报的那一条 `usage_update`，原样的一行。
fn said(editor: &mut Editor, session: &str, text: &str) -> String {
    let id = editor.request("session/prompt", prompt(session, text));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    loop {
        let line = editor.lines.recv_timeout(super::WAIT).expect("等到了账");
        let value: Value = serde_json::from_str(&line).expect("是 JSON");
        if value["params"]["update"]["sessionUpdate"] == "usage_update" {
            return line;
        }
    }
}

/// 一行里的金额。
fn amount(line: &str) -> f64 {
    let value: Value = serde_json::from_str(line).expect("是 JSON");
    value["params"]["update"]["cost"]["amount"]
        .as_f64()
        .unwrap_or_else(|| panic!("带着金额：{line}"))
}

fn near(got: f64, want: f64, line: &str) {
    assert!(
        (got - want).abs() < 1e-9,
        "金额 {got}，应当是 {want}：{line}"
    );
}

/// 会话的日志。
fn log_of(home: &Home, session: &str) -> std::path::PathBuf {
    home.data
        .join("data")
        .join("sessions")
        .join(session)
        .join("log.jsonl")
}

/// 日志后面接几行。
fn append(home: &Home, session: &str, lines: &[String]) {
    let path = log_of(home, session);
    let mut text = std::fs::read_to_string(&path).expect("读得了日志");
    for line in lines {
        text.push_str(line.trim_end());
        text.push('\n');
    }
    std::fs::write(&path, text).expect("写得进");
}

/// 新建一个会话就关掉（放开锁），交回编号。
fn made(home: &Home) -> String {
    let mut editor = Editor::start(home);
    let session = open(&mut editor, home, None);
    assert_eq!(editor.close(), Some(0));
    session
}

/// 没换模型、没压缩、没断过的会话：对话进行中的两条和重开以后的那一条，和改前的程序逐字节相同（字面量是在改前的提交
/// `94694b7f` 上跑这条测试录的，只把会话编号换成 `{s}`、估的上下文换成 `{u}`，见 [`no_used`]）。
#[test]
fn a_plain_session_s_usage_updates_keep_their_bytes() {
    let server = serve(vec![
        stream(says(&["你好。"])),
        stream(says(&["再见。"])),
        stream(says(&["又见面了。"])),
    ]);
    let home = Home::new(None);
    priced(&home, &server.base_url);
    let mut editor = Editor::start(&home);
    let session = open(&mut editor, &home, None);
    let lines = [
        said(&mut editor, &session, "你好"),
        said(&mut editor, &session, "再见"),
    ];
    assert_eq!(editor.close(), Some(0));
    let mut editor = Editor::start(&home);
    open(&mut editor, &home, Some(&session));
    let again = said(&mut editor, &session, "又来了");
    assert_eq!(editor.close(), Some(0));
    let got: Vec<String> = lines
        .iter()
        .chain([&again])
        .map(|l| no_used(&l.replace(&session, "{s}")))
        .collect();
    assert_eq!(got, PLAIN, "整条报文逐字节不变");
}

/// `"used":` 后面的数换成 `{u}`：它是估的上下文，开头那一块里带着沙箱的路径，检出放在哪里它就差几个 token（合主线时全套门禁
/// 在另一个目录里跑，三行各多 3），SU-3 不碰这个数。别的字节照旧逐个比。
fn no_used(line: &str) -> String {
    let key = "\"used\":";
    let Some(at) = line.find(key) else {
        return line.to_owned();
    };
    let (head, rest) = line.split_at(at + key.len());
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    format!("{head}{{u}}{}", &rest[digits..])
}

/// [`a_plain_session_s_usage_updates_keep_their_bytes`] 在改前的程序上录的三行。
const PLAIN: [&str; 3] = [
    r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"{s}","update":{"cost":{"amount":0.36,"currency":"USD"},"sessionUpdate":"usage_update","size":128000,"used":{u}}}}"#,
    r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"{s}","update":{"cost":{"amount":0.72,"currency":"USD"},"sessionUpdate":"usage_update","size":128000,"used":{u}}}}"#,
    r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"{s}","update":{"cost":{"amount":1.08,"currency":"USD"},"sessionUpdate":"usage_update","size":128000,"used":{u}}}}"#,
];

/// 压缩的摘要请求算进去（修前少这一笔），重开以后报的和压完时报的那一行相同。
#[test]
fn the_compaction_summary_is_in_the_cost_and_a_reload_reports_the_same_line() {
    let server = serve(vec![
        stream(says(&["记住了。"])),
        stream(says(&["好。"])),
        stream(says(&["摘要"])),
    ]);
    let home = Home::new(None);
    priced(&home, &server.base_url);
    let mut editor = Editor::start(&home);
    let session = open(&mut editor, &home, None);
    // 头一句很长，压得掉（同 `spec.rs` 的压缩那一条）。
    let long = format!("暗号是蓝莓。{}", "很长的一段话。".repeat(4000));
    said(&mut editor, &session, &long);
    said(&mut editor, &session, "好");
    let live = said(&mut editor, &session, "/compact");
    assert_eq!(server.talks().len(), 3, "压缩发了摘要请求");
    near(amount(&live), 3.0 * m1(120.0, 12.0), &live);
    assert_eq!(editor.close(), Some(0));
    // 重开：刚压完，没有可压的，`/compact` 不发请求，照常报账。
    let mut editor = Editor::start(&home);
    open(&mut editor, &home, Some(&session));
    let reloaded = said(&mut editor, &session, "/compact");
    assert_eq!(server.talks().len(), 3, "重开以后没有再发请求");
    assert_eq!(reloaded, live, "重开以后报的和压完时报的一样");
    assert_eq!(editor.close(), Some(0));
}

/// 换过模型：每一笔照那一次的模型的价（修前重开以后一律照现在的模型的价），重开以后报的和对话进行中最后那一行相同。
#[test]
fn each_request_keeps_its_model_s_price_after_a_reload() {
    let server = serve(vec![stream(says(&["一。"])), stream(says(&["二。"]))]);
    let home = Home::new(None);
    priced(&home, &server.base_url);
    let mut editor = Editor::start(&home);
    let session = open(&mut editor, &home, None);
    said(&mut editor, &session, "用 m1");
    let id = editor.request(
        "session/set_config_option",
        json!({"sessionId": session, "configId": "model", "value": "fake/m2"}),
    );
    let set = editor.answer(id);
    assert!(set["error"].is_null(), "{set}");
    let live = said(&mut editor, &session, "用 m2");
    near(amount(&live), 3.0 * m1(120.0, 12.0), &live);
    assert_eq!(editor.close(), Some(0));
    let mut editor = Editor::start(&home);
    open(&mut editor, &home, Some(&session));
    let reloaded = said(&mut editor, &session, "/compact");
    assert_eq!(server.talks().len(), 2, "两句很短，没有可压的");
    assert_eq!(reloaded, live, "重开以后报的和对话进行中最后那一行一样");
    assert_eq!(editor.close(), Some(0));
}

/// 断了重来的那一次（日志里的 `spent`）和子代理的回答都算进去，同底栏的口径（修前只算主会话的回答）。
#[test]
fn a_retried_request_and_the_agents_requests_are_in_the_cost() {
    let server = serve(vec![]);
    let home = Home::new(None);
    priced(&home, &server.base_url);
    let main = made(&home);
    let child = made(&home);
    let usage = r#""usage":{"input":100,"output":10},"model":"fake/m1""#;
    append(
        &home,
        &child,
        &[
            r#"{"k":"user","text":"查一下 notes.txt 🙂"}"#.to_owned(),
            format!(r#"{{"k":"assistant","text":"查完了✅",{usage}}}"#),
            r#"{"k":"end","reason":"completed"}"#.to_owned(),
        ],
    );
    let started = lm2_core::tools::Said {
        key: "agent/started",
        fields: vec![
            ("job", "j1".to_owned()),
            ("title", "查一下".to_owned()),
            ("session", child.clone()),
        ],
        one: false,
    };
    let tool =
        lm2_core::record::tool_said("c1", "subagent", true, "Started j1.", Some(&started), false);
    append(
        &home,
        &main,
        &[
            r#"{"k":"user","text":"派一个子代理去查 🙂"}"#.to_owned(),
            // 头一次请求断了、报过用量，重来了（`lm2_core::turn::request` 记的就是这一条）。
            String::from_utf8(lm2_core::record::spent(
                &lm2_core::record::Usage {
                    input: 100,
                    output: 10,
                    ..lm2_core::record::Usage::default()
                },
                "fake/m1",
            ))
            .expect("是字"),
            format!(
                r#"{{"k":"assistant","calls":[{{"id":"c1","name":"subagent","args":"{{}}"}}],{usage}}}"#
            ),
            String::from_utf8(tool).expect("是字"),
            format!(r#"{{"k":"assistant","text":"派出去了。",{usage}}}"#),
            r#"{"k":"end","reason":"completed"}"#.to_owned(),
        ],
    );
    let mut editor = Editor::start(&home);
    open(&mut editor, &home, Some(&main));
    let line = said(&mut editor, &main, "/compact");
    assert!(server.talks().is_empty(), "没有发请求");
    // 重来的那一次、两次回答、子代理的一次：四笔。
    near(amount(&line), 4.0 * m1(100.0, 10.0), &line);
    assert_eq!(editor.close(), Some(0));
}
