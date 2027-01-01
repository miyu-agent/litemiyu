//! `poll(2)` 事件循环，只在主线程里转：一张 fd 表、一张定时器表，不存回调。休眠的时间也算在内的定时器一个占一个 fd。
//! 没有定时器时，安静十秒醒一次，放掉用不到的，以后 `poll` 的超时是无限，不再醒。信号经自管道变成 fd 事件。

#[cfg_attr(target_os = "macos", allow(unused_imports))]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, Ordering};

use super::fmt::mono_ms;
#[cfg(target_os = "macos")]
use super::{door, mac as libc};
use super::split::{self, boot};

pub const READ: u8 = 1;
pub const WRITE: u8 = 2;
/// 不等它读写，只等另一头没人了（另外两种不用写也会来）。
pub const GONE: u8 = 4;

/// 信号事件的 token：`SIGNAL | 信号号`。这一档种类留给循环自己用。
pub const SIGNAL: u32 = 0xFF00_0000;
/// 写盘线程办完了一段（见 [`super::disk`]），或者一个域名解析完了。借信号的管道来，编号不和真的信号撞。
pub const LANDED: u32 = SIGNAL | 63;

/// 有动静的是 [`Lent`] 里的。
#[cfg(target_os = "macos")]
const LENT: u32 = SIGNAL | 62;

/// 见 [`Loop::lend`]：交给了 `to` 那一头、它还没有说收下的几条，照先后；要的人先走了的，位置还在，里面是空的。
#[cfg(target_os = "macos")]
#[derive(Default)]
struct Lent {
    to: Option<RawFd>,
    kept: Vec<Option<OwnedFd>>,
}

/// 一件事：只带登记时给的 token（哪个 fd、哪个定时器、哪个信号）。就绪的 fd 由拥有它的一方自己读写到 EAGAIN，
/// 所以不带「可读还是可写」。
#[derive(Clone, Copy)]
pub struct Event {
    pub token: u32,
}

pub struct Loop {
    fds: Vec<libc::pollfd>,
    tokens: Vec<u32>,
    timers: Vec<(u64, u32)>,
    /// [`Loop::timer_boot`] 的：一个一个 `timerfd`，也在 `fds` 里。
    clocks: Vec<(OwnedFd, u32)>,
    sig: RawFd,
    sig_w: RawFd,
    /// `poll` 返回了几次（量唤醒用）。
    pub wakes: u64,
    /// 上一回放掉用不到的以后，又有过动静。
    stirred: bool,
    /// 见 [`Loop::spent`]。
    spent: bool,
    #[cfg(target_os = "macos")]
    lent: Lent,
    /// 安静下来时另外要做的，由程序写：它自己的分配器在这时还页。平常什么都不做。
    #[cfg(any(target_os = "macos", target_os = "android"))]
    pub idle: fn(),
}

static SIG_W: AtomicI32 = AtomicI32::new(-1);
/// 测试是并行跑的，接信号的管道却只有一根，写盘线程、解析域名的线程也从它叫醒循环：要等它们的测试先拿着这把锁。
#[cfg(test)]
pub static ONE: Mutex<()> = Mutex::new(());
/// 别的线程往管道里写、循环关管道，都拿着它：不会写到关掉以后又给了别的文件的编号上。信号处理函数不拿：它和关管道的在
/// 同一个线程里。
static PIPE: Mutex<()> = Mutex::new(());

/// 从别的线程叫醒接信号的那个循环，事件是 [`LANDED`]。
pub fn poke() {
    let _open = PIPE.lock();
    notify(SIG_W.load(Ordering::Relaxed), LANDED as u8 as libc::c_int);
}

/// 以后收到的信号写到 `fd` 去，不再写进循环的管道。
#[cold]
pub fn relay(fd: RawFd) {
    SIG_W.store(fd, Ordering::Relaxed);
}

/// 收到的要停下的那种信号，没有收到的是 0。
static STOP: AtomicI32 = AtomicI32::new(0);

/// 收到了哪一种要停下的信号；0 是没有。不经事件循环：等着往外写的时候也看得到（见 [`super::sys::write_all`]）。
pub fn stopping() -> libc::c_int {
    STOP.load(Ordering::Relaxed)
}

