//! 编辑预设的规矩（PF-1）：不起界面，只用配置服务读出的快照、界面的字表，照八条规矩各举例子（名字、新建的底、改名、删除和默认
//! 预设、五组开关、全开全关、配置读不懂、自带的只能看）。ACP 那头调同一份函数，这组例子它也要过。

use std::collections::BTreeMap;

use lm2_core::setup::Paths;

use super::{
    Why, created, deleted, editable, known, name_problem, pin, renamed, toggled, toggled_all, tree,
    usable,
};
use crate::compat::config::Value;
use crate::compat::presets::{DEFAULT, Listed, Pin};
use crate::compat::settings::presets::{FACTS, MEMORY, OLD_MEMORY, feature_key, on, unlisted_key};
use crate::compat::settings::{Edit, Settings as Service, Snapshot};
use crate::settings::presets::{FACTS as FACTS_GROUP, MEMORY as MEMORY_GROUP, MISSING, listed};
use crate::settings::texts::Texts;

/// 临时的数据目录（配置写成 `text`），用完删掉。
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str, text: &str) -> Scratch {
        let dir = crate::settings::test_root()
            .join(format!("litemiyu-rules-{}-{name}", std::process::id()));
        let paths = Paths::under(&dir);
        std::fs::create_dir_all(&paths.config).unwrap();
        std::fs::write(paths.config_file(), text).unwrap();
        Scratch(dir)
    }

    fn paths(&self) -> Paths {
        Paths::under(&self.0)
    }

    fn service(&self) -> Service {
        Service::new(self.paths(), |_| None)
    }

    fn snapshot(&self) -> Snapshot {
        self.service().read().expect("读得了")
    }

    /// 改了以后的样子（只在内存里算，照设置界面存之前的那一步）。
    fn preview(&self, edits: &[Edit]) -> Snapshot {
        let service = self.service();
        let now = service.read().expect("读得了");
        service.preview(&now, edits, &[]).expect("收")
    }

    /// 改了以后配置的字。
    fn after(&self, edits: &[Edit]) -> String {
        self.preview(edits).text
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if std::fs::remove_dir_all(&self.0).is_err() {}
    }
}

fn presets_of(snapshot: &Snapshot) -> Listed {
    listed(&snapshot.resolved.values())
}

fn zh() -> Texts {
    Texts::load("zh").expect("编进程序的字")
}

/// 默认预设是「只读📖」：只开 view、关掉 history，名单里写着一件已经没有的工具；另有一张全开的 web。
const MINE: &str = "[sessions]\ndefault = \"只读📖\"\n\n[presets.\"只读📖\"]\nunlisted = \"off\"\n\n[presets.\"只读📖\".features]\nview = true\nhistory = false\nold_tool = true\n\n[presets.web]\nunlisted = \"on\"\n";

#[test]
fn names_are_refused_for_the_same_reasons_and_with_the_same_words() {
    let scratch = Scratch::new("names", MINE);
    let listed = presets_of(&scratch.snapshot());
    let texts = zh();
    let said = |why: Option<Why>| why.and_then(|why| why.said(&texts));
    assert_eq!(
        said(name_problem(&listed, "", None)).as_deref(),
        Some("请输入名称")
    );
    for built_in in ["full", "bare"] {
        assert_eq!(
            name_problem(&listed, built_in, None),
            Some(Why::NameBuiltIn)
        );
    }
    let bad = "最多 32 个字符，不能有空格、句点，不能以 - 开头";
    let long = "长".repeat(33);
    for wrong in ["a b", "a.b", "-a", "tab\tin", "ctl\u{7}", long.as_str()] {
        assert_eq!(
            name_problem(&listed, wrong, None),
            Some(Why::NameBad),
            "{wrong:?}"
        );
    }
    assert_eq!(said(Some(Why::NameBad)).as_deref(), Some(bad));
    assert_eq!(
        name_problem(&listed, &"长".repeat(32), None),
        None,
        "32 个字刚好"
    );
    assert_eq!(
        name_problem(&listed, "笔记✍️", None),
        None,
        "中文、表情都行"
    );
    assert_eq!(
        said(name_problem(&listed, "web", None)).as_deref(),
        Some("已有同名预设")
    );
    // 改名时和原来的名字一样不算重名，和别的一样的照样算。
    assert_eq!(name_problem(&listed, "web", Some("web")), None);
    assert_eq!(
        name_problem(&listed, "web", Some("只读📖")),
        Some(Why::NameTaken)
    );
    // 新建、改名先去掉两头的空白再查。
    assert_eq!(created(&listed, "  \t ", None), Err(Why::NameEmpty));
    assert_eq!(renamed(&listed, "web", " full "), Err(Why::NameBuiltIn));
    assert!(
        [
            Why::NameEmpty,
            Why::NameBuiltIn,
            Why::NameBad,
            Why::NameTaken
        ]
        .iter()
        .all(|w| w.is_name())
    );
    assert!(
        ![
            Why::BuiltInFixed,
            Why::BuiltInEdit,
            Why::Unknown,
            Why::Broken(1, 1)
        ]
        .iter()
        .any(|w| w.is_name())
    );
}

