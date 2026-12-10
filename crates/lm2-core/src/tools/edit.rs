//! `edit`（2026-11-27 帮手四十一照旧程序 `basesystem/edit.rs` 逐分支搬）：在已有的文件里做精确替换，一次可以改几处。字段名照
//! Claude Code：`file_path`，`edits` 里每一项 `old_string`、`new_string`、`replace_all`；顶层写一处的、`edits` 写成一个对象的、
//! opencode、pi 的字段名也认。
//!
//! 每一处都对照原文件找（[`find`]：精确的、宽松的、不管行首空白的三层），唯一、不重叠；有一处出错，一处都不改。改之前和 `write`
//! 一样核对模型看过的（记忆的目录拿着锁的不核对）；对上的那一段换成 `new_string`（换行照文件的），别的地方一个字节不动，编码、
//! BOM 照原来的；解不成 UTF-8、UTF-16 的说「不是文本」。
//!
//! 报错里帮模型改对的两样（缺了哪一格、旧串里写成两个字的 `\n` 这类）在 [`hint`]。

mod find;
mod hint;
mod splice;

use std::ops::Range;
use std::path::Path;

use super::common::{self, Kind, Shown, Typed, Want};
use super::json::{Node, Val};
use super::text::Style;
use super::{Args, Done, Seen, bad_args, failed, files, ok, said, said_n, say};
use crate::fs::OpenError;
use find::Found;

/// 要改的一处。
pub(super) struct Change {
    old: String,
    new: String,
    all: bool,
}

/// 对上的一段：原文里的位置，是第几处（从 1 数起），换成什么（换行已经照文件的），是不是不管行首空白才对上的。
struct Place {
    range: Range<usize>,
    index: usize,
    new: String,
    indented: bool,
}

const fn want(
    name: &'static str,
    aliases: &'static [&'static str],
    kind: Kind,
    required: bool,
) -> Want {
    Want {
        name,
        aliases,
        kind,
        required,
    }
}

/// 参数对象的几格（旧程序的 `Args`）：`edits` 之外，照 Claude Code 写在顶层的一处也认。别名也是这一份（[`super::shape`] 照它规整）。
pub(super) const WANTS: [Want; 5] = [
    want("file_path", &["path", "filePath"], Kind::Str, true),
    want("edits", &[], Kind::Any, false),
    want("old_string", &["oldString", "oldText"], Kind::Str, false),
    want("new_string", &["newString", "newText"], Kind::Str, false),
    want("replace_all", &["replaceAll"], Kind::Bool, false),
];

/// `edits` 里一处的几格（旧程序的 `Change`）。
pub(super) const CHANGE: [Want; 3] = [
    want("old_string", &["oldString", "oldText"], Kind::Str, true),
    want("new_string", &["newString", "newText"], Kind::Str, true),
    want("replace_all", &["replaceAll"], Kind::Bool, false),
];

/// 照旧程序的 `Args`、`Edits`、`Change` 读参数（serde 的规矩，[`Typed`]）：交回路径和要改的几处。
pub(super) fn args(typed: &Typed<'_>) -> Result<(String, Vec<Change>), String> {
    let got = typed.read(&typed.root, &WANTS)?;
    let path = common::text(got[0]).unwrap_or_default().to_owned();
    let one = |node: &Node| -> Result<Change, String> {
        let got = typed.read(node, &CHANGE)?;
        Ok(Change {
            old: common::text(got[0]).unwrap_or_default().to_owned(),
            new: common::text(got[1]).unwrap_or_default().to_owned(),
            all: common::flag(got[2]),
        })
    };
    let changes = match got[1] {
        // `edits` 是一个列表，写成一个对象的也认（旧程序 `#[serde(untagged)] enum Edits`）；都不是的照 serde 的那一句。
        Some(node) => {
            let many = match &node.v {
                Val::Arr(items) => items.iter().map(one).collect::<Result<Vec<_>, _>>().ok(),
                _ => None,
            };
            match many.or_else(|| one(node).ok().map(|c| vec![c])) {
                Some(changes) => changes,
                None => {
                    // serde_json 读完整个参数对象（收尾的 `}` 也读了）才补上位置：在对象的末尾，不在 `edits` 的末尾。
                    return Err(format!(
                        "data did not match any variant of untagged enum Edits{}",
                        super::json::position(typed.text, typed.root.end)
                    ));
                }
            }
        }
        None => match (common::text(got[2]), common::text(got[3])) {
            (Some(old), Some(new)) => vec![Change {
                old: old.to_owned(),
                new: new.to_owned(),
                all: common::flag(got[4]),
            }],
            _ => Vec::new(),
        },
    };
    Ok((path, changes))
}

