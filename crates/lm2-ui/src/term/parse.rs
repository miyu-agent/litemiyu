//! 从终端读到的字节认成事件：照 crossterm 0.29 `event/sys/unix/parse.rs` 一条条搬，认法、认不出时怎么办都同它。
//!
//! 一个字节一个字节喂进来（[`Parser::advance`]），每喂一个就拿攒着的这一截从头认一遍：认出了交出去、清空；还差字节的
//! 接着攒；认不出的这一截丢掉（不交成按键），从下一个字节重新认。
//!
//! 单独的 `Esc` 靠等一会儿认（KS-1，2026-12-07 帮手一百四十六）：一次读到的末尾是单独一个 `ESC` 的先不判，留着等后面的字节；
//! 到点（[`Parser::expire`]）还没有下文才是人按的 `Esc`，有下文的照转义的开头接着认。原来同 crossterm 不等：转义序列在 `ESC`
//! 后面断开、分两次读到的（慢的 ssh、忙的机器），前一半成了 `Esc`，后一半当字打进输入框（`Ctrl+Enter` 的 `\x1b[13;5u` 隔
//! 1 毫秒到就这样）。等多久由读的一头定（`source.rs` 的 `esc_wait`）。

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

/// 认出来的：界面要的事件，或者终端回的应答（只有问键盘协议时才看，别的时候丢掉）。
#[derive(Debug, PartialEq, Eq)]
pub enum Internal {
    /// 界面要的事件。
    Event(Event),
    /// 光标位置的应答（`CSI 行 ; 列 R`）：界面不问它，读到了丢掉。
    Cursor,
    /// 终端认 kitty 键盘协议（`CSI ? 档 u`）。
    KeyboardFlags,
    /// 设备属性的应答（DA1，`CSI ? … c`）。
    DeviceAttributes,
}

/// 认不出：攒着的这一截丢掉。
#[derive(Debug, PartialEq, Eq)]
pub struct Bad;

/// 认一截的结果：认出了、还差字节（`None`）、认不出。
pub(super) type Parsed = Result<Option<Internal>, Bad>;

/// 攒着认到一半的字节，和认出来还没取走的。
#[derive(Debug, Default)]
pub struct Parser {
    buffer: Vec<u8>,
    out: VecDeque<Internal>,
    /// 问颜色时跟着问了 DA1、还没等到回话的句数（[`Parser::owe_attributes`]）：终端照问的先后答，接下来的这几句 DA1 是它们的。
    owed: u32,
    /// 问颜色的那几句 DA1 一共到了几句：到了就是终端把颜色那一轮答完了（答了的颜色都排在它前面）。
    ended: u64,
    /// 攒着的只有一个 `ESC`（一次读到的末尾）：它是什么时候到的，到点还没有下文的是 `Esc`（[`Parser::expire`]）。
    lone_esc: Option<Instant>,
}

/// 攒着的字节放空以后，容量超过这么多的还掉（大段粘贴以后不一直占着）。
const KEEP: usize = 1024;

impl Parser {
    /// 喂一次读到的字节。`more`：这一次读满了缓冲（后面多半还有）；`raw`：终端在原始模式（`\n` 是 Ctrl+J 不是回车）。
    pub fn advance(&mut self, bytes: &[u8], more: bool, raw: bool) {
        if bytes.is_empty() {
            return;
        }
        // 下文到了：留着的 `ESC` 接着认。
        self.lone_esc = None;
        for (index, byte) in bytes.iter().enumerate() {
            self.buffer.push(*byte);
            // 末尾单独一个 `ESC`：先不判，等下文（到点没有的由 [`Parser::expire`] 交成 `Esc`）。
            let more = index + 1 < bytes.len() || more || self.buffer == [ESC];
            match parse_event(&self.buffer, more, raw) {
                Ok(None) => continue,
                // 问颜色时跟着问的 DA1：只记一笔，不留给问键盘协议的那一头（`source.rs` 的 `query_keyboard`）认错。
                Ok(Some(Internal::DeviceAttributes)) if self.owed > 0 => {
                    self.owed -= 1;
                    self.ended += 1;
                }
                Ok(Some(found)) => self.out.push_back(found),
                Err(Bad) => {}
            }
            self.buffer.clear();
            if self.buffer.capacity() > KEEP {
                self.buffer = Vec::new();
            }
        }
        if self.buffer == [ESC] {
            self.lone_esc = Some(Instant::now());
        }
    }

