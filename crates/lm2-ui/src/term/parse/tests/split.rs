//! 一次读不全的输入（KS-1，2026-12-07 帮手一百四十六）：拆在各个位置的转义序列、字、粘贴，接着读到的接着认，不漏成别的按键。

use std::time::{Duration, Instant};

use super::super::{Internal, Parser};
use crate::term::event::{Event, KeyCode, KeyEvent, KeyModifiers};

/// 一块块读进来（都没读满）；每读完一块看一眼到点的 `ESC`。`late` 为假时看的那一刻早于这一块到的时候（下文在时限以内到），
/// 为真时晚一秒（没有下文）；测试里不睡，机器忙也不变。交回认出来的事件。
fn split(chunks: &[&[u8]], late: bool) -> Vec<Event> {
    let wait = Duration::from_millis(30);
    let mut parser = Parser::default();
    let mut out = Vec::new();
    for chunk in chunks {
        let before = Instant::now();
        parser.advance(chunk, false, true);
        let at = match late {
            true => before + Duration::from_secs(1),
            false => before,
        };
        parser.expire(at, wait);
        while let Some(found) = parser.take(|_| true) {
            if let Internal::Event(event) = found {
                out.push(event);
            }
        }
    }
    out
}

#[test]
fn ctrl_enter_cut_after_its_escape_is_still_ctrl_enter() {
    let ctrl_enter = Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL));
    assert_eq!(
        split(&[b"\x1b", b"[13;5u"], false),
        [Event::Key(KeyEvent::new(
            KeyCode::Enter,
            KeyModifiers::CONTROL
        ))]
    );
    // 字后面跟着它、拆在 `ESC` 后面：字照常，`Ctrl+Enter` 照常。
    let mut want: Vec<Event> = "中文结尾🙂"
        .chars()
        .map(|c| Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)))
        .collect();
    want.push(ctrl_enter);
    assert_eq!(
        split(&["中文结尾🙂\x1b".as_bytes(), b"[13;5u"], false),
        want
    );
}

#[test]
fn a_lone_escape_with_nothing_after_it_is_escape_and_alt_keys_survive_a_cut() {
    // 到点还没有下文：`Esc`。
    assert_eq!(split(&[b"\x1b"], true), [Event::Key(KeyCode::Esc.into())]);
    // `Alt+x` 拆在中间：照旧是 `Alt+x`。
    assert_eq!(
        split(&[b"\x1b", b"x"], false),
        [Event::Key(KeyEvent::new(
            KeyCode::Char('x'),
            KeyModifiers::ALT
        ))]
    );
}

#[test]
fn a_sequence_cut_after_its_bracket_waits_for_the_rest() {
    // `ESC [` 到了、后面没到：本来就接着等（不靠时限）。
    assert_eq!(
        split(&[b"\x1b[", b"13;5u"], false),
        [Event::Key(KeyEvent::new(
            KeyCode::Enter,
            KeyModifiers::CONTROL
        ))]
    );
}

#[test]
fn a_character_cut_between_its_bytes_comes_whole() {
    // 中文、表情拆在字节中间：本来就接着等。
    let zhong = "中".as_bytes();
    let smile = "🙂".as_bytes();
    assert_eq!(
        split(&[&zhong[..1], &zhong[1..], &smile[..2], &smile[2..]], false),
        [
            Event::Key(KeyEvent::new(KeyCode::Char('中'), KeyModifiers::NONE)),
            Event::Key(KeyEvent::new(KeyCode::Char('🙂'), KeyModifiers::NONE)),
        ]
    );
}

#[test]
fn a_paste_cut_at_its_head_tail_and_escapes_comes_whole() {
    // 粘贴的头尾、里面的 `ESC` 拆在两次读之间（拆在头一个 `ESC` 后面的那一处原来会坏：成了 `Esc` 加一串字）。
    let pasted = Event::Paste("粘贴的字，结尾🙂".into());
    assert_eq!(
        split(
            &[
                b"\x1b",
                b"[200~",
                "粘贴的字，".as_bytes(),
                "结尾🙂\x1b".as_bytes(),
                b"[201~"
            ],
            false
        ),
        [pasted]
    );
}
