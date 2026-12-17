//! 预设页的测试，后一半：窗里说哪些在别处关着、以自带的为底新建、从对话里来、默认预设那一项（从 `settings/presets/tests.rs` 拆出来，500 行的门禁）。

use super::*;
use crate::compat::settings::presets::on;

#[test]
fn the_window_says_what_is_switched_off_elsewhere_and_what_no_longer_exists() {
    let scratch = Scratch::new("form");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), TWO).unwrap();
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    enter(&mut settings);
    for _ in 0..3 {
        press(&mut settings, KeyCode::Down);
    }
    press(&mut settings, KeyCode::Enter);
    assert_eq!(
        settings
            .preset_form()
            .map(|(form, _)| form.name.clone())
            .as_deref(),
        Some("web")
    );
    let files = feature(&settings, "mcp-files");
    assert!(
        files.on && files.global_off,
        "预设里开着、MCP 页里关着：{files:?}"
    );
    assert_eq!(files.name, "files");
    let gone = feature(&settings, "skill-gone");
    assert!(gone.missing && gone.on && gone.group == MISSING);
    assert!(feature(&settings, "old_tool").missing);
    // 已经没有的那一组排在最后，不写组名。
    let tree = settings.preset_tree();
    let grid = Grid::new(&tree, false);
    let last = grid.cols[0].last().copied();
    assert!(
        matches!(last, Some(Slot::Feature(i)) if tree.features[i].missing),
        "{grid:?}"
    );
    assert!(!grid.cols[0].contains(&Slot::Group(MISSING)));
    // `Ctrl+A`：有没开的，全开；已经没有的那几项单独写的键留着。
    all(&mut settings);
    let text = config(&paths);
    assert!(text.contains("[presets.web]\nunlisted = \"on\""), "{text}");
    assert!(
        !text.contains("view = true") && !text.contains("mcp-files = true"),
        "{text}"
    );
    assert!(
        text.contains("skill-gone = true") && text.contains("old_tool = false"),
        "{text}"
    );
    assert!(
        text.contains("[features]\nmcp-files = false"),
        "全局开关不动：{text}"
    );
    // 已经没有的：`Enter`、空格从名单里去掉，那一组跟着没了。
    go_to(&mut settings, "old_tool");
    press(&mut settings, KeyCode::Enter);
    go_to(&mut settings, "skill-gone");
    press(&mut settings, KeyCode::Char(' '));
    let text = config(&paths);
    assert!(
        !text.contains("old_tool") && !text.contains("skill-gone"),
        "{text}"
    );
    assert!(
        !settings.preset_tree().groups.contains(&MISSING),
        "那一组没了"
    );
    // 改名：名字那一行 `Enter`，名单挪到新名字下面，默认预设跟着改。
    for _ in 0..40 {
        press(&mut settings, KeyCode::Up);
    }
    press(&mut settings, KeyCode::Enter);
    assert!(matches!(
        &settings.popup,
        Some(Popup { window: Window::Edit(edit), target: Target::PresetRename(old) })
            if edit.text == "web" && old == "web"
    ));
    settings.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    typed(&mut settings, "loose");
    press(&mut settings, KeyCode::Enter);
    assert!(settings.popup.is_some(), "重名的不收");
    settings.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    typed(&mut settings, "网页");
    press(&mut settings, KeyCode::Enter);
    assert!(settings.popup.is_none());
    let text = config(&paths);
    assert!(!text.contains("[presets.web"), "{text}");
    assert!(text.contains("default = \"网页\""), "{text}");
    let listed = settings.presets_listed();
    let renamed = listed
        .custom
        .iter()
        .find(|pin| pin.name == "网页")
        .expect("改了名");
    assert!(renamed.unlisted && on(renamed, "view") && on(renamed, "mcp-files"));
    assert_eq!(
        settings
            .preset_form()
            .map(|(form, _)| form.name.clone())
            .as_deref(),
        Some("网页")
    );
}

/// 自带的两个不能编辑（2026-11-30 项目主人：原来 `Enter` 是以它为底新建一份）：提示「无法编辑内置预设。」，不开窗、不弹填名字的窗。
#[test]
fn enter_on_a_built_in_preset_says_it_cannot_be_edited() {
    let scratch = Scratch::new("copy");
    let paths = scratch.paths();
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    enter(&mut settings);
    for _ in 0..2 {
        press(&mut settings, KeyCode::Enter);
        assert!(settings.popup.is_none(), "不弹填名字的窗");
        assert!(settings.preset_form().is_none(), "不开窗");
        assert_eq!(
            settings.status.clone(),
            Some(("无法编辑内置预设。".to_string(), Tone::Note))
        );
        press(&mut settings, KeyCode::Down);
    }
    assert!(!config(&paths).contains("[presets."), "什么都没建");
}

