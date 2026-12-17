//! `apply_patch`（CT-2，2026-12-14）：照 OpenAI Codex 的补丁格式（`*** Begin Patch` … `*** End Patch`，[`parse`]）新建、删除、
//! 修改、改名文件。只经命令调（`"$LITEMIYU_BIN" tool apply_patch`，补丁从标准输入读），不交给模型当原生工具。
//!
//! - 不要求先读后改（clitools 施工单第四节）：靠补丁里的上下文行核对，对不上的整个补丁不写，报出哪个文件、哪一块、最接近的几行。
//! - 找法、拼法、编码照原来的 `edit`（[`update`]，CT-3b 删了 `edit`，这两样挪到 [`find`]、[`splice`]）：三层宽松匹配，一遍拼完；
//!   UTF-8、UTF-16、BOM、CRLF 照原来的写回。
//! - 路径照原来的 `edit` 查（[`files::place`]：数据目录、自己的环境变量拒写；记忆的 `MEMORY.md` 拿着锁改）。改、新建经链接的
//!   照它指的那一份；`*** Delete File:` 的最后一段是链接的删链接本身（[`files::link_place`]，照 Codex，CT-3d），不碰它指的那一份。
//! - 改几个文件的，全成或者全不写：先把每个文件改成什么都算好（同一个补丁里先后改同一个文件的照先后叠着算），再一个一个写；
//!   写到一半失败的，把写过的还原（[`commit`]），还原不了的在结果里说清楚哪些改了、哪些没改。
//! - 结果每个文件一行；改好的文件记下整份内容的哈希（[`Done::saw`]）。

mod commit;
pub(super) mod find;
mod parse;
pub mod place;
pub(super) mod splice;
pub mod touched;
mod update;

use std::path::{Path, PathBuf};

use super::common::{self, Kind, Shown, Typed, Want};
use super::text::Style;
use super::{Args, Done, bad_args, failed, files, ok, said, said_n, say};
use crate::fs::OpenError;
use parse::{Bad, Op, Why};

/// 参数的一格：补丁的全文。`input` 是 Codex 的工具里的名字，也认。
pub(super) const WANTS: [Want; 1] = [Want {
    name: "patch",
    aliases: &["input"],
    kind: Kind::Str,
    required: true,
}];

/// 一个文件在这次补丁里：真实的位置、补丁里头一次写的路径、原来的内容（没有的是 `None`；只改一个文件的不留，见 [`apply`]）、
/// 现在算到的内容（删掉的是 `None`）。
pub(super) struct Entry {
    real: PathBuf,
    given: String,
    original: Option<Vec<u8>>,
    now: Option<Vec<u8>>,
    /// 删的是一个链接（`*** Delete File:` 的最后一段是链接，CT-3d）：它原来指向哪里（`read_link` 原样）。`real` 是链接自己的位置，
    /// 写的时候删链接本身、不碰它指的那一份；还原时照这里重建链接。别的是 `None`。
    link: Option<PathBuf>,
    /// 记忆的目录拿着的锁（[`files::index_lock`]），写完才放。
    _lock: Option<std::fs::File>,
}