pub(super) fn edit(
    args_in: &Args,
    cwd: &Path,
    stop: &dyn Fn() -> bool,
    seen: &Seen,
    memory: bool,
) -> Result<Done, Done> {
    let typed = Typed::of(&args_in.raw).ok_or_else(|| bad_args("invalid type: map"))?;
    let (path, changes) = args(&typed).map_err(|e| bad_args(&e))?;
    let path = path.as_str();
    if changes.is_empty() {
        return Err(hint::no_edits(&typed.root));
    }
    let files::Place { real, .. } = files::place(cwd, path, true, memory)?;
    let shown = Shown::here(cwd);
    // 记忆的目录：拿着锁读、改、写，别的窗口同时改的不丢；锁里照这时的内容找旧串，不拿「读过以后变了」拦。
    let index = files::index_lock(&real);
    let old = match files::contents(&real) {
        Ok(Some(bytes)) => bytes,
        Ok(None) | Err(OpenError::NotFound) => return Err(common::missing(path, &real, &shown)),
        Err(OpenError::NotAFile(crate::fs::Kind::Directory)) => return Err(files::directory(path)),
        Err(OpenError::NotAFile(_)) => return Err(files::not_regular(path)),
        Err(OpenError::Io(e)) => return Err(common::read_failed(path, &e)),
    };
    if index.is_none()
        && let Some(refused) = common::stale(seen, path, &real, &old)
    {
        return Err(refused);
    }
    let style = Style::of(&old);
    // 原来的字节解成字时就用它那块内存（不另抄一份整文件），后面也不再要它。
    let Some(text) = style.strict_owned(old) else {
        return Err(failed(
            say(text!("edit/not-text.txt"), &[("path", path)]),
            said("edit/not-text", &[]),
        ));
    };
    let places = locate(path, &text, &style, &changes)?;
    // 一遍拼完（LM-39）：原来倒着一处一处 `replace_range`，长短不同的每一处都把后面整段挪一遍。
    let changed = splice::splice(text, &places);
    let after = style.encode_owned(changed);
    if stop() {
        return Err(super::guard::cancelled_running());
    }
    crate::fs::replace(&real, &after).map_err(|e| common::write_failed(path, &e))?;
    let mut message = say(text!("edit/edited.txt"), &[("path", &shown.path(&real))]);
    for place in places.iter().filter(|place| place.indented) {
        message.push_str(&say(
            text!("edit/indented.txt"),
            &[("index", &place.index.to_string())],
        ));
    }
    let mut done = ok(message, said_n("edit/edited", "count", places.len()));
    done.saw(real, crate::drivers::media::sha256(&after));
    Ok(done)
}

