//! 解析器：每一种写法各几条，期望照 crossterm 0.29 的认法（它自己的测试和源码对过）。

use super::{Internal, Parser};
use crate::term::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, MediaKeyCode,
    ModifierKeyCode,
};

/// 一次读到 `chunks` 里的每一块（都没读满），原始模式里认出来的。
fn reads(chunks: &[&[u8]]) -> Vec<Internal> {
    let mut parser = Parser::default();
    let mut out = Vec::new();
    for chunk in chunks {
        parser.advance(chunk, false, true);
        while let Some(found) = parser.take(|_| true) {
            out.push(found);
        }
    }
    out
}

/// 一次读到 `bytes` 认出来的事件。
fn events(bytes: &[u8]) -> Vec<Event> {
    reads(&[bytes])
        .into_iter()
        .filter_map(|found| match found {
            Internal::Event(event) => Some(event),
            _ => None,
        })
        .collect()
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> Event {
    Event::Key(KeyEvent::new(code, modifiers))
}

fn plain(code: KeyCode) -> Event {
    key(code, KeyModifiers::NONE)
}

fn kind(code: KeyCode, modifiers: KeyModifiers, kind: KeyEventKind) -> Event {
    Event::Key(KeyEvent::new_with_kind(code, modifiers, kind))
}

fn chars(text: &str) -> Vec<Event> {
    text.chars().map(|c| plain(KeyCode::Char(c))).collect()
}

const NONE: KeyModifiers = KeyModifiers::NONE;
const SHIFT: KeyModifiers = KeyModifiers::SHIFT;
const CTRL: KeyModifiers = KeyModifiers::CONTROL;
const ALT: KeyModifiers = KeyModifiers::ALT;

#[test]
fn characters_and_utf8_are_keys_and_capitals_carry_shift() {
    assert_eq!(events(b"a"), [plain(KeyCode::Char('a'))]);
    assert_eq!(events(b"A"), [key(KeyCode::Char('A'), SHIFT)]);
    assert_eq!(events("ñ中😀".as_bytes()), chars("ñ中😀"));
    // 大写的非 ASCII 字母也带 Shift。
    assert_eq!(events("Ž".as_bytes()), [key(KeyCode::Char('Ž'), SHIFT)]);
}

#[test]
fn a_character_split_over_two_reads_comes_out_once_whole() {
    let bytes = "中".as_bytes();
    assert!(reads(&[&bytes[..1]]).is_empty(), "差字节的等着");
    assert_eq!(
        reads(&[&bytes[..1], &bytes[1..]]),
        [Internal::Event(plain(KeyCode::Char('中')))]
    );
}

#[test]
fn bytes_that_are_not_utf8_are_dropped_and_what_follows_is_read() {
    assert_eq!(events(b"\xffa"), chars("a"));
    assert_eq!(events(b"\x80b"), chars("b"));
    // 头对、后面不对的：这一截丢掉，后面的字照读。
    assert_eq!(events(b"\xe4(x"), chars("x"));
}

#[test]
fn control_bytes_are_ctrl_keys_and_the_named_ones() {
    assert_eq!(events(b"\r"), [plain(KeyCode::Enter)]);
    assert_eq!(events(b"\t"), [plain(KeyCode::Tab)]);
    assert_eq!(events(b"\x7f"), [plain(KeyCode::Backspace)]);
    assert_eq!(events(b"\x01"), [key(KeyCode::Char('a'), CTRL)]);
    assert_eq!(events(b"\x08"), [key(KeyCode::Char('h'), CTRL)]);
    assert_eq!(events(b"\x1a"), [key(KeyCode::Char('z'), CTRL)]);
    assert_eq!(
        events(b"\x1c\x1f"),
        [key(KeyCode::Char('4'), CTRL), key(KeyCode::Char('7'), CTRL)]
    );
    assert_eq!(events(b"\x00"), [key(KeyCode::Char(' '), CTRL)]);
}

#[test]
fn a_newline_is_ctrl_j_in_raw_mode_and_enter_outside_it() {
    assert_eq!(events(b"\n"), [key(KeyCode::Char('j'), CTRL)]);
    let mut parser = Parser::default();
    parser.advance(b"\n", false, false);
    assert_eq!(parser.next_event(), Some(plain(KeyCode::Enter)));
}

#[test]
fn a_lone_escape_at_the_end_of_a_short_read_is_the_escape_key_once_nothing_follows() {
    // KS-1：先等下文，到点还没有的才是 `Esc`（原来当场交 `Esc`）。
    let wait = std::time::Duration::from_millis(30);
    let mut parser = Parser::default();
    parser.advance(b"\x1b", false, true);
    assert_eq!(parser.next_event(), None, "先等下文");
    let due = parser.esc_due(wait).expect("等着");
    assert!(
        !parser.expire(due - std::time::Duration::from_millis(1), wait),
        "没到点"
    );
    assert_eq!(parser.next_event(), None);
    assert!(parser.expire(due, wait));
    assert_eq!(parser.next_event(), Some(plain(KeyCode::Esc)));
    assert_eq!(parser.esc_due(wait), None, "交过了不再等");
    // 读满了缓冲的，后面多半还有：等着。
    let mut parser = Parser::default();
    parser.advance(b"\x1b", true, true);
    assert_eq!(parser.next_event(), None);
    parser.advance(b"[A", false, true);
    assert_eq!(parser.next_event(), Some(plain(KeyCode::Up)));
}

#[test]
fn an_escape_sequence_cut_after_its_escape_waits_for_the_rest() {
    // KS-1：`ESC` 落在一次读的末尾先不判，下一次读到的接着认（原来同 crossterm 当场交 `Esc`，后面的当字）。
    assert_eq!(
        reads(&[b"\x1b", b"[A"]),
        [Internal::Event(plain(KeyCode::Up))]
    );
}

#[test]
fn a_sequence_cut_later_waits_for_the_rest() {
    assert_eq!(
        reads(&[b"\x1b[", b"1;5", b"A"]),
        [Internal::Event(key(KeyCode::Up, CTRL))]
    );
    assert_eq!(
        reads(&[b"\x1bO", b"P"]),
        [Internal::Event(plain(KeyCode::F(1)))]
    );
}

#[test]
fn escape_before_a_key_is_alt_and_two_escapes_are_one_escape() {
    assert_eq!(events(b"\x1bc"), [key(KeyCode::Char('c'), ALT)]);
    assert_eq!(events(b"\x1bH"), [key(KeyCode::Char('H'), ALT | SHIFT)]);
    assert_eq!(events(b"\x1b\x14"), [key(KeyCode::Char('t'), ALT | CTRL)]);
    assert_eq!(events(b"\x1b\r"), [key(KeyCode::Enter, ALT)]);
    assert_eq!(events(b"\x1b\x7f"), [key(KeyCode::Backspace, ALT)]);
    assert_eq!(events("\x1b中".as_bytes()), [key(KeyCode::Char('中'), ALT)]);
    assert_eq!(events(b"\x1b\x1b"), [plain(KeyCode::Esc)]);
    assert_eq!(
        events(b"\x1b\x1bx"),
        [plain(KeyCode::Esc), plain(KeyCode::Char('x'))]
    );
}

#[test]
fn ss3_arrows_home_end_and_f1_to_f4() {
    assert_eq!(
        events(b"\x1bOA\x1bOB\x1bOC\x1bOD"),
        [
            plain(KeyCode::Up),
            plain(KeyCode::Down),
            plain(KeyCode::Right),
            plain(KeyCode::Left)
        ]
    );
    assert_eq!(
        events(b"\x1bOH\x1bOF"),
        [plain(KeyCode::Home), plain(KeyCode::End)]
    );
    assert_eq!(
        events(b"\x1bOP\x1bOS"),
        [plain(KeyCode::F(1)), plain(KeyCode::F(4))]
    );
    // 认不出的 SS3 整截丢掉。
    assert_eq!(events(b"\x1bOxy"), chars("y"));
}

#[test]
fn csi_arrows_home_end_backtab_and_short_function_keys() {
    assert_eq!(
        events(b"\x1b[A\x1b[B\x1b[C\x1b[D"),
        [
            plain(KeyCode::Up),
            plain(KeyCode::Down),
            plain(KeyCode::Right),
            plain(KeyCode::Left)
        ]
    );
    assert_eq!(
        events(b"\x1b[H\x1b[F"),
        [plain(KeyCode::Home), plain(KeyCode::End)]
    );
    assert_eq!(events(b"\x1b[Z"), [key(KeyCode::BackTab, SHIFT)]);
    assert_eq!(
        events(b"\x1b[P\x1b[Q\x1b[S"),
        [
            plain(KeyCode::F(1)),
            plain(KeyCode::F(2)),
            plain(KeyCode::F(4))
        ]
    );
    // Linux 控制台的 F1–F5。
    assert_eq!(
        events(b"\x1b[[A\x1b[[E"),
        [plain(KeyCode::F(1)), plain(KeyCode::F(5))]
    );
    assert_eq!(events(b"\x1b[[Zq"), chars("q"));
}

#[test]
fn csi_keys_with_modifiers_and_event_kinds() {
    assert_eq!(events(b"\x1b[1;5A"), [key(KeyCode::Up, CTRL)]);
    assert_eq!(events(b"\x1b[1;3D"), [key(KeyCode::Left, ALT)]);
    assert_eq!(events(b"\x1b[1;2H"), [key(KeyCode::Home, SHIFT)]);
    assert_eq!(
        events(b"\x1b[1;8F"),
        [key(KeyCode::End, SHIFT | ALT | CTRL)]
    );
    assert_eq!(events(b"\x1b[1;5P"), [key(KeyCode::F(1), CTRL)]);
    // 只写了一个数的：倒数第二个字节当修饰键（crossterm 的测试 `\x1B[2D`）。
    assert_eq!(events(b"\x1b[2D"), [key(KeyCode::Left, SHIFT)]);
    assert_eq!(
        events(b"\x1b[1;1:3B"),
        [kind(KeyCode::Down, NONE, KeyEventKind::Release)]
    );
    assert_eq!(
        events(b"\x1b[1;5:2C"),
        [kind(KeyCode::Right, CTRL, KeyEventKind::Repeat)]
    );
    // `CSI ;` 一到就认不出（crossterm 一个字节一个字节喂时也是这样），后面的当普通的字。
    assert_eq!(
        events(b"\x1b[;5A"),
        [plain(KeyCode::Char('5')), key(KeyCode::Char('A'), SHIFT)]
    );
    // 结尾认不出的整截丢掉。
    assert_eq!(events(b"\x1b[1;5Xz"), chars("z"));
}

#[test]
fn ctrl_f3_reads_as_a_cursor_report_and_is_not_a_key() {
    // 同 crossterm：`CSI 1 ; 5 R` 和光标位置的回话一模一样，当回话、不交给界面。
    assert_eq!(reads(&[b"\x1b[1;5R"]), [Internal::Cursor]);
    assert_eq!(reads(&[b"\x1b[20;10R"]), [Internal::Cursor]);
    assert!(events(b"\x1b[1;5R").is_empty());
}

#[test]
fn tilde_keys_insert_delete_pages_and_function_keys() {
    assert_eq!(
        events(b"\x1b[2~\x1b[3~"),
        [plain(KeyCode::Insert), plain(KeyCode::Delete)]
    );
    assert_eq!(
        events(b"\x1b[1~\x1b[7~\x1b[4~\x1b[8~"),
        [
            plain(KeyCode::Home),
            plain(KeyCode::Home),
            plain(KeyCode::End),
            plain(KeyCode::End)
        ]
    );
    assert_eq!(
        events(b"\x1b[5~\x1b[6~"),
        [plain(KeyCode::PageUp), plain(KeyCode::PageDown)]
    );
    assert_eq!(
        events(b"\x1b[11~\x1b[15~\x1b[17~\x1b[24~\x1b[34~"),
        [
            plain(KeyCode::F(1)),
            plain(KeyCode::F(5)),
            plain(KeyCode::F(6)),
            plain(KeyCode::F(12)),
            // 照 crossterm 的换算：31–34 是 F14–F17。
            plain(KeyCode::F(17))
        ]
    );
    assert_eq!(events(b"\x1b[6;5~"), [key(KeyCode::PageDown, CTRL)]);
    assert_eq!(
        events(b"\x1b[5;1:3~"),
        [kind(KeyCode::PageUp, NONE, KeyEventKind::Release)]
    );
    assert_eq!(events(b"\x1b[3;2~"), [key(KeyCode::Delete, SHIFT)]);
    // 没有的号丢掉。
    assert_eq!(events(b"\x1b[99~k\x1b[16~j"), chars("kj"));
}

/// `Ctrl+S`（PK-1：`/model`、`/effort`、`/preset` 里「只切换」）：平常的终端、tmux（不开 extended-keys）送 `0x13`；kitty 键盘协议
/// 开着时送 `CSI 115;5u`。两种都认成 `Ctrl` 加 `s`（原始模式关了 IXON，终端不拦）。
#[test]
fn ctrl_s_reads_the_same_from_a_plain_terminal_tmux_and_the_kitty_protocol() {
    let ctrl_s = || key(KeyCode::Char('s'), CTRL);
    assert_eq!(events(b"\x13"), [ctrl_s()]);
    assert_eq!(events(b"\x1b[115;5u"), [ctrl_s()]);
}

#[test]
fn kitty_keys_with_modifiers() {
    assert_eq!(events(b"\x1b[13;2u"), [key(KeyCode::Enter, SHIFT)]);
    assert_eq!(events(b"\x1b[99;5u"), [key(KeyCode::Char('c'), CTRL)]);
    assert_eq!(events(b"\x1b[97;3u"), [key(KeyCode::Char('a'), ALT)]);
    assert_eq!(events(b"\x1b[97;7u"), [key(KeyCode::Char('a'), ALT | CTRL)]);
    assert_eq!(events(b"\x1b[27u"), [plain(KeyCode::Esc)]);
    assert_eq!(events(b"\x1b[127u"), [plain(KeyCode::Backspace)]);
    assert_eq!(events(b"\x1b[9u"), [plain(KeyCode::Tab)]);
    assert_eq!(events(b"\x1b[9;2u"), [key(KeyCode::BackTab, SHIFT)]);
    assert_eq!(
        events(b"\x1b[97;9u"),
        [key(KeyCode::Char('a'), KeyModifiers::SUPER)]
    );
    assert_eq!(
        events(b"\x1b[97;17u"),
        [key(KeyCode::Char('a'), KeyModifiers::HYPER)]
    );
    assert_eq!(
        events(b"\x1b[97;33u"),
        [key(KeyCode::Char('a'), KeyModifiers::META)]
    );
    // 原始模式里码 10 不是回车，是那个字本身。
    assert_eq!(events(b"\x1b[10u"), [plain(KeyCode::Char('\n'))]);
}

#[test]
fn kitty_press_repeat_and_release() {
    assert_eq!(
        events(b"\x1b[97;1u\x1b[97;1:1u"),
        [plain(KeyCode::Char('a')), plain(KeyCode::Char('a'))]
    );
    assert_eq!(events(b"\x1b[97;5:1u"), [key(KeyCode::Char('a'), CTRL)]);
    assert_eq!(
        events(b"\x1b[97;1:2u"),
        [kind(KeyCode::Char('a'), NONE, KeyEventKind::Repeat)]
    );
    assert_eq!(
        events(b"\x1b[97;1:3u"),
        [kind(KeyCode::Char('a'), NONE, KeyEventKind::Release)]
    );
    // 不认得的种类当按下。
    assert_eq!(events(b"\x1b[97;1:9u"), [plain(KeyCode::Char('a'))]);
}

#[test]
fn kitty_keypad_locks_function_media_and_modifier_keys() {
    let with = |code, modifiers, state| {
        Event::Key(KeyEvent::new_with_kind_and_state(
            code,
            modifiers,
            KeyEventKind::Press,
            state,
        ))
    };
    assert_eq!(
        events(b"\x1b[57399u"),
        [with(KeyCode::Char('0'), NONE, KeyEventState::KEYPAD)]
    );
    assert_eq!(
        events(b"\x1b[57419u"),
        [with(KeyCode::Up, NONE, KeyEventState::KEYPAD)]
    );
    assert_eq!(
        events(b"\x1b[57414u"),
        [with(KeyCode::Enter, NONE, KeyEventState::KEYPAD)]
    );
    assert_eq!(events(b"\x1b[57358u"), [plain(KeyCode::CapsLock)]);
    assert_eq!(
        events(b"\x1b[57376u\x1b[57398u"),
        [plain(KeyCode::F(13)), plain(KeyCode::F(35))]
    );
    assert_eq!(
        events(b"\x1b[57428u"),
        [plain(KeyCode::Media(MediaKeyCode::Play))]
    );
    assert_eq!(
        events(b"\x1b[57440u"),
        [plain(KeyCode::Media(MediaKeyCode::MuteVolume))]
    );
    // 单按一个修饰键，那个修饰键也算按着。
    assert_eq!(
        events(b"\x1b[57441u"),
        [key(KeyCode::Modifier(ModifierKeyCode::LeftShift), SHIFT)]
    );
    assert_eq!(
        events(b"\x1b[57449;3:3u"),
        [kind(
            KeyCode::Modifier(ModifierKeyCode::RightAlt),
            ALT,
            KeyEventKind::Release
        )]
    );
    assert_eq!(
        events(b"\x1b[57453u"),
        [plain(KeyCode::Modifier(ModifierKeyCode::IsoLevel3Shift))]
    );
    // 大写锁、数字锁记在状态里。
    assert_eq!(
        events(b"\x1b[97;65u"),
        [with(KeyCode::Char('a'), NONE, KeyEventState::CAPS_LOCK)]
    );
    assert_eq!(
        events(b"\x1b[49;129u"),
        [with(KeyCode::Char('1'), NONE, KeyEventState::NUM_LOCK)]
    );
}

#[test]
fn kitty_shifted_alternate_key_replaces_the_key_and_drops_shift() {
    assert_eq!(events(b"\x1b[57:40;4u"), [key(KeyCode::Char('('), ALT)]);
    assert_eq!(events(b"\x1b[45:95;4u"), [key(KeyCode::Char('_'), ALT)]);
    // 没按 Shift 的不换。
    assert_eq!(events(b"\x1b[57:40;3u"), [key(KeyCode::Char('9'), ALT)]);
    // 码超出范围、不是字的丢掉。
    assert_eq!(events(b"\x1b[99999999999uw"), chars("w"));
    assert_eq!(events(b"\x1b[55296uv"), chars("v"));
}

mod more;
mod split;