pub(super) fn apply(
    args: &Args,
    cwd: &Path,
    stop: &dyn Fn() -> bool,
    memory: bool,
) -> Result<Done, Done> {
    let typed = Typed::of(&args.raw).ok_or_else(|| super::not_an_object("apply_patch"))?;
    let got = typed.read(&typed.root, &WANTS).map_err(|e| bad_args(&e))?;
    let patch = common::text(got[0]).unwrap_or_default();
    let ops = parse::parse(patch).map_err(|bad| invalid(&bad))?;
    if ops.is_empty() {
        return Err(failed(
            say(text!("apply_patch/no-files.txt"), &[]),
            said("apply_patch/no-files", &[]),
        ));
    }
    // 只碰一个路径的（最常见）不留原来的内容：写只有一下（先写临时文件再改名），用不着还原，也就不多拿一份整文件。
    let mut paths: Vec<&str> = Vec::new();
    for op in &ops {
        let (path, to) = match op {
            Op::Add { path, .. } | Op::Delete { path } => (*path, None),
            Op::Update { path, to, .. } => (*path, *to),
        };
        paths.extend(std::iter::once(path).chain(to));
    }
    paths.sort_unstable();
    paths.dedup();
    let keep = paths.len() > 1;
    drop(paths);
    let shown = Shown::here(cwd);
    let mut entries: Vec<Entry> = Vec::new();
    let mut lines = String::new();
    // 删掉的文本文件原来有几行（CT-7a3）：补丁里没有原来的内容，界面的「文件修改」照它写删了几行。
    let mut gone: Vec<(&str, usize)> = Vec::new();
    for op in &ops {
        let line = plan(op, cwd, keep, &shown, &mut entries, &mut gone).map_err(unchanged)?;
        lines.push_str(&line);
    }
    if stop() {
        return Err(super::guard::cancelled_running());
    }
    commit::commit(&entries)?;
    if memory {
        origin(&entries, cwd);
    }
    let mut done = ok(lines, said_n("apply_patch/done", "count", entries.len()));
    if !gone.is_empty()
        && let Some(said) = &mut done.said
    {
        said.fields.push((GONE, gone_field(&gone)));
    }
    for entry in entries {
        if let Some(now) = &entry.now {
            done.saw(entry.real, crate::drivers::media::sha256(now));
        }
    }
    Ok(done)
}

/// 写进了项目记忆（`<数据目录>/projects/` 下面）的：文件夹头一次建好以后记下项目根（PM-1，[`crate::project::stamp`]）。
#[optimize(size)]
fn origin(entries: &[Entry], cwd: &Path) {
    let Ok(paths) = crate::setup::Paths::from_env() else {
        return;
    };
    let Ok(projects) = std::fs::canonicalize(paths.data.join("projects")) else {
        return;
    };
    if entries.iter().any(|e| e.real.starts_with(&projects)) {
        crate::project::stamp(&paths.data, cwd);
    }
}

/// 做成了的结果那一句（`said`，给人看的，不交给模型）里记删掉的文件原来有几行的那一格（CT-7a3）：一个文件一行，
/// `<行数>\t<补丁里写的路径>`。读不成文字的（二进制、坏的编码）、删的是链接的不记。
pub const GONE: &str = "gone";

/// [`GONE`] 那一格的字。
fn gone_field(gone: &[(&str, usize)]) -> String {
    let mut out = String::new();
    for (path, lines) in gone {
        out.push_str(&format!("{lines}\t{path}\n"));
    }
    out
}

