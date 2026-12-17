//! `apply_patch` 找一块的看法和对不上时的提示（原来是 `edit` 找 `old_string` 的那一份，2026-11-27 帮手四十一照旧程序
//! `basesystem/edit/find.rs` 搬；`10-自带软件.md` 第六节「`edit` 的细则」；CT-3b 删了 `edit`，只留 `apply_patch` 用的几样）。和
//! 旧程序不同的一处：旧程序宽松的那一层逐字做 NFKC（`unicode-normalization`），这里不加依赖，只换最常见的几类兼容字（全角的
//! ASCII、省略号、几个连字和上标数字，[`view`] 里的 `nfkc`），组合用的附加符号不合成。
//!
//! 三层看法：精确的只把 CRLF 当 LF 看；宽松的另外不管每一行末尾的空白，弯引号、破折号、各种空格当成普通的，逐字做
//! NFKC（参考 pi）；第三层（施工 E-D，空白兜底）另外不管每一行开头的空白。先给原文造一份看法，记下看法里每个字节来自原文的
//! 哪一段；要找的照同样的办法换过，在看法里找，找到的照记下的换回原文里的位置（[`block`]）。不管行首空白才对上的，新的那段照
//! 原文那几行的缩进对齐（[`reindent`]）。一块都对不上的，找最接近的那几行（[`closest`]、[`first_differs`]）。

use std::collections::BTreeMap;

use super::super::read::lines::cut;
use view::View;

/// 最接近的最多带几行。
const LINES: usize = 10;

/// 最像的那一行，两个字一组比，相同的组过了这个比例，才算最接近。
const NEAR: f64 = 0.5;

/// 最接近的那几行。
#[derive(Debug, PartialEq, Eq)]
pub(in crate::tools) struct Closest {
    /// 从第几行起，从 1 数起。
    pub(in crate::tools) from: usize,
    /// 到第几行，含这一行。
    pub(in crate::tools) to: usize,
    /// 这几行，照 `read` 的样子带上行号：行号、一个制表符、原文。
    pub(in crate::tools) text: String,
}

/// 看法的两层。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Exact,
    Loose,
    /// 宽松的之外，另外不管每一行开头的空白（施工 E-D）。
    Indent,
}

/// 新的那段照原文的缩进对齐（施工 E-D）：`old` 是她给的原文，`matched` 是原文里对上的那一段（从第一行头一个不是空白的字
/// 起），那一行开头的空白是 `indent`。每一行的缩进拆成「第一行的那份」加「几级」：她的一级是 `old` 里最窄的那一级，原文的
/// 一级是 `matched` 里最窄的那一级，几级照她的数、每级换成原文的写法；拆不开的照原样接在原文的那份后面。第一行的缩进原文
/// 里本来就在，去掉；空行照旧。
pub(in crate::tools) fn reindent(new: &str, old: &str, matched: &str, indent: &str) -> String {
    let theirs = lead(old.lines().next().unwrap_or(""));
    let unit_theirs = unit(old.lines().skip(1), theirs);
    let unit_file = unit(matched.lines().skip(1), indent);
    let mut out = String::with_capacity(new.len());
    for (i, line) in new.split_inclusive('\n').enumerate() {
        if line.trim().is_empty() {
            out.push_str(line);
            continue;
        }
        let deeper = lead(line)
            .strip_prefix(theirs)
            .unwrap_or_else(|| lead(line));
        let levels = match (unit_theirs, unit_file) {
            (Some(theirs), Some(file))
                if deeper.len().is_multiple_of(theirs.len())
                    && deeper == theirs.repeat(deeper.len() / theirs.len()) =>
            {
                file.repeat(deeper.len() / theirs.len())
            }
            _ => deeper.to_string(),
        };
        if i > 0 {
            out.push_str(indent);
            out.push_str(&levels);
        }
        out.push_str(&line[lead(line).len()..]);
    }
    out
}

/// 一行开头的空白。
fn lead(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// 一级缩进：`lines` 里不空的几行，开头去掉 `base` 以后剩下的空白，最窄的那份；都没有的是空的。
fn unit<'a>(lines: impl Iterator<Item = &'a str>, base: &str) -> Option<&'a str> {
    lines
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| lead(line).strip_prefix(base))
        .filter(|deeper| !deeper.is_empty())
        .min_by_key(|deeper| deeper.len())
}

