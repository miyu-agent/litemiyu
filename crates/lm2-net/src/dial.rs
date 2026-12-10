//! 建 TCP 连接：解析主机名、每个地址限时去连，等的时候随时能取消（2026-11-28 帮手八十一，清单甲 1）。
//!
//! 原来解析主机名用阻塞的 `to_socket_addrs`、每个地址用阻塞的 `connect_timeout`，只在两个地址之间看一眼取消：网络只丢包不回时
//! 按 Esc 要等 30 秒乘以地址的个数（DNS 卡住的还要加上系统的解析超时）。现在：
//!
//! - 主机名是 IP 的直接用，不解析。别的放到一条用完就退的小线程上解析（标准库的解析取消不了）；这边每 [`TICK`] 看一次取消，
//!   取消了马上交回 [`Error::Cancelled`]，不等那条线程：它解析完自己结束，结果没人收就丢掉，不留常驻的线程。
//! - 连一个地址：不阻塞的连接（`rustix` 的安全接口），再等它可写，每次最多等 [`TICK`]，醒来先看取消、再看时限。
//! - 几个地址照解析出的先后一个一个试，每个最多等 `timeout`（`None` 是不限），同原来。
//!
//! 只在建连接的那一小段里定时醒，空闲时（没有在建的连接）没有定时唤醒。

use std::io;
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::net::{AddressFamily, SocketType};

use crate::{Cancel, Error};

/// 等解析、等连上的时候多久看一次取消：Esc 以后最多晚这么久停下。
pub(crate) const TICK: Duration = Duration::from_millis(50);

/// 解析主机名的小线程的栈：glibc 的 `getaddrinfo` 要经 NSS 的模块（`/etc/nsswitch.conf` 里列的），比别的小线程用得多；
/// 没碰到的页不占内存。
const RESOLVE_STACK: usize = 256 * 1024;

/// 连上 `host:port`：解析出的每个地址都试，每个最多等 `timeout`（`None` 是不限）。都超时的算 [`Error::Timeout`]。解析、
/// 连接的时候 `cancel` 了的马上交回 [`Error::Cancelled`]。
pub(crate) fn connect(
    host: &str,
    port: u16,
    timeout: Option<Duration>,
    cancel: &Cancel,
) -> Result<TcpStream, Error> {
    let addrs = resolve(host, port, cancel)?;
    let mut last = None;
    let mut all_timed_out = true;
    for addr in addrs {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        match dial(addr, timeout, cancel) {
            Ok(Some(tcp)) => return Ok(tcp),
            Ok(None) => return Err(Error::Cancelled),
            Err(e) => {
                all_timed_out &= matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                );
                last = Some(e);
            }
        }
    }
    match last {
        None => Err(Error::Connect(format!("{host} 没有解析出地址"))),
        Some(_) if all_timed_out => Err(Error::Timeout),
        Some(e) => Err(Error::Connect(format!("{host}:{port}：{e}"))),
    }
}

/// 解析 `host`：IP 的直接用；别的在小线程上解析（[`wait_for`]）。
fn resolve(host: &str, port: u16, cancel: &Cancel) -> Result<Vec<SocketAddr>, Error> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    let name = host.to_owned();
    wait_for(cancel, move || {
        (name.as_str(), port)
            .to_socket_addrs()
            .map(Iterator::collect)
    })
    .map_err(|e| match e {
        Waited::Cancelled => Error::Cancelled,
        Waited::Failed(e) => Error::Connect(format!("解析不了 {host}：{e}")),
    })
}

/// [`wait_for`] 没等到结果的样子。
#[derive(Debug)]
pub(crate) enum Waited {
    Cancelled,
    Failed(io::Error),
}

/// 在一条用完就退的小线程上做 `work`，这边每 [`TICK`] 看一次取消：取消了马上交回，不等那条线程（它做完自己结束，交回的东西
/// 没人收就丢掉）。起不了线程的（线程数到了上限）就在这条线程上做，照旧取消不了，但不至于连不上。
pub(crate) fn wait_for<T: Send + 'static>(
    cancel: &Cancel,
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, Waited> {
    if cancel.is_cancelled() {
        return Err(Waited::Cancelled);
    }
    // 容量 1：线程交了就走，不等这边收。
    let (tx, rx) = mpsc::sync_channel(1);
    let shared = Arc::new(Mutex::new(Some(work)));
    let theirs = Arc::clone(&shared);
    let started = thread::Builder::new()
        .name("lm2-resolve".into())
        .stack_size(RESOLVE_STACK)
        .spawn(move || {
            let work = crate::cancel::lock(&theirs).take();
            if let Some(work) = work {
                let _ = tx.send(work());
            }
        });
    if started.is_err() {
        // 线程没起来：`work` 还在这边，就地做。
        let work = crate::cancel::lock(&shared).take();
        return match work {
            Some(work) => work().map_err(Waited::Failed),
            None => Err(Waited::Failed(io::Error::other("解析的线程没交回结果"))),
        };
    }
    drop(shared);
    loop {
        match rx.recv_timeout(TICK) {
            Ok(got) => return got.map_err(Waited::Failed),
            Err(RecvTimeoutError::Timeout) if cancel.is_cancelled() => {
                return Err(Waited::Cancelled);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(Waited::Failed(io::Error::other("解析的线程没交回结果")));
            }
        }
    }
}

