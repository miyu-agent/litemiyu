//! kitty 键盘协议和 fixterms 的 `CSI … u`（照 crossterm 0.29 `parse.rs` 的 `parse_csi_u_encoded_key_code`、
//! `translate_functional_key_code` 搬）。

use super::event::{KeyCode, KeyEvent, KeyEventState, KeyModifiers, MediaKeyCode, ModifierKeyCode};
use super::parse::{Bad, Parsed, key, middle, modifiers_kind_state, next_parsed};

/// `CSI 码:换档的码 ; 修饰键:按下松开 u`：fixterms 的 `CSI u` 和 kitty 键盘协议。
pub(super) fn parse_csi_u_encoded_key_code(buffer: &[u8], raw: bool) -> Parsed {
    let mut split = middle(buffer, 2)?.split(';');
    let mut codepoints = split.next().ok_or(Bad)?.split(':');
    let codepoint = next_parsed::<u32>(&mut codepoints)?;
    let (mut modifiers, kind, state_from_modifiers) = modifiers_kind_state(&mut split);
    let (mut code, state_from_code) = match functional_key_code(codepoint) {
        Some(found) => found,
        None => {
            let c = char::from_u32(codepoint).ok_or(Bad)?;
            let code = match c {
                '\x1b' => KeyCode::Esc,
                '\r' => KeyCode::Enter,
                '\n' if !raw => KeyCode::Enter,
                '\t' if modifiers.contains(KeyModifiers::SHIFT) => KeyCode::BackTab,
                '\t' => KeyCode::Tab,
                '\x7f' => KeyCode::Backspace,
                _ => KeyCode::Char(c),
            };
            (code, KeyEventState::empty())
        }
    };
    // 单按一个修饰键的，那个修饰键也算按着。
    if let KeyCode::Modifier(pressed) = code {
        let flag = match pressed {
            ModifierKeyCode::LeftAlt | ModifierKeyCode::RightAlt => Some(KeyModifiers::ALT),
            ModifierKeyCode::LeftControl | ModifierKeyCode::RightControl => {
                Some(KeyModifiers::CONTROL)
            }
            ModifierKeyCode::LeftShift | ModifierKeyCode::RightShift => Some(KeyModifiers::SHIFT),
            ModifierKeyCode::LeftSuper | ModifierKeyCode::RightSuper => Some(KeyModifiers::SUPER),
            ModifierKeyCode::LeftHyper | ModifierKeyCode::RightHyper => Some(KeyModifiers::HYPER),
            ModifierKeyCode::LeftMeta | ModifierKeyCode::RightMeta => Some(KeyModifiers::META),
            ModifierKeyCode::IsoLevel3Shift | ModifierKeyCode::IsoLevel5Shift => None,
        };
        if let Some(flag) = flag {
            modifiers.insert(flag);
        }
    }
    // 报了换档以后的字（「报备用键」那一档）：换成那个字，去掉 Shift。
    if modifiers.contains(KeyModifiers::SHIFT)
        && let Some(shifted) = codepoints
            .next()
            .and_then(|codepoint| codepoint.parse::<u32>().ok())
            .and_then(char::from_u32)
    {
        code = KeyCode::Char(shifted);
        modifiers.remove(KeyModifiers::SHIFT);
    }
    key(KeyEvent::new_with_kind_and_state(
        code,
        modifiers,
        kind,
        state_from_code | state_from_modifiers,
    ))
}

/// kitty 键盘协议里私用区的码：小键盘、锁、F13 以后、媒体键、单按的修饰键。
fn functional_key_code(codepoint: u32) -> Option<(KeyCode, KeyEventState)> {
    let keypad = match codepoint {
        57399..=57408 => Some(KeyCode::Char(char::from_digit(codepoint - 57399, 10)?)),
        57409 => Some(KeyCode::Char('.')),
        57410 => Some(KeyCode::Char('/')),
        57411 => Some(KeyCode::Char('*')),
        57412 => Some(KeyCode::Char('-')),
        57413 => Some(KeyCode::Char('+')),
        57414 => Some(KeyCode::Enter),
        57415 => Some(KeyCode::Char('=')),
        57416 => Some(KeyCode::Char(',')),
        57417 => Some(KeyCode::Left),
        57418 => Some(KeyCode::Right),
        57419 => Some(KeyCode::Up),
        57420 => Some(KeyCode::Down),
        57421 => Some(KeyCode::PageUp),
        57422 => Some(KeyCode::PageDown),
        57423 => Some(KeyCode::Home),
        57424 => Some(KeyCode::End),
        57425 => Some(KeyCode::Insert),
        57426 => Some(KeyCode::Delete),
        57427 => Some(KeyCode::KeypadBegin),
        _ => None,
    };
    if let Some(code) = keypad {
        return Some((code, KeyEventState::KEYPAD));
    }
    const MEDIA: [MediaKeyCode; 13] = [
        MediaKeyCode::Play,
        MediaKeyCode::Pause,
        MediaKeyCode::PlayPause,
        MediaKeyCode::Reverse,
        MediaKeyCode::Stop,
        MediaKeyCode::FastForward,
        MediaKeyCode::Rewind,
        MediaKeyCode::TrackNext,
        MediaKeyCode::TrackPrevious,
        MediaKeyCode::Record,
        MediaKeyCode::LowerVolume,
        MediaKeyCode::RaiseVolume,
        MediaKeyCode::MuteVolume,
    ];
    const MODIFIERS: [ModifierKeyCode; 14] = [
        ModifierKeyCode::LeftShift,
        ModifierKeyCode::LeftControl,
        ModifierKeyCode::LeftAlt,
        ModifierKeyCode::LeftSuper,
        ModifierKeyCode::LeftHyper,
        ModifierKeyCode::LeftMeta,
        ModifierKeyCode::RightShift,
        ModifierKeyCode::RightControl,
        ModifierKeyCode::RightAlt,
        ModifierKeyCode::RightSuper,
        ModifierKeyCode::RightHyper,
        ModifierKeyCode::RightMeta,
        ModifierKeyCode::IsoLevel3Shift,
        ModifierKeyCode::IsoLevel5Shift,
    ];
    let index = |from: u32| usize::try_from(codepoint - from).ok();
    let code = match codepoint {
        57358 => KeyCode::CapsLock,
        57359 => KeyCode::ScrollLock,
        57360 => KeyCode::NumLock,
        57361 => KeyCode::PrintScreen,
        57362 => KeyCode::Pause,
        57363 => KeyCode::Menu,
        57376..=57398 => KeyCode::F(u8::try_from(codepoint - 57376 + 13).ok()?),
        57428..=57440 => KeyCode::Media(MEDIA[index(57428)?]),
        57441..=57454 => KeyCode::Modifier(MODIFIERS[index(57441)?]),
        _ => return None,
    };
    Some((code, KeyEventState::empty()))
}
