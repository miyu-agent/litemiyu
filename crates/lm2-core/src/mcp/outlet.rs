//! 往子进程的标准输入写一行（MCP 的 stdio 服务 `stdio.rs`）：管子设成不阻塞，写不下的
//! 等它可写（`poll`），最多等一个 [`TICK`] 就看一眼调的一方停没停、到没到时限。
//!
//! 原来是阻塞的 `write_all`：对方不读它的标准输入时（同步、单线程的服务卡在别的事上），一行超过管道的缓冲（Linux 64 KiB）就
//! 永远写不完，写的线程拿着写入的锁一直睡下去，`Esc` 也叫不回来（2026-11-28 审计第 10 条）。写不完的一行已经有一截进了管子，
//! 这条连接以后说的都对不上了：交回没写成，调的一方照「断了」办（关掉、整组结束、下次再起）。
//!
//! 为什么不交给读输出的那条线程写：那条线程只读、阻塞着读，要它也写得改成同时等两头（还要一根叫醒它的管子），平常每一行都多
//! 两次系统调用；在写的线程自己等可写，平常写得下的一次 `write` 就完，一个线程、一次唤醒都不多。

use std::io::{self, Write};
use std::process::ChildStdin;
use std::time::{Duration, Instant};

/// 写不下时最多等多久看一眼停没停。
pub(crate) const TICK: Duration = Duration::from_millis(50);

/// 把管子设成不阻塞（起进程时一次）：只是我们这一头的写端，对方读的那一头不变。
#[optimize(size)]
pub(crate) fn nonblocking(pipe: &ChildStdin) -> io::Result<()> {
    rustix::io::ioctl_fionbio(pipe, true).map_err(io::Error::from)
}

/// 把 `line` 整行写进 `pipe`：写不下的等可写，`until` 到了、`stop` 交回真的不写了。整行写进去了交回真；没写完（对方不读、
/// 读的一头关了、停了、到了时限）交回假，这时管子里可能留着半行。
#[optimize(size)]
pub(crate) fn write(
    pipe: &mut ChildStdin,
    line: &[u8],
    until: Option<Instant>,
    stop: &dyn Fn() -> bool,
) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let mut done = 0;
    while done < line.len() {
        match pipe.write(&line[done..]) {
            Ok(0) => return false,
            Ok(n) => {
                done += n;
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(_) => return false,
        }
        let now = Instant::now();
        if stop() || until.is_some_and(|at| now >= at) {
            return false;
        }
        let left = until.map_or(TICK, |at| (at - now).min(TICK));
        let Ok(left) = Timespec::try_from(left) else {
            return false;
        };
        let mut fds = [PollFd::new(&*pipe, PollFlags::OUT)];
        match poll(&mut fds, Some(&left)) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(_) => return false,
        }
    }
    true
}
