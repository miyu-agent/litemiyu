//! 大段粘贴发出去以后在界面里留几份（2026-12-01 帮手一百一十七）：输入历史里的、正文里那一块、没发出去时放回输入框的那一份
//! 共用同一块，不各拷一份；发出去的全文、正文里写的字照旧。

use crate::app::App;
use crate::config::Config;
use crate::core::Core;
use crate::input::PasteRule;
use crate::term::event::{KeyCode, KeyEvent, KeyModifiers};

#[test]
fn a_big_paste_sent_is_held_once_in_the_ui() {
    let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), Core::idle());
    app.typing.input.set_paste_rule(PasteRule {
        lines: 10,
        chars: 800,
        label: "[已粘贴 {lines} 行]".into(),
    });
    let mut body = String::new();
    let mut n = 0;
    while body.len() < 600 * 1024 {
        body.push_str(&format!("{n:06} 中文的一段字 👍🏽\n"));
        n += 1;
    }
    body.push_str("最后一行🙂");
    app.typing.input.editor.insert("看看这一大段：");
    app.paste(&body);
    let held = app.typing.input.draft().blocks[0].text.as_ptr();
    let taken = app.typing.input.editor.take_draft();
    app.submit(taken);
    let said = &app.talk.transcript.entries[0];
    assert_eq!(said.text, format!("看看这一大段：[已粘贴 {} 行]", n + 1));
    assert_eq!(&*said.pasted[0].full, body.as_str(), "块里是原文");
    assert_eq!(said.pasted[0].full.as_ptr(), held, "正文里那一块共用");
    let unsent = app.talk.unsent.as_ref().and_then(|u| u.draft.as_ref());
    assert_eq!(
        unsent.map(|d| d.blocks[0].text.as_ptr()),
        Some(held),
        "没发出去时放回的那一份共用"
    );
    app.typing
        .input
        .key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    let recalled = app.typing.input.draft();
    assert_eq!(recalled.blocks[0].text.as_ptr(), held, "输入历史里的共用");
    assert_eq!(recalled.expand(), format!("看看这一大段：{body}"));
}
