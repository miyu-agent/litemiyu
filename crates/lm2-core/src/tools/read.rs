//! 读一个文件（原来的 `read` 工具，2026-11-27 帮手四十一照旧程序 `basesystem/read.rs`、`read/dir.rs` 逐分支搬；CT-3b 删了
//! `read` 这件工具，`view` 照这里读，[`at`]）：读文本文件，按行分页、带行号；读到图片交回图片本身（[`image`]）；读到目录时列出里面
//! 有什么，一样分页。读到一份文件（连同二进制的、太大的图）记下整份内容的哈希（[`Done::saw`]，压缩后重读时认这一步碰过它）。

mod image;
pub(super) mod lines;

use std::fs::File;
use std::io::{Read as _, Seek};
use std::path::Path;

use super::common::{self, OUTPUT_BYTES, Shown};
use super::{Done, failed, files, ok, said, said_n, say};
use crate::fs::{Kind, OpenError};

/// 一次最多读几行，目录一次最多列几项。
pub(super) const LINE_LIMIT: u64 = 2000;

/// 从第几行起、最多几行：没给、给了 0 或者负数的从头、照 [`LINE_LIMIT`]（同旧程序 `Args::offset`、`limit`）。
pub(super) fn window(offset: Option<i64>, limit: Option<i64>) -> (u64, u64) {
    let offset = u64::try_from(offset.unwrap_or(1)).unwrap_or(1).max(1);
    let limit = u64::try_from(limit.unwrap_or(0))
        .ok()
        .filter(|l| *l > 0)
        .map_or(LINE_LIMIT, |l| l.min(LINE_LIMIT));
    (offset, limit)
}

/// 读 `path` 从第 `offset` 行起最多 `limit` 行（`view` 照它读，CT-2）。
pub(super) fn at(
    path: &str,
    (offset, limit): (u64, u64),
    cwd: &Path,
    stop: &dyn Fn() -> bool,
) -> Result<Done, Done> {
    let files::Place { real, .. } = files::place(cwd, path)?;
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
