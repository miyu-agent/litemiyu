//! 读终端：等终端有字、窗口变了大小（`SIGWINCH`），读到的字节交给 [`Parser`] 认（同 crossterm 0.29 `event/source/unix/mio.rs`
//! 的读法，等的是 `poll(2)`，不用 epoll）。
//!
//! 和 crossterm 一样是一份全进程共用的（头一回读的时候造，同时登记 `SIGWINCH`），只有读按键的那条线程调。一次最多读 1024
//! 字节：读满了的，最后一个 `ESC` 不当单独的 `Esc`（见 `parse.rs`）。

use std::io::{self, Read};
use std::os::unix::net::UnixStream;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec};

use super::event::Event;
use super::parse::{Internal, Parser};
use super::terminal;

/// 一次最多读多少字节（同 crossterm 的 `TTY_BUFFER_SIZE`）。
const CHUNK: usize = 1024;

/// 问认不认 kitty 键盘协议，最多等多久回话（同 crossterm）。
const KEYBOARD_WAIT: Duration = Duration::from_millis(2000);

/// 问认不认 kitty 键盘协议、再问一句 DA1：认得的先答协议再答 DA1，不认得的只答 DA1。
const KEYBOARD_QUERY: &[u8] = b"\x1b[?u\x1b[c";

/// 一次读到的末尾单独一个 `ESC`，没开 kitty 键盘协议时等下文等多久（KS-1，`parse.rs`）：到点没有下文才当人按的 `Esc`。
pub const ESC_WAIT: Duration = Duration::from_millis(30);

/// 开着 kitty 键盘协议时等多久：人按的 `Esc` 送成 `CSI 27 u`，裸的 `ESC` 只会是转义序列的头，等到下文来为止；设个宽的上限，
/// 不守规矩的终端送裸 `ESC` 时 `Esc` 也不会失灵。
pub const ESC_WAIT_KEYBOARD: Duration = Duration::from_secs(1);

/// 现在等单独的 `ESC` 等多久。
fn esc_wait() -> Duration {
    match crate::terminal::keyboard() {
        true => ESC_WAIT_KEYBOARD,
        false => ESC_WAIT,
    }
}

/// 留着的单独一个 `ESC` 等到什么时候（读按键的线程照它定睡多久，`reader.rs`）；没有留着的是 `None`。
pub fn esc_due() -> Option<Instant> {
    SOURCE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|source| source.parser.esc_due(esc_wait()))
}

static SOURCE: Mutex<Option<Source>> = Mutex::new(None);

struct Source {
    parser: Parser,
    /// 读的那个终端（[`terminal::input`]：标准输入是终端的就是它，不是的另开的那一份）。
    tty: rustix::fd::BorrowedFd<'static>,
    /// `SIGWINCH` 往这对套接字的另一头写一个字节，这一头读。
    winch: UnixStream,
}

/// 拿着共用的那一份，头一回调的时候造。
fn source() -> io::Result<MutexGuard<'static, Option<Source>>> {
    let mut guard = SOURCE.lock().unwrap_or_else(PoisonError::into_inner);
    if guard.is_none() {
        let tty = terminal::input()?;
        let (winch, ring) = UnixStream::pair()?;
        winch.set_nonblocking(true)?;
        signal_hook::low_level::pipe::register(signal_hook::consts::SIGWINCH, ring)?;
        *guard = Some(Source {
            parser: Parser::default(),
            tty,
            winch,
        });
    }
    Ok(guard)
}

/// 先把共用的那一份造好、登记上 `SIGWINCH`（2026-11-28 帮手九十，`run.rs` 起读按键的线程以前调）。
///
/// `signal-hook` 照登记的先后跑处理函数。原来这里头一回读的时候才登记，排在读按键的线程那一对（`reader.rs`）后面：处理函数先往
/// 那一对里写、叫醒那条线程，它马上不等地看这里的口子，这里的那个字节可能还没写进来，这一次换大小就当没看见，回去接着睡在
/// 自己那一对上（这里的口子它不等），要等到下一次按键才整屏重画。另一台测试机上，终端标准输出不阻塞、窗口改大的测试五遍里
/// 一两遍等 30 秒都没有重画。先登记这里，处理函数先写这里、再叫醒那条线程，它醒来时这里一定已经有字。
///
/// # Errors
///
/// 读不了终端、开不了本机套接字、登记不了信号。
pub fn prepare() -> io::Result<()> {
    source().map(drop)
}

