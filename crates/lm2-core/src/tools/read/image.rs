//! 读图片（2026-11-27 帮手四十一照旧程序 `basesystem/read/image.rs` 搬）：看开头的字节认格式（[`crate::picture`]，和人附的图同一套：
//! PNG、JPEG、GIF、WebP，不超过 5 MB、最长边不超过 2000 像素），量宽高，交回图片；太大、太宽的读的时候就拦下，告诉模型先裁剪或者
//! 压缩：图跟着对话每次都发出去，一张被供应商拒掉的图会让这个会话以后的请求都失败。不解码，原样交。都报读过（整份的哈希，没有
//! 行的范围）。
//!
//! 2026-12-08 帮手一百五十九（PX-1）：大图不再自动缩小（IM-1 拿掉了）；最长边的上限从 8000 改成 2000 像素，超了的照「太宽」拦。

use std::fs::File;
use std::io::Read;
use std::path::Path;

use super::super::common;
use super::super::{Done, Picture, failed, said, say};
use crate::drivers::media::{Hasher, sha256};
use crate::picture::{self, MAX_BYTES, MAX_SIDE};

/// 读一张图：`head` 是认格式时读出来的开头，`file` 接着往下读。
pub(super) fn read(
    path: &str,
    real: &Path,
    mut file: File,
    head: Vec<u8>,
    media_type: &str,
    stop: &dyn Fn() -> bool,
) -> Done {
    let mut bytes = head;
    // 最多多读一个字节：读出来多过上限的，就是太大了，文件在打开以后变大的也拦得住。
    let room = (MAX_BYTES + 1).saturating_sub(bytes.len() as u64);
    if let Err(e) = (&mut file).take(room).read_to_end(&mut bytes) {
        return common::read_failed(path, &e);
    }
    let seen = |mut done: Done, hash: String| {
        done.saw(real.to_path_buf(), hash);
        done
    };
    if bytes.len() as u64 > MAX_BYTES {
        // 不给内容，照样过一遍整份算哈希，和二进制的一样：她读过它，`write` 才盖得了。
        let mut hasher = Hasher::default();
        hasher.update(&bytes);
        // 每读一块看一眼叫停了没有（LM-40）：叫停了的同读文本时叫停一样，交回读不了。
        let total = match super::lines::hash_rest(&mut file, &mut hasher, stop) {
            Ok(rest) => bytes.len() as u64 + rest,
            Err(e) => return common::read_failed(path, &e),
        };
        return seen(too_big(path, total), hasher.finish());
    }
    let hash = sha256(&bytes);
    let Some((width, height)) = picture::measure(&bytes) else {
        // 量不出宽高的不当图片，当二进制。
        let done = failed(
            say(text!("read/binary.txt"), &[("path", path)]),
            said("read/binary", &[("path", path.to_owned())]),
        );
        return seen(done, hash);
    };
    let done = if width > MAX_SIDE || height > MAX_SIDE {
        too_wide(path, width, height)
    } else {
        // 只交图，不另写字（驱动在这条结果里写现成的那一句，图照各家的写法放）。
        shown(bytes, media_type, (width, height))
    };
    seen(done, hash)
}

/// 交回一张图。
fn shown(bytes: Vec<u8>, media_type: &str, (width, height): (u32, u32)) -> Done {
    Done {
        ok: true,
        output: String::new(),
        said: Some(said(
            "read/image",
            &[("width", width.to_string()), ("height", height.to_string())],
        )),
        more: None,
    }
    .with_images(vec![Picture {
        bytes,
        media_type: media_type.to_owned(),
        width,
        height,
    }])
}

/// 太大（字节）。
fn too_big(path: &str, total: u64) -> Done {
    let size = mib(total);
    failed(
        say(
            text!("read/image-too-big.txt"),
            &[("path", path), ("size", &size)],
        ),
        said(
            "read/image-too-big",
            &[("path", path.to_owned()), ("size", size.clone())],
        ),
    )
}

/// 太宽：说宽高。
fn too_wide(path: &str, width: u32, height: u32) -> Done {
    let (w, h) = (width.to_string(), height.to_string());
    failed(
        say(
            text!("read/image-too-wide.txt"),
            &[("path", path), ("width", &w), ("height", &h)],
        ),
        said(
            "read/image-too-wide",
            &[
                ("path", path.to_owned()),
                ("width", w.clone()),
                ("height", h.clone()),
            ],
        ),
    )
}

/// 几个字节写成 MiB，一位小数，例如 `7.3 MiB`。
fn mib(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
}
