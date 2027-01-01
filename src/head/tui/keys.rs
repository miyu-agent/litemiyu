//! 按键是哪个动作、提示里写哪个按键、两个动作配了同一个按键怎么办。按键怎么写见 `base/keys.rs`。属于 head 层。

use crate::base::split::lean;
use super::opt::{COUNT, JOB_STOP, NEWLINE, Opt, SPEC, TABLE};
use super::term::{self, ALT, CTRL, Key, SHIFT};
use super::{text, theme, tx, words};
use crate::base::keys::{BARE, MUST, PGDN, name, next, one, put};
use crate::base::opt::{self as table, Bad, Kind, Why};
use crate::base::split::boot;

/// 按键表里的记号，和 [`MUST`]、[`BARE`] 占同一个字节。没有组的记号的一组平时有用；别的组在它的面板开着时先看，不同的组可以用同一个
/// 按键。又有面板要自己的一组按键时，在 [`GROUP`] 里加一位。
pub const LIST: u8 = 2 | BARE;
/// 和 [`LIST`] 一起：列表正在收打的字，单独的字不查表。
pub const TYPING: u8 = 16;
/// 后台面板。它开着时按键不进输入框，所以单独的字也能用。
pub const PANEL: u8 = BARE;
/// 多按了别的修饰键也算，例如 Ctrl+Shift+← 也是移动一个词。只在没有哪一项正好配了它的时候才这样认。
pub const LOOSE: u8 = 4;
const GROUP: u8 = LIST | PANEL;

/// 按键的几项在表里挨着，每一项的记号。另抄一份：按一次键就要看一遍，表在起来时用的一段里。
static MARKS: [u8; JOB_STOP as usize - NEWLINE as usize + 1] = {
    let (mut all, mut i) = ([0; _], 0);
    while i < all.len() {
        let Kind::Key(f) = SPEC[NEWLINE as usize + i].0 else { panic!("按键的几项要挨着") };
        (all[i], i) = (f, i + 1);
    }
    all
};

/// 表里第 `i` 项的记号；不是按键的没有。
fn marks(i: usize) -> Option<u8> {
    MARKS.get(i.wrapping_sub(NEWLINE as usize)).copied()
}

/// 第 `i` 项的键名。
pub fn id(i: usize) -> &'static str {
    table::nth(TABLE.names, '\n', i)
}

/// 操作方式是不是 Vim：能搜索的列表打开时不收打的字，按了 `keys.list_search` 才收。
pub fn vim() -> bool {
    super::opt::MODE.get() != 0
}

/// 第 `i` 项现在的值。
fn now(i: usize) -> u32 {
    table::load(&TABLE.now[i])
}

/// 哪一项配了 `k`，不看第 `skip` 项。正好配了它的优先，不管在表的哪里；没有的话，多按了别的修饰键也算（见 [`LOOSE`]）。
/// `f` 是谁在找：和它同一组的才看，必需的动作（退出、清空）在每一组里都看：面板开着的时候它们也要按得出来。
fn find(k: u32, f: u8, skip: usize) -> (bool, usize) {
    let mut near = usize::MAX;
    for i in (0..COUNT).rev() {
        let Some(g) = marks(i) else { continue };
        if i == skip || (f ^ g) & GROUP != 0 && (f | g) & MUST == 0 {
            continue;
        }
        let mut v = now(i);
        while v != 0 {
            let c = next(&mut v);
            if c == k {
                return (true, i);
            }
            if g & LOOSE != 0 && c | k & !0x7f == k {
                near = i;
            }
        }
    }
    (false, near)
}

/// 这个按键在这一组里是哪个动作。能打字的地方，打字（没有 Ctrl、Alt 的字）不查表。
pub fn act(key: Key, mut mods: u8, group: u8) -> Option<Opt> {
    let mut code = key.code();
    if code == 0 || code > PGDN && mods & (CTRL | ALT) == 0 && group & (BARE | TYPING) != BARE {
        return None;
    }
    // 没有 kitty 协议时，Alt+Shift+X 送来的是 Alt 和一个大写的字。
    if code.is_ascii_uppercase() {
        code = code.to_ascii_lowercase();
        mods |= SHIFT;
    }
    Opt::nth(find(one(mods, code), group, usize::MAX).1)
}

/// 列表的一项在提示里写哪一个按键：头一个。方向键方式的列表在收打的字，单独的字按不出来，有别的就写别的。
#[cold]
pub fn listed(o: Opt) -> String {
    let (mut v, mut out) = (o.get(), String::new());
    let mut rest = v;
    while !vim() && (PGDN as u32 + 1..1 << 7).contains(&next(&mut rest)) && rest != 0 {
        v = rest;
    }
    name(v, &mut out);
    out
}

/// 列表、后台面板的提示里写哪两个按键上下移动。
#[lean]
pub fn steps(down: Opt, up: Opt) -> String {
    if vim() { [&listed(down), "/", &listed(up)].concat() } else { "↑/↓".into() }
}

/// 提示里写第 `i` 项的哪一个按键：头一个。终端没有开 kitty 键盘协议的，Shift+Enter 送来的多半就是回车，会把写到一半的话发出去：
/// 有别的就写别的。
fn first(i: usize) -> u32 {
    let v = now(i);
    let mut rest = v;
    if next(&mut rest) == one(SHIFT, Key::Enter.code()) && rest != 0 && !term::kitty() { rest } else { v }
}

