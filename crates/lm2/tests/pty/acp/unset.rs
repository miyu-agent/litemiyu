//! DP-1b（2026-12-10，Android 那一头在模拟器上用真核心实测到的）：删一家供应商时连带清掉了默认对话模型以后，一个默认模型都
//! 没有，ACP 的 `session/new` 开不了新会话、`session/load` 读不出旧会话（哪怕旧会话记着的是别的模型），历史看不到、也没法在
//! 会话里换模型。改成照样能开、能读、能列模型、能换模型，只在真发话时报 `no_model`（话不说「运行 'litemiyu config'」，只说换
//! 一个模型）；换了模型照常说。模型名带中文和表情。

use serde_json::{Value, json};

use super::{Editor, prompt};
use crate::cli::{Home, Input, serve, stream};
use crate::replies::says;

/// 只有一家 `fake`（两个模型），没有 `[models]`：一个默认模型都没有（删一家时连带清掉以后的样子）。
fn without_default(base_url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\n\n[providers.fake.models.\"模型二😀\"]\nwindow = 64000\n"
    )
}

/// 没有默认模型时发话的那一句错（同一份，中文界面）。
fn unset_error() -> Value {
    json!({
        "code": -32603,
        "data": {"class": "no_model"},
        "message": "没有可用的模型：尚未设置默认模型，请换一个模型"
    })
}

/// 换模型。
fn switch(editor: &mut Editor, session: &str, reference: &str) -> Value {
    let id = editor.request(
        "session/set_config_option",
        json!({"sessionId": session, "configId": "model", "value": reference}),
    );
    editor.answer(id)
}

#[test]
fn without_a_default_model_a_new_session_opens_says_switch_and_talks_after_switching() {
    let server = serve(vec![stream(says(&["换了以后答的🙂"]))]);
    let home = Home::new(Some(&server.base_url));
    home.write_config(&without_default(&server.base_url));
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    let _ = editor.answer(id);
    let id = editor.request(
        "session/new",
        json!({"cwd": home.work.display().to_string(), "mcpServers": []}),
    );
    let made = editor.answer(id);
    let session = made["result"]["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("没有默认模型也开得了会话：{made}"))
        .to_string();
    let model = &made["result"]["configOptions"][0];
    assert_eq!(model["currentValue"], "", "{made}");
    assert_eq!(
        model["options"][0],
        json!({"value": "", "name": "未设置模型"}),
        "{made}"
    );
    let values: Vec<&str> = model["options"]
        .as_array()
        .expect("有选项")
        .iter()
        .filter_map(|o| o["value"].as_str())
        .collect();
    assert!(
        values.contains(&"fake/m1") && values.contains(&"fake/模型二😀"),
        "列得出能换的模型：{made}"
    );
    // 不换直接发话：报 no_model，只说换一个模型，一个请求都不发。
    let id = editor.request("session/prompt", prompt(&session, "在吗"));
    assert_eq!(editor.answer(id)["error"], unset_error());
    assert!(server.talks().is_empty(), "没发请求");
    // 换成 fake/模型二😀 以后照常说。
    let switched = switch(&mut editor, &session, "fake/模型二😀");
    assert_eq!(
        switched["result"]["configOptions"][0]["currentValue"], "fake/模型二😀",
        "{switched}"
    );
    let id = editor.request("session/prompt", prompt(&session, "现在呢"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let talks = server.talks();
    assert_eq!(talks.len(), 1, "{talks:?}");
    assert!(talks[0].contains(r#""model":"模型二😀""#), "{}", talks[0]);
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn without_a_default_model_an_old_session_on_a_deleted_provider_loads_and_switches() {
    let server = serve(vec![
        stream(says(&["另一家答的🐚"])),
        stream(says(&["换到 m1 答的"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    // 先用另一家说一句，留下一个旧会话。
    let both = format!(
        "{}\n[providers.other]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.other.models.\"m2\"]\n\n[models]\nchat = \"other/m2\"\n",
        without_default(&server.base_url),
        server.base_url
    );
    home.write_config(&both);
    let out = home.run(&["ask", "第一句 🙂"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let old = home.sessions().remove(0);
    // 删掉 other（默认对话模型连带清掉）：旧会话记着的那一家没了，默认也没有。
    home.write_config(&without_default(&server.base_url));
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    let _ = editor.answer(id);
    let id = editor.request(
        "session/load",
        json!({"sessionId": old, "cwd": home.work.display().to_string(), "mcpServers": []}),
    );
    let loaded = editor.answer(id);
    assert!(loaded.get("result").is_some(), "读得出旧会话：{loaded}");
    let replayed: Vec<String> = editor
        .updates()
        .iter()
        .filter_map(|u| u["content"]["text"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(replayed, ["第一句 🙂", "另一家答的🐚"], "历史照样重放");
    let id = editor.request("session/prompt", prompt(&old, "接着说"));
    assert_eq!(editor.answer(id)["error"], unset_error());
    let switched = switch(&mut editor, &old, "fake/m1");
    assert_eq!(
        switched["result"]["configOptions"][0]["currentValue"], "fake/m1",
        "{switched}"
    );
    let id = editor.request("session/prompt", prompt(&old, "换了再说"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "ask 一次、换了以后一次：{talks:?}");
    assert!(talks[1].contains(r#""model":"m1""#), "{}", talks[1]);
    assert_eq!(editor.close(), Some(0));
}
