//! 「预设」页（LM-29、LM-33，照 Miyu 的预设页和预设的窗）：新建先填名字（不合写法的、重名的不收），建好开它的窗、一开始
//! 全开；窗里一项项开关（空格、`Tab`、`Enter`）、`Ctrl+A` 全开全关，改一项存一项，写进配置的 `[presets.<名字>]`；两列时
//! `h` `l` 换列；名字那一行在窗里改名；`d` 先问再删（列表和窗里都是），删掉默认预设的回到全部功能；自带的两个不能删，在它
//! 上面按 `Enter` 是以它为底新建。列表里不设默认预设（通用页那一项设）。从对话的 `/preset` 框直接进来的，办完按 `Esc` 直接
//! 回对话。全局开关关着的、已经没有的各有说明。

use crate::term::event::{KeyCode, KeyEvent, KeyModifiers};
use lm2_core::setup::Paths;

use super::{FACTS, Feature, Grid, MEMORY, MISSING, Slot};
use crate::settings::{Extra, Outcome, Popup, PresetTarget, Settings, Target, Tone, View, Window};

/// 临时的数据目录，用完删掉。
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = crate::settings::test_root()
            .join(format!("litemiyu-presets-{}-{name}", std::process::id()));
        std::fs::create_dir_all(Paths::under(&dir).config).unwrap();
        Scratch(dir)
    }

    fn paths(&self) -> Paths {
        Paths::under(&self.0)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if std::fs::remove_dir_all(&self.0).is_err() {}
    }
}

fn press(settings: &mut Settings, code: KeyCode) -> Outcome {
    let outcome = settings.key(KeyEvent::new(code, KeyModifiers::NONE));
    settings.flush_writes();
    outcome
}

/// `Ctrl+A`。
fn all(settings: &mut Settings) {
    settings.key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
    settings.flush_writes();
}

fn typed(settings: &mut Settings, text: &str) {
    for c in text.chars() {
        press(settings, KeyCode::Char(c));
    }
}

fn config(paths: &Paths) -> String {
    std::fs::read_to_string(paths.config_file()).unwrap_or_default()
}

/// 从主菜单进「预设」页。
fn enter(settings: &mut Settings) -> usize {
    let entry = (0..settings.entries())
        .find(|&e| settings.extra(e) == Some(Extra::Presets))
        .expect("主菜单里有这一页");
    settings.view = View::Menu(entry);
    press(settings, KeyCode::Enter);
    assert!(matches!(settings.view, View::Page { page, at: 0 } if page == entry));
    entry
}

/// 列表的光标在第几行。
fn at(settings: &Settings) -> usize {
    match settings.view {
        View::Page { at, .. } => at,
        View::Menu(_) => panic!("不在页里"),
    }
}

/// 窗的光标停在哪：`None` 是名字那一行。
fn cursor(settings: &Settings) -> Option<String> {
    settings
        .preset_form()
        .map(|(form, _)| form.at.clone())
        .expect("窗开着")
}

/// 窗的光标照按键挪到编号是 `id` 的那一项：先回名字那一行，`↓` 进左列；在右列的 `l` 换过去；再在那一列里上下走。
fn go_to(settings: &mut Settings, id: &str) {
    let tree = settings.preset_tree();
    let two = settings.preset_form().map(|(form, _)| form.two.get());
    let grid = Grid::new(&tree, two.expect("窗开着"));
    let want = tree.find(id).unwrap_or_else(|| panic!("窗里有 {id}"));
    let (col, row) = grid.find(want).expect("排进了格子");
    for _ in 0..40 {
        press(settings, KeyCode::Up);
    }
    assert_eq!(cursor(settings), None, "回到了名字那一行");
    press(settings, KeyCode::Down);
    if col == 1 {
        press(settings, KeyCode::Char('l'));
    }
    for _ in 0..40 {
        let here = cursor(settings).and_then(|id| tree.find(&id));
        let Some((c, r)) = here.and_then(|i| grid.find(i)) else {
            panic!("光标在一项上");
        };
        assert_eq!(c, col, "在同一列里走");
        if r == row {
            return;
        }
        press(settings, if r < row { KeyCode::Down } else { KeyCode::Up });
    }
    panic!("挪不到 {id}");
}