/// 刚才收到的不是要停下（借出终端的时候按的 `Ctrl+C`、`Ctrl+\`）。
#[cold]
pub fn forget_stop() {
    STOP.store(0, Ordering::Relaxed);
}

extern "C" fn on_signal(n: libc::c_int) {
    // SIGHUP、SIGINT、SIGALRM、SIGTERM；SIGCHLD 和窗口大小都在后面。
    if n <= libc::SIGTERM {
        STOP.store(n, Ordering::Relaxed);
    }
    notify(SIG_W.load(Ordering::Relaxed), n);
}

/// 信号可能落在被打断的代码调完系统调用、还没读错误号的时候，所以 write 改掉的错误号要放回去。
fn notify(fd: RawFd, n: libc::c_int) {
    if fd >= 0 {
        let b = n as u8;
        // SAFETY: write 是异步信号安全的；管道非阻塞，满了就丢（同一种信号已经在里面）。错误号是这个线程自己的。
        unsafe {
            let errno = super::fsx::errno_at();
            let saved = *errno;
            libc::write(fd, (&b as *const u8).cast(), 1);
            *errno = saved;
        }
    }
}

impl Drop for Loop {
    #[cold] // 退出的时候才走到
    fn drop(&mut self) {
        if self.sig >= 0 {
            // 信号处理函数先不再写这根管道，再关。
            // 后来又有别的循环接了信号的话，不动它的。
            let _shut = PIPE.lock();
            let _ = SIG_W.compare_exchange(self.sig_w, -1, Ordering::Relaxed, Ordering::Relaxed);
            // SAFETY: 两个 fd 都是这个循环自己开的。
            unsafe {
                libc::close(self.sig_w);
                libc::close(self.sig);
            }
        }
    }
}

impl Default for Loop {
    fn default() -> Self {
        Self::new()
    }
}

/// 这么久没有动静，就把用不到的放掉（[`split::rest`]）。人看不到它的效果，早几秒、晚几秒都一样，所以不做成配置项。
const CALM_MS: libc::c_int = 10_000;

impl Loop {
    pub fn new() -> Loop {
        Loop {
            fds: Vec::new(),
            tokens: Vec::new(),
            timers: Vec::new(),
            clocks: Vec::new(),
            sig: -1,
            sig_w: -1,
            wakes: 0,
            stirred: true,
            spent: false,
            #[cfg(target_os = "macos")]
            lent: Lent::default(),
            #[cfg(any(target_os = "macos", target_os = "android"))]
            idle: || {},
        }
    }

    /// 刚做完一件用到许多少用的代码的事，后面多半要等很久：再等事件以前放掉一次。回合进行着的时候每秒动好几次，等不到安静下来的那一次。
    pub fn spent(&mut self) {
        self.spent = true;
    }

    /// 登记或改一个 fd 关心的事件（`READ`/`WRITE`/`GONE` 的组合）；`events` 是 0 就拿掉。
    pub fn set(&mut self, fd: RawFd, token: u32, events: u8) {
        let at = self.fds.iter().position(|p| p.fd == fd);
        // 这里只等对面没人了要另外说一声；等不了它的（空设备、终端：等也等不到），登记了会一直说有事。
        #[cfg(target_os = "macos")]
        let events = if events == GONE && !libc::ends(fd) { 0 } else { events };
        if events == 0 {
            if let Some(i) = at {
                // 后面的照原来的先后往前挪：同一轮有几件事的，先登记的先办。
                self.fds.remove(i);
                self.tokens.remove(i);
            }
            return;
        }
        let mut e = 0;
        if events & READ != 0 {
            e |= libc::POLLIN;
        }
        if events & WRITE != 0 {
            e |= libc::POLLOUT;
        }
        #[cfg(target_os = "macos")]
        if events & GONE != 0 {
            e |= libc::POLLPRI;
        }
        match at {
            Some(i) => {
                self.fds[i].events = e;
                self.tokens[i] = token;
            }
            None => {
                self.fds.push(libc::pollfd { fd, events: e, revents: 0 });
                self.tokens.push(token);
            }
        }
    }

    pub fn del(&mut self, fd: RawFd) {
        self.set(fd, 0, 0);
    }

