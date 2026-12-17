//! 没有了的 blob（FL-7）：日志里记着的图，数据目录里存着的那一份被删了、断电留下半截（内容和名字对不上）时，拼请求把这张图换成
//! 「文件已经不在」的那一句（`fitted.rs` 的 `left_out`、`media.rs` 的 `omitted`），请求照常发；原来整个请求报「编码要用的 blob …
//! 取不出来」、不发，以后每一句都一样。

use std::io;
use std::path::{Path, PathBuf};

use super::Media;
use super::media::{Unreadable, blob_path, check};

/// 这个进程里发现没有了、内容对不上的 blob（FL-7）：照路径记，记下的以后都当不在，直到同一张图重新存进来（`media::put_blob`、
/// `attach.rs` 的 `stream_in`）。同一次请求先数长度、再写出去，两遍照同一份；记的东西变了，那个 blob 目录在 [`GENERATIONS`] 里的
/// 数加一。
static GONE: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// 每个 blob 目录（`<数据目录>/blobs`）里记的 [`GONE`] 变过几次：OpenAI Chat 记着的长度（`turn/body/plan.rs` 的 `fill_lens`）
/// 照它作废重数；一次请求数过长度以后它变了的，写出去以前报错、重数再发（`turn/body.rs`、`turn/request.rs`）。照目录分开记：
/// 别的数据目录（同一个进程里的另一套）里有图不在了，不碍这一套记着的长度。
static GENERATIONS: std::sync::Mutex<Vec<(PathBuf, u64)>> = std::sync::Mutex::new(Vec::new());

/// `blobs` 这个目录里记的「不在了」变过几次（见 [`GENERATIONS`]）。
pub(crate) fn generation(blobs: &Path) -> u64 {
    let list = GENERATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    list.iter()
        .find(|(dir, _)| dir == blobs)
        .map_or(0, |(_, n)| *n)
}

/// `blob`（`<blobs>/<前两位>/<哈希>`）所在的 blob 目录记的数加一。
fn bump(blob: &Path) {
    let Some(blobs) = blob.parent().and_then(Path::parent) else {
        return;
    };
    let mut list = GENERATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match list.iter_mut().find(|(dir, _)| dir == blobs) {
        Some((_, n)) => *n += 1,
        None => list.push((blobs.to_path_buf(), 1)),
    }
}

fn remember(path: &Path) {
    let mut list = GONE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if list.iter().any(|p| p == path) {
        return;
    }
    // 只留最近的一些（同 `media.rs` 的 `CHECKED`）。
    if list.len() >= 256 {
        list.remove(0);
    }
    list.push(path.to_path_buf());
    drop(list);
    bump(path);
}

/// 同一张图重新存进来了（FL-7）：不再当它不在。
pub(crate) fn forget(path: &Path) {
    let mut list = GONE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let before = list.len();
    list.retain(|p| p != path);
    if list.len() != before {
        drop(list);
        bump(path);
    }
}

fn is_unreadable(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<Unreadable>())
}

/// 要发的 blob `hex` 没有了、内容对不上（FL-7）：拼请求时这张图换成一句说明（`drivers/fitted.rs` 的 `left_out`、`media::omitted`），
/// 请求照常发。记下过的直接算；先数长度的那一遍核对一次（[`check`]，核对过、没变过的不再读），写出去的那一遍只照记下的算，和数
/// 的那一遍一样。应急模式在内存里的不算。读不了的别的错（没有权限这类）不算，编码时照旧报错。
pub fn gone(media: &Media<'_>, hex: &str) -> bool {
    let path = blob_path(media.blobs, hex);
    if crate::rescue::held(&path).is_some() {
        return false;
    }
    let known = GONE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains(&path);
    if known || !media.counting {
        return known;
    }
    match check(&path, hex) {
        Err(e) if is_unreadable(&e) => {
            remember(&path);
            true
        }
        _ => false,
    }
}

/// 写出去的那一遍核对 blob 时发现它没有了（数长度时还在）：记下来，再数一遍时换成那一句（`turn/request.rs` 重数再发一次）。
pub(crate) fn remember_if_unreadable(path: &Path, e: &io::Error) {
    if is_unreadable(e) {
        remember(path);
    }
}
