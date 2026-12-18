//! 随程序装的工具的列表和开关（`_litemiyu/tools/list`、`tools/set`，AD-107）：列的是应用经 `LITEMIYU_BUNDLED_TOOLS` 指的目录里
//! 有的几件；开关照终端工具页写 `features.<名字>`、旧的 `features.skill-<名字>` 一起去掉（配置里原有的别的字一个不变）；没设
//! 目录的一件都没有；没有这一件的回 `unknown_tool`。名字带中文和表情。

use super::*;

/// 放一件工具：`dir/<name>`，有执行位。
fn put_tool(dir: &std::path::Path, name: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir).expect("建得了目录");
    let file = dir.join(name);
    std::fs::write(&file, "#!/bin/sh\necho 工具🔧\n").expect("写得进");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).expect("改得了");
}

fn named<'a>(listed: &'a Value, name: &str) -> &'a Value {
    let all = listed["tools"].as_array().expect("一张表");
    all.iter()
        .find(|t| t["name"] == name)
        .unwrap_or_else(|| panic!("没有 {name}：{listed}"))
}

#[test]
fn tools_list_the_app_directory_and_switches_write_only_their_own_lines() {
    let home = Home::new("tools");
    let config = "# 我的配置📝\n[ui]\nlanguage = \"zh\"   # 中文界面\n\n[features]\nskill-web = false\n\"mcp-浏览器🌐\" = false\n";
    home.write_config(config);
    // 没设目录：一件都没有。
    let mut talk = Talk::start(&home);
    assert_eq!(
        talk.ok("_litemiyu/tools/list", json!({})),
        json!({"tools": []})
    );
    let dir = home.0.join("随应用带的工具😀");
    put_tool(&dir, "web");
    put_tool(&dir, "翻译🌍");
    let dir_text = dir.to_str().expect("是字");
    let mut talk = Talk::start_with(&home, &[("LITEMIYU_BUNDLED_TOOLS", dir_text)]);
    let listed = talk.ok("_litemiyu/tools/list", json!({}));
    assert_eq!(
        listed["tools"].as_array().map(Vec::len),
        Some(2),
        "两件都列：{listed}"
    );
    let web = named(&listed, "web");
    assert_eq!(
        (web["shown"].as_str(), web["summary"].as_str()),
        (Some("联网"), Some("搜索网页、读取网页")),
        "web 照设置界面的名字、说明"
    );
    assert_eq!(web["on"], false, "没写 features.web 的照旧的 skill-web");
    let other = named(&listed, "翻译🌍");
    assert_eq!(
        (
            other["shown"].as_str(),
            other["summary"].as_str(),
            other["on"].as_bool()
        ),
        (Some("翻译🌍"), Some(""), Some(true))
    );
    // 打开 web：写 features.web，旧的 skill-web 去掉，别的字一个不变。
    let on = talk.ok("_litemiyu/tools/set", json!({"name": "web", "on": true}));
    assert_eq!(
        (on["tool"]["name"].as_str(), on["tool"]["on"].as_bool()),
        (Some("web"), Some(true))
    );
    let after = home.config_text();
    let added: Vec<&str> = after
        .lines()
        .filter(|l| !config.lines().any(|o| o == *l))
        .collect();
    let gone: Vec<&str> = config
        .lines()
        .filter(|l| !after.lines().any(|a| a == *l))
        .collect();
    assert_eq!(
        (added, gone),
        (vec!["web = true"], vec!["skill-web = false"]),
        "{after}"
    );
    // 关掉：只改这一行。
    let off = talk.ok("_litemiyu/tools/set", json!({"name": "web", "on": false}));
    assert_eq!(off["tool"]["on"], false);
    assert!(home.config_text().contains("web = false\n"));
    assert!(!home.config_text().contains("skill-web"));
    assert_eq!(
        named(&talk.ok("_litemiyu/tools/list", json!({})), "web")["on"],
        false
    );
    let other = talk.ok(
        "_litemiyu/tools/set",
        json!({"name": "翻译🌍", "on": false}),
    );
    assert_eq!(other["tool"]["on"], false);
    assert!(
        home.config_text().contains("\"翻译🌍\" = false"),
        "{}",
        home.config_text()
    );
    // 没有这一件、参数不对：配置不动。
    let before = home.config_text();
    let none = talk.call(
        "_litemiyu/tools/set",
        json!({"name": "没有的工具🙈", "on": false}),
    );
    refused(&none, "name", "unknown_tool");
    assert_eq!(none["error"]["message"], "没有这件工具");
    refused(
        &talk.call("_litemiyu/tools/set", json!({"name": "web"})),
        "on",
        "bad_value",
    );
    refused(
        &talk.call("_litemiyu/tools/set", json!({"on": true})),
        "name",
        "bad_value",
    );
    assert_eq!(home.config_text(), before);
    talk.finish();
}

