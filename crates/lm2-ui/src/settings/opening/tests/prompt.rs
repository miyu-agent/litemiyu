//! 开头的「AI 提示词」那一步（2026-11-30）：接模型后面、用户身份前面；那一格回车开和配置界面同一个写几行字的窗，里面是现在
//! 生效的全文，写好就存；不改的直接下一步，什么都不写；`Esc` 回接模型。

use super::*;
use crate::settings::opening::prompt::PromptSlot;
use crate::settings::{Popup, Target, Window};

/// 从接模型那一步（已经配好一家）走到 AI 提示词那一步。
fn to_prompt(settings: &mut Settings) {
    to_model(settings);
    press(settings, KeyCode::Enter);
    assert_eq!(step(settings), Step::Prompt);
}

#[test]
fn the_prompt_step_can_be_passed_without_writing_anything() {
    let scratch = Scratch::new("prompt-pass");
    let (mut settings, paths) = opened(&scratch, Some(CONFIGURED));
    to_prompt(&mut settings);
    assert_eq!(settings.opening.as_ref().unwrap().prompt, PromptSlot::Field);
    press(&mut settings, KeyCode::Esc);
    assert_eq!(step(&settings), Step::Model, "Esc 回接模型");
    press(&mut settings, KeyCode::Enter);
    assert_eq!(
        step(&settings),
        Step::Prompt,
        "接模型那一步光标还停在「使用」"
    );
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Down);
    assert_eq!(settings.opening.as_ref().unwrap().prompt, PromptSlot::Next);
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step(&settings), Step::Profile);
    // 不改的不另写；开头时写上的那一句（SY-2）原样留着。原来这里断言的是「没有 prompt.md」。
    assert_eq!(
        std::fs::read_to_string(paths.config.join("prompt.md")).unwrap(),
        lm2_core::prompt::own::STARTER,
        "不改的留着开头写上的那一句"
    );
}

#[test]
fn the_prompt_field_opens_the_same_window_and_saves_the_one_prompt() {
    let scratch = Scratch::new("prompt-write");
    let (mut settings, paths) = opened(&scratch, Some(CONFIGURED));
    std::fs::write(paths.config.join("prompt.md"), "以前写的。").unwrap();
    to_prompt(&mut settings);
    assert_eq!(settings.prompt_line(), "以前写的。");
    press(&mut settings, KeyCode::Enter);
    let Some(Popup {
        window: Window::Sheet(sheet),
        target: Target::Prompt,
    }) = &settings.popup
    else {
        panic!("开了写几行字的窗：{:?}", settings.popup)
    };
    assert_eq!(sheet.text(), "以前写的。", "窗里是现在生效的全文");
    press(&mut settings, KeyCode::Enter);
    typed(&mut settings, "再加一句，结尾是表情😀");
    press(&mut settings, KeyCode::Esc);
    assert!(settings.popup.is_none());
    assert_eq!(step(&settings), Step::Prompt, "写好了留在这一步");
    assert_eq!(
        std::fs::read_to_string(paths.config.join("prompt.md")).unwrap(),
        "以前写的。\n再加一句，结尾是表情😀"
    );
    press(&mut settings, KeyCode::Down);
    press(&mut settings, KeyCode::Enter);
    assert_eq!(step(&settings), Step::Profile);
}