/// 窗里编号是 `id` 的那一项。
fn feature(settings: &Settings, id: &str) -> Feature {
    let tree = settings.preset_tree();
    tree.features
        .into_iter()
        .find(|feature| feature.id == id)
        .unwrap_or_else(|| panic!("窗里有 {id}"))
}

fn status(settings: &Settings) -> Option<&str> {
    settings.status.as_ref().map(|said| said.0.as_str())
}

// 窗里要列出技能（`skill-notes`）：找技能已经转调 `lm2_core::skills::find`（2026-11-28 帮手九十三重新打开，B-1）。
#[test]
fn a_new_preset_opens_with_everything_on_and_ctrl_a_tab_space_save_as_they_go() {
    let scratch = Scratch::new("new");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), "# 留着\n[ui]\nlanguage = \"zh\"\n").unwrap();
    // 放一个技能：窗里列得出来。
    let skill = paths.skills().join("notes");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: notes\ndescription: Keeps notes.\nmetadata:\n  display_name_zh: 记笔记\n---\nbody\n",
    )
    .unwrap();
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    enter(&mut settings);
    let names: Vec<String> = settings
        .presets_listed()
        .names()
        .map(String::from)
        .collect();
    assert_eq!(names, ["full", "bare"], "自带的两个一直在");
    // `a`：先填名字。空的、带空格的、和自带的重名的不收，窗留着、红字说原因。
    press(&mut settings, KeyCode::Char('a'));
    let error = |settings: &Settings| match &settings.popup {
        Some(Popup {
            window: Window::Edit(edit),
            ..
        }) => edit.error.clone(),
        _ => panic!("填名字的窗开着"),
    };
    press(&mut settings, KeyCode::Enter);
    assert_eq!(error(&settings).as_deref(), Some("请输入名称"));
    typed(&mut settings, "a b");
    press(&mut settings, KeyCode::Enter);
    assert!(error(&settings).is_some_and(|said| said.contains("不能有空格")));
    settings.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    typed(&mut settings, "full");
    press(&mut settings, KeyCode::Enter);
    assert!(error(&settings).is_some_and(|said| said.contains("自带预设")));
    assert_eq!(
        config(&paths),
        "# 留着\n[ui]\nlanguage = \"zh\"\n",
        "没收的不写"
    );
    settings.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    typed(&mut settings, "只用命令");
    press(&mut settings, KeyCode::Enter);
    assert!(settings.popup.is_none());
    assert_eq!(status(&settings), Some("已新建「只用命令」"));
    // 建好就开它的窗：一开始全开（同 Miyu），光标在名字那一行。
    let (form, pin) = settings.preset_form().expect("窗开着");
    assert_eq!(form.name, "只用命令");
    // CT-3（2026-12-14 项目主人定）：设置页不给 shell 的开关，新建的明着写开着；它不列在窗里（也不算「已经没有的」）。
    assert!(pin.unlisted && pin.features == [("shell".to_owned(), true)].into());
    assert_eq!(cursor(&settings), None);
    assert!(config(&paths).starts_with("# 留着\n[ui]\nlanguage = \"zh\"\n"));
    assert!(
        config(&paths).contains("[presets.\"只用命令\"]\nunlisted = \"on\"\n"),
        "{}",
        config(&paths)
    );
    let tree = settings.preset_tree();
    let tools: Vec<&str> = tree
        .features
        .iter()
        .filter(|feature| feature.group == 0)
        .map(|feature| feature.id.as_str())
        .collect();
    assert_eq!(
        tools,
        crate::compat::settings::presets::TOOLS,
        "九件工具都列"
    );
    assert!(tree.features.iter().all(|feature| feature.on), "全开");
    let notes = feature(&settings, "skill-notes");
    assert_eq!(
        (notes.name.as_str(), notes.shown.as_str(), notes.group),
        ("notes", "记笔记", 2)
    );
    // 两列：内置工具和没配的 MCP 服务（写「还没有…」）一列，技能、注入环境信息、记忆一列（2026-11-30 多了「记忆」一组，
    // 切在两列行数最接近的地方，MCP 服务那一组挪到了左列）。
    let grid = Grid::new(&tree, true);
    assert_eq!(grid.cols.len(), 2, "{grid:?}");
    assert_eq!(grid.cols[0][0], Slot::Group(0));
    assert_eq!(
        grid.cols[0][10..],
        [Slot::Blank, Slot::Group(1), Slot::Empty(1)]
    );
    let notes = Slot::Feature(tree.find("skill-notes").unwrap());
    assert_eq!(grid.cols[1][..3], [Slot::Group(2), notes, Slot::Blank]);
    assert_eq!(
        grid.cols[1][grid.cols[1].len() - 2..],
        [
            Slot::Group(MEMORY),
            Slot::Feature(tree.find("memory").unwrap())
        ]
    );
    assert_eq!(tree.tally(0), (9, 9));
    // `Ctrl+A`：都开着，全关；一次存。2026-11-30 起同 Miyu 对整个窗（帮手一百零五）：「注入环境信息」那一组、「记忆」一起关
    // （它们不跟 `unlisted`，各写 `false`）。
    all(&mut settings);
    assert_eq!(status(&settings), Some("已保存"));
    assert!(
        settings.preset_tree().features.iter().all(|f| !f.on),
        "全关"
    );
    assert_eq!(settings.preset_tree().tally(FACTS), (0, 8));
    assert_eq!(settings.preset_tree().tally(MEMORY), (0, 1));
    assert!(
        config(&paths).contains("unlisted = \"off\""),
        "{}",
        config(&paths)
    );
    let (_, pin) = settings.preset_form().expect("窗开着");
    assert_eq!(
        pin.features.get("shell"),
        Some(&true),
        "全关也明着开着 shell"
    );
    assert!(
        settings
            .preset_tree()
            .features
            .iter()
            .all(|f| f.id != "shell"),
        "shell 不列"
    );
    // 再打开两件：`Tab`、空格各开一件，都是当场存、写它自己的键。
    go_to(&mut settings, "view");
    press(&mut settings, KeyCode::Tab);
    go_to(&mut settings, "jobs");
    press(&mut settings, KeyCode::Char(' '));
    let text = config(&paths);
    assert!(text.contains("unlisted = \"off\""), "{text}");
    // 环境信息、记忆全关写的那几项在前面（2026-11-30 起 `Ctrl+A` 对整个窗）。
    assert!(text.contains("view = true\njobs = true\n"), "{text}");
    assert!(feature(&settings, "view").on && feature(&settings, "jobs").on);
    assert!(!feature(&settings, "history").on);
    assert_eq!(settings.preset_tree().tally(0), (2, 9));
    // `Tab` 再按一次关上，`Enter` 也开关。
    press(&mut settings, KeyCode::Tab);
    assert!(!feature(&settings, "jobs").on);
    assert!(
        config(&paths).contains("jobs = false"),
        "{}",
        config(&paths)
    );
    press(&mut settings, KeyCode::Enter);
    assert!(feature(&settings, "jobs").on);
    // `h` `l` 换列：左列的 `jobs`（第 5 行，CT-3b 起工具那一组少了两件）往右是右列同一行的那一项（2026-11-30 起右列是技能、
    // 注入环境信息、记忆，同一行是「时间」），再往左回到左列离得最近的那一项。
    press(&mut settings, KeyCode::Char('l'));
    assert_eq!(cursor(&settings).as_deref(), Some("env-time"));
    press(&mut settings, KeyCode::Char('h'));
    let back = cursor(&settings).expect("在一项上");
    assert_eq!(feature(&settings, &back).group, 0, "回到了内置工具：{back}");
    // 一列最上面那一项再往上：回到名字那一行。
    go_to(&mut settings, "view");
    press(&mut settings, KeyCode::Up);
    assert_eq!(cursor(&settings), None);
    // `Ctrl+A`：有没开的，全开；单独写的键都去掉。
    all(&mut settings);
    let text = config(&paths);
    assert!(
        text.contains("unlisted = \"on\"") && !text.contains("view =") && !text.contains("jobs ="),
        "{text}"
    );
    assert!(settings.preset_tree().features.iter().all(|f| f.on));
    // 窗里 `d`：先问，停在「取消」；选「删除」才删，窗跟着关。
    press(&mut settings, KeyCode::Char('d'));
    assert!(matches!(
        &settings.popup,
        Some(Popup { window: Window::Confirm(confirm), target: Target::PresetDelete(name) })
            if confirm.at == 1 && name == "只用命令"
    ));
    press(&mut settings, KeyCode::Enter);
    assert!(settings.preset_form().is_some(), "选了取消的不删");
    press(&mut settings, KeyCode::Char('d'));
    press(&mut settings, KeyCode::Left);
    assert_eq!(press(&mut settings, KeyCode::Enter), Outcome::Stay);
    assert!(settings.preset_form().is_none(), "窗关了");
    assert!(!config(&paths).contains("只用命令"), "{}", config(&paths));
    assert_eq!(status(&settings), Some("已删除「只用命令」"));
    // 列表里 `Esc` 回主菜单。
    assert_eq!(at(&settings), 1, "光标不越过最后一行");
    press(&mut settings, KeyCode::Esc);
    assert!(matches!(settings.view, View::Menu(_)));
}