/// 连一个地址：不阻塞地发起连接，等它可写（连上了或者出错了），每次最多等 [`TICK`]。取消了的交回 `Ok(None)`；到了
/// `timeout` 还没连上的交回 `TimedOut` 的错。连上的换回阻塞的读写。
fn dial(
    addr: SocketAddr,
    timeout: Option<Duration>,
    cancel: &Cancel,
) -> io::Result<Option<TcpStream>> {
    let tcp = TcpStream::from(socket(addr)?);
    tcp.set_nonblocking(true)?;
    match rustix::net::connect(&tcp, &addr) {
        Ok(()) => {}
        // 被信号打断的连接照样在后台接着连（POSIX），同「正在连」一样等它。
        Err(Errno::INPROGRESS | Errno::INTR) => {
            if !writable(&tcp, timeout, cancel)? {
                return Ok(None);
            }
            if let Err(e) = rustix::net::sockopt::socket_error(&tcp)? {
                return Err(e.into());
            }
        }
        Err(e) => return Err(e.into()),
    }
    tcp.set_nonblocking(false)?;
    keepalive(&tcp);
    Ok(Some(tcp))
}

/// 连上以后多久没有往来开始探（U-3）。
const KEEP_IDLE: Duration = Duration::from_secs(60);
/// 探的间隔。
const KEEP_INTERVAL: Duration = Duration::from_secs(10);
/// 连着几次探不到算断了。
const KEEP_COUNT: u32 = 6;

/// 开 TCP 保活（U-3，2026-12-06：读回答不再照安静了多久判错，连接真的断了靠它探出来）：闲 [`KEEP_IDLE`] 以后每 [`KEEP_INTERVAL`]
/// 探一次，连着 [`KEEP_COUNT`] 次不应，内核把连接当断了，读的一方读到错误，照「连不上、断了」重试。Linux、Android、macOS、
/// FreeBSD 这几项都设得上；OpenBSD 这类只能开保活、用系统的时长（`rustix` 那边没有这三项）。设不上的不碍事，照常连。
fn keepalive(tcp: &TcpStream) {
    use rustix::net::sockopt;
    if sockopt::set_socket_keepalive(tcp, true).is_err() {
        return;
    }
    #[cfg(not(any(
        target_os = "haiku",
        target_os = "nto",
        target_os = "openbsd",
        target_os = "redox"
    )))]
    {
        let _ = sockopt::set_tcp_keepidle(tcp, KEEP_IDLE);
        let _ = sockopt::set_tcp_keepintvl(tcp, KEEP_INTERVAL);
        let _ = sockopt::set_tcp_keepcnt(tcp, KEEP_COUNT);
    }
}

/// 等连接可写：取消了的交回 `false`，到了 `timeout` 的交回 `TimedOut` 的错。
fn writable(tcp: &TcpStream, timeout: Option<Duration>, cancel: &Cancel) -> io::Result<bool> {
    let end = timeout.map(|t| Instant::now() + t);
    loop {
        if cancel.is_cancelled() {
            return Ok(false);
        }
        let mut wait = TICK;
        if let Some(end) = end {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "连接超时"));
            }
            wait = wait.min(left);
        }
        let ts = Timespec::try_from(wait).unwrap_or_default();
        let mut fds = [PollFd::new(tcp, PollFlags::OUT)];
        match poll(&mut fds, Some(&ts)) {
            Ok(0) | Err(Errno::INTR) => {}
            Ok(_) => return Ok(true),
            Err(e) => return Err(e.into()),
        }
    }
}

/// 一个 TCP 的套接字，带「执行别的程序时关掉」（同标准库建的）。
#[cfg(not(any(target_vendor = "apple", target_os = "aix", target_os = "haiku")))]
fn socket(addr: SocketAddr) -> io::Result<std::os::fd::OwnedFd> {
    Ok(rustix::net::socket_with(
        family(addr),
        SocketType::STREAM,
        rustix::net::SocketFlags::CLOEXEC,
        None,
    )?)
}

/// 同上：这几个系统建套接字时带不了这个标志，建完另设；苹果的系统另设写断了的连接不发 `SIGPIPE`（同标准库在这几个系统上的做法）。
#[cfg(any(target_vendor = "apple", target_os = "aix", target_os = "haiku"))]
fn socket(addr: SocketAddr) -> io::Result<std::os::fd::OwnedFd> {
    let fd = rustix::net::socket(family(addr), SocketType::STREAM, None)?;
    rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC)?;
    #[cfg(target_vendor = "apple")]
    rustix::net::sockopt::set_socket_nosigpipe(&fd, true)?;
    Ok(fd)
}

fn family(addr: SocketAddr) -> AddressFamily {
    match addr {
        SocketAddr::V4(_) => AddressFamily::INET,
        SocketAddr::V6(_) => AddressFamily::INET6,
    }
}

#[cfg(test)]
mod tests;
