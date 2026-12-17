//! 照整行找一块（CT-2，`apply_patch` 用）：补丁里一块的旧行（上下文和要删的）在原文里从游标起的第一处，照 [`super::find`]
//! 的三层看法一层一层找（精确的、宽松的、不管行首空白的），要求从一行的开头对起、到一行的末尾止。和 `find` 不同的两处：
//! 不要求唯一（同 Codex 的 `seek_sequence`：取游标后面的第一处，靠补丁里先后排好的几块和 `@@` 定位行分辨）；交回的是每一行
//! 在原文里的一段（连同行尾的换行），补丁照它拆段替换，上下文行原文一个字节不动。

use std::ops::Range;

use super::view::View;
use super::{Level, line_of};

/// 找到的一块。
#[derive(Debug, PartialEq, Eq)]
pub(in crate::tools) struct Block {
    /// 每一行在原文里的一段：从这一行的开头起，到下一行的开头止（最后一行没有换行的到原文的末尾）。
    pub(in crate::tools) lines: Vec<Range<usize>>,
    /// 不管行首空白才对上的：原文第一行开头的空白（补丁照 edit 的做法整块换、对齐缩进）。
    pub(in crate::tools) indent: Option<String>,
    /// 第一行是原文的第几行，从 1 数起。
    pub(in crate::tools) line: usize,
}

/// 在原文 `text` 里从 `from`（原文里的位置，在一行的开头）起找 `lines` 这几行，第一处。`eof` 的要落在原文的末尾（`*** End of File`）。
/// `lines` 是空的不找。
pub(in crate::tools) fn block(text: &str, lines: &[&str], from: usize, eof: bool) -> Option<Block> {
    if lines.is_empty() {
        return None;
    }
    for level in [Level::Exact, Level::Loose, Level::Indent] {
        // 每一行照这一层换过再接起来：三层的规矩都只看一行里面（行尾、行首的空白，一个字一个字换），接起来的就是整块的看法。
        let parts: Vec<String> = lines
            .iter()
            .map(|line| View::of(line, level).text.into_owned())
            .collect();
        let needle = parts.join("\n");
        // 宽松的规矩只对有正经字的有意义（同 `find`）。
        if level != Level::Exact && needle.trim().is_empty() {
            continue;
        }
        let view = View::of(text, level);
        let bytes = view.text.as_bytes();
        // 看法借着原文本身的（精确的那一层、没有 CRLF）：位置和原文一样，直接从游标起找。
        let skip = match view.text {
            std::borrow::Cow::Borrowed(_) => from,
            std::borrow::Cow::Owned(_) => 0,
        };
        let found = view.starts_at(&needle, skip).find(|&at| {
            let end = at + needle.len();
            let opens = at == 0 || bytes[at - 1] == b'\n';
            let closes = end == bytes.len() || bytes[end] == b'\n';
            // 落在原文末尾的：这一块后面最多只剩一个换行。
            let last = end == bytes.len() || (bytes[end] == b'\n' && end + 1 == bytes.len());
            opens && closes && (!eof || last) && line_start(text, origin(&view, text, at)) >= from
        });
        let Some(at) = found else {
            continue;
        };
        let mut ranges = Vec::with_capacity(parts.len());
        let mut start = at;
        for part in &parts {
            let end = start + part.len();
            let from = line_start(text, origin(&view, text, start));
            // 这一行的换行在原文里止于哪；没有换行的（原文的最后一行）到原文的末尾。
            let to = match bytes.get(end) {
                Some(b'\n') => view.original(end..end + 1).end,
                _ => text.len(),
            };
            ranges.push(from..to);
            start = end + 1;
        }
        let indent = (level == Level::Indent).then(|| {
            let first = ranges[0].start;
            let line = &text[first..ranges[0].end];
            line[..line.len() - line.trim_start_matches([' ', '\t']).len()].to_owned()
        });
        return Some(Block {
            line: line_of(text, ranges[0].start),
            lines: ranges,
            indent,
        });
    }
    None
}

/// 原文里 `at` 所在的那一行的开头。看法里一行的开头换回原文可能落在行首的空白后面（宽松的那一层整行是空白的、不管缩进的那一层）：
/// 同一行里它前面只会是空白，退回这一行的开头。
fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |n| n + 1)
}

/// 看法里第 `at` 个字节来自原文的哪里；看法的末尾对着原文的末尾。
fn origin(view: &View<'_>, text: &str, at: usize) -> usize {
    match at < view.text.len() {
        true => view.start_of(at),
        false => text.len(),
    }
}

#[cfg(test)]
#[path = "tests_block.rs"]
mod tests;
