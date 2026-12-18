//! 编辑预设（`_litemiyu/presets/tree`、`create`、`rename`、`delete`、`set`、`all`，帮手一百二十五）：照终端规矩的例子（PF-1 的
//! `settings/presets/rules/tests.rs` 那一组：名字的几种不合格、重名、改名改成原名、新建的底、改名和删除时默认预设跟着、自带的只能看、
//! 配置读不懂、五组开关各一和已经没有的、全开全关两个方向），经设置扩展那一层再过一遍，连回答的形状、给人看的话、写进配置的字。

use super::*;
use crate::compat::settings::presets::{FACTS, MEMORY};

/// 中文界面；一个 MCP 服务（全局关着）；默认预设「只读📖」只开 view、关掉 history，名单里写着一件已经没有的工具；另有一张全开的 web。
const MINE: &str = "[ui]\nlanguage = \"zh\"\n\n[features]\nmcp-files = false\n\n[mcp.files]\ncommand = [\"true\"]\n\n[sessions]\ndefault = \"只读📖\"\n\n[presets.\"只读📖\"]\nunlisted = \"off\"\n\n[presets.\"只读📖\".features]\nview = true\nhistory = false\nold_tool = true\n\n[presets.web]\nunlisted = \"on\"\n";

/// 照 [`MINE`] 起一个数据目录，另放一个技能 `notes`（中文名「记笔记」）。
fn mine(name: &str) -> Home {
    let home = Home::new(name);
    home.write_config(MINE);
    let skill = home.paths().skills().join("notes");
    std::fs::create_dir_all(&skill).expect("建得了目录");
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: notes\ndescription: Keeps notes.\nmetadata:\n  display_name_zh: 记笔记\n---\nbody\n",
    )
    .expect("写得进");
    home
}

/// `tree` 回答里编号是 `id` 的那一项。
fn feature<'a>(page: &'a Value, id: &str) -> &'a Value {
    let all = page["features"].as_array().expect("一张表");
    (all.iter().find(|f| f["id"] == id)).unwrap_or_else(|| panic!("没有 {id}：{page}"))
}

/// `tree` 回答里第 `group` 组。
fn group(page: &Value, group: u64) -> &Value {
    let all = page["groups"].as_array().expect("一张表");
    (all.iter().find(|g| g["group"] == group)).unwrap_or_else(|| panic!("没有第 {group} 组"))
}

/// 不收的回答：`-32602`，`data` 是 `{field, reason}`，话是 `said`。
fn refused_with(answer: &Value, field: &str, reason: &str, said: &str) {
    refused(answer, field, reason);
    assert_eq!(answer["error"]["message"], said, "{answer}");
}