/// 照一件事算好要写的，交回结果里它那一行（连同不管缩进才对上的几句）。删掉的文本文件原来有几行记进 `gone`。
fn plan<'p>(
    op: &Op<'p>,
    cwd: &Path,
    keep: bool,
    shown: &Shown,
    entries: &mut Vec<Entry>,
    gone: &mut Vec<(&'p str, usize)>,
) -> Result<String, Done> {
    match op {
        Op::Add { path, lines } => {
            let at = entry(cwd, path, keep, entries)?;
            let mut content = String::new();
            for line in lines {
                content.push_str(line);
                content.push('\n');
            }
            // 盖掉已经在了的照它原来的编码、BOM、换行写（同 `write`）；新文件 UTF-8、不带 BOM。
            let style = entries[at]
                .now
                .as_deref()
                .map_or_else(Style::fresh, Style::of);
            entries[at].now = Some(style.encode(&content));
            let real = entries[at].real.clone();
            Ok(say(
                text!("apply_patch/added.txt"),
                &[("path", &shown.path(&real))],
            ))
        }
        Op::Delete { path } => {
            // 最后一段是链接的删链接本身（照 Codex：它照先后在盘上删，`remove_file` 不跟链接），指向文件、目录、不存在处的一样。
            let at = match files::link_place(cwd, path)? {
                Some(own) => link_entry(own, path, entries),
                None => entry(cwd, path, keep, entries)?,
            };
            let Some(before) = entries[at].now.take() else {
                return Err(common::missing(path, &entries[at].real, shown));
            };
            // 照原来的编码读成字再数行（UTF-16、BOM、CRLF 同 `Update` 那一支）；同一个补丁里先删再删的不会到这里。
            if entries[at].link.is_none()
                && let Some(text) = Style::of(&before).strict(&before)
            {
                gone.push((*path, text.lines().count()));
            }
            let real = entries[at].real.clone();
            Ok(say(
                text!("apply_patch/deleted.txt"),
                &[("path", &shown.path(&real))],
            ))
        }
        Op::Update { path, to, chunks } => {
            let at = entry(cwd, path, keep, entries)?;
            let Some(bytes) = entries[at].now.take() else {
                return Err(common::missing(path, &entries[at].real, shown));
            };
            let style = Style::of(&bytes);
            let Some(text) = style.strict_owned(bytes) else {
                return Err(failed(
                    say(text!("apply_patch/not-text.txt"), &[("path", path)]),
                    said("apply_patch/not-text", &[]),
                ));
            };
            let changed = match update::update(text, &style, chunks) {
                Ok(changed) => changed,
                Err((miss, text)) => return Err(missed(path, &text, &miss)),
            };
            let after = style.encode_owned(changed.text);
            let from = shown.path(&entries[at].real);
            let mut out = match to {
                Some(dest) => {
                    let dest_at = entry(cwd, dest, keep, entries)?;
                    if dest_at != at {
                        entries[dest_at].now = Some(after);
                    } else {
                        entries[at].now = Some(after);
                    }
                    let dest = shown.path(&entries[dest_at].real);
                    let template = match chunks.len() {
                        1 => text!("apply_patch/moved-one.txt"),
                        _ => text!("apply_patch/moved.txt"),
                    };
                    let count = chunks.len().to_string();
                    say(
                        template,
                        &[("path", &from), ("to", &dest), ("count", &count)],
                    )
                }
                None => {
                    entries[at].now = Some(after);
                    let template = match chunks.len() {
                        1 => text!("apply_patch/updated-one.txt"),
                        _ => text!("apply_patch/updated.txt"),
                    };
                    let count = chunks.len().to_string();
                    say(template, &[("path", &from), ("count", &count)])
                }
            };
            for index in changed.indented {
                out.push_str(&say(
                    text!("apply_patch/indented.txt"),
                    &[("index", &index.to_string()), ("path", &from)],
                ));
            }
            Ok(out)
        }
    }
}

/// `path` 在这次补丁里的那一项（头一次碰到的查路径、读进来），交回它的下标。
fn entry(cwd: &Path, path: &str, keep: bool, entries: &mut Vec<Entry>) -> Result<usize, Done> {
    // 同一个补丁里前面删过的链接：后面再碰这个路径的照链接自己那一项（Codex 照先后在盘上做，删了链接再建的是一个新文件）。
    if entries.iter().any(|e| e.link.is_some())
        && let Some(own) = files::link_place(cwd, path)?
        && let Some(at) = entries
            .iter()
            .position(|e| e.link.is_some() && e.real == own)
    {
        return Ok(at);
    }
    let files::Place { real, .. } = files::place(cwd, path)?;
    if let Some(at) = entries.iter().position(|e| e.real == real) {
        return Ok(at);
    }
    let lock = files::index_lock(&real);
    let now = match files::contents(&real) {
        Ok(now) => now,
        Err(OpenError::NotFound) => None,
        Err(OpenError::NotAFile(crate::fs::Kind::Directory)) => return Err(files::directory(path)),
        Err(OpenError::NotAFile(_)) => return Err(files::not_regular(path)),
        Err(OpenError::Io(e)) => return Err(common::read_failed(path, &e)),
    };
    entries.push(Entry {
        original: now.as_ref().filter(|_| keep).cloned(),
        real,
        given: path.to_owned(),
        now,
        link: None,
        _lock: lock,
    });
    Ok(entries.len() - 1)
}