/// 问颜色时跟着问了一句 DA1（写出问句以前调，`run.rs`）：它的回话不当事件，也不留给问键盘协议的那一头，只记下到了几句
/// （[`attributes_ended`]）。
///
/// # Errors
///
/// 读不了终端、开不了本机套接字、登记不了信号（同 [`prepare`]）。
pub fn owe_attributes() -> io::Result<()> {
    if let Some(source) = source()?.as_mut() {
        source.parser.owe_attributes();
    }
    Ok(())
}

/// 问颜色时跟着问的 DA1 到了几句（读按键的线程看它知道终端把颜色那一轮答完了，`reader.rs`）。
pub fn attributes_ended() -> u64 {
    SOURCE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map_or(0, |source| source.parser.attributes_ended())
}

/// 最多等 `timeout`（`Duration::ZERO` 只看一眼），看有没有事件可读（同 crossterm 的 `event::poll`）。
///
/// # Errors
///
/// 读不了终端。
pub fn poll(timeout: Duration) -> io::Result<bool> {
    let mut guard = source()?;
    let Some(source) = guard.as_mut() else {
        return Ok(false);
    };
    let deadline = Instant::now() + timeout;
    loop {
        if source.parser.has_event() {
            return Ok(true);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        // 等到了点（`Duration::ZERO` 的只看一眼）：读进来的认出了事件才算有。
        if !source.fill(Some(left))? || left.is_zero() {
            return Ok(source.parser.has_event());
        }
    }
}

/// 读一件事件，没有的一直等（同 crossterm 的 `event::read`）。
///
/// # Errors
///
/// 读不了终端。
pub fn read() -> io::Result<Event> {
    let mut guard = source()?;
    let Some(source) = guard.as_mut() else {
        return Err(io::Error::other("no terminal input"));
    };
    loop {
        if let Some(event) = source.parser.next_event() {
            return Ok(event);
        }
        source.fill(None)?;
    }
}

/// 问终端认不认 kitty 键盘协议（同 crossterm 的 `supports_keyboard_enhancement`）：写出问句，最多等两秒回话；其间读到的
/// 按键留着，之后照先后交出去。不在原始模式的先进去，问完退出来。
///
/// 认得的终端先答协议再答 DA1，crossterm 答了协议以后一直等 DA1；这里那一句也最多等两秒，不会一直卡在这里。
///
/// # Errors
///
/// 写不出问句、读不了终端、两秒内没回话。
pub fn supports_keyboard_enhancement() -> io::Result<bool> {
    if terminal::is_raw_mode_enabled() {
        return query_keyboard();
    }
    terminal::enable_raw_mode()?;
    let answer = query_keyboard();
    terminal::disable_raw_mode()?;
    answer
}

fn query_keyboard() -> io::Result<bool> {
    use std::io::Write;
    // crossterm 想写进 `/dev/tty`，可它只读地打开，写不进，回回落到标准输出：这里直接写标准输出。
    let mut out = io::stdout();
    out.write_all(KEYBOARD_QUERY)?;
    out.flush()?;
    let mut guard = source()?;
    let Some(source) = guard.as_mut() else {
        return Ok(false);
    };
    let answered =
        |found: &Internal| matches!(found, Internal::KeyboardFlags | Internal::DeviceAttributes);
    match source.wait_for(answered)? {
        Some(Internal::KeyboardFlags) => {
            // DA1 的回话跟在后面：读掉它，不留着。
            source.wait_for(|found| matches!(found, Internal::DeviceAttributes))?;
            Ok(true)
        }
        Some(_) => Ok(false),
        None => Err(io::Error::other(
            "the keyboard enhancement status could not be read within a normal duration",
        )),
    }
}

impl Source {
    /// 最多等 [`KEYBOARD_WAIT`]，取走认出来的头一个 `wanted`；等不到的是 `None`。
    fn wait_for(&mut self, wanted: impl Fn(&Internal) -> bool) -> io::Result<Option<Internal>> {
        let deadline = Instant::now() + KEYBOARD_WAIT;
        loop {
            if let Some(found) = self.parser.take(&wanted) {
                return Ok(Some(found));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            self.fill(Some(left))?;
        }
    }

    /// 最多等 `limit`（`None` 一直等）终端有字或者窗口变了大小，读进来认。交回等到了没有。
    fn fill(&mut self, limit: Option<Duration>) -> io::Result<bool> {
        // 留着的单独 `ESC`：到点了交成 `Esc`；没到点的最多等到它到点（KS-1）。
        let wait = esc_wait();
        let now = Instant::now();
        if self.parser.expire(now, wait) {
            return Ok(true);
        }
        let limit = match self.parser.esc_due(wait) {
            Some(due) => {
                let left = due.saturating_duration_since(now);
                Some(limit.map_or(left, |limit| limit.min(left)))
            }
            None => limit,
        };
        let tty = self.tty;
        let mut fds = [
            PollFd::new(&tty, PollFlags::IN),
            PollFd::new(&self.winch, PollFlags::IN),
        ];
        let limit = limit
            .map(Timespec::try_from)
            .transpose()
            .map_err(io::Error::other)?;
        loop {
            match rustix::event::poll(&mut fds, limit.as_ref()) {
                Ok(0) => return Ok(self.parser.expire(Instant::now(), wait)),
                Ok(_) => break,
                Err(rustix::io::Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
        let (terminal, resized) = (fds[0].revents(), fds[1].revents());
        if resized.contains(PollFlags::IN) {
            let mut drained = [0u8; 64];
            while matches!((&self.winch).read(&mut drained), Ok(n) if n > 0) {}
            let (columns, rows) = terminal::size()?;
            self.parser.push(Event::Resize(columns, rows));
        }
        if terminal.is_empty() {
            return Ok(true);
        }
        // 读以前看一眼前台（`front.rs`）：被我们起的命令抢了的先拿回来，不然内核让我们停住（自己是会话的头时读得 `EIO`）。
        if self.regain()? {
            return Ok(true);
        }
        let mut chunk = [0u8; CHUNK];
        let read = loop {
            match rustix::io::read(tty, &mut chunk) {
                Ok(read) => break read,
                Err(rustix::io::Errno::INTR) => {}
                Err(rustix::io::Errno::AGAIN) => return Ok(true),
                // 看过一眼以后、读的那一下以前正好被抢（孤儿组读得 `EIO`）：拿回来再读，拿不回来的照原来报错。
                Err(rustix::io::Errno::IO) if self.regain()? => return Ok(true),
                Err(error) => return Err(error.into()),
            }
        };
        // 读到 0 个字节是终端挂断了（crossterm 在这里一直空转，见 `reader.rs` 的 `hung`）。
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "terminal hung up",
            ));
        }
        let raw = terminal::is_raw_mode_enabled();
        self.parser.advance(&chunk[..read], read == CHUNK, raw);
        Ok(true)
    }

    /// 前台被我们起的命令抢了的拿回来（`front.rs`）：拿回来了的，终端模式重新设好（`terminal.rs` 的 `regained`），排一个窗口
    /// 大小的事件让主循环整屏重画，交回真；本来就是我们的、外面的 shell 拿着的交回假；拿不回来的报 [`super::front::taken`]。
    fn regain(&mut self) -> io::Result<bool> {
        if super::front::look() != super::front::Front::Stolen {
            return Ok(false);
        }
        if !super::front::take_back() {
            return Err(super::front::taken());
        }
        crate::terminal::regained();
        let (columns, rows) = terminal::size()?;
        self.parser.push(Event::Resize(columns, rows));
        Ok(true)
    }
}
