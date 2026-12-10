//! 输入历史的文件太长了重写成只留最近几句（`past.rs` 的 `spots`），和别的窗口同时追加、同时重写时一行不丢、文件不坏
//! （2026-11-28 帮手八十三，清单丁 6）。
//!
//! 原来的两处毛病：窗口甲读完整份文件到改名换上之间，窗口乙追加的那一行写进了甲要换掉的那一份，换完就没了；两个窗口同时重写
//! 共用同一个临时文件 `history.jsonl.tmp`，一个截断、一个在写，换上的可能是半份。
//!
//! 现在用旁边的一个锁文件 `history.jsonl.lock`（Linux、macOS 上是 `flock`，标准库的 `File::lock`）：追加拿共享锁，重写拿独占锁。
//! 重写拿到锁以后再看一眼文件：还是读的那一份的，读完以后别人追加的那一截（锁拿到时都是整行）接在后面一起换上；已经被别的窗口
//! 换成新的一份、变短了的，这一次不重写（那一份已经重写过了）。临时文件名带进程号，两个进程不会写进同一个临时文件。
//!
//! 为什么拿锁、不只是「改名以前再读一次尾巴」：只读尾巴的话，读完尾巴到改名之间追加的还是会丢，两个窗口同时重写时后换上的那一份
//! 也不认得先换上的那一份里新接的几句。锁只在追加一行、重写一次那一下拿着（几毫秒），不常驻。
//!
//! 拿不到锁时不卡界面：追加最多等 [`WAIT`]（别的窗口正好停在重写中间，例如被 `Ctrl+Z` 停住了），等不到照旧追加（同原来）；
//! 重写拿不到独占锁的这一次不重写，下次再说（只是文件长一点）。

use std::io::{Read as _, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{Saved, Sent, body, open};

/// 追加时等别的窗口重写完最多等多久。
const WAIT: Duration = Duration::from_millis(500);

/// 读的是哪一份文件、读到哪（整行为止：没写完的半行算读完以后追加的；[`Saved::rewrite`] 照它认读完以后别人追加的那一截）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Read {
    /// 设备号、文件号；拿不到的是 `None`（不重写）。
    id: Option<(u64, u64)>,
    /// 读了多少字节。
    len: usize,
}

impl Read {
    /// 刚读完的这一份 `file`，读了 `len` 个字节。
    pub(crate) fn of(file: &std::fs::File, len: usize) -> Read {
        Read {
            id: identity(file),
            len,
        }
    }
}

fn identity(file: &std::fs::File) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    file.metadata().ok().map(|m| (m.dev(), m.ino()))
}

/// 输入历史文件旁边的锁文件。
fn lock_path(path: &Path) -> PathBuf {
    path.with_extension("jsonl.lock")
}

/// 追加以前拿共享锁：最多等 [`WAIT`]，等不到、开不了锁文件的是 `None`（照旧追加）。放下交回的那一份就放开。
pub(super) fn shared(path: &Path) -> Option<std::fs::File> {
    let lock = open(&lock_path(path), true).ok()?;
    let until = Instant::now() + WAIT;
    loop {
        match lock.try_lock_shared() {
            Ok(()) => return Some(lock),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => return None,
        }
    }
}

impl Saved {
    /// 重写成只留 `sent` 这几句（`read` 是挑出它们的那一次读的那一份）：读完以后别的窗口追加的接在后面，一起换上。拿不到独占
    /// 锁、文件已经换过了的这一次不重写。
    pub(in crate::input) fn rewrite(&self, path: &Path, sent: &[Sent], read: Read) {
        let Ok(lock) = open(&lock_path(path), true) else {
            return;
        };
        if lock.try_lock().is_err() {
            return;
        }
        let Some((mut old, tail)) = appended(path, read) else {
            return;
        };
        let mut whole = body(sent).into_bytes();
        whole.extend_from_slice(&tail);
        let temp = path.with_extension(format!("jsonl.{}.tmp", std::process::id()));
        let written = open(&temp, false).and_then(|mut f| f.write_all(&whole));
        #[cfg(test)]
        hold::before_rename(path);
        if written.is_err() || std::fs::rename(&temp, path).is_err() {
            // 换不上：下次再试。写了一半的临时文件不留。
            let _ = std::fs::remove_file(&temp);
            return;
        }
        // 换上了，锁还拿着：等不到锁、不拿锁追加的（[`WAIT`]）可能在读完尾巴到改名之间写进了换下去的那一份，接过来。没写完的
        // 半行不接，写的那一方写完照路径一看换过了，自己再追加一次（[`rescue`]，2026-11-29 帮手八十三：集成门禁里机器忙时丢过
        // 相邻的两行）。
        let mut late = Vec::new();
        if old.read_to_end(&mut late).is_ok() {
            late.truncate(late.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1));
            if !late.is_empty()
                && let Ok(mut now) = open(path, true)
            {
                let _ = now.write_all(&late);
            }
        }
        drop(lock);
    }
}