/// 要删的链接（`own` 是它自己的位置，[`files::link_place`]）在这次补丁里的那一项，交回它的下标。头一次碰到的记下它指向哪里；
/// 内容不读（不跟链接），先放一份空的当「在」，删掉以后是 `None`。读不到指向的（刚被别人删了）照「在」算，删的时候照实报。
fn link_entry(own: PathBuf, path: &str, entries: &mut Vec<Entry>) -> usize {
    if let Some(at) = entries.iter().position(|e| e.real == own) {
        return at;
    }
    let target = std::fs::read_link(&own).unwrap_or_default();
    entries.push(Entry {
        _lock: files::index_lock(&own),
        real: own,
        given: path.to_owned(),
        original: None,
        now: Some(Vec::new()),
        link: Some(target),
    });
    entries.len() - 1
}

/// 补丁读不懂：哪一行、为什么，再接正确的写法。
fn invalid(bad: &Bad<'_>) -> Done {
    let line = bad.line.to_string();
    let mut text = say(text!("apply_patch/invalid.txt"), &[("line", &line)]);
    let reason = match bad.why {
        Why::Begin => text!("apply_patch/begin.txt"),
        Why::End => text!("apply_patch/end.txt"),
        Why::Header => text!("apply_patch/header.txt"),
        Why::AddLine => text!("apply_patch/add-line.txt"),
        Why::HunkLine => text!("apply_patch/hunk-line.txt"),
        Why::UpdateEmpty => text!("apply_patch/update-empty.txt"),
        Why::HunkEmpty => text!("apply_patch/hunk-empty.txt"),
    };
    let path = bad
        .text
        .strip_prefix("*** Update File: ")
        .unwrap_or(bad.text);
    text.push_str(&say(reason, &[("text", bad.text), ("path", path)]));
    text.push_str(&say(text!("apply_patch/format.txt"), &[]));
    text.push_str(&say(text!("apply_patch/unchanged.txt"), &[]));
    failed(text, said("apply_patch/invalid", &[("line", line)]))
}

/// 对不上的一块：哪个文件、哪一块、从第几行起找的，最接近的几行，怎么改对（「一个文件都没改」由 [`unchanged`] 接上）。
fn missed(path: &str, text: &str, miss: &update::Miss) -> Done {
    let (index, wanted, mut message) = match miss {
        update::Miss::Context {
            index,
            context,
            from,
        } => (
            *index,
            context.as_str(),
            say(
                text!("apply_patch/context-missing.txt"),
                &[
                    ("path", path),
                    ("index", &index.to_string()),
                    ("from", &from.to_string()),
                    ("context", context),
                ],
            ),
        ),
        update::Miss::Lines { index, old, from } => (
            *index,
            old.as_str(),
            say(
                text!("apply_patch/not-found.txt"),
                &[
                    ("path", path),
                    ("index", &index.to_string()),
                    ("from", &from.to_string()),
                ],
            ),
        ),
    };
    if let Some(closest) = find::closest(text, wanted) {
        message.push_str(&say(
            text!("apply_patch/closest.txt"),
            &[
                ("from", &closest.from.to_string()),
                ("to", &closest.to.to_string()),
            ],
        ));
        message.push_str(&closest.text);
        if let Some((line, file_line)) = find::first_differs(text, wanted, closest.from) {
            message.push_str(&say(
                text!("apply_patch/closest-differs.txt"),
                &[
                    ("line", &line.to_string()),
                    ("file_line", &file_line.to_string()),
                ],
            ));
        }
    }
    message.push_str(&say(text!("apply_patch/mismatch-hint.txt"), &[]));
    failed(
        message,
        said(
            "apply_patch/not-found",
            &[("path", path.to_owned()), ("index", index.to_string())],
        ),
    )
}

/// 算的时候出错（路径不对、文件没有这类，照 `edit` 的那几句）：后面接一句「一个文件都没改」。
fn unchanged(mut done: Done) -> Done {
    done.output
        .push_str(&say(text!("apply_patch/unchanged.txt"), &[]));
    done
}

#[cfg(test)]
mod tests;
