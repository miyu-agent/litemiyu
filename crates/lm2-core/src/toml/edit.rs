//! 改一项、删一项（照 litemiyu `lm-kernel/src/config/edit.rs` 的行为，阶段 2 块五 T2）：只动那一项，别的字节一个不变：注释、
//! 空行、先后、不认识的键都照原样。
//!
//! 做法是在原来的字上按位置换：读的时候记下每一格在第几个字节（`layout.rs`），改哪一项就只换那一段字，不把整份读成别的样子
//! 再写回去。
//!
//! - 已经有的：原地换值，行尾注释留着。
//! - 没有的：放进 `[<键的前几段>]` 那张表，接在它最后一个键那一行后面，表里还没有键的接在表头后面；那张表写成点号连着的键、
//!   行内表的，照它原来的写法接上；没有这张表的，在文件末尾新开，前面空一行。最上面那张表（只有一段的键，密钥文件平铺）的接在
//!   最后一个键后面，还没有键的放在第一个表头前面。
//! - 删掉的：连同它那一行删掉；表空了、里面也没有注释的，表头一起删（在文件末尾的，连表头前面那一行空行）。
//! - 删一整张表的（[`Change::Drop`]）：下面写着的每一格照「删掉的」一格一格删，认不认识的都删；删完空着的表头（本来就空的也算）
//!   照上一条删，里面有注释的留着。
//! - 搬一整张表的（[`Change::Move`]）：下面写着的每一格照先后把值原来的字照「没有的」写到新的那张表下面，再照上一条删旧的。
//! - 换行照这份文件原来的：第一个换行是 `\r\n` 的用 `\r\n`，没有换行的用 `\n`。
//!
//! 改完的字再读一遍，读不懂的当放不进去（[`Blocked`]），一个字节都不交出去。

use std::ops::Range;

use super::layout::{Layout, inline_entries, layout};
use super::{join, parser};

