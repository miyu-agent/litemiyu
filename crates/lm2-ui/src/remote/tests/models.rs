//! 模型这一层（2026-12-04 帮手四十二）：`models/add`、`models/update`、`models/remove`，`providers/list` 里模型的那五项。规则同
//! 终端设置页的模型编辑窗（`settings/models/forms.rs`、`apply.rs`）。每条写配置的路都核对：原有的别的内容一个字不变、名字带中文和
//! 表情、写不进的时候配置文件照原样。

use super::net::{UPDATE, catalog_config, serve_catalog};
use super::{FAKE_KEY, Home, Talk, model_ids, provider, refused, served_listing, two_providers};
use crate::json::{Value, json};

/// 一家里叫 `name` 的模型。
fn model<'a>(provider: &'a Value, name: &str) -> &'a Value {
    provider["models"]
        .as_array()
        .and_then(|all| all.iter().find(|m| m["id"] == name))
        .unwrap_or_else(|| panic!("有 {name}：{provider}"))
}

/// 手动加的模型的名字：中文、表情、斜杠。
const NAME: &str = "组织/我的模型🚀";

#[test]
fn the_list_shows_what_is_written_and_what_is_inherited_for_each_model() {
    let home = Home::new("models-list");
    home.write_config(&two_providers("http://127.0.0.1:9/v1"));
    let mut talk = Talk::start(&home);
    let listed = talk.ok("_litemiyu/providers/list", json!({}));
    let fake = provider(&listed, "fake");
    assert_eq!(fake["reported"], false, "没拉过列表：{fake}");
    let sees = model(fake, "看图");
    assert_eq!(
        sees["inputs"],
        json!({"value": ["text", "image"], "own": ["text", "image"], "inherited": ["text"],
               "source": "default", "sourceLabel": "默认"}),
        "{sees}"
    );
    assert_eq!(sees["window"]["own"], Value::Null);
    assert_eq!(sees["window"]["inherited"], Value::Null, "不知道窗口");
    assert_eq!(sees["temperature"]["supported"], true);
    assert_eq!(sees["effort"]["value"], Value::Null);
    talk.finish();
}

#[test]
fn adding_a_model_writes_only_its_own_table_and_lists_it_as_custom() {
    let home = Home::new("models-add");
    let before = two_providers("http://127.0.0.1:9/v1");
    home.write_config(&before);
    let mut talk = Talk::start(&home);
    let added = talk.ok(
        "_litemiyu/models/add",
        json!({"provider": "fake", "model": NAME, "inputs": ["text", "image"], "window": "128k",
               "maxOutput": 8000, "temperature": 0.7}),
    );
    let mine = model(&added, NAME);
    assert_eq!(mine["custom"], true, "{mine}");
    assert_eq!(mine["images"], true);
    assert_eq!(mine["window"]["own"], 128_000);
    assert_eq!(mine["window"]["value"], 128_000);
    assert_eq!(mine["maxOutput"]["own"], 8000);
    assert_eq!(mine["temperature"]["own"].as_f64(), Some(0.7));
    let after = home.config_text();
    assert!(after.starts_with(&before), "原有的一个字不变：\n{after}");
    assert!(after.contains(NAME), "{after}");
    // 再加一个同名的：撞了。
    let again = talk.call(
        "_litemiyu/models/add",
        json!({"provider": "fake", "model": NAME}),
    );
    refused(&again, "model", "id_taken");
    assert_eq!(home.config_text(), after, "不收的一个字都不写");
    // 删掉它：配置回到加之前，一个字不差。
    let removed = talk.ok(
        "_litemiyu/models/remove",
        json!({"provider": "fake", "model": NAME}),
    );
    assert!(
        !model_ids(&removed).contains(&NAME.to_string()),
        "{removed}"
    );
    assert_eq!(home.config_text(), before, "删完和加之前一样");
    talk.finish();
}

#[test]
fn a_model_added_with_nothing_else_still_gets_written() {
    let home = Home::new("models-bare");
    home.write_config(&two_providers("http://127.0.0.1:9/v1"));
    let mut talk = Talk::start(&home);
    let added = talk.ok(
        "_litemiyu/models/add",
        json!({"provider": "mine", "model": "空的😶"}),
    );
    let bare = model(&added, "空的😶");
    assert_eq!(bare["inputs"]["own"], json!(["text"]), "同终端：只勾文字");
    talk.finish();
}

