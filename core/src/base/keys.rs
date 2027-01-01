//! 按键在配置里怎么写（`"ctrl+l"`）、怎么存成一个数、哪些按键能配。属于 base 层：不知道哪个按键做什么事。
//!
//! 一个按键占 10 位：低 7 位是字（ASCII），或者 [`NAMES`] 里的第几个（从 1 数）；高 3 位是修饰键。一项最多三个，放在一个
//! `u32` 里，头一个在最低处，没有的是 0。

use super::opt::{Kind, Why, index, nth, split};

pub const CTRL: u8 = 1;
pub const ALT: u8 = 2;
pub const SHIFT: u8 = 4;

/// 配置表里的记号（`Kind::Key` 带着）：这一项至少要有一个 Ctrl 加字母的按键。别的按键总有终端送不出来（Alt 在 macOS 的终端里
/// 默认是打特殊字符的），只配了它们，人就退不出去了。
pub const MUST: u8 = 1;
/// 也是记号：这一项只在不能打字的地方有用（面板开着时），所以单独的字也能配。
pub const BARE: u8 = 8;

/// 修饰键，先后和上面三位一样。每个名字后面跟一个空格，[`NAMES`] 也是。
const MODS: &str = "Ctrl+ Alt+ Shift+ ";
/// 有名字的键。先后和 `head/tui/term.rs` 的 `Key` 一样。
const NAMES: &str = "Enter Tab Backspace Delete Esc Up Down Left Right Home End PgUp PgDn ";
const ENTER: u8 = 1;
const TAB: u8 = 2;
const ESC: u8 = 5;
const PGUP: u8 = 12;
/// 最后一个有名字的键；更大的是字。
pub const PGDN: u8 = 13;

const BITS: usize = 10;

/// 一个按键：修饰键和键（[`NAMES`] 里的第几个，或者一个 ASCII 字）。
pub const fn one(mods: u8, key: u8) -> u32 {
    (mods as u32) << 7 | key as u32
}

/// 几个按键放进一个数。
pub const fn all(keys: &[u32]) -> u32 {
    let (mut v, mut i) = (0, keys.len());
    while i > 0 {
        i -= 1;
        v = v << BITS | keys[i];
    }
    v
}

/// 从一项里拿走头一个按键；拿完了是 0。
pub fn next(v: &mut u32) -> u32 {
    let k = *v & ((1 << BITS) - 1);
    *v >>= BITS;
    k
}

/// 一项里的几个按键。
#[cfg(any(test, feature = "testing"))]
pub fn each(mut v: u32) -> impl Iterator<Item = u32> {
    core::iter::from_fn(move || Some(next(&mut v)).filter(|k| *k != 0))
}

/// 读配置里写的一到三个按键，用空格隔开，不分大小写。`f` 是这一项的记号，见 [`MUST`]、[`BARE`]。
pub fn read(val: &str, f: u8) -> Result<u32, Why> {
    const FORM: Why = Why::Value(Kind::Key(0));
    let (mut got, mut at, mut sure, mut rest) = (0, 0, f & MUST == 0, val);
    while !rest.is_empty() {
        let (mut word, more) = split(rest, ' ').unwrap_or((rest, ""));
        rest = more;
        if word.is_empty() {
            continue;
        }
        let mut mods = 0;
        // 前后两半都是到加号为止算。`ctrl++` 剩下的是 `+`：它前面是空的，不是修饰键。
        while let Some((m, more)) = split(word, '+')
            && let Some(i) = index(MODS, b' ', &word[..m.len() + 1])
        {
            mods |= 1 << i;
            word = more;
        }
        let key = match *word.as_bytes() {
            [c @ b'!'..=b'~'] => c.to_ascii_lowercase(),
            _ => index(NAMES, b' ', word).ok_or(FORM)? as u8 + 1,
        };
        // 单独的字是用来打字的；Enter（和 Ctrl+Enter）、Esc、Tab、单独的方向键这些有固定的作用。
        let fixed = match key {
            TAB | ESC => true,
            PGUP | PGDN => false,
            ENTER => mods & !CTRL == 0,
            0..=PGDN => mods == 0,
            // 没有 kitty 协议的终端里，它们送来的就是 Backspace、Tab、Enter、Esc。
            b'h' | b'i' | b'm' | b'[' if mods == CTRL => true,
            // 送来的是转义序列的开头（`ESC [`、`ESC O`），分不开。
            b'[' | b'o' if mods & (CTRL | ALT) == ALT => true,
            // Shift 加数字、符号送来的是另一个字（`!`），没有哪个终端会送来这样的组合。
            _ if f & BARE != 0 && mods == SHIFT && !key.is_ascii_lowercase() => return Err(Why::Shift),
            _ => f & BARE == 0 && mods & (CTRL | ALT) == 0,
        };
        if fixed {
            return Err(Why::Fixed);
        }
        sure |= mods == CTRL && key.is_ascii_lowercase();
        if at == 3 * BITS {
            return Err(FORM);
        }
        got |= one(mods, key) << at;
        at += BITS;
    }
    match (got, sure) {
        (0, _) => Err(FORM),
        (_, false) => Err(Why::Rare),
        _ => Ok(got),
    }
}

/// 接在 `out` 后面。不内联：按键名是一段一段拼的，每处内联一份拷贝，最小构建多约 300 字节。
#[inline(never)]
pub fn put(out: &mut String, s: &str) {
    out.push_str(s);
}

