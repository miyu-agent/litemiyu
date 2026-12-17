//! 照补丁改一个文件的内容（CT-2）：照 Codex `file_update.rs` 的 `compute_replacements` 的次序找每一块，找法换成 `edit` 的三层
//! （[`find::block`]），拼法用 `edit` 的 [`splice::splice`]（ED-1～3：一遍拼完，不随块数放大内存）。
//!
//! - 游标从文件开头起，只往后走：有定位行的先从游标起找它（一整行），游标挪到它后面；旧行（上下文和删的）从游标起找第一处，
//!   找不到、最后一行是空行的去掉那一行再找一次（同 Codex）；找到了游标挪到这一块后面。
//! - 精确的、宽松的那一层对上的：照上下文行拆成几段，只换删的、加的那几段，上下文行原文一个字节不动（同 Codex）。不管缩进那一层
//!   对上的：整块换掉，新的几行照 `edit` 的做法对齐原文的缩进（[`find::reindent`]）。
//! - 只加不删的一块：有定位行的加在定位行后面，没有的加在文件末尾（Codex 都加在末尾）。
//! - 新行的换行照文件的（[`Style::lines`]）；文件最后一行本来没有换行的，改完照旧没有（Codex 一律补上）。

use super::find::{self, Block};
use super::parse::Chunk;
use super::splice::{self, Rule};
use crate::tools::text::Style;

/// 对不上的一块。
pub(super) enum Miss {
    /// 定位行找不到：第几块、定位行、从第几行起找的（游标在第几行，从 1 数起）。
    Context {
        index: usize,
        context: String,
        from: usize,
    },
    /// 旧行找不到：第几块、旧行接起来的样子、从第几行起找的。
    Lines {
        index: usize,
        old: String,
        from: usize,
    },
}

/// 改好的：新内容、几块是不管缩进才对上的（第几块，照先后）。
pub(super) struct Changed {
    pub(super) text: String,
    pub(super) indented: Vec<usize>,
}

/// 照 `chunks` 改 `text`（已经解成字的整个文件）。
/// 对不上的交回哪一块对不上，和原样的内容（报最接近的几行用）。
pub(super) fn update(
    text: String,
    style: &Style,
    chunks: &[Chunk<'_>],
) -> Result<Changed, (Miss, String)> {
    let mut cursor = 0;
    let mut rules: Vec<Rule> = Vec::new();
    let mut indented = Vec::new();
    for (index, chunk) in (1..).zip(chunks) {
        if let Some(context) = chunk.context {
            match find::block(&text, &[context], cursor, false) {
                Some(found) => cursor = found.lines[0].end,
                None => {
                    let from = line_at(&text, cursor);
                    let context = context.to_owned();
                    return Err((
                        Miss::Context {
                            index,
                            context,
                            from,
                        },
                        text,
                    ));
                }
            }
        }
        if chunk.old.is_empty() {
            let at = match chunk.context {
                Some(_) => cursor,
                None => text.len(),
            };
            rules.push(rule(style, inserted(&text, at, &chunk.new), at..at));
            continue;
        }
        let (mut old, mut new) = (&chunk.old[..], &chunk.new[..]);
        let mut found = find::block(&text, old, cursor, chunk.eof);
        if found.is_none() && old.last().is_some_and(|l| l.is_empty()) {
            old = &old[..old.len() - 1];
            if new.last().is_some_and(|l| l.is_empty()) {
                new = &new[..new.len() - 1];
            }
            found = find::block(&text, old, cursor, chunk.eof);
        }
        let Some(found) = found else {
            let from = line_at(&text, cursor);
            let old = chunk.old.join("\n");
            return Err((Miss::Lines { index, old, from }, text));
        };
        cursor = found.lines.last().map_or(cursor, |l| l.end);
        match &found.indent {
            Some(indent) => {
                indented.push(index);
                rules.push(whole(&text, style, (old, new), (&found, indent)));
            }
            None => split(&text, style, (old, new, &chunk.keep), &found, &mut rules),
        }
    }
    let text = splice::splice(text, &rules);
    Ok(Changed { text, indented })
}

/// 一段：换成什么（换行照文件的）、原文里的哪一段。
fn rule(style: &Style, new: String, range: std::ops::Range<usize>) -> Rule {
    Rule {
        new: style.lines(&new),
        ranges: vec![range],
    }
}

/// 精确、宽松那一层对上的：照上下文行（`keep`，旧行、新行里各是第几行）拆成几段，每一段换掉删的几行、换上加的几行（Codex
/// `compute_replacements` 的那一圈）。
fn split(
    text: &str,
    style: &Style,
    (old, new, keep): (&[&str], &[&str], &[(usize, usize)]),
    found: &Block,
    rules: &mut Vec<Rule>,
) {
    let (mut old_at, mut new_at) = (0, 0);
    let run = |from: usize, to: usize, lines: &[&str], rules: &mut Vec<Rule>| {
        let range = match from < to {
            true => found.lines[from].start..found.lines[to - 1].end,
            false => {
                let at = found
                    .lines
                    .get(from)
                    .map_or_else(|| found.lines[from - 1].end, |l| l.start);
                at..at
            }
        };
        let new = match range.is_empty() {
            true => inserted(text, range.start, lines),
            false => replaced(text, range.end, lines),
        };
        rules.push(rule(style, new, range));
    };
    for &(old_keep, new_keep) in keep {
        if old_keep >= old.len() || new_keep >= new.len() {
            break;
        }
        if old_at != old_keep || new_at != new_keep {
            run(old_at, old_keep, &new[new_at..new_keep], rules);
        }
        old_at = old_keep + 1;
        new_at = new_keep + 1;
    }
    if old_at != old.len() || new_at != new.len() {
        run(old_at, old.len(), &new[new_at..], rules);
    }
}

/// 不管缩进那一层对上的：整块（从第一行的开头起）换成新的几行，照原来 `edit` 的做法对齐原文的缩进（[`find::reindent`]）。
fn whole(
    text: &str,
    style: &Style,
    (old, new): (&[&str], &[&str]),
    (found, indent): (&Block, &str),
) -> Rule {
    let start = found.lines[0].start;
    let end = found.lines.last().map_or(start, |l| l.end);
    let mut out = String::new();
    if !new.is_empty() {
        let matched = text[start + indent.len()..end].trim_end_matches(['\r', '\n']);
        out.push_str(indent);
        out.push_str(&find::reindent(
            &new.join("\n"),
            &old.join("\n"),
            matched,
            indent,
        ));
        if text[..end].ends_with('\n') {
            out.push('\n');
        }
    }
    rule(style, out, start..end)
}

/// 换掉止于 `end` 的几行的新内容：每行带换行；换掉的到了文件末尾、末尾没有换行的，最后一行也不带。
fn replaced(text: &str, end: usize, lines: &[&str]) -> String {
    let mut out = lines.join("\n");
    if !lines.is_empty() && !(end == text.len() && !text.ends_with('\n')) {
        out.push('\n');
    }
    out
}

/// 加在 `at`（一行的开头，或者文件末尾）的几行：每行带换行；加在没有换行的最后一行后面的，先补一个换行、最后一行不带。
fn inserted(text: &str, at: usize, lines: &[&str]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    if at == text.len() && !text.is_empty() && !text.ends_with('\n') {
        return format!("\n{}", lines.join("\n"));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// 原文里 `at` 在第几行，从 1 数起。
fn line_at(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}