#[test]
fn updating_writes_the_given_items_and_null_puts_them_back() {
    let home = Home::new("models-update");
    let before = two_providers("http://127.0.0.1:9/v1");
    home.write_config(&before);
    let mut talk = Talk::start(&home);
    let changed = talk.ok(
        "_litemiyu/models/update",
        json!({"provider": "fake", "model": "看图", "window": 200_000, "temperature": "1.2"}),
    );
    let sees = model(&changed, "看图");
    assert_eq!(sees["window"]["own"], 200_000, "{sees}");
    assert_eq!(sees["temperature"]["own"].as_f64(), Some(1.2));
    assert_eq!(
        sees["inputs"]["own"],
        json!(["text", "image"]),
        "没给的不动"
    );
    let back = talk.ok(
        "_litemiyu/models/update",
        json!({"provider": "fake", "model": "看图", "window": null, "temperature": null}),
    );
    assert_eq!(model(&back, "看图")["window"]["own"], Value::Null);
    assert_eq!(home.config_text(), before, "恢复以后配置和原来一样");
    // 输入类型给空数组同 null：回到继承的（只收文字）。这个模型就只剩一张空表，不再列出来（同终端）。
    let none = talk.ok(
        "_litemiyu/models/update",
        json!({"provider": "fake", "model": "看图", "inputs": []}),
    );
    assert!(!model_ids(&none).contains(&"看图".to_string()), "{none}");
    talk.finish();
}

#[test]
fn values_that_the_edit_window_would_not_take_are_refused_and_nothing_is_written() {
    let home = Home::new("models-bad");
    let before = two_providers("http://127.0.0.1:9/v1");
    home.write_config(&before);
    let mut talk = Talk::start(&home);
    let cases = [
        (
            json!({"provider": "nobody", "model": "m"}),
            "provider",
            "unknown_provider",
        ),
        (
            json!({"provider": "fake", "model": ""}),
            "model",
            "bad_value",
        ),
        (
            json!({"provider": "fake", "model": "a\u{7}b"}),
            "model",
            "bad_value",
        ),
        (
            json!({"provider": "fake", "model": "x".repeat(129)}),
            "model",
            "bad_value",
        ),
        (
            json!({"provider": "fake", "model": "看图"}),
            "model",
            "id_taken",
        ),
        (
            json!({"provider": "fake", "model": "n", "window": "很多"}),
            "window",
            "bad_value",
        ),
        (
            json!({"provider": "fake", "model": "n", "window": -5}),
            "window",
            "bad_value",
        ),
        (
            json!({"provider": "fake", "model": "n", "window": 0}),
            "window",
            "bad_value",
        ),
        (
            json!({"provider": "fake", "model": "n", "maxOutput": true}),
            "maxOutput",
            "bad_value",
        ),
        (
            json!({"provider": "fake", "model": "n", "temperature": -1}),
            "temperature",
            "bad_value",
        ),
        (
            json!({"provider": "fake", "model": "n", "inputs": ["气味👃"]}),
            "inputs",
            "bad_value",
        ),
        (
            json!({"provider": "fake", "model": "n", "inputs": [1]}),
            "inputs",
            "bad_value",
        ),
        (
            json!({"provider": "fake", "model": "n", "effort": "high"}),
            "effort",
            "bad_value",
        ),
    ];
    for (params, field, reason) in cases {
        let answer = talk.call("_litemiyu/models/add", params.clone());
        refused(&answer, field, reason);
        assert_eq!(home.config_text(), before, "{params} 一个字都不写");
    }
    let unknown = talk.call(
        "_litemiyu/models/update",
        json!({"provider": "fake", "model": "没有这个"}),
    );
    refused(&unknown, "model", "unknown_model");
    let answer = talk.call(
        "_litemiyu/models/add",
        json!({"provider": "fake", "model": ""}),
    );
    assert_eq!(answer["error"]["message"], "模型名不能为空", "照终端的话");
    let answer = talk.call(
        "_litemiyu/models/add",
        json!({"provider": "fake", "model": "n", "window": "很多"}),
    );
    assert_eq!(answer["error"]["message"], "请输入数字");
    assert_eq!(home.config_text(), before);
    talk.finish();
}

