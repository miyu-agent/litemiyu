//! 复制：走 OSC 52，让终端替我们写系统剪贴板。读剪贴板（`Ctrl+V`）一次读完在 `grab.rs`，读字在 `read.rs`，读复制的文件在 `files.rs`，读图片在 `image.rs`，贴进来的图片暂存在哪在 `staging.rs`。
//!
//! 全屏时鼠标被程序接管，终端自己的选区用不了，只能程序自己复制。OSC 52 不依赖
//! 平台的剪贴板库，经 SSH 也能用（`13-终端界面.md` 第九节）。终端不认它时静悄悄地没效果。
//!
//! macOS 自带的「终端」不认 OSC 52：本机（不是经 SSH 连过来的）另交一份给 `pbcopy`（LM-5，方案 LM-5 第 3 条）。

use std::io::{self, Write};

mod files;
mod grab;
mod image;
mod read;
mod staging;

#[cfg(test)]
pub use grab::Spooled;
pub use grab::{Grabbed, Pasted, grab};
pub use read::Unreadable;
pub use staging::{Staging, is_staged};

/// 一次最多复制这么多字节（1 MiB，审计清单甲 4）：OSC 52 要在界面线程上整段写进终端（base64 以后多三分之一），原来没有上限，
/// 拖选一个 5 MB 的粘贴块要写 6.7 MB、界面跟着停住；不少终端也只收几百 kB 到 1 MB 的 OSC 52。超过的不复制（[`TooBig`]）。
pub const COPY_LIMIT: usize = 1 << 20;

/// 要复制的超过了 [`COPY_LIMIT`]：没有复制。
#[derive(Debug)]
pub struct TooBig;

impl std::fmt::Display for TooBig {
    #[optimize(size)]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "more than {COPY_LIMIT} bytes")
    }
}

impl std::error::Error for TooBig {}

/// 把 `text` 放进系统剪贴板。
///
/// # Errors
///
/// 超过 [`COPY_LIMIT`] 的不复制，错误里是 [`TooBig`]；写终端失败时返回错误。
#[optimize(size)]
pub fn copy(text: &str) -> io::Result<()> {
    if text.len() > COPY_LIMIT {
        return Err(io::Error::other(TooBig));
    }
    if cfg!(target_os = "macos") && std::env::var_os("SSH_TTY").is_none() {
        pbcopy(text);
    }
    let mut out = io::stdout().lock();
    write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes()))?;
    out.flush()
}

/// 交给 `pbcopy`：另起一个线程写它的标准输入、等它退出，不挡界面；起不来、写不进的不管（OSC 52 照样发）。
#[optimize(size)]
fn pbcopy(text: &str) {
    use std::process::{Command, Stdio};
    let text = text.to_string();
    // 小栈（门禁第 5 条）：只起一个程序、写一段字、等它退出。起不了线程的不管（OSC 52 照样发）。
    let started = std::thread::Builder::new()
        .stack_size(64 * 1024)
        .spawn(move || {
            let Ok(mut child) = Command::new("pbcopy")
                .env_remove(crate::rescue::API_KEY)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            else {
                return false;
            };
            if let Some(mut stdin) = child.stdin.take()
                && stdin.write_all(text.as_bytes()).is_err()
            {}
            child.wait().is_ok()
        });
    if started.is_err() {}
}

/// 标准的 base64，带补齐。只有这一处用，不值得为它加一个依赖。
#[optimize(size)]
fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(TABLE[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{COPY_LIMIT, TooBig, base64, copy};

    /// 超过上限的不复制（不往终端写），错误认得出是太大；多字节的字照字节算。
    #[test]
    fn copying_more_than_the_limit_is_refused() {
        let big = "中".repeat(COPY_LIMIT / 3 + 1);
        assert!(big.len() > COPY_LIMIT);
        let error = copy(&big).expect_err("太大");
        assert!(error.get_ref().is_some_and(|e| e.is::<TooBig>()));
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64("中".as_bytes()), "5Lit");
    }
}
