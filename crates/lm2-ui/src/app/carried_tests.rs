//! 随请求发出、模型还没回字的话进了正文以后（QV-1），全屏界面几个按键照原来办：`Ctrl+C` 退回它、不撤这一轮；两下 `Esc` 不把它当成
//! 开这一轮的话撤掉；`/undo` 先退回它、不撤上一轮；`Ctrl+Enter` 只为还没发出的打断。排队区里只剩还没发出的。

use lm2_core::mpsc;

use crate::config::Config;
use crate::core::{Block, Command, Core, EndReason, Push, Update};
use crate::term::event::{Event, KeyCode, KeyEvent, KeyModifiers};

use super::super::App;

const A: &str = "先读一下 a.txt 🙂";
const B: &str = "不用做手机版，中文结尾";
const C: &str = "再补一句 🐍";

fn key(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
    app.handle(Event::Key(KeyEvent::new(code, modifiers)));
}

fn type_in(app: &mut App, text: &str) {
    for c in text.chars() {
        key(app, KeyCode::Char(c), KeyModifiers::NONE);
    }
}

fn enter(app: &mut App) {
    key(app, KeyCode::Enter, KeyModifiers::NONE);
}

fn sent(seen: u64) -> Update {
    Update::Push(Push::Sent {
        seen,
        changed: false,
        summary: false,
    })
}

/// 说 A 开了第 1 轮，第一次请求想了一下；回答时说了 B（第 3 条），下一次请求带上了它、一个字还没回。交回界面和它交给引擎的命令。
fn carried() -> (App, mpsc::Receiver<Command>) {
    let (core, commands) = Core::recording();
    let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), core);
    app.core(Update::Ready("会话-甲😀".to_string()));
    type_in(&mut app, A);
    enter(&mut app);
    for push in [
        Push::UserMessage(1),
        Push::TurnStarted(1, Some(1)),
        Push::Sent {
            seen: 1,
            changed: false,
            summary: false,
        },
        Push::Heard(1),
        Push::BlockStart {
            index: 0,
            block: Block::Reasoning,
        },
        Push::BlockEnd(0),
    ] {
        app.core(Update::Push(push));
    }
    type_in(&mut app, B);
    enter(&mut app);
    app.core(Update::Push(Push::UserMessage(3)));
    app.core(sent(3));
    commands.try_iter().for_each(drop);
    (app, commands)
}

fn interrupts(commands: &mpsc::Receiver<Command>) -> Vec<(bool, bool)> {
    commands
        .try_iter()
        .filter_map(|command| match command {
            Command::Interrupt { send, carried } => Some((send, carried)),
            _ => None,
        })
        .collect()
}

/// 正文里看得见的你说的话。
fn said(app: &App) -> Vec<String> {
    let t = &app.talk.transcript;
    t.entries
        .iter()
        .filter(|e| e.kind == crate::transcript::Kind::User && !e.queued && !e.hidden)
        .map(|e| e.text.clone())
        .collect()
}

#[test]
fn carried_words_are_in_the_conversation_not_the_queue_带上了的在正文里不在排队区() {
    let (app, _commands) = carried();
    assert_eq!(app.talk.transcript.queued().count(), 0, "排队区空了");
    assert_eq!(said(&app), [A, B]);
}

#[test]
fn ctrl_c_takes_carried_words_back_without_reverting_the_turn_ctrl_c退回带上的话不撤这一轮() {
    let (mut app, commands) = carried();
    key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(
        interrupts(&commands),
        [(false, false)],
        "照原来的 Ctrl+C：退回、打断"
    );
    assert!(app.talk.takeback.is_none(), "不是排着的话开的这一轮：不撤");
    // 核心退回了它（WD-1）：回到输入框，正文里撤掉。
    app.core(Update::Push(Push::Withdrawn(vec![3])));
    assert_eq!(app.typing.input.editor.text(), B);
    assert_eq!(said(&app), [A]);
    app.core(Update::Push(Push::TurnEnded(EndReason::Interrupted)));
    assert!(
        !commands.try_iter().any(|c| matches!(c, Command::Revert)),
        "这一轮结束了也不撤"
    );
}

#[test]
fn esc_esc_does_not_take_carried_words_for_the_opening_两下esc不把带上的话当成开轮的撤掉() {
    let (mut app, commands) = carried();
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(interrupts(&commands), [(true, false)], "打断，排着的接着发");
    assert!(app.talk.takeback.is_none(), "有随请求发出的话：不撤这一轮");
}

#[test]
fn undo_takes_back_carried_words_first_undo先退回带上的话() {
    let (mut app, commands) = carried();
    type_in(&mut app, "/undo");
    enter(&mut app);
    let sent: Vec<Command> = commands.try_iter().collect();
    assert!(
        sent.iter().any(|c| matches!(c, Command::Withdraw(None))),
        "退回最新的那一句：{sent:?}"
    );
    assert!(
        !sent.iter().any(|c| matches!(c, Command::Revert)),
        "不撤上一轮：{sent:?}"
    );
}

#[test]
fn ctrl_enter_interrupts_only_for_words_not_yet_sent_ctrl_enter只为没发出的打断() {
    let (mut app, commands) = carried();
    key(&mut app, KeyCode::Enter, KeyModifiers::CONTROL);
    assert!(interrupts(&commands).is_empty(), "都已经发出：不打断");
    // 又说了一句，还没被带上：排队区里只有它，`Ctrl+Enter` 打断、马上发（已经发出的一起由下一轮回应，`carried`）。
    type_in(&mut app, C);
    enter(&mut app);
    app.core(Update::Push(Push::UserMessage(5)));
    let queued: Vec<&str> = app
        .talk
        .transcript
        .queued()
        .map(|e| e.text.as_str())
        .collect();
    assert_eq!(queued, [C]);
    key(&mut app, KeyCode::Enter, KeyModifiers::CONTROL);
    assert_eq!(interrupts(&commands), [(true, true)]);
}
