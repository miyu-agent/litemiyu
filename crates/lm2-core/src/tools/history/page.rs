//! 一页怎么写（旧程序 `basesystem/history/page.rs`、`time.rs`）：「找」一条一行、新的在前；「读」照先后，一条头一行、下面是原文。
//! 整页最多 [`PAGE`] 个字。时刻照这个会话的时区写到分钟，`since`、`until` 写 `2026-09-29 14:00` 或者只写日期。

use super::super::fill;

/// 一页最多多少个字（Unicode 字符）。
pub(super) const PAGE: usize = 30_000;
/// 「找」摘出来的一段最多多少个字。
const SNIPPET: usize = 200;

/// 一条：序号、显示的时刻、谁说的、原文（「找」攒着的不留原文）。
pub(super) struct Entry {
    pub seq: u64,
    pub at: String,
    /// `user`、`assistant`、`tool`；别的会话发来的话写 `session <短编号>`（`history/session.txt`，C-3）。
    pub who: String,
    pub text: String,
}

/// 「找」攒着的一条：条目、摘出来的一段。
pub(super) struct Found {
    pub entry: Entry,
    pub snippet: String,
}

/// 写好的一页：给她看的，第一条、最后一条的序号，一共几条。
pub(super) struct Page {
    pub text: String,
    pub first: u64,
    pub last: u64,
    pub total: usize,
}

/// 「找」：`found` 是命中的最新几条，照先后；新的在前，一页最多 `limit` 条。
pub(super) fn found(found: &[Found], total: usize, limit: usize) -> Page {
    let mut text = String::new();
    let mut chars = 0;
    let mut shown: Vec<u64> = Vec::new();
    for one in found.iter().rev().take(limit) {
        let e = &one.entry;
        let line = format!("#{} {} {}: {}\n", e.seq, e.at, e.who, one.snippet);
        let size = line.chars().count();
        if !shown.is_empty() && chars + size > PAGE {
            break;
        }
        chars += size;
        text.push_str(&line);
        shown.push(e.seq);
    }
    let (first, last) = (*shown.last().unwrap_or(&0), *shown.first().unwrap_or(&0));
    if shown.len() < total {
        text.push_str(&fill(
            text!("history/more-found.txt"),
            &[
                ("shown", &shown.len().to_string()),
                ("total", &total.to_string()),
                ("next", &first.saturating_sub(1).to_string()),
            ],
        ));
    }
    Page {
        text,
        first,
        last,
        total,
    }
}

/// 「读」：照先后，从第一条起，最多 `limit` 条，整页不超过 [`PAGE`] 个字；第一条就超过的截到放得下。`total` 只用来认后面还有没有。
pub(super) fn read(entries: &[Entry], total: usize, limit: usize) -> Page {
    let mut text = String::new();
    let mut chars = 0;
    let mut shown: usize = 0;
    for e in entries.iter().take(limit) {
        let head = format!("#{} {} {}\n", e.seq, e.at, e.who);
        let gap = if shown == 0 { "" } else { "\n" };
        let size = gap.len() + head.chars().count() + e.text.chars().count() + 1;
        if shown > 0 && chars + size > PAGE {
            break;
        }
        text.push_str(gap);
        text.push_str(&head);
        if size > PAGE {
            let room = PAGE.saturating_sub(head.chars().count() + 1);
            let whole = e.text.chars().count();
            text.extend(e.text.chars().take(room));
            text.push('\n');
            text.push_str(&fill(
                text!("history/cut.txt"),
                &[("shown", &room.to_string()), ("total", &whole.to_string())],
            ));
            shown += 1;
            break;
        }
        text.push_str(&e.text);
        text.push('\n');
        chars += size;
        shown += 1;
    }
    let first = entries.first().map_or(0, |e| e.seq);
    let last = entries.get(shown.saturating_sub(1)).map_or(0, |e| e.seq);
    if shown < total {
        text.push_str(&fill(
            text!("history/more-read.txt"),
            &[
                ("first", &first.to_string()),
                ("last", &last.to_string()),
                ("next", &(last + 1).to_string()),
            ],
        ));
    }
    Page {
        text,
        first,
        last,
        total,
    }
}

/// 一条命中的：空白收过的原文、第一处命中从第几个字起、命中的词多少个字。
pub(super) struct Hit {
    pub text: String,
    pub at: usize,
    pub len: usize,
}