    /// 留着的单独一个 `ESC` 等到什么时候（`wait` 是等多久）；没有留着的是 `None`。
    pub fn esc_due(&self, wait: Duration) -> Option<Instant> {
        self.lone_esc
            .filter(|_| self.buffer == [ESC])
            .map(|at| at + wait)
    }

    /// 到了 `now` 还没有下文的那个 `ESC` 交成 `Esc`；交了的交回真。
    pub fn expire(&mut self, now: Instant, wait: Duration) -> bool {
        if self.esc_due(wait).is_none_or(|due| now < due) {
            return false;
        }
        self.buffer.clear();
        self.lone_esc = None;
        self.out
            .push_back(Internal::Event(Event::Key(KeyCode::Esc.into())));
        true
    }

    /// 问颜色时跟着问了一句 DA1（写出问句以前调）。
    pub fn owe_attributes(&mut self) {
        self.owed += 1;
    }

    /// 问颜色时跟着问的 DA1 到了几句。
    pub fn attributes_ended(&self) -> u64 {
        self.ended
    }

    /// 认出来的里头有界面要的事件。
    pub fn has_event(&self) -> bool {
        self.out
            .iter()
            .any(|found| matches!(found, Internal::Event(_)))
    }

    /// 取走最早的一件事件；排在它前面的应答丢掉。
    pub fn next_event(&mut self) -> Option<Event> {
        while let Some(found) = self.out.pop_front() {
            if let Internal::Event(event) = found {
                return Some(event);
            }
        }
        None
    }

    /// 取走最早的一个 `wanted` 的；别的留着，先后不变。
    pub fn take(&mut self, wanted: impl Fn(&Internal) -> bool) -> Option<Internal> {
        let at = self.out.iter().position(wanted)?;
        self.out.remove(at)
    }

    /// 放一件事件进来（窗口变了大小）。
    pub fn push(&mut self, event: Event) {
        self.out.push_back(Internal::Event(event));
    }
}

const ESC: u8 = 0x1b;

/// 认出一个键。
pub(super) fn key(code: impl Into<KeyEvent>) -> Parsed {
    Ok(Some(Internal::Event(Event::Key(code.into()))))
}

/// Ctrl 加一个字。
fn ctrl(c: char) -> Parsed {
    key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
}

/// 攒着的这一截从头认。
pub fn parse_event(buffer: &[u8], more: bool, raw: bool) -> Parsed {
    let Some(&first) = buffer.first() else {
        return Ok(None);
    };
    match first {
        ESC => match buffer.get(1) {
            // 后面还有字节的可能是转义的开头，等着；没有的就是 Esc。
            None if more => Ok(None),
            None => key(KeyCode::Esc),
            Some(b'O') => {
                let Some(&third) = buffer.get(2) else {
                    return Ok(None);
                };
                key(match third {
                    b'D' => KeyCode::Left,
                    b'C' => KeyCode::Right,
                    b'A' => KeyCode::Up,
                    b'B' => KeyCode::Down,
                    b'H' => KeyCode::Home,
                    b'F' => KeyCode::End,
                    b'P'..=b'S' => KeyCode::F(1 + third - b'P'),
                    _ => return Err(Bad),
                })
            }
            Some(b'[') => parse_csi(buffer, raw),
            Some(&ESC) => key(KeyCode::Esc),
            // `ESC` 加一个键是 Alt 加那个键。
            Some(_) => Ok(
                parse_event(&buffer[1..], more, raw)?.map(|found| match found {
                    Internal::Event(Event::Key(mut key)) => {
                        key.modifiers |= KeyModifiers::ALT;
                        Internal::Event(Event::Key(key))
                    }
                    other => other,
                }),
            ),
        },
        b'\r' => key(KeyCode::Enter),
        // 不在原始模式时终端把回车换成 `\n`；原始模式里它是 Ctrl+J（crossterm 的 #371）。
        b'\n' if !raw => key(KeyCode::Enter),
        b'\t' => key(KeyCode::Tab),
        0x7f => key(KeyCode::Backspace),
        c @ 0x01..=0x1a => ctrl(char::from(c - 0x01 + b'a')),
        c @ 0x1c..=0x1f => ctrl(char::from(c - 0x1c + b'4')),
        0 => ctrl(' '),
        _ => Ok(parse_utf8_char(buffer)?.map(|c| {
            // 大写字母带上 Shift。
            let modifiers = if c.is_uppercase() {
                KeyModifiers::SHIFT
            } else {
                KeyModifiers::NONE
            };
            Internal::Event(Event::Key(KeyEvent::new(KeyCode::Char(c), modifiers)))
        })),
    }
}

