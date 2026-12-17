//! 命令输出里的二进制内容（CT-17）：给模型看的输出里，含有 BEL、BS、TAB、LF、VT、FF、CR、ESC 以外的 C0 控制字节的行是二进制行，
//! 连着的并成一段（两段之间夹着的不足 [`GAP`] 字节的字并进去），一段换成一行 `[... N bytes of binary data ...]`（N 是这一段原来的
//! 字节数）；别的字一个字节都不变。带颜色的（ESC）、进度条（CR、BS）、别的编码的文字（GBK 这类，没有这些字节）都不算；UTF-16
//! 的文字有 NUL，算二进制。
//!
//! 原来 `cat` 一个程序、`head` 一张图，几千个 NUL 原样进上下文，一个转义成 `\u0000` 六个字节，网关差不多一个字算一个 token，
//! 之后每个请求都带着（一次约 14,000 token）。界面画的、输出文件里存的照旧是原文。

use std::ops::Range;

use super::output::said;

/// 两段二进制之间夹着的字不足这么多字节的，并进二进制里（照 ELF 头几十行、PNG、gzip、sqlite 量的：段之间偶尔有几个可打印的字节
/// 恰好凑成一行；一行正常的文字很少短过它又夹在两段二进制中间）。
const GAP: usize = 64;

/// 是不是二进制的字节：BEL（7）、BS（8）、TAB（9）、LF（10）、VT（11）、FF（12）、CR（13）、ESC（27）以外的 C0 控制字节。
fn binary_byte(b: u8) -> bool {
    matches!(b, 0x00..=0x06 | 0x0E..=0x1A | 0x1C..=0x1F)
}

/// 这一截里有没有二进制的字节。
pub(crate) fn has_binary(bytes: &[u8]) -> bool {
    bytes.iter().copied().any(binary_byte)
}

/// 多少个字：不是接续字节的每个字节算一个（同 [`super::Capture`] 数的）。
pub(crate) fn chars(bytes: &[u8]) -> u64 {
    bytes.iter().filter(|&&b| b & 0xC0 != 0x80).count() as u64
}

/// 一段二进制换成的那一行（带行尾的换行）。
pub(crate) fn marker(bytes: u64) -> String {
    said(text!("shell/binary.txt"), &[("bytes", &bytes.to_string())])
}

/// [`Fold`] 交出来的：原样的一行（第几行、字节，带着行尾的换行），或者一段二进制（字节数、字数、第一行和最后一行是第几行）。
pub(crate) enum Emit<'a> {
    Line(u64, &'a [u8]),
    Binary {
        bytes: u64,
        chars: u64,
        first: u64,
        last: u64,
    },
}

/// 正在攒的一段二进制。
struct Run {
    bytes: u64,
    chars: u64,
    first: u64,
    last: u64,
}

/// 一行一行吃进去，交出原样的行和并好的二进制段。二进制段后面的字先攒着：攒够 [`GAP`] 字节的交出去，不够又碰上二进制的并进去。
#[derive(Default)]
pub(crate) struct Fold {
    run: Option<Run>,
    gap: Vec<(u64, Vec<u8>)>,
    gap_bytes: usize,
}

impl Fold {
    /// 第 `n` 行（带着行尾的换行；最后一行可以没有）。
    pub(crate) fn line(&mut self, n: u64, line: &[u8], emit: &mut dyn FnMut(Emit<'_>)) {
        if has_binary(line) {
            let run = self.run.get_or_insert(Run {
                bytes: 0,
                chars: 0,
                first: n,
                last: n,
            });
            for (_, held) in self.gap.drain(..) {
                run.bytes += held.len() as u64;
                run.chars += chars(&held);
            }
            self.gap_bytes = 0;
            run.bytes += line.len() as u64;
            run.chars += chars(line);
            run.last = n;
        } else if self.run.is_some() {
            self.gap.push((n, line.to_vec()));
            self.gap_bytes += line.len();
            if self.gap_bytes >= GAP {
                self.flush(emit);
            }
        } else {
            emit(Emit::Line(n, line));
        }
    }

    /// 完了：攒着的交出去。
    pub(crate) fn flush(&mut self, emit: &mut dyn FnMut(Emit<'_>)) {
        if let Some(run) = self.run.take() {
            emit(Emit::Binary {
                bytes: run.bytes,
                chars: run.chars,
                first: run.first,
                last: run.last,
            });
        }
        for (n, held) in self.gap.drain(..) {
            emit(Emit::Line(n, &held));
        }
        self.gap_bytes = 0;
    }
}

/// 一截输出分成的几块：原样的字节、一段二进制、内存里没留的中间（多少个字）。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Piece {
    Text(Vec<u8>),
    Binary { bytes: u64, chars: u64 },
    Gap { chars: u64 },
}

/// 一截字节按行分块（照 [`Fold`]）。
pub(crate) fn pieces(bytes: &[u8]) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut fold = Fold::default();
    let mut emit = |e: Emit<'_>| match e {
        Emit::Line(_, line) => match out.last_mut() {
            Some(Piece::Text(text)) => text.extend_from_slice(line),
            _ => out.push(Piece::Text(line.to_vec())),
        },
        Emit::Binary { bytes, chars, .. } => out.push(Piece::Binary { bytes, chars }),
    };
    for (n, line) in bytes.split_inclusive(|&b| b == b'\n').enumerate() {
        fold.line(n as u64 + 1, line, &mut emit);
    }
    fold.flush(&mut emit);
    out
}

