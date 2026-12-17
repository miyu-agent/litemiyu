//! 命令的输出交给模型的样子（照旧程序 `lm-engine/src/basesystem/shell/output.rs`、`results.rs` 逐字节搬）：内存里只留头尾各
//! [`KEEP`] 字节，一边读一边数一共多少字节、多少个字、多少个换行；结束以后照 UTF-8 解（解不开的字节换成 U+FFFD），`\r\n` 换成
//! `\n`，超过 [`LIMIT`] 个字的截成头尾两段（能截在行尾就截在行尾），中间说省了多少个字、末尾说一共多少个字。每一段都以换行
//! 结尾，接在后面的那一句（退出码、信号、到时）也是：`resources/` 里的字带着行尾的换行（`text!` 去掉了，这里补回来）。

use std::collections::VecDeque;

use super::binary;
use crate::tools::fill;

/// 给模型看的最多多少个字（照 Claude Code）。
const LIMIT: usize = 30_000;

/// 内存里留的头、尾各多少字节：头尾各给模型看 [`LIMIT`] 的一半个字，一个字最多 4 个字节，留得下。
pub(super) const KEEP: usize = 64 * 1024;

/// 读到的输出：头 [`KEEP`] 字节、尾 [`KEEP`] 字节，一共多少字节、多少个字、多少个换行，最后一个字节。输出再多，内存也不涨。
#[derive(Default)]
pub(crate) struct Capture {
    head: Vec<u8>,
    tail: VecDeque<u8>,
    pub bytes: u64,
    chars: u64,
    breaks: u64,
    last: Option<u8>,
}

impl Capture {
    /// 又读到一段。
    pub(crate) fn push(&mut self, chunk: &[u8]) {
        self.bytes += chunk.len() as u64;
        // 不是接续字节的，就是一个字的开头。
        self.chars += chunk.iter().filter(|&&b| b & 0xC0 != 0x80).count() as u64;
        self.breaks += chunk.iter().filter(|&&b| b == b'\n').count() as u64;
        if let Some(&b) = chunk.last() {
            self.last = Some(b);
        }
        let room = KEEP.saturating_sub(self.head.len()).min(chunk.len());
        let (head, rest) = chunk.split_at(room);
        self.head.extend_from_slice(head);
        self.tail.extend(rest);
        let over = self.tail.len().saturating_sub(KEEP);
        self.tail.drain(..over);
    }

    /// 留下的头尾接起来照 UTF-8 解（解不开的字节换成 U+FFFD）：界面画的、`!` 命令记的原文。
    pub(crate) fn text(&self) -> String {
        let mut kept = self.head.clone();
        kept.extend(self.tail.iter());
        match String::from_utf8(kept) {
            Ok(text) => text,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        }
    }

    /// 最近的 `most` 个字节照 UTF-8 解（U-2，人的 `!` 命令跑着时界面画的）：开头切在一个字中间的去掉那半个字，别处解不开的
    /// 换成 U+FFFD。
    pub(crate) fn recent(&self, most: usize) -> String {
        let from_tail = self.tail.len().min(most);
        let from_head = (most - from_tail).min(self.head.len());
        let mut bytes: Vec<u8> = self.head[self.head.len() - from_head..].to_vec();
        bytes.extend(self.tail.iter().skip(self.tail.len() - from_tail));
        // 开头的接续字节是切断的半个字。
        let start = bytes
            .iter()
            .take(3)
            .take_while(|&&b| b & 0xC0 == 0x80)
            .count();
        String::from_utf8_lossy(&bytes[start..]).into_owned()
    }

    /// 一共几行：最后一行没有换行的也算一行。
    pub(crate) fn lines(&self) -> u64 {
        self.breaks + u64::from(self.last.is_some_and(|b| b != b'\n'))
    }

