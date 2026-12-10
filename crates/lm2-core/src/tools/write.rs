//! `write`（2026-11-27 帮手四十一照旧程序 `basesystem/write.rs` 逐分支搬）：新建一个文件，或者整体覆盖一个文件。已经在了的文件，
//! 模型看过而且现在的内容和她看到的一样才写（[`common::stale`]）；这个会话里没看过的不写，叫她先读（[`common::not_read`]，
//! 2026-11-28 帮手八十五，审计丁 1：旧程序照写）；照它原来的编码、BOM、换行写（[`super::text`]）。
//! 新文件写成 UTF-8、不带 BOM，上级目录没有的建上。写的时候先写临时文件再改名盖上去（[`crate::fs::replace`]）。记忆的目录
//! `MEMORY.md` 拿着锁读、核对、写（[`super::files::index_lock`]）；它的内容在上下文里交给过她，拿着锁的不要求先读。

use std::path::Path;

use super::common::{self, Kind, Shown, Typed, Want};
use super::text::{Style, line_count};
use super::{Args, Done, Seen, bad_args, files, ok, said_n, say};
use crate::fs::OpenError;

/// 参数的几格（旧程序的 `Args`），别名也是这一份（[`super::shape`] 照它规整）。
pub(super) const WANTS: [Want; 2] = [
    Want {
        name: "file_path",
        aliases: &["path", "filePath"],
        kind: Kind::Str,
        required: true,
    },
    Want {
        name: "content",
        aliases: &[],
        kind: Kind::Str,
        required: true,
    },
];

pub(super) fn write(
    args: &Args,
    cwd: &Path,
    stop: &dyn Fn() -> bool,
    seen: &Seen,
    memory: bool,
) -> Result<Done, Done> {
    let typed = Typed::of(&args.raw).ok_or_else(|| bad_args("invalid type: map"))?;
    let got = typed.read(&typed.root, &WANTS).map_err(|e| bad_args(&e))?;
    let path = common::text(got[0]).unwrap_or_default();
    let content = common::text(got[1]).unwrap_or_default();
    let files::Place { real, .. } = files::place(cwd, path, true, memory)?;
    let index = files::index_lock(&real);
    let before = match files::contents(&real) {
        Ok(before) => before,
        Err(OpenError::NotAFile(crate::fs::Kind::Directory)) => return Err(files::directory(path)),
        Err(OpenError::NotAFile(_)) => return Err(files::not_regular(path)),
        Err(OpenError::NotFound) => None,
        Err(OpenError::Io(e)) => return Err(common::write_failed(path, &e)),
    };
    let after = match &before {
        Some(old) => {
            // 改之前核对：看过、可现在的内容和她看到的不一样的不写；没看过的也不写（记忆的目录拿着锁的除外）。
            if let Some(refused) = common::stale(seen, path, &real, old) {
                return Err(refused);
            }
            if index.is_none()
                && let Some(refused) = common::not_read(seen, path, &real)
            {
                return Err(refused);
            }
            Style::of(old).encode(content)
        }
        None => Style::fresh().encode(content),
    };
    if stop() {
        return Err(super::guard::cancelled_running());
    }
    if before.is_none()
        && let Some(dir) = real.parent()
    {
        std::fs::create_dir_all(dir).map_err(|e| common::write_failed(path, &e))?;
    }
    crate::fs::replace(&real, &after).map_err(|e| common::write_failed(path, &e))?;
    let (template, key) = match before {
        Some(_) => (text!("write/updated.txt"), "write/updated"),
        None => (text!("write/created.txt"), "write/created"),
    };
    let shown = Shown::here(cwd).path(&real);
    let mut done = ok(
        say(template, &[("path", &shown)]),
        said_n(key, "count", line_count(content)),
    );
    done.saw(real, crate::drivers::media::sha256(&after));
    Ok(done)
}

#[cfg(test)]
mod tests;
