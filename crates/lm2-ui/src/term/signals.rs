//! 收到要结束的信号（`SIGTERM`、`SIGHUP`、`SIGINT`）以后怎么退（2026-11-27 帮手四十七）：信号处理函数
//! 里只做一件事，往这个信号自己的那一对本机套接字里写一个字节（`signal-hook` 的 `pipe`，不写 `unsafe`；同读按键的线程等
//! `SIGWINCH` 的写法，起来时不多带别的处理函数进来），哪一对有字就是哪个信号来了。
//!
//! 等的那一头由等着的线程自己并进它本来就在等的那一组里（全屏是读按键的线程，`reader.rs`；`ask` 是它的信号线程）：空闲时
//! 不多一条醒着的线程、不多一个定时器。线程看到了信号（[`Quit::noticed`]）就「上膛」；交出去以后，自己就当看门的
//! （[`Quit::stand_watch`]）：接着等这几对套接字，再来一个信号当场 `_exit`（第二次直接退，只补做 `last` 里还没做完的）；过了 [`quit_by`] 再加
//! [`MARGIN`] 进程还在的（主线程被卡住、内存紧时连信号那一件都排不上），照 `last` 做完最后一件事（全屏是还原终端）直接
//! `_exit`。有计划的退出由读按键的线程看门（`reader.rs` 的 `Reader::watch`），它不在了的由主线程另起一条（[`Quit::watch`]）。

use std::io::{self, Read};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};

pub use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};

/// 收尾的总期限：从收到信号（有计划的退出是从决定退出）那一刻起，到点没收完的不等，照退。
///
/// 依据（帮手三十二、四十七在本机量的，`bench/quit.py`）：照常、抢 CPU 的条件下，全屏有计划的退出连同收尾都在 0.2 秒以内，
/// 写盘慢时最慢的一格是 1.5 秒（前台命令在跑），`ask` 收到 SIGTERM 照常最慢 0.18 秒。1 秒盖住了照常的收尾，又不让人在终端
/// 已经还原以后还等好几秒；没收完的只差 `meta.json` 的那一次更新，日志里已经写下的行都在（每一行一次
/// `write`），下次打开照日志现算。
pub const QUIT_BY: Duration = Duration::from_secs(1);

/// 看门的线程在期限以外再等多久才 `_exit`：留给主线程自己按期限退（退的那一下要放掉映射、关文件，内存紧时也要几十毫秒）。
pub const MARGIN: Duration = Duration::from_millis(500);

/// 另起的看门的线程（[`Quit::watch`]）的栈：它只睡一觉、写几十个字节、退出。
const STACK: usize = 32 * 1024;

/// 测试的口子：设了的照它（毫秒）当总期限（`crates/lm2/tests/pty/quit_signals.rs` 测「第二次直接退」时设得很长，就分得清
/// 是第二次信号退的，还是到点退的；不靠掐时间）。
const QUIT_BY_ENV: &str = "LITEMIYU_TEST_QUIT_BY_MS";

/// 一次最多等几个信号（全屏、`ask` 是三个）。
const MOST: usize = 3;

/// 收尾的总期限（[`QUIT_BY`]，测试可以照 `LITEMIYU_TEST_QUIT_BY_MS` 换）。
pub fn quit_by() -> Duration {
    std::env::var(QUIT_BY_ENV)
        .ok()
        .and_then(|ms| ms.trim().parse::<u64>().ok())
        .map_or(QUIT_BY, Duration::from_millis)
}

/// 装好的一套：等着的线程照它的 [`Quit::doors`] 等，醒了调 [`Quit::noticed`]。
pub struct Quit {
    /// 每个信号一对套接字的这一头（不阻塞地读）：处理函数往另一头写一个字节。
    doors: Vec<(i32, UnixStream)>,
    /// 上了膛：再看到一个信号直接 `_exit`。
    armed: AtomicBool,
    /// 交给内核的那几个信号（[`install_with`]）：置上以后再来的一个在处理函数里照默认动作结束进程，不靠哪条线程被
    /// 调度。头一次信号在处理函数里置上它，上膛时也置上。
    hard: Arc<AtomicBool>,
    /// 看门的有了。
    watched: AtomicBool,
    /// 第二次、看门的 `_exit` 用的退出码。
    status: fn(i32) -> i32,
    /// 看门的 `_exit` 以前做的最后一件事（全屏：还原终端，写不进的不等）。
    last: fn(),
}

/// 照惯例的退出码：被信号结束的是 128 加信号的编号（SIGHUP 129、SIGINT 130、SIGTERM 143），同 shell 报的 `$?`。
pub fn conventional(signal: i32) -> i32 {
    128 + signal
}