/// `text` 里每个词（已经转成小写）都有的，交回第一处命中；不分大小写，中文不分词。比之前连着的空白收成一个空格。
pub(super) fn hit(text: &str, words: &[String]) -> Option<Hit> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let folded = fold(&text);
    let mut first: Option<(usize, usize)> = None;
    for word in words {
        let byte = folded.find(word.as_str())?;
        let at = origin(&text, byte);
        let len = word.chars().count();
        if first.is_none_or(|(earliest, _)| at < earliest) {
            first = Some((at, len));
        }
    }
    let (at, len) = first?;
    Some(Hit { text, at, len })
}

/// 一个字一个字转成小写。
fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let mut folded = String::with_capacity(text.len());
    for c in text.chars() {
        folded.extend(c.to_lowercase());
    }
    folded
}

/// [`fold`] 转出来的第 `byte` 个字节起的那个字，来自原文的第几个字。
fn origin(text: &str, byte: usize) -> usize {
    if text.is_ascii() {
        return byte;
    }
    let mut end = 0;
    for (k, c) in text.chars().enumerate() {
        end += c.to_lowercase().map(char::len_utf8).sum::<usize>();
        if end > byte {
            return k;
        }
    }
    text.chars().count()
}

/// 摘第 `at` 个字起、长 `len` 个字的命中前后一段，一共最多 [`SNIPPET`] 个字；前后截掉了的写 `…`。
pub(super) fn snippet(text: &str, at: usize, len: usize) -> String {
    let count = text.chars().count();
    if count <= SNIPPET {
        return text.to_owned();
    }
    let before = SNIPPET.saturating_sub(len) / 2;
    let start = at.saturating_sub(before).min(count - SNIPPET);
    let end = start + SNIPPET;
    let byte = |k: usize| text.char_indices().nth(k).map_or(text.len(), |(b, _)| b);
    let mut out = String::with_capacity(SNIPPET * 4 + 6);
    if start > 0 {
        out.push('…');
    }
    out.push_str(&text[byte(start)..byte(end)]);
    if end < count {
        out.push('…');
    }
    out
}

/// 毫秒的时刻照时区（比 UTC 早 `offset` 毫秒）写到分钟：`2026-09-29 14:00`。
pub(super) fn minute(at: i64, offset: i64) -> String {
    let (date, time) = crate::clock::civil((at + offset).div_euclid(1000));
    format!("{date} {time}")
}

/// 读 `since`、`until`：那一分钟（只写日期的是那一天）从哪一刻起、到哪一刻为止（不含），毫秒。写得不对、日期钟点不存在的没有。
pub(super) fn span(text: &str, offset: i64) -> Option<(i64, i64)> {
    let text = text.trim();
    let (date, clock) = match text.find([' ', 'T']) {
        Some(at) => (&text[..at], Some(text[at + 1..].trim_start())),
        None => (text, None),
    };
    let [y, m, d] = numbers(date, '-', [(4, 4), (1, 2), (1, 2)])?;
    let (h, min, width) = match clock {
        Some(clock) => {
            let clock = clock.split(':').take(2).collect::<Vec<_>>().join(":");
            let [h, min] = numbers(&clock, ':', [(1, 2), (2, 2)])?;
            (h, min, 60_000)
        }
        None => (0, 0, 86_400_000),
    };
    if !(1..=12).contains(&m) || h > 23 || min > 59 || !(0..=9999).contains(&y) {
        return None;
    }
    let (month, day) = (u32::try_from(m).ok()?, u32::try_from(d).ok()?);
    let days = crate::clock::days(y, month, day);
    // 日期不存在的（2 月 30 日）换回来对不上。
    if crate::clock::date(days) != (y, month, day) {
        return None;
    }
    let start = days * 86_400_000 + (h * 60 + min) * 60_000 - offset;
    Some((start, start + width))
}

/// 照 `sep` 拆成几段数字，每一段的位数在 `widths` 里。
fn numbers<const N: usize>(text: &str, sep: char, widths: [(usize, usize); N]) -> Option<[i64; N]> {
    let parts: Vec<&str> = text.split(sep).collect();
    if parts.len() != N {
        return None;
    }
    let mut out = [0; N];
    for (k, (part, (lo, hi))) in parts.iter().zip(widths).enumerate() {
        if part.len() < lo || part.len() > hi || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        out[k] = part.parse().ok()?;
    }
    Some(out)
}
