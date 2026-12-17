//! 子代理的思考程度在 ACP 里（CT-9i）：编辑器把会话的思考程度设成 max（只这个会话，不写配置）以后派的普通子代理照 max 发，换了
//! 模型的照那个模型在配置里的默认（`small` 的 low）；载入那个普通子代理的会话，思考程度那一项写 max，接着说照 max 发。回法、记号
//! 同全屏那一份（`agents_effort.rs`）。

use serde_json::{Value, json};

use super::{Editor, prompt};
use crate::agents_effort::{child_id, config, fake, other, reported, sent, sent_after};
use crate::cli::Home;
use crate::support::served_by_streams;

/// 配置项里 `id` 那一项。
fn option<'a>(options: &'a Value, id: &str) -> &'a Value {
    options
        .as_array()
        .and_then(|all| all.iter().find(|o| o["id"] == id))
        .unwrap_or_else(|| panic!("有 {id} 这一项：{options}"))
}

/// 读到 `done` 成立为止（最多 60 秒）。
fn wait(editor: &mut Editor, what: &str, done: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !done() {
        assert!(std::time::Instant::now() < deadline, "等到{what}");
        let v = editor.read();
        editor.keep(v);
    }
}

/// 读到这一句（`from` 是说这一句以前攒下了几条）的回报叫醒的那一轮答完为止，最多 60 秒：假模型答回报的「看到回报了。」后面跟着
/// 用量那一条。会话线程放开「在忙」以后才报用量（`session/woke.rs`、`session.rs`），看到它以后说下一句不会碰上「还在忙」。
fn settled(editor: &mut Editor, from: usize, what: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let update = |v: &Value| {
        v["params"]["update"]["sessionUpdate"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    loop {
        let seen = &editor.seen[from.min(editor.seen.len())..];
        let answered = seen.iter().position(|v| {
            update(v) == "agent_message_chunk"
                && v["params"]["update"]["content"]["text"]
                    .as_str()
                    .is_some_and(|t| t.contains("看到回报了"))
        });
        if answered.is_some_and(|at| seen[at + 1..].iter().any(|v| update(v) == "usage_update")) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "等到{what}：{}",
            editor.updates_so_far()
        );
        let v = editor.read();
        editor.keep(v);
    }
}

#[test]
fn an_acp_session_effort_goes_to_its_subagent_and_shows_when_it_is_loaded() {
    let tag = "[ed]";
    let home = Home::new(None);
    home.write_config(&config(
        &served_by_streams(fake),
        &served_by_streams(other),
        None,
        Some("low"),
    ));
    let work = home.work.display().to_string();
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request(
        "session/set_config_option",
        json!({"sessionId": session, "configId": "effort", "value": "max"}),
    );
    editor.answer(id);
    for (text, kind) in [("派普通", "plain"), ("派轻量", "lite")] {
        let from = editor.seen.len();
        let id = editor.request("session/prompt", prompt(&session, &format!("{tag} {text}")));
        editor.answer(id);
        wait(&mut editor, "主会话看到回报", || reported(tag, kind));
        settled(&mut editor, from, "回报叫醒的那一轮答完");
    }
    assert_eq!(
        sent(tag, "plain"),
        Some(Some("max".into())),
        "普通子代理跟会话的 max"
    );
    assert_eq!(
        sent(tag, "lite"),
        Some(Some("low".into())),
        "换了模型的照 small 的默认 low"
    );
    assert_eq!(editor.close(), Some(0));
    let plain = child_id(&home.data, tag, "plain");
    let mut again = Editor::start(&home);
    let id = again.request("initialize", json!({"protocolVersion": 1}));
    again.answer(id);
    let id = again.request(
        "session/load",
        json!({"sessionId": plain, "cwd": work, "mcpServers": []}),
    );
    let loaded = again.answer(id);
    let effort = option(&loaded["result"]["configOptions"], "effort");
    assert_eq!(
        effort["currentValue"], "max",
        "载入的子会话照实写它用的那一档：{loaded}"
    );
    let id = again.request(
        "session/prompt",
        prompt(&plain, &format!("{tag} go on in the child")),
    );
    again.answer(id);
    assert_eq!(
        sent_after(tag, "plain"),
        Some(Some("max".into())),
        "接着说照 max 发"
    );
    assert_eq!(again.close(), Some(0));
}

/// CT-9k：配置只写了默认的那一档（`high`）、没写有哪几档时，ACP 的「思考程度」一项列出常见的三档，说一句照 high 发。
#[test]
fn an_acp_session_offers_and_sends_a_written_effort_without_levels() {
    let tag = "[eh]";
    let home = Home::new(None);
    home.write_config(&crate::effort_written::written_only(
        &served_by_streams(fake),
        &served_by_streams(other),
        "high",
        "low",
    ));
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    editor.answer(id);
    let id = editor.request(
        "session/new",
        json!({"cwd": home.work.display().to_string(), "mcpServers": []}),
    );
    let made = editor.answer(id);
    let session = made["result"]["sessionId"]
        .as_str()
        .expect("有编号")
        .to_owned();
    let effort = option(&made["result"]["configOptions"], "effort");
    let values: Vec<&str> = effort["options"]
        .as_array()
        .expect("有几档")
        .iter()
        .filter_map(|o| o["value"].as_str())
        .collect();
    assert_eq!(values, ["default", "low", "medium", "high"], "{effort}");
    let id = editor.request("session/prompt", prompt(&session, &format!("{tag} 你好")));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    assert_eq!(
        crate::agents_effort::main_sent(tag),
        Some(Some("high".into())),
        "照 high 发"
    );
    assert_eq!(editor.close(), Some(0));
}
