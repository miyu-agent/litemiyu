//! 技能的列表和开关（`_litemiyu/skills/list`、`skills/set`，帮手七十二）：三种来处、照语言挑的名字和说明、开关写进配置里
//! `features.skill-<名字>`（配置里原有的别的字一个不变）、名字带中文和表情、没有这个技能的回 `unknown_skill`。

use super::*;

/// 放一个技能：`dir` 下 `<name>/SKILL.md`。
fn put_skill(dir: &std::path::Path, name: &str, head: &str) {
    let at = dir.join(name);
    std::fs::create_dir_all(&at).expect("建得了目录");
    std::fs::write(
        at.join("SKILL.md"),
        format!("---\nname: {name}\n{head}---\n\n正文📖\n"),
    )
    .expect("写得进");
}

fn named<'a>(listed: &'a Value, name: &str) -> &'a Value {
    let all = listed["skills"].as_array().expect("一张表");
    all.iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("没有 {name}：{listed}"))
}

#[test]
fn skills_list_sources_and_switches_write_only_their_own_line() {
    let home = Home::new("skills");
    let config = "# 我的配置📝\n[ui]\nlanguage = \"zh\"   # 中文界面\n\n[features]\n\"mcp-浏览器🌐\" = false\n";
    home.write_config(config);
    let paths = home.paths();
    lm2_core::skills::write_shipped(&paths).expect("写得进自带的");
    put_skill(
        &paths.skills(),
        "commit-message",
        "description: \"Write a commit message.\"\nmetadata:\n  display_name: Commit message\n  display_name_zh: 提交说明✍️\n  summary: Write it\n  summary_zh: 给暂存的改动写提交说明🙂\n",
    );
    // 随应用带的（应用装进自带的目录 `cache/skills` 的 `linux-setup`、`web`，`source` 是 `bundled`）：核心只在 Android 上认那里
    // 程序不自带的文件夹（主线 WS-2b 以后，`lm2_core::skills::find`；2026-12-08 帮手一百三十二），本机的单元测试走不到，由
    // `lm2-core` 的 `on_android_the_skills_the_app_puts_in_the_cache_are_listed` 和模拟器上的走查守着。主线 WS-2 起程序只带
    // `skill-creator`（`builtin`）。
    put_skill(
        &paths.skills(),
        "plain",
        "description: \"Browse the web 🌐.\"\n",
    );
    put_skill(&paths.skills(), "坏的", "description: x\n");
    let mut talk = Talk::start(&home);
    let listed = talk.ok("_litemiyu/skills/list", json!({}));
    let mine = named(&listed, "commit-message");
    assert_eq!(
        (mine["shown"].as_str(), mine["summary"].as_str()),
        (Some("提交说明✍️"), Some("给暂存的改动写提交说明🙂"))
    );
    assert_eq!(
        (mine["source"].as_str(), mine["on"].as_bool()),
        (Some("user"), Some(true))
    );
    assert_eq!(named(&listed, "skill-creator")["source"], "builtin");
    let plain = named(&listed, "plain");
    assert_eq!(
        (plain["shown"].as_str(), plain["summary"].as_str()),
        (Some("plain"), Some("Browse the web 🌐.")),
        "没写显示名、一句说明的照名字、给 AI 的说明"
    );
    assert_eq!(
        listed["skills"].as_array().map(Vec::len),
        Some(3),
        "程序只自带 skill-creator（主线 WS-2）：{listed}"
    );
    assert_eq!(
        listed["broken"].as_array().map(Vec::len),
        Some(1),
        "名字不合规矩的读不成：{listed}"
    );
    // 关掉：配置里只多一行开关，原有的字（注释、别的开关）一个不变。
    let off = talk.ok(
        "_litemiyu/skills/set",
        json!({"name": "commit-message", "on": false}),
    );
    assert_eq!(
        (off["skill"]["name"].as_str(), off["skill"]["on"].as_bool()),
        (Some("commit-message"), Some(false))
    );
    let after = home.config_text();
    let added: Vec<&str> = after
        .lines()
        .filter(|l| !config.lines().any(|o| o == *l))
        .collect();
    assert_eq!(
        added,
        ["skill-commit-message = false"],
        "只多这一行：{after}"
    );
    assert!(
        config.lines().all(|l| after.lines().any(|a| a == l)),
        "原有的一行都在：{after}"
    );
    assert_eq!(
        named(
            &talk.ok("_litemiyu/skills/list", json!({})),
            "commit-message"
        )["on"],
        false
    );
    // 再打开：同终端写 true。
    let on = talk.ok(
        "_litemiyu/skills/set",
        json!({"name": "commit-message", "on": true}),
    );
    assert_eq!(on["skill"]["on"], true);
    assert!(home.config_text().contains("skill-commit-message = true"));
    // 没有这个技能、参数不对。
    let none = talk.call(
        "_litemiyu/skills/set",
        json!({"name": "没有的技能🙈", "on": false}),
    );
    refused(&none, "name", "unknown_skill");
    assert_eq!(none["error"]["message"], "没有这个技能");
    refused(
        &talk.call("_litemiyu/skills/set", json!({"name": "commit-message"})),
        "on",
        "bad_value",
    );
    assert!(!home.config_text().contains("没有的技能"));
    talk.finish();
}