    /// 到时挪到后台那一刻的输出（旧程序 `Results::so_far`，阶段 3 P2）：没超过上限的整段，超过的头、一行省了多少、尾；写进
    /// 后台命令的输出文件开头。二进制段照给模型看的换成一行（[`binary`]）。
    pub(crate) fn so_far(&self) -> String {
        if let Some(shown) = self.folded() {
            return self.shorten(&shown, false);
        }
        let text = self.text();
        if text.chars().count() <= LIMIT {
            return unix(&text);
        }
        let head = front(&text, LIMIT / 2);
        let tail = back(&text, LIMIT / 2);
        let shown = (head.chars().count() + tail.chars().count()) as u64;
        let omitted = self.chars.saturating_sub(shown).to_string();
        line(unix(head)) + &said(text!("shell/omitted.txt"), &[("count", &omitted)]) + &unix(tail)
    }

    /// 给模型看的输出（旧程序 `Results::body`）：没超过上限的整段，超过的截成头尾两段，中间说省了多少，末尾说一共多少、怎么看全。
    /// 每一段都以换行结尾；什么都没输出的是空的。二进制段先换成一行（CT-17，[`binary`]）再截；全是文字的同改以前逐字节一样。
    pub(crate) fn body(&self) -> String {
        if let Some(shown) = self.folded() {
            return self.shorten(&shown, true);
        }
        let text = self.text();
        if text.chars().count() <= LIMIT {
            return line(unix(&text));
        }
        let head = front(&text, LIMIT / 2);
        let tail = back(&text, LIMIT / 2);
        let shown = (head.chars().count() + tail.chars().count()) as u64;
        let omitted = self.chars.saturating_sub(shown).to_string();
        let total = self.chars.to_string();
        line(unix(head))
            + &said(text!("shell/omitted.txt"), &[("count", &omitted)])
            + &line(unix(tail))
            + &said(text!("shell/truncated.txt"), &[("total", &total)])
    }

    /// 留下的头尾里有二进制的：分好块拼成给模型看的字（[`binary::joined`]）。没有的是 `None`，照原来的办。
    fn folded(&self) -> Option<binary::Shown> {
        let (front, back) = self.tail.as_slices();
        if !binary::has_binary(&self.head)
            && !binary::has_binary(front)
            && !binary::has_binary(back)
        {
            return None;
        }
        let tail: Vec<u8> = self.tail.iter().copied().collect();
        let kept = (self.head.len() + tail.len()) as u64;
        let dropped = self.bytes.saturating_sub(kept);
        let dropped_chars = self
            .chars
            .saturating_sub(binary::chars(&self.head) + binary::chars(&tail));
        let pieces = binary::joined(&self.head, &tail, dropped, dropped_chars);
        Some(binary::Shown::of(&pieces))
    }

    /// 换过二进制的字照 [`LIMIT`] 截（同 [`Capture::body`]、[`Capture::so_far`]）：头尾不截在换上去的那一行中间；省了多少个字
    /// 是一共的字数减去露出来的头尾代表的（原样的照字数，二进制段照它原来的字数，中间没留的那一句照它说的）；内存里没留中间的，
    /// 没超过上限也照截过的说一共多少。`whole` 的是给模型看的结果（末尾那一句、每一段以换行结尾），不然是挪到后台时写进文件的。
    fn shorten(&self, shown: &binary::Shown, whole: bool) -> String {
        let text = &shown.text;
        let total = said(
            text!("shell/truncated.txt"),
            &[("total", &self.chars.to_string())],
        );
        if text.chars().count() <= LIMIT {
            if !whole {
                return unix(text);
            }
            return line(unix(text)) + if shown.gap { &total } else { "" };
        }
        let end = shown.end_before(front(text, LIMIT / 2).len());
        let start = shown
            .start_after(text.len() - back(text, LIMIT / 2).len())
            .max(end);
        let covered = shown.covers(0..end) + shown.covers(start..text.len());
        let omitted = self.chars.saturating_sub(covered).to_string();
        let middle = said(text!("shell/omitted.txt"), &[("count", &omitted)]);
        let (head, tail) = (&text[..end], &text[start..]);
        if whole {
            line(unix(head)) + &middle + &line(unix(tail)) + &total
        } else {
            line(unix(head)) + &middle + &unix(tail)
        }
    }
}