#[test]
fn a_new_preset_is_all_on_unless_it_starts_from_no_features() {
    let scratch = Scratch::new("new", MINE);
    let listed = presets_of(&scratch.snapshot());
    for (base, unlisted) in [(None, "on"), (Some("full"), "on"), (Some("bare"), "off")] {
        let (name, edits) = created(&listed, "  笔记✍️ ", base).expect("收");
        assert_eq!(name, "笔记✍️");
        // CT-3（2026-12-14 项目主人定）：设置页不给 shell 的开关，新建的明着写开着。
        assert_eq!(
            edits,
            [
                Edit::Set(unlisted_key("笔记✍️"), Value::Text(unlisted.into())),
                Edit::Set(feature_key("笔记✍️", "shell"), Value::Bool(true))
            ],
            "{base:?}"
        );
        let text = scratch.after(&edits);
        assert!(text.starts_with(MINE), "原来的字不动：{text}");
        assert!(
            text.contains(&format!(
                "[presets.\"笔记✍️\"]\nunlisted = \"{unlisted}\"\n"
            )),
            "{text}"
        );
    }
}

#[test]
fn renaming_moves_every_item_and_the_default_follows() {
    let scratch = Scratch::new("rename", MINE);
    let listed = presets_of(&scratch.snapshot());
    let (name, edits) = renamed(&listed, "只读📖", " 只看🔍 ").expect("收");
    assert_eq!(name, "只看🔍");
    assert!(edits.contains(&Edit::Set(DEFAULT.into(), Value::Text("只看🔍".into()))));
    let text = scratch.after(&edits);
    let now = presets_of(&scratch.preview(&edits));
    assert_eq!(now.default, "只看🔍", "{text}");
    let moved = now
        .custom
        .iter()
        .find(|p| p.name == "只看🔍")
        .expect("挪过去了");
    let was = listed.custom.iter().find(|p| p.name == "只读📖").unwrap();
    assert_eq!(
        (moved.unlisted, &moved.features),
        (was.unlisted, &was.features)
    );
    assert!(!now.has("只读📖"), "原来的名字没了：{text}");
    // 不是默认预设的，默认预设那一项不碰。
    let (_, edits) = renamed(&listed, "web", "web2").expect("收");
    assert!(edits.iter().all(|edit| edit.key() != DEFAULT));
    // 和原来一样：什么都不用做；自带的、没有的不能改。
    assert_eq!(
        renamed(&listed, "web", " web "),
        Ok(("web".to_string(), Vec::new()))
    );
    assert_eq!(renamed(&listed, "full", "x"), Err(Why::BuiltInEdit));
    assert_eq!(renamed(&listed, "没有", "x"), Err(Why::Unknown));
    assert_eq!(
        renamed(&listed, "web", "只读📖"),
        Err(Why::NameTaken),
        "名字先查"
    );
}

#[test]
fn deleting_the_default_preset_takes_the_default_with_it() {
    let scratch = Scratch::new("delete", MINE);
    let listed = presets_of(&scratch.snapshot());
    let texts = zh();
    for built_in in ["full", "bare"] {
        let why = deleted(&listed, built_in).unwrap_err();
        assert_eq!(why.said(&texts).as_deref(), Some("无法删除内置预设。"));
    }
    assert_eq!(deleted(&listed, "没有"), Err(Why::Unknown));
    assert_eq!(Why::Unknown.said(&texts), None, "终端不说话");
    let edits = deleted(&listed, "只读📖").expect("收");
    let text = scratch.after(&edits);
    assert!(
        !text.contains("只读📖") && !text.contains("default"),
        "{text}"
    );
    assert!(text.contains("[presets.web]"), "别的留着：{text}");
    // 不是默认预设的：默认预设留着。
    let text = scratch.after(&deleted(&listed, "web").expect("收"));
    assert!(
        text.contains("default = \"只读📖\"") && !text.contains("[presets.web]"),
        "{text}"
    );
}