/// 预设页里随程序装的那几项（第 0 组，AD-109）：工具页关掉的（`features.<名字> = false`，没写的照旧的 `features.skill-<名字>`）
/// 标 `globalOff`，注写「已在工具页关闭」（英文「off on the Tools page」），预设里开着的标 `warn`；开着的、内置工具没有注。
/// 名字带中文和表情。
#[test]
fn a_bundled_tool_switched_off_says_so_on_the_presets_page() {
    let home = Home::new("tools-presets");
    let dir = home.0.join("随应用带的工具😀");
    put_tool(&dir, "web");
    put_tool(&dir, "翻译🌍");
    let dir_text = dir.to_str().expect("是字");
    let item = |page: &Value, id: &str| -> Value {
        let all = page["features"].as_array().expect("一张表");
        (all.iter().find(|f| f["id"] == id))
            .unwrap_or_else(|| panic!("没有 {id}：{page}"))
            .clone()
    };
    let look = |f: &Value| {
        (
            f["group"].as_u64(),
            f["globalOff"].as_bool(),
            f["note"].as_str().map(str::to_owned),
            f["warn"].as_bool(),
        )
    };
    home.write_config("[ui]\nlanguage = \"zh\"\n\n[features]\nweb = false\n");
    let mut talk = Talk::start_with(&home, &[("LITEMIYU_BUNDLED_TOOLS", dir_text)]);
    let full = talk.ok("_litemiyu/presets/tree", json!({"preset": "full"}));
    assert_eq!(
        look(&item(&full, "web")),
        (
            Some(0),
            Some(true),
            Some("已在工具页关闭".to_owned()),
            Some(true)
        ),
        "工具页关掉的、预设里开着的：{full}"
    );
    assert_eq!(
        look(&item(&full, "翻译🌍")),
        (Some(0), Some(false), None, Some(false)),
        "开着的没有注"
    );
    assert_eq!(
        look(&item(&full, "view")),
        (Some(0), Some(false), None, Some(false)),
        "内置工具没有注"
    );
    let bare = talk.ok("_litemiyu/presets/tree", json!({"preset": "bare"}));
    assert_eq!(
        look(&item(&bare, "web")),
        (
            Some(0),
            Some(true),
            Some("已在工具页关闭".to_owned()),
            Some(false)
        ),
        "预设里也关着的只是暗色"
    );
    // 没写 features.web 的照旧的 skill-web；写了的以它为准。
    home.write_config(
        "[ui]\nlanguage = \"zh\"\n\n[features]\nskill-web = false\n\"翻译🌍\" = false\n",
    );
    let full = talk.ok("_litemiyu/presets/tree", json!({"preset": "full"}));
    assert_eq!(item(&full, "web")["note"], "已在工具页关闭");
    assert_eq!(item(&full, "翻译🌍")["note"], "已在工具页关闭");
    home.write_config("[ui]\nlanguage = \"zh\"\n\n[features]\nskill-web = false\nweb = true\n");
    let full = talk.ok("_litemiyu/presets/tree", json!({"preset": "full"}));
    assert_eq!(look(&item(&full, "web")).1, Some(false), "{full}");
    // 英文。
    home.write_config("[ui]\nlanguage = \"en\"\n\n[features]\nweb = false\n");
    let full = talk.ok("_litemiyu/presets/tree", json!({"preset": "full"}));
    assert_eq!(item(&full, "web")["note"], "off on the Tools page");
    talk.finish();
}
