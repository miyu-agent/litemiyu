//! 改了窗口大小以后等画面（AF-4，2026-12-07 帮手一百四十六）：等的是按新宽度重画的那一帧，不是「改大小以后随便哪一帧」。
//!
//! 程序一帧套在同步输出的首尾（`\x1b[?2026h` … `\x1b[?2026l`）里，一行写成「挪到第 y 行行首、整行每一格」（`lm2-ui`
//! `screen.rs` 的 `row`）：一行写出来的宽正好是这一帧的宽。改了大小以后的头一帧每一行都重写，所以看一帧里第一行写出来有多宽，
//! 就知道这一帧是按多宽画的。只认「这个字节以后画完了一帧」的等法（[`Session::frame_after`]）在忙的机器上会等到改大小以前
//! 就在路上的那一帧：屏幕上还是旧宽度的样子。

use std::time::{Duration, Instant};

use unicode_width::UnicodeWidthStr;

use super::Session;

/// 同步输出的开头、结尾。
const BEGIN: &[u8] = b"\x1b[?2026h";
const END: &[u8] = b"\x1b[?2026l";
/// 挪到第一行行首。
const FIRST_ROW: &[u8] = b"\x1b[1;1H";

impl Session {
    /// 改了窗口大小以后用：等第 `from` 个字节以后、按 `cols` 列宽画完的一帧，交回那时的正文（同 [`Session::frame_after`]）。
    pub fn frame_at(&self, from: usize, cols: u16) -> String {
        let deadline = Instant::now() + super::WAIT;
        loop {
            let drawn = {
                let raw = self.raw.lock().expect("锁得上");
                drawn_at(raw.get(from..).unwrap_or_default(), cols)
            };
            if drawn {
                return self.body();
            }
            assert!(
                Instant::now() < deadline,
                "{:?} 内没等到按 {cols} 列重画的一帧",
                super::WAIT
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// `raw` 里有没有一整帧是按 `cols` 列宽画的（那一帧里第一行写出来的宽是 `cols`）。
fn drawn_at(raw: &[u8], cols: u16) -> bool {
    let mut rest = raw;
    while let Some(start) = find(rest, BEGIN) {
        let after = &rest[start + BEGIN.len()..];
        let Some(end) = find(after, END) else {
            return false;
        };
        let frame = &after[..end];
        if first_row_width(frame) == Some(usize::from(cols)) {
            return true;
        }
        rest = &after[end + END.len()..];
    }
    false
}

/// 一帧里第一行写出来的宽：从「挪到第一行行首」到下一个挪光标（或者帧尾），去掉控制序列以后的字有多宽。这一帧没写第一行的
/// 是 `None`。
fn first_row_width(frame: &[u8]) -> Option<usize> {
    let at = find(frame, FIRST_ROW)?;
    let row = &frame[at + FIRST_ROW.len()..];
    let mut text = Vec::new();
    let mut i = 0;
    while i < row.len() {
        if row[i] != 0x1b {
            text.push(row[i]);
            i += 1;
            continue;
        }
        // `ESC [` 开头的：参数、中间字节，到结尾那个字节；结尾是 `H` 的是挪光标，这一行到这里为止。
        if row.get(i + 1) == Some(&b'[') {
            let Some(len) = row[i + 2..].iter().position(|b| (0x40..=0x7e).contains(b)) else {
                break;
            };
            if row[i + 2 + len] == b'H' {
                break;
            }
            i += 2 + len + 1;
        } else {
            i += 2;
        }
    }
    Some(String::from_utf8_lossy(&text).width())
}

/// `needle` 在 `hay` 里头一次出现的位置。
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::drawn_at;

    #[test]
    fn a_frame_is_known_by_the_width_of_its_first_row() {
        // 一帧 4 列宽：第一行「中a 」（中文占两格），带颜色；第二行另起。
        let four =
            "\x1b[?2026h\x1b[1;1H\x1b[0m\x1b[31m中a\x1b[0m \x1b[2;1H\x1b[0mxyzw\x1b[0m\x1b[?2026l";
        assert!(drawn_at(four.as_bytes(), 4));
        assert!(!drawn_at(four.as_bytes(), 5));
        // 没画完的一帧不算；只写了第二行的一帧不认。
        assert!(!drawn_at(&four.as_bytes()[..four.len() - 4], 4));
        let second = "\x1b[?2026h\x1b[2;1Habcd\x1b[?2026l";
        assert!(!drawn_at(second.as_bytes(), 4));
        // 旧宽度的一帧在前、新宽度的在后：认得出后面那一帧。
        let both = format!("\x1b[?2026h\x1b[1;1H123456\x1b[?2026l{four}");
        assert!(drawn_at(both.as_bytes(), 4));
        assert!(drawn_at(both.as_bytes(), 6));
    }
}