const TWO: &str = "[sessions]\ndefault = \"web\"\n\n[presets.web]\nunlisted = \"off\"\n\n[presets.web.features]\nview = true\nmcp-files = true\nskill-gone = true\nold_tool = false\n\n[presets.loose]\nunlisted = \"on\"\n\n[mcp.files]\ncommand = [\"true\"]\n\n[features]\nmcp-files = false\n";

#[test]
fn the_list_opens_a_window_and_deletes_after_asking_but_does_not_set_the_default() {
    let scratch = Scratch::new("list");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), TWO).unwrap();
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    enter(&mut settings);
    let names: Vec<String> = settings
        .presets_listed()
        .names()
        .map(String::from)
        .collect();
    assert_eq!(names, ["full", "bare", "loose", "web"]);
    // 自带的不能删。
    press(&mut settings, KeyCode::Char('d'));
    assert!(settings.popup.is_none());
    assert_eq!(
        settings.status.clone(),
        Some(("无法删除内置预设。".to_string(), Tone::Note))
    );
    // 空格不设默认预设（同 Miyu：默认预设在通用页设）。
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Char(' '));
    assert_eq!(config(&paths), TWO, "什么都没改");
    // `Enter`：开这个预设的窗；`Esc` 关窗，光标还在这一行。
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Enter);
    assert_eq!(
        settings
            .preset_form()
            .map(|(form, _)| form.name.clone())
            .as_deref(),
        Some("loose")
    );
    assert_eq!(press(&mut settings, KeyCode::Esc), Outcome::Stay);
    assert!(settings.preset_form().is_none());
    assert_eq!(at(&settings), 2);
    // `d`：先问，停在「取消」；选「删除」才删。它是默认预设：那一项跟着去掉。
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Char('d'));
    assert!(matches!(
        &settings.popup,
        Some(Popup { window: Window::Confirm(confirm), .. })
            if confirm.title == "删除「web」？" && confirm.at == 1
    ));
    press(&mut settings, KeyCode::Enter);
    assert!(config(&paths).contains("[presets.web]"), "选了取消的不删");
    press(&mut settings, KeyCode::Char('d'));
    press(&mut settings, KeyCode::Left);
    press(&mut settings, KeyCode::Enter);
    let text = config(&paths);
    assert!(
        !text.contains("view") && !text.contains("old_tool"),
        "{text}"
    );
    assert!(!text.contains("default ="), "默认预设回到全部功能：{text}");
    assert!(
        text.contains("[presets.loose]\nunlisted = \"on\""),
        "别的照旧：{text}"
    );
    assert!(text.contains("[mcp.files]") && text.contains("mcp-files = false"));
    assert_eq!(status(&settings), Some("已删除「web」"));
    let names: Vec<String> = settings
        .presets_listed()
        .names()
        .map(String::from)
        .collect();
    assert_eq!(names, ["full", "bare", "loose"]);
    assert_eq!(at(&settings), 2, "光标不越过最后一行");
}

mod facts;
mod later;
mod memory;