/// 不拿锁追加了 `line` 以后：手里这一份还是路径上现在那一份的照旧交回它；被换掉了的照 [`rescue`] 再记一次，交回记进去的那一份；
/// 那一方已经接过去了的（不知道在哪一行）交回 `None`，这一句留在内存里。
pub(super) fn unlocked(path: &Path, file: std::fs::File, line: &[u8]) -> Option<std::fs::File> {
    if !moved(path, &file) {
        return Some(file);
    }
    rescue(path, &file, line)
}

/// 手里这一份（`file`）已经不是路径上现在那一份了（被别的窗口换掉了）。
fn moved(path: &Path, file: &std::fs::File) -> bool {
    use std::os::unix::fs::MetadataExt;
    let now = std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()));
    now.is_none() || now != identity(file)
}

/// 不拿锁追加了 `line`（等不到锁，[`shared`] 交回 `None`）以后：手里这一份（`file`）还是路径上现在那一份的，什么都不做；不是的
/// （写的时候别的窗口正好把它换掉了），等那一方放开锁（它放开以前把换下去的那一份里新长的整行接过去了），再看现在那一份里有没有
/// 这一行，没有的追加一次，交回追加进去的那一份。已经有了的（那一方接过去了）、读不了的交回 `None`。
fn rescue(path: &Path, file: &std::fs::File, line: &[u8]) -> Option<std::fs::File> {
    if !moved(path, file) {
        return None;
    }
    let mut lock = None;
    for _ in 0..3 {
        lock = shared(path);
        if lock.is_some() {
            break;
        }
    }
    let mut text = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .read_to_end(&mut text)
        .ok()?;
    let row = &line[..line.len().saturating_sub(1)];
    if text.split(|b| *b == b'\n').any(|r| r == row) {
        return None;
    }
    let mut again = open(path, true).ok()?;
    again.write_all(line).ok()?;
    drop(lock);
    Some(again)
}

/// 拿着独占锁时：还是 `read` 读的那一份的，交回它（读到接过的那一截末尾）和读完以后追加的那一截（整行为止：不拿锁的一方可能
/// 正写着半行）；换过了、变短了、读不了的是 `None`。
fn appended(path: &Path, read: Read) -> Option<(std::fs::File, Vec<u8>)> {
    let mut file = std::fs::File::open(path).ok()?;
    if read.id.is_none() || identity(&file) != read.id {
        return None;
    }
    let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
    if len < read.len {
        return None;
    }
    file.seek(SeekFrom::Start(u64::try_from(read.len).ok()?))
        .ok()?;
    let mut tail = Vec::with_capacity(len - read.len);
    file.read_to_end(&mut tail).ok()?;
    tail.truncate(tail.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1));
    let next = u64::try_from(read.len + tail.len()).ok()?;
    file.seek(SeekFrom::Start(next)).ok()?;
    Some((file, tail))
}

/// 测试用的口子：重写在写好临时文件、改名以前停住（造「这时别的窗口不拿锁追加」的先后）。只对设的那个文件起作用，别的测试的
/// 重写照常走。
#[cfg(test)]
pub(super) mod hold {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    /// 一个口子：哪个文件、改名以前调什么（一直不返回就停在那里）。
    pub type Hook = (PathBuf, Box<dyn Fn() + Send>);

    /// 设了的话，重写这个文件时改名以前调一下。
    pub static BEFORE_RENAME: Mutex<Option<Hook>> = Mutex::new(None);

    pub(super) fn before_rename(path: &Path) {
        if let Ok(hook) = BEFORE_RENAME.lock()
            && let Some((at, hook)) = hook.as_ref()
            && at == path
        {
            hook();
        }
    }
}

#[cfg(test)]
#[path = "race_tests.rs"]
mod race_tests;