/// `s` 里的 `{键名}` 换成这一项的全部按键，终端多半送不出来的除外（见 [`first`]）；方向键写成箭头。写的几项都没有按键的是空的。
#[lean]
pub fn every(s: &str) -> String {
    let (mut out, mut rest) = (String::new(), s);
    while let Some((head, tail)) = table::split(rest, '{') {
        let (key, tail) = table::split(tail, '}').unwrap_or_default();
        put(&mut out, head);
        let mut v = table::index(TABLE.names, b'\n', key).map_or(0, first);
        while v != 0 {
            let k = next(&mut v);
            // 四个方向键挨着，见 `base/keys.rs` 的 `NAMES`。
            let arrow = "↑↓←→".chars().nth((k as usize & 0x7f).wrapping_sub(Key::Up.code() as usize));
            name(if arrow.is_some() { k & !0x7f } else { k }, &mut out);
            if let Some(c) = arrow {
                out.push(c);
            }
            put(&mut out, if v != 0 { tx::OR.get() } else { "" });
        }
        rest = tail;
    }
    put(&mut out, rest);
    out.trim_ascii().into()
}

/// 把 `s` 接在 `out` 后面，截到 `width` 列以内；里面的 `{键名}` 换成这一项的一个按键（见 [`first`]）。有一处花括号里写的不是按键，
/// 就从那一处起照原样留着，交回 `false`。
pub fn told(s: &str, width: usize, out: &mut String) -> bool {
    let (from, mut rest, mut ok) = (out.len(), s, true);
    while let Some((head, tail)) = table::split(rest, '{') {
        let (key, tail) = table::split(tail, '}').unwrap_or_default();
        // 别的项存的不是按键，当成按键念出来是不相干的字。
        let Some(i) = table::index(TABLE.names, b'\n', key).filter(|&i| marks(i).is_some()) else {
            ok = false;
            break;
        };
        put(out, head);
        name(first(i), out);
        rest = tail;
    }
    put(out, rest);
    text::cut(out, from, width);
    ok
}

/// 读一遍配置文件时，界面的每一项写在第几行；值是字的几项写了什么。
pub struct Lines([u32; COUNT], String);

impl Default for Lines {
    fn default() -> Lines {
        Lines([0; COUNT], String::new())
    }
}

impl Lines {
    /// 核心不认识的一项归界面管。
    #[boot]
    pub fn item(&mut self, line: u32, key: &str, val: &str) -> Result<(), Why> {
        let i = match table::index(TABLE.names, b'\n', key).map(|i| (i, TABLE.spec[i].0)) {
            Some((i, Kind::Text(rule))) => {
                table::store(&TABLE.now[i], words::read(rule, val, &mut self.1).map_err(|rule| Why::Value(Kind::Text(rule)))?);
                i
            }
            None if key.starts_with("acp.") => return crate::head::acp::opt::item(key, val),
            // 归旁边的 `mi-mcp`，用到时它自己读，写错了由它说。
            None if key.starts_with("mcp.") || key.starts_with("features.mcp-") && matches!(val, "true" | "false") => return Ok(()),
            // 手机上：随应用带的工具的开关，名字由应用定。更新以后没有了的也不报：应用里没有地方去掉那一行。
            #[cfg(any(target_os = "android", test, phone))]
            None if key.starts_with("features.") && matches!(val, "true" | "false") => return Ok(()),
            _ => table::set(&TABLE, key, val)?,
        };
        self.0[i] = line;
        Ok(())
    }

    /// 交给核心的 [`Lines::item`]：几处用的是同一个闭包，虚表只有一份。
    pub fn taker(&mut self) -> impl FnMut(u32, &str, &str) -> Result<(), Why> {
        |line, key, val| self.item(line, key, val)
    }

    /// 整个文件读完以后：两个动作用了同一个按键的，写在后面的那一项回到默认值，记进 `bad`。回到默认值又可能撞上别的，
    /// 所以一直查到不撞为止：每一趟都有一项从改过的变回默认的，而默认值之间不撞，一定停得下来。
    #[boot]
    pub fn settle(mut self, bad: &mut Vec<Bad>) {
        words::settle(core::mem::take(&mut self.1), &self.0);
        theme::settle(&self.0);
        while let Some((i, j)) = self.clash() {
            table::store(&TABLE.now[i], TABLE.spec[i].1);
            bad.push(Bad { line: self.0[i], key: id(i).into(), why: Why::Same(j as u32) });
        }
    }

    /// 用了同一个按键的一对：要回到默认值的那一项、另一项。撞在一起的几项里，写在最后的那一项一定找得到一个比它早的。
    fn clash(&self) -> Option<(usize, usize)> {
        let moved = |i: usize| now(i) != TABLE.spec[i].1;
        for i in 0..COUNT {
            let Some(f) = marks(i).filter(|_| moved(i)) else { continue };
            let mut v = now(i);
            while v != 0 {
                if let (true, j) = find(next(&mut v), f, i)
                    && !(moved(j) && self.0[j] > self.0[i])
                {
                    return Some((i, j));
                }
            }
        }
        None
    }
}

#[cfg(test)]
#[path = "keys_tests.rs"]
mod tests;