#[test]
fn a_config_that_cannot_be_written_stays_as_it_was() {
    use std::os::unix::fs::PermissionsExt;
    let home = Home::new("models-readonly");
    let before = two_providers("http://127.0.0.1:9/v1");
    home.write_config(&before);
    let dir = home
        .file("config.toml")
        .parent()
        .expect("有目录")
        .to_path_buf();
    let listing = |dir: &std::path::Path| {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .expect("读得了目录")
            .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect();
        names.sort();
        names
    };
    let files = listing(&dir);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("改得了权限");
    let mut talk = Talk::start(&home);
    let answer = talk.call(
        "_litemiyu/models/add",
        json!({"provider": "fake", "model": "写不进🙅"}),
    );
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("改得回权限");
    assert_eq!(answer["error"]["code"], -32603, "{answer}");
    assert_eq!(answer["error"]["data"]["reason"], "internal");
    assert_eq!(home.config_text(), before, "写不进的照原样");
    assert_eq!(listing(&dir), files, "不留下半截的临时文件");
    talk.finish();
}

/// 有目录的一家（报得出自己的模型列表）：五项的继承值照目录；目录说不收温度的改不了温度；列出来的模型删不了，改它的资料不写
/// `added`。手动加的写上 `added = true`，和报上来的一起列（约定第六节，2026-12-04 帮手四十四；2026-12-05 起照主线 MM-1 的
/// `added`，终端同一条规矩）。
#[test]
fn a_provider_that_lists_its_models_inherits_from_the_catalog_and_also_lists_added_ones() {
    let server = served_listing(r#"{"data":[{"id":"m1"}]}"#, vec![]);
    let body = format!(
        r#"{{"fakevendor":{{"id":"fakevendor","name":"假供应商","api":"{}","npm":"@ai-sdk/openai-compatible","env":["FAKE_VENDOR_KEY"],"models":{{"m1":{{"id":"m1","name":"模型一","reasoning":true,"reasoning_options":[{{"type":"effort","values":["low","high"]}}],"temperature":false,"tool_call":true,"modalities":{{"input":["text","image"],"output":["text"]}},"limit":{{"context":128000,"output":8000}}}}}}}}}}"#,
        server.base_url
    );
    let (url, _) = serve_catalog(Box::leak(body.into_boxed_str()));
    let home = Home::new("models-catalog");
    home.write_config(&catalog_config(&url));
    let mut talk = Talk::start_with(&home, &UPDATE);
    talk.ok("_litemiyu/providers/catalog", json!({"refresh": true}));
    let added = talk.ok(
        "_litemiyu/providers/add",
        json!({"catalog": "fakevendor", "key": FAKE_KEY}),
    );
    assert_eq!(added["reported"], true, "{added}");
    let m1 = model(&added, "m1");
    assert_eq!(m1["custom"], false);
    assert_eq!(
        m1["window"],
        json!({"value": 128_000, "own": null, "inherited": 128_000, "source": "catalog",
               "sourceLabel": "目录"}),
        "{m1}"
    );
    assert_eq!(m1["inputs"]["inherited"], json!(["text", "image"]));
    assert_eq!(m1["temperature"]["supported"], false);
    let before = home.config_text();
    let changed = talk.ok(
        "_litemiyu/models/update",
        json!({"provider": "fakevendor", "model": "m1", "window": "200k", "effort": "high"}),
    );
    let m1 = model(&changed, "m1");
    assert_eq!(
        m1["window"],
        json!({"value": 200_000, "own": 200_000, "inherited": 128_000, "source": "catalog",
               "sourceLabel": "目录"}),
        "写了的压过目录，继承的照目录：{m1}"
    );
    assert_eq!(m1["effort"]["own"], "high");
    assert_eq!(m1["custom"], false, "改了也还是供应商列出来的");
    assert!(
        !home.config_text().contains("added"),
        "改报上来的模型不写 added：\n{}",
        home.config_text()
    );
    for (params, field) in [
        (json!({"effort": "ultra"}), "effort"),
        (json!({"temperature": 0.5}), "temperature"),
    ] {
        let mut all = json!({"provider": "fakevendor", "model": "m1"});
        for (k, v) in params.as_object().expect("是对象") {
            all[k.as_str()] = v.clone();
        }
        let answer = talk.call("_litemiyu/models/update", all);
        refused(&answer, field, "bad_value");
    }
    let answer = talk.call(
        "_litemiyu/models/update",
        json!({"provider": "fakevendor", "model": "m1", "temperature": 0.5}),
    );
    assert_eq!(answer["error"]["message"], "该模型不支持温度");
    let answer = talk.call(
        "_litemiyu/models/remove",
        json!({"provider": "fakevendor", "model": "m1"}),
    );
    refused(&answer, "model", "not_custom");
    assert_eq!(answer["error"]["message"], "只能删除手动添加的模型");
    talk.ok(
        "_litemiyu/models/update",
        json!({"provider": "fakevendor", "model": "m1", "window": null, "effort": null}),
    );
    assert_eq!(home.config_text(), before, "恢复以后和改之前一样");
    // 手动加一个：写进了配置，排在报上来的前面，带「手动添加」的标记。
    let shown = talk.ok(
        "_litemiyu/models/add",
        json!({"provider": "fakevendor", "model": NAME}),
    );
    let text = home.config_text();
    assert!(
        text.contains(&format!(
            "[providers.fakevendor.models.\"{NAME}\"]\ninputs = [\"text\"]\nadded = true\n"
        )),
        "{text}"
    );
    assert_eq!(model_ids(&shown), [NAME, "m1"], "{shown}");
    assert_eq!(model(&shown, NAME)["custom"], true);
    assert_eq!(model(&shown, NAME)["selectable"], true);
    assert_eq!(shown["reported"], true, "照旧报过列表");
    let answer = talk.call(
        "_litemiyu/models/add",
        json!({"provider": "fakevendor", "model": NAME}),
    );
    refused(&answer, "model", "id_taken");
    // 能设成默认的对话模型；不能看图的设不成看图的默认模型。
    let reference = format!("fakevendor/{NAME}");
    let set = talk.ok("_litemiyu/models/default", json!({"chat": reference}));
    assert_eq!(set["chat"], reference.as_str(), "{set}");
    let answer = talk.call("_litemiyu/models/default", json!({"vision": reference}));
    refused(&answer, "vision", "bad_value");
    // 删得掉，删了就不列。
    let gone = talk.ok(
        "_litemiyu/models/remove",
        json!({"provider": "fakevendor", "model": NAME}),
    );
    assert_eq!(model_ids(&gone), ["m1"], "{gone}");
    let text = home.config_text();
    assert!(
        !text.contains("added")
            && !text.contains(&format!("[providers.fakevendor.models.\"{NAME}\"]")),
        "整张表连标记一起删：\n{text}"
    );
    talk.finish();
}

/// 主线 MM-1 以后（2026-12-05 帮手七十八）：报得出列表的那一家只列标了 `added = true` 的手动加的模型。旧版应用加的（配置里有表、
/// 没有这个标记）不再列，`update` 认不得它；同名再加一次能加（不回 `id_taken`），写上标记、列出来，原来写着的照留；删掉
/// 时整张表连标记一起删（主线 MM-2 以后同名再加、没给 `inputs` 的不再写成只收文字）。
#[test]
fn an_old_entry_without_the_added_mark_is_hidden_and_can_be_added_again() {
    let home = Home::new("models-old");
    let old = "旧的😀";
    let before = format!(
        "{}\n[providers.fake.models.\"{old}\"]\nwindow = 64000\n",
        two_providers("http://127.0.0.1:9/v1")
    );
    home.write_config(&before);
    let lists = home.paths().model_cache().join("providers");
    std::fs::create_dir_all(&lists).expect("建得了缓存目录");
    std::fs::write(
        lists.join("fake.json"),
        r#"{"fetched":"2026-12-04T00:00:00.000Z","models":[{"id":"m1"}]}"#,
    )
    .expect("写得进列表");
    let mut talk = Talk::start(&home);
    let listed = talk.ok("_litemiyu/providers/list", json!({}));
    let fake = provider(&listed, "fake");
    assert_eq!(fake["reported"], true, "{fake}");
    assert_eq!(model_ids(fake), ["m1"], "没标的不列：{fake}");
    let answer = talk.call(
        "_litemiyu/models/update",
        json!({"provider": "fake", "model": old, "window": "32k"}),
    );
    refused(&answer, "model", "unknown_model");
    let again = talk.ok(
        "_litemiyu/models/add",
        json!({"provider": "fake", "model": old}),
    );
    assert_eq!(model_ids(&again), [old, "m1"], "{again}");
    let mine = model(&again, old);
    assert_eq!(mine["custom"], true, "{mine}");
    assert_eq!(mine["window"]["own"], 64_000, "原来写着的照留：{mine}");
    let text = home.config_text();
    assert!(
        text.ends_with(&format!(
            "[providers.fake.models.\"{old}\"]\nwindow = 64000\nadded = true\n"
        )),
        "{text}"
    );
    talk.ok(
        "_litemiyu/models/remove",
        json!({"provider": "fake", "model": old}),
    );
    assert!(!home.config_text().contains(old), "{}", home.config_text());
    talk.finish();
}

/// 主线 MM-2 以后（2026-12-05 帮手八十）：配置里已经有那张表时同名再加，输入类型只在请求给了 `inputs` 时写（同设置页窗里动过
/// 才写），没给的照留原来写的（图片那一项不丢）；`added` 照写。全新的名字没给 `inputs` 的照旧只收文字。
#[test]
fn adding_again_over_an_old_table_keeps_its_inputs_unless_inputs_are_given() {
    let home = Home::new("models-readd");
    let kept = "看图的🖼️";
    let given = "改成文字的📝";
    let before = format!(
        "{}\n[providers.fake.models.\"{kept}\"]\nwindow = 64000\ninputs = [\"text\", \"image\"]\n\n\
         [providers.fake.models.\"{given}\"]\ninputs = [\"text\", \"image\"]\n",
        two_providers("http://127.0.0.1:9/v1")
    );
    home.write_config(&before);
    let lists = home.paths().model_cache().join("providers");
    std::fs::create_dir_all(&lists).expect("建得了缓存目录");
    std::fs::write(
        lists.join("fake.json"),
        r#"{"fetched":"2026-12-04T00:00:00.000Z","models":[{"id":"m1"}]}"#,
    )
    .expect("写得进列表");
    let mut talk = Talk::start(&home);
    let listed = talk.ok("_litemiyu/providers/list", json!({}));
    assert_eq!(model_ids(provider(&listed, "fake")), ["m1"], "没标的不列");
    // 没给 inputs：图片那一项留着，补上 added，列得出来。
    let again = talk.ok(
        "_litemiyu/models/add",
        json!({"provider": "fake", "model": kept}),
    );
    let mine = model(&again, kept);
    assert_eq!(mine["custom"], true, "{mine}");
    assert_eq!(mine["inputs"]["own"], json!(["text", "image"]), "{mine}");
    assert_eq!(mine["images"], true, "{mine}");
    // 给了 inputs（和新加的窗开窗时一样只勾文字）：照给的写。
    let again = talk.ok(
        "_litemiyu/models/add",
        json!({"provider": "fake", "model": given, "inputs": ["text"]}),
    );
    assert_eq!(model(&again, given)["inputs"]["own"], json!(["text"]));
    // 手动加的排在报上来的前面（照名字的先后）。
    assert_eq!(model_ids(&again), [given, kept, "m1"], "{again}");
    // 全新的名字、没给 inputs：照旧只收文字。
    let fresh = talk.ok(
        "_litemiyu/models/add",
        json!({"provider": "fake", "model": "全新的🌱"}),
    );
    assert_eq!(model(&fresh, "全新的🌱")["inputs"]["own"], json!(["text"]));
    let text = home.config_text();
    assert!(
        text.contains(&format!(
            "[providers.fake.models.\"{kept}\"]\nwindow = 64000\ninputs = [\"text\", \"image\"]\nadded = true\n"
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "[providers.fake.models.\"{given}\"]\ninputs = [\"text\"]\nadded = true\n"
        )),
        "{text}"
    );
    assert!(
        text.ends_with("[providers.fake.models.\"全新的🌱\"]\ninputs = [\"text\"]\nadded = true\n"),
        "{text}"
    );
    talk.finish();
}
