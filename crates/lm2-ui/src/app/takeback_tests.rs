//! 排着队、被退回输入框的 `!` 打头的话（2026-11-30 帮手九十七）：粘进来照话发出去的，退回来以后还是话，再回车照话发，不当命令跑；
//! 手打 `!` 跑的命令退回来还是命令。框里原来在跑命令的模式、退回来的是话的，也回到平常。

use crate::config::Config;
use crate::core::{Core, Push, Update};
use crate::term::event::{Event, KeyCode, KeyEvent, KeyModifiers};

use super::super::App;

fn app() -> App {
    let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), Core::idle());
    app.core(Update::Ready("主会话-甲😀".to_string()));
    // 在回答：这时发的话都排着。
    app.core(Update::Push(Push::TurnStarted(1, None)));
    app
}

fn press(app: &mut App, code: KeyCode) {
    app.handle(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
}

fn type_in(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

/// 刚发出去的那一句落了盘、序号是 `seq`，接着被退回（点那条排着的消息、Ctrl+C 打断都走这一条）。
fn withdraw(app: &mut App, seq: u64) {
    app.core(Update::Push(Push::UserMessage(seq)));
    app.core(Update::Push(Push::Withdrawn(vec![seq])));
}

/// 正文里最后一条你说的话是不是跑命令的。
fn last_is_shell(app: &App) -> bool {
    let last = app
        .talk
        .transcript
        .entries
        .iter()
        .rev()
        .find(|e| e.kind == crate::transcript::Kind::User)
        .expect("有一句你说的话");
    last.shell.is_some()
}

#[test]
fn a_pasted_bang_line_comes_back_as_words_and_is_sent_as_words_退回来的话还是话() {
    let mut app = app();
    app.handle(Event::Paste("!echo 粘的话 😀".to_string()));
    assert!(!app.typing.input.shell(), "粘进来的不进跑命令的模式");
    press(&mut app, KeyCode::Enter);
    assert!(!last_is_shell(&app), "照话发出去");
    withdraw(&mut app, 5);
    assert_eq!(app.typing.input.editor.text(), "!echo 粘的话 😀");
    assert!(!app.typing.input.shell(), "退回来的是话：不进跑命令的模式");
    press(&mut app, KeyCode::Enter);
    assert!(!last_is_shell(&app), "再回车照话发，不当命令跑");
}

#[test]
fn a_typed_command_comes_back_as_a_command_退回来的命令还是命令() {
    let mut app = app();
    type_in(&mut app, "!ls 目录😀");
    assert!(app.typing.input.shell(), "手打的 `!` 进跑命令的模式");
    press(&mut app, KeyCode::Enter);
    assert!(last_is_shell(&app), "照命令发出去");
    withdraw(&mut app, 5);
    assert_eq!(app.typing.input.editor.text(), "ls 目录😀");
    assert!(app.typing.input.shell(), "退回来的是命令：回到跑命令的模式");
}

#[test]
fn words_returned_into_an_empty_shell_box_leave_the_shell_mode_退回的话不留在命令模式() {
    let mut app = app();
    type_in(&mut app, "你好，接着说😀");
    press(&mut app, KeyCode::Enter);
    // 框里打了一个 `!`：空着、在跑命令的模式里，这时那句话被退回来。
    press(&mut app, KeyCode::Char('!'));
    assert!(app.typing.input.shell());
    withdraw(&mut app, 5);
    assert_eq!(app.typing.input.editor.text(), "你好，接着说😀");
    assert!(!app.typing.input.shell(), "退回来的是话：回到平常");
    press(&mut app, KeyCode::Enter);
    assert!(!last_is_shell(&app), "再回车照话发");
}

/// SH-8：开旧会话、收补发时，日志里以前的退回不再把那几句放回输入框（那时已经放回过，多半已经又发出去了）；开好以后的退回照旧放回。
#[test]
fn words_withdrawn_before_the_session_was_reopened_stay_out_of_the_box_重开会话不再放回() {
    let mut app = app();
    type_in(&mut app, "以前排着的话😀");
    press(&mut app, KeyCode::Enter);
    app.talk.opening = super::super::Opening::Filling("主会话-甲😀".to_string());
    withdraw(&mut app, 7);
    assert_eq!(
        app.typing.input.editor.text(),
        "",
        "补发里的退回不放回输入框"
    );
    app.talk.opening = super::super::Opening::None;
    type_in(&mut app, "现在排着的话");
    press(&mut app, KeyCode::Enter);
    withdraw(&mut app, 8);
    assert_eq!(
        app.typing.input.editor.text(),
        "现在排着的话",
        "开好以后退回的照旧放回"
    );
}