/// 装上 `signals`（最多三个），每个写进它自己的那一对套接字。`status` 是第二次、看门的退出时的退出码，`last` 是看门的退出
/// 以前做的最后一件事。
///
/// # Errors
///
/// 开不了本机套接字、登记不了信号。
pub fn install(signals: &[i32], status: fn(i32) -> i32, last: fn()) -> io::Result<Quit> {
    install_with(signals, &[], status, last)
}

/// 同 [`install`]，另把 `second_by_kernel` 里的那几个（装过的里头的）交给内核：第二次来的时候在处理函数里照系统默认的动作结束
/// 进程（`signal-hook` 的 `flag::register_conditional_default`，不写 `unsafe`，2026-11-28 帮手四十九）。内存饿到极点时程序自己的
/// 线程都排不上，看门的、读按键的线程看不到第二次信号，原来就没人办。头一次照旧写进套接字、交给等着的线程，处理函数里另把一个
/// 标记置上；标记置上以后再来的同一类信号先照默认动作结束（终端不再还原，同原来第二次信号直接 `_exit`）。上了膛（开始收尾）也置上。
/// 登记不上这两件的照旧由看门的线程办。`SIGINT` 不交：让出终端给编辑器时那头按的 `Ctrl+C` 也发给这个进程，按两下不能把它结束掉。
///
/// 顺序要紧（`signal-hook` 照登记的先后跑，2026-11-28 帮手六十一改）：每个信号先登记「照默认动作结束」，再登记写套接字，最后登记
/// 置标记。原来写套接字的那一件登记在最前面：处理函数写完那个字节、还没跑到「照默认动作结束」那一件时，读按键的线程已经醒来、
/// 看到信号、上了膛（[`Quit::arm`] 也置这个标记），处理函数接着看到标记置上了，头一次信号就照默认动作把进程结束了，终端没有还原。
/// 在借来的 Mac 上量到：机器忙的时候 40 次单发的 `SIGHUP` 里 1 次这样，端到端测试 `quit_signals` 整组跑十几遍红一两遍。
///
/// # Errors
///
/// 开不了本机套接字、登记不了写套接字的那一件。
pub fn install_with(
    signals: &[i32],
    second_by_kernel: &[i32],
    status: fn(i32) -> i32,
    last: fn(),
) -> io::Result<Quit> {
    let hard = Arc::new(AtomicBool::new(false));
    let mut doors = Vec::with_capacity(signals.len().min(MOST));
    for &signal in signals.iter().take(MOST) {
        let by_kernel = second_by_kernel.contains(&signal);
        if by_kernel {
            let _ = signal_hook::flag::register_conditional_default(signal, Arc::clone(&hard));
        }
        let (knock, door) = UnixStream::pair()?;
        door.set_nonblocking(true)?;
        knock.set_nonblocking(true)?;
        signal_hook::low_level::pipe::register(signal, knock)?;
        if by_kernel {
            let _ = signal_hook::flag::register(signal, Arc::clone(&hard));
        }
        doors.push((signal, door));
    }
    Ok(Quit {
        doors,
        armed: AtomicBool::new(false),
        hard,
        watched: AtomicBool::new(false),
        status,
        last,
    })
}

impl Quit {
    /// 等着的线程等的那几头（哪一头读得了就是来了哪个信号）。
    pub fn doors(&self) -> impl Iterator<Item = &UnixStream> {
        self.doors.iter().map(|(_, door)| door)
    }

    /// 睡着等哪一头有字（自己没有别的要等的线程用，`ask`、shell 集成），交回还接不接着等（等不了了的是假）。
    pub fn wait(&self) -> bool {
        self.wait_until(None).is_ok()
    }