    /// 刚把 `one`（没有交成的是 `None`）用 [`door::pass`] 交给了 `to` 那一头，自己的一份马上要关；`to` 换了、没有了，也这样说一声。一个循环只有一个 `to`。
    /// 别的系统上什么都不用做。
    ///
    /// 只在路上、没有一个进程开着的本机套接字，macOS 的内核会当成没有人要的：电脑上不管谁关了一个本机套接字，它都找一遍，把这样的收的那一头关上，
    /// 对面收下以后一读就是断开（26.6 上实测：在路上等 1 毫秒，另关一对不相干的，20 次坏 20 次；什么都不关，也坏 4 次）。所以那里另留一份，
    /// 对面说收下了才放手（[`door::taken`]）；它没了的、要的人先走了的，也放手。对面一直不收，`to` 排满了就交不成，留着的不会一直多下去。
    #[cfg(not(target_os = "macos"))]
    #[inline(always)]
    pub fn lend(&mut self, _to: Option<RawFd>, _one: Option<RawFd>) {}

    #[cfg(target_os = "macos")]
    pub fn lend(&mut self, to: Option<RawFd>, one: Option<RawFd>) {
        if to != self.lent.to {
            self.part(usize::MAX);
            let old = core::mem::replace(&mut self.lent.to, to);
            old.into_iter().for_each(|fd| self.del(fd));
            to.into_iter().for_each(|fd| self.set(fd, LENT, READ));
        }
        if let Some(fd) = one {
            // SAFETY: 叫的一方还开着它。描述符用完了、留不下的，位置照样占着，数得对。
            let one = unsafe { std::os::fd::BorrowedFd::borrow_raw(fd) }.try_clone_to_owned().ok();
            one.iter().for_each(|one| self.set(one.as_raw_fd(), LENT, GONE));
            self.lent.kept.push(one);
        }
    }

    /// 最早交的 `n` 条放手。
    #[cfg(target_os = "macos")]
    fn part(&mut self, n: usize) {
        let n = n.min(self.lent.kept.len());
        let gone: Vec<OwnedFd> = self.lent.kept.drain(..n).flatten().collect();
        gone.iter().for_each(|one| self.del(one.as_raw_fd()));
    }

    /// [`Lent`] 里的这几个编号有动静。
    #[cfg(target_os = "macos")]
    fn settle(&mut self, stirred: &[RawFd]) {
        for k in 0..self.lent.kept.len() {
            if let Some(gone) = self.lent.kept[k].take_if(|one| stirred.contains(&one.as_raw_fd())) {
                self.del(gone.as_raw_fd());
            }
        }
        if let Some(to) = self.lent.to.filter(|to| stirred.contains(to)) {
            match door::taken(to) {
                Some(n) => self.part(n),
                None => self.lend(None, None),
            }
        }
    }

    /// `ms` 毫秒以后发一个带着这个 token 的事件；同一个 token 只留一个定时器。
    pub fn timer(&mut self, ms: u64, token: u32) {
        self.timer_del(token);
        self.timers.push((mono_ms().saturating_add(ms), token));
    }

    /// 同 [`Loop::timer`]，只是电脑休眠的时间也算在内，睡过了的醒来就到。对时、改系统的时间都不影响它。
    /// 开不出 `timerfd` 的照普通的定时器等。
    pub(crate) fn timer_boot(&mut self, ms: u64, token: u32) {
        self.timer_del(token);
        #[cfg(target_os = "macos")]
        let Some(fd) = libc::clock(ms) else { return self.timer(ms, token) };
        // SAFETY: when 清零后填了还有多久（全是 0 的是拿掉定时，所以至少 1 毫秒）；fd 是刚开出来的，归它一个。
        #[cfg(not(target_os = "macos"))]
        let fd = unsafe {
            let mut when: libc::itimerspec = core::mem::zeroed();
            when.it_value.tv_sec = (ms / 1000) as _;
            when.it_value.tv_nsec = (ms.max(1) % 1000 * 1_000_000) as _;
            let fd = libc::timerfd_create(libc::CLOCK_BOOTTIME, libc::TFD_NONBLOCK | libc::TFD_CLOEXEC);
            if fd < 0 {
                return self.timer(ms, token);
            }
            libc::timerfd_settime(fd, 0, &when, core::ptr::null_mut());
            OwnedFd::from_raw_fd(fd)
        };
        self.set(fd.as_raw_fd(), token, READ);
        self.clocks.push((fd, token));
    }