/// 内存里只留了头尾的输出（中间没留 `dropped` 字节、`chars` 个字）：头的末尾、尾的开头都在二进制段里的当成同一段，字节数、字数
/// 把中间的也算进去；不然中间是一块 [`Piece::Gap`]。
pub(crate) fn joined(head: &[u8], tail: &[u8], dropped: u64, dropped_chars: u64) -> Vec<Piece> {
    if dropped == 0 {
        // 头尾连着：整个重新分（行可能跨在头尾之间）。
        let mut all = head.to_vec();
        all.extend_from_slice(tail);
        return pieces(&all);
    }
    let mut out = pieces(head);
    let mut rest = pieces(tail);
    match (out.last_mut(), rest.first()) {
        (
            Some(Piece::Binary { bytes, chars }),
            Some(&Piece::Binary {
                bytes: more,
                chars: more_chars,
            }),
        ) => {
            *bytes += dropped + more;
            *chars += dropped_chars + more_chars;
            rest.remove(0);
        }
        _ => out.push(Piece::Gap {
            chars: dropped_chars,
        }),
    }
    out.extend(rest);
    out
}

/// 拼好给模型看的字（`\r\n` 还没换），记着哪几截是换上去的那一行（二进制段、中间没留的那一句）和它们代表原来的多少个字。
#[derive(Default)]
pub(crate) struct Shown {
    pub text: String,
    /// 有没有内存里没留的中间（那一句）。
    pub gap: bool,
    marks: Vec<(Range<usize>, u64)>,
}

impl Shown {
    /// 照分好的块拼：原样的字节照 UTF-8 解（解不开的换成 U+FFFD），二进制段换成一行，中间没留的写省了多少个字（另起一行）。
    pub(crate) fn of(pieces: &[Piece]) -> Shown {
        let mut shown = Shown::default();
        for piece in pieces {
            let start = shown.text.len();
            match piece {
                Piece::Text(bytes) => shown.text.push_str(&String::from_utf8_lossy(bytes)),
                Piece::Binary { bytes, chars } => {
                    shown.text.push_str(&marker(*bytes));
                    shown.marks.push((start..shown.text.len(), *chars));
                }
                Piece::Gap { chars } => {
                    shown.gap = true;
                    if !shown.text.is_empty() && !shown.text.ends_with('\n') {
                        shown.text.push('\n');
                    }
                    let count = chars.to_string();
                    shown
                        .text
                        .push_str(&said(text!("shell/omitted.txt"), &[("count", &count)]));
                    shown.marks.push((start..shown.text.len(), *chars));
                }
            }
        }
        shown
    }

    /// 截在第 `at` 个字节的头一段：落在换上去的那一行中间的，截在那一行前面。
    pub(crate) fn end_before(&self, at: usize) -> usize {
        self.marks
            .iter()
            .find(|(r, _)| r.start < at && at < r.end)
            .map_or(at, |(r, _)| r.start)
    }

    /// 从第 `at` 个字节起的尾一段：落在换上去的那一行中间的，从那一行后面起。
    pub(crate) fn start_after(&self, at: usize) -> usize {
        self.marks
            .iter()
            .find(|(r, _)| r.start < at && at < r.end)
            .map_or(at, |(r, _)| r.end)
    }

    /// `range` 这一截（两头不在换上去的那一行中间）代表原来的多少个字：原样的照字数，换上去的照它代表的。
    pub(crate) fn covers(&self, range: Range<usize>) -> u64 {
        let mut count = 0;
        let mut at = range.start;
        for (r, chars) in &self.marks {
            if r.start >= at && r.end <= range.end {
                count += self.text[at..r.start].chars().count() as u64 + chars;
                at = r.end;
            }
        }
        count + self.text[at..range.end].chars().count() as u64
    }

    /// 结尾的至多 `most` 个字（同 `jobs::sink::tail_of`：不是从一行开头起的，下一行在后一半里的从下一行起；落在换上去的那一行
    /// 中间的从那一行后面起），连同它代表原来的多少个字。
    pub(crate) fn tail(&self, most: usize) -> (String, u64) {
        let text = &self.text;
        let total = text.chars().count();
        let mut start = 0;
        if total > most {
            start = text
                .char_indices()
                .nth(total - most)
                .map_or(text.len(), |(at, _)| at);
            if !text[..start].ends_with('\n')
                && let Some(at) = text[start..].find('\n')
                && at < (text.len() - start) / 2
            {
                start += at + 1;
            }
            start = self.start_after(start);
        }
        (text[start..].to_owned(), self.covers(start..text.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_bytes_are_binary() {
        let binary: Vec<u8> = (0u8..=0x7f).filter(|&b| binary_byte(b)).collect();
        let mut want: Vec<u8> = (0..=6).collect();
        want.extend(0x0e..=0x1a);
        want.extend(0x1c..=0x1f);
        assert_eq!(binary, want);
    }

    #[test]
    fn a_tail_does_not_start_inside_a_marker_and_counts_what_it_stands_for() {
        let mut bytes = b"x\n".repeat(100);
        bytes.extend_from_slice(&b"\0\0\0\0\n".repeat(10));
        bytes.extend_from_slice(b"end\n");
        let shown = Shown::of(&pieces(&bytes));
        assert_eq!(
            shown.text,
            format!("{}{}end\n", "x\n".repeat(100), marker(50))
        );
        let (tail, covers) = shown.tail(10);
        assert_eq!((tail.as_str(), covers), ("end\n", 4));
        let (tail, covers) = shown.tail(1000);
        assert_eq!((tail, covers), (shown.text.clone(), bytes.len() as u64));
    }
}