#[test]
fn the_tree_reads_like_the_terminal_window() {
    let home = mine("presets-tree");
    let mut talk = Talk::start(&home);
    let page = talk.ok("_litemiyu/presets/tree", json!({"preset": "只读📖"}));
    assert_eq!(
        page["preset"],
        json!({"id": "只读📖", "name": "只读📖", "builtin": false, "default": true})
    );
    let groups: Vec<u64> = (page["groups"].as_array().expect("表").iter())
        .filter_map(|g| g["group"].as_u64())
        .collect();
    assert_eq!(groups, [0, 1, 2, 3, 4, 5], "五组，再加已经没有的");
    let tools = group(&page, 0);
    assert_eq!(
        (
            tools["title"].as_str(),
            tools["on"].as_u64(),
            tools["total"].as_u64()
        ),
        (Some("可用的工具"), Some(1), Some(9)),
        "unlisted 关着，只开 view"
    );
    assert_eq!(
        group(&page, 5)["title"],
        Value::Null,
        "已经没有的那一组不写组名"
    );
    // 主线 EG-1 起环境信息多一项「工具使用教学」（`env-tool-guide`），没写的照样开着（变基到 e161eab6，AD-114：7 → 8）。
    assert_eq!(group(&page, 3)["on"], 8, "环境信息没写的开着");
    let guide = feature(&page, "env-tool-guide");
    assert_eq!(
        (
            guide["label"].as_str(),
            guide["on"].as_bool(),
            guide["group"].as_u64()
        ),
        (Some("工具使用教学"), Some(true), Some(3))
    );
    let history = feature(&page, "history");
    assert_eq!(history["on"], false);
    assert!(
        !history["label"].as_str().unwrap_or("").is_empty() && history["label"] != "history",
        "工具写给人看的名字：{history}"
    );
    let files = feature(&page, "mcp-files");
    assert_eq!(
        (
            files["label"].as_str(),
            files["globalOff"].as_bool(),
            files["note"].as_str()
        ),
        (Some("files"), Some(true), Some("已在 MCP 页关闭"))
    );
    assert_eq!(files["warn"], false, "关着的暗色");
    assert_eq!(feature(&page, "skill-notes")["label"], "记笔记");
    assert_eq!(feature(&page, MEMORY)["label"], "记忆");
    let gone = feature(&page, "old_tool");
    assert_eq!(
        (
            gone["missing"].as_bool(),
            gone["group"].as_u64(),
            gone["note"].as_str()
        ),
        (Some(true), Some(5), Some("已不存在，Enter 移除"))
    );
    assert_eq!(gone["warn"], true);
    assert_eq!(
        page["words"],
        json!({"nameRow": "名称", "toggleAll": "全开/全关"})
    );
    // 自带的两个只能看：全部功能全开，无功能全关（环境、记忆也关）。
    let full = talk.ok("_litemiyu/presets/tree", json!({"preset": "full"}));
    assert_eq!(full["preset"]["name"], "全部功能");
    assert_eq!(full["preset"]["builtin"], true);
    let bare = talk.ok("_litemiyu/presets/tree", json!({"preset": "bare"}));
    let all_off = (bare["features"].as_array().expect("表").iter()).all(|f| f["on"] == false);
    assert!(all_off, "{bare}");
    let all_on = (full["features"].as_array().expect("表").iter()).all(|f| f["on"] == true);
    assert!(all_on, "{full}");
    let none = talk.call("_litemiyu/presets/tree", json!({"preset": "没有这个🙃"}));
    refused_with(&none, "preset", "unknown_preset", "没有预设「没有这个🙃」");
    // 没有 MCP 服务的：那一组写「还没有 MCP 服务」。
    home.write_config("[ui]\nlanguage = \"zh\"\n\n[presets.p]\nunlisted = \"on\"\n");
    let plain = talk.ok("_litemiyu/presets/tree", json!({"preset": "p"}));
    assert_eq!(group(&plain, 1)["empty"], "还没有 MCP 服务");
    talk.finish();
}

#[test]
fn names_are_refused_for_the_terminal_reasons() {
    let home = mine("presets-names");
    let mut talk = Talk::start(&home);
    let before = home.config_text();
    let ask = talk.ok("_litemiyu/presets/create", json!({}));
    assert_eq!(
        ask,
        json!({"created": false, "ask": {"title": "新建预设：名称"}})
    );
    let ask = talk.ok("_litemiyu/presets/create", json!({"base": "bare"}));
    assert_eq!(ask["ask"]["title"], "基于「无功能」新建：名称");
    let create =
        |talk: &mut Talk, name: &str| talk.call("_litemiyu/presets/create", json!({"name": name}));
    for empty in ["", "   "] {
        refused_with(
            &create(&mut talk, empty),
            "name",
            "name_empty",
            "请输入名称",
        );
    }
    for built_in in ["full", " bare "] {
        let said = "full 和 bare 是自带预设的名称";
        refused_with(&create(&mut talk, built_in), "name", "name_built_in", said);
    }
    let bad = "最多 32 个字符，不能有空格、句点，不能以 - 开头";
    let long = "长".repeat(33);
    for wrong in ["a b", "a.b", "-a", "ctl\u{7}", long.as_str()] {
        refused_with(&create(&mut talk, wrong), "name", "name_bad", bad);
    }
    refused_with(
        &create(&mut talk, " web "),
        "name",
        "name_taken",
        "已有同名预设",
    );
    let renamed = talk.call(
        "_litemiyu/presets/rename",
        json!({"preset": "只读📖", "name": "web"}),
    );
    refused_with(&renamed, "name", "name_taken", "已有同名预设");
    let base = talk.call(
        "_litemiyu/presets/create",
        json!({"name": "x", "base": "web"}),
    );
    refused(&base, "base", "bad_value");
    // 改名改成原来的名字（两头带空白也算）：不写，`renamed` 是假。
    let same = talk.ok(
        "_litemiyu/presets/rename",
        json!({"preset": "只读📖", "name": " 只读📖 "}),
    );
    assert_eq!(
        (same["renamed"].as_bool(), same["said"].is_null()),
        (Some(false), true)
    );
    assert_eq!(home.config_text(), before, "什么都没写");
    talk.finish();
}