#[test]
fn built_in_presets_can_only_be_viewed() {
    let scratch = Scratch::new("built-in", MINE);
    let listed = presets_of(&scratch.snapshot());
    let texts = zh();
    assert_eq!(
        editable(&listed, "bare")
            .unwrap_err()
            .said(&texts)
            .as_deref(),
        Some("无法编辑内置预设。")
    );
    assert_eq!(editable(&listed, "没有"), Err(Why::Unknown));
    assert_eq!(editable(&listed, "web").map(|p| p.unlisted), Ok(true));
    assert_eq!(pin(&listed, "full", false), None, "自带的不能开来编辑");
    let full = pin(&listed, "full", true).expect("只看");
    assert!(full.unlisted && full.features.is_empty());
    let bare = pin(&listed, "bare", true).expect("只看");
    assert!(!bare.unlisted);
    assert!(
        FACTS.iter().chain([&MEMORY]).all(|key| !on(&bare, key)),
        "环境、记忆也关"
    );
    assert_eq!(pin(&listed, "web", true), pin(&listed, "web", false));
}

#[test]
fn a_broken_config_refuses_everything_with_the_line_and_column() {
    let scratch = Scratch::new("broken", "[presets.web]\nunlisted = \"on\"\n[broken\n");
    let snapshot = scratch.snapshot();
    let why = usable(&snapshot).unwrap_err();
    let Why::Broken(line, column) = why else {
        panic!("{why:?}");
    };
    assert_eq!(snapshot.broken, Some((line, column)));
    assert_eq!(
        why.said(&zh()),
        Some(format!(
            "config.toml 第 {line} 行第 {column} 列有语法错误：请手动修正后重新打开"
        ))
    );
    assert_eq!(why.code(), "config_broken");
    assert_eq!(usable(&Scratch::new("fine", MINE).snapshot()), Ok(()));
}

/// 「只读📖」的窗里那一块，配置另带一个 MCP 服务（全局关着）和一个技能。
fn mine_tree(scratch: &Scratch) -> (Pin, super::Tree) {
    let snapshot = scratch.snapshot();
    let listed = presets_of(&snapshot);
    let skill = scratch.paths().skills().join("notes");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: notes\ndescription: Keeps notes.\nmetadata:\n  display_name_zh: 记笔记\n---\nbody\n",
    )
    .unwrap();
    let known = known(&snapshot, &zh(), "zh", &scratch.paths(), &[]);
    let pin = pin(&listed, "只读📖", false).expect("有");
    let tree = tree(&known, &pin, &snapshot.resolved.values());
    (pin, tree)
}

const WITH_MCP: &str = "[features]\nmcp-files = false\n\n[mcp.files]\ncommand = [\"true\"]\n\n";

#[test]
fn the_tree_lists_five_groups_and_what_is_gone() {
    let scratch = Scratch::new("tree", &format!("{WITH_MCP}{MINE}"));
    let (_, tree) = mine_tree(&scratch);
    assert_eq!(tree.groups, [0, 1, 2, FACTS_GROUP, MEMORY_GROUP, MISSING]);
    let get = |id: &str| {
        tree.features
            .iter()
            .find(|f| f.id == id)
            .unwrap_or_else(|| panic!("{id}"))
            .clone()
    };
    assert_eq!(tree.tally(0), (1, 9), "unlisted 关着，只开 view");
    assert!(!get("history").on);
    assert!(!get("history").shown.is_empty(), "工具有给人看的名字");
    let files = get("mcp-files");
    assert_eq!(
        (files.name.as_str(), files.group, files.global_off, files.on),
        ("files", 1, true, false)
    );
    let notes = get("skill-notes");
    assert_eq!(
        (notes.name.as_str(), notes.shown.as_str(), notes.global_off),
        ("notes", "记笔记", false)
    );
    assert_eq!(
        tree.tally(FACTS_GROUP),
        (8, 8),
        "环境信息没写的开着（EG-1 起八项）"
    );
    assert_eq!(get(MEMORY).shown, "记忆");
    let gone = get("old_tool");
    assert!(gone.missing && gone.on && gone.group == MISSING);
}

