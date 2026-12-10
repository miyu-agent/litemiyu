//! 印在 shell 里的链接：标题和后面 ` <地址>`（MD-1）里的地址各自标成可点（OSC 8，SH-5、SH-5b，2026-12-04 项目主人让和 Miyu
//! 终端互通），空格和尖括号不标。不认 OSC 8 的终端照规范吞掉这段序列、只显示字，认的终端点标题、点地址都能开。全屏界面、`ask`、导出不走这里。
//!
//! 一行先照 `paint.rs` 那样写成带颜色的字，再在链接的头一格前面插 `ESC ] 8 ; ; 地址 ESC \`、末一格后面插 `ESC ] 8 ; ; ESC \`：
//! 序列不占列，折行、对齐、擦上一帧算的行数都照画布，不变；一行里开了的在这一行里收尾，折成两行的标题、地址每一行各自包好。
//!
//! 地址进序列以前先洗：只收点它时肯原样交出去的那几种协议（`open.rs` 的 [`crate::open::AS_IS`]）；看不见的、控制字符先照
//! 底栏那一套写成 `%XX`（`ui/footer/address.rs`），再把 32～126 以外的字节都写成 `%XX`（规范要求的可移植范围，ESC、BEL、
//! ST 都在外面）；洗完长过 [`LONGEST`] 的不标，只写字。

use std::fmt::Write as _;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Line;

use crate::app::inline::Links;

/// 地址最长多少字节（洗过以后）：VTE、iTerm2 都只收 2083 字节以内的。
pub const LONGEST: usize = 2083;

/// 收尾的那一段：地址空着。
const CLOSE: &str = "\x1b]8;;\x1b\\";

/// 标成可点的地址：洗过的，不收的协议、洗完太长的交 `None`。
#[optimize(size)]
pub fn target(url: &str) -> Option<String> {
    if !crate::open::AS_IS.iter().any(|s| url.starts_with(s)) {
        return None;
    }
    let mut out = String::with_capacity(url.len());
    for b in crate::ui::footer::address::clean(url).bytes() {
        if (32..=126).contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    (out.len() <= LONGEST).then_some(out)
}

/// 同 `paint::lines`，另把每一行里的链接（`links`，和 `lines` 一一对应）标成可点。
#[optimize(size)]
pub fn lines(width: u16, lines: &[Line<'_>], links: &[Links]) -> Vec<String> {
    let height = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
    for (y, line) in (0..height).zip(lines) {
        buffer.set_line(0, y, line, width);
    }
    let rows = super::paint::rendered(&mut buffer);
    let width = usize::from(width);
    rows.into_iter()
        .enumerate()
        .map(|(y, row)| match links.get(y) {
            Some(here) if !here.is_empty() => {
                let cells = &buffer.content[y * width..(y + 1) * width];
                marked(&row, cells, here)
            }
            _ => row,
        })
        .collect()
}

/// 一行写好的字（`paint::rendered` 照格子写的：颜色的 CSI 序列、每一格的字，宽字后面那格不写、行尾的空白不写）里，每一个
/// 链接的头一格前面插开头、末一格后面插收尾。照格子在字里的位置插，不照字数猜（一格可以是几个字拼成的一个字形）。
#[optimize(size)]
fn marked(row: &str, cells: &[ratatui::buffer::Cell], links: &Links) -> String {
    // 每一格写在哪个字节起、到哪（没写的是 `None`）。
    let mut spots: Vec<Option<(usize, usize)>> = vec![None; cells.len()];
    let bytes = row.as_bytes();
    let mut at = 0;
    let mut covered = 0usize;
    for (k, cell) in cells.iter().enumerate() {
        if covered > 0 {
            covered -= 1;
            continue;
        }
        // 颜色的序列跳过去（`ESC [` 到结尾的字母）。
        while bytes.get(at) == Some(&0x1b) && bytes.get(at + 1) == Some(&b'[') {
            at += 2;
            while bytes.get(at).is_some_and(|b| !(0x40..=0x7e).contains(b)) {
                at += 1;
            }
            at += 1;
        }
        let symbol = cell.symbol();
        if at >= bytes.len() || !row[at..].starts_with(symbol) {
            break;
        }
        spots[k] = Some((at, at + symbol.len()));
        at += symbol.len();
        covered = unicode_width::UnicodeWidthStr::width(symbol).saturating_sub(1);
    }
    // 要插的：字节位置、先后（同一处先收尾、再开头）、插什么。
    let mut cuts: Vec<(usize, u8, String)> = Vec::new();
    for (from, to, url) in links {
        let Some(url) = target(url) else {
            continue;
        };
        for range in pieces(cells, usize::from(*from)..usize::from(*to).min(cells.len())) {
            let written: Vec<(usize, usize)> = spots
                .get(range)
                .into_iter()
                .flatten()
                .flatten()
                .copied()
                .collect();
            let (Some(first), Some(last)) = (written.first(), written.last()) else {
                continue;
            };
            cuts.push((first.0, 1, format!("\x1b]8;;{url}\x1b\\")));
            cuts.push((last.1, 0, CLOSE.to_owned()));
        }
    }
    if cuts.is_empty() {
        return row.to_owned();
    }
    cuts.sort_by_key(|(at, order, _)| (*at, *order));
    let mut out = String::with_capacity(row.len() + cuts.iter().map(|c| c.2.len()).sum::<usize>());
    let mut done = 0;
    for (at, _, text) in cuts {
        out.push_str(&row[done..at]);
        out.push_str(&text);
        done = at;
    }
    out.push_str(&row[done..]);
    out
}

/// 链接占的格子里要标的几段：MD-1 在标题后面接着写 ` <地址>`，排的时候整段记成一个链接。标题一段、地址一段，各自标；中间的
/// 空格和尖括号不标（SH-5b，同 Miyu 终端：地址长到被折成几行时终端自己认不全，标上以后每一截都能点）。折下来的行照它自己那一截
/// 认：`<` 打头的、`>` 收尾的去掉尖括号；没有尖括号的（标题、裸地址、地址中间的一截）整段标。
#[optimize(size)]
fn pieces(
    cells: &[ratatui::buffer::Cell],
    range: std::ops::Range<usize>,
) -> Vec<std::ops::Range<usize>> {
    let is = |k: usize, s: &str| cells.get(k).is_some_and(|c| c.symbol() == s);
    let (start, mut end) = (range.start, range.end);
    let mut out = Vec::new();
    // 地址从哪一格起：` <` 后面，或者这一行就从 `<` 起。
    let open = if is(start, "<") {
        Some(start)
    } else {
        (start + 1..end).find(|&k| is(k, "<") && is(k - 1, " "))
    };
    let from = match open {
        Some(k) => {
            if k > start + 1 {
                out.push(start..k - 1);
            }
            k + 1
        }
        None => start,
    };
    if end > from && is(end - 1, ">") {
        end -= 1;
    }
    if end > from {
        out.push(from..end);
    }
    out
}

#[cfg(test)]
#[path = "osc8_tests.rs"]
mod tests;
