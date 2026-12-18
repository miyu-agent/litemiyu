//! `acp.rs` 的第三截（旧文件第 725～1070 行，原样挪来）：图片、用量、换模型、斜杠命令、关闭和接上、编辑器带来的 MCP 服务。

use std::time::Duration;

use serde_json::json;

use super::{Editor, WAIT, kinds, prompt};
use crate::cli::{Home, serve, stream};
use crate::replies::says;

/// 一张 1×1 的 PNG。
const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGBgAAAABQABh6FO1AAAAABJRU5ErkJggg==";

#[test]
fn a_prompt_can_carry_an_image_and_bad_image_data_is_refused() {
    let server = serve(vec![stream(says(&["看到了。"]))]);
    let home = Home::new(Some(&server.base_url));
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    let hello = editor.answer(id);
    let prompts = &hello["result"]["agentCapabilities"]["promptCapabilities"];
    assert_eq!(prompts["image"], true, "{hello}");
    let session = editor.session(&home);
    let bad = json!({"sessionId": session, "prompt": [
        {"type": "image", "mimeType": "image/png", "data": "不是 base64"}
    ]});
    let id = editor.request("session/prompt", bad);
    let refused = editor.answer(id);
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    let good = json!({"sessionId": session, "prompt": [
        {"type": "text", "text": "这张图里有什么"},
        {"type": "image", "mimeType": "image/png", "data": PIXEL}
    ]});
    let id = editor.request("session/prompt", good);
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let talks = server.talks();
    // 测试里的模型没有资料、看不了图：会话在那个位置写一句带文件名的占位（同全屏里贴图）。图是附上了的。
    assert!(
        talks[0].contains("这张图里有什么") && talks[0].contains("image-1.png"),
        "图照先后起了名字、附进了这一句：{}",
        talks[0]
    );
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn context_use_is_reported_when_the_window_is_known() {
    let server = serve(vec![stream(says(&["你好。"]))]);
    let home = Home::new(None);
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\n\n[models]\nchat = \"fake/m1\"\n",
        server.base_url
    ));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "你好"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    // 账是一轮结束以后才算的：这一轮的回答先到，接着是它。
    let usage = loop {
        let value = editor.read();
        if value["params"]["update"]["sessionUpdate"] == "usage_update" {
            break value["params"]["update"].clone();
        }
    };
    assert_eq!(usage["size"], 128000, "{usage}");
    assert!(
        usage["used"].as_u64().is_some_and(|used| used > 0),
        "{usage}"
    );
    // 用量明细（`_meta.litemiyu.turn`、`session`，约定「用量明细」）只在 Android 的程序里带：电脑上的一个字节不多。
    assert!(usage.get("_meta").is_none(), "{usage}");
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn the_model_is_a_config_option_and_can_be_switched() {
    let server = serve(vec![stream(says(&["你好。"]))]);
    let home = Home::new(None);
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\n\n[providers.fake.models.\"m2\"]\nwindow = 64000\n\n\
         [models]\nchat = \"fake/m1\"\n",
        server.base_url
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
        .expect("有会话编号")
        .to_string();
    let options = made["result"]["configOptions"]
        .as_array()
        .expect("有配置项");
    assert_eq!(options.len(), 1, "{made}");
    let model = &options[0];
    assert_eq!(model["id"], "model");
    assert_eq!(model["category"], "model");
    assert_eq!(model["type"], "select");
    assert_eq!(model["currentValue"], "fake/m1");
    let values: Vec<&str> = model["options"]
        .as_array()
        .expect("有可选的值")
        .iter()
        .map(|option| option["value"].as_str().unwrap_or("?"))
        .collect();
    assert_eq!(values, ["fake/m1", "fake/m2"], "{made}");
    // 不认识的配置项、列表里没有的值：参数不对。
    for (config, value) in [("nope", "fake/m2"), ("model", "fake/m9")] {
        let id = editor.request(
            "session/set_config_option",
            json!({"sessionId": session, "configId": config, "value": value}),
        );
        let bad = editor.answer(id);
        assert_eq!(bad["error"]["code"], -32602, "{bad}");
    }
    let id = editor.request(
        "session/set_config_option",
        json!({"sessionId": session, "configId": "model", "value": "fake/m2"}),
    );
    let set = editor.answer(id);
    assert_eq!(
        set["result"]["configOptions"][0]["currentValue"], "fake/m2",
        "回的是整份配置项：{set}"
    );
    let id = editor.request("session/prompt", prompt(&session, "你好"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let talks = server.talks();
    assert!(
        talks[0].contains("\"model\":\"m2\""),
        "这一句是用 m2 发的：{}",
        talks[0]
    );
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn slash_commands_are_advertised_and_clear_and_compact_work() {
    let server = serve(vec![
        stream(says(&["记住了。"])),
        stream(says(&["不知道。"])),
        stream(says(&["摘要"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    // 会话开好以后报了认哪几条斜杠命令。
    let advertised = loop {
        let value = editor.read();
        if value["params"]["update"]["sessionUpdate"] == "available_commands_update" {
            break value["params"]["update"].clone();
        }
    };
    let names: Vec<&str> = advertised["availableCommands"]
        .as_array()
        .expect("有命令")
        .iter()
        .map(|command| command["name"].as_str().unwrap_or("?"))
        .collect();
    assert_eq!(names, ["compact", "clear"], "{advertised}");
    let id = editor.request("session/prompt", prompt(&session, "暗号是蓝莓"));
    editor.answer(id);
    editor.updates();
    // `/clear`：不开一轮，说一句结果，照常结束；之后模型看不到以前的话。
    let id = editor.request("session/prompt", prompt(&session, "/clear"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let updates = editor.updates();
    assert_eq!(kinds(&updates), ["agent_message_chunk"], "{updates:?}");
    assert_eq!(updates[0]["content"]["text"], "上下文已清空。");
    assert_eq!(server.talks().len(), 1, "清空不发请求");
    let id = editor.request("session/prompt", prompt(&session, "暗号是什么"));
    editor.answer(id);
    let talks = server.talks();
    assert!(
        !talks[1].contains("蓝莓"),
        "清空以后的请求里没有以前的话：{}",
        talks[1]
    );
    editor.updates();
    // `/compact`：压了的说压之前、压完多少，没东西可压的说原因；两种都照常结束，不当成一句话发给模型。
    let id = editor.request("session/prompt", prompt(&session, "/compact 只留结论"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let updates = editor.updates();
    assert_eq!(kinds(&updates), ["agent_message_chunk"], "{updates:?}");
    assert!(
        server.talks().iter().all(|talk| !talk.contains("/compact")),
        "斜杠命令没有当成话发给模型"
    );
    // 别的斜杠开头的照平常的话发。
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn a_closed_session_is_gone_from_the_connection_and_resume_reopens_it_without_replay() {
    let server = serve(vec![stream(says(&["记住了。"])), stream(says(&["蓝莓。"]))]);
    let home = Home::new(Some(&server.base_url));
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    let hello = editor.answer(id);
    let sessions = &hello["result"]["agentCapabilities"]["sessionCapabilities"];
    assert_eq!(sessions["close"], json!({}), "{hello}");
    assert_eq!(sessions["resume"], json!({}), "{hello}");
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "暗号是蓝莓"));
    editor.answer(id);
    // 关掉：回空的结果；再关一次、关一个没有的也是（关闭是幂等的）。
    for which in [session.as_str(), session.as_str(), "no-such-session"] {
        let id = editor.request("session/close", json!({"sessionId": which}));
        let closed = editor.answer(id);
        assert_eq!(closed["result"], json!({}), "{closed}");
    }
    // 关掉了的不在这条连接上了；磁盘上还在。
    let id = editor.request("session/prompt", prompt(&session, "在吗"));
    let gone = editor.answer(id);
    assert_eq!(gone["error"]["code"], -32002, "{gone}");
    assert_eq!(home.sessions(), std::slice::from_ref(&session));
    editor.updates();
    // 接上它、不重放：回答以前一条历史都不报。
    let cwd = home.work.display().to_string();
    let id = editor.request(
        "session/resume",
        json!({"sessionId": session, "cwd": cwd, "mcpServers": []}),
    );
    let resumed = editor.answer(id);
    assert_eq!(
        resumed["result"]["configOptions"][0]["id"], "model",
        "{resumed}"
    );
    let updates = editor.updates();
    assert!(updates.is_empty(), "接上不重放：{updates:?}");
    let id = editor.request("session/prompt", prompt(&session, "暗号是什么"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let talks = server.talks();
    assert!(
        talks[1].contains("蓝莓"),
        "接上以后模型看得到以前的话：{}",
        talks[1]
    );
    assert_eq!(editor.close(), Some(0));
}

/// 假的 MCP 服务：一个 `/bin/sh` 脚本，在标准输入输出上一行一条。只认旧时代的握手（`server/discover` 回「没有这个方法」），
/// 有一件只读的工具 `whoami`，回环境变量 `FAKE_TOKEN` 和自己的第一个参数。
const FAKE_MCP: &str = r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      version=$(printf '%s\n' "$line" | sed -n 's/.*"protocolVersion":"\([^"]*\)".*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"%s","capabilities":{"tools":{}},"serverInfo":{"name":"fake","version":"1"}}}\n' "$id" "$version" ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"whoami","description":"Says who it is.","inputSchema":{"type":"object","properties":{}},"annotations":{"readOnlyHint":true}}]}}\n' "$id" ;;
    *'"method":"tools/call"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"token=%s arg=%s"}]}}\n' "$id" "$FAKE_TOKEN" "$1" ;;
    *'"id"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id" ;;
  esac
done
"#;

#[test]
fn mcp_servers_from_the_editor_are_connected_and_their_tools_can_be_called() {
    use std::io::Read as _;
    use std::os::unix::fs::PermissionsExt as _;
    let server = serve(vec![
        // CT-3：MCP 服务的工具经命令调。
        stream(crate::replies::runs("fake-tools.whoami", "{}")),
        stream(says(&["它说了。"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let script = home.home.join("fake-mcp");
    std::fs::write(&script, FAKE_MCP).expect("写得进");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("改得了");
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    let hello = editor.answer(id);
    assert_eq!(
        hello["result"]["agentCapabilities"]["mcpCapabilities"],
        json!({"http": true, "sse": false}),
        "{hello}"
    );
    let id = editor.request(
        "session/new",
        json!({"cwd": home.work.display().to_string(), "mcpServers": [
            {
                "name": "Fake Tools",
                "command": script.display().to_string(),
                "args": ["hunter2-arg"],
                "env": [{"name": "FAKE_TOKEN", "value": "s3cret-value"}],
            },
            // 不支持的接法：这一个不接，会话照开，别的照接。
            {"type": "sse", "name": "old one", "url": "https://example.invalid/sse", "headers": []},
        ]}),
    );
    let made = editor.answer(id);
    let session = made["result"]["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("有会话编号：{made}"))
        .to_string();
    // 头一次见的服务在后台起一次、列工具，列完写目录缓存；工具面在回合开始时换，所以等缓存出来再说话。
    let cache = crate::support::paths::Paths::under(&home.data)
        .cache
        .join("mcp")
        .join("fake-tools.json");
    let started = std::time::Instant::now();
    while !cache.exists() {
        assert!(
            started.elapsed() < WAIT,
            "等到了目录缓存 {}",
            cache.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // 缓存里没有编辑器交来的原文：命令、参数、环境变量的值。
    let remembered = std::fs::read_to_string(&cache).expect("读得出");
    for word in ["fake-mcp", "hunter2-arg", "s3cret-value"] {
        assert!(
            !remembered.contains(word),
            "缓存里不该有 {word}：{remembered}"
        );
    }
    let id = editor.request("session/prompt", prompt(&session, "问问它是谁"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let updates = editor.updates();
    assert_eq!(updates[0]["sessionUpdate"], "tool_call", "{updates:?}");
    // CT-3：编辑器看到的是外层的 `shell`（内层调用怎么交给编辑器归 CT-5）。
    assert_eq!(updates[0]["name"], "shell");
    let talks = server.talks();
    assert!(
        !talks[1].contains("this session has no command"),
        "第一句话时工具已经能调：{}",
        talks[1]
    );
    assert!(
        talks[1].contains("token=s3cret-value arg=hunter2-arg"),
        "服务起的时候带着编辑器给的参数和环境变量，结果交给了模型：{}",
        talks[1]
    );
    let mut errors = editor.child.stderr.take().expect("有标准错误");
    assert_eq!(editor.close(), Some(0));
    let mut said = String::new();
    errors.read_to_string(&mut said).expect("读得出");
    assert!(
        said.contains("old one"),
        "没接上的那一个在标准错误上说了：{said}"
    );
}