/// 界面上怎么写一项的头一个按键：`Ctrl+L`、`PgUp`，单独的字是 `x`；没有按键（0）的什么都不写。
pub fn name(k: u32, out: &mut String) {
    for i in 0..3 {
        if k >> 7 & 1 << i != 0 {
            put(out, nth(MODS, ' ', i));
        }
    }
    let key = (k & 0x7f) as u8;
    let c = [if k >> 7 & 7 == 0 { key } else { key.to_ascii_uppercase() }];
    put(out, if key > PGDN { core::str::from_utf8(&c).unwrap_or_default() } else { nth(NAMES, ' ', (key as usize).wrapping_sub(1)) });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(v: u32) -> String {
        let mut out = String::new();
        each(v).for_each(|k| {
            name(k, &mut out);
            out.push(' ');
        });
        out.trim_end().into()
    }

    #[test]
    fn keys_are_read_in_any_case_and_order_and_said_back() {
        for (val, want) in [
            ("ctrl+l", "Ctrl+L"),
            ("  Ctrl+L  ", "Ctrl+L"),
            ("CTRL+W ctrl+backspace alt+Backspace", "Ctrl+W Ctrl+Backspace Alt+Backspace"),
            ("shift+ctrl+alt+x", "Ctrl+Alt+Shift+X"),
            ("alt+shift+enter", "Alt+Shift+Enter"),
            ("ctrl++ alt+/", "Ctrl++ Alt+/"),
            ("pgup PgDn shift+PGDN", "PgUp PgDn Shift+PgDn"),
            ("ctrl+left ctrl+end shift+delete", "Ctrl+Left Ctrl+End Shift+Delete"),
            ("ctrl+shift+i ctrl+1", "Ctrl+Shift+I Ctrl+1"),
        ] {
            assert_eq!(read(val, 0).map(said), Ok(want.into()), "{val}");
            // 界面上怎么写，配置里照抄就行。
            assert_eq!(read(want, 0), read(val, 0), "{val}");
        }
        assert_eq!(read("ctrl+l", 0), Ok(all(&[one(CTRL, b'l')])));
        let mut none = String::from("前");
        name(0, &mut none);
        assert_eq!(none, "前");
    }

    #[test]
    fn what_cannot_be_used_says_why() {
        let form = Why::Value(Kind::Key(0));
        for val in ["", "  ", "ctrl", "ctrl+", "ctrl+ l", "+", "crtl+l", "ctrl-l", "ctrl+l,ctrl+x", "ctrl+f5", "ctrl+pageup", "ctrl+键", "键😀", "ctrl+a ctrl+b ctrl+c ctrl+d", "ctrl+l\talt+x", "none"] {
            let got = read(val, 0);
            assert!(got == Err(Why::Value(Kind::Key(0))) || val == "+" && got == Err(Why::Fixed), "{val:?}：{got:?}");
        }
        for val in ["x", "X", "shift+x", "7", "enter", "ctrl+enter", "esc", "ctrl+esc", "tab", "shift+tab", "ctrl+h", "Ctrl+I", "ctrl+m", "ctrl+[", "alt+[", "Alt+O", "alt+shift+o", "up", "home", "backspace", "delete", "ctrl+l x", "enter ctrl+l"] {
            assert_eq!(read(val, 0), Err(Why::Fixed), "{val}");
        }
        assert_eq!(read("ctrl+l 啊", 0), Err(form));
        // 不能打字的地方，单独的字也能用；有固定作用的还是不能。
        for (val, want) in [("x", "x"), ("X", "x"), ("o [ 7", "o [ 7"), ("shift+x", "Shift+X"), ("| ctrl+x pgup", "| Ctrl+X PgUp"), ("! ? alt+shift+1", "! ? Alt+Shift+1")] {
            assert_eq!(read(val, BARE).map(said), Ok(want.into()), "{val}");
            assert_eq!(read(want, BARE), read(val, BARE), "{val}");
        }
        for val in ["enter", "ctrl+enter", "esc", "tab", "up", "home", "backspace", "ctrl+h", "ctrl+[", "alt+[", "alt+o", "alt+shift+o", "x down"] {
            assert_eq!(read(val, BARE), Err(Why::Fixed), "{val}");
        }
        for val in ["shift+1", "shift+/", "Shift+!", "shift++", "x shift+;"] {
            assert_eq!((read(val, BARE), read(val, 0)), (Err(Why::Shift), Err(Why::Fixed)), "{val}");
        }
        for val in ["", "键😀", "xy", "a b c d"] {
            assert_eq!(read(val, BARE), Err(Why::Value(Kind::Key(0))), "{val}");
        }
        // 必需的动作：至少有一个哪里都按得出来。
        for val in ["ctrl+q", "ctrl+shift+q ctrl+q", "pgup alt+7 ctrl+j"] {
            assert!(read(val, MUST).is_ok(), "{val}");
        }
        for val in ["ctrl+1", "ctrl+/", "ctrl+shift+q", "alt+q", "ctrl+alt+q", "shift+enter", "ctrl+backspace", "pgup", "ctrl+end alt+7"] {
            assert_eq!(read(val, MUST), Err(Why::Rare), "{val}");
            assert!(read(val, 0).is_ok(), "{val}");
        }
    }
}
