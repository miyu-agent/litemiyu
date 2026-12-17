//! 人附的图（T18，照 litemiyu `lm-engine/src/session/handle/attach.rs`）：认一遍（看开头的字节，[`crate::picture`]：PNG、JPEG、
//! GIF、WebP，量得出宽高，不超过 5 MB、最长边不超过 2000 像素），存成 blob（[`crate::drivers::media::blob_path`]）；剪贴板贴的
//! （`keep`）另拷一份进会话目录的 `attachments/`，记它的路径，别的记原来的真实路径。日志里只记哈希和这几格
//! （[`crate::drivers::media::Image`]）。
//!
//! 本机的文件边读边算哈希、边写进 blob 的临时文件，不整份读进内存；只留开头一小块量宽高。
//!
//! 2026-12-08 帮手一百五十九（PX-1）：大图不再自动缩小（IM-1、CF-2 拿掉了）。超过 5 MB 或者最长边超过 2000 像素的拦下
//! （[`AttachError::TooBig`]，原因码照旧是 `attachment_too_big`，Android 的应用和别的编辑器照它认），存之前只看开头和大小。

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

use crate::drivers::media::{self, Image};
use crate::picture;

/// 附不上：原因码（同旧程序 `AttachError::code`），带着是哪一张的名字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachError {
    /// 读不了（文件没了、没权限），或者存不下来。
    Unreadable(String),
    /// 超过上限（5 MB，或者最长边 2000 像素）。
    TooBig(String),
    /// 不是能发的图片。
    NotImage(String),
}

impl AttachError {
    /// 原因码：界面照它找提示的字。
    pub fn code(&self) -> &'static str {
        match self {
            AttachError::Unreadable(_) => "attachment_unreadable",
            AttachError::TooBig(_) => "attachment_too_big",
            AttachError::NotImage(_) => "attachment_not_image",
        }
    }
}