#[test]
fn one_switch_per_group_writes_what_the_terminal_writes() {
    let scratch = Scratch::new("toggle", &format!("{WITH_MCP}{MINE}"));
    let (_, tree) = mine_tree(&scratch);
    let name = "只读📖";
    let get = |id: &str| {
        tree.features
            .iter()
            .find(|f| f.id == id)
            .expect("有")
            .clone()
    };
    let key = |id: &str| feature_key(name, id);
    // 内置工具、MCP、技能：写成和现在相反的。
    assert_eq!(
        toggled(name, &get("history")),
        [Edit::Set(key("history"), Value::Bool(true))]
    );
    assert_eq!(
        toggled(name, &get("view")),
        [Edit::Set(key("view"), Value::Bool(false))]
    );
    assert_eq!(
        toggled(name, &get("mcp-files")),
        [Edit::Set(key("mcp-files"), Value::Bool(true))]
    );
    assert_eq!(
        toggled(name, &get("skill-notes")),
        [Edit::Set(key("skill-notes"), Value::Bool(true))]
    );
    // 环境信息：开着的关掉写 false，关着的打开是去掉那一项。
    let time = get(FACTS[0]);
    assert_eq!(
        toggled(name, &time),
        [Edit::Set(key(FACTS[0]), Value::Bool(false))]
    );
    let off = super::Feature { on: false, ..time };
    assert_eq!(toggled(name, &off), [Edit::Unset(key(FACTS[0]))]);
    // 记忆：连旧的键一起去掉。
    let memory = get(MEMORY);
    assert_eq!(
        toggled(name, &memory),
        [
            Edit::Set(key(MEMORY), Value::Bool(false)),
            Edit::Unset(key(OLD_MEMORY))
        ]
    );
    let memory_off = super::Feature {
        on: false,
        ..memory
    };
    assert_eq!(
        toggled(name, &memory_off),
        [Edit::Unset(key(MEMORY)), Edit::Unset(key(OLD_MEMORY))]
    );
    // 已经没有的：从名单里去掉。
    assert_eq!(
        toggled(name, &get("old_tool")),
        [Edit::Unset(key("old_tool"))]
    );
    let text = scratch.after(&toggled(name, &get("history")));
    assert!(
        text.contains("history = true") && !text.contains("history = false"),
        "{text}"
    );
}

#[test]
fn ctrl_a_opens_everything_unless_everything_is_already_open() {
    let scratch = Scratch::new("all", &format!("{WITH_MCP}{MINE}"));
    let (pin, tree) = mine_tree(&scratch);
    let name = "只读📖";
    // 有没开的：全开。unlisted 写 on，单独写的键去掉（已经没有的那一项不管），记忆去掉。
    let edits = toggled_all(name, &pin, &tree);
    assert_eq!(
        edits[0],
        Edit::Set(unlisted_key(name), Value::Text("on".into()))
    );
    assert!(edits.contains(&Edit::Unset(feature_key(name, "history"))));
    assert!(edits.contains(&Edit::Unset(feature_key(name, "view"))));
    assert!(
        !edits
            .iter()
            .any(|edit| edit.key() == feature_key(name, "old_tool"))
    );
    assert!(edits.contains(&Edit::Unset(feature_key(name, MEMORY))));
    let text = scratch.after(&edits);
    assert!(
        text.contains("unlisted = \"on\"") && text.contains("old_tool = true"),
        "{text}"
    );
    // 都开着：全关。环境每一项写 false，记忆写 false。
    let mut on = pin.clone();
    on.features = BTreeMap::from([("old_tool".to_string(), true)]);
    on.unlisted = true;
    let mut all_on = tree.clone();
    for feature in &mut all_on.features {
        feature.on = true;
    }
    let edits = toggled_all(name, &on, &all_on);
    assert_eq!(
        edits[0],
        Edit::Set(unlisted_key(name), Value::Text("off".into()))
    );
    for fact in FACTS {
        assert!(
            edits.contains(&Edit::Set(feature_key(name, fact), Value::Bool(false))),
            "{fact}"
        );
    }
    assert!(edits.contains(&Edit::Set(feature_key(name, MEMORY), Value::Bool(false))));
    assert!(
        !edits
            .iter()
            .any(|edit| matches!(edit, Edit::Unset(key) if key == &feature_key(name, "old_tool")))
    );
}

#[test]
fn reasons_have_fixed_codes_and_english_words() {
    let en = Texts::load("en").expect("编进程序的字");
    let table = [
        (Why::NameEmpty, "name_empty", Some("Enter a name")),
        (
            Why::NameBuiltIn,
            "name_built_in",
            Some("full and bare are built-in names"),
        ),
        (Why::NameTaken, "name_taken", Some("Name taken")),
        (
            Why::BuiltInFixed,
            "built_in",
            Some("Built-in presets cannot be deleted."),
        ),
        (
            Why::BuiltInEdit,
            "built_in",
            Some("Built-in presets cannot be edited."),
        ),
        (Why::Unknown, "unknown_preset", None),
    ];
    for (why, code, said) in table {
        assert_eq!((why.code(), why.said(&en).as_deref()), (code, said));
    }
    assert_eq!(Why::NameBad.code(), "name_bad");
    assert!(
        Why::NameBad
            .said(&en)
            .is_some_and(|said| said.starts_with("At most 32 characters"))
    );
}
