//! RM-2（2026-12-05，Android 那条线变基时看到的 RM-1 漏网）：默认模型是写着 `driver = "acp"` 的那一家（以前的「把别的 agent
//! 当模型」，RM-1 去掉了）时，`session/prompt` 和终端、`ask` 一样说明白这一家停用了、怎么办（分类照旧是 `no_model`），请求
//! 一次都不发；会话的模型选项里没有这一家的模型可选，现在用的那一个照「现在的模型用不上」的老办法交（同 key 取不到的那一家：
//! 列着名字好让编辑器显示，换不过去）。供应商的编号、名字带中文和表情。

use serde_json::{Value, json};

use super::{Editor, prompt};
use crate::cli::{Home, serve, stream};
use crate::replies::says;

/// 停用的那一家（编号、名字、命令里带中文和表情）。
const RETIRED: &str = "[providers.\"旧代理\"]\nname = \"旧的代理🐚\"\ndriver = \"acp\"\ncommand = [\"npx\", \"代理😀\"]\n\n\
                       [providers.\"旧代理\".models.\"default\"]\n";

/// 本机的假服务器那一家（`fake/m1`，key 照 `key_var` 取；模型那一节写一格，默认模型换走了也列得出它）加上 [`RETIRED`]；默认
/// 模型是 `chat`。
fn config(base_url: &str, chat: &str, key_var: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"{key_var}\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\n\n{RETIRED}\n[models]\nchat = \"{chat}\"\n"
    )
}

/// 开一个会话，交回会话编号和 `session/new` 回的整份结果。
fn opened(editor: &mut Editor, home: &Home) -> (String, Value) {
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    let _ = editor.answer(id);
    let id = editor.request(
        "session/new",
        json!({"cwd": home.work.display().to_string(), "mcpServers": []}),
    );
    let made = editor.answer(id);
    let session = made["result"]["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("有会话编号：{made}"))
        .to_string();
    (session, made)
}

/// 「模型」那一项的选项：值。
fn values(made: &Value) -> Vec<String> {
    made["result"]["configOptions"][0]["options"]
        .as_array()
        .unwrap_or_else(|| panic!("有模型的选项：{made}"))
        .iter()
        .map(|o| o["value"].as_str().unwrap_or("?").to_owned())
        .collect()
}

#[test]
fn a_prompt_on_the_retired_provider_says_why_without_a_request() {
    let server = serve(vec![stream(says(&["不该到这里"]))]);
    let home = Home::new(Some(&server.base_url));
    home.write_config(&config(
        &server.base_url,
        "旧代理/default",
        "LITEMIYU_TEST_KEY",
    ));
    let mut editor = Editor::start(&home);
    let (session, _) = opened(&mut editor, &home);
    let id = editor.request("session/prompt", prompt(&session, "在吗😀"));
    let done = editor.answer(id);
    assert_eq!(
        done["error"],
        json!({
            "code": -32603,
            "data": {"class": "no_model"},
            "message": "没有可用的模型：供应商 \"旧代理\" 使用的 driver = \"acp\" 在这个版本中已不再支持：把别的 agent 当作模型的功能\
                        已移除，这个供应商已停用。请改用普通的供应商；如果想继续使用那个 agent，可以通过提供兼容接口的网关，把它作为普通\
                        供应商接入"
        }),
        "{done}"
    );
    assert!(server.requests().is_empty(), "一次请求都不发");
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn the_retired_provider_offers_no_models_and_the_current_one_is_shown_like_an_unusable_one() {
    let server = serve(vec![]);
    let home = Home::new(Some(&server.base_url));
    // 现在用的是正常的那一家：停用的那一家的模型一个都不列。
    home.write_config(&config(&server.base_url, "fake/m1", "LITEMIYU_TEST_KEY"));
    let mut editor = Editor::start(&home);
    let (_, made) = opened(&mut editor, &home);
    assert_eq!(values(&made), ["fake/m1"], "{made}");
    assert_eq!(editor.close(), Some(0));
    // 现在用的是停用的那一家：照 key 取不到的那一家现在的样子交（下面比两边）。
    home.write_config(&config(
        &server.base_url,
        "旧代理/default",
        "LITEMIYU_TEST_KEY",
    ));
    let mut editor = Editor::start(&home);
    let (session, retired) = opened(&mut editor, &home);
    let model = &retired["result"]["configOptions"][0];
    assert_eq!(model["currentValue"], "旧代理/default", "{retired}");
    assert_eq!(
        model["options"],
        json!([
            {"value": "旧代理/default", "name": "旧代理/default"},
            {"value": "fake/m1", "name": "m1", "description": "fake"}
        ]),
        "能选的只有 fake/m1，现在用的只列名字：{retired}"
    );
    // 换不过去（同列表里没有的值）。
    let id = editor.request(
        "session/set_config_option",
        json!({"sessionId": session, "configId": "model", "value": "旧代理/default"}),
    );
    assert_eq!(editor.answer(id)["error"]["code"], -32602);
    assert_eq!(editor.close(), Some(0));
    // 对照：key 取不到的那一家是现在的模型时，同一个样子。
    home.write_config(&config(&server.base_url, "fake/m1", "LM2_UNSET_KEY"));
    let mut editor = Editor::start(&home);
    let (_, unusable) = opened(&mut editor, &home);
    assert_eq!(
        unusable["result"]["configOptions"][0]["options"][0],
        json!({"value": "fake/m1", "name": "fake/m1"}),
        "{unusable}"
    );
    assert!(server.requests().is_empty());
    assert_eq!(editor.close(), Some(0));
}
