//! 比旧程序多补的第二批（帮手二十二，新写的，不是搬来的）：思考程度做成会话配置项（`category: thought_level`）、`session/delete`。

use serde_json::{Value, json};

use super::{Editor, prompt};
use crate::cli::{Home, serve, stream};
use crate::replies::says;

/// 一家假供应商，模型 `m1` 有两档思考程度、配置里默认 `low`。
fn with_levels(base_url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nreasoning = [\"low\", \"high\"]\neffort = \"low\"\ninputs = [\"text\", \"image\"]\n\n[models]\nchat = \"fake/m1\"\n"
    )
}

/// 配置项里 `id` 那一项。
fn option<'a>(options: &'a Value, id: &str) -> &'a Value {
    options
        .as_array()
        .and_then(|all| all.iter().find(|o| o["id"] == id))
        .unwrap_or_else(|| panic!("有 {id} 这一项：{options}"))
}

/// 设一项配置，交回回答。
fn set(editor: &mut Editor, session: &str, config: &str, value: &str) -> Value {
    let id = editor.request(
        "session/set_config_option",
        json!({"sessionId": session, "configId": config, "value": value}),
    );
    editor.answer(id)
}

#[test]
fn thought_level_is_a_config_option_that_sets_the_effort_and_survives_reopening() {
    let server = serve(vec![
        stream(says(&["好。"])),
        stream(says(&["标题"])),
        stream(says(&["好。"])),
        stream(says(&["好。"])),
    ]);
    let home = Home::new(None);
    home.write_config(&with_levels(&server.base_url));
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    editor.answer(id);
    let cwd = home.work.display().to_string();
    let id = editor.request("session/new", json!({"cwd": cwd, "mcpServers": []}));
    let made = editor.answer(id);
    let session = made["result"]["sessionId"]
        .as_str()
        .expect("有会话编号")
        .to_string();
    let options = &made["result"]["configOptions"];
    assert_eq!(options[0]["id"], "model", "模型那一项还是第一个：{made}");
    let effort = option(options, "effort");
    assert_eq!(effort["category"], "thought_level", "{made}");
    assert_eq!(effort["type"], "select");
    assert_eq!(effort["name"], "思考程度");
    assert_eq!(effort["currentValue"], "default", "会话没定的跟着配置");
    let values: Vec<&str> = effort["options"]
        .as_array()
        .expect("有可选的值")
        .iter()
        .map(|o| o["value"].as_str().unwrap_or("?"))
        .collect();
    assert_eq!(values, ["default", "low", "high"], "{made}");
    assert_eq!(effort["options"][0]["name"], "默认");
    // 这个模型没有的一档：参数不对。
    let bad = set(&mut editor, &session, "effort", "max");
    assert_eq!(bad["error"]["code"], -32602, "{bad}");
    let chosen = set(&mut editor, &session, "effort", "high");
    let effort = option(&chosen["result"]["configOptions"], "effort");
    assert_eq!(effort["currentValue"], "high", "回的是整份配置项：{chosen}");
    let id = editor.request("session/prompt", prompt(&session, "想一想"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    assert!(
        server.talks()[0].contains("\"reasoning_effort\":\"high\""),
        "这一句照 high 发：{}",
        server.talks()[0]
    );
    // 关掉再载入：照日志里最后一条还原成 high。
    let id = editor.request("session/close", json!({"sessionId": session}));
    editor.answer(id);
    let id = editor.request(
        "session/load",
        json!({"sessionId": session, "cwd": cwd, "mcpServers": []}),
    );
    let loaded = editor.answer(id);
    let effort = option(&loaded["result"]["configOptions"], "effort");
    assert_eq!(effort["currentValue"], "high", "{loaded}");
    // 回到「默认」：只换这个会话，照配置的 low 发（ACP 不写配置，CT-9c）。
    let back = set(&mut editor, &session, "effort", "default");
    let effort = option(&back["result"]["configOptions"], "effort");
    assert_eq!(effort["currentValue"], "default", "{back}");
    let id = editor.request("session/prompt", prompt(&session, "再想想"));
    editor.answer(id);
    let talks = server.talks();
    let last = talks.last().expect("发了");
    assert!(
        last.contains("\"reasoning_effort\":\"low\""),
        "回到配置的 low：{last}"
    );
    assert_eq!(editor.close(), Some(0));
}

/// 换模型以后回的配置项里，思考程度那一项和下一次请求对得上：会话定的那一档新模型也有的照写、照发；新模型没有的写
/// 「默认」、档位换成新模型的，请求照新模型在配置里记的那一档发。
#[test]
fn after_a_model_switch_the_thought_level_option_matches_what_is_sent() {
    let server = serve(vec![
        stream(says(&["好。"])),
        stream(says(&["标题"])),
        stream(says(&["好。"])),
    ]);
    let home = Home::new(None);
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nreasoning = [\"low\", \"medium\", \"high\"]\neffort = \"medium\"\n\n\
         [providers.fake.models.\"m2\"]\nreasoning = [\"low\", \"medium\", \"high\"]\neffort = \"high\"\n\n\
         [providers.fake.models.\"m3\"]\nreasoning = [\"high\", \"max\"]\neffort = \"max\"\n\n[models]\nchat = \"fake/m1\"\n",
        server.base_url
    ));
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    editor.answer(id);
    let cwd = home.work.display().to_string();
    let id = editor.request("session/new", json!({"cwd": cwd, "mcpServers": []}));
    let made = editor.answer(id);
    let session = made["result"]["sessionId"]
        .as_str()
        .expect("有会话编号")
        .to_string();
    let sent = |text: &str| {
        let talks = server.talks();
        let body = talks
            .iter()
            .find(|t| t.contains(text))
            .unwrap_or_else(|| panic!("没有说「{text}」的那次请求"));
        let json: Value = serde_json::from_str(body).expect("请求体是 JSON");
        let field = |name: &str| json[name].as_str().unwrap_or_default().to_string();
        (field("model"), field("reasoning_effort"))
    };
    // 会话定了 low，换到也有 low 的 m2：那一项还写 low，照 low 发。
    set(&mut editor, &session, "effort", "low");
    let switched = set(&mut editor, &session, "model", "fake/m2");
    let effort = option(&switched["result"]["configOptions"], "effort");
    assert_eq!(effort["currentValue"], "low", "{switched}");
    let id = editor.request("session/prompt", prompt(&session, "头一句"));
    editor.answer(id);
    assert_eq!(sent("头一句"), ("m2".to_string(), "low".to_string()));
    // 换到没有 low 的 m3：那一项写「默认」、档位是 m3 的，照 m3 记着的 max 发。
    let switched = set(&mut editor, &session, "model", "fake/m3");
    let effort = option(&switched["result"]["configOptions"], "effort");
    assert_eq!(effort["currentValue"], "default", "{switched}");
    let values: Vec<&str> = effort["options"]
        .as_array()
        .expect("有可选的值")
        .iter()
        .map(|o| o["value"].as_str().unwrap_or("?"))
        .collect();
    assert_eq!(values, ["default", "high", "max"], "{switched}");
    let id = editor.request("session/prompt", prompt(&session, "第二句"));
    editor.answer(id);
    assert_eq!(sent("第二句"), ("m3".to_string(), "max".to_string()));
    assert_eq!(editor.close(), Some(0));
}

/// CT-9c：ACP 的「默认」只管这个会话（ACP 选哪一档都不写配置，同全屏的 `s`）：选了以后照配置的那一档发，配置一个字节不动。
#[test]
fn choosing_default_over_acp_leaves_the_config_alone() {
    let server = serve(vec![stream(says(&["好。"])), stream(says(&["标题"]))]);
    let home = Home::new(None);
    let text = with_levels(&server.base_url);
    home.write_config(&text);
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let chosen = set(&mut editor, &session, "effort", "high");
    let effort = option(&chosen["result"]["configOptions"], "effort");
    assert_eq!(effort["options"][0]["name"], "默认", "{chosen}");
    let back = set(&mut editor, &session, "effort", "default");
    let effort = option(&back["result"]["configOptions"], "effort");
    assert_eq!(effort["currentValue"], "default", "{back}");
    let id = editor.request("session/prompt", prompt(&session, "想一想"));
    editor.answer(id);
    let talks = server.talks();
    let last = talks.last().expect("发了");
    assert!(
        last.contains("\"reasoning_effort\":\"low\""),
        "照配置的 low：{last}"
    );
    let config = home.data.join("config").join("config.toml");
    assert_eq!(
        std::fs::read_to_string(config).expect("读得了"),
        text,
        "配置不动"
    );
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn a_model_without_levels_has_no_thought_level_option() {
    let server = serve(vec![stream(says(&["好。"]))]);
    let home = Home::new(Some(&server.base_url));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let bad = set(&mut editor, &session, "effort", "default");
    assert_eq!(bad["error"]["code"], -32602, "没有这一项：{bad}");
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn delete_removes_a_session_closing_it_on_this_connection_first() {
    let server = serve(vec![stream(says(&["记住了。"])), stream(says(&["标题"]))]);
    let home = Home::new(Some(&server.base_url));
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    let hello = editor.answer(id);
    let sessions = &hello["result"]["agentCapabilities"]["sessionCapabilities"];
    assert_eq!(sessions["delete"], json!({}), "握手时声明了：{hello}");
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "暗号是蓝莓"));
    editor.answer(id);
    assert_eq!(home.sessions(), std::slice::from_ref(&session));
    // 开在这条连接上的：先关掉再删，回空的结果。
    let id = editor.request("session/delete", json!({"sessionId": session}));
    let deleted = editor.answer(id);
    assert_eq!(deleted["result"], json!({}), "{deleted}");
    assert!(home.sessions().is_empty(), "磁盘上没有了");
    let id = editor.request("session/list", json!({}));
    let listed = editor.answer(id);
    assert_eq!(listed["result"]["sessions"], json!([]), "{listed}");
    // 关掉了：再对它说话是「没有这个会话」。
    let id = editor.request("session/prompt", prompt(&session, "在吗"));
    let gone = editor.answer(id);
    assert_eq!(gone["error"]["code"], -32002, "{gone}");
    // 再删一次、删一个从来没有的：照规范算删成了。
    for which in [
        session.as_str(),
        "00000000-0000-0000-0000-000000000000",
        "../x",
    ] {
        let id = editor.request("session/delete", json!({"sessionId": which}));
        let again = editor.answer(id);
        assert_eq!(again["result"], json!({}), "{again}");
    }
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn delete_refuses_a_session_open_in_another_window() {
    let server = serve(vec![
        stream(says(&["好。"])),
        stream(says(&["在。"])),
        stream(says(&["标题"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let mut first = Editor::start(&home);
    let session = first.session(&home);
    let id = first.request("session/prompt", prompt(&session, "你好"));
    first.answer(id);
    // 另一个进程（另一个编辑器窗口）想删它：开着的不删。
    let mut second = Editor::start(&home);
    let id = second.request("initialize", json!({"protocolVersion": 1}));
    second.answer(id);
    let id = second.request("session/delete", json!({"sessionId": session}));
    let refused = second.answer(id);
    assert_eq!(refused["error"]["code"], -32603, "{refused}");
    assert_eq!(
        refused["error"]["message"], "这个会话正开在别的窗口里",
        "{refused}"
    );
    assert_eq!(home.sessions(), std::slice::from_ref(&session), "没删");
    assert_eq!(second.close(), Some(0));
    // 第一个窗口照常能说话。
    let id = first.request("session/prompt", prompt(&session, "还在吗"));
    let done = first.answer(id);
    assert!(done.get("result").is_some(), "{done}");
    assert_eq!(first.close(), Some(0));
}

#[test]
fn a_new_session_uses_the_default_preset_from_the_config() {
    // 发行版的 ACP 新会话照配置里的默认预设开（2026-11-26 拿 `/usr/bin/litemiyu` 2026.11.2 比出来的：默认预设只开 `read` 的，
    // 请求里只有 `read` 这一件工具）；原来新程序照全部功能开。
    let server = serve(vec![
        stream(says(&["好。"])),
        stream(says(&["标题"])),
        stream(says(&["好。"])),
    ]);
    let home = Home::new(None);
    let base = with_levels(&server.base_url);
    home.write_config(&format!(
        "{base}\n[sessions]\ndefault = \"web-lite\"\n\n[presets.web-lite]\nunlisted = \"off\"\n\n[presets.web-lite.features]\nview = true\n"
    ));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "看看"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let talk: Value = serde_json::from_str(&server.talks()[0]).expect("请求是 JSON");
    let tools: Vec<&str> = talk["tools"]
        .as_array()
        .expect("有工具")
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap_or("?"))
        .collect();
    assert_eq!(tools, ["view"], "照默认预设：{talk}");
    editor.close();
}