/// `ESC [` 开头的。
fn parse_csi(buffer: &[u8], raw: bool) -> Parsed {
    let Some(&third) = buffer.get(2) else {
        return Ok(None);
    };
    let event = match third {
        b'[' => match buffer.get(3) {
            None => None,
            Some(&c @ b'A'..=b'E') => Some(Event::Key(KeyCode::F(1 + c - b'A').into())),
            Some(_) => return Err(Bad),
        },
        b'D' => Some(Event::Key(KeyCode::Left.into())),
        b'C' => Some(Event::Key(KeyCode::Right.into())),
        b'A' => Some(Event::Key(KeyCode::Up.into())),
        b'B' => Some(Event::Key(KeyCode::Down.into())),
        b'H' => Some(Event::Key(KeyCode::Home.into())),
        b'F' => Some(Event::Key(KeyCode::End.into())),
        b'Z' => Some(Event::Key(KeyEvent::new(
            KeyCode::BackTab,
            KeyModifiers::SHIFT,
        ))),
        b'M' => return super::mouse::normal(buffer),
        b'<' => return super::mouse::sgr(buffer),
        b'I' => Some(Event::FocusGained),
        b'O' => Some(Event::FocusLost),
        b';' => return parse_csi_modifier_key_code(buffer),
        // kitty 键盘协议里没有修饰键时省掉了 `CSI 1 P` 的 1。
        b'P' => Some(Event::Key(KeyCode::F(1).into())),
        b'Q' => Some(Event::Key(KeyCode::F(2).into())),
        b'S' => Some(Event::Key(KeyCode::F(4).into())),
        b'?' => match buffer.last() {
            Some(b'u') if buffer.len() < 5 => None,
            Some(b'u') => return Ok(Some(Internal::KeyboardFlags)),
            Some(b'c') => return Ok(Some(Internal::DeviceAttributes)),
            _ => None,
        },
        b'0'..=b'9' => {
            // 带数的：结尾的字节落在 64–126 才算完。
            let last = buffer[buffer.len() - 1];
            if buffer.len() == 3 || !(64..=126).contains(&last) {
                None
            } else if buffer.starts_with(b"\x1b[200~") {
                return parse_csi_bracketed_paste(buffer);
            } else {
                return match last {
                    b'M' => super::mouse::rxvt(buffer),
                    b'~' => parse_csi_special_key_code(buffer),
                    b'u' => super::kitty::parse_csi_u_encoded_key_code(buffer, raw),
                    b'R' => parse_csi_cursor_position(buffer),
                    _ => parse_csi_modifier_key_code(buffer),
                };
            }
        }
        _ => return Err(Bad),
    };
    Ok(event.map(Internal::Event))
}

/// `ESC [` 和结尾那个字节中间的那一截，当字符串。
pub(super) fn middle(buffer: &[u8], from: usize) -> Result<&str, Bad> {
    std::str::from_utf8(&buffer[from..buffer.len() - 1]).map_err(|_| Bad)
}

