//! 旧会话里已经存着的大图（2026-12-03 帮手一百三十八，IM-1；2026-12-08 帮手一百五十九改，PX-1）：以前进图只拦 5 MB、每边
//! 8000 像素，存着的图可能每边几千像素；一次请求里的图超过 20 张时，Anthropic 拒绝有一边超过 2000 像素的图，整个请求失败。
//! 大图自动缩小拿掉了以后，拼请求时遇到有一边超过 [`MAX_SIDE`] 的旧图不再缩，换成一句说明（[`left_out`]），保证请求发得出去。
//!
//! 只有一种例外：IM-1 到 PX-1 之间的程序已经替这张图缩好过一份（原图旁边记着 `<哈希>.fit`，里面是 `ok <缩好的哈希>`，缩好的
//! blob 还在），照旧发那一份：这个会话以前的请求里发的就是它，模型看过，提示缓存的前缀也不变。记着 `no` 的、记的 blob 不在了的、
//! 没有记的，都换成说明。原图、记的小文件都不删、不改，这里也不再写新的。
//!
//! 记着的宽高都不超过 [`MAX_SIDE`] 的（平常的会话里的每一张）当场交回，不碰盘；没记宽高的（更早的记录）读 blob 的开头量。

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::Media;
use super::media::{Image, blob_path};
use crate::picture::{self, MAX_SIDE};

macro_rules! text {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/core/drivers/",
            $path
        ))
    };
}

/// 一张图发的时候怎么办。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Sent {
    /// 照原样发。
    Same,
    /// 换成这个 blob（以前的程序缩好的）。
    Blob(String),
    /// 发不了：换成一句说明。
    Left,
}

/// `image` 发的时候怎么办（见模块文档）。读不了的照原样交回：没有了的、内容对不上的由 [`left_out`] 换成一句说明。
pub(crate) fn fitted(blobs: &Path, image: &Image) -> Sent {
    if !matches!(
        image.media_type.as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    ) {
        return Sent::Same;
    }
    let path = blob_path(blobs, &image.blob);
    let (width, height) = if image.width > 0 && image.height > 0 {
        (image.width, image.height)
    } else {
        match measured(&path) {
            Some(size) => size,
            None => return Sent::Same,
        }
    };
    if width <= MAX_SIDE && height <= MAX_SIDE {
        return Sent::Same;
    }
    shrunk_before(blobs, &path).map_or(Sent::Left, Sent::Blob)
}

/// 没记宽高的旧图：读 blob 的开头量（同 `attach.rs`，至多 256 KiB；应急模式的 blob 在内存里）。量不出的是 `None`。
fn measured(path: &Path) -> Option<(u32, u32)> {
    if let Some(bytes) = crate::rescue::held(path) {
        return picture::measure(&bytes[..]);
    }
    let mut head = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(256 * 1024)
        .read_to_end(&mut head)
        .ok()?;
    picture::measure(&head)
}

/// 以前的程序记在原图旁边的那个小文件：`ok <哈希>`，那个 blob 还在的交回它的哈希。
fn shrunk_before(blobs: &Path, blob: &Path) -> Option<String> {
    let mut name = blob.file_name()?.to_os_string();
    name.push(".fit");
    let note: PathBuf = blob.with_file_name(name);
    let written = fs::read(note).ok()?;
    let hex = std::str::from_utf8(&written)
        .ok()?
        .trim_end()
        .strip_prefix("ok ")?;
    let valid = hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit());
    (valid && blob_path(blobs, hex).is_file()).then(|| hex.to_owned())
}

/// 这张图发不了时换成的那一句（看得了图的模型才问；看不了的照旧换成 [`super::media::omitted`]）：`None` 是照常发。太大的旧图
/// 说太大；要发的那个 blob 没有了、内容对不上的（FL-7：图被删了、断电留下半截）说文件已经不在，请求照常发，不再整个报错。
pub fn left_out(media: &Media<'_>, image: &Image) -> Option<String> {
    match missing_or_left(media, image)? {
        Sent::Left => {}
        _ => return Some(super::media::missing_note(image)),
    }
    let text = match (&image.name, &image.path) {
        (Some(name), Some(path)) => text!("image-left-out-path.txt")
            .replace("{name}", name)
            .replace("{path}", path),
        (Some(name), None) => text!("image-left-out-named.txt").replace("{name}", name),
        _ => text!("image-left-out.txt").to_owned(),
    };
    Some(text)
}

/// 要发的那个 blob 没有了、内容对不上（[`super::gone::gone`]）。太大、发不了的旧图不算（它换成 [`left_out`] 那一句）。
pub(crate) fn missing(media: &Media<'_>, image: &Image) -> bool {
    matches!(missing_or_left(media, image), Some(Sent::Same))
}

/// 发不了的：太大的是 `Some(Sent::Left)`，blob 不在了的是 `Some(Sent::Same)`；照常发的是 `None`。
fn missing_or_left(media: &Media<'_>, image: &Image) -> Option<Sent> {
    let hex = match fitted(media.blobs, image) {
        Sent::Left => return Some(Sent::Left),
        Sent::Same => image.blob.clone(),
        Sent::Blob(hex) => hex,
    };
    super::gone::gone(media, &hex).then_some(Sent::Same)
}
