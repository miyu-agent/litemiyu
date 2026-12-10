//! 解析器（续）：鼠标、粘贴、焦点、终端的回话、认不出的，和事件比较的规矩。

use super::{ALT, CTRL, NONE, SHIFT, chars, events, key, plain, reads};
use crate::term::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use crate::term::parse::{Internal, Parser};

fn mouse(kind: MouseEventKind, column: u16, row: u16, modifiers: KeyModifiers) -> Event {
    Event::Mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers,
    })
}

const LEFT: MouseButton = MouseButton::Left;

#[test]
fn sgr_mouse_press_release_drag_and_move() {
    use MouseEventKind::{Down, Drag, Moved, Up};
    assert_eq!(events(b"\x1b[<0;20;10M"), [mouse(Down(LEFT), 19, 9, NONE)]);
    assert_eq!(events(b"\x1b[<0;20;10m"), [mouse(Up(LEFT), 19, 9, NONE)]);
    assert_eq!(events(b"\x1b[<0;20;10;M"), [mouse(Down(LEFT), 19, 9, NONE)]);
    assert_eq!(
        events(b"\x1b[<1;1;1M"),
        [mouse(Down(MouseButton::Middle), 0, 0, NONE)]
    );
    assert_eq!(
        events(b"\x1b[<2;1;1m"),
        [mouse(Up(MouseButton::Right), 0, 0, NONE)]
    );
    assert_eq!(events(b"\x1b[<3;1;1M"), [mouse(Up(LEFT), 0, 0, NONE)]);
    assert_eq!(events(b"\x1b[<32;5;6M"), [mouse(Drag(LEFT), 4, 5, NONE)]);
    assert_eq!(
        events(b"\x1b[<34;5;6M"),
        [mouse(Drag(MouseButton::Right), 4, 5, NONE)]
    );
    assert_eq!(events(b"\x1b[<35;5;6M"), [mouse(Moved, 4, 5, NONE)]);
}

#[test]
fn sgr_mouse_wheel_and_modifiers() {
    use MouseEventKind::{Down, ScrollDown, ScrollLeft, ScrollRight, ScrollUp};
    assert_eq!(events(b"\x1b[<64;3;4M"), [mouse(ScrollUp, 2, 3, NONE)]);
    assert_eq!(events(b"\x1b[<65;3;4M"), [mouse(ScrollDown, 2, 3, NONE)]);
    assert_eq!(events(b"\x1b[<66;3;4M"), [mouse(ScrollLeft, 2, 3, NONE)]);
    assert_eq!(events(b"\x1b[<67;3;4M"), [mouse(ScrollRight, 2, 3, NONE)]);
    assert_eq!(events(b"\x1b[<4;1;1M"), [mouse(Down(LEFT), 0, 0, SHIFT)]);
    assert_eq!(events(b"\x1b[<8;1;1M"), [mouse(Down(LEFT), 0, 0, ALT)]);
    assert_eq!(events(b"\x1b[<16;1;1M"), [mouse(Down(LEFT), 0, 0, CTRL)]);
    assert_eq!(events(b"\x1b[<81;1;1M"), [mouse(ScrollDown, 0, 0, CTRL)]);
    assert_eq!(
        events(b"\x1b[<52;1;1M"),
        [mouse(MouseEventKind::Drag(LEFT), 0, 0, SHIFT | CTRL)]
    );
}

#[test]
fn sgr_mouse_in_pixels_split_reads_zero_and_unknown_buttons() {
    use MouseEventKind::Down;
    // 像素坐标（`?1016`）照样是数。
    assert_eq!(
        events(b"\x1b[<0;1500;800M"),
        [mouse(Down(LEFT), 1499, 799, NONE)]
    );
    assert_eq!(
        reads(&[b"\x1b[<0;2", b"0;10M"]),
        [Internal::Event(mouse(Down(LEFT), 19, 9, NONE))]
    );
    // 报 0 的绕回（crossterm 发版编出来的样子）。
    assert_eq!(
        events(b"\x1b[<0;0;0M"),
        [mouse(Down(LEFT), u16::MAX, u16::MAX, NONE)]
    );
    // 不认得的键（8 号以后）、不是数的：丢掉，后面照读。
    assert_eq!(events(b"\x1b[<128;1;1Ma"), chars("a"));
    assert_eq!(events(b"\x1b[<0;x;1Mb"), chars("b"));
}

#[test]
fn normal_and_rxvt_mouse() {
    use MouseEventKind::Down;
    assert_eq!(events(b"\x1b[M !\""), [mouse(Down(LEFT), 0, 1, NONE)]);
    assert_eq!(
        events(b"\x1b[M0\x60\x70"),
        [mouse(Down(LEFT), 63, 79, CTRL)]
    );
    assert_eq!(
        reads(&[b"\x1b[M ", b"!\""]),
        [Internal::Event(mouse(Down(LEFT), 0, 1, NONE))]
    );
    assert_eq!(
        events(b"\x1b[32;30;40;M"),
        [mouse(Down(LEFT), 29, 39, NONE)]
    );
    assert_eq!(
        events(b"\x1b[96;1;1M"),
        [mouse(MouseEventKind::ScrollUp, 0, 0, NONE)]
    );
}