    pub fn timer_del(&mut self, token: u32) {
        self.timers.retain(|t| t.1 != token);
        if let Some(k) = self.clocks.iter().position(|c| c.1 == token) {
            let (fd, _) = self.clocks.swap_remove(k);
            self.del(fd.as_raw_fd());
        }
    }

    /// 带着这个 token 的定时器还在等着。
    #[inline(never)] // 用它的六处各展开一份
    pub fn armed(&self, token: u32) -> bool {
        self.timers.iter().any(|t| t.1 == token) || self.clocks.iter().any(|c| c.1 == token)
    }

    /// 把这几种信号变成事件（token 是 `SIGNAL | 信号号`）。一个进程只有一个循环能接信号。
    #[boot]
    pub fn signals(&mut self, which: &[libc::c_int]) -> bool {
        if self.sig < 0 {
            let mut p = [0 as RawFd; 2];
            // SAFETY: p 是两个元素的数组。
            if unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
                return false;
            }
            self.sig = p[0];
            self.sig_w = p[1];
            SIG_W.store(p[1], Ordering::Relaxed);
            self.set(p[0], SIGNAL, READ);
        }
        for &n in which {
            // SAFETY: sa 清零后填了处理函数；处理函数只调 write。
            unsafe {
                let mut sa: libc::sigaction = core::mem::zeroed();
                sa.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as usize;
                // 要停下的那几种要打断正停在里面的 `write`：终端可能一直不读（见 `term::write_all`）。
                sa.sa_flags = if n > libc::SIGTERM { libc::SA_RESTART } else { 0 };
                libc::sigemptyset(&mut sa.sa_mask);
                libc::sigaction(n, &sa, core::ptr::null_mut());
            }
        }
        true
    }

    /// 等一次。到点的定时器、就绪的 fd、收到的信号都接到 `out` 后面。
    pub fn wait(&mut self, out: &mut Vec<Event>) {
        if core::mem::take(&mut self.spent) {
            #[cfg(any(target_os = "macos", target_os = "android"))]
            (self.idle)();
            split::rest(); // 排在后面：还页的代码可能也在少用的一段里
        }
        let mut timeout = match self.timers.iter().map(|t| t.0).min() {
            None => -1,
            Some(at) => at.saturating_sub(mono_ms()).min(i32::MAX as u64) as libc::c_int,
        };
        let calm = self.stirred && !(0..=CALM_MS).contains(&timeout);
        if calm {
            timeout = CALM_MS;
        }
        // SAFETY: fds 是合法的 pollfd 数组。
        let mut n = unsafe { libc::poll(self.fds.as_mut_ptr(), self.fds.len() as libc::nfds_t, timeout) };
        if n < 0 {
            // 被信号打断了，管道里已经有它。马上再问一遍，把别的也问出来：不然同时到点的定时器先办，早就按下的键反而在后面。
            n = unsafe { libc::poll(self.fds.as_mut_ptr(), self.fds.len() as libc::nfds_t, 0) };
        }
        self.wakes += 1;
        self.stirred = !calm || n != 0;
        if !self.stirred {
            #[cfg(any(target_os = "macos", target_os = "android"))]
            (self.idle)();
            return split::rest();
        }
        if !self.timers.is_empty() {
            let now = mono_ms();
            let mut i = 0;
            while i < self.timers.len() {
                if self.timers[i].0 <= now {
                    out.push(Event { token: self.timers[i].1 });
                    self.timers.swap_remove(i);
                } else {
                    i += 1;
                }
            }
        }
        if n <= 0 {
            return;
        }
        let from = out.len();
        #[cfg(target_os = "macos")]
        let mut lent = Vec::new();
        for (p, &token) in self.fds.iter().zip(&self.tokens) {
            if p.revents == 0 {
                continue;
            }
            #[cfg(target_os = "macos")]
            if token == LENT {
                lent.push(p.fd);
                continue;
            }
            if p.fd == self.sig {
                let mut buf = [0u8; 32];
                // SAFETY: buf 的长度如实给出。
                let got = unsafe { libc::read(p.fd, buf.as_mut_ptr().cast(), buf.len()) };
                let mut seen = 0u64;
                for &s in &buf[..got.max(0) as usize] {
                    if s < 64 && seen & (1 << s) == 0 {
                        seen |= 1 << s;
                        out.push(Event { token: SIGNAL | s as u32 });
                    }
                }
                continue;
            }
            out.push(Event { token });
        }
        // `timerfd` 到了的：同别的定时器，只发一次。
        for e in &out[from..] {
            if self.clocks.iter().any(|c| c.1 == e.token) {
                self.timer_del(e.token);
            }
        }
        #[cfg(target_os = "macos")]
        if !lent.is_empty() {
            self.settle(&lent);
        }
    }
}