    /// 最多等到 `until`（`None` 一直等）哪一头有字：交回等到了没有；`poll` 出错的是错误。
    fn wait_until(&self, until: Option<Instant>) -> io::Result<bool> {
        let mut fds: Vec<PollFd<'_>> = self
            .doors
            .iter()
            .map(|(_, door)| PollFd::new(door, PollFlags::IN))
            .collect();
        loop {
            let left = until.map(|at| at.saturating_duration_since(Instant::now()));
            if left.is_some_and(|left| left.is_zero()) {
                return Ok(false);
            }
            let timeout = left
                .map(Timespec::try_from)
                .transpose()
                .map_err(io::Error::other)?;
            match poll(&mut fds, timeout.as_ref()) {
                Ok(0) => return Ok(false),
                Ok(_) => return Ok(true),
                Err(rustix::io::Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    /// 收到过信号（或者已经上了膛）。
    pub fn signalled(&self) -> bool {
        self.armed.load(Ordering::SeqCst)
    }

    /// 上膛：从这以后再看到一个信号直接 `_exit`（开始收尾的时候调：收尾时再被要求结束，就不再收了）；交给内核的那几个再来一个
    /// 照默认动作结束。
    pub fn arm(&self) {
        self.armed.store(true, Ordering::SeqCst);
        self.hard.store(true, Ordering::SeqCst);
    }

    /// 让出终端给编辑器的时候（主线程等编辑器退出，读按键的线程停着，`terminal.rs` 的 `edit`）到了的信号：`SIGINT` 不算（编辑器那头
    /// 按的 `Ctrl+C`），读掉；别的照 [`Quit::noticed`]。
    pub fn noticed_while_editing(&self) -> Option<i32> {
        self.forget_interrupt();
        self.noticed()
    }

    /// 各头的字读干净，交回到的是哪个信号（没有的是 `None`）。看到了的上膛；已经上了膛的（第二次、收尾时到的）当场以照它定的
    /// 退出码 `_exit`，以前只补做 `last` 里还没做完的（全屏：还原终端）。
    pub fn noticed(&self) -> Option<i32> {
        let mut found = None;
        for (signal, door) in &self.doors {
            if drain(door) && found.is_none() {
                found = Some(*signal);
            }
        }
        let signal = found?;
        if self.armed.swap(true, Ordering::SeqCst) {
            // 退以前照看门的那样做完最后一件事（2026-11-28 帮手九十）：全屏的 `last` 只补主线程还没做完的那几步（还原终端写不进
            // 的最多等 100 毫秒），做完了的什么都不做。原来直接退：连着两个 `SIGINT`（`kill -INT` 两次）的第二个要是赶在主线程
            // 还原终端以前到，终端就留在全屏、鼠标上报、原始模式里。`SIGTERM`、`SIGHUP` 的第二次由内核照默认动作结束，到不了这里。
            (self.last)();
            signal_hook::low_level::exit((self.status)(signal));
        }
        Some(signal)
    }

    /// 让出终端的时候到的 `SIGINT`（编辑器那头按的 `Ctrl+C`，发给整个进程组）不算：读掉。别的信号留着照常办。
    pub fn forget_interrupt(&self) {
        for (signal, door) in &self.doors {
            if *signal == SIGINT {
                drain(door);
            }
        }
    }

    /// 等信号的那条线程看到了信号、交出去以后，自己就当看门的（不另起线程：内存紧的时候每起一条线程、每醒一次都可能要等，
    /// 2026-11-27 量到）：接着等那几对套接字，再来一个信号当场退；到 `quit_by() + MARGIN` 进程还在的，做最后一件事、以照
    /// `signal` 定的退出码直接 `_exit`。已经有看门的了的当场回。
    pub fn stand_watch(&self, signal: i32) {
        self.stand_watch_with((self.status)(signal));
    }

    /// 同 [`Quit::stand_watch`]，退出码直接给（有计划的退出：读按键的线程被叫来看门，`reader.rs` 的 `Reader::watch`）。
    pub fn stand_watch_with(&self, status: i32) {
        if self.watched.swap(true, Ordering::SeqCst) {
            return;
        }
        self.arm();
        let at = Instant::now() + quit_by() + MARGIN;
        // 等到了字的：读掉、看是不是信号（上了膛，是的当场退）。`poll` 出了错的不再等字，睡到点。
        while let Ok(true) = self.wait_until(Some(at)) {
            self.noticed();
        }
        guard(at, status, self.last);
    }

    /// 另起看门的线程（只起一次，已经有看门的不再起）：到 `quit_by() + MARGIN` 进程还在的，做最后一件事、以 `status` 直接
    /// `_exit`。有计划的退出、读按键的线程又不在了的时候用（`run.rs`）。起不了的不看门。
    pub fn watch(&self, status: i32) {
        if self.watched.swap(true, Ordering::SeqCst) {
            return;
        }
        let at = Instant::now() + quit_by() + MARGIN;
        let last = self.last;
        let spawned = std::thread::Builder::new()
            .name("quit-watch".into())
            .stack_size(STACK)
            .spawn(move || guard(at, status, last));
        if spawned.is_err() {}
    }
}

/// 读干净 `door` 里的字，交回读到过没有。
fn drain(mut door: &UnixStream) -> bool {
    let mut got = false;
    let mut drained = [0u8; 16];
    while matches!(door.read(&mut drained), Ok(n) if n > 0) {
        got = true;
    }
    got
}

/// 看门：睡到 `at`，做最后一件事 `last`，以 `status` 直接 `_exit`。
fn guard(at: Instant, status: i32, last: fn()) {
    while let Some(left) = at.checked_duration_since(Instant::now()) {
        std::thread::sleep(left);
    }
    last();
    signal_hook::low_level::exit(status);
}

#[cfg(test)]
mod tests {
    use super::{QUIT_BY, conventional};
    use std::time::Duration;

    #[test]
    fn the_exit_codes_follow_the_shell_and_the_deadline_is_one_second() {
        assert_eq!(conventional(super::SIGHUP), 129);
        assert_eq!(conventional(super::SIGINT), 130);
        assert_eq!(conventional(super::SIGTERM), 143);
        assert_eq!(QUIT_BY, Duration::from_secs(1));
    }
}
