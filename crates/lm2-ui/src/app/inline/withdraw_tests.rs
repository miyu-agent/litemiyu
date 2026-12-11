//! 「AI 还没开始做事」的判断（`withdraw.rs`，2026-12-02 帮手一百三十三）：正文一个字没出、一个工具没调的撤；只在等模型、只在想
//! 也算没开始；出了字、调了工具的不撤；有排着的话的照原来的 `Ctrl+C`。撤掉的那一句不放回输入框。

use lm2_core::mpsc;

use crate::config::Config;
use crate::core::{Block, Command, Core, EndReason, Push, Update};
use crate::input::Draft;
use crate::transcript::Starting;

use super::super::super::App;
use super::super::super::takeback::Takeback;

/// 开好了会话、发出去了一句打错的命令（还没开轮）；交回界面和它交给引擎的命令。
fn said() -> (App, mpsc::Receiver<Command>) {
    let (core, sent) = Core::recording();
    let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), core);
    app.core(Update::Ready("会话-甲😀".to_string()));
    app.say_inline(Draft::plain("gti status 打错了😀"));
    app.core(Update::Push(Push::UserMessage(1)));
    sent.try_iter().for_each(drop);
    (app, sent)
}

/// 开了轮（第 1 条开的第 1 轮）。
fn started() -> (App, mpsc::Receiver<Command>) {
    let (mut app, sent) = said();
    app.core(Update::Push(Push::TurnStarted(1, Some(1))));
    sent.try_iter().for_each(drop);
    (app, sent)
}

/// 第 `index` 块开头、接一段字。
fn block(app: &mut App, index: u64, block: Block, text: &str) {
    app.core(Update::Push(Push::BlockStart { index, block }));
    app.core(Update::Push(Push::Delta {
        index,
        text: text.to_string(),
    }));
}

fn interrupts(sent: &mpsc::Receiver<Command>) -> Vec<bool> {
    sent.try_iter()
        .filter_map(|command| match command {
            Command::Interrupt { send, .. } => Some(send),
            _ => None,
        })
        .collect()
}

#[test]
fn waiting_for_the_model_counts_as_not_started_and_the_turn_is_reverted_quietly_等模型时打断() {
    let (mut app, sent) = started();
    assert!(app.withdraw_untouched_inline(), "只在等模型：还没开始做事");
    // 打断照两下 `Esc` 发：排着的话（这里没有）不退回，开这一轮的那一句不被当成排着的退掉。
    assert_eq!(interrupts(&sent), [true]);
    assert!(app.taking_back_inline());
    app.core(Update::Push(Push::TurnEnded(EndReason::Interrupted)));
    app.quiet_takeback_inline();
    assert!(
        sent.try_iter().any(|c| matches!(c, Command::Revert)),
        "这一轮结束了发撤销"
    );
    assert!(app.reverting_inline());
    app.core(Update::Push(Push::Reverted {
        turns: vec![1],
        seq: 4,
        cause: None,
    }));
    app.core(Update::Undone {
        restore: false,
        undid: crate::compat::event::Undid::default(),
    });
    assert!(!app.taking_back_inline(), "撤完了");
    // 撤销成了的回应照 `/undo` 把那一句放回了输入框（全屏两下 `Esc` 也是这样放回的）；shell 里收回去。
    assert_eq!(app.typed_inline(), "gti status 打错了😀");
    app.withdrawn_inline(false);
    assert_eq!(
        app.typed_inline(),
        "",
        "撤掉的那一句不放回输入框（不回到命令行）"
    );
    assert_eq!(
        app.talk.transcript.session.as_deref(),
        Some("会话-甲😀"),
        "接在已有会话后面的不删会话"
    );
}

#[test]
fn words_typed_before_the_revert_stay_打断以前打的字留着() {
    let (mut app, _sent) = started();
    // 等模型的时候在输入那一行打了字、没按回车（答完要回到命令行上）。
    app.paste_inline("git status 中文😀");
    assert!(app.withdraw_untouched_inline());
    app.core(Update::Push(Push::TurnEnded(EndReason::Interrupted)));
    app.core(Update::Push(Push::Reverted {
        turns: vec![1],
        seq: 4,
        cause: None,
    }));
    app.core(Update::Undone {
        restore: false,
        undid: crate::compat::event::Undid::default(),
    });
    app.withdrawn_inline(false);
    assert_eq!(app.typed_inline(), "git status 中文😀");
}