/// 一个循环等的全部东西合成一个描述符（epoll，里面多一个 `timerfd` 管定时器），放得进别人的 `poll` 里。只有 [`crate::Agent`] 用。
#[cfg(not(target_os = "macos"))]
pub struct Outside {
    all: OwnedFd,
    clock: OwnedFd,
    /// 已经放进去的几个；`clock` 定在什么时候，0 是没有定。
    fds: Vec<RawFd>,
    at: u64,
}

#[cfg(not(target_os = "macos"))]
impl Outside {
    /// 开不出来的是 `None`，原因在错误号里。
    pub fn new() -> Option<Outside> {
        // SAFETY: 两个描述符都是刚交回来的，各归一个。
        let (all, clock) = unsafe {
            let all = libc::epoll_create1(libc::EPOLL_CLOEXEC);
            let all = (all >= 0).then(|| OwnedFd::from_raw_fd(all))?;
            let clock = libc::timerfd_create(libc::CLOCK_MONOTONIC, libc::TFD_NONBLOCK | libc::TFD_CLOEXEC);
            (all, (clock >= 0).then(|| OwnedFd::from_raw_fd(clock))?)
        };
        let out = Outside { all, clock, fds: Vec::new(), at: 0 };
        out.put(out.clock.as_raw_fd(), libc::EPOLLIN as u32).then_some(out)
    }

    /// 改 `fd` 等什么，还没有的放进去。交回成了没有。
    fn put(&self, fd: RawFd, events: u32) -> bool {
        let mut e = libc::epoll_event { events, u64: 0 };
        // SAFETY: e 是合法的入参。先当成已经有的改：关掉以后又开出来同一个编号的，内核已经替它拿掉了，那就重新放。
        unsafe { [libc::EPOLL_CTL_MOD, libc::EPOLL_CTL_ADD].into_iter().any(|how| libc::epoll_ctl(self.all.as_raw_fd(), how, fd, &mut e) == 0) }
    }

    /// 换成 `lp` 现在等的。每次动过循环以后叫。
    pub fn follow(&mut self, lp: &Loop) {
        for &fd in self.fds.iter().filter(|&&fd| lp.fds.iter().all(|p| p.fd != fd)) {
            // SAFETY: 已经关掉的只是报错。
            unsafe { libc::epoll_ctl(self.all.as_raw_fd(), libc::EPOLL_CTL_DEL, fd, core::ptr::null_mut()) };
        }
        self.fds.clear();
        let mut at = lp.timers.iter().map(|t| t.0).min().unwrap_or(0);
        for p in lp.fds.iter().filter(|p| p.fd >= 0) {
            // 读、写的那两位，`poll` 和 epoll 是同一个数。放不进去的（普通文件，内核没有内存了）当作随时有事：叫一次就知道。
            if self.put(p.fd, p.events as u32) {
                self.fds.push(p.fd);
            } else {
                at = 1;
            }
        }
        if at != core::mem::replace(&mut self.at, at) {
            // SAFETY: when 清零后填了到点的时刻，全是 0 的是不定时；早就过了的马上到。
            unsafe {
                let mut when: libc::itimerspec = core::mem::zeroed();
                when.it_value.tv_sec = (at / 1000) as _;
                when.it_value.tv_nsec = (at % 1000 * 1_000_000) as _;
                libc::timerfd_settime(self.clock.as_raw_fd(), libc::TFD_TIMER_ABSTIME, &when, core::ptr::null_mut());
            }
        }
    }

    pub fn fd(&self) -> RawFd {
        self.all.as_raw_fd()
    }
}

/// 同上，用 `kqueue`，定时器也在里面。
#[cfg(target_os = "macos")]
pub struct Outside {
    all: OwnedFd,
    /// 已经放进去的几个。
    fds: Vec<RawFd>,
}

