//! 会话的文件锁（`lock`，`File::try_lock`，Linux 上是 `flock`）：开着这个会话的进程拿着它，同一个会话同时只许一个进程开。
//!
//! **放掉以后马上重开会短暂地报「占着」**（2026-11-27 帮手五十六查的）：`flock` 的锁跟着打开的文件描述走，不跟着进程。这个
//! 进程别的线程正在起子进程（工具的 `shell`、后台命令、`!` 命令）时，子进程从 `fork`（`posix_spawn` 的 `clone`）到 `exec` 之间
//! 带着一份描述符表的副本，锁文件的描述符也在里面；标准库打开文件都带 `O_CLOEXEC`，到 `exec` 时才关掉。这一小段里放掉的会话的
//! 锁还算被占着，马上重开的就拿不到。本机量过：一条线程不停地起 `/bin/true`，关了会话马上重开，两千次里有四五十次拿不到，
//! 再等 0.1～7 ms 就拿得到（负载 25 时）。真程序里也会这样：刚换走一个会话马上换回来、刚关掉马上用 `-s` 开，后台正好在起命令。
//!
//! 所以拿不到的再试几次（[`take`]：隔 1、2、4、8、16、16 ms，一共至多多等 47 ms）才算占着。真的被别的窗口开着的，人感觉不到
//! 多等的这一点。列会话（[`super::taken_now`]）一个个会话地问，每个都多等 47 ms 就看得出来了，所以只试一次：被副本骗到的那
//! 一瞬间列表上写「在别的窗口开着」，下一次重列就对了。
//!
//! 更根本的办法都不行：子进程根本不带走这个描述符，要在 `fork` 之前关、或者让子进程只带指定的几个（标准库没有，`pre_exec`
//! 要 `unsafe`）；换成跟着进程走的 POSIX 记录锁（`fcntl(F_SETLK)`），同一个进程再拿一次总是拿得到、关掉这个文件的任何一个
//! 描述符都会放掉锁（列会话时试着拿一下就把自己开着的会话的锁放了），也要 `unsafe`。

use std::fs::File;
use std::io;
use std::path::Path;
use std::time::Duration;

/// 拿不到时隔多久再试（毫秒）。
const WAITS: [u64; 6] = [1, 2, 4, 8, 16, 16];

/// 拿会话目录 `dir` 的锁：拿不到的隔一会儿再试，[`WAITS`] 试完还拿不到的是被别的进程占着（`None`）。
pub(super) fn take(dir: &Path) -> io::Result<Option<File>> {
    let lock = open(dir)?;
    let mut waits = WAITS.iter();
    loop {
        if held(&lock)? {
            return Ok(Some(lock));
        }
        match waits.next() {
            Some(&ms) => std::thread::sleep(Duration::from_millis(ms)),
            None => return Ok(None),
        }
    }
}

/// 只试一次（列会话）：拿到了的当场放开，交回拿不拿得到。
pub(super) fn free_now(dir: &Path) -> io::Result<bool> {
    held(&open(dir)?)
}

/// 只试一次、拿到了的拿着（列会话时把补出来的 `meta.json` 写回去，`meta.rs` 的 `listed`）。
pub(super) fn now(dir: &Path) -> io::Result<Option<File>> {
    let lock = open(dir)?;
    Ok(held(&lock)?.then_some(lock))
}

fn open(dir: &Path) -> io::Result<File> {
    crate::private::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("lock"))
}

fn held(lock: &File) -> io::Result<bool> {
    match lock.try_lock() {
        Ok(()) => Ok(true),
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}
