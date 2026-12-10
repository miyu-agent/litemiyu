//! 照终端的 16 色生成的那一套记下来（2026-12-04 帮手一百三十九）：存过终端颜色的人每次起来都照存下的 16 色把整套重算一遍
//! （挑主色的量化和打分、MD3 的色板、HCT 解算），多执行约 66 kB 代码；算出来的只要输入不变就一样。所以算完连同输入（这一行
//! 的 [`key`]）记在状态目录里 `terminal-colors` 旁边的 `terminal-palette`，下次起来输入对得上就直接用，对不上（终端的颜色、
//! 明暗、铺不铺底色变了，程序换了版本，[`RECIPE`] 加了一）才重算、再记。起来时读一次、现算了的写一次（`mod.rs` 的 `start`）；
//! 终端答完的颜色和记录的不一样、现算了新的一套时，记颜色的同时也写一次（`keep_generated`，2026-12-07 TM-1：原来只在起来时写，
//! 换了终端以后头两次起来都要整套重算）。颜色没变的不写。应急模式不读终端颜色的记录，也就不碰它。读不懂的、旧版本写的当没有，
//! 照常重算。
//!
//! 两行：头一行是输入，第二行是生成的那一套每一格的 `#rrggbb`（照 [`tones!`] 的先后），挑不出主色的写 `none`。生成的每一格
//! 都是不另加变暗的真颜色（`md3.rs` 的 `overlay` 垫的出厂两套都是）；有一格不是的不记，照旧每次算。

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use ratatui::style::Color;

use super::ground::Choice;
use super::palette::{Palette, Tone};
use super::seen::{Rgb, Seen};

/// 文件名，和 `terminal-colors` 放在一处。
const FILE: &str = "terminal-palette";

/// 生成的算法（`derived.rs` 挑主色、`md3.rs`、垫在底下的出厂两套）改了要加一：记下的对不上，重算。
const RECIPE: u32 = 2;

/// 这一次读到的、算出来的：输入、结果，和是不是这一次现算的（要记下来）。
struct Held {
    key: String,
    made: Option<Palette>,
    fresh: bool,
}

static HELD: Mutex<Option<Held>> = Mutex::new(None);

fn held_lock() -> MutexGuard<'static, Option<Held>> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 记在哪；找不到家目录的没有。
pub fn path() -> Option<PathBuf> {
    super::record::path().map(|p| p.with_file_name(FILE))
}

/// 生成要的输入写成一行：版本、明暗、铺不铺底色、终端的字色底色、16 色。
pub fn key(seen: Seen, choice: Choice, dark: bool) -> String {
    let mut words = vec![
        format!("v{RECIPE}"),
        env!("CARGO_PKG_VERSION").to_owned(),
        u8::from(dark).to_string(),
        u8::from(choice.ground).to_string(),
    ];
    if let Some(ground) = seen.ground {
        words.extend([
            hex(ground.fg),
            hex(ground.bg),
            u8::from(ground.dark).to_string(),
        ]);
    }
    words.extend(seen.sixteen.iter().flatten().map(|&rgb| hex(rgb)));
    words.join(" ")
}

/// 输入是 `key` 的记过了：交回记下的（挑不出主色的是 `Some(None)`）；没记过的是 `None`。
pub fn held(key: &str) -> Option<Option<Palette>> {
    held_lock()
        .as_ref()
        .filter(|h| h.key == key)
        .map(|h| h.made)
}

/// 现算了一次：记在内存里（起来时的那一次由 [`save`] 写盘）。
pub fn hold(key: String, made: Option<Palette>) {
    *held_lock() = Some(Held {
        key,
        made,
        fresh: true,
    });
}

/// 起来时读记下的；没有、读不懂的不管。
pub fn load(path: &Path) {
    if let Some((key, made)) = std::fs::read_to_string(path)
        .ok()
        .as_deref()
        .and_then(parse)
    {
        *held_lock() = Some(Held {
            key,
            made,
            fresh: false,
        });
    }
}

/// 现算了还没记的写下来（起来时、终端答完颜色换了一套时各调一次，`mod.rs` 的 `start`、`keep_generated`）；写成了的不再算
/// 「现算的」，同一套不写第二遍。写不进的不管（下次起来照旧重算）。
pub fn save(path: &Path) {
    let mut held = held_lock();
    let Some(text) = held.as_ref().filter(|h| h.fresh).and_then(line) else {
        return;
    };
    if let Some(dir) = path.parent()
        && lm2_core::private::dirs(dir).is_err()
    {
        return;
    }
    if lm2_core::private::write(path, text.as_bytes()).is_ok()
        && let Some(held) = held.as_mut()
    {
        held.fresh = false;
    }
}

fn line(held: &Held) -> Option<String> {
    let colors = match &held.made {
        None => "none".to_owned(),
        Some(palette) => {
            let words: Option<Vec<String>> = tones(palette)
                .iter()
                .map(|tone| match tone {
                    Tone(Color::Rgb(r, g, b), false) => Some(hex((*r, *g, *b))),
                    _ => None,
                })
                .collect();
            words?.join(" ")
        }
    };
    Some(format!("{}\n{colors}\n", held.key))
}

fn parse(text: &str) -> Option<(String, Option<Palette>)> {
    let mut lines = text.lines();
    let key = lines.next()?.to_owned();
    let colors = lines.next()?;
    if lines.next().is_some() || !key.starts_with(&format!("v{RECIPE} ")) {
        return None;
    }
    if colors == "none" {
        return Some((key, None));
    }
    let tones: Vec<Tone> = colors
        .split(' ')
        .map(|word| unhex(word).map(|(r, g, b)| Tone::of(Color::Rgb(r, g, b))))
        .collect::<Option<_>>()?;
    Some((key, Some(from_tones(&tones)?)))
}

fn hex((r, g, b): Rgb) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn unhex(word: &str) -> Option<Rgb> {
    let digits = word.strip_prefix('#').filter(|d| d.len() == 6)?;
    let byte = |i: usize| u8::from_str_radix(digits.get(i..i + 2)?, 16).ok();
    Some((byte(0)?, byte(2)?, byte(4)?))
}

/// 一套的每一格照先后列出来、照先后拼回去。拼的是完整的结构体：`Palette` 加了一格这里不写上编不过。
macro_rules! tones {
    ($($field:ident),* $(,)?) => {
        fn tones(p: &Palette) -> Vec<Tone> {
            vec![$(p.$field),*]
        }

        fn from_tones(tones: &[Tone]) -> Option<Palette> {
            let mut each = tones.iter().copied();
            let palette = Palette { $($field: each.next()?),* };
            each.next().is_none().then_some(palette)
        }
    };
}

tones!(
    dim,
    accent,
    full,
    picked,
    thought,
    thought_hover,
    shade,
    chip_bg,
    chip_hover_bg,
    panel_bg,
    added,
    removed,
    diff_added_fg,
    diff_added_bg,
    diff_removed_fg,
    diff_removed_bg,
    error,
    warn,
    good,
    md_bold,
    md_italic,
    md_code,
    md_link,
    md_url,
    md_image,
    md_quote,
    md_mark,
    md_table_head,
    md_math,
    side_title,
    hover,
    faint,
    on_accent,
    code_keyword,
    code_function,
    code_string,
    code_number,
    code_comment,
    code_type,
    code_constant,
    code_property,
    code_operator,
    code_macro,
    code_parameter,
    text,
    row_bg,
    row_dim_bg,
    md_heading,
    background,
);

#[cfg(test)]
#[path = "memo_tests.rs"]
mod tests;