#[test]
fn a_new_preset_is_all_on_unless_it_starts_from_no_features() {
    let home = mine("presets-new");
    let mut talk = Talk::start(&home);
    let made = talk.ok("_litemiyu/presets/create", json!({"name": " 笔记✍️ "}));
    assert_eq!(made["created"], true);
    assert_eq!(made["said"], "已新建「笔记✍️」");
    assert_eq!(
        made["preset"],
        json!({"id": "笔记✍️", "name": "笔记✍️", "builtin": false, "default": false})
    );
    let choices = made["setting"]["choices"].to_string();
    assert!(
        choices.contains("笔记✍️"),
        "默认预设那一项的选项跟着多一个：{choices}"
    );
    assert_eq!(made["setting"]["key"], "sessions.default");
    let text = home.config_text();
    assert!(
        text.contains("[presets.\"笔记✍️\"]\nunlisted = \"on\""),
        "{text}"
    );
    assert!(
        text.starts_with("[ui]\nlanguage = \"zh\""),
        "原有的字不动：{text}"
    );
    talk.ok(
        "_litemiyu/presets/create",
        json!({"name": "空的", "base": "bare"}),
    );
    let text = home.config_text();
    assert!(
        text.contains("[presets.\"空的\"]\nunlisted = \"off\""),
        "{text}"
    );
    let empty = talk.ok("_litemiyu/presets/tree", json!({"preset": "空的"}));
    assert_eq!(group(&empty, 0)["on"], 0, "以无功能为底的工具全关");
    talk.ok(
        "_litemiyu/presets/create",
        json!({"name": "满的", "base": "full"}),
    );
    assert!(
        home.config_text()
            .contains("[presets.\"满的\"]\nunlisted = \"on\"")
    );
    talk.finish();
}

#[test]
fn renaming_moves_every_item_and_the_default_follows() {
    let home = mine("presets-rename");
    let mut talk = Talk::start(&home);
    let ask = talk.ok("_litemiyu/presets/rename", json!({"preset": "只读📖"}));
    assert_eq!(
        ask,
        json!({"renamed": false, "ask": {"title": "名称", "value": "只读📖"}})
    );
    let done = talk.ok(
        "_litemiyu/presets/rename",
        json!({"preset": "只读📖", "name": "只看👀"}),
    );
    assert_eq!(
        (done["renamed"].as_bool(), done["said"].as_str()),
        (Some(true), Some("已保存"))
    );
    assert_eq!(done["preset"]["id"], "只看👀");
    assert_eq!(done["preset"]["default"], true, "默认预设跟着改");
    assert_eq!(done["setting"]["value"], "只看👀");
    let text = home.config_text();
    assert!(!text.contains("只读📖"), "{text}");
    assert!(text.contains("default = \"只看👀\""), "{text}");
    assert!(
        text.contains("view = true") && text.contains("history = false"),
        "{text}"
    );
    for built_in in ["full", "bare"] {
        let one = talk.call("_litemiyu/presets/rename", json!({"preset": built_in}));
        refused_with(&one, "preset", "built_in", "无法编辑内置预设。");
    }
    let none = talk.call(
        "_litemiyu/presets/rename",
        json!({"preset": "只读📖", "name": "x"}),
    );
    refused_with(&none, "preset", "unknown_preset", "没有预设「只读📖」");
    talk.finish();
}