#[cfg(target_os = "macos")]
impl Outside {
    pub fn new() -> Option<Outside> {
        Some(Outside { all: libc::queue(&[])?, fds: Vec::new() })
    }

    pub fn follow(&mut self, lp: &Loop) {
        // 都拿掉再放：到过的不会自己变回没有到。
        let each = |fd: RawFd, how| [libc::EVFILT_READ, libc::EVFILT_WRITE].map(|filter| libc::event(fd as usize, filter, how, 0, 0));
        let mut all: Vec<libc::kevent> = self.fds.drain(..).flat_map(|fd| each(fd, libc::EV_DELETE)).collect();
        all.push(libc::event(1, libc::EVFILT_TIMER, libc::EV_DELETE, 0, 0));
        libc::change(&self.all, &mut all);
        let mut at = lp.timers.iter().map(|t| t.0).min();
        for p in lp.fds.iter().filter(|p| p.fd >= 0) {
            let mut all: Vec<libc::kevent> = each(p.fd, libc::EV_ADD).into_iter().zip([libc::POLLIN, libc::POLLOUT]).filter(|(_, e)| p.events & e != 0).map(|x| x.0).collect();
            // 放不进去的（空设备）当作随时有事：叫一次就知道。
            if !libc::change(&self.all, &mut all) {
                at = Some(0);
            }
            self.fds.push(p.fd);
        }
        if let Some(at) = at {
            let ns = at.saturating_sub(mono_ms()).saturating_mul(1_000_000).min(isize::MAX as u64) as isize;
            libc::change(&self.all, &mut [libc::event(1, libc::EVFILT_TIMER, libc::EV_ADD | libc::EV_ONESHOT, libc::NOTE_NSECONDS, ns)]);
        }
    }

    pub fn fd(&self) -> RawFd {
        self.all.as_raw_fd()
    }
}