/// 原文里第 `at` 个字节在第几行，从 1 数起。
fn line_of(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

/// 一个都对不上：拿 `old` 第一行不空的那一行，跟原文每一行比像不像，最像的过了一半，就交回从那一行起、和 `old`
/// 一样多的几行（最多 [`LINES`] 行）。
pub(in crate::tools) fn closest(text: &str, old: &str) -> Option<Closest> {
    let old_lines: Vec<&str> = old.lines().collect();
    let (skipped, first) = old_lines
        .iter()
        .enumerate()
        .find(|(_, line)| !line.trim().is_empty())?;
    let key = loose_line(first);
    let lines: Vec<&str> = text.lines().collect();
    let mut best: Option<(f64, usize)> = None;
    for (at, line) in lines.iter().enumerate() {
        let score = alike(&key, &loose_line(line));
        if best.is_none_or(|(top, _)| score > top) {
            best = Some((score, at));
        }
    }
    let (score, at) = best?;
    if score < NEAR {
        return None;
    }
    let from = at.saturating_sub(skipped);
    let to = (from + old_lines.len().clamp(1, LINES)).min(lines.len()) - 1;
    let text = lines[from..=to]
        .iter()
        .zip(from + 1..)
        .map(|(line, number)| format!("{number}\t{}\n", cut(line)))
        .collect();
    Some(Closest {
        from: from + 1,
        to: to + 1,
        text,
    })
}

/// 多行的 `old` 和最接近的那几行（[`closest`] 交回的 `from`，从 1 数起）一行对一行（2026-11-27 帮手六十）：照宽松的看法、不管两头
/// 的空白比（[`loose_line`]，找的时候宽松的那一层、不管缩进的那一层也不看这些），第一行对不上的交回 (它是 `old` 的第几行,
/// 原文的第几行)，都从 1 数起。只有一行的、`old` 开头有空行而 `from` 是第 1 行（[`closest`] 可能把起点截在了文件头上，对不齐）
/// 的、对不上以前原文先到了头的、每一行都对得上的（差在比不出来的地方，比如空行里的空白）交回 `None`：这几种说不准差在哪，不说。
pub(in crate::tools) fn first_differs(
    text: &str,
    old: &str,
    from: usize,
) -> Option<(usize, usize)> {
    let old_lines: Vec<&str> = old.lines().collect();
    let lines: Vec<&str> = text.lines().collect();
    let leading_blank = old_lines.first().is_some_and(|line| line.trim().is_empty());
    if old_lines.len() < 2 || from == 0 || (from == 1 && leading_blank) {
        return None;
    }
    let from = from - 1;
    for (i, old) in old_lines.iter().enumerate() {
        let line = lines.get(from + i)?;
        if loose_line(line) != loose_line(old) {
            return Some((i + 1, from + i + 1));
        }
    }
    None
}

/// 一行宽松的看法，去掉两头的空白：比像不像用。
fn loose_line(line: &str) -> String {
    View::of(line, Level::Loose).text.trim().to_string()
}

/// 两段字有多像：两个字一组，相同的组占两边组数的比例（Dice 系数）。一模一样的是 1。
fn alike(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    let (left, right) = (pairs(a), pairs(b));
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let mut counts: BTreeMap<(char, char), usize> = BTreeMap::new();
    for pair in &right {
        *counts.entry(*pair).or_default() += 1;
    }
    let mut common = 0usize;
    for pair in &left {
        if let Some(count) = counts.get_mut(pair)
            && *count > 0
        {
            *count -= 1;
            common += 1;
        }
    }
    let total = left.len() + right.len();
    (2 * common) as f64 / total as f64
}

/// 相邻两个字一组。
fn pairs(text: &str) -> Vec<(char, char)> {
    let chars: Vec<char> = text.chars().collect();
    chars.windows(2).map(|pair| (pair[0], pair[1])).collect()
}

mod block;
mod view;

pub(in crate::tools) use block::{Block, block};

#[cfg(test)]
mod tests;