#[test]
fn bracketed_paste_whole_split_with_escapes_inside_and_lossy() {
    assert_eq!(
        events(b"\x1b[200~hello\nworld\x1b[201~"),
        [Event::Paste("hello\nworld".into())]
    );
    assert_eq!(
        reads(&[b"\x1b[20", b"0~he", b"llo\x1b[20", b"1~"]),
        [Internal::Event(Event::Paste("hello".into()))]
    );
    assert_eq!(
        events(b"\x1b[200~o\x1b[2D\x1b[201~"),
        [Event::Paste("o\x1b[2D".into())]
    );
    assert_eq!(events(b"\x1b[200~\x1b[201~"), [Event::Paste(String::new())]);
    assert_eq!(
        events(b"\x1b[200~a\xffb\x1b[201~"),
        [Event::Paste("a\u{fffd}b".into())]
    );
    assert_eq!(
        events(b"\x1b[200~x\x1b[201~y"),
        [Event::Paste("x".into()), plain(KeyCode::Char('y'))]
    );
    // 没收齐的一直攒着，不漏成按键。
    assert!(reads(&[b"\x1b[200~half"]).is_empty());
}

#[test]
fn a_long_paste_in_full_reads_does_not_end_on_an_escape() {
    let mut parser = Parser::default();
    parser.advance(b"ab\x1b", true, true);
    assert_eq!(parser.next_event(), Some(plain(KeyCode::Char('a'))));
    assert_eq!(parser.next_event(), Some(plain(KeyCode::Char('b'))));
    assert_eq!(parser.next_event(), None, "读满了的末尾 ESC 等下文");
    parser.advance(b"[B", false, true);
    assert_eq!(parser.next_event(), Some(plain(KeyCode::Down)));
}

#[test]
fn focus_in_and_out() {
    assert_eq!(
        events(b"\x1b[I\x1b[O"),
        [Event::FocusGained, Event::FocusLost]
    );
}

#[test]
fn terminal_answers_are_not_events() {
    assert_eq!(reads(&[b"\x1b[?0u"]), [Internal::KeyboardFlags]);
    assert_eq!(reads(&[b"\x1b[?15u"]), [Internal::KeyboardFlags]);
    assert_eq!(reads(&[b"\x1b[?62;22c"]), [Internal::DeviceAttributes]);
    assert_eq!(reads(&[b"\x1b[?1;2c"]), [Internal::DeviceAttributes]);
    // `CSI ? u` 太短，等着（同 crossterm）。
    assert!(reads(&[b"\x1b[?u"]).is_empty());
    assert!(events(b"\x1b[?0u\x1b[?62;22c").is_empty());
}

#[test]
fn an_unknown_question_mark_answer_swallows_input_until_a_u_or_c() {
    // 同 crossterm：`CSI ?` 开头的只认 `u`、`c` 结尾，别的一直攒着，跟着打的字也攒进去。
    assert!(reads(&[b"\x1b[?1;2$y", b"ab"]).is_empty());
    assert_eq!(
        reads(&[b"\x1b[?1;2$y", b"ab", b"c"]),
        [Internal::DeviceAttributes]
    );
}

#[test]
fn a_color_answer_reads_as_alt_bracket_then_characters_then_alt_backslash() {
    // `theme/answer.rs` 照这个样子认回话。
    let mut want = vec![key(KeyCode::Char(']'), ALT)];
    want.extend(chars("11;rgb:1a/1b/26"));
    want.push(key(KeyCode::Char('\\'), ALT));
    assert_eq!(events(b"\x1b]11;rgb:1a/1b/26\x1b\\"), want);
    // BEL 结尾的是 Ctrl+G。
    let bel = events(b"\x1b]10;rgb:c0/ca/f5\x07");
    assert_eq!(bel.last(), Some(&key(KeyCode::Char('g'), CTRL)));
}

#[test]
fn unknown_csi_is_dropped_and_reading_goes_on() {
    assert_eq!(events(b"\x1b[xy"), chars("y"));
    assert_eq!(events(b"\x1b[ z"), chars("z"));
    assert_eq!(events(b"\x1b[1;2;3;4;5Xw"), chars("w"));
}