#[test]
fn deleting_asks_first_and_the_default_goes_back_to_all_features() {
    let home = mine("presets-delete");
    let mut talk = Talk::start(&home);
    let before = home.config_text();
    let ask = talk.ok("_litemiyu/presets/delete", json!({"preset": "只读📖"}));
    assert_eq!(
        ask,
        json!({"deleted": false, "ask": {"title": "删除「只读📖」？",
            "text": "已开始的会话不受影响", "choices": ["删除", "取消"]}})
    );
    assert_eq!(home.config_text(), before, "问的时候什么都不写");
    for built_in in ["full", "bare"] {
        let one = talk.call("_litemiyu/presets/delete", json!({"preset": built_in}));
        refused_with(&one, "preset", "built_in", "无法删除内置预设。");
    }
    let how = talk.call(
        "_litemiyu/presets/delete",
        json!({"preset": "web", "how": "later"}),
    );
    refused(&how, "how", "bad_value");
    let done = talk.ok(
        "_litemiyu/presets/delete",
        json!({"preset": "只读📖", "how": "now"}),
    );
    assert_eq!(
        (done["deleted"].as_bool(), done["said"].as_str()),
        (Some(true), Some("已删除「只读📖」"))
    );
    let text = home.config_text();
    assert!(
        !text.contains("只读📖") && !text.contains("[sessions]\ndefault"),
        "{text}"
    );
    assert!(text.contains("[presets.web]"), "别的不动：{text}");
    assert_eq!(
        done["setting"]["isDefault"], true,
        "默认预设回到全部功能：{}",
        done["setting"]
    );
    let listed = talk.ok("_litemiyu/presets/tree", json!({"preset": "web"}));
    assert_eq!(listed["preset"]["default"], false);
    let again = talk.call(
        "_litemiyu/presets/delete",
        json!({"preset": "只读📖", "how": "now"}),
    );
    refused_with(&again, "preset", "unknown_preset", "没有预设「只读📖」");
    talk.finish();
}

#[test]
fn one_switch_per_group_writes_what_the_terminal_writes() {
    let home = mine("presets-set");
    let mut talk = Talk::start(&home);
    let set = |talk: &mut Talk, id: &str, on: bool| {
        talk.ok(
            "_litemiyu/presets/set",
            json!({"preset": "只读📖", "feature": id, "on": on}),
        )
    };
    let page = set(&mut talk, "history", true);
    assert_eq!(
        (page["changed"].as_bool(), page["said"].as_str()),
        (Some(true), Some("已保存"))
    );
    assert_eq!(feature(&page, "history")["on"], true);
    assert!(home.config_text().contains("history = true"));
    let before = home.config_text();
    let same = set(&mut talk, "history", true);
    assert_eq!(
        (same["changed"].as_bool(), same["said"].is_null()),
        (Some(false), true)
    );
    assert_eq!(home.config_text(), before, "本来就开着的不写");
    set(&mut talk, "mcp-files", true);
    assert!(home.config_text().contains("mcp-files = true"));
    // 名单外的照 unlisted 关着：技能开了写 true。
    set(&mut talk, "skill-notes", true);
    let text = home.config_text();
    assert!(text.contains("skill-notes = true"), "{text}");
    // 环境信息、记忆只存关掉的：关写 false，再开去掉那一行。
    set(&mut talk, FACTS[0], false);
    assert!(
        home.config_text()
            .contains(&format!("{} = false", FACTS[0]))
    );
    set(&mut talk, FACTS[0], true);
    assert!(!home.config_text().contains(&format!("{} = ", FACTS[0])));
    set(&mut talk, MEMORY, false);
    assert!(home.config_text().contains(&format!("{MEMORY} = false")));
    // 已经没有的：从名单里去掉（`on` 不看）。
    let gone = set(&mut talk, "old_tool", false);
    assert!(!home.config_text().contains("old_tool"));
    assert!(
        gone["groups"].to_string().find("\"group\":5").is_none(),
        "那一组没了"
    );
    let unknown = talk.call(
        "_litemiyu/presets/set",
        json!({"preset": "只读📖", "feature": "nope", "on": true}),
    );
    refused(&unknown, "feature", "bad_value");
    let built_in = talk.call(
        "_litemiyu/presets/set",
        json!({"preset": "full", "feature": "history", "on": false}),
    );
    refused_with(&built_in, "preset", "built_in", "无法编辑内置预设。");
    let no_on = talk.call(
        "_litemiyu/presets/set",
        json!({"preset": "只读📖", "feature": "history"}),
    );
    refused(&no_on, "on", "bad_value");
    talk.finish();
}

