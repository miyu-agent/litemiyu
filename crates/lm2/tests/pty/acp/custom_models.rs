//! 会话的模型选项照全屏 `/model` 的规矩（LM-47、LM-50、MM-1）：一家报得出自己的模型列表的，列它报的和标了 `added = true` 的手动
//! 加的；配置里只写了资料、没标的不列、换不上。选项不带 `_meta`（2026-12-04 帮手四十四加过的 Android 专用的并集和标记，2026-12-05
//! 帮手七十八照主线 MM-1 去掉了：电脑上和 Android 上同一条规矩）。

use serde_json::json;

use super::Editor;
use crate::cli::Home;

#[test]
fn a_reporting_provider_offers_its_list_and_the_models_marked_added() {
    let home = Home::new(None);
    home.write_config(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n\
         key = { env = \"LITEMIYU_TEST_KEY\" }\n\n[providers.fake.models.\"m1\"]\nwindow = 64000\n\n\
         [providers.fake.models.\"组织/我的模型🚀\"]\ninputs = [\"text\"]\n\n\
         [providers.fake.models.\"手动加的😀\"]\ninputs = [\"text\"]\nadded = true\n\n[models]\nchat = \"fake/m1\"\n",
    );
    let lists = home.data.join("cache/models/providers");
    std::fs::create_dir_all(&lists).expect("建得了缓存目录");
    std::fs::write(
        lists.join("fake.json"),
        r#"{"fetched":"2026-12-04T00:00:00.000Z","models":[{"id":"m1"},{"id":"m2"}]}"#,
    )
    .expect("写得进列表");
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
    let options = made["result"]["configOptions"][0]["options"]
        .as_array()
        .expect("有可选的值");
    let values: Vec<&str> = options
        .iter()
        .map(|option| option["value"].as_str().unwrap_or("?"))
        .collect();
    assert_eq!(
        values,
        ["fake/m1", "fake/m2", "fake/手动加的😀"],
        "报上来的加标了 added 的：{made}"
    );
    assert!(
        options.iter().all(|option| option["_meta"].is_null()),
        "选项不带标记：{made}"
    );
    let id = editor.request(
        "session/set_config_option",
        json!({"sessionId": session, "configId": "model", "value": "fake/组织/我的模型🚀"}),
    );
    let refused = editor.answer(id);
    assert_eq!(
        refused["error"]["code"], -32602,
        "没标 added 的换不上：{refused}"
    );
    let id = editor.request(
        "session/set_config_option",
        json!({"sessionId": session, "configId": "model", "value": "fake/手动加的😀"}),
    );
    let picked = editor.answer(id);
    assert!(picked["error"].is_null(), "标了的换得上：{picked}");
    editor.close();
}
