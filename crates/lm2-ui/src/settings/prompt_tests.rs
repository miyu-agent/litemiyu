//! 提示词只有一份（2026-11-30，`settings/prompt.rs`）：「提示词」那一行回车开写几行字的窗，里面是现在生效的全文；写好就存成以后
//! 生效的全文，和内置的一样的不留文件；`d` 恢复成内置的；窗里 `Ctrl+G` 交给外部编辑器、写回来放回窗里。

use crate::term::event::{KeyCode, KeyEvent, KeyModifiers};

use super::super::{Popup, Settings, Target, Tone, Window};
use super::{Outcome, Scratch, press, typed};

/// 进「提示词」页：光标停在这一页的第一行（「提示词」那一行）。
fn at_prompt_row(settings: &mut Settings) {
    let entry = (0..settings.entries())
        .find(|&e| {
            settings
                .page_of(e)
                .is_some_and(|p| settings.schema.pages[p].id == "user")
        })
        .expect("主菜单里有「提示词」页");
    settings.view = super::super::View::Menu(entry);
    press(settings, KeyCode::Enter);
}

/// 开着的写几行字的窗里的字；没开的是 `None`。
fn sheet_text(settings: &Settings) -> Option<String> {
    match &settings.popup {
        Some(Popup {
            window: Window::Sheet(sheet),
            target: Target::Prompt,
        }) => Some(sheet.text()),
        _ => None,
    }
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

#[test]
fn the_prompt_row_edits_the_one_prompt_in_place() {
    let scratch = Scratch::new("one-prompt");
    let paths = scratch.paths();
    let file = paths.config.join("prompt.md");
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    at_prompt_row(&mut settings);
    assert_eq!(settings.prompt_state(), "空（不添加任何内容）");
    // 没改过：窗里是内置的那一份（现在是空的），不用外部编辑器。
    press(&mut settings, KeyCode::Enter);
    assert_eq!(sheet_text(&settings).as_deref(), Some(""));
    assert!(settings.editing.is_none(), "不再直接开外部编辑器");
    typed(&mut settings, "写给模型的话");
    press(&mut settings, KeyCode::Enter);
    typed(&mut settings, "第二行😀");
    press(&mut settings, KeyCode::Esc);
    assert!(settings.popup.is_none());
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "写给模型的话\n第二行😀"
    );
    assert_eq!(
        settings.status,
        Some(("提示词已保存，新会话开始使用".to_string(), Tone::Good))
    );
    assert_eq!(settings.prompt_state(), "写给模型的话 第二行😀");
    // 再进去：看到的是改过的全文；清空了写好，和内置的（空的）一样，算没改过：文件去掉。
    press(&mut settings, KeyCode::Enter);
    assert_eq!(
        sheet_text(&settings).as_deref(),
        Some("写给模型的话\n第二行😀")
    );
    settings.key(ctrl('u'));
    press(&mut settings, KeyCode::Esc);
    assert!(!file.exists(), "和内置的一样：不留 prompt.md");
}

#[test]
fn an_existing_prompt_md_is_what_the_window_shows() {
    let scratch = Scratch::new("old-prompt");
    let paths = scratch.paths();
    let file = paths.config.join("prompt.md");
    std::fs::write(&file, "以前就写好的。\n结尾是表情🙂\n").unwrap();
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    at_prompt_row(&mut settings);
    assert_eq!(settings.prompt_state(), "以前就写好的。 结尾是表情🙂");
    press(&mut settings, KeyCode::Enter);
    assert_eq!(
        sheet_text(&settings).as_deref(),
        Some("以前就写好的。\n结尾是表情🙂")
    );
    // 什么都没改就写好：不写盘、不说话，原来的文件一个字节不变。
    press(&mut settings, KeyCode::Esc);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "以前就写好的。\n结尾是表情🙂\n"
    );
    assert!(settings.status.is_none());
}

#[test]
fn d_goes_back_to_the_builtin_prompt_after_asking() {
    let scratch = Scratch::new("reset-prompt");
    let paths = scratch.paths();
    let file = paths.config.join("prompt.md");
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    at_prompt_row(&mut settings);
    press(&mut settings, KeyCode::Char('d'));
    assert!(settings.popup.is_none(), "没改过的不问");
    assert_eq!(
        settings.status,
        Some((
            "提示词没有改过，现在用的就是内置的那一份".to_string(),
            Tone::Note
        ))
    );
    std::fs::write(&file, "改过的中文😀").unwrap();
    press(&mut settings, KeyCode::Char('d'));
    let Some(Popup {
        window: Window::Confirm(confirm),
        target: Target::PromptReset,
    }) = &settings.popup
    else {
        panic!("先问一句：{:?}", settings.popup)
    };
    assert_eq!(confirm.title, "恢复成内置的提示词？");
    assert_eq!(confirm.at, 1, "停在「取消」");
    press(&mut settings, KeyCode::Enter);
    assert!(file.exists(), "取消了：留着");
    press(&mut settings, KeyCode::Char('d'));
    press(&mut settings, KeyCode::Left);
    press(&mut settings, KeyCode::Enter);
    assert!(!file.exists(), "恢复成内置的：去掉改过的那一份");
    assert_eq!(
        settings.status,
        Some((
            "已恢复成内置的提示词，新会话开始使用".to_string(),
            Tone::Good
        ))
    );
}

#[test]
fn ctrl_g_hands_the_window_to_the_editor_and_takes_it_back() {
    let scratch = Scratch::new("sheet-editor");
    let paths = scratch.paths();
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    at_prompt_row(&mut settings);
    press(&mut settings, KeyCode::Enter);
    typed(&mut settings, "草稿，结尾是中文");
    settings.key(ctrl('g'));
    assert_eq!(settings.editing.as_deref(), Some("草稿，结尾是中文"));
    assert!(settings.popup.is_none(), "窗收起来，交给编辑器");
    // 编辑器没取回来：窗照原样放回去，状态行说为什么。
    settings.sheet_back(None, Some("没取回来".into()));
    assert_eq!(sheet_text(&settings).as_deref(), Some("草稿，结尾是中文"));
    assert_eq!(settings.status, Some(("没取回来".to_string(), Tone::Bad)));
    settings.editing = None;
    settings.key(ctrl('g'));
    settings.sheet_back(Some("编辑器里写的长文\n第二段🙂\n\n"), None);
    assert_eq!(
        sheet_text(&settings).as_deref(),
        Some("编辑器里写的长文\n第二段🙂"),
        "写回来的放回窗里（末尾的空白去掉），接着写"
    );
    press(&mut settings, KeyCode::Esc);
    assert_eq!(
        std::fs::read_to_string(paths.config.join("prompt.md")).unwrap(),
        "编辑器里写的长文\n第二段🙂"
    );
}