#[test]
fn all_on_unless_everything_is_already_on() {
    let home = mine("presets-all");
    let mut talk = Talk::start(&home);
    let on = talk.ok("_litemiyu/presets/all", json!({"preset": "只读📖"}));
    assert_eq!(
        (on["changed"].as_bool(), on["said"].as_str()),
        (Some(true), Some("已保存"))
    );
    let present = |page: &Value| -> Vec<bool> {
        (page["features"].as_array().expect("表").iter())
            .filter(|f| f["missing"] == false)
            .map(|f| f["on"] == true)
            .collect()
    };
    assert!(present(&on).iter().all(|&o| o), "{on}");
    let text = home.config_text();
    assert!(
        text.contains("unlisted = \"on\"") && text.contains("old_tool = true"),
        "{text}"
    );
    let off = talk.ok("_litemiyu/presets/all", json!({"preset": "只读📖"}));
    assert!(present(&off).iter().all(|&o| !o), "{off}");
    let text = home.config_text();
    assert!(
        text.contains("unlisted = \"off\"") && text.contains(&format!("{} = false", FACTS[0])),
        "{text}"
    );
    let built_in = talk.call("_litemiyu/presets/all", json!({"preset": "bare"}));
    refused_with(&built_in, "preset", "built_in", "无法编辑内置预设。");
    talk.finish();
}

#[test]
fn a_broken_config_refuses_every_edit_with_the_line_and_column() {
    let home = Home::new("presets-broken");
    home.write_config("[ui]\nlanguage = \"zh\"\n[presets\n");
    let mut talk = Talk::start(&home);
    // 读不懂的配置认不出语言：照程序起来时认的中文。
    talk.language = "zh";
    let calls = [
        ("tree", json!({"preset": "full"})),
        ("create", json!({})),
        ("create", json!({"name": "x"})),
        ("rename", json!({"preset": "x"})),
        ("delete", json!({"preset": "x"})),
        ("set", json!({"preset": "x", "feature": "view", "on": true})),
        ("all", json!({"preset": "x"})),
    ];
    for (method, params) in calls {
        let answer = talk.call(&format!("_litemiyu/presets/{method}"), params);
        refused(&answer, "config", "config_broken");
        let said = answer["error"]["message"].as_str().unwrap_or("");
        assert!(said.contains("第 3 行"), "{method}：{answer}");
    }
    assert_eq!(home.config_text(), "[ui]\nlanguage = \"zh\"\n[presets\n");
    talk.finish();
}

#[test]
fn english_words_and_what_was_touched() {
    let home = Home::new("presets-en");
    home.write_config("[presets.web]\nunlisted = \"on\"\n");
    let en = crate::settings::texts::Texts::load("en").expect("编进程序的字");
    let mut talk = Talk::start(&home);
    let taken = talk.call("_litemiyu/presets/create", json!({"name": "web"}));
    refused_with(&taken, "name", "name_taken", &en.presets.name_taken);
    let none = talk.call("_litemiyu/presets/tree", json!({"preset": "gone"}));
    refused_with(&none, "preset", "unknown_preset", "No preset gone");
    let page = talk.ok("_litemiyu/presets/tree", json!({"preset": "web"}));
    assert_eq!(group(&page, 0)["title"], en.presets.groups[0].as_str());
    // 写成了配置的才交回动到的名字：改名是新旧两个，问的、没改的、出错的是空的。
    let touched = |name: &str, params: Value| {
        let remote = talk.remote();
        let answer = wire::answer(&remote, name, &params, &Cancel::new());
        wire::touched(name, &params, &answer)
    };
    assert_eq!(
        touched("presets/rename", json!({"preset": "web", "name": "网页🌐"})),
        ["web", "网页🌐"]
    );
    assert!(
        touched("presets/delete", json!({"preset": "网页🌐"})).is_empty(),
        "只问"
    );
    assert!(
        touched("presets/create", json!({"name": "网页🌐"})).is_empty(),
        "重名"
    );
    assert_eq!(touched("presets/create", json!({"name": "新"})), ["新"]);
    let same = json!({"preset": "新", "feature": "view", "on": true});
    assert!(touched("presets/set", same).is_empty(), "本来就开着");
    assert_eq!(touched("presets/all", json!({"preset": "新"})), ["新"]);
    assert_eq!(
        touched("presets/delete", json!({"preset": "新", "how": "now"})),
        ["新"]
    );
    assert!(touched("settings/list", json!({})).is_empty());
    talk.finish();
}