/// 只看的窗（2026-11-30，`/preset` 里按空格）：照编辑的那个窗画，自带的两个也开得了；只认挪光标，开关、全开全关、改名、删除
/// 都不办；空格、`Esc` 关窗回对话。
#[test]
fn the_view_window_only_moves_and_closes() {
    let scratch = Scratch::new("view");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), TWO).unwrap();
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    settings.open_preset(PresetTarget::View("web".to_string()));
    let (form, _) = settings.preset_form().expect("开了窗");
    assert!(form.view && form.name == "web");
    assert!(feature(&settings, "view").on && !feature(&settings, "history").on);
    press(&mut settings, KeyCode::Down);
    let at = settings.preset_form().and_then(|(f, _)| f.at.clone());
    assert!(at.is_some(), "挪得了光标");
    for code in [KeyCode::Tab, KeyCode::Enter, KeyCode::Char('d')] {
        assert_eq!(press(&mut settings, code), Outcome::Stay);
    }
    all(&mut settings);
    assert!(settings.popup.is_none(), "不问删除、不弹改名");
    assert_eq!(config(&paths), TWO, "什么都没改");
    assert_eq!(
        press(&mut settings, KeyCode::Char(' ')),
        Outcome::Back,
        "空格关窗回对话"
    );
    assert_eq!(
        settings.preset_edited().as_deref(),
        Some("web"),
        "回来停在它上面"
    );
    // 自带的两个：全部功能全开，无功能全关（注入环境信息那一组也是）。
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    settings.open_preset(PresetTarget::View("bare".to_string()));
    let tree = settings.preset_tree();
    assert!(
        !tree.features.is_empty() && tree.features.iter().all(|f| !f.on),
        "{tree:?}"
    );
    assert!(tree.features.iter().any(|f| f.group == FACTS));
    assert_eq!(press(&mut settings, KeyCode::Esc), Outcome::Back);
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    settings.open_preset(PresetTarget::View("full".to_string()));
    let tree = settings.preset_tree();
    assert!(tree.features.iter().all(|f| f.on), "{tree:?}");
    assert_eq!(config(&paths), TWO);
}

#[test]
fn coming_from_the_preset_list_in_the_conversation_esc_goes_straight_back() {
    let scratch = Scratch::new("direct");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), TWO).unwrap();
    // `e`：直接开那个预设的窗，`Esc` 回对话。
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    settings.open_preset(PresetTarget::Edit("web".to_string()));
    assert_eq!(
        settings
            .preset_form()
            .map(|(form, _)| form.name.clone())
            .as_deref(),
        Some("web")
    );
    assert_eq!(press(&mut settings, KeyCode::Esc), Outcome::Back);
    assert_eq!(settings.preset_edited().as_deref(), Some("web"));
    // 窗里删了它：也回对话。
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    settings.open_preset(PresetTarget::Edit("loose".to_string()));
    press(&mut settings, KeyCode::Char('d'));
    press(&mut settings, KeyCode::Left);
    assert_eq!(press(&mut settings, KeyCode::Enter), Outcome::Back);
    assert!(!config(&paths).contains("[presets.loose]"));
    // `a`：先填名字；取消了直接回对话。
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    settings.open_preset(PresetTarget::New(None));
    assert!(settings.popup.is_some());
    assert_eq!(press(&mut settings, KeyCode::Esc), Outcome::Back);
    assert_eq!(settings.preset_edited(), None);
    // 填了名字的开它的窗，`Esc` 回对话，记着刚建的那个。
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    settings.open_preset(PresetTarget::New(Some("bare".to_string())));
    typed(&mut settings, "fresh");
    assert_eq!(press(&mut settings, KeyCode::Enter), Outcome::Stay);
    assert!(settings.preset_form().is_some());
    assert_eq!(press(&mut settings, KeyCode::Esc), Outcome::Back);
    assert_eq!(settings.preset_edited().as_deref(), Some("fresh"));
    assert!(config(&paths).contains("[presets.fresh]\nunlisted = \"off\""));
}

#[test]
fn the_default_preset_on_the_general_page_lists_the_presets_there_are() {
    let scratch = Scratch::new("general");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), TWO).unwrap();
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    let item = settings
        .schema
        .items
        .iter()
        .position(|shown| shown.item.key == "sessions.default")
        .expect("通用页有默认预设");
    assert_eq!(settings.schema.items[item].words.name, "默认预设");
    assert_eq!(settings.shown_value(item), "web");
    let (page, at) = (0..settings.entries())
        .find_map(|page| {
            settings
                .rows(page)
                .iter()
                .position(|row| *row == crate::settings::Row::Item(item))
                .map(|at| (page, at))
        })
        .expect("画在一页里");
    settings.view = View::Page { page, at };
    press(&mut settings, KeyCode::Enter);
    let Some(Popup {
        window: Window::Choose(choose),
        ..
    }) = &settings.popup
    else {
        panic!("开了选择窗")
    };
    assert_eq!(choose.names, ["全部功能", "无功能", "loose", "web"]);
    assert_eq!(choose.current, Some(3));
    press(&mut settings, KeyCode::Up);
    press(&mut settings, KeyCode::Up);
    press(&mut settings, KeyCode::Enter);
    assert!(
        config(&paths).contains("default = \"bare\""),
        "{}",
        config(&paths)
    );
    assert_eq!(settings.shown_value(item), "无功能");
}