/// 把 fd 设成非阻塞。
pub fn nonblock(fd: RawFd) {
    // SAFETY: fcntl 只动这个 fd 的状态位。
    unsafe {
        let fl = libc::fcntl(fd, libc::F_GETFL);
        libc::fcntl(fd, libc::F_SETFL, fl | libc::O_NONBLOCK);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{door, sys};
    use super::*;

    /// 交出去的连接还在路上，自己的一份已经关了，别处又关了一对不相干的：收到的照样能用。那边收下以后，这边不再留着；
    /// 要的人先走了的、那边没了的，也不留。
    #[test]
    fn a_connection_on_its_way_outlives_whatever_else_is_closed() {
        let two = || { let (a, b) = door::pair(); (a.unwrap(), b.unwrap()) };
        let (raw, mut buf, mut lp) = (|p: &sys::Pipe| p.as_raw_fd(), [0; 64], Loop::new());
        let (here, there) = two();
        let give = |lp: &mut Loop| {
            let (near, far) = two();
            assert!(door::pass(raw(&here), &mut *b"x\n".to_owned().as_mut_slice(), raw(&far)));
            lp.lend(Some(raw(&here)), Some(raw(&far)));
            drop(far);
            near
        };
        // 读到的，断开了的是空的；读不到不一直等。
        let read = |p: &sys::Pipe| {
            let mut buf = [0; 64];
            assert!(sys::ready(raw(p), false, 10_000) > 0, "一直没有动静");
            let n = sys::read(raw(p), &mut buf).max(0) as usize;
            buf[..n].to_vec()
        };
        // 对面的动静当场就在，至多等 20 毫秒。
        let turn = |lp: &mut Loop| {
            let mut none = Vec::new();
            lp.timer(20, 1);
            while lp.armed(1) {
                lp.wait(&mut none);
            }
            assert!(none.iter().all(|e| e.token == 1), "留着的那几条不当成事件交出去");
        };
        for wait in [0, 1, 1, 1, 20] {
            let near = give(&mut lp);
            drop(two());
            std::thread::sleep(std::time::Duration::from_millis(wait));
            let got = door::receive(raw(&there), &mut buf).1.unwrap();
            sys::send(raw(&near), b"hello");
            assert_eq!(read(&got), b"hello", "在路上等了 {wait} 毫秒");
            turn(&mut lp);
            drop(got);
            assert_eq!(read(&near), b"", "只有那边拿着另一头");
        }
        // 三条都没有收，中间那条的人先走了：收下一条放一条，先后不乱。
        let mut near = [0; 3].map(|_| Some(give(&mut lp)));
        near[1] = None;
        turn(&mut lp);
        #[cfg(target_os = "macos")]
        assert_eq!(lp.lent.kept.iter().map(Option::is_some).collect::<Vec<_>>(), [true, false, true]);
        for left in (0..3).rev() {
            drop(door::receive(raw(&there), &mut buf).1.unwrap());
            turn(&mut lp);
            assert_eq!(lp.fds.len(), cfg!(target_os = "macos") as usize * (1 + left.min(1)));
        }
        // 一直不收：排满了就交不成，换一个的时候都放手；那边没了的也是。
        let full = (0..10_000).find(|_| {
            let far = two().1;
            let ok = door::pass(raw(&here), &mut [b'x'; 100], raw(&far));
            lp.lend(Some(raw(&here)), ok.then_some(raw(&far)));
            !ok
        });
        println!("排满以前交了 {full:?} 条");
        assert!(full.is_some_and(|n| n > 0));
        lp.lend(None, None);
        assert!(lp.fds.is_empty());
        let (here, there) = two();
        let (near, far) = two();
        assert!(door::pass(raw(&here), &mut [1], raw(&far)));
        lp.lend(Some(raw(&here)), Some(raw(&far)));
        drop((far, there));
        turn(&mut lp);
        assert!(lp.fds.is_empty());
        assert_eq!(read(&near), b"");
    }

    /// 要停下的信号先到，后面才写的比管道里剩下的地方多：没有第二个信号来叫醒它了，所以不能停在 `write` 里。
    #[test]
    fn nothing_is_left_waiting_in_a_write_after_the_signal() {
        let mut p = [0; 2];
        assert_eq!(unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        // 停在里面的，十秒以后读的一头关掉，它才出得来，错误号不一样。
        let (done, wait) = std::sync::mpsc::channel::<()>();
        let r = unsafe { OwnedFd::from_raw_fd(p[0]) };
        let late = std::thread::spawn(move || {
            let _ = wait.recv_timeout(std::time::Duration::from_secs(10));
            drop(r);
        });
        assert_eq!(sys::write_all(p[1], &[b'x'; 1000]), 0);
        STOP.store(libc::SIGTERM, Ordering::Relaxed);
        let why = sys::write_all(p[1], &vec![b'x'; 2 << 20]); // 一根管道默认是 16 页，一页最大 64 kB
        STOP.store(0, Ordering::Relaxed);
        drop(done);
        late.join().unwrap();
        sys::close(p[1]);
        assert_eq!(why, libc::EAGAIN);
    }

    /// 两个写的一方共用一根设成不等的管道：刚说能写，就被另一个占满了，接着等，谁的都一字不少。
    #[test]
    fn two_writers_sharing_a_pipe_that_does_not_wait_lose_nothing() {
        let mut p = [0; 2];
        assert_eq!(unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        assert_eq!(unsafe { libc::fcntl(p[1], libc::F_SETFL, libc::O_NONBLOCK) }, 0);
        let w = std::sync::Arc::new(unsafe { OwnedFd::from_raw_fd(p[1]) });
        let writers = [w.clone(), w].map(|w| std::thread::spawn(move || sys::write_all(w.as_raw_fd(), &[b'x'; 1 << 20])));
        let (mut got, mut buf) = (0, [0; 4096]);
        while let n @ 1.. = sys::read(p[0], &mut buf) {
            got += n as usize;
        }
        assert_eq!((writers.map(|w| w.join().unwrap()), got), ([0, 0], 2 << 20));
        sys::close(p[0]);
    }

    /// 合成一个的描述符跟着循环走：不再等的（还开着、有东西可读），不再让它可读；到了点的、放不进 epoll 的普通文件，让它可读。
    #[test]
    fn the_one_for_somebody_elses_poll_follows_the_loop() {
        let (mut lp, mut out, mut p) = (Loop::new(), Outside::new().unwrap(), [0; 2]);
        assert_eq!(unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        assert_eq!(sys::write_all(p[1], b"x"), 0);
        let file = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
        let mut now = |lp: &Loop, ms| {
            out.follow(lp);
            sys::ready(out.fd(), false, ms) == 1
        };
        assert!(!now(&lp, 0));
        lp.set(p[0], 7, READ);
        assert!(now(&lp, 0));
        lp.del(p[0]);
        assert!(!now(&lp, 0));
        lp.timer(5, 9);
        assert!(now(&lp, 10_000));
        lp.timer_del(9);
        assert!(!now(&lp, 0));
        lp.set(file.as_raw_fd(), 8, READ);
        assert!(now(&lp, 1000));
        lp.del(file.as_raw_fd());
        assert!(!now(&lp, 0));
        p.into_iter().for_each(sys::close);
    }

    #[test]
    fn pipe_timer_and_removal() {
        let mut lp = Loop::new();
        let mut p = [0; 2];
        assert_eq!(unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        lp.set(p[0], 7, READ);
        lp.timer(30, 99);
        let mut out = Vec::new();
        lp.wait(&mut out);
        assert_eq!(out.len(), 1);
        assert!(out[0].token == 99);
        out.clear();
        unsafe { libc::write(p[1], b"x".as_ptr().cast(), 1) };
        lp.wait(&mut out);
        assert!(out.len() == 1 && out[0].token == 7);
        // 定时器被替换、被删
        lp.timer(10_000, 5);
        lp.timer(10, 5);
        lp.del(p[0]);
        out.clear();
        lp.wait(&mut out);
        assert!(out.len() == 1 && out[0].token == 5);
        lp.timer(5, 6);
        lp.timer_del(6);
        assert!(lp.timers.is_empty());
        unsafe {
            libc::close(p[0]);
            libc::close(p[1]);
        }
    }

    #[test]
    fn a_timer_that_counts_sleep_comes_once_and_leaves_nothing_open() {
        let mut lp = Loop::new();
        let mut out = Vec::new();
        let mut next = |lp: &mut Loop| {
            out.clear();
            lp.wait(&mut out);
            out.iter().map(|e| e.token).collect::<Vec<_>>()
        };
        // 到了才来，来过就没了；0 毫秒的当场来。
        let at = mono_ms() + 200;
        lp.timer_boot(200, 8);
        lp.timer_boot(0, 9);
        assert_eq!(next(&mut lp), [9]);
        assert!(mono_ms() < at && lp.armed(8) && !lp.armed(9));
        assert_eq!(next(&mut lp), [8]);
        assert!(mono_ms() >= at && !lp.armed(8));
        // 同一个 token 只留一个，不管是哪一种；改时间、拿掉都照同一个 token。
        lp.timer_boot(1, 8);
        lp.timer_boot(u64::MAX, 8);
        lp.timer(20, 7);
        assert_eq!(next(&mut lp), [7]);
        lp.timer(10, 8);
        assert_eq!((next(&mut lp), lp.clocks.len(), lp.fds.len()), (vec![8], 0, 0));
        lp.timer(0, 8);
        lp.timer_boot(u64::MAX, 8);
        assert!(lp.timers.is_empty() && lp.armed(8));
        lp.timer_del(8);
        assert!(!lp.armed(8) && lp.clocks.is_empty() && lp.fds.is_empty() && lp.tokens.is_empty());
    }

    #[test]
    fn the_signal_handler_leaves_errno_as_it_found_it() {
        // 信号可能落在一次系统调用和读它的错误号之间：处理函数里的 write 失败了（管道满）也不许改掉错误号。
        let mut p = [0; 2];
        // SAFETY: p 是两个元素的数组。
        assert_eq!(unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) }, 0);
        let fill = [0u8; 4096];
        // SAFETY: fill 是 4096 字节的数组。
        while unsafe { libc::write(p[1], fill.as_ptr().cast(), fill.len()) } > 0 {}
        for (fd, why) in [(p[1], "管道满了"), (-1, "没有管道")] {
            // SAFETY: 只写这个线程自己的错误号。
            unsafe { *super::super::fsx::errno_at() = libc::ENOENT };
            notify(fd, libc::SIGCHLD);
            assert_eq!(crate::base::fsx::errno(), libc::ENOENT, "{why}");
        }
        // SAFETY: 两个 fd 都是这里开的。
        unsafe {
            libc::close(p[0]);
            libc::close(p[1]);
        }
    }
}