#[test]
fn only_thinking_counts_as_not_started_只在想也算没开始() {
    let (mut app, sent) = started();
    block(&mut app, 0, Block::Reasoning, "先想一想要不要跑 git……🤔");
    // 回答那一块开了头、一个字都还没到：也算没开始。
    app.core(Update::Push(Push::BlockStart {
        index: 1,
        block: Block::Text,
    }));
    assert!(app.withdraw_untouched_inline());
    assert_eq!(interrupts(&sent), [true]);
}

#[test]
fn a_word_of_the_reply_counts_as_started_出了字的不撤() {
    let (mut app, sent) = started();
    block(&mut app, 0, Block::Reasoning, "想一想🤔");
    block(&mut app, 1, Block::Text, "你想敲的大概是 git😀");
    assert!(!app.withdraw_untouched_inline(), "说了字：已经开始做事");
    assert!(interrupts(&sent).is_empty(), "不是这种情形的什么都不发");
    assert!(!app.taking_back_inline());
}

#[test]
fn a_tool_call_counts_as_started_调了工具的不撤() {
    let (mut app, sent) = started();
    block(
        &mut app,
        0,
        Block::ToolCall("shell".into()),
        r#"{"command":"ls 中文😀"#,
    );
    assert!(!app.withdraw_untouched_inline(), "调了工具：已经开始做事");
    assert!(interrupts(&sent).is_empty());
}

#[test]
fn queued_words_keep_the_old_ctrl_c_有排着的话照原来办() {
    let (mut app, sent) = started();
    // 答话时回车插的一句：排着。
    app.say_inline(Draft::plain("顺便看看日期😀"));
    sent.try_iter().for_each(drop);
    assert!(!app.withdraw_untouched_inline());
    assert!(interrupts(&sent).is_empty());
}

#[test]
fn before_the_turn_starts_it_is_stopped_and_reverted_when_it_starts_还没开轮就记下() {
    let (mut app, sent) = said();
    assert_ne!(app.talk.transcript.starting, Starting::No, "在等开轮");
    assert!(app.withdraw_untouched_inline());
    assert_eq!(app.talk.transcript.starting, Starting::Stop);
    assert!(interrupts(&sent).is_empty(), "开轮以前不发打断");
    assert!(app.taking_back_inline());
    // 轮一开就打断（`takeback.rs` 的 `stop_started_turn`），那一句照全屏记着要放回；shell 里清掉。
    app.core(Update::Push(Push::TurnStarted(1, Some(1))));
    assert_eq!(interrupts(&sent), [true]);
    app.quiet_takeback_inline();
    assert!(matches!(
        &app.talk.takeback,
        Some(Takeback::Interrupting(_, back)) if back.is_empty()
    ));
}

#[test]
fn the_new_session_is_deleted_the_way_the_session_list_deletes_删会话走现成的路() {
    let (mut app, sent) = started();
    app.forget_session_inline();
    let commands: Vec<Command> = sent.try_iter().collect();
    let new = commands
        .iter()
        .position(|c| matches!(c, Command::New { preset: None }));
    let delete = commands
        .iter()
        .position(|c| matches!(c, Command::Delete(id) if id == "会话-甲😀"));
    assert!(
        matches!((new, delete), (Some(a), Some(b)) if a < b),
        "先回到新会话、再删：{commands:?}"
    );
    assert_eq!(app.talk.transcript.session, None, "下一句新开");
    assert!(app.talk.transcript.entries.is_empty());
    assert!(app.typing.notice.is_none(), "不弹「已删除」");
}

#[test]
fn the_interrupted_line_reads_like_the_one_the_turn_ends_with_收尾行同被打断时() {
    let (app, _sent) = started();
    let text: String = app
        .interrupted_inline(78)
        .iter()
        .flat_map(|line| line.spans.iter().map(|span| span.content.to_string()))
        .collect();
    assert!(
        text.contains(app.config.text().interrupted.as_str()),
        "{text:?}"
    );
}

#[test]
fn words_carried_by_a_request_keep_the_old_ctrl_c_带上了还没回字的话照原来办() {
    // QV-1：请求带上了的话进了正文，模型还没回字时它照旧退得回；`Ctrl+C` 照有排着的话办，不把它当成开这一轮的话撤这一轮。
    let (mut app, sent) = started();
    app.say_inline(Draft::plain("顺便看看日期，中文结尾"));
    app.core(Update::Push(Push::UserMessage(2)));
    app.core(Update::Push(Push::Sent {
        seen: 2,
        changed: false,
        summary: false,
    }));
    sent.try_iter().for_each(drop);
    assert_eq!(app.talk.transcript.queued().count(), 0, "进了正文");
    assert!(!app.withdraw_untouched_inline());
    assert!(interrupts(&sent).is_empty());
}
