//! `read`（2026-11-27 帮手四十一照旧程序 `basesystem/read.rs`、`read/dir.rs` 逐分支搬）：读文本文件，按行分页、带行号；读到图片
//! 交回图片本身（[`image`]）；读到目录时列出里面有什么，一样分页。读到一份文件（连同二进制的、太大的图）记下整份内容的哈希
//! （[`super::seen`]）：`write`、`edit` 改之前照它核对。

mod image;
pub(super) mod lines;

use std::fs::File;
use std::io::{Read as _, Seek};
use std::path::Path;

use super::common::{self, OUTPUT_BYTES, Shown, Typed, Want};
use super::{Args, Done, bad_args, failed, files, ok, said, said_n, say};
use crate::fs::{Kind, OpenError};

/// 一次最多读几行，目录一次最多列几项。
pub(super) const LINE_LIMIT: u64 = 2000;

/// 从第几行起、最多几行：没给、给了 0 或者负数的从头、照 [`LINE_LIMIT`]（同旧程序 `Args::offset`、`limit`）。
fn window(offset: Option<i64>, limit: Option<i64>) -> (u64, u64) {
    let offset = u64::try_from(offset.unwrap_or(1)).unwrap_or(1).max(1);
    let limit = u64::try_from(limit.unwrap_or(0))
        .ok()
        .filter(|l| *l > 0)
        .map_or(LINE_LIMIT, |l| l.min(LINE_LIMIT));
    (offset, limit)
}

/// 参数的几格（旧程序的 `Args`），别名也是这一份（[`super::shape`] 照它规整）。
pub(super) const WANTS: [Want; 3] = [
    Want {
        name: "file_path",
        aliases: &["path", "filePath"],
        kind: common::Kind::Str,
        required: true,
    },
    Want {
        name: "offset",
        aliases: &[],
        kind: common::Kind::I64,
        required: false,
    },
    Want {
        name: "limit",
        aliases: &[],
        kind: common::Kind::I64,
        required: false,
    },
];

pub(super) fn read(
    args: &Args,
    cwd: &Path,
    stop: &dyn Fn() -> bool,
    memory: bool,
) -> Result<Done, Done> {
    let typed = Typed::of(&args.raw).ok_or_else(|| bad_args("invalid type: map"))?;
    let got = typed.read(&typed.root, &WANTS).map_err(|e| bad_args(&e))?;
    let path = common::text(got[0]).unwrap_or_default();
    let (offset, limit) = window(common::integer(got[1]), common::integer(got[2]));
    let files::Place { real, .. } = files::place(cwd, path, false, memory)?;
    let shown = Shown::here(cwd);
    let mut file: File = match crate::fs::open_file(&real) {
        Ok(file) => file,
        Err(OpenError::NotAFile(Kind::Directory)) => {
            return Ok(list(path, &real, offset, limit));
        }
        Err(OpenError::NotFound) => return Err(common::missing(path, &real, &shown)),
        Err(OpenError::NotAFile(_)) => return Err(files::not_a_file(path)),
        Err(OpenError::Io(e)) => return Err(common::read_failed(path, &e)),
    };
    // 先看开头认图片；不是的倒回开头，照旧认编码、按行读。
    let mut head = Vec::with_capacity(crate::picture::HEAD);
    (&mut file)
        .take(crate::picture::HEAD as u64)
        .read_to_end(&mut head)
        .map_err(|e| common::read_failed(path, &e))?;
    if let Some(media_type) = crate::picture::kind(&head) {
        return Ok(image::read(path, &real, file, head, media_type, stop));
    }
    file.rewind().map_err(|e| common::read_failed(path, &e))?;
    let paged =
        lines::read(file, offset, limit, stop).map_err(|e| common::read_failed(path, &e))?;
    let mut done = match paged.page {
        // 二进制的不给内容，照样报读过：她知道它在，`write` 盖它之前照它核对。
        lines::Page::Binary => failed(
            say(text!("read/binary.txt"), &[("path", path)]),
            said("read/binary", &[("path", path.to_owned())]),
        ),
        lines::Page::Empty => ok(say(text!("read/empty.txt"), &[]), said("read/empty", &[])),
        lines::Page::PastEnd { total } => {
            let (total, offset) = (total.to_string(), offset.to_string());
            let mut said = said_n("read/past-end", "total", total.parse().unwrap_or(0));
            said.fields.push(("offset", offset.clone()));
            ok(
                say(
                    text!("read/past-end.txt"),
                    &[("total", &total), ("offset", &offset)],
                ),
                said,
            )
        }
        lines::Page::Lines {
            mut text,
            from,
            to,
            total,
        } => {
            if to < total {
                text.push_str(&more(text!("read/more.txt"), from, to, total));
            }
            ok(text, part("read/lines", "read/lines-part", from, to, total))
        }
    };
    if let Some(hash) = paged.hash {
        done.saw(real, hash);
    }
    Ok(done)
}

/// 「(Lines 1-2000 of 3000. Next: offset=2001.)」那一句。
fn more(template: &str, from: u64, to: u64, total: u64) -> String {
    say(
        template,
        &[
            ("from", &from.to_string()),
            ("to", &to.to_string()),
            ("total", &total.to_string()),
            ("next", &(to + 1).to_string()),
        ],
    )
}

/// 读了第 `from` 到第 `to`（一共 `total`）行或者项，给人看的说法：读全了的是 `key`，只读了一段的是 `whole`（同旧程序 `part`）。
fn part(key: &'static str, whole: &'static str, from: u64, to: u64, total: u64) -> super::Said {
    if from == 1 && to == total {
        return said_n(key, "count", usize::try_from(total).unwrap_or(usize::MAX));
    }
    said(
        whole,
        &[
            ("from", from.to_string()),
            ("to", to.to_string()),
            ("total", total.to_string()),
        ],
    )
}

/// 列出目录 `real` 里从第 `offset` 项起的最多 `limit` 项（旧程序 `read/dir.rs`）：照名字排，目录后面带 `/`，一次最多 64 KiB。
fn list(path: &str, real: &Path, offset: u64, limit: u64) -> Done {
    let entries = match std::fs::read_dir(real) {
        Ok(entries) => entries,
        Err(e) => return common::read_failed(path, &e),
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if dir { format!("{name}/") } else { name }
        })
        .collect();
    if names.is_empty() {
        return ok(say(text!("read/empty.txt"), &[]), said("read/empty", &[]));
    }
    names.sort();
    let total = names.len() as u64;
    if offset > total {
        let (t, o) = (total.to_string(), offset.to_string());
        let mut said = said_n("read/past-end-entries", "total", names.len());
        said.fields.push(("offset", o.clone()));
        return ok(
            say(
                text!("read/past-end-entries.txt"),
                &[("total", &t), ("offset", &o)],
            ),
            said,
        );
    }
    let mut text = String::new();
    let mut to = offset - 1;
    for name in names
        .iter()
        .skip(usize::try_from(offset - 1).unwrap_or(usize::MAX))
        .take(usize::try_from(limit).unwrap_or(usize::MAX))
    {
        if text.len() + name.len() + 1 > OUTPUT_BYTES && to >= offset {
            break;
        }
        text.push_str(name);
        text.push('\n');
        to += 1;
    }
    if to < total {
        text.push_str(&more(text!("read/more-entries.txt"), offset, to, total));
    }
    ok(
        text,
        part("read/entries", "read/entries-part", offset, to, total),
    )
}

#[cfg(test)]
mod tests;
