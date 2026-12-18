//! 删一家供应商、一个模型时连带清掉指着它的设置（DP-1，2026-12-10 项目主人在手机上报：删了一家以后指着它的默认模型还留着，
//! 「严重影响使用」）：`providers/remove`、`models/remove` 和终端设置页走同一处（`settings::models::apply::deletes`），默认对话
//! 模型、看图模型、模型分级三档里指着它的同一次写里清掉，回答里另带 `cleared` 列清掉了的配置键；指着别家、别的模型的，编号只是
//! 开头一样的不动；什么都没清的回答照旧（不带 `cleared`）。

use super::{Home, Talk, provider};
use crate::json::{Value, json};

const CONFIG: &str = "[ui]\nlanguage = \"zh\"\n\n\
                      [providers.relay]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n\n\
                      [providers.relay.models.\"中转😀\"]\nadded = true\n\n\
                      [providers.relay.models.\"m-2\"]\nadded = true\n\n\
                      [providers.relay2]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n\n\
                      [providers.relay2.models.\"m\"]\nadded = true\n\n\
                      [models]\nchat = \"relay/中转😀\"\nvision = \"relay/m-2\"\nflagship = \"relay2/m\"\n\
                      normal = \"relay/中转😀\"\nlite = \"@flagship\"\n";

#[test]
fn removing_a_provider_clears_the_defaults_and_tiers_that_point_at_it() {
    let home = Home::new("remove-cleared");
    home.write_config(CONFIG);
    let mut talk = Talk::start(&home);
    let answer = talk.ok("_litemiyu/providers/remove", json!({"id": "relay"}));
    let text = home.config_text();
    assert!(
        !text.contains("providers.relay]") && !text.contains("中转😀"),
        "{text}"
    );
    for gone in ["chat =", "vision =", "normal ="] {
        assert!(
            !text.contains(gone),
            "{gone} 指着删掉的那一家，一并清掉：\n{text}"
        );
    }
    assert!(
        text.contains("flagship = \"relay2/m\""),
        "编号只是开头一样的另一家不动：\n{text}"
    );
    assert!(text.contains("[providers.relay2]"), "{text}");
    assert_eq!(
        answer,
        json!({"cleared": ["models.chat", "models.vision", "models.normal"]}),
        "回答里列清掉了的键"
    );
    let listed = talk.ok("_litemiyu/providers/list", json!({}));
    assert_eq!(listed["chat"], Value::Null, "{listed}");
    assert_eq!(listed["vision"], Value::Null, "{listed}");
    // 再删 relay2：只有旗舰指着它；写成一档的 `lite = "@flagship"` 不算指着它，不清。
    let answer = talk.ok("_litemiyu/providers/remove", json!({"id": "relay2"}));
    assert_eq!(answer, json!({"cleared": ["models.flagship"]}));
    let text = home.config_text();
    assert!(text.contains("lite = \"@flagship\""), "{text}");
    talk.finish();
}

#[test]
fn removing_a_model_clears_only_what_points_at_that_model() {
    let home = Home::new("remove-model-cleared");
    home.write_config(CONFIG);
    let mut talk = Talk::start(&home);
    let answer = talk.ok(
        "_litemiyu/models/remove",
        json!({"provider": "relay", "model": "m-2"}),
    );
    assert_eq!(answer["cleared"], json!(["models.vision"]), "{answer}");
    assert_eq!(answer["id"], "relay", "照旧回这一家：{answer}");
    let text = home.config_text();
    assert!(!text.contains("vision ="), "{text}");
    assert!(
        text.contains("chat = \"relay/中转😀\""),
        "指着同一家别的模型的不动：\n{text}"
    );
    assert!(text.contains("normal = \"relay/中转😀\""), "{text}");
    assert!(text.contains("flagship = \"relay2/m\""), "{text}");
    // 删 relay2 的 m：旗舰指着它，清旗舰。再加一个、删一个没人用的：回答不带 `cleared`。
    let answer = talk.ok(
        "_litemiyu/models/remove",
        json!({"provider": "relay2", "model": "m"}),
    );
    assert_eq!(answer["cleared"], json!(["models.flagship"]), "{answer}");
    talk.ok(
        "_litemiyu/models/add",
        json!({"provider": "relay", "model": "没人用"}),
    );
    let answer = talk.ok(
        "_litemiyu/models/remove",
        json!({"provider": "relay", "model": "没人用"}),
    );
    assert!(
        answer.get("cleared").is_none(),
        "什么都没清的照旧：{answer}"
    );
    let listed = talk.ok("_litemiyu/providers/list", json!({}));
    assert_eq!(listed["chat"], "relay/中转😀");
    assert!(provider(&listed, "relay")["models"].is_array());
    talk.finish();
}