#[test]
fn taking_an_answer_keeps_the_keys_around_it_in_order() {
    let mut parser = Parser::default();
    parser.advance(b"a\x1b[?0ub\x1b[?62cc", false, true);
    assert!(parser.has_event());
    assert_eq!(
        parser.take(|found| matches!(found, Internal::DeviceAttributes)),
        Some(Internal::DeviceAttributes)
    );
    assert_eq!(parser.next_event(), Some(plain(KeyCode::Char('a'))));
    // 排在前面的应答丢掉。
    assert_eq!(parser.next_event(), Some(plain(KeyCode::Char('b'))));
    assert_eq!(parser.next_event(), Some(plain(KeyCode::Char('c'))));
    assert!(!parser.has_event());
    parser.push(Event::Resize(80, 24));
    assert_eq!(parser.next_event(), Some(Event::Resize(80, 24)));
}

#[test]
fn keys_compare_with_case_and_shift_lined_up() {
    use std::hash::{BuildHasher, RandomState};
    let capital = KeyEvent::new(KeyCode::Char('A'), NONE);
    let shifted = KeyEvent::new(KeyCode::Char('a'), SHIFT);
    assert_eq!(capital, shifted);
    let state = RandomState::new();
    assert_eq!(state.hash_one(capital), state.hash_one(shifted));
    assert_ne!(capital, KeyEvent::new(KeyCode::Char('a'), NONE));
    assert_eq!(
        KeyEvent::from(KeyCode::Esc),
        KeyEvent::new(KeyCode::Esc, NONE)
    );
}

#[test]
fn modifier_flags_combine_subtract_and_print_like_bitflags() {
    assert_eq!((CTRL | SHIFT) - SHIFT, CTRL);
    assert!((CTRL | SHIFT).contains(CTRL));
    assert!(!(CTRL | SHIFT).contains(ALT));
    assert!((CTRL | SHIFT).intersects(ALT | CTRL));
    assert!(NONE.is_empty() && NONE == KeyModifiers::empty());
    assert_eq!(
        format!("{:?}", SHIFT | CTRL),
        "KeyModifiers(SHIFT | CONTROL)"
    );
    assert_eq!(format!("{NONE:?}"), "KeyModifiers(0x0)");
}

/// xterm 的 modifyOtherKeys（SM-4，`CSI 27 ; 修饰 ; 字码 ~`）：带 Ctrl、Alt、Shift 的键照修饰位认，同平常的编码、kitty 键盘协议
/// 认出来的一样；认不出的字码丢掉，后面的字照常，不漏成字。
#[test]
fn modify_other_keys_read_as_the_keys_they_are() {
    assert_eq!(events(b"\x1b[27;5;115~"), [key(KeyCode::Char('s'), CTRL)]);
    assert_eq!(events(b"\x1b[27;5;99~"), [key(KeyCode::Char('c'), CTRL)]);
    assert_eq!(events(b"\x1b[27;5;100~"), [key(KeyCode::Char('d'), CTRL)]);
    assert_eq!(events(b"\x1b[27;3;120~"), [key(KeyCode::Char('x'), ALT)]);
    assert_eq!(events(b"\x1b[27;2;13~"), [key(KeyCode::Enter, SHIFT)]);
    assert_eq!(events(b"\x1b[27;2;9~"), [key(KeyCode::BackTab, SHIFT)]);
    assert_eq!(events(b"\x1b[27;5;27~"), [key(KeyCode::Esc, CTRL)]);
    assert_eq!(events(b"\x1b[27;3;20013~"), [key(KeyCode::Char('中'), ALT)]);
    // 认不出的：字码是控制字符、超出范围、少一项。丢掉，后面的字照常。
    assert_eq!(
        events(b"\x1b[27;5;1~k\x1b[27;5;99999999999~j\x1b[27;5~l"),
        chars("kjl")
    );
    assert_eq!(events(b"\x1b[27;5;115~"), events(b"\x13"), "同平常的编码");
    assert_eq!(
        events(b"\x1b[27;5;115~"),
        events(b"\x1b[115;5u"),
        "同 kitty 键盘协议"
    );
}

/// TH-1：问颜色时跟着问的 DA1，回话只记一笔，不留给问键盘协议的那一头；欠的还完以后的 DA1 照旧留着。
#[test]
fn an_owed_device_answer_is_only_counted() {
    let mut parser = Parser::default();
    parser.owe_attributes();
    parser.advance("中\x1b[?62;22c🙂\x1b[?0u\x1b[?62c".as_bytes(), false, true);
    assert_eq!(parser.attributes_ended(), 1);
    assert_eq!(
        parser.take(|found| matches!(found, Internal::KeyboardFlags | Internal::DeviceAttributes)),
        Some(Internal::KeyboardFlags),
        "问键盘协议的那一头先看到协议的回话，不是问颜色的 DA1"
    );
    assert_eq!(
        parser.take(|found| matches!(found, Internal::DeviceAttributes)),
        Some(Internal::DeviceAttributes),
        "第二句 DA1 是问键盘协议的"
    );
    assert_eq!(parser.next_event(), Some(plain(KeyCode::Char('中'))));
    assert_eq!(parser.next_event(), Some(plain(KeyCode::Char('🙂'))));
    assert_eq!(parser.attributes_ended(), 1);
}