/// 下一个分出来的数。
pub(super) fn next_parsed<'a, T: std::str::FromStr>(
    split: &mut impl Iterator<Item = &'a str>,
) -> Result<T, Bad> {
    split.next().ok_or(Bad)?.parse().map_err(|_| Bad)
}

/// `修饰键:按下松开` 那一项；没写按下松开的当按下（1）。
fn modifier_and_kind<'a>(split: &mut impl Iterator<Item = &'a str>) -> Result<(u8, u8), Bad> {
    let mut sub = split.next().ok_or(Bad)?.split(':');
    let mask = next_parsed::<u8>(&mut sub)?;
    Ok((mask, next_parsed::<u8>(&mut sub).unwrap_or(1)))
}

/// 修饰键那个数（比位多 1）。
fn parse_modifiers(mask: u8) -> KeyModifiers {
    let mask = mask.saturating_sub(1);
    let mut modifiers = KeyModifiers::empty();
    for (bit, flag) in [
        (1, KeyModifiers::SHIFT),
        (2, KeyModifiers::ALT),
        (4, KeyModifiers::CONTROL),
        (8, KeyModifiers::SUPER),
        (16, KeyModifiers::HYPER),
        (32, KeyModifiers::META),
    ] {
        modifiers.set(flag, mask & bit != 0);
    }
    modifiers
}

/// 修饰键那个数里的大写锁、数字锁。
fn parse_modifiers_to_state(mask: u8) -> KeyEventState {
    let mask = mask.saturating_sub(1);
    let mut state = KeyEventState::empty();
    state.set(KeyEventState::CAPS_LOCK, mask & 64 != 0);
    state.set(KeyEventState::NUM_LOCK, mask & 128 != 0);
    state
}

fn parse_key_event_kind(kind: u8) -> KeyEventKind {
    match kind {
        2 => KeyEventKind::Repeat,
        3 => KeyEventKind::Release,
        _ => KeyEventKind::Press,
    }
}

/// 修饰键、按下松开、键的状态：分出来的下一项；没有或者认不出的是按下、没有修饰键。
pub(super) fn modifiers_kind_state<'a>(
    split: &mut impl Iterator<Item = &'a str>,
) -> (KeyModifiers, KeyEventKind, KeyEventState) {
    match modifier_and_kind(split) {
        Ok((mask, kind)) => (
            parse_modifiers(mask),
            parse_key_event_kind(kind),
            parse_modifiers_to_state(mask),
        ),
        Err(Bad) => (KeyModifiers::NONE, KeyEventKind::Press, KeyEventState::NONE),
    }
}

/// `CSI 行 ; 列 R`：光标位置。
fn parse_csi_cursor_position(buffer: &[u8]) -> Parsed {
    let mut split = middle(buffer, 2)?.split(';');
    next_parsed::<u16>(&mut split)?;
    next_parsed::<u16>(&mut split)?;
    Ok(Some(Internal::Cursor))
}

/// `CSI 1 ; 修饰键 A` 这类：方向键、Home、End、F1–F4 带修饰键。
fn parse_csi_modifier_key_code(buffer: &[u8]) -> Parsed {
    let mut split = middle(buffer, 2)?.split(';');
    split.next();
    let (modifiers, kind) = match modifier_and_kind(&mut split) {
        Ok((mask, kind)) => (parse_modifiers(mask), parse_key_event_kind(kind)),
        // `CSI 2 D` 这样只写了一个数的：倒数第二个字节当修饰键。
        Err(Bad) if buffer.len() > 3 => {
            let digit = char::from(buffer[buffer.len() - 2])
                .to_digit(10)
                .ok_or(Bad)?;
            (
                parse_modifiers(u8::try_from(digit).map_err(|_| Bad)?),
                KeyEventKind::Press,
            )
        }
        Err(Bad) => (KeyModifiers::NONE, KeyEventKind::Press),
    };
    let code = match buffer[buffer.len() - 1] {
        b'A' => KeyCode::Up,
        b'B' => KeyCode::Down,
        b'C' => KeyCode::Right,
        b'D' => KeyCode::Left,
        b'F' => KeyCode::End,
        b'H' => KeyCode::Home,
        b'P' => KeyCode::F(1),
        b'Q' => KeyCode::F(2),
        b'R' => KeyCode::F(3),
        b'S' => KeyCode::F(4),
        _ => return Err(Bad),
    };
    key(KeyEvent::new_with_kind(code, modifiers, kind))
}

