//! `pages.rs` 的后一截：会话往后长了、清空、撤回以后的游标，分段载入以后的账和整份载入的一样。

use std::time::Duration;

use serde_json::{Value, json};

use super::super::{Editor, prompt};
use super::{hello, history, load, log_of, made, turn, turns_of, update, updates_of};
use crate::cli::{Home, serve, stream};
use crate::replies::says;
use lm2_testkit::{Piece, Reply};

/// 带窗口和价格的配置：上下文占比、花费报得出来。
fn priced(home: &Home, base_url: &str) {
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\nprice = {{ input = 2000.0, output = 10000.0 }}\n\n[models]\nchat = \"fake/m1\"\n"
    ));
}

/// 一轮答完以后报的账。
fn usage_after(editor: &mut Editor, session: &str, text: &str) -> Value {
    let id = editor.request("session/prompt", prompt(session, text));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    loop {
        let value = editor.read();
        if value["params"]["update"]["sessionUpdate"] == "usage_update" {
            return value["params"]["update"].clone();
        }
    }
}

#[test]
fn a_paged_load_keeps_the_same_bill_context_and_options_as_a_whole_one() {
    let server = serve(vec![
        stream(says(&["接着说。"])),
        stream(says(&["接着说。"])),
    ]);
    let home = Home::new(None);
    priced(&home, &server.base_url);
    let (one, _) = made(&home);
    let (two, _) = made(&home);
    let mut editor = Editor::start(&home);
    hello(&mut editor);
    let (_, whole) = load(&mut editor, &home, &one, None);
    let (_, paged) = load(&mut editor, &home, &two, Some(json!({"turns": 1})));
    assert_eq!(
        whole["result"]["configOptions"], paged["result"]["configOptions"],
        "模型、思考程度一样"
    );
    assert!(
        paged["result"]["_meta"]["litemiyu"]["history"].is_object(),
        "{paged}"
    );
    let a = usage_after(&mut editor, &one, "再说一句");
    let mut b = usage_after(&mut editor, &two, "再说一句");
    assert!(
        a["cost"]["amount"].as_f64().is_some_and(|c| c > 0.0),
        "旧的几轮算进了账：{a}"
    );
    assert!(
        b["_meta"]["litemiyu"]["turn"].is_u64(),
        "分段打开的现场更新带轮号：{b}"
    );
    b.as_object_mut().expect("是对象").remove("_meta");
    assert_eq!(a, b, "累计花费、上下文占比和整份重放的一样");
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn cursors_keep_working_as_the_session_grows_and_go_stale_after_a_clear_or_an_undo() {
    // 第一轮慢一点：答到一半时再载入，照旧回「还在忙」。
    let slow = Reply::stream(vec![
        Piece::Bytes(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"新的\"},\"finish_reason\":null}]}\n\n"
            .as_bytes()
            .to_vec(),
        ),
        Piece::Wait(Duration::from_millis(1500)),
        Piece::Bytes(says(&["一轮。"]).into_bytes()),
    ]);
    let server = serve(vec![slow]);
    let home = Home::new(Some(&server.base_url));
    let (session, turns) = made(&home);
    let mut editor = Editor::start(&home);
    hello(&mut editor);
    let (_, answer) = load(&mut editor, &home, &session, Some(json!({"turns": 1})));
    let before = answer["result"]["_meta"]["litemiyu"]["history"]["before"].clone();
    let len = std::fs::read_to_string(log_of(&home, &session))
        .expect("读得了")
        .lines()
        .count() as u64;
    let asked = editor.request(
        "session/prompt",
        prompt(&session, "再来一句，结尾是中文和表情。🙂"),
    );
    let first = loop {
        let value = editor.read();
        // 这一句没出字就收了（出错的回答）：当场报出来，不空等。
        assert!(
            value.get("method").is_some() || value["id"] != asked,
            "这一句没出字就收了：{value}"
        );
        let update = &value["params"]["update"];
        if value["method"] == "session/update" && update["sessionUpdate"] == "agent_message_chunk" {
            break update.clone();
        }
    };
    assert_eq!(first["content"]["text"], "新的", "{first}");
    let (_, busy) = load(&mut editor, &home, &session, Some(json!({"turns": 1})));
    assert_eq!(
        busy["error"]["code"], -32600,
        "答到一半时载入照旧回还在忙：{busy}"
    );
    let done = editor.answer(asked);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    // 现场的更新带着新的这一轮的轮号（开它的是刚写进日志的那一句）。
    let live: Vec<Value> = editor.updates();
    assert!(!live.is_empty());
    let now = turn(&first);
    assert!(now > len, "新的一轮是日志末尾以后写的：{now} > {len}");
    assert!(live.iter().all(|u| turn(u) == now), "{live:?}");
    // 会话往后长了：旧游标照样有效。
    let page = history(
        &mut editor,
        json!({"sessionId": session, "before": before, "turns": 1}),
    );
    assert_eq!(turns_of(&updates_of(&page)), [turns[6]], "{page}");
    // 列你说的话里有新的这一句。
    let id = editor.request("_litemiyu/session/spoken", json!({"sessionId": session}));
    let listed = editor.answer(id);
    let last = listed["result"]["items"]
        .as_array()
        .and_then(|i| i.last())
        .cloned()
        .expect("有");
    assert_eq!(last["turn"], now, "{listed}");
    assert_eq!(last["text"], "再来一句，结尾是中文和表情。🙂");
    // 清空以后旧游标失效。
    let id = editor.request("session/prompt", prompt(&session, "/clear"));
    editor.answer(id);
    let stale = history(
        &mut editor,
        json!({"sessionId": session, "before": before, "turns": 1}),
    );
    assert_eq!(stale["error"]["code"], -32602, "{stale}");
    assert_eq!(stale["error"]["data"]["reason"], "stale_cursor", "{stale}");
    assert!(
        stale["error"]["message"]
            .as_str()
            .is_some_and(|m| !m.is_empty())
    );
    // 重新载入拿新的游标；关掉以后撤回最后一轮（终端里 `/undo` 记的那一条），再开时那个游标也失效。
    let (_, answer) = load(&mut editor, &home, &session, Some(json!({"turns": 1})));
    let fresh = answer["result"]["_meta"]["litemiyu"]["history"]["before"].clone();
    let page = history(
        &mut editor,
        json!({"sessionId": session, "before": fresh, "turns": 1}),
    );
    assert!(page["result"].is_object(), "新的游标能用：{page}");
    assert_eq!(editor.close(), Some(0));
    let path = log_of(&home, &session);
    let mut text = std::fs::read_to_string(&path).expect("读得了");
    let opened = now - 1;
    let ended = (text.lines().enumerate())
        .skip(opened as usize)
        .find(|(_, line)| line.starts_with(r#"{"k":"end""#))
        .map(|(at, _)| at as u64 + 1)
        .expect("那一轮收了尾");
    text.push_str(&format!(
        "{{\"k\":\"revert\",\"turn\":{now},\"skip\":[[{opened},{ended}]]}}\n"
    ));
    std::fs::write(&path, text).expect("写得进");
    let mut editor = Editor::start(&home);
    hello(&mut editor);
    let (latest, _) = load(&mut editor, &home, &session, Some(json!({"turns": 1})));
    let latest: Vec<Value> = latest.iter().map(|l| update(l)).collect();
    assert!(
        latest.iter().all(|u| turn(u) != now),
        "撤掉的那一轮不重放：{latest:?}"
    );
    let stale = history(
        &mut editor,
        json!({"sessionId": session, "before": fresh, "turns": 1}),
    );
    assert_eq!(stale["error"]["data"]["reason"], "stale_cursor", "{stale}");
    assert_eq!(editor.close(), Some(0));
}