/// 在原文 `text` 里找每一处，照原文里的先后排好；有一处出错、两处重叠的，交回不改的结果。
fn locate(path: &str, text: &str, style: &Style, changes: &[Change]) -> Result<Vec<Place>, Done> {
    let mut places = Vec::new();
    for (index, change) in (1..).zip(changes) {
        let number = index.to_string();
        if change.old.is_empty() {
            return Err(failed(
                say(text!("edit/empty.txt"), &[("index", &number)]),
                said("edit/empty", &[("index", number)]),
            ));
        }
        if change.old == change.new {
            return Err(failed(
                say(text!("edit/same.txt"), &[("index", &number)]),
                said("edit/same", &[("index", number)]),
            ));
        }
        match find::find(text, &change.old, change.all) {
            Found::At(ranges) => {
                let new = style.lines(&change.new);
                places.extend(ranges.into_iter().map(|range| Place {
                    range,
                    index,
                    new: new.clone(),
                    indented: false,
                }));
            }
            Found::Indented { range, indent } => places.push(Place {
                new: style.lines(&find::reindent(
                    &change.new,
                    &change.old,
                    &text[range.clone()],
                    &indent,
                )),
                range,
                index,
                indented: true,
            }),
            Found::Many { count, lines } => {
                let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
                let count = count.to_string();
                let fields = [
                    ("index", number.as_str()),
                    ("path", path),
                    ("count", count.as_str()),
                    ("lines", &lines.join(", ")),
                ];
                return Err(failed(
                    say(text!("edit/not-unique.txt"), &fields),
                    said(
                        "edit/not-unique",
                        &[("index", number.clone()), ("count", count.clone())],
                    ),
                ));
            }
            Found::Missing(closest) => {
                let mut message = say(
                    text!("edit/not-found.txt"),
                    &[("index", &number), ("path", path)],
                );
                // 旧串里的 `\n` 这类写成了两个字、换成真的字唯一地对得上的：直说对得上哪几行，不再指最接近的那一行。
                if let Some((escaped, from)) = hint::unescaped(text, &change.old, change.all) {
                    message.push_str(&escaped);
                    let human = said(
                        "edit/not-found-near",
                        &[("index", number), ("line", from.to_string())],
                    );
                    return Err(failed(message, human));
                }
                let human = match closest {
                    Some(closest) => {
                        let (from, to) = (closest.from.to_string(), closest.to.to_string());
                        message.push_str(&say(
                            text!("edit/closest.txt"),
                            &[("from", &from), ("to", &to)],
                        ));
                        message.push_str(&closest.text);
                        // 多行的旧串：从它的第几行起和这几行对不上（[`find::first_differs`]）。
                        if let Some((line, file_line)) =
                            find::first_differs(text, &change.old, closest.from)
                        {
                            message.push_str(&say(
                                text!("edit/closest-differs.txt"),
                                &[
                                    ("line", &line.to_string()),
                                    ("file_line", &file_line.to_string()),
                                ],
                            ));
                        }
                        said("edit/not-found-near", &[("index", number), ("line", from)])
                    }
                    None => {
                        // 文件里没有一行像旧串的第一行（不是差几个字）；旧串、文件全是空白的没有行可比，不说。
                        let worded = |t: &str| t.lines().any(|line| !line.trim().is_empty());
                        if worded(&change.old) && worded(text) {
                            message.push_str(&say(text!("edit/no-near.txt"), &[]));
                        }
                        said("edit/not-found", &[("index", number)])
                    }
                };
                return Err(failed(message, human));
            }
        }
    }
    places.sort_by_key(|place| place.range.start);
    for pair in places.windows(2) {
        if pair[0].range.end > pair[1].range.start {
            // 照编号排：编号小的是 `first`，各自带上对上的那一段在第几行到第几行。
            let (a, b) = if pair[0].index <= pair[1].index {
                (&pair[0], &pair[1])
            } else {
                (&pair[1], &pair[0])
            };
            let (first, second) = (a.index.to_string(), b.index.to_string());
            let (first_from, first_to) = hint::lines(text, &a.range);
            let (second_from, second_to) = hint::lines(text, &b.range);
            let numbers = [first_from, first_to, second_from, second_to].map(|n| n.to_string());
            let fields = [
                ("first", first.as_str()),
                ("second", second.as_str()),
                ("path", path),
                ("first_from", &numbers[0]),
                ("first_to", &numbers[1]),
                ("second_from", &numbers[2]),
                ("second_to", &numbers[3]),
            ];
            return Err(failed(
                say(text!("edit/overlap.txt"), &fields),
                said(
                    "edit/overlap",
                    &[("first", first.clone()), ("second", second.clone())],
                ),
            ));
        }
    }
    Ok(places)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_hint;