/// 一张图在哪。
pub enum Source<'a> {
    /// 本机的文件。
    File(&'a Path),
    /// 已经在内存里的。
    Held(&'a [u8]),
}

/// 解开一段标准的 base64（ACP 的编辑器交来的图片，阶段 3）：不合法的交回 `None`。
pub fn from_base64(text: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(text).ok()
}

/// 量宽高最多看开头多少字节（JPEG 的帧头可能在几段 EXIF 后面）。
const HEAD: usize = 256 * 1024;

/// 存一张：`blobs` 是 blob 的目录，`attachments` 是会话的附件目录（`keep` 的拷进去）。
///
/// # Errors
///
/// 见 [`AttachError`]。
pub fn store(
    blobs: &Path,
    attachments: &Path,
    name: &str,
    source: Source<'_>,
    keep: bool,
) -> Result<Image, AttachError> {
    let unreadable = || AttachError::Unreadable(name.to_owned());
    let from = match &source {
        Source::File(path) => Some(path.to_path_buf()),
        Source::Held(_) => None,
    };
    let (hex, (media_type, width, height)) = match source {
        Source::Held(bytes) => {
            let seen = check(bytes, bytes.len() as u64, name)?;
            (
                media::put_blob(blobs, bytes).map_err(|_| unreadable())?,
                seen,
            )
        }
        // 应急模式（阶段 3 的 P14）不写盘：整个读进来（至多 5 MB），放进内存里的那张表。
        Source::File(path) if crate::rescue::on() => {
            let mut bytes = Vec::new();
            File::open(path)
                .map_err(|_| unreadable())?
                .take(picture::MAX_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| unreadable())?;
            let seen = check(&bytes, bytes.len() as u64, name)?;
            (
                media::put_blob(blobs, &bytes).map_err(|_| unreadable())?,
                seen,
            )
        }
        Source::File(path) => stream_in(blobs, path, name)?,
    };
    // 应急模式剪贴板贴的不另拷进会话目录，不带路径（同旧程序）。
    let path = if keep && crate::rescue::on() {
        None
    } else if keep {
        let blob = media::blob_path(blobs, &hex);
        Some(media::keep(attachments, name, &blob, &hex).map_err(|_| unreadable())?)
    } else {
        from.and_then(|p| fs::canonicalize(p).ok())
    };
    Ok(Image {
        blob: hex,
        media_type: media_type.to_owned(),
        name: Some(name.to_owned()),
        path: path.map(|p| p.display().to_string()),
        width,
        height,
    })
}

/// 读一张交给工具结果的图（抽屉里的回答贴的，2026-11-28）：整张读进来（至多 5 MB 多一个字节），照 [`store`] 的规矩认格式、
/// 量宽高、比上限。不存 blob：存法照工具结果交回的图（回合写日志时存，`turn/step.rs`）。
///
/// # Errors
///
/// 见 [`AttachError`]。
pub fn picture(name: &str, source: Source<'_>) -> Result<crate::tools::Picture, AttachError> {
    let bytes = match source {
        Source::Held(bytes) => bytes.to_vec(),
        Source::File(path) => {
            let mut bytes = Vec::new();
            File::open(path)
                .and_then(|f| f.take(picture::MAX_BYTES + 1).read_to_end(&mut bytes))
                .map_err(|_| AttachError::Unreadable(name.to_owned()))?;
            bytes
        }
    };
    let (media_type, width, height) = check(&bytes, bytes.len() as u64, name)?;
    Ok(crate::tools::Picture {
        bytes,
        media_type: media_type.to_owned(),
        width,
        height,
    })
}

/// 照开头（`head`）和整个多大（`len`）定收不收（[`picture::admit`]），交回媒体类型和宽高。
fn check(head: &[u8], len: u64, name: &str) -> Result<(&'static str, u32, u32), AttachError> {
    picture::admit(&head[..head.len().min(HEAD)], len).map_err(|refused| match refused {
        picture::Refused::NotImage => AttachError::NotImage(name.to_owned()),
        picture::Refused::TooBig => AttachError::TooBig(name.to_owned()),
    })
}

/// 本机的文件边读边算哈希、边写进 blob 的临时文件，读完改名；交回哈希和认出来的媒体类型、宽高。超过上限的不存：先照开头和
/// 文件的长度看一眼（不收的一个字节都不拷），拷完再照拷了多少核对一遍（文件在这中间变了的也拦得住）。
fn stream_in(
    blobs: &Path,
    path: &Path,
    name: &str,
) -> Result<(String, (&'static str, u32, u32)), AttachError> {
    let unreadable = || AttachError::Unreadable(name.to_owned());
    let mut file = File::open(path).map_err(|_| unreadable())?;
    let len = file.metadata().map_err(|_| unreadable())?.len();
    let mut head = Vec::new();
    (&file)
        .take(HEAD as u64)
        .read_to_end(&mut head)
        .map_err(|_| unreadable())?;
    check(&head, len, name)?;
    std::io::Seek::rewind(&mut file).map_err(|_| unreadable())?;
    head.clear();
    crate::private::dirs(blobs).map_err(|_| unreadable())?;
    let tmp = blobs.join(format!(".attach.{}.tmp", std::process::id()));
    let mut out = crate::private::create(&tmp).map_err(|_| unreadable())?;
    let mut hash = media::Hasher::new();
    let mut head = Vec::new();
    let mut total = 0u64;
    let mut chunk = vec![0u8; 64 * 1024];
    let read = (|| -> Result<(), AttachError> {
        loop {
            let n = file.read(&mut chunk).map_err(|_| unreadable())?;
            if n == 0 {
                return Ok(());
            }
            total += n as u64;
            if total > picture::MAX_BYTES {
                return Err(AttachError::TooBig(name.to_owned()));
            }
            if head.len() < HEAD {
                let take = n.min(HEAD - head.len());
                head.extend_from_slice(&chunk[..take]);
            }
            hash.update(&chunk[..n]);
            out.write_all(&chunk[..n]).map_err(|_| unreadable())?;
        }
    })();
    let seen = match read.and_then(|()| check(&head, total, name)) {
        Ok(seen) => seen,
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    };
    drop(out);
    let hex = hash.finish();
    let target = media::blob_path(blobs, &hex);
    let placed = target
        .parent()
        .map_or(Ok(()), crate::private::dirs)
        .and_then(|()| {
            if target.is_file() {
                fs::remove_file(&tmp)
            } else {
                // 丢了的那张图重新存进来（FL-7）：不再当它不在。
                fs::rename(&tmp, &target).inspect(|()| crate::drivers::gone::forget(&target))
            }
        });
    placed.map_err(|_| unreadable())?;
    Ok((hex, seen))
}

#[cfg(test)]
#[path = "attach_tests.rs"]
mod tests;
