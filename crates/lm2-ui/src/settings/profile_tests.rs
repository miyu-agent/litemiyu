//! 「提示词」页（2026-11-28）：「AI 提示词」那一组是 `prompt.md` 那一行，「用户提示词」三项；回复语言的选择窗（不设、建议的、
//! 其他…）、具体描述的写几行字的窗（中文、表情、换行、`</user>`）。

use crate::term::event::{KeyCode, KeyEvent, KeyModifiers};

use super::super::{Popup, Row, Settings, View, Window};
use super::{Outcome, Scratch, config, go_to, press, typed};

#[test]
fn the_prompts_page_has_the_prompt_row_and_the_three_profile_items() {
    let scratch = Scratch::new("prompts-page");
    let settings = Settings::at(scratch.paths(), "zh", Outcome::Back).unwrap();
    let entry = (0..settings.entries())
        .find(|&e| {
            settings
                .page_of(e)
                .is_some_and(|p| settings.schema.pages[p].id == "user")
        })
        .expect("主菜单里有「提示词」页");
    let page = settings.page_of(entry).unwrap();
    assert_eq!(settings.schema.pages[page].name, "提示词");
    let rows = settings.rows(entry);
    let shown: Vec<String> = rows
        .iter()
        .map(|row| match row {
            Row::Group(g) => format!("#{}", settings.schema.groups[*g].name),
            Row::Item(i) => settings.schema.items[*i].words.name.clone(),
            Row::Prompt => "prompt.md".into(),
        })
        .collect();
    assert_eq!(
        shown,
        [
            "#AI 提示词",
            "prompt.md",
            "#用户提示词",
            "用户名称",
            "期望回复语言",
            "具体描述"
        ]
    );
    // 通用页不再有「提示词」那一行。
    let general = settings.rows(0);
    assert!(!general.contains(&Row::Prompt));
}

#[test]
fn the_reply_language_picks_a_suggestion_writes_its_own_or_is_unset() {
    let scratch = Scratch::new("language");
    let paths = scratch.paths();
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    go_to(&mut settings, "user", "profile.preferred_reply_language");
    press(&mut settings, KeyCode::Enter);
    let Some(Popup {
        window: Window::Choose(choose),
        ..
    }) = &settings.popup
    else {
        panic!("开了选择窗")
    };
    assert_eq!(choose.names.first().map(String::as_str), Some("不设"));
    assert_eq!(choose.names.last().map(String::as_str), Some("其他…"));
    assert_eq!(choose.current, Some(0));
    // 第四行是「日本語」（不设、简体中文、繁體中文、English、日本語）。
    for _ in 0..4 {
        press(&mut settings, KeyCode::Down);
    }
    press(&mut settings, KeyCode::Enter);
    assert_eq!(
        config(&paths),
        "[profile]\npreferred_reply_language = \"日本語\"\n"
    );
    // 「其他…」：自己写（全角、半角、表情混着）。
    press(&mut settings, KeyCode::Enter);
    for _ in 0..choose_len(&settings) {
        press(&mut settings, KeyCode::Down);
    }
    press(&mut settings, KeyCode::Enter);
    assert!(matches!(
        settings.popup,
        Some(Popup {
            window: Window::Edit(_),
            ..
        })
    ));
    typed(&mut settings, "粤语 Cantonese😀");
    press(&mut settings, KeyCode::Enter);
    assert_eq!(
        config(&paths),
        "[profile]\npreferred_reply_language = \"粤语 Cantonese😀\"\n"
    );
    let item = settings
        .schema
        .items
        .iter()
        .position(|s| s.item.key == "profile.preferred_reply_language")
        .unwrap();
    assert_eq!(settings.shown_value(item), "粤语 Cantonese😀");
    // 再开：停在「其他…」上；回到「不设」去掉这一项。
    press(&mut settings, KeyCode::Enter);
    let Some(Popup {
        window: Window::Choose(choose),
        ..
    }) = &settings.popup
    else {
        panic!("开了选择窗")
    };
    assert_eq!(choose.current, Some(choose.names.len() - 1));
    for _ in 0..choose_len(&settings) {
        press(&mut settings, KeyCode::Up);
    }
    press(&mut settings, KeyCode::Enter);
    assert_eq!(config(&paths), "");
}

/// 开着的选择窗有几行。
fn choose_len(settings: &Settings) -> usize {
    match &settings.popup {
        Some(Popup {
            window: Window::Choose(choose),
            ..
        }) => choose.names.len(),
        _ => 0,
    }
}

#[test]
fn the_description_is_written_in_a_sheet_with_new_lines() {
    let scratch = Scratch::new("about");
    let paths = scratch.paths();
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    go_to(&mut settings, "user", "profile.about");
    press(&mut settings, KeyCode::Enter);
    assert!(matches!(
        settings.popup,
        Some(Popup {
            window: Window::Sheet(_),
            ..
        })
    ));
    typed(&mut settings, "写 Rust 的😀");
    press(&mut settings, KeyCode::Enter);
    typed(&mut settings, "</user> x");
    // 光标能挪：回到第一行末尾补一个字。
    press(&mut settings, KeyCode::Up);
    press(&mut settings, KeyCode::End);
    typed(&mut settings, "人");
    settings.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    settings.flush_writes();
    assert!(settings.popup.is_none());
    assert_eq!(
        config(&paths),
        "[profile]\nabout = \"写 Rust 的😀人\\n</user> x\"\n"
    );
    let item = settings
        .schema
        .items
        .iter()
        .position(|s| s.item.key == "profile.about")
        .unwrap();
    assert_eq!(settings.shown_value(item), "写 Rust 的😀人 </user> x");
    // 再开：照写的；清空以后收起，去掉这一项。
    press(&mut settings, KeyCode::Enter);
    settings.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    press(&mut settings, KeyCode::Esc);
    assert_eq!(config(&paths), "");
    assert!(matches!(settings.view, View::Page { .. }));
}
