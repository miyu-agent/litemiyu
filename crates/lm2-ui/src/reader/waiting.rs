//! 等终端、门和信号，终端挂断了没有（从 `reader.rs` 分出来，CF-1 时那个文件过了 500 行）。

use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::time::Duration;

use crate::term::front::Doors;
use crate::term::signals::Quit;

use rustix::event::{PollFd, PollFlags, Timespec, poll};

/// 终端不在了的几种说法：挂断、出错、描述符没开着。
const GONE: PollFlags = PollFlags::HUP.union(PollFlags::ERR).union(PollFlags::NVAL);

/// 终端（[`crate::term::terminal::input`]，标准输入是终端的就是它）是不是挂断了：不等，只看一眼。
///
/// 要先看这一眼再交给 `term`：终端窗口关了以后，读它每次都当场读到 0 个字节，原来的 crossterm 读终端的那个循环遇到 0 个
/// 字节不停、也不报错，这条线程就一直转下去占满一个核，主线程叫它停（[`Reader::pause`]）也等不到回音（2026-11-23 实测：
/// shell 集成里选择框开着时关掉终端，拿着会话的进程卡在收尾上不退出，读按键的线程 70 秒里用了 40 秒 CPU）。`term` 读到
/// 0 个字节当挂断报错，不再空转；这一眼照旧先看，挂断了就不再去读。
pub(super) fn hung() -> bool {
    // 开不了终端的不算挂断：接着交给 `term`，由它照开不了的那个错报。
    let Ok(tty) = crate::term::terminal::input() else {
        return false;
    };
    let mut fds = [PollFd::new(&tty, PollFlags::IN)];
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    poll(&mut fds, Some(&now)).is_ok() && fds[0].revents().intersects(GONE)
}

/// 终端挂断了的那个错误。
pub(super) fn hung_up() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "terminal hung up")
}

/// 睡醒的原因。
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Woke {
    /// 终端有字了。
    Terminal,
    /// 有人敲门（主线程要它停、窗口变了大小）。
    Door,
    /// 等到了 `limit`。
    Timeout,
    /// 来了要结束的信号。
    Signal,
    /// 有子进程结束了（`SIGCHLD`）。
    Child,
    /// 被继续了（`SIGCONT`）。
    Cont,
}

/// 同时等终端和门；`limit` 是最多等多久，没有的一直等。
///
/// 等的是 `term` 读的那一个终端（[`crate::term::terminal::input`]）：标准输入是终端的就是 0 号文件描述符本身（占用 四 A6：
/// 标准库的 `io::stdin()` 头一回调就给进程造一份 8 KiB 的读缓冲，这里只要它的描述符、从来不经它读，按键由 `term` 读）；
/// 标准输入接了管道、`/dev/null` 的等另开的那个终端（原来等的是标准输入，`/dev/null` 一直有得读、空转，管道等不到按键）。
///
/// `lost`（前台被抢了、拿不回来）的时候不等终端：头一格也等门（同一个描述符等两遍）。第三、四格是 `SIGCHLD`、`SIGCONT` 的那两头。
pub(super) fn wait(
    (door, doors, lost): (&UnixStream, &Doors, bool),
    quit: Option<&Quit>,
    limit: Option<Duration>,
) -> io::Result<Woke> {
    let tty = crate::term::terminal::input()?;
    // 前四格是终端、门、子进程结束、被继续，后面是各个信号的那一头（最多三个）；用不上的格子等门自己（同一个描述符等两遍，不多
    // 一样东西），不算进去。
    let first = if lost { door.as_fd() } else { tty };
    let mut fds = [
        PollFd::new(&first, PollFlags::IN),
        PollFd::new(door, PollFlags::IN),
        PollFd::new(&doors.child, PollFlags::IN),
        PollFd::new(&doors.cont, PollFlags::IN),
        PollFd::new(door, PollFlags::IN),
        PollFd::new(door, PollFlags::IN),
        PollFd::new(door, PollFlags::IN),
    ];
    let mut count = 4;
    for signal in quit.into_iter().flat_map(Quit::doors).take(fds.len() - 4) {
        fds[count] = PollFd::new(signal, PollFlags::IN);
        count += 1;
    }
    let limit = limit
        .map(Timespec::try_from)
        .transpose()
        .map_err(io::Error::other)?;
    loop {
        match poll(&mut fds[..count], limit.as_ref()) {
            Ok(0) => return Ok(Woke::Timeout),
            Ok(_) => break,
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
    // 信号先看：终端挂断（窗口关了）和 `SIGHUP` 一起到的，照信号退（退出码照它）。
    if fds[4..count]
        .iter()
        .any(|fd| fd.revents().contains(PollFlags::IN))
    {
        return Ok(Woke::Signal);
    }
    if !lost && fds[0].revents().intersects(GONE) {
        return Err(hung_up());
    }
    if fds[1].revents().contains(PollFlags::IN) {
        return Ok(Woke::Door);
    }
    for (at, woke) in [(2, Woke::Child), (3, Woke::Cont)] {
        if fds[at].revents().contains(PollFlags::IN) {
            let mut drained = [0u8; 64];
            let mut door = if at == 2 { &doors.child } else { &doors.cont };
            while matches!(door.read(&mut drained), Ok(n) if n > 0) {}
            return Ok(woke);
        }
    }
    if lost {
        // 头一格等的是门：门有字的上面已经交了，到这里是没有别的事。
        return Ok(Woke::Door);
    }
    Ok(Woke::Terminal)
}