/// `CSI 数 ; 修饰键 ~`：Home、Insert、Delete、翻页、F5 以后的功能键。
fn parse_csi_special_key_code(buffer: &[u8]) -> Parsed {
    let mut split = middle(buffer, 2)?.split(';');
    let first = next_parsed::<u8>(&mut split)?;
    let (modifiers, kind, state) = modifiers_kind_state(&mut split);
    // xterm 的 modifyOtherKeys（SM-4）：`CSI 27 ; 修饰 ; 字码 ~` 是带修饰键的一个键（程序自己不去要这种模式，终端、tmux 开着的
    // 照样送来）。修饰照上面现成的规矩；字码认不出的照旧丢掉，不当成字。
    if first == 27 {
        let code = other_key(next_parsed::<u32>(&mut split)?, modifiers)?;
        return key(KeyEvent::new_with_kind_and_state(
            code, modifiers, kind, state,
        ));
    }
    let code = match first {
        1 | 7 => KeyCode::Home,
        2 => KeyCode::Insert,
        3 => KeyCode::Delete,
        4 | 8 => KeyCode::End,
        5 => KeyCode::PageUp,
        6 => KeyCode::PageDown,
        v @ 11..=15 => KeyCode::F(v - 10),
        v @ 17..=21 => KeyCode::F(v - 11),
        v @ 23..=26 => KeyCode::F(v - 12),
        v @ 28..=29 => KeyCode::F(v - 15),
        v @ 31..=34 => KeyCode::F(v - 17),
        _ => return Err(Bad),
    };
    key(KeyEvent::new_with_kind_and_state(
        code, modifiers, kind, state,
    ))
}

/// modifyOtherKeys 送来的字码换成键：回车、Tab（带 Shift 的是反向 Tab，同 kitty 键盘协议）、Esc、退格，别的照字；控制字符、
/// 不是字的认不出。
fn other_key(code: u32, modifiers: KeyModifiers) -> Result<KeyCode, Bad> {
    Ok(match code {
        13 => KeyCode::Enter,
        9 if modifiers.contains(KeyModifiers::SHIFT) => KeyCode::BackTab,
        9 => KeyCode::Tab,
        27 => KeyCode::Esc,
        8 | 127 => KeyCode::Backspace,
        _ => match char::from_u32(code).filter(|c| !c.is_control()) {
            Some(c) => KeyCode::Char(c),
            None => return Err(Bad),
        },
    })
}

/// `CSI 200 ~ 粘贴的字 CSI 201 ~`：收齐了才交出去。
fn parse_csi_bracketed_paste(buffer: &[u8]) -> Parsed {
    if !buffer.ends_with(b"\x1b[201~") {
        return Ok(None);
    }
    let pasted = String::from_utf8_lossy(&buffer[6..buffer.len() - 6]).into_owned();
    Ok(Some(Internal::Event(Event::Paste(pasted))))
}

/// 一个 UTF-8 的字：齐了交出来，还差字节的等着，不像 UTF-8 的认不出。
pub fn parse_utf8_char(buffer: &[u8]) -> Result<Option<char>, Bad> {
    if let Ok(text) = std::str::from_utf8(buffer) {
        return text.chars().next().map(Some).ok_or(Bad);
    }
    let required = match buffer[0] {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        0x80..=0xbf | 0xf8..=0xff => return Err(Bad),
    };
    // 后面的字节都得是 10xxxxxx。
    if required > 1
        && buffer[1..]
            .iter()
            .any(|byte| byte & 0b1100_0000 != 0b1000_0000)
    {
        return Err(Bad);
    }
    if buffer.len() < required {
        Ok(None)
    } else {
        Err(Bad)
    }
}

#[cfg(test)]
mod tests;
