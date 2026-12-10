//! 往终端（标准输出）写的最底下那一层（2026-11-28 帮手九十，LM-46）：写不进去（`EAGAIN`）的等到写得进再接着写，被信号打断
//! （`EINTR`）的再写，都不当成出错。
//!
//! 标准输出平常是阻塞的，写不进去的时候内核让我们等着。可是终端的打开描述是和别的程序共用的（启动我们的父进程、`Ctrl+G` 起的
//! 外部编辑器、同一个终端里的别的程序）：哪一个把它设成了不阻塞（`O_NONBLOCK`）、又没有改回来，一次写不完的整屏重画（几十 KB）
//! 就会拿到 `EAGAIN`。原来这一下交回 `WouldBlock`，主循环当成写不了终端，程序以错误退出，没发的草稿跟着丢掉（另一台测试机上量到：
//! 终端那头每 2 毫秒停 2 毫秒地读，20 遍里 20 遍退出）。现在照阻塞的样子办：等到终端读走一些（`poll` 等「写得进」）再接着写。
//! 终端真的没了（挂断、出错）的照旧报错：写的那一下会交回 `EIO`，或者 `poll` 报挂断以后再写一次交回它。
//!
//! 不去把 `O_NONBLOCK` 改回来：标记在共用的打开描述上，改了会改到别的程序（它也许正靠着这个标记）。
//!
//! [`Patient`] 里面套的是标准库的 `Stdout`（行缓冲）：它的 `write` 照约定，出错的那一次一个字节也没收下，接着再写同一段不会
//! 重复、不会漏；它的 `flush` 出错时把没写出去的留在缓冲里，再冲一次接着写。所以这一层只管 `write`、`flush` 两件，`write_all`
//! 用 `Write` 默认的那一份（一段段调这里的 `write`），不调 `Stdout` 自己的 `write_all`（那一份写到一半出错时不交回写了多少）。
//!
//! macOS：`poll` 等不了 `/dev/tty` 这个设备（当场回 `POLLNVAL`）。标准输出平常是真的终端设备（`/dev/ttys003`），等得了；万一
//! 是 `/dev/tty`，照 `POLLNVAL` 睡一小会儿再写，不空转。这一路只在借来的 Mac 上读过代码，没有实测。

use std::io::{self, Write};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fd::BorrowedFd;

/// `poll` 回 `POLLNVAL`（macOS 上标准输出是 `/dev/tty`）或者出错时，再写以前睡多久。
const NAP: Duration = Duration::from_millis(2);

/// 写进标准输出的终端：写不进去的等到写得进。`until` 是最多等到什么时候（`None` 照阻塞的样子一直等；退出时冲缓冲用
/// [`flush_soon`]，不等太久）。
pub struct Patient<W> {
    inner: W,
    until: Option<Instant>,
    /// 等「写得进」的那个描述符：标准输出（测试里换成一对本机套接字的一头，不碰测试程序自己的标准输出）。
    fd: BorrowedFd<'static>,
}

impl<W: Write> Patient<W> {
    /// 套上：写不进去的一直等（同阻塞的终端）。
    pub fn new(inner: W) -> Self {
        Self {
            inner,
            until: None,
            fd: rustix::stdio::stdout(),
        }
    }

    /// 写不进去：等到写得进、或者到了 `until`。到点的交回 `error`（原来那个 `WouldBlock`）。
    fn wait(&self, error: io::Error) -> io::Result<()> {
        let left = match self.until {
            Some(until) => {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(error);
                }
                Some(Timespec::try_from(left).map_err(|_| error)?)
            }
            None => None,
        };
        let mut fds = [PollFd::new(&self.fd, PollFlags::OUT)];
        match poll(&mut fds, left.as_ref()) {
            Ok(0) => Ok(()),
            Ok(_) if fds[0].revents().contains(PollFlags::NVAL) => {
                std::thread::sleep(NAP);
                Ok(())
            }
            // 写得进了，或者挂断、出错了：再写一次，真的错由写的那一下报。
            Ok(_) | Err(rustix::io::Errno::INTR) => Ok(()),
            Err(_) => {
                std::thread::sleep(NAP);
                Ok(())
            }
        }
    }
}

/// 是不是「写不进去，等一下再写」。
fn would_block(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::WouldBlock
}

impl<W: Write> Write for Patient<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        loop {
            match self.inner.write(bytes) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if would_block(&error) => self.wait(error)?,
                done => return done,
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        loop {
            match self.inner.flush() {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if would_block(&error) => self.wait(error)?,
                done => return done,
            }
        }
    }
}

/// 退出时还原终端以前（`terminal.rs` 的 `leave_now`，LM-45）：标准输出的缓冲里还排着没写出去的（本来不该有：每一处写标准输出
/// 的都当场冲），先冲出去，还原的那几句才是最后写到终端的。写不进去的最多等 `wait`，出错的不管（正在退出）。缓冲是空的时候
/// 什么系统调用都不做。
pub fn flush_soon(wait: Duration) {
    let mut out = Patient {
        until: Some(Instant::now() + wait),
        ..Patient::new(io::stdout())
    };
    drop(out.flush());
}

#[cfg(test)]
mod tests {
    use std::io::{self, Write};

    use super::Patient;

    /// 测试里等「写得进」的那一头：一对本机套接字里的一头（一直写得进），不碰测试程序自己的标准输出。
    fn patient<W: Write>(inner: W) -> Patient<W> {
        use std::os::fd::AsFd;
        let pair = Box::leak(Box::new(
            std::os::unix::net::UnixStream::pair().expect("开得了"),
        ));
        Patient {
            fd: pair.0.as_fd(),
            ..Patient::new(inner)
        }
    }

    /// 演一个时而写不进去的终端：每写进一截以前先交一回 `WouldBlock`、一回 `Interrupted`，每回最多收 `step` 个字节。
    struct Choppy {
        got: Vec<u8>,
        step: usize,
        turn: usize,
    }

    impl Write for Choppy {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.turn += 1;
            match self.turn % 3 {
                1 => Err(io::ErrorKind::WouldBlock.into()),
                2 => Err(io::ErrorKind::Interrupted.into()),
                _ => {
                    let n = bytes.len().min(self.step);
                    self.got.extend_from_slice(&bytes[..n]);
                    Ok(n)
                }
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn would_block_and_interrupted_writes_are_retried_until_everything_is_written() {
        // 多字节的字放在开头、中间、结尾：一截截切在字中间也照原样接上。
        let text = "草稿开头🙂".to_string() + &"中间的字，".repeat(500) + "结尾的表情🎉";
        let mut out = patient(Choppy {
            got: Vec::new(),
            step: 7,
            turn: 0,
        });
        out.write_all(text.as_bytes()).expect("等得到");
        out.flush().expect("冲得了");
        assert_eq!(out.inner.got, text.as_bytes());
    }

    #[test]
    fn a_real_error_is_still_an_error() {
        struct Gone;
        impl Write for Gone {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::from_raw_os_error(5))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let error = patient(Gone).write_all(b"x").expect_err("终端没了");
        assert_eq!(error.raw_os_error(), Some(5));
    }
}
