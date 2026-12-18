//! 取模型目录的那一种能取消、不留正文的（`refresh::fetch_until`，ACP 的设置扩展用，`crate::remote`）：从 `models.rs` 挪过来
//! （2026-12-15 变基到主线 f69ef29 时那个文件过了 500 行）。

use std::path::Path;

use super::catalog::Loaded;
use super::refresh::Unfetched;

/// 同 [`fetch_now`](super::refresh::fetch_now)：`hold` 的留着正文交回，`cancel` 从别的线程打断（ACP 的设置扩展不留正文、能取消，
/// `crate::remote`）。
///
/// # Errors
///
/// 没取到的那一种（打断了的是 [`Unfetched::Other`]）。
#[optimize(size)]
pub fn fetch_until(
    cache: &Path,
    url: &str,
    want: &lm2_core::catalog::Want,
    (how, hold): (lm2_core::catalog::How, bool),
    cancel: &lm2_core::turn::Cancel,
) -> Result<Option<Loaded>, Unfetched> {
    use lm2_core::catalog::{Fetched, Unfetched as Core};
    let root = cache.parent().unwrap_or(cache);
    match lm2_core::catalog::fetch_with(root, url, want, how, hold, cancel) {
        Ok(got) if got.fetched == Some(Fetched::NotModified) => Ok(None),
        Ok(got) => Ok(Some(Loaded {
            cache: root.to_path_buf(),
            held: got.held,
            extra: got.extra,
        })),
        Err(Core::Connect(why)) => Err(Unfetched::Connect(why)),
        Err(Core::Timeout) => Err(Unfetched::Timeout),
        Err(Core::Status(status)) => Err(Unfetched::Status(status)),
        Err(Core::TooLarge) => Err(Unfetched::TooLarge),
        Err(Core::Cut) => Err(Unfetched::Cut),
        Err(Core::NotCatalog(why)) => Err(Unfetched::NotCatalog(why)),
        Err(Core::Write(why)) => Err(Unfetched::Write(why)),
        Err(error @ (Core::Cancelled | Core::Other(_))) => Err(Unfetched::Other(error.to_string())),
    }
}
