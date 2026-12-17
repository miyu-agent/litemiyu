//! 预设的窗里「记忆」那一组（2026-11-30，项目主人：「预设里加上记忆功能的开关」）：排在「注入环境信息」后面，组里就「记忆」一项，
//! 没写的开着（`unlisted = "off"` 的也是）；空格关写 `memory = false`、再开去掉那一项；旧的写法 `env-memory = false` 读进来是关着，
//! 不算「已经没有」，改它时旧的键一起去掉；`Ctrl+A` 同 Miyu 对整个窗，记忆跟着一起开关（2026-11-30 帮手一百零五）；删预设时旧的键也删；无功能的关着。

use super::*;

/// 只开 `view`、记忆的索引关着的预设（PS-1 落盘的写法，2026-11-28 到这一步之间存的）。
const OLD: &str = "[presets.cmd]\nunlisted = \"off\"\n\n[presets.cmd.features]\nview = true\nenv-memory = false\n";

fn open(settings: &mut Settings) {
    enter(settings);
    for _ in 0..2 {
        press(settings, KeyCode::Down);
    }
    press(settings, KeyCode::Enter);
    assert_eq!(
        settings
            .preset_form()
            .map(|(form, _)| form.name.clone())
            .as_deref(),
        Some("cmd")
    );
}

#[test]
fn the_memory_group_reads_the_old_key_and_saves_the_new_one() {
    let scratch = Scratch::new("memory");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), OLD).unwrap();
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    open(&mut settings);
    let tree = settings.preset_tree();
    assert_eq!(
        tree.groups,
        [0, 1, 2, FACTS, MEMORY],
        "排在注入环境信息后面，没有「已经没有」那一组"
    );
    assert_eq!(tree.tally(MEMORY), (0, 1), "旧的键读进来是关着");
    assert_eq!(
        tree.tally(FACTS),
        (8, 8),
        "注入环境信息里没有记忆的索引了（EG-1 起多了工具使用教学，八项）"
    );
    assert!(tree.find("env-memory").is_none());
    let memory = feature(&settings, "memory");
    assert_eq!((memory.shown.as_str(), memory.group), ("记忆", MEMORY));
    assert!(!memory.global_off && !memory.missing);
    // 空格打开：去掉这一项，旧的键也去掉。
    go_to(&mut settings, "memory");
    press(&mut settings, KeyCode::Char(' '));
    assert!(feature(&settings, "memory").on);
    let text = config(&paths);
    assert!(!text.contains("memory"), "{text}");
    assert!(text.contains("view = true"), "{text}");
    // 再关：写新的键。
    press(&mut settings, KeyCode::Char(' '));
    assert!(!feature(&settings, "memory").on);
    let text = config(&paths);
    assert!(
        text.contains("memory = false") && !text.contains("env-memory"),
        "{text}"
    );
    // `Ctrl+A`（停在这一组里也一样，对整个窗）：工具有没开的、记忆关着，全开；记忆的键去掉。
    all(&mut settings);
    assert!(feature(&settings, "memory").on);
    assert_eq!(settings.preset_tree().tally(0), (9, 9), "工具也全开");
    assert!(!config(&paths).contains("memory"));
    // 再按：都开着，全关，记忆写 `false`。
    all(&mut settings);
    assert!(!feature(&settings, "memory").on);
    assert_eq!(settings.preset_tree().tally(0), (0, 9));
    assert!(config(&paths).contains("memory = false"));
}

#[test]
fn deleting_an_old_preset_removes_the_old_memory_key_too() {
    let scratch = Scratch::new("memory-delete");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), OLD).unwrap();
    let settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    let listed = settings.presets_listed();
    let pin = listed
        .custom
        .iter()
        .find(|p| p.name == "cmd")
        .expect("读得到");
    assert_eq!(pin.features.get("memory"), Some(&false));
    let keys: Vec<String> = crate::compat::settings::presets::removed(pin, "")
        .iter()
        .map(|edit| edit.key().to_string())
        .collect();
    for key in [
        "presets.cmd.features.memory",
        "presets.cmd.features.env-memory",
    ] {
        assert!(keys.iter().any(|k| k == key), "{key}：{keys:?}");
    }
}

#[test]
fn bare_has_memory_off_and_the_english_group_reads_memory() {
    let scratch = Scratch::new("memory-bare");
    let paths = scratch.paths();
    let mut settings = Settings::at(paths.clone(), "en", Outcome::Back).unwrap();
    settings.open_preset(PresetTarget::View("bare".to_string()));
    let memory = feature(&settings, "memory");
    assert!(!memory.on && memory.group == MEMORY);
    assert_eq!(memory.shown, "Memory");
    assert_eq!(settings.texts.presets.groups[MEMORY], "Memory");
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    settings.open_preset(PresetTarget::View("full".to_string()));
    assert!(feature(&settings, "memory").on);
    assert_eq!(settings.texts.presets.groups[MEMORY], "记忆");
}