/// 改一项还是删一项。键是拆好的几段（`["providers", "deepseek", "key"]`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change<'a> {
    /// 键改成这个值（已经写成 TOML 的样子：`"zh"`、`true`、`{ secret = "deepseek" }`）；没有的加上。
    Set(&'a [String], &'a str),
    /// 删掉这个键；本来就没写的，字照原样。
    Unset(&'a [String]),
    /// 删掉这一张表下面写着的全部（删一家供应商、一个模型）；本来就没写的，字照原样。
    Drop(&'a [String]),
    /// 把前一张表下面写着的全部搬到后一张表下面（改一家供应商的编号）：认不认识的都搬，值照原来的字；后一张表下面已经写着
    /// 东西的放不进去（不并进去）。
    Move(&'a [String], &'a [String]),
}

/// 放不进去：这份字读不懂，或者这一项所在的那一组写成了别的东西（`ui = "zh"`、`[[ui]]`、键本身是一张表）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Blocked;

/// 在字 `text` 上照 `change` 改一项，交回改好的字。
///
/// # Errors
///
/// 字读不懂；这一项放不进去（[`Blocked`]）。
pub fn apply(text: &str, change: Change<'_>) -> Result<String, Blocked> {
    let path = match change {
        Change::Set(path, _) | Change::Unset(path) => path,
        Change::Drop(path) => return checked(drop_table(text, path)?),
        Change::Move(from, to) => return checked(move_table(text, from, to)?),
    };
    let layout = layout(text).map_err(|_| Blocked)?;
    let (last, group) = path.split_last().ok_or(Blocked)?;
    let section = section(&layout, group).ok_or(Blocked)?;
    let found = found(&layout, text, &section, path);
    let edited = match change {
        Change::Set(_, value) => set(text, &layout, (&section, found), group, last, value),
        Change::Unset(_) | Change::Drop(_) | Change::Move(..) => {
            unset(text, (&section, found), group)
        }
    }?;
    checked(edited)
}

/// 改完的字再读一遍：读不懂的当放不进去。
#[optimize(size)]
fn checked(edited: String) -> Result<String, Blocked> {
    match parser::parse(&edited, None) {
        Ok(_) => Ok(edited),
        Err(_) => Err(Blocked),
    }
}

/// 删一整张表 `path`：下面写着的每一格（有表头的表里的、点号连着写的、整个写成行内表的）照 [`unset`] 一格一格删，再删留下的
/// 空表头（同 [`without_empty_header`]：里面有注释的留着）。写成表的数组的、路径是空的（整份）放不进去。
#[optimize(size)]
fn drop_table(text: &str, path: &[String]) -> Result<String, Blocked> {
    if path.is_empty() {
        return Err(Blocked);
    }
    let mut text = text.to_owned();
    loop {
        let layout = layout(&text).map_err(|_| Blocked)?;
        if layout
            .headers
            .iter()
            .any(|h| h.array && starts(&h.base, path))
        {
            return Err(Blocked);
        }
        let Some(entry) = layout.entries.iter().find(|e| starts(&e.full(), path)) else {
            for header in layout.headers.iter().filter(|h| starts(&h.path, path)) {
                text = without_empty_header(&text, &header.path);
            }
            return Ok(text);
        };
        let full = entry.full();
        let group = &full[..full.len() - 1];
        let section = section(&layout, group).ok_or(Blocked)?;
        let found = Found::Value(entry.value.clone(), entry.key_start);
        let next = unset(&text, (&section, found), group)?;
        // 每一圈都删掉一行；删不动的（不会走到）当放不进去，免得转不停。
        if next == text {
            return Err(Blocked);
        }
        text = next;
    }
}

/// 搬一整张表 `from` 到 `to`：下面写着的每一格（照在文件里的先后）把值原来的字照 [`set`] 写到 `to` 下面同样的位置，再照
/// [`drop_table`] 删掉 `from`（有注释的表头留着）。两张表套在一起的、写成表的数组的、`to` 下面已经有值的放不进去；搬完再数一遍：
/// `from` 下面还剩值的（写在更上面一层的行内表里）、`to` 下面的值和搬以前 `from` 下面的数不一样的也放不进去。
#[optimize(size)]
fn move_table(text: &str, from: &[String], to: &[String]) -> Result<String, Blocked> {
    if from.is_empty() || to.is_empty() || starts(from, to) || starts(to, from) {
        return Err(Blocked);
    }
    let layout = layout(text).map_err(|_| Blocked)?;
    let array =
        |h: &super::layout::Header| h.array && (starts(&h.base, from) || starts(&h.base, to));
    let values = |doc: &super::Doc, table: &[String]| {
        doc.entries.iter().filter(|(p, _)| starts(p, table)).count()
    };
    let before = parser::parse(text, None).map_err(|_| Blocked)?;
    let count = values(&before, from);
    if layout.headers.iter().any(array) || values(&before, to) > 0 {
        return Err(Blocked);
    }
    let mut moved = text.to_owned();
    for entry in layout.entries.iter().filter(|e| starts(&e.full(), from)) {
        let mut path = to.to_vec();
        path.extend_from_slice(&entry.full()[from.len()..]);
        moved = apply(&moved, Change::Set(&path, &text[entry.value.clone()]))?;
    }
    let moved = drop_table(&moved, from)?;
    let after = parser::parse(&moved, None).map_err(|_| Blocked)?;
    match values(&after, from) == 0 && values(&after, to) == count {
        true => Ok(moved),
        false => Err(Blocked),
    }
}

/// 一组键在文件里是怎么写的。
enum Section {
    /// 最上面那张表。
    Root,
    /// 有表头的表 `[ui]`：表头从哪到哪。
    Header(Range<usize>),
    /// 点号连着写的键 `ui.language = …`：写在哪一张有表头的表里（它的路径有几段）。
    Dotted(usize),
    /// 行内表 `ui = { … }`：整个从哪到哪。
    Inline(Range<usize>),
    /// 还没有：只因为子表才有的也算，没有表头。
    Missing,
}

/// 那一项在文件里有没有。
enum Found {
    Nothing,
    /// 是个值：值从哪到哪、键从第几个字节起。
    Value(Range<usize>, usize),
    /// 是一张表（放不进去）。
    Table,
}

fn starts(path: &[String], prefix: &[String]) -> bool {
    path.len() >= prefix.len() && path[..prefix.len()] == *prefix
}

/// 有没有写成表：有这个表头、更深的表头，或者更长的键。
fn is_table(layout: &Layout, path: &[String]) -> bool {
    layout
        .headers
        .iter()
        .any(|h| starts(&h.path, path) || starts(&h.base, path))
        || layout
            .entries
            .iter()
            .any(|e| e.table.len() + e.key.len() > path.len() && starts(&e.full(), path))
}

/// 照 `group` 那几段找这一组；写成了值、表的数组的是空的（放不进去）。
fn section(layout: &Layout, group: &[String]) -> Option<Section> {
    for depth in 0..group.len() {
        let prefix = &group[..=depth];
        if let Some(e) = layout.entries.iter().find(|e| e.full() == prefix) {
            return match e.inline && depth + 1 == group.len() {
                true => Some(Section::Inline(e.value.clone())),
                false => None,
            };
        }
        if layout.headers.iter().any(|h| h.array && h.base == prefix) {
            return None;
        }
        if !is_table(layout, prefix) {
            return Some(Section::Missing);
        }
    }
    if group.is_empty() {
        return Some(Section::Root);
    }
    if let Some(h) = layout.headers.iter().find(|h| !h.array && h.path == group) {
        return Some(Section::Header(h.span.clone()));
    }
    let dotted = layout
        .entries
        .iter()
        .find(|e| e.table.len() < group.len() && starts(&e.full(), group));
    Some(match dotted {
        Some(e) => Section::Dotted(e.table.len()),
        None => Section::Missing,
    })
}

/// 这一组里 `path` 那一格。
fn found(layout: &Layout, text: &str, section: &Section, path: &[String]) -> Found {
    if let Section::Inline(span) = section {
        let last = &path[path.len() - 1];
        let inner = inline_entries(text, span);
        if let Some(one) = inner.iter().find(|one| one.key == [last.clone()]) {
            return Found::Value(one.value.clone(), one.key_start);
        }
        return match inner.iter().any(|one| one.key.first() == Some(last)) {
            true => Found::Table,
            false => Found::Nothing,
        };
    }
    if let Some(e) = layout.entries.iter().find(|e| e.full() == path) {
        return Found::Value(e.value.clone(), e.key_start);
    }
    match is_table(layout, path) {
        true => Found::Table,
        false => Found::Nothing,
    }
}

/// 改一项：有的原地换值，没有的照这一组的写法加上。
fn set(
    text: &str,
    layout: &Layout,
    (section, found): (&Section, Found),
    group: &[String],
    last: &str,
    value: &str,
) -> Result<String, Blocked> {
    match found {
        Found::Value(span, _) => return Ok(splice(text, span, value)),
        Found::Table => return Err(Blocked),
        Found::Nothing => {}
    }
    let nl = newline(text);
    let line = format!("{} = {value}", join(&[last]));
    Ok(match section {
        Section::Root => top_line(text, layout, &line, nl),
        Section::Header(header) => {
            let after = layout
                .entries
                .iter()
                .filter(|e| e.table == group)
                .map(|e| e.value.end)
                .max()
                .unwrap_or(header.end);
            insert_line(text, after, &line, nl)
        }
        Section::Dotted(anchor) => {
            let after = layout
                .entries
                .iter()
                .filter(|e| e.table.len() == *anchor && starts(&e.full(), group))
                .map(|e| e.value.end)
                .max()
                .ok_or(Blocked)?;
            let mut key: Vec<&str> = group[*anchor..].iter().map(String::as_str).collect();
            key.push(last);
            insert_line(text, after, &format!("{} = {value}", join(&key)), nl)
        }
        Section::Inline(span) => match inline_entries(text, span)
            .iter()
            .map(|one| one.value.end)
            .max()
        {
            Some(after) => splice(text, after..after, &format!(", {line}")),
            None => splice(text, span.clone(), &format!("{{ {line} }}")),
        },
        Section::Missing => append_table(text, &join(group), &line, nl),
    })
}

/// 删一项：连同它那一行删掉，表空了连表头删；行内表里的删掉这一格和它旁边的逗号。本来就没写的照原样。
fn unset(
    text: &str,
    (section, found): (&Section, Found),
    group: &[String],
) -> Result<String, Blocked> {
    let (span, key_start) = match found {
        Found::Nothing => return Ok(text.to_owned()),
        Found::Table => return Err(Blocked),
        Found::Value(span, key_start) => (span, key_start),
    };
    let line = line_start(text, span.start)..line_end(text, span.end);
    Ok(match section {
        Section::Inline(_) => splice(text, around_comma(text, key_start..span.end), ""),
        Section::Header(_) => without_empty_header(&splice(text, line, ""), group),
        _ => splice(text, line, ""),
    })
}

/// 删掉一格以后，那张有表头的表空了、里面也没有注释的：表头一起删；它在文件末尾的，连表头前面那一行空行。
fn without_empty_header(text: &str, group: &[String]) -> String {
    let Ok(layout) = layout(text) else {
        return text.to_owned();
    };
    let Some(Section::Header(header)) = section(&layout, group) else {
        return text.to_owned();
    };
    let body_start = line_end(text, header.end);
    let next = layout
        .headers
        .iter()
        .map(|h| h.span.start)
        .filter(|start| *start >= body_start)
        .min()
        .map_or(text.len(), |start| line_start(text, start));
    if !text[body_start..next].trim().is_empty() {
        return text.to_owned();
    }
    let mut start = line_start(text, header.start);
    if next == text.len() && start > 0 {
        let before = line_start(text, start - 1);
        if text[before..start].trim().is_empty() {
            start = before;
        }
    }
    splice(text, start..next, "")
}

/// 行内表里的一格 `range` 连同它后面的逗号；是最后一格的，连同它前面的逗号。
fn around_comma(text: &str, range: Range<usize>) -> Range<usize> {
    let after = &text[range.end..];
    let gap = after.len() - after.trim_start_matches([' ', '\t']).len();
    if after[gap..].starts_with(',') {
        let rest = &after[gap + 1..];
        let space = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        return range.start..range.end + gap + 1 + space;
    }
    let before = text[..range.start].trim_end_matches([' ', '\t']);
    match before.strip_suffix(',') {
        Some(kept) => kept.len()..range.end,
        None => range,
    }
}

/// 最上面那张表里加一行 `line`：接在它最后一个值那一行后面；还没有值的，放在第一张表的表头前面（放在表头后面就进了那张表），
/// 一张表都没有的接在末尾。
fn top_line(text: &str, layout: &Layout, line: &str, nl: &str) -> String {
    let last = layout
        .entries
        .iter()
        .filter(|e| e.table.is_empty())
        .map(|e| e.value.end)
        .max();
    if let Some(after) = last {
        return insert_line(text, after, line, nl);
    }
    match layout.headers.iter().map(|h| h.span.start).min() {
        Some(first) => {
            let at = line_start(text, first);
            splice(text, at..at, &format!("{line}{nl}"))
        }
        None => {
            let lead = match text.is_empty() || text.ends_with('\n') {
                true => "",
                false => nl,
            };
            format!("{text}{lead}{line}{nl}")
        }
    }
}

/// 在第 `after` 个字节所在的那一行后面插一行 `line`。那一行是最后一行、没有换行的，先补上。
fn insert_line(text: &str, after: usize, line: &str, nl: &str) -> String {
    let end = line_end(text, after);
    let lead = match text[..end].ends_with('\n') {
        true => "",
        false => nl,
    };
    splice(text, end..end, &format!("{lead}{line}{nl}"))
}

/// 在文件末尾新开一张表 `[header]`，放一行 `line`：前面空一行（已经空着的不再空，空文件不空）。
fn append_table(text: &str, header: &str, line: &str, nl: &str) -> String {
    let mut out = text.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(nl);
    }
    let body = out
        .strip_suffix('\n')
        .map(|rest| rest.strip_suffix('\r').unwrap_or(rest));
    if body.is_some_and(|body| !body.is_empty() && !body.ends_with('\n')) {
        out.push_str(nl);
    }
    out.push_str(&format!("[{header}]{nl}{line}{nl}"));
    out
}

/// 第 `at` 个字节所在那一行从哪开始。
fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |found| found + 1)
}

/// 第 `at` 个字节所在那一行到哪结束：连同换行；最后一行没有换行的到末尾。
fn line_end(text: &str, at: usize) -> usize {
    text[at..]
        .find('\n')
        .map_or(text.len(), |found| at + found + 1)
}

/// 把 `range` 那一段换成 `with`。
fn splice(text: &str, range: Range<usize>, with: &str) -> String {
    format!("{}{with}{}", &text[..range.start], &text[range.end..])
}

/// 这份字用的换行：第一个换行是 `\r\n` 的用它，别的用 `\n`。
pub fn newline(text: &str) -> &'static str {
    match text.find('\n') {
        Some(at) if text[..at].ends_with('\r') => "\r\n",
        _ => "\n",
    }
}

#[cfg(test)]
mod tests;
