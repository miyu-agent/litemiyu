//! 开头的「用户身份」那一步（2026-11-28）：AI 提示词后面、选择预设前面；三格回车开配置界面同样的窗、当场存；都空着的「跳过」什么
//! 都不写。

use super::*;
use crate::settings::opening::profile::ProfileSlot;
use crate::settings::{Popup, Window};

/// 从接模型那一步（已经配好一家）走到用户身份那一步。
fn to_profile(settings: &mut Settings) {
    to_model(settings);
    press(settings, KeyCode::Enter);
    assert_eq!(step(settings), Step::Prompt, "接模型后面是 AI 提示词");
    press(settings, KeyCode::Down);
    press(settings, KeyCode::Enter);
    assert_eq!(step(settings), Step::Profile, "AI 提示词后面是用户身份");
}

#[test]
fn the_profile_step_can_be_skipped_and_writes_nothing() {
    let scratch = Scratch::new("profile-skip");
    let (mut settings, paths) = opened(&scratch, Some(CONFIGURED));
    to_profile(&mut settings);
    assert!(settings.profile_blank(), "三格都空着：下一步写成跳过");
    assert_eq!(
        settings.opening.as_ref().unwrap().profile,
        ProfileSlot::Field(0)
    );
    for _ in 0..3 {
        press(&mut settings, KeyCode::Down);
    }
    assert_eq!(
        settings.opening.as_ref().unwrap().profile,
        ProfileSlot::Next
    );
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step(&settings), Step::Preset, "用户身份后面是选择预设");
    let config = std::fs::read_to_string(paths.config_file()).unwrap();
    assert!(!config.contains("profile"), "{config}");
}

#[test]
fn the_three_fields_open_the_same_windows_as_the_settings_and_save_at_once() {
    let scratch = Scratch::new("profile-fill");
    let (mut settings, paths) = opened(&scratch, Some(CONFIGURED));
    to_profile(&mut settings);
    // 用户名称：一行字的编辑窗。
    press(&mut settings, KeyCode::Enter);
    assert!(matches!(
        settings.popup,
        Some(Popup {
            window: Window::Edit(_),
            ..
        })
    ));
    typed(&mut settings, "小林 Lin😀");
    press(&mut settings, KeyCode::Enter);
    assert!(settings.popup.is_none());
    assert!(!settings.profile_blank(), "填了一格：写「下一步」");
    assert_eq!(settings.profile_field(0), "小林 Lin😀");
    // 期望回复语言：选择窗，第二行是「简体中文」。
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Enter);
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Enter);
    assert_eq!(settings.profile_field(1), "简体中文");
    // 具体描述：写几行字的窗，Esc 收起时写进去。
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Enter);
    assert!(matches!(
        settings.popup,
        Some(Popup {
            window: Window::Sheet(_),
            ..
        })
    ));
    typed(&mut settings, "第一行");
    press(&mut settings, KeyCode::Enter);
    typed(&mut settings, "second");
    press(&mut settings, KeyCode::Esc);
    assert!(settings.popup.is_none());
    assert_eq!(settings.profile_field(2), "第一行 second");
    let config = std::fs::read_to_string(paths.config_file()).unwrap();
    assert!(config.contains("[profile]"), "{config}");
    assert!(config.contains("name = \"小林 Lin😀\""), "{config}");
    assert!(
        config.contains("preferred_reply_language = \"简体中文\""),
        "{config}"
    );
    assert!(config.contains("about = \"第一行\\nsecond\""), "{config}");
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step(&settings), Step::Preset, "用户身份后面是选择预设");
}
