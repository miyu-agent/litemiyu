//! 鼠标的三种写法（照 crossterm 0.29 `parse.rs` 的 `parse_csi_normal_mouse`、`parse_csi_sgr_mouse`、`parse_csi_rxvt_mouse`
//! 搬）：界面开的是 SGR（`?1006`），另两种是终端不认 SGR 时报的。坐标从 1 数，换成从 0 数；报 0 的照 crossterm 发版的样子
//! 绕回成 65535（不崩）。

use super::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use super::parse::{Bad, Internal, Parsed, middle, next_parsed};

/// `CSI M 按钮 列 行`：三个字节各加了 32。
pub(super) fn normal(buffer: &[u8]) -> Parsed {
    if buffer.len() < 6 {
        return Ok(None);
    }
    let cb = buffer[3].checked_sub(32).ok_or(Bad)?;
    let (kind, modifiers) = parse_cb(cb)?;
    let column = u16::from(buffer[4].saturating_sub(32)).wrapping_sub(1);
    let row = u16::from(buffer[5].saturating_sub(32)).wrapping_sub(1);
    mouse(kind, column, row, modifiers)
}

/// `CSI < 按钮 ; 列 ; 行 M`（松开是小写的 `m`）。
pub(super) fn sgr(buffer: &[u8]) -> Parsed {
    if !buffer.ends_with(b"m") && !buffer.ends_with(b"M") {
        return Ok(None);
    }
    let mut split = middle(buffer, 3)?.split(';');
    let (kind, modifiers) = parse_cb(next_parsed::<u8>(&mut split)?)?;
    let column = next_parsed::<u16>(&mut split)?.wrapping_sub(1);
    let row = next_parsed::<u16>(&mut split)?.wrapping_sub(1);
    // 按钮那个数分不出松开的是哪个键，SGR 用结尾的小写 `m` 说松开。
    let kind = match kind {
        MouseEventKind::Down(button) if buffer.ends_with(b"m") => MouseEventKind::Up(button),
        other => other,
    };
    mouse(kind, column, row, modifiers)
}

/// `CSI 按钮 ; 列 ; 行 M`（rxvt：按钮加了 32）。
pub(super) fn rxvt(buffer: &[u8]) -> Parsed {
    let mut split = middle(buffer, 2)?.split(';');
    let cb = next_parsed::<u8>(&mut split)?.checked_sub(32).ok_or(Bad)?;
    let (kind, modifiers) = parse_cb(cb)?;
    let column = next_parsed::<u16>(&mut split)?.wrapping_sub(1);
    let row = next_parsed::<u16>(&mut split)?.wrapping_sub(1);
    mouse(kind, column, row, modifiers)
}

/// 鼠标的那几种写法认出来的样子。
fn mouse(kind: MouseEventKind, column: u16, row: u16, modifiers: KeyModifiers) -> Parsed {
    Ok(Some(Internal::Event(Event::Mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers,
    }))))
}

/// 按钮那个数里的哪个键、拖没拖、修饰键。
fn parse_cb(cb: u8) -> Result<(MouseEventKind, KeyModifiers), Bad> {
    let button = (cb & 0b0000_0011) | ((cb & 0b1100_0000) >> 4);
    let dragging = cb & 0b0010_0000 != 0;
    let kind = match (button, dragging) {
        (0, false) => MouseEventKind::Down(MouseButton::Left),
        (1, false) => MouseEventKind::Down(MouseButton::Middle),
        (2, false) => MouseEventKind::Down(MouseButton::Right),
        (0, true) => MouseEventKind::Drag(MouseButton::Left),
        (1, true) => MouseEventKind::Drag(MouseButton::Middle),
        (2, true) => MouseEventKind::Drag(MouseButton::Right),
        (3, false) => MouseEventKind::Up(MouseButton::Left),
        (3..=5, true) => MouseEventKind::Moved,
        (4, false) => MouseEventKind::ScrollUp,
        (5, false) => MouseEventKind::ScrollDown,
        (6, false) => MouseEventKind::ScrollLeft,
        (7, false) => MouseEventKind::ScrollRight,
        _ => return Err(Bad),
    };
    let mut modifiers = KeyModifiers::empty();
    modifiers.set(KeyModifiers::SHIFT, cb & 0b0000_0100 != 0);
    modifiers.set(KeyModifiers::ALT, cb & 0b0000_1000 != 0);
    modifiers.set(KeyModifiers::CONTROL, cb & 0b0001_0000 != 0);
    Ok((kind, modifiers))
}
