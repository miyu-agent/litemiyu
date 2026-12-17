//! 预设的窗里「注入环境信息」那一组（2026-11-28）：没写的一律开着（`unlisted = "off"` 的也是），空格关一项写 `false`、再开是去掉
//! 那一项；`Ctrl+A` 同 Miyu 对整个窗，这一组跟着一起开关（2026-11-30 帮手一百零五，原来光标在这一组里的只管这一组、别处的不管
//! 这一组）；这一组的键不算「已经没有」。2026-11-30 起「记忆的
//! 索引」挪出这一组、并进「记忆」那一组（[`super::MEMORY`]），这一组七项；EG-1（2026-12-17）起多了「工具使用教学」，八项。

use super::*;

/// 一个只开 `view` 的预设（这一步以前的写法，没有这一组）。
const OLD: &str = "[presets.cmd]\nunlisted = \"off\"\n\n[presets.cmd.features]\nview = true\n";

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
fn facts_are_on_unless_switched_off_and_ctrl_a_covers_the_whole_window() {
    let scratch = Scratch::new("facts");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), OLD).unwrap();
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    open(&mut settings);
    let tree = settings.preset_tree();
    assert!(tree.groups.contains(&FACTS) && !tree.groups.contains(&MISSING));
    assert_eq!(tree.tally(FACTS), (8, 8), "旧的预设读出来全开");
    assert_eq!(tree.tally(0), (1, 9));
    let time = feature(&settings, "env-time");
    assert_eq!((time.shown.as_str(), time.group), ("时间", FACTS));
    assert!(!time.global_off && !time.missing);
    // 空格关「用户身份」：写 `false`；再按打开：去掉那一项，配置回到原样。
    go_to(&mut settings, "env-profile");
    press(&mut settings, KeyCode::Char(' '));
    assert!(!feature(&settings, "env-profile").on);
    assert!(
        config(&paths).contains("env-profile = false"),
        "{}",
        config(&paths)
    );
    press(&mut settings, KeyCode::Char(' '));
    assert_eq!(config(&paths), OLD, "打开就是去掉那一项");
    // 「工具使用教学」（EG-1）：在这一组里，关了写 `env-tool-guide = false`，再开去掉。
    let guide = feature(&settings, "env-tool-guide");
    assert_eq!((guide.shown.as_str(), guide.group), ("工具使用教学", FACTS));
    assert!(guide.on);
    go_to(&mut settings, "env-tool-guide");
    press(&mut settings, KeyCode::Char(' '));
    assert!(!feature(&settings, "env-tool-guide").on);
    assert!(
        config(&paths).contains("env-tool-guide = false"),
        "{}",
        config(&paths)
    );
    press(&mut settings, KeyCode::Char(' '));
    assert_eq!(config(&paths), OLD, "打开就是去掉那一项");
    // `Ctrl+A`（光标停在这一组里也一样，对整个窗）：工具那一组有没开的，全开；这一组本来都开着，照旧开着、不写键。
    all(&mut settings);
    assert_eq!(settings.preset_tree().tally(FACTS), (8, 8));
    assert_eq!(settings.preset_tree().tally(0), (9, 9));
    let text = config(&paths);
    assert!(text.contains("unlisted = \"on\""), "{text}");
    assert!(!text.contains("= false"), "{text}");
    // 再按：都开着，全关；这一组每一项写 `false`，记忆也关。
    all(&mut settings);
    assert_eq!(settings.preset_tree().tally(FACTS), (0, 8));
    assert_eq!(settings.preset_tree().tally(0), (0, 9));
    assert_eq!(settings.preset_tree().tally(super::MEMORY), (0, 1));
    let text = config(&paths);
    assert_eq!(text.matches("= false").count(), 9, "八项加记忆：{text}");
    assert!(text.contains("unlisted = \"off\""), "{text}");
    // 开一项工具，再到工具那一组 `Ctrl+A`：有没开的，全开；这一组也全开（去掉写的键）。
    go_to(&mut settings, "history");
    press(&mut settings, KeyCode::Char(' '));
    all(&mut settings);
    assert_eq!(settings.preset_tree().tally(0), (9, 9));
    assert_eq!(settings.preset_tree().tally(FACTS), (8, 8));
    assert!(feature(&settings, "env-machine").on);
    let text = config(&paths);
    assert!(
        text.contains("unlisted = \"on\"") && !text.contains("= false"),
        "{text}"
    );
}