/// 一句给模型看的字：填上字段，补回行尾的换行。
pub(crate) fn said(template: &str, fields: &[(&str, &str)]) -> String {
    let mut text = fill(template, fields);
    text.push('\n');
    text
}

/// 不是空的，就以换行结尾。
fn line(mut text: String) -> String {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// `\r\n` 换成 `\n`。
fn unix(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// 开头的 `most` 个字：最后一个换行落在后一半里的，截在它后面。
fn front(text: &str, most: usize) -> &str {
    let end = text
        .char_indices()
        .nth(most)
        .map_or(text.len(), |(at, _)| at);
    let part = &text[..end];
    match part.rfind('\n') {
        Some(at) if at >= part.len() / 2 => &part[..=at],
        _ => part,
    }
}

/// 结尾的 `most` 个字：开头已经在行首的照原样；不然第一个换行落在前一半里的，从它后面起。
fn back(text: &str, most: usize) -> &str {
    let skip = text.chars().count().saturating_sub(most);
    let start = text
        .char_indices()
        .nth(skip)
        .map_or(text.len(), |(at, _)| at);
    let part = &text[start..];
    if start == 0 || text[..start].ends_with('\n') {
        return part;
    }
    match part.find('\n') {
        Some(at) if at < part.len() / 2 => &part[at + 1..],
        _ => part,
    }
}

#[cfg(test)]
#[path = "output/tests_binary.rs"]
mod tests_binary;

#[cfg(test)]
mod tests {
    use super::*;

    fn captured(chunks: &[&[u8]]) -> Capture {
        let mut c = Capture::default();
        for chunk in chunks {
            c.push(chunk);
        }
        c
    }

    #[test]
    fn short_output_ends_with_a_newline_and_crlf_becomes_lf() {
        assert_eq!(captured(&[b"ok"]).body(), "ok\n");
        assert_eq!(captured(&[b"a\r\nb\r", b"\n"]).body(), "a\nb\n");
        assert_eq!(captured(&[]).body(), "");
        assert_eq!(captured(&[b"x\ny"]).lines(), 2);
        assert_eq!(captured(&[b"x\ny\n"]).lines(), 2);
        assert_eq!(captured(&[b"\xff\xfe x\n"]).body(), "\u{fffd}\u{fffd} x\n");
    }

    /// 超过 3 万个字的截成头尾两段，截在行尾；省掉和一共的数照字数（旧程序 `output/tests.rs` 的算法）。
    #[test]
    fn long_output_is_cut_at_line_ends_and_counted_in_characters() {
        let text: String = (1..=20_000).map(|n| format!("{n}\n")).collect();
        let c = captured(&[text.as_bytes()]);
        let body = c.body();
        let total = text.chars().count();
        assert!(body.starts_with("1\n2\n3\n"), "{}", &body[..20]);
        assert!(body.ends_with(&format!(
            "19999\n20000\n(Showed the start and end of {total} characters.)\n"
        )));
        let (head, rest) = body.split_once("[... ").expect("有省掉的那一句");
        assert!(head.ends_with('\n'), "头一段截在行尾");
        let tail = rest.split_once("...]\n").expect("收尾").1;
        let shown = head.chars().count() + tail.chars().count()
            - "(Showed the start and end of  characters.)\n"
                .chars()
                .count()
            - total.to_string().len();
        assert!(
            rest.starts_with(&format!("{} characters omitted", total - shown)),
            "省掉的字数是一共的减去露出来的"
        );
        // 三个字节的字：头尾各一万五千个字也留得下（各 64 kB）。
        let wide = "中文字符很长的一行\n".repeat(20_000);
        let c = captured(&[wide.as_bytes()]);
        let body = c.body();
        let omitted = wide.chars().count() - 2 * 15_000;
        assert!(
            body.contains(&format!("[... {omitted} characters omitted ...]\n")),
            "{}",
            &body[44_000..45_200]
        );
    }
}
