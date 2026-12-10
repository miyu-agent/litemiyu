//! `edit` 报错里帮模型改对的两样（2026-11-27 帮手六十，跑分里小模型真碰到的）：
//!
//! - 没有一处可改（[`no_edits`]）：看得出想改、但缺了一格的分开说缺的是哪一格，另列收到了哪几格（只列字段名，不回显内容）。
//!   顶层有 `old_string` 没 `new_string`、反过来、`edits` 是空的列表、什么都没有，各一句。`edits` 里的项缺格的照旧走 serde 的
//!   那一句（[`super::args`]），不到这里。
//! - 旧串对不上（[`unescaped`]）：旧串里有写成两个字的反斜杠转义（`\n`、`\t`、`\r`、`\"`、`\\`），换成它们代表的字以后照
//!   三层找法（[`super::find::find`]）**唯一地**对得上的，说一句对得上第几行到第几行。只说，不照换过的去改文件；`new_string`
//!   里的不管（文件里本来就可能要写这两个字）。换过以后对不上、不唯一的什么都不说，报错照旧。

use super::super::json::{Node, Val};
use super::super::{Done, failed, said, say};
use super::WANTS;
use super::find::{self, Found};

/// 收到的字段名最多列几个、每个最多多长（字段名是模型写的，坏掉的参数里可能很长）。
const NAMES: usize = 20;
const NAME_CHARS: usize = 64;

/// 一处都没有（[`super::args`] 读得懂、交回的是空的）：照缺的是哪一格说。`root` 是参数对象。
pub(super) fn no_edits(root: &Node) -> Done {
    let fields: &[(String, Node)] = match &root.v {
        Val::Obj(fields) => fields,
        _ => &[],
    };
    // 写了、不是 `null` 的那一格（标准名、别名都认，同 [`WANTS`]）。
    let given = |at: usize| {
        let want = &WANTS[at];
        fields.iter().any(|(key, value)| {
            (want.name == key || want.aliases.contains(&key.as_str())) && value.v != Val::Null
        })
    };
    let template = if given(1) {
        text!("edit/edits-empty.txt")
    } else {
        match (given(2), given(3)) {
            (true, false) => text!("edit/no-new.txt"),
            (false, true) => text!("edit/no-old.txt"),
            _ => text!("edit/no-edits.txt"),
        }
    };
    failed(
        say(template, &[("fields", &received(fields))]),
        said("edit/no-edits", &[]),
    )
}

/// 收到的几格：字段名照先后，值是 `null` 的后面注一句；多的、长的截掉。
fn received(fields: &[(String, Node)]) -> String {
    let mut names: Vec<String> = fields
        .iter()
        .take(NAMES)
        .map(|(key, value)| {
            let mut name: String = key.chars().take(NAME_CHARS).collect();
            if key.chars().nth(NAME_CHARS).is_some() {
                name.push('…');
            }
            if value.v == Val::Null {
                name.push_str(" (null)");
            }
            name
        })
        .collect();
    if fields.len() > NAMES {
        names.push("…".to_owned());
    }
    if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(", ")
    }
}

/// 认的几种写成两个字的反斜杠转义：写法、代表的字。照这个先后列在报错里。
const ESCAPES: [(&str, char); 5] = [
    ("\\n", '\n'),
    ("\\t", '\t'),
    ("\\r", '\r'),
    ("\\\"", '"'),
    ("\\\\", '\\'),
];

/// 旧串对不上时多试的一步：`old` 里的反斜杠转义换成真的字以后，在 `text` 里唯一地对得上的，交回说给模型看的那一句（已带行尾的
/// 换行）和从第几行起；没有转义、对不上、不唯一的是 `None`。
pub(super) fn unescaped(text: &str, old: &str, all: bool) -> Option<(String, usize)> {
    let (real, used) = unescape(old)?;
    let range = match find::find(text, &real, all) {
        Found::At(ranges) => match ranges.as_slice() {
            [one] => one.clone(),
            _ => return None,
        },
        Found::Indented { range, .. } => range,
        Found::Many { .. } | Found::Missing(_) => return None,
    };
    let (from, to) = lines(text, &range);
    let listed: Vec<&str> = ESCAPES
        .iter()
        .filter(|(written, _)| used.contains(written))
        .map(|(written, _)| *written)
        .collect();
    // 转义的写法不经 `say` 的转义（那会把反斜杠再写成两个）：先照原样填进模板，行号再照规矩填。
    let template = super::super::fill(
        text!("edit/escaped.txt"),
        &[("escapes", &listed.join(", "))],
    );
    let message = say(
        &template,
        &[("from", &from.to_string()), ("to", &to.to_string())],
    );
    Some((message, from))
}

/// 原文里的一段 `range` 从第几行到第几行（从 1 数起，含两头）：结尾落在换行上的，那个换行算前一行的。
/// 只在字的边界上切（`range` 的两头都在字的边界上）：结尾前一个字节可能在一个多字节的字中间。
pub(super) fn lines(text: &str, range: &std::ops::Range<usize>) -> (usize, usize) {
    let from = text[..range.start].matches('\n').count() + 1;
    let piece = &text[range.start..range.end];
    let inside = piece.matches('\n').count() - usize::from(piece.ends_with('\n'));
    (from, from + inside)
}

/// 把 `old` 里认的反斜杠转义换成它代表的字（从左往右一次读过：`\\n` 是一个反斜杠接 `n`）。交回换过的和用到了哪几种；一个都没有
/// 的是 `None`。
fn unescape(old: &str) -> Option<(String, Vec<&'static str>)> {
    let mut out = String::with_capacity(old.len());
    let mut used: Vec<&'static str> = Vec::new();
    let mut chars = old.chars().peekable();
    while let Some(c) = chars.next() {
        let escape = (c == '\\')
            .then(|| chars.peek().copied())
            .flatten()
            .and_then(|next| ESCAPES.iter().find(|(written, _)| written.ends_with(next)));
        match escape {
            Some((written, real)) => {
                chars.next();
                out.push(*real);
                if !used.contains(written) {
                    used.push(written);
                }
            }
            None => out.push(c),
        }
    }
    (!used.is_empty()).then_some((out, used))
}

#[cfg(test)]
mod tests {
    use super::unescape;

    #[test]
    fn escapes_are_read_once_from_the_left() {
        assert_eq!(
            unescape(r"a\nb\tc"),
            Some(("a\nb\tc".to_owned(), vec![r"\n", r"\t"]))
        );
        // `\\n` 是一个反斜杠接 `n`，不是换行。
        assert_eq!(unescape(r"x\\n"), Some(("x\\n".to_owned(), vec![r"\\"])));
        assert_eq!(
            unescape(r#"say \"hi\""#),
            Some(("say \"hi\"".to_owned(), vec![r#"\""#]))
        );
        // 认不得的、末尾单个的反斜杠照原样；一个都没有的是 `None`。
        assert_eq!(unescape(r"\d+\"), None);
        assert_eq!(unescape("plain\n"), None);
    }
}
