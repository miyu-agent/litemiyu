//! 标准输出那头关了（`litemiyu ask … | head -1`，2026-11-28 帮手八十二，清单乙 4）：管道、套接字的读的一方走了，接着跑这一轮
//! 只是白花钱、白跑工具。程序忽略 `SIGPIPE`（Rust 的默认），写的时候只拿到「管道断了」的错误；原来这个错误被丢掉，这一轮照跑完。
//!
//! 两样都算「关了」：写标准输出时拿到 `BrokenPipe`（[`mark`]），和等着的线程看到那头关了（[`watch`]：`head` 拿到第一行就走，
//! 模型这时可能正在跑工具、一个字都不写）。头一次算上时调一次 [`watch`] 给的那件事（取消这一轮）。标准错误关了不算。

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use rustix::event::{PollFd, PollFlags, poll};

/// 那头关了。
static CLOSED: AtomicBool = AtomicBool::new(false);

/// 关了以后要做的（[`watch`] 给的）。
static THEN: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// 等的那条线程的栈：它只睡在一次 `poll` 上。
const STACK: usize = 32 * 1024;

/// 等标准输出那头关上时 `poll` 要的事件。Linux 上一样不要（`POLLERR`、`POLLHUP` 不用要也报）。macOS 上不要事件的 `poll` 在读的
/// 一方关了以后什么都不报（2026-11-30 帮手九十五在 Mac 上实测，管道、套接字都是）；要 `POLLPRI` 的，读的一方还在时一直睡着（写的
/// 一头不会有带外的数据可读），关了当场报 `POLLHUP`。`POLLOUT` 不行：读的一方还在、管道没满时当场就绪，等会空转。
#[cfg(target_vendor = "apple")]
const WAIT_FOR: PollFlags = PollFlags::PRI;
#[cfg(not(target_vendor = "apple"))]
const WAIT_FOR: PollFlags = PollFlags::empty();

/// 被结束在 `SIGPIPE` 上的程序给 shell 的退出码（128 加 13），关了的照它退。
pub const EXIT: u8 = 141;

/// 那头关了没有。
pub fn closed() -> bool {
    CLOSED.load(Ordering::SeqCst)
}

/// 写标准输出拿到了 `error`：是「管道断了」的，算关了。
pub fn check(error: &std::io::Error) {
    if error.kind() == std::io::ErrorKind::BrokenPipe {
        mark();
    }
}

/// 算关了：头一次调 [`watch`] 给的那件事。
pub fn mark() {
    if !CLOSED.swap(true, Ordering::SeqCst)
        && let Some(then) = THEN.get()
    {
        then();
    }
}

/// 记下关了以后要做的 `then`；标准输出是管道、套接字的，另起一条线程睡着等那头关上（不定时醒：`poll` 只等出错、挂断这两样，
/// 读的一方还在的时候一直睡着）。标准输出是终端、文件、`/dev/null` 的不等（那几样不会「关」）。交回起了没有。
pub fn watch(then: impl Fn() + Send + Sync + 'static) -> bool {
    if THEN.set(Box::new(then)).is_err() {
        return false;
    }
    let out = rustix::stdio::stdout();
    let piped = rustix::fs::fstat(out).is_ok_and(|stat| {
        matches!(
            rustix::fs::FileType::from_raw_mode(stat.st_mode),
            rustix::fs::FileType::Fifo | rustix::fs::FileType::Socket
        )
    });
    if !piped {
        return false;
    }
    std::thread::Builder::new()
        .name("stdout-gone".into())
        .stack_size(STACK)
        .spawn(move || {
            let out = rustix::stdio::stdout();
            let mut fds = [PollFd::new(&out, WAIT_FOR)];
            loop {
                match poll(&mut fds, None) {
                    Ok(_) if fds[0].revents().intersects(PollFlags::ERR | PollFlags::HUP) => {
                        return mark();
                    }
                    // 只等挂断的那一位自己报了（macOS 上是带外的数据，套接字的对方发来的）：不是关了，也不再等，免得空转。
                    Ok(_) if fds[0].revents().intersects(WAIT_FOR) => return,
                    // 描述符不对（不会发生）：不再等，免得空转。
                    Ok(_) if fds[0].revents().contains(PollFlags::NVAL) => return,
                    Ok(_) | Err(rustix::io::Errno::INTR) => {}
                    Err(_) => return,
                }
            }
        })
        .is_ok()
}
