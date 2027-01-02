//! 系统调用的薄包装（base 层）：fd 的读写、TCP 套接字、接着管道的子进程，和上面几层要认的错误号、信号号。
//! 上面几层的平台相关调用都经这里；以后加别的平台，在 base 里另写一份同名的函数。

use crate::base::split::lean;
use std::ffi::{CStr, CString};
use std::net::SocketAddr;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::sync::{Arc, Mutex};
use std::sync::atomic::Ordering::Relaxed;

use super::split::boot;
#[cfg(target_os = "macos")]
use super::mac as libc;
use super::{ev, fsx, guard};

pub type Fd = RawFd;
/// 管道的一头；丢掉时关。
pub type Pipe = OwnedFd;

pub const STDIN: Fd = 0;
pub const STDOUT: Fd = 1;
pub const STDERR: Fd = 2;

pub const EAGAIN: i32 = libc::EAGAIN;
pub const EEXIST: i32 = libc::EEXIST;
pub const ECONNREFUSED: i32 = libc::ECONNREFUSED;
pub const EINTR: i32 = libc::EINTR;
pub const EIO: i32 = libc::EIO;
pub const ENOSYS: i32 = libc::ENOSYS;
pub const EPERM: i32 = libc::EPERM;
pub const EPIPE: i32 = libc::EPIPE;
pub const EPROTO: i32 = libc::EPROTO;
pub const ECONNRESET: i32 = libc::ECONNRESET;

/// 系统的 `sh` 在哪。Android 10 以前没有 `/bin`。
pub const SH: &CStr = if cfg!(target_os = "android") { c"/system/bin/sh" } else { c"/bin/sh" };

pub const SIGCHLD: i32 = libc::SIGCHLD;
pub const SIGHUP: i32 = libc::SIGHUP;
pub const SIGINT: i32 = libc::SIGINT;
pub const SIGTERM: i32 = libc::SIGTERM;
pub const SIGALRM: i32 = libc::SIGALRM;

/// 下面三个照系统调用的原样交回：负数是出错，错误号看 [`fsx::errno`]。
pub fn read(fd: Fd, buf: &mut [u8]) -> isize {
    // SAFETY: buf 的长度如实给出。
    unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) }
}

pub fn recv(fd: Fd, buf: &mut [u8]) -> isize {
    // SAFETY: buf 的长度如实给出。
    unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), 0) }
}

/// 这个 fd（管道、终端）里现在有多少字节等着读。
pub fn readable(fd: Fd) -> usize {
    let mut n: libc::c_int = 0;
    // SAFETY: n 是合法的出参。
    unsafe { libc::ioctl(fd, libc::FIONREAD, &mut n) };
    n.max(0) as usize
}

/// 对方关了连接时不要 SIGPIPE。
pub fn send(fd: Fd, bytes: &[u8]) -> isize {
    // SAFETY: bytes 是合法的切片。
    let n = unsafe { libc::send(fd, bytes.as_ptr().cast(), bytes.len(), libc::MSG_NOSIGNAL) };
    #[cfg(target_os = "macos")]
    if n < 0 {
        return unsent(fd);
    }
    n
}

/// macOS 上还在连的、连不上的，`send` 只说没有连着、对面不收了：还在连的换成 Linux 那样等一等，连不上的换成真的原因。
#[cfg(target_os = "macos")]
#[cold]
fn unsent(fd: Fd) -> isize {
    let (said, mut why, mut len) = (fsx::errno(), 0, 4);
    // SAFETY: `why` 是四个字节，长度如实给出。
    unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_ERROR, (&raw mut why).cast(), &mut len) };
    fsx::fail(match said {
        libc::ENOTCONN | EPIPE if why != 0 => why,
        libc::ENOTCONN => EAGAIN,
        _ => said,
    })
}

/// 等到 fd 能读（`write` 的是能写），至多 `ms` 毫秒，负数是一直等。交回 0 是没有等到。
pub fn ready(fd: Fd, write: bool, ms: i32) -> i32 {
    let events = if write { libc::POLLOUT } else { libc::POLLIN };
    let mut p = libc::pollfd { fd, events, revents: 0 };
    // SAFETY: p 是一个合法的 pollfd。
    unsafe { libc::poll(&mut p, 1, ms) }
}

/// 全部写出去（标准输出、标准错误）；写成了交回 0，不然是错误号。读的一方不读就等着；收到了要停下的信号，至多再等它一秒，
/// 交回 `EAGAIN`。
#[cold]
#[inline(never)]
pub fn write_all(fd: Fd, mut bytes: &[u8]) -> i32 {
    while !bytes.is_empty() {
        let mut n = ready(fd, true, 1000) as isize;
        if n == 0 {
            if ev::stopping() != 0 {
                return EAGAIN;
            }
            continue;
        }
        if n > 0 {
            // 能写的管道至少放得下这么多：不会停在里面。
            // SAFETY: bytes 是合法的切片，长度不超过它。
            n = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len().min(libc::PIPE_BUF)) };
        }
        if n < 0 && !matches!(fsx::errno(), EINTR | EAGAIN) {
            return fsx::errno();
        }
        bytes = &bytes[n.max(0) as usize..];
    }
    0
}

/// 等终端把写给它的都读走；收到了要停下的信号，至多再等它一秒，还没有读走的丢掉。`wait` 是 false 的不等，直接丢掉。`fd` 不是终端的什么都不做。
///
/// macOS 的伪终端才要：直接由终端起的进程退出以后，没有读走的可能就没有了（xnu `bsd/kern/tty_dev.c` 的 `ptsclose`），所以先等。终端卡住了又不能
/// 等：`tcsetattr` 的 `TCSADRAIN`、`TCSAFLUSH`（`bsd/kern/tty.c`，`TIOCSETAW` 里叫 `ttywait`）和退出本身（`bsd/kern/kern_exit.c`，也叫它）都要等到读完，
/// 没有时限，所以丢掉。Linux 的伪终端没有读走的留着，哪一处都不等。
#[cfg(target_os = "macos")]
#[cold]
pub fn heard(fd: Fd, wait: bool) {
    let mut late = if wait { 0 } else { 1000 };
    while late < 1000 {
        let mut left: libc::c_int = 0;
        // SAFETY: 只问还有几个字节，出参是合法的。
        if unsafe { libc::ioctl(fd, libc::TIOCOUTQ, &mut left) } != 0 || left == 0 {
            return;
        }
        std::thread::sleep(core::time::Duration::from_millis(5));
        late += 5 * (ev::stopping() != 0) as u32;
    }
    // SAFETY: 只丢掉写了没有读走的。
    unsafe { libc::tcflush(fd, libc::TCOFLUSH) };
}

/// 往 `to` 写 `bytes` 的开头一截，同时看着 `from`（负数是不看）：对面可能正等着我们读它的，才读我们的。至多等 `ms` 毫秒。交回写了多少字节（负数是写不
/// 出去了），`from` 是不是能读了。
#[lean]
pub fn pour(to: Fd, bytes: &[u8], from: Fd, ms: i32) -> (isize, bool) {
    let mut p = [(to, libc::POLLOUT), (from, libc::POLLIN)].map(#[cold] |(fd, events)| libc::pollfd { fd, events, revents: 0 });
    // SAFETY: p 是两个合法的 pollfd；bytes 是合法的切片，长度不超过它。能写的管道至少放得下 `PIPE_BUF`，不会停在里面。
    let mut n = unsafe {
        let n = libc::poll(p.as_mut_ptr(), 2, ms) as isize;
        if n > 0 && p[0].revents != 0 { libc::write(to, bytes.as_ptr().cast(), bytes.len().min(libc::PIPE_BUF)) } else { n.min(0) }
    };
    if n < 0 && matches!(fsx::errno(), EINTR | EAGAIN) {
        n = 0;
    }
    (n, p[1].revents != 0)
}

/// 起它的程序让它不理这种信号（`nohup`）。
pub fn ignored(n: i32) -> bool {
    // SAFETY: 只问，不改；old 是合法的出参。
    unsafe {
        let mut old: libc::sigaction = core::mem::zeroed();
        libc::sigaction(n, core::ptr::null(), &mut old);
        old.sa_sigaction == libc::SIG_IGN
    }
}

/// 过 `s` 秒来一次 `SIGALRM`。
pub fn alarm(s: u32) {
    // SAFETY: 只定一个时刻。
    unsafe { libc::alarm(s) };
}

/// 本程序是谁起的：把那些进程的名字从近到远交给 `f`，到它交回 false 为止。别的系统上一个都不交。
#[cfg(not(target_os = "macos"))]
#[lean]
#[allow(dead_code)] // 只有配置程序用
pub fn above(f: &mut dyn FnMut(&str) -> bool) {
    let stat = |pid| {
        let mut path = String::from("/proc/");
        super::fmt::num(pid, &mut path);
        std::fs::read_to_string(path + "/stat")
    };
    let mut pid = std::os::unix::process::parent_id() as u64;
    // `1234 (zsh) S 1 …`：名字里什么字都可能有，最后一个括号后面第二格是它的上一层。
    while let Ok(stat) = stat(pid)
        && let Some((name, rest)) = stat.split_once('(').and_then(|x| x.1.rsplit_once(')'))
        && f(name)
        && let Some(up) = rest.split(' ').nth(2).and_then(super::fmt::parse_u64)
    {
        pid = up;
    }
}

#[cfg(target_os = "macos")]
#[lean]
#[allow(dead_code)]
pub fn above(f: &mut dyn FnMut(&str) -> bool) {
    let mut pid = std::os::unix::process::parent_id() as i32;
    // 头一个进程的上一层是 0 号，问得到它，可是它不是谁起的。
    while pid > 0
        && let Some(one) = libc::about(pid)
        && f(&libc::name(&one))
    {
        pid = one.pbsi_ppid as i32;
    }
}

/// 换成 `prog` 去运行，参数接着写；换不成才回来，交回错误号。SIGPIPE 在本程序里是忽略的，换过去的照常（同 [`spawn`]）。
#[lean]
pub fn become_program(prog: &CStr, args: &[CString]) -> i32 {
    let argv: Vec<*const libc::c_char> = core::iter::once(prog).chain(args.iter().map(|a| &**a)).map(CStr::as_ptr).chain([core::ptr::null()]).collect();
    // SAFETY: 各个串在调用期间都活着，表以空指针收尾。
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
        libc::execv(prog.as_ptr(), argv.as_ptr());
    }
    fsx::errno()
}

/// 这个 fd 接着终端。
pub fn tty(fd: Fd) -> bool {
    // SAFETY: isatty 只看 fd 的种类。
    unsafe { libc::isatty(fd) == 1 }
}

/// 程序崩了的信号：最小构建（`-Cpanic=immediate-abort`）里 panic 是 SIGILL，不走 panic 钩子；平常的发布版是
/// SIGABRT（钩子之后 abort）；越界读写是 SIGSEGV、SIGBUS；还有 SIGFPE、SIGTRAP、SIGSYS。最后的 SIGQUIT 是别人发来的，不算崩溃。
pub const CRASHES: [libc::c_int; 8] = [libc::SIGILL, libc::SIGABRT, libc::SIGSEGV, libc::SIGBUS, libc::SIGFPE, libc::SIGTRAP, libc::SIGSYS, libc::SIGQUIT];
/// 前几种是自己崩的。
pub const OWN: usize = CRASHES.len() - 1;

/// 只用一小会儿、有几 kB 的缓冲先要这么多：分配器为它向系统单独要一块（musl、glibc 都照这个数分），放掉时整块还回去；没有写过的页不占内存。照用
/// 多少要的，和留得久的小块排在同几页上，放掉以后这几页还占着。
pub const ALONE: usize = 128 << 10;

/// 起一个线程跑 `f(arg)`，栈 `stack` 个字节；起成了没有。没人等它，退了就都还掉。它屏蔽全部信号：信号都由主线程的处理函数接。只有它自己崩溃的
/// 不屏蔽（SIGQUIT 是别人发来的，照旧）：屏蔽了的，系统不叫处理函数，直接结束进程，终端就还不回去。
pub fn thread(f: extern "C" fn(*mut libc::c_void) -> *mut libc::c_void, arg: *mut libc::c_void, stack: usize) -> bool {
    // SAFETY: 几个结构先初始化再用；新线程照起它这一刻的屏蔽来，起完换回原来的。`arg` 是什么由 `f` 和调用方说定。
    unsafe {
        let mut attr: libc::pthread_attr_t = core::mem::zeroed();
        let (mut all, mut was): (libc::sigset_t, libc::sigset_t) = (core::mem::zeroed(), core::mem::zeroed());
        let mut id = core::mem::zeroed();
        libc::pthread_attr_init(&mut attr);
        libc::pthread_attr_setstacksize(&mut attr, stack);
        libc::pthread_attr_setdetachstate(&mut attr, libc::PTHREAD_CREATE_DETACHED);
        libc::sigfillset(&mut all);
        CRASHES[..OWN].iter().for_each(|&s| _ = libc::sigdelset(&mut all, s));
        libc::pthread_sigmask(libc::SIG_SETMASK, &all, &mut was);
        let rc = libc::pthread_create(&mut id, &attr, f, arg);
        libc::pthread_sigmask(libc::SIG_SETMASK, &was, core::ptr::null_mut());
        libc::pthread_attr_destroy(&mut attr);
        rc == 0
    }
}

/// 备着给处理崩溃的函数用的那一块有多大。macOS 不收更小的。
pub const SPARE: usize = if cfg!(target_os = "macos") { libc::MINSIGSTKSZ } else { 16 << 10 };

/// 这条线程的栈用完的时候，处理崩溃的函数在 `at` 那一块上跑：最小构建里标准库不备，没有它就跑不起来，终端也就还不回去。平常没有人碰，不占内存。
/// `at` 要一直都在，一条线程一块，放在 `.bss.spare`（最后面，见 tools/apart.py），不把别的变量隔到下一页去。
pub fn spare(at: *mut [u8; SPARE]) {
    // SAFETY: `at` 是调用方说定的；映射来的那一块不还。
    unsafe {
        // macOS 的链接器不照段名排，那一块夹在变量中间，后面的就多占一页（16 kB），所以另外映射。
        #[cfg(target_os = "macos")]
        let at = {
            let _ = at;
            let at = libc::mmap(core::ptr::null_mut(), SPARE, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON, -1, 0);
            if at == libc::MAP_FAILED {
                return;
            }
            at
        };
        let spare = libc::stack_t { ss_sp: at.cast(), ss_flags: 0, ss_size: SPARE };
        // 直接叫系统：libc 的那一层另占平常的一段 110 字节。
        #[cfg(not(target_os = "macos"))]
        libc::syscall(libc::SYS_sigaltstack, &raw const spare, 0);
        #[cfg(target_os = "macos")]
        libc::sigaltstack(&spare, core::ptr::null_mut());
    }
}

/// 在一个短命的线程上跑 `f`，栈 `stack` 个字节，跑完都还掉；起不了线程的就地跑。
pub fn aside<F: FnOnce() + Send + 'static>(stack: usize, f: F) {
    extern "C" fn run<F: FnOnce()>(f: *mut libc::c_void) -> *mut libc::c_void {
        // SAFETY: 下面交来的那一份，只收这一次。
        let f = unsafe { Box::from_raw(f.cast::<F>()) };
        f();
        core::ptr::null_mut()
    }
    let f = Box::into_raw(Box::new(f)).cast();
    if !thread(run::<F>, f, stack) {
        run::<F>(f);
    }
}

/// 关一个自己开的 fd（只关一次）。
pub fn close(fd: Fd) {
    // SAFETY: 调用方保证 fd 是它自己的。
    unsafe { libc::close(fd) };
}

/// 填满随机数（系统的）；填不出来的交回假。Linux 3.17 以前没有这个调用，读 `/dev/urandom`，和标准库一样。
/// 直接叫系统，不叫 `libc::getrandom`：标准库也引用这个名字，写的是「没有就算了」（弱引用），整个程序一起优化时两处并成一处，那边的说法可能算数，
/// 静态的 musl 里它就没有被链进来，地址是 0。
#[cfg(not(target_os = "macos"))]
#[cfg_attr(not(feature = "tls"), allow(dead_code))]
#[lean]
pub fn random(buf: &mut [u8]) -> bool {
    let mut at = 0;
    while at < buf.len() {
        // SAFETY: 写的是 buf 里还没填的那一截，长度如实给出。
        let n = unsafe { libc::syscall(libc::SYS_getrandom, buf[at..].as_mut_ptr(), buf.len() - at, 0) };
        if n < 0 && fsx::errno() != EINTR {
            return std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, buf)).is_ok();
        }
        at += n.max(0) as usize;
    }
    true
}

#[cfg(target_os = "macos")]
#[cfg_attr(not(feature = "tls"), allow(dead_code))]
#[lean]
pub fn random(buf: &mut [u8]) -> bool {
    #[cfg(test)]
    if BLIND.get() {
        return false;
    }
    // SAFETY: 长度如实给出；系统一次至多给 256 个字节。
    buf.chunks_mut(256).all(|part| unsafe { libc::getentropy(part.as_mut_ptr().cast(), part.len()) } == 0)
}

/// `libc` 没有写 Android 的这一个：内核的 `struct tcp_info` 开头到要的那一格为止。
#[cfg(target_os = "android")]
#[allow(non_camel_case_types)]
#[repr(C)]
struct tcp_info {
    _head: [u64; 15],
    tcpi_bytes_acked: u64,
}
#[cfg(not(any(target_os = "android", target_os = "macos")))]
use libc::tcp_info;

/// 对面的系统确认收到过这条 TCP 连接的多少字节，从连上算起；Linux 4.1 以前说不出来，是 `None`。连接断了以后照样问得到。
///
/// macOS 说得出的是发过多少、手里还有多少没有确认，相减就是。重发过的多算一遍，手里有还没有发出去的就少算，见 [`unmoved`]。
#[cfg(target_os = "macos")]
pub fn acked(fd: Fd) -> Option<u64> {
    // SAFETY: info 清零后由内核填，长度如实给出。
    unsafe {
        let mut info: libc::tcp_connection_info = core::mem::zeroed();
        let mut len = core::mem::size_of_val(&info) as libc::socklen_t;
        let rc = libc::getsockopt(fd, libc::IPPROTO_TCP, libc::TCP_CONNECTION_INFO, (&raw mut info).cast(), &mut len);
        (rc == 0 && len as usize >= core::mem::offset_of!(libc::tcp_connection_info, tcpi_txbytes) + 8).then(|| info.tcpi_txbytes.wrapping_sub(info.tcpi_snd_sbbytes as u64))
    }
}
#[cfg(not(target_os = "macos"))]
pub fn acked(fd: Fd) -> Option<u64> {
    // SAFETY: info 清零后由内核填，长度如实给出；内核旧的填得短，填没填到要的那一格看它交回的长度。
    unsafe {
        let mut info: tcp_info = core::mem::zeroed();
        let mut len = core::mem::size_of_val(&info) as libc::socklen_t;
        let rc = libc::getsockopt(fd, libc::IPPROTO_TCP, libc::TCP_INFO, (&raw mut info).cast(), &mut len);
        (rc == 0 && len as usize >= core::mem::offset_of!(tcp_info, tcpi_bytes_acked) + 8).then_some(info.tcpi_bytes_acked)
    }
}

/// 对面确认收到的没有比 `was`（那时的 [`acked`]）多；说不准的是假。
#[cfg(not(target_os = "macos"))]
#[inline(always)]
pub fn unmoved(fd: Fd, was: Option<u64>) -> bool {
    was.is_some() && was == acked(fd)
}
/// 同上。算出来还比那时少的，是手里有没发出去的：对面收得不全，也算。
#[cfg(target_os = "macos")]
pub fn unmoved(fd: Fd, was: Option<u64>) -> bool {
    was.is_some() && acked(fd).is_some_and(|now| now as i64 <= was.unwrap_or(0) as i64)
}

/// 这条连接在本机这一头的地址还是这台电脑的。换了网络就不是了：发出去的到不了对面，也不会报错。拿这个地址绑一下就知道。
pub fn at_home(fd: Fd) -> bool {
    // SAFETY: sa 装得下哪一种地址，长度由内核填；IPv4、IPv6 的端口在同一个位置，写 0 是让系统随便挑一个；探路的描述符当场关掉。
    unsafe {
        let mut sa: libc::sockaddr_storage = core::mem::zeroed();
        let mut len = core::mem::size_of_val(&sa) as libc::socklen_t;
        libc::getsockname(fd, (&raw mut sa).cast(), &mut len);
        (*(&raw mut sa).cast::<libc::sockaddr_in>()).sin_port = 0;
        let probe = libc::socket(sa.ss_family as i32, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0);
        let ok = libc::bind(probe, (&raw const sa).cast(), len) == 0;
        libc::close(probe);
        ok
    }
}

/// 开一个非阻塞的 TCP 套接字并开始连接（连没连上，等它可写以后发一点看）。出错交回错误号。
pub fn tcp_connect(addr: &SocketAddr) -> Result<Fd, i32> {
    let family = if addr.is_ipv4() { libc::AF_INET } else { libc::AF_INET6 };
    // SAFETY: 普通的 socket 调用。
    let fd = unsafe { libc::socket(family, libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(fsx::errno());
    }
    // SAFETY: 地址结构照各自的类型填好，长度如实给出。
    let rc = unsafe {
        match addr {
            SocketAddr::V4(a) => {
                let mut sa: libc::sockaddr_in = core::mem::zeroed();
                sa.sin_family = libc::AF_INET as libc::sa_family_t;
                sa.sin_port = a.port().to_be();
                sa.sin_addr.s_addr = u32::from_ne_bytes(a.ip().octets());
                libc::connect(fd, (&sa as *const libc::sockaddr_in).cast(), core::mem::size_of_val(&sa) as libc::socklen_t)
            }
            SocketAddr::V6(a) => {
                let mut sa: libc::sockaddr_in6 = core::mem::zeroed();
                sa.sin6_family = libc::AF_INET6 as libc::sa_family_t;
                sa.sin6_port = a.port().to_be();
                sa.sin6_addr.s6_addr = a.ip().octets();
                sa.sin6_scope_id = a.scope_id();
                libc::connect(fd, (&sa as *const libc::sockaddr_in6).cast(), core::mem::size_of_val(&sa) as libc::socklen_t)
            }
        }
    };
    let errno = fsx::errno();
    if rc != 0 && errno != libc::EINPROGRESS {
        close(fd);
        return Err(errno);
    }
    // 小段数据不等上一段的确认。连接真断了（对方没了、网线拔了）由内核的保活探测发现：安静 60 秒以后每 10 秒探
    // 一次，连着 6 次没有回音就当断了，读的一方读到错误。程序自己不照「安静了多久」判错。
    let opts = [(libc::IPPROTO_TCP, libc::TCP_NODELAY, 1), (libc::SOL_SOCKET, libc::SO_KEEPALIVE, 1), (libc::IPPROTO_TCP, libc::TCP_KEEPIDLE, 60), (libc::IPPROTO_TCP, libc::TCP_KEEPINTVL, 10), (libc::IPPROTO_TCP, libc::TCP_KEEPCNT, 6)];
    for (level, name, value) in opts {
        let value: libc::c_int = value;
        // SAFETY: value 是合法的入参。
        unsafe { libc::setsockopt(fd, level, name, (&value as *const libc::c_int).cast(), 4) };
    }
    Ok(fd)
}

/// 把 `new` 挪到 `fd` 这个编号上，原来的关掉：等着这个编号的（事件循环里登记的）不用改。
pub fn renew(fd: Fd, new: Fd) {
    #[cfg(target_os = "android")]
    unsafe extern "C" {
        /// `libc` 没有写 Android 的这一个。
        fn dup3(old: Fd, new: Fd, flags: libc::c_int) -> Fd;
    }
    #[cfg(not(target_os = "android"))]
    use libc::dup3;
    // SAFETY: 两个 fd 都是调用方自己的；两个都是开着的，dup3 不会不成。
    unsafe { dup3(new, fd, libc::O_CLOEXEC) };
    close(new);
}

unsafe extern "C" {
    /// 本进程的环境：以空指针收尾的一张表，各项是 `名字=值`。只有 [`super::door::take_over`] 换过它。
    pub static mut environ: *const *const libc::c_char;
}

/// 杀了、丢掉的时候还没死透的子进程，和不再管的（[`Child::loose`]），等着 [`reap`]。报错退出要说的记成负的。
static LEFT: Mutex<Vec<libc::pid_t>> = Mutex::new(Vec::new());

/// 来了 `SIGCHLD` 就叫一次：[`LEFT`] 里已经没了的收掉（不阻塞）。交回其中有没有该说的。
pub fn reap() -> bool {
    let mut bad = false;
    if let Ok(mut left) = LEFT.lock() {
        left.retain(|&pid| {
            let mut st = 0;
            // SAFETY: st 是合法的出参；这些 pid 是自己起的、还没回收的子进程，不会是别人的。
            let on = unsafe { libc::waitpid(pid.abs(), &mut st, libc::WNOHANG) } == 0;
            bad |= pid < 0 && !on && st != 0;
            on
        });
    }
    bad
}

/// [`LEFT`] 里的几个，进程号交给 `f`。
pub fn left(f: &mut dyn FnMut(u32)) {
    if let Ok(left) = LEFT.lock() {
        left.iter().for_each(|pid| f(pid.unsigned_abs()));
    }
}

/// 以后没有人叫 [`reap`] 了：[`LEFT`] 里还没死透的，各由一个小线程等到底。都是杀了的，不会等很久。
pub fn bury() {
    reap();
    let all = LEFT.lock().map_or_else(|_| Vec::new(), |mut left| core::mem::take(&mut *left));
    for pid in all {
        // SAFETY: 不要结果的，出参可以是空的；号是自己起的、还没回收的子进程。
        aside(64 << 10, move || while unsafe { libc::waitpid(pid.abs(), core::ptr::null_mut(), 0) } < 0 && fsx::errno() == EINTR {});
    }
}

/// 起自己的那个进程没了，就收到 SIGHUP：主程序被强行结束的时候，它起的配置程序跟着退出，不留在屏幕上。macOS 没有这样的设置，由 `lp` 等着，来的是同一个
/// 事件；别的系统什么都不做。
#[allow(dead_code)] // 主程序不用
pub fn hang_up_with_parent(#[cfg_attr(not(target_os = "macos"), allow(unused_variables))] lp: Option<&mut ev::Loop>) {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    // SAFETY: 只改自己这个进程的一项设置。
    unsafe {
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGHUP)
    };
    #[cfg(target_os = "macos")]
    if let Some((lp, end)) = lp.zip(libc::farewell(std::os::unix::process::parent_id())) {
        // 一直等到退出，不关。
        lp.set(std::os::fd::IntoRawFd::into_raw_fd(end), ev::SIGNAL | SIGHUP as u32, ev::READ);
    }
}

/// 是一组进程里领头的：人在 shell 里直接运行的。
#[cold]
#[allow(dead_code)] // 只有配置程序用
pub fn leads() -> bool {
    // SAFETY: 两个都只是读编号。
    unsafe { libc::getpgrp() == libc::getpid() }
}

/// [`spawn_piped`] 起的子进程。丢掉时还没回收的整组杀掉，不等它没：卡在盘上的不知道要多久，交给 [`reap`]。
pub struct Child {
    pid: libc::pid_t,
    status: Option<ExitStatus>,
    /// 收它的时候不结束组里剩下的，见 [`Child::let_go`]。
    front: bool,
    /// 交给了看门的，见 [`Child::guard`]。
    held: core::mem::ManuallyDrop<Option<Arc<guard::Line>>>,
}

impl Drop for Child {
    fn drop(&mut self) {
        // 没回收的进程号还占着，不会是别人的组；回收过的不再碰。
        if self.status.is_none() {
            fell(self.id());
            guard::leave(&mut self.held, self.pid as u32);
            // 先占着单子再看它没了没有：在别的线程里丢掉的，这中间来了 `SIGCHLD`，[`reap`] 等到单子上有它才看。
            if let Ok(mut left) = LEFT.lock() && self.try_wait().is_none() {
                left.push(self.pid);
            }
        }
    }
}

impl Child {
    pub fn id(&self) -> u32 {
        self.pid as u32
    }

    /// 结束它，等到它没了。先叫它自己退出（停住了的叫醒）：它起的（配置程序开着的编辑器）只有它收得掉。过了 `ticks` 个 10 毫秒还在的强行
    /// 结束，只有正卡在盘上的要等盘。肯退出的一退出就不再等，只有不肯的才等满。
    #[lean]
    pub fn end(mut self, ticks: u32) {
        let pid = self.pid;
        // SAFETY: 还没有回收，号不会是别人的。
        let send = |sig| unsafe { libc::kill(pid, sig) };
        send(libc::SIGTERM);
        send(libc::SIGCONT);
        for _ in 0..ticks {
            if self.try_wait().is_some() {
                return;
            }
            ready(-1, false, 10);
        }
        send(libc::SIGKILL);
        self.wait(0);
    }

    /// 还没有收的。
    pub fn alive(&self) -> bool {
        self.status.is_none()
    }

    /// 别人把它收走了，`how` 是它怎么没的：以后不再碰这个号。
    pub fn gone(&mut self, how: ExitStatus) {
        guard::leave(&mut self.held, self.pid as u32);
        self.status = Some(how);
    }

    /// 它那一组交给 `line` 那一头看门的；写不进去的交回假。已经收了的、已经在它手上的不用交。`front` 是有人等着它的结果，见 [`Child::let_go`]。
    #[cold]
    pub fn guard(&mut self, line: &Arc<guard::Line>, front: bool) -> bool {
        self.front = front;
        if self.alive() && !self.held.as_ref().is_some_and(#[cold] |h| Arc::ptr_eq(h, line)) {
            let new = guard::enter(line, self.id());
            guard::leave(&mut self.held, self.pid as u32);
            *self.held = new;
        }
        !self.alive() || self.held.is_some()
    }

    /// 交给了看门的，要收它以前：还没有退出的交回假。退出了的，组里剩下的先结束掉，再从看门的那里去掉：中间主程序没了，也不会漏下它们。
    /// 前台的（`front`）不在这里结束：剩没剩下别的要告诉 AI，这一个收了以后才看得出来，由叫的那一处接着结束。
    #[lean]
    fn let_go(&mut self, how: libc::c_int) -> bool {
        // SAFETY: info 清零后由内核填；没有等到的，它里面的进程号是 0。
        let (rc, who) = unsafe {
            let mut info: libc::siginfo_t = core::mem::zeroed();
            (libc::waitid(libc::P_PID, self.id(), &mut info, how | libc::WEXITED | libc::WNOWAIT), info.si_pid())
        };
        if rc == 0 && who == 0 {
            return false;
        }
        if rc == 0 && !self.front {
            kill_group(self.id());
        }
        guard::leave(&mut self.held, self.pid as u32);
        true
    }

    /// 不再管它：本程序退出不带走它。`tell`：它报错退出的话，那一次 [`reap`] 交回 true。
    #[cold]
    pub fn loose(self, tell: bool) {
        if let Ok(mut left) = LEFT.lock() {
            left.push(if tell { -self.pid } else { self.pid });
        }
        core::mem::forget(self);
    }

    /// 退出了没有（不阻塞）；退出了的当场回收。
    pub fn try_wait(&mut self) -> Option<ExitStatus> {
        self.wait(libc::WNOHANG)
    }

    /// `how` 是 0 的等到它退出。
    pub fn wait(&mut self, how: libc::c_int) -> Option<ExitStatus> {
        if self.held.is_some() && !self.let_go(how) {
            return None;
        }
        while self.status.is_none() {
            let mut st = 0;
            // SAFETY: st 是合法的出参；pid 是自己起的、还没回收的子进程。
            let got = unsafe { libc::waitpid(self.pid, &mut st, how) };
            if got == self.pid {
                self.status = Some(ExitStatus::from_raw(st));
            } else if !(got < 0 && fsx::errno() == EINTR) {
                break;
            }
        }
        self.status
    }
}

/// 测试用：一个写不进去、也截不了的文件。
#[cfg(all(test, not(target_os = "macos")))]
pub const FULL: &str = "/dev/full";

/// 测试用：占满这个监听的排队位子。交回的放掉以前，再来的连接系统都不理，一直在「正在连」。
/// 说能排一个的，Linux 放进来两个，macOS 只放一个；说一个都不能排的，没有编进 SYN cookie 的内核（Android 的）一个也不理。
#[cfg(test)]
pub fn fill_queue(l: &std::net::TcpListener) -> [std::net::TcpStream; 2] {
    // SAFETY: 只改这个套接字能排几个。
    unsafe { libc::listen(l.as_raw_fd(), if cfg!(target_os = "macos") { 2 } else { 1 }) };
    [(); 2].map(|()| std::net::TcpStream::connect(l.local_addr().unwrap()).unwrap())
}

/// 测试用：本进程写的文件最大这么多字节，再写就报错（不要那个默认会杀掉进程的信号）。只能越调越小。
#[cfg(test)]
pub fn limit_file_size(max: u64) {
    let lim = libc::rlimit { rlim_cur: max, rlim_max: max };
    // SAFETY: lim 是合法的入参；改的是信号的处置，不涉及内存。
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
        libc::setrlimit(libc::RLIMIT_FSIZE, &lim);
    }
}

/// 测试用：本进程的描述符都要小于 `n`，开着的不管。能调回去。
#[cfg(test)]
pub fn limit_files(n: Fd) {
    let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: lim 是合法的入参；只改软上限。
    unsafe {
        libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim);
        lim.rlim_cur = n as _;
        assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &lim), 0);
    }
}

#[cfg(all(test, target_os = "macos"))]
std::thread_local!(static BLIND: core::cell::Cell<bool> = const { core::cell::Cell::new(false) });

/// 测试用：这一条线程以后取不到随机数。
#[cfg(all(test, target_os = "macos"))]
pub fn no_random() {
    BLIND.set(true);
}

/// 测试用：这一条线程以后取不到随机数，也打不开文件。
#[cfg(all(test, not(target_os = "macos")))]
pub fn no_random() {
    deny(libc::SYS_getrandom, libc::ENOSYS);
    deny(libc::SYS_openat, libc::EMFILE);
}

/// 测试用：这一条线程以后调 `call` 都不成，错误号是 `errno`。macOS 不能这样拦。
#[cfg(all(test, not(target_os = "macos")))]
pub fn deny(call: libc::c_long, errno: libc::c_int) {
    let op = |code: u32, jf, k| libc::sock_filter { code: code as u16, jt: 0, jf, k };
    // 取调用的号（`BPF_LD | BPF_W | BPF_ABS`），不是它的跳过一句（`BPF_JMP | BPF_JEQ | BPF_K`），交回（`BPF_RET | BPF_K`）。`libc` 没有写 Android 的这几个名字。
    let mut only = [
        op(0x20, 0, 0),
        op(0x15, 1, call as u32),
        op(0x06, 0, libc::SECCOMP_RET_ERRNO | errno as u32),
        op(0x06, 0, libc::SECCOMP_RET_ALLOW),
    ];
    let all = libc::sock_fprog { len: only.len() as u16, filter: only.as_mut_ptr() };
    // SAFETY: 只管这一条线程；`all` 指着的几句在调用里抄走。
    unsafe {
        assert_eq!(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0), 0);
        assert_eq!(libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &raw const all), 0);
    }
}

/// 交给子进程的一个参数、一条环境变量最长多少字节（连结尾的 NUL）。Linux 定死是 32 页，超过的起不了进程。macOS 只管全部加起来（1 MB），一条这么多
/// 的起得来。
pub fn arg_limit() -> usize {
    // SAFETY: sysconf 只是查一个数。
    32 * unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize
}

/// `名字=值` 里的名字（没有等号的是空的）。
fn name(var: &CStr) -> &[u8] {
    let var = var.to_bytes();
    &var[..var.iter().position(|&c| c == b'=').unwrap_or(0)]
}

/// 一个环境变量放进照名字排着的表里，重名的后来的算数：和标准库起子进程时交的一样（命令里看得到先后）。
fn put_var<'a>(vars: &mut Vec<&'a CStr>, var: &'a CStr) {
    let at = vars.partition_point(|v| name(v) < name(var));
    if vars.get(at).is_some_and(|v| name(v) == name(var)) {
        vars[at] = var;
    } else {
        vars.insert(at, var);
    }
}

/// 崩溃以后不留下内存转储：里面有会话和密钥。本程序起的命令继承这个上限，要转储的自己放开。
#[cfg(target_os = "macos")]
#[boot]
pub fn no_dump() {
    // SAFETY: lim 是合法的出参、入参。
    unsafe {
        let mut lim: libc::rlimit = core::mem::zeroed();
        libc::getrlimit(libc::RLIMIT_CORE, &mut lim);
        lim.rlim_cur = 0;
        libc::setrlimit(libc::RLIMIT_CORE, &lim);
    }
}

/// 崩溃以后不留下内存转储：里面有会话和密钥。软上限设成 1 个字节，内核见了什么都不做；设成 0 的，`systemd-coredump` 照样把环境变量记进
/// 系统日志。硬上限是 0 的抬到 1（要特权，没有的照旧），别的不动：本程序起的命令继承这个上限，要转储的自己放开。
/// 不标 `#[cold]`：配置程序每次都走到它，编译器会把 `main` 也当成少用的，少用的一段还没有切开就整片载入，主菜单多占约 50 kB。
#[cfg(not(target_os = "macos"))]
#[boot]
pub fn no_dump() {
    // 软上限、硬上限。不用 musl 的 `setrlimit`：它会带进给每个线程各调一次的那一套，多 1.6 kB。
    let (mut lim, none) = ([0u64; 2], core::ptr::null::<u64>());
    // SAFETY: lim 有 `rlimit64` 那么大，是合法的出参、入参。
    unsafe {
        libc::syscall(libc::SYS_prlimit64, 0, libc::RLIMIT_CORE, none, lim.as_mut_ptr());
        lim = [1, lim[1].max(1)];
        libc::syscall(libc::SYS_prlimit64, 0, libc::RLIMIT_CORE, lim.as_ptr(), none);
    }
}

/// 起一个子进程，在 `cwd` 里跑，标准输出和标准错误接到同一根管道，别的见 [`spawn`]。交回子进程和管道非阻塞的读端；出错交回错误号。
pub fn spawn_piped(prog: &CStr, args: &[&CStr], keep: &dyn Fn(&[u8]) -> bool, set: &[&CStr], cwd: &CStr) -> Result<(Child, Pipe), i32> {
    let mut fds = [0 as RawFd; 2];
    // SAFETY: fds 是两个元素的数组。
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(fsx::errno());
    }
    // SAFETY: 两个 fd 刚由 pipe2 交回，各自只包一次。
    let (reader, writer) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    let child = spawn(prog, args, keep, set, Some((cwd, [0, writer.as_raw_fd(), writer.as_raw_fd()])))?;
    // 写端只留在子进程手里。
    drop(writer);
    ev::nonblock(reader.as_raw_fd());
    Ok((child, reader))
}

/// 没有空设备的电脑上（`chroot` 进去以前没有挂 `/dev`），命令的标准输入接这个描述符；0 是接空设备。
static EMPTY: core::sync::atomic::AtomicI32 = core::sync::atomic::AtomicI32::new(0);

/// 没有空设备的，备好一根没有人写的管道的读端代替，开到退出：不然一条命令都起不来。
#[cold]
pub fn stand_in() {
    let mut fds = [0 as RawFd; 2];
    // SAFETY: fds 是两个元素的数组；写端刚交回来，只关这一次。
    if fsx::nothing().is_err() && unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } == 0 {
        unsafe { libc::close(fds[1]) };
        EMPTY.store(fds[0], Relaxed);
    }
}

/// 起一个自己走自己的程序，起不来的是 `None`。`prog` 是它在哪；`line` 是它的名字和参数，以空格分开；`last` 是最后一个参数，原样给它（空的
/// 不给）：不经过 shell。环境里 `keep` 留下的给它，它写的字丢掉。
#[cold]
#[inline(never)]
pub fn launch(prog: String, line: &str, last: &str, keep: &dyn Fn(&[u8]) -> bool) -> Option<Child> {
    let mut words = prog.into_bytes();
    let from = words.len();
    for part in ["\0", line, " "] {
        words.extend_from_slice(part.as_bytes());
    }
    for b in &mut words[from..] {
        if *b == b' ' {
            *b = 0;
        }
    }
    words.extend_from_slice(last.as_bytes());
    words.push(0);
    let (mut args, mut rest) = (Vec::new(), &words[..]);
    while let Ok(word) = CStr::from_bytes_until_nul(rest) {
        rest = &rest[word.count_bytes() + 1..];
        if !word.is_empty() {
            args.push(word);
        }
    }
    spawn(args[0], &args[2..], keep, &[], Some((c".", [0; 3]))).ok()
}

/// 同 [`spawn`] 不给 `apart` 的，只有标准错误接到 `err`：人在终端里和它说话，它最后说的一句单独交回来。起它的一刻换掉自己的标准错误，起完换回来：
/// 只给没有别的线程往标准错误写的程序用。
#[cold]
pub fn spawn_told(prog: &CStr, args: &[&CStr], err: RawFd) -> Option<Child> {
    // SAFETY: 都是开着的描述符；`own` 只在这里用，用完关掉。
    unsafe {
        let own = libc::fcntl(STDERR, libc::F_DUPFD_CLOEXEC, 3);
        if own < 0 || libc::dup2(err, STDERR) < 0 {
            close(own);
            return None;
        }
        let child = spawn(prog, args, &|_| true, &[], None).ok();
        libc::dup2(own, STDERR);
        close(own);
        child
    }
}

/// 起一个和本程序共用终端的程序，环境多一条 `var`；起不来的是 `None`。它不自成一组：按 `Ctrl+C`、`Ctrl+Z` 发得到它，丢掉交回的这一个不杀它。
#[cold]
pub fn lend(prog: &CStr, args: &[&CStr], var: &CStr) -> Option<Child> {
    spawn(prog, args, &|_| true, &[var], None).ok()
}

/// 另开一个会话的子进程在哪个目录里跑、三个标准流接哪三个描述符，见 [`spawn`]。
pub type Apart<'a> = (&'a CStr, [RawFd; 3]);

/// 起一个子进程。给了 `apart` 的自成一个会话和进程组（没有控制终端），在它写的目录里跑，三个标准流接到它写的
/// 三个描述符：标准输入是 0 的接空设备（见 [`EMPTY`]），后两个是 0 的和标准输入同一个；没有给的，会话、目录、三个标准流都和本程序的一样。
/// `args` 是程序名后面的参数。环境是本进程的环境里 `keep` 留下的（给它看的是名字），加上 `set` 里的几条 `名字=值`（`set` 里有的名字
/// 不从本进程带，空的一条不算）。这些串的指针直接交给系统，不另拷一份；每一条不能超过 [`arg_limit`]。出错交回错误号。
#[optimize(size)]
pub fn spawn(prog: &CStr, args: &[&CStr], keep: &dyn Fn(&[u8]) -> bool, set: &[&CStr], apart: Option<Apart>) -> Result<Child, i32> {
    let mut vars: Vec<&CStr> = Vec::new();
    // SAFETY: environ 是以空指针收尾的表，各项以 NUL 结尾；换它的和这里是同一个线程，写盘线程不碰它，别的线程上用 [`spawn_with`]。
    unsafe {
        let mut p = environ;
        while !p.is_null() && !(*p).is_null() {
            let var = CStr::from_ptr(*p);
            if !name(var).is_empty() && keep(name(var)) {
                put_var(&mut vars, var);
            }
            p = p.add(1);
        }
    }
    set.iter().filter(|var| !var.is_empty()).for_each(|var| put_var(&mut vars, var));
    spawn_with(prog, args, &vars, apart)
}

/// 同 [`spawn`]，环境只有 `vars` 里的几条。不看本进程的那张表，所以别的线程上也能用：主线程可能正在换它（[`super::door::take_over`]）。
#[cfg_attr(not(target_os = "macos"), inline(always))]
#[optimize(size)]
pub fn spawn_with(prog: &CStr, args: &[&CStr], vars: &[&CStr], apart: Option<Apart>) -> Result<Child, i32> {
    let end = core::iter::once(core::ptr::null());
    let argv: Vec<*const libc::c_char> = core::iter::once(prog).chain(args.iter().copied()).map(CStr::as_ptr).chain(end.clone()).collect();
    let envp: Vec<*const libc::c_char> = vars.iter().map(|v| v.as_ptr()).chain(end).collect();
    let mut pid = 0;
    #[cfg(target_os = "android")]
    let rc = start(&mut pid, prog, &argv, &envp, apart);
    // SAFETY: 两个结构先初始化、用完销毁；各个串和两张指针表在调用期间都活着，表以空指针收尾。
    // 管道的两头带着 O_CLOEXEC，子进程里只剩接到 1、2 上的那两份。
    #[cfg(not(target_os = "android"))]
    let rc = unsafe {
        let mut acts: libc::posix_spawn_file_actions_t = core::mem::zeroed();
        let mut attr: libc::posix_spawnattr_t = core::mem::zeroed();
        let mut sigs: libc::sigset_t = core::mem::zeroed();
        libc::posix_spawn_file_actions_init(&mut acts);
        // 见 `CLOEXEC`：没有写明的都不带过去。
        #[cfg(target_os = "macos")]
        if apart.is_none() {
            // 没有开着的写上，就起不来。
            (0..3).filter(|&fd| libc::fcntl(fd, libc::F_GETFD) >= 0).for_each(|fd| _ = libc::posix_spawn_file_actions_addinherit_np(&mut acts, fd));
        }
        if let Some((cwd, [from, out, err])) = apart {
            match if from > 0 { from } else { EMPTY.load(Relaxed) } {
                0 => libc::posix_spawn_file_actions_addopen(&mut acts, 0, c"/dev/null".as_ptr(), libc::O_RDWR, 0),
                fd => libc::posix_spawn_file_actions_adddup2(&mut acts, fd, 0),
            };
            libc::posix_spawn_file_actions_adddup2(&mut acts, out, STDOUT);
            libc::posix_spawn_file_actions_adddup2(&mut acts, err, STDERR);
            libc::posix_spawn_file_actions_addchdir_np(&mut acts, cwd.as_ptr());
        }
        libc::posix_spawnattr_init(&mut attr);
        // 子进程不屏蔽信号；SIGPIPE 在本进程里是忽略的，子进程里照常（和标准库起子进程时做的一样）。SIGCHLD 也是：使用这个库的程序
        // 可能不理它，命令跟着不理的话，等不到自己起的程序。
        libc::sigemptyset(&mut sigs);
        libc::posix_spawnattr_setsigmask(&mut attr, &sigs);
        libc::sigaddset(&mut sigs, libc::SIGPIPE);
        libc::sigaddset(&mut sigs, libc::SIGCHLD);
        libc::posix_spawnattr_setsigdefault(&mut attr, &sigs);
        #[cfg(not(target_os = "macos"))]
        let own = if apart.is_some() { libc::POSIX_SPAWN_SETSID } else { 0 };
        // 开描述符的时候不能同时标上「换程序时关上」，别的线程正好在中间起子进程，就会漏过去。
        #[cfg(target_os = "macos")]
        let own = (libc::POSIX_SPAWN_CLOEXEC_DEFAULT | if apart.is_some() { libc::POSIX_SPAWN_SETSID } else { 0 }) as libc::c_short;
        libc::posix_spawnattr_setflags(&mut attr, own | (libc::POSIX_SPAWN_SETSIGMASK | libc::POSIX_SPAWN_SETSIGDEF) as libc::c_short);
        let rc = libc::posix_spawn(&mut pid, prog.as_ptr(), &acts, &attr, argv.as_ptr().cast(), envp.as_ptr().cast());
        libc::posix_spawn_file_actions_destroy(&mut acts);
        libc::posix_spawnattr_destroy(&mut attr);
        rc
    };
    if rc != 0 { Err(rc) } else { Ok(Child { pid, status: None, front: false, held: core::mem::ManuallyDrop::new(None) }) }
}

/// [`spawn`] 里叫系统的那一步，`argv`、`envp` 以空指针收尾；交回错误号，0 是起成了，进程号在 `pid` 里。Android 9 才有 `posix_spawn`，所以自己
/// `fork`、`exec`；换不成的错误号经一根管道交回来，换成了它自己关上。
#[cfg(target_os = "android")]
#[lean]
fn start(pid: &mut libc::pid_t, prog: &CStr, argv: &[*const libc::c_char], envp: &[*const libc::c_char], apart: Option<Apart>) -> i32 {
    let mut ends = [0; 2];
    // SAFETY: ends 是两个元素的数组，两个描述符各关一次；几个串、两张表在调用期间都活着。别的线程这时可能正拿着分配器的锁，所以子进程里到
    // `execve` 为止只叫信号处理函数里也能叫的，不分配。
    unsafe {
        if libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            return fsx::errno();
        }
        // 子进程收到了信号不能走本程序的处理函数：它写的那根管道是两边共用的。先都屏蔽，在那边换回默认的再放开。
        let (mut all, mut was): (libc::sigset_t, libc::sigset_t) = (core::mem::zeroed(), core::mem::zeroed());
        libc::sigfillset(&mut all);
        libc::pthread_sigmask(libc::SIG_SETMASK, &all, &mut was);
        *pid = libc::fork();
        if *pid == 0 {
            // 本程序自己的 0 到 2 有关着的，管道会落在那里，下面接标准流时盖掉它。
            // 描述符用完了挪不成的，就用原来的那一个。
            let tell = match libc::fcntl(ends[1], libc::F_DUPFD_CLOEXEC, 3) {
                -1 => ends[1],
                fd => fd,
            };
            let why = turn_into(prog, argv, envp, apart);
            libc::write(tell, (&raw const why).cast(), 4);
            libc::_exit(127);
        }
        let mut why = if *pid < 0 { fsx::errno() } else { 0 };
        libc::pthread_sigmask(libc::SIG_SETMASK, &was, core::ptr::null_mut());
        libc::close(ends[1]);
        while libc::read(ends[0], (&raw mut why).cast(), 4) < 0 && fsx::errno() == EINTR {}
        libc::close(ends[0]);
        while why != 0 && *pid > 0 && libc::waitpid(*pid, core::ptr::null_mut(), 0) < 0 && fsx::errno() == EINTR {}
        why
    }
}

/// 子进程里走的一段：信号、描述符、目录和 `posix_spawn` 那一份做的一样，然后换成 `prog`。换不成才回来，交回错误号。
#[cfg(target_os = "android")]
#[lean]
unsafe fn turn_into(prog: &CStr, argv: &[*const libc::c_char], envp: &[*const libc::c_char], apart: Option<Apart>) -> i32 {
    // SAFETY: 见 [`start`]。
    unsafe {
        for sig in 1..=64 {
            let mut old: libc::sigaction = core::mem::zeroed();
            libc::sigaction(sig, core::ptr::null(), &mut old);
            if old.sa_sigaction != libc::SIG_IGN || matches!(sig, libc::SIGPIPE | libc::SIGCHLD) {
                libc::signal(sig, libc::SIG_DFL);
            }
        }
        if let Some((cwd, [from, out, err])) = apart {
            libc::setsid();
            let nul = match if from > 0 { from } else { EMPTY.load(Relaxed) } {
                0 => libc::open(c"/dev/null".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC),
                fd => fd,
            };
            // 同上：先都挪到 3 以后。接到自己那个编号上的不会清掉「换程序时关上」。
            let [nul, out, err] = [nul, out, err].map(|fd| libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3));
            if nul < 0 || libc::dup2(nul, STDIN) < 0 || libc::dup2(out, STDOUT) < 0 || libc::dup2(err, STDERR) < 0 || libc::chdir(cwd.as_ptr()) != 0 {
                return fsx::errno();
            }
        }
        let mut none: libc::sigset_t = core::mem::zeroed();
        libc::sigemptyset(&mut none);
        libc::pthread_sigmask(libc::SIG_SETMASK, &none, core::ptr::null_mut());
        libc::execve(prog.as_ptr(), argv.as_ptr(), envp.as_ptr());
        fsx::errno()
    }
}

/// 命令外面套的那一句 `run`（见 `prompt` 的 `RUN`）照这个系统改：里面叫本程序经 `/proc`，没设过的变量让命令停下（`set -u`）。
#[cfg(not(any(target_os = "android", target_os = "macos")))]
#[inline(always)]
pub fn dressed(run: &str) -> &str {
    run
}
#[cfg(any(target_os = "android", target_os = "macos"))]
#[cold]
pub fn dressed(run: &str) -> String {
    by_path(run, own_path().as_ref().and_then(|p| p.to_str().ok()))
}

/// 里面叫本程序的，改成写着的路径 `own`，没有的照旧。`set -u` 在 macOS 上看是哪一种 shell：bash 4.4 以前把空的数组也当成没设过，命令平白停下，那里
/// 自带的是 3.2，所以 5 以前的都不带。
#[cfg(any(target_os = "android", target_os = "macos", test, feature = "testing", phone))]
#[cold]
pub fn by_path(run: &str, own: Option<&str>) -> String {
    let run = if cfg!(target_os = "macos") { &*run.replace("set -u", r#"[ "${BASH_VERSINFO-5}" -lt 5 ] || set -u"#) } else { run };
    own.map_or(run.into(), |own| run.replace("/proc/$PPID/exe", &["'", &own.replace('\'', r"'\''"), "'"].concat()))
}

/// 再起自己照哪条路径。文件换过、删了，`/proc/self/exe` 也还是现在跑着的这一份。用真的路径的：Android，在 Termux 里命令都带着 `LD_PRELOAD`，照 `/proc`
/// 里的那一条起，系统的装载器不许载入它，当场就退出（真机上碰到过）；macOS，没有 `/proc`。
#[cfg(not(any(target_os = "android", target_os = "macos")))]
#[inline(always)]
pub fn own_exe() -> &'static CStr {
    c"/proc/self/exe"
}
#[cfg(any(target_os = "android", target_os = "macos"))]
#[cold]
pub fn own_exe() -> CString {
    own_path().unwrap_or_else(|| c"/proc/self/exe".into())
}

/// 系统是哪一版（29 是 Android 10）；问不到的是 0，当最早的。
#[cfg(target_os = "android")]
#[cold]
pub fn api() -> u32 {
    property(c"ro.build.version.sdk").parse().unwrap_or(0)
}

/// 系统的一个属性写的是什么；没有的、不是 UTF-8 的是空的。
#[cfg(target_os = "android")]
#[lean]
pub fn property(name: &CStr) -> String {
    let mut said = [0u8; libc::PROP_VALUE_MAX as usize];
    // SAFETY: 名字以 NUL 结尾，said 有系统说的那么大。
    let n = unsafe { libc::__system_property_get(name.as_ptr(), said.as_mut_ptr().cast()) };
    core::str::from_utf8(&said[..n.max(0) as usize]).unwrap_or("").to_owned()
}

/// 正在跑的这个程序文件真的在哪；换过、删了的没有。
#[cfg(any(target_os = "android", target_os = "macos", test, feature = "testing", phone))]
#[cold]
pub fn own_path() -> Option<CString> {
    let real = std::env::current_exe().ok().filter(|p| p.exists())?;
    CString::new(real.into_os_string().into_encoded_bytes()).ok()
}

/// 再起一份本程序，给它一个参数和参数的值；环境多一条 `var`，别的同 [`spawn_piped`]。
#[lean]
pub fn spawn_self(arg: &CStr, val: &str, var: &CStr) -> Result<(Child, Pipe), i32> {
    // 工作目录不换，环境变量里相对的路径才还是那一个。
    spawn_piped(&own_exe(), &[arg, &CString::new(val).unwrap_or_default()], &|_| true, &[var], c".")
}

pub fn raw(p: &Pipe) -> Fd {
    p.as_raw_fd()
}

/// 目录 `dir` 里的套接字 `sock` 的地址写进 `at`，交回写成了没有：系统只收 108 个字节的路径，macOS 是 104 个。
fn aim(at: &mut libc::sockaddr_un, dir: &Path) -> bool {
    const NAME: &[u8] = b"/sock";
    let dir = dir.as_os_str().as_encoded_bytes();
    let fits = dir.len() + NAME.len() < at.sun_path.len();
    if fits {
        at.sun_family = libc::AF_UNIX as _;
        let to = at.sun_path.as_mut_ptr().cast::<u8>();
        // SAFETY: 刚看过放得下，后面还剩至少一个 NUL。
        unsafe {
            to.copy_from_nonoverlapping(dir.as_ptr(), dir.len());
            to.add(dir.len()).copy_from_nonoverlapping(NAME.as_ptr(), NAME.len());
        }
    }
    fits
}

/// 刚出的错是这个进程、整个系统的描述符用完了：过一会儿就好。
#[cold]
pub fn spent() -> bool {
    matches!(fsx::errno(), libc::EMFILE | libc::ENFILE)
}

/// 会话的目录太长的：打开它，地址写成 `/proc` 里的那一个。交回的目录要开到用完这个地址。
#[cfg(not(target_os = "macos"))]
#[cold]
#[inline(never)]
fn far(at: &mut libc::sockaddr_un, dir: &Path) -> Option<std::fs::File> {
    let dir = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_PATH | libc::O_DIRECTORY).open(dir).ok()?;
    aim(at, fsx::in_proc(fsx::number(&dir)).as_ref());
    Some(dir)
}

/// 会话的目录太长的：这一个线程先进到那里，地址写成当前目录里的。交回的那一个丢掉时回来。
#[cfg(target_os = "macos")]
#[cold]
#[inline(never)]
fn far(at: &mut libc::sockaddr_un, dir: &Path) -> Option<Inside> {
    let dir = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_PATH).open(dir).ok()?;
    // SAFETY: 描述符开着；换的只是这一个线程的。
    (unsafe { libc::pthread_fchdir_np(dir.as_raw_fd()) } == 0).then(|| {
        aim(at, Path::new("."));
        Inside
    })
}

/// 见 [`far`]。
#[cfg(target_os = "macos")]
struct Inside;

#[cfg(target_os = "macos")]
impl Drop for Inside {
    fn drop(&mut self) {
        // SAFETY: 换回和整个进程一样。
        unsafe { libc::pthread_fchdir_np(-1) };
    }
}

/// 在 `dir` 里开一个套接字 `sock`，等别的程序来连：交回它的描述符，绑不成的是 -1，原因在错误号里。那里不能已经有一个，所以拿着这个目录的锁才能叫它。
pub fn listen(dir: &Path) -> Fd {
    // SAFETY: 全零的地址是合法的：一条空的路径。
    let mut at: libc::sockaddr_un = unsafe { core::mem::zeroed() };
    let _open = if aim(&mut at, dir) { None } else { far(&mut at, dir) };
    // 没有开成的，后面几步都不做：错误号会换掉。
    if at.sun_family == 0 {
        return -1;
    }
    // SAFETY: at 是一个完整的地址，长度如实给出；fd 刚交回来，没成的只关这一次。
    unsafe {
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK, 0);
        if fd < 0 {
            return -1;
        }
        if libc::bind(fd, (&raw const at).cast(), core::mem::size_of_val(&at) as _) | libc::listen(fd, 64) == 0 {
            return fd;
        }
        libc::close(fd);
    }
    -1
}

/// 在 `dir` 里开一个信箱 `sock`：投进来的一句就是一次读到的，不用先接下来，也不用答。交回同 [`listen`]。
#[lean]
pub fn mailbox(dir: &Path) -> Fd {
    // SAFETY: 同 [`listen`]。
    let mut at: libc::sockaddr_un = unsafe { core::mem::zeroed() };
    let _open = if aim(&mut at, dir) { None } else { far(&mut at, dir) };
    // SAFETY: 同 [`listen`]；地址没有写成的绑不上。
    unsafe {
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK, 0);
        if fd >= 0 && (at.sun_family == 0 || libc::bind(fd, (&raw const at).cast(), core::mem::size_of_val(&at) as _) != 0) {
            libc::close(fd);
            return -1;
        }
        fd
    }
}

/// 同一个 `fd` 再开一份，关掉它不影响原来的。
#[cold]
pub fn again(fd: Fd) -> Option<Pipe> {
    // SAFETY: 只借这一句，`fd` 由叫的人开着。
    unsafe { std::os::fd::BorrowedFd::borrow_raw(fd) }.try_clone_to_owned().ok()
}

/// 信箱 `fd` 里有还没收的。
#[boot("turn")]
pub fn waits(fd: Fd) -> bool {
    let mut one = 0u8;
    // SAFETY: 只看一眼，至多写进来一个字节。长度不能是 0：BSD 那一系的，空着也交回 0。
    unsafe { libc::recv(fd, (&raw mut one).cast(), 1, libc::MSG_PEEK | libc::MSG_DONTWAIT) >= 0 }
}

/// 往 `dir` 里的信箱投一句，不等；交回投进去了没有。
#[lean]
pub fn post(dir: &Path, said: &[u8]) -> bool {
    // SAFETY: 同 [`listen`]。
    let mut at: libc::sockaddr_un = unsafe { core::mem::zeroed() };
    let _open = if aim(&mut at, dir) { None } else { far(&mut at, dir) };
    // SAFETY: 同 [`listen`]；fd 刚交回来，只关这一次。
    unsafe {
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK, 0);
        let sent = libc::sendto(fd, said.as_ptr().cast(), said.len(), libc::MSG_NOSIGNAL, (&raw const at).cast(), core::mem::size_of_val(&at) as _);
        if fd >= 0 {
            libc::close(fd);
        }
        sent == said.len() as isize
    }
}

/// 连 `at` 被拒绝了，看是排满了还是没有人在听：macOS 上两种报的一样，等不等都当场报（xnu `bsd/kern/uipc_usrreq.c` 的 `unp_connect`）。拿另一种套接字
/// 再连一次就分得开：内核先看两头是不是同一种，再看有没有人在听，报种类不对的就是有人开着，也不占排队的位子。绑了还没有开始听的、内核的内存到了
/// 上限而排不进去的，也这样报：过一会儿都会好，当成排满了正合适。
///
/// 排满了的照 Linux 办：不等的报 `EAGAIN`；`wait` 的一直连到有空位，或者没有人了为止，人随时可以中断。空出位子来系统不说，只能隔一会儿再试。
/// 别的结果（描述符用完了，开不出来的也是）都不算有人，错误号还是原来的。
#[cfg(target_os = "macos")]
#[cold]
#[inline(never)]
fn refused(fd: Fd, at: &libc::sockaddr_un, wait: bool) -> i32 {
    let try_on = |fd| {
        // SAFETY: at 是一个完整的地址，长度如实给出。
        unsafe { libc::connect(fd, (&raw const *at).cast(), core::mem::size_of_val(at) as _) }
    };
    while fsx::errno() == libc::ECONNREFUSED {
        // SAFETY: 只开一个套接字，开成了的归这里关。
        let other = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
        let full = other >= 0 && try_on(other) < 0 && fsx::errno() == libc::EPROTOTYPE;
        if other >= 0 {
            close(other);
        }
        if !full || !wait {
            return fsx::fail(if full { EAGAIN } else { libc::ECONNREFUSED }) as i32;
        }
        ready(-1, false, 30);
        if try_on(fd) == 0 {
            return 0;
        }
    }
    -1
}

/// 连上 `dir` 里的套接字。`wait` 是 false 的不等：对方那里排满了的报 `WouldBlock`。
#[lean]
pub fn dial(dir: &Path, wait: bool) -> std::io::Result<Pipe> {
    // SAFETY: 同 [`listen`]。
    let mut at: libc::sockaddr_un = unsafe { core::mem::zeroed() };
    let _open = if aim(&mut at, dir) { None } else { far(&mut at, dir) };
    // SAFETY: 同 [`listen`]。
    unsafe {
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC | if wait { 0 } else { libc::SOCK_NONBLOCK }, 0);
        let rc = libc::connect(fd, (&raw const at).cast(), core::mem::size_of_val(&at) as _);
        #[cfg(target_os = "macos")]
        let rc = if rc == 0 { 0 } else { refused(fd, &at, wait) };
        // 先看为什么，再关：没有开成的关不了，错误号会换掉。
        let e = std::io::Error::last_os_error();
        let line = (fd >= 0).then(|| own(fd));
        if rc == 0 { line.ok_or(e) } else { Err(e) }
    }
}

/// 关掉 [`listen`] 在 `dir` 里开的，等到真的没有人听为止，见 [`hushed`]。
#[cfg(test)]
pub fn hush(ear: Fd, dir: &Path) {
    close(ear);
    hushed(dir);
}

/// `dir` 里的那一个关掉了，等到真的没有人听为止。道理同 [`fsx::let_go`]：别的测试正起子进程的那一瞬间，子进程手里也有它，换上要跑的程序才关，
/// 这以前还连得上。
#[cfg(test)]
pub fn hushed(dir: &Path) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while dial(dir, false).map_or_else(|e| e.kind() == std::io::ErrorKind::WouldBlock, |_| true) {
        assert!(std::time::Instant::now() < end, "等了一分钟，还有人在听：{dir:?}");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// 收下描述符 `fd`：刚交回来的，还没有别处拿着它，丢掉时关上。
pub fn own(fd: Fd) -> Pipe {
    // SAFETY: 见上。
    unsafe { OwnedFd::from_raw_fd(fd) }
}

/// 接一条连上来的：连接（不阻塞）、是哪个进程连的。没有了的是 `WouldBlock`。
#[lean]
pub fn accept(on: Fd) -> std::io::Result<(Pipe, i32)> {
    // SAFETY: 不要对方的地址；fd 刚交回来，只包一次。
    let fd = unsafe { libc::accept4(on, core::ptr::null_mut(), core::ptr::null_mut(), libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    #[cfg(not(target_os = "macos"))]
    let (mut who, ask) = (libc::ucred { pid: 0, uid: 0, gid: 0 }, (libc::SOL_SOCKET, libc::SO_PEERCRED));
    #[cfg(target_os = "macos")]
    let (mut who, ask) = (libc::ucred { pid: 0 }, (libc::SOL_LOCAL, libc::LOCAL_PEERPID));
    let mut len = core::mem::size_of_val(&who) as libc::socklen_t;
    // SAFETY: 同上；who 是合法的出参，长度如实给出。
    unsafe {
        libc::getsockopt(fd, ask.0, ask.1, (&raw mut who).cast(), &mut len);
        Ok((OwnedFd::from_raw_fd(fd), who.pid))
    }
}

/// 进程 `pid` 属于哪一组起出来的（`setsid` 的编号）：[`spawn_piped`] 起的命令和它起的都是命令的进程号，自己另开了一组的不是。已经没了的是 -1。
#[cold]
pub fn sid(pid: i32) -> i32 {
    // SAFETY: getsid 只看这个进程。
    unsafe { libc::getsid(pid) }
}

/// 进程 `pid` 已经没有了。
#[cold]
pub fn dead(pid: i32) -> bool {
    // SAFETY: 0 号信号只问在不在。
    unsafe { libc::kill(pid, 0) != 0 && fsx::errno() == libc::ESRCH }
}

/// 给这个用户的、和本程序同名的别的进程各发一个 `SIGWINCH`（`alias` 是本程序的几个名字，空格隔开：自己叫其中一个的，叫另外几个的也算）：没有接它的进程什么都不做，所以认错了也无害。名字、用户照 `/proc/<号>/status`；
/// 程序文件换过以后，照 `exe` 认不出还在跑的旧的。
#[cfg(not(target_os = "macos"))]
#[lean]
pub fn nudge(alias: &str) {
    // 名字，和写着用户的那一行；读不到的是空的。
    let who = #[cold] |pid: &str| {
        let text = std::fs::read_to_string(Path::new("/proc").join(pid).join("status")).unwrap_or_default();
        let row = #[cold] |of: &str| text.split('\n').find_map(#[cold] |l| l.strip_prefix(of)).unwrap_or("").trim().to_owned();
        [row("Name:"), row("Uid:")]
    };
    let me = who("self");
    let Ok(list) = std::fs::read_dir("/proc") else { return };
    for e in list.flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str() else { continue };
        let pid = super::fmt::parse_u64(name).unwrap_or(0) as libc::pid_t;
        if pid > 1 && pid as u32 != std::process::id() && let [its, uid] = who(name) && uid == me[1] && same(&its, &me[0], alias) {
            // SAFETY: 只发一个信号，给一个进程：号是正的。
            unsafe { libc::kill(pid, libc::SIGWINCH) };
        }
    }
}

/// 叫 `its` 的和叫 `mine` 的是同一个程序：名字一样，或者都在 `alias` 里。读不到的名字不算。
#[cold]
fn same(its: &str, mine: &str, alias: &str) -> bool {
    let ours = #[cold] |name: &str| alias.split(' ').any(#[cold] |n| n == name);
    !its.is_empty() && (its == mine || ours(its) && ours(mine))
}

#[cfg(target_os = "macos")]
#[lean]
pub fn nudge(alias: &str) {
    let me = std::process::id() as i32;
    let Some(mine) = libc::about(me) else { return };
    // SAFETY: 空的是问有多少个；第二次长度如实给出，交回填了几个。
    let all = unsafe {
        let mut all = vec![0i32; libc::proc_listallpids(core::ptr::null_mut(), 0).max(0) as usize + 64];
        let n = libc::proc_listallpids(all.as_mut_ptr().cast(), size_of_val(&all[..]) as _);
        all.truncate(n.max(0) as usize);
        all
    };
    for pid in all.into_iter().filter(|&pid| pid > 1 && pid != me) {
        if libc::about(pid).is_some_and(|its| its.pbsi_uid == mine.pbsi_uid && same(&libc::name(&its), &libc::name(&mine), alias)) {
            // SAFETY: 只发一个信号，给一个进程：号是正的。
            unsafe { libc::kill(pid, libc::SIGWINCH) };
        }
    }
}

/// 把 [`spawn_piped`] 起的那一组进程整组杀掉。交回组里是不是还有进程。
pub fn kill_group(pid: u32) -> bool {
    // 0 是自己这一组，1 是这个用户的全部进程：写错了，测试里当场停下；macOS 上正式的程序也不发。
    debug_assert!(pid > 1);
    #[cfg(target_os = "macos")]
    if pid <= 1 {
        return false;
    }
    // SAFETY: 子进程自成进程组，组号就是它的进程号；它还没被回收或者刚被回收。
    let kill = || unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGKILL) == 0 };
    let some = kill();
    // macOS 先抄一份组里有谁，再一个一个地发（xnu `bsd/kern/kern_proc.c` 的 `pgrp_iterate`）：正起到一半的那一个不在里面，起它的没了它还活着。
    // 所以发到都没了为止（只剩没有回收的，也报没有）；卡在盘上的等不来，至多等二十来毫秒。
    #[cfg(target_os = "macos")]
    if some {
        for _ in 0..20 {
            std::thread::sleep(core::time::Duration::from_millis(1));
            if !kill() {
                break;
            }
        }
    }
    some
}

/// 停掉还没有回收的 `root`：[`kill_group`]。
#[cfg(not(any(target_os = "android", test, feature = "testing", phone)))]
#[inline(always)]
pub fn fell(root: u32) -> bool {
    kill_group(root)
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// 测试里停命令照手机上的做（[`fell`] 找出另开了会话的）。平常的测试照电脑上的，看住的才是电脑上的程序。
    pub static PHONE: std::cell::Cell<bool> = const { std::cell::Cell::new(cfg!(target_os = "android")) };
}

/// 停掉还没有回收的 `root`，连它起的、自己另开了一组的。手机上的 Linux 环境靠 PRoot 跟踪里面的每一个进程，PRoot 被强行结束的话，另开了一组的就
/// 没有人管了，也不再连着它。所以先都停住，不再有新的，一遍一遍找到没有新的为止，再一起结束。
///
/// 找的是子孙，和 `root` 自己正跟踪着的：在里面放到后台、父进程先退出了的，只有这一样还连着。比 `root` 早起来的不算，那是命令在用调试器看别人。
#[cfg(any(target_os = "android", test, feature = "testing", phone))]
#[lean]
pub fn fell(root: u32) -> bool {
    use super::fmt::{Arg::{N, S}, fill, parse_u64};
    #[cfg(any(test, feature = "testing"))]
    if !PHONE.get() {
        return kill_group(root);
    }
    let root = root as i32;
    // SAFETY: 号是正的，只发给一个进程。
    let send = #[cold] |pid: i32, sig| unsafe { libc::kill(pid, sig) == 0 };
    // 名字只有 15 个字节，可能断在半个字上，所以不是 UTF-8 的也要读。
    let read = #[cold] |pid: i32, of: &str| String::from_utf8_lossy(&std::fs::read(fill("/proc/%/%", &[N(pid as u64), S(of)])).unwrap_or_default()).into_owned();
    // 跟踪它的那个线程是不是 `root` 里的。
    let ours = #[cold] |eye: i32| eye > 0 && fsx::stat(fill("/proc/%/task/%", &[N(root as u64), N(eye as u64)]).as_ref()).is_ok();
    // 最后一个括号后面的第几格：头一格是在做什么，第二十格是什么时候起来的。
    let cell = #[cold] |pid, n| read(pid, "stat").rsplit(')').next().and_then(#[cold] |s| Some(s.split_ascii_whitespace().nth(n)?.to_owned()));
    let born = #[cold] |pid| parse_u64(&cell(pid, 19)?);
    let mut all = Vec::new();
    // 不是它自己那一组的头的，号已经是别人的了。
    if root > 1 && sid(root) == root && send(root, libc::SIGSTOP) {
        all.push(root);
    }
    let (mut seen, mut left) = (0, 500);
    while seen < all.len() {
        // 信号发出去，不等于停住了：正起着一个新的，要等它起完才停。都停住了再看，才不会漏掉那一个。至多一共等半秒；
        // `D` 的只等 50 毫秒：`vfork` 的在等它起的那一个换成别的程序，那一个已经停住了，等不来。
        for &pid in &all[seen..] {
            while left > 0 && cell(pid, 0).is_some_and(#[cold] |s| matches!(&*s, "R" | "S") || s == "D" && left > 450) {
                left -= 1;
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        seen = all.len();
        let mut list = Vec::new();
        for pid in fsx::names("/proc".as_ref()).into_iter().flatten().filter_map(#[cold] |n| parse_u64(&n)) {
            let (pid, said) = (pid as i32, read(pid as i32, "status"));
            let get = #[cold] |key: &str| said.split('\n').find_map(#[cold] |l| parse_u64(l.strip_prefix(key)?.trim_ascii())).unwrap_or(0) as i32;
            // 正跟踪着的当它起的。
            list.push((pid, if ours(get("TracerPid:")) && born(pid) >= born(root) { root } else { get("PPid:") }));
        }
        // 从头找起：先前找到的可能又起了新的。
        let mut at = 0;
        while at < all.len() {
            for &(pid, by) in &list {
                if by == all[at] && pid as u32 != std::process::id() && !all.contains(&pid) {
                    send(pid, libc::SIGSTOP);
                    all.push(pid);
                }
            }
            at += 1;
        }
    }
    all.iter().skip(1).for_each(#[cold] |&pid| _ = send(pid, libc::SIGKILL));
    kill_group(root as u32)
}

/// 子进程是被哪个信号杀掉的。
pub fn exit_signal(st: ExitStatus) -> Option<i32> {
    st.signal()
}

/// 说明本机系统的那个文件的原文（`os-release`）；没有就是空的。
#[cfg(not(target_os = "macos"))]
pub fn os_release() -> String {
    std::fs::read_to_string("/etc/os-release").or_else(|_| std::fs::read_to_string("/usr/lib/os-release")).unwrap_or_default()
}

/// macOS 的写在一个属性表里：照 `os-release` 的写法交回名字和大版本（`26.6` 的 26）。
#[cfg(target_os = "macos")]
pub fn os_release() -> String {
    let text = std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist").unwrap_or_default();
    let version = text.split_once("<key>ProductVersion</key>").and_then(|x| x.1.split_once("<string>")).map_or("", |x| x.1);
    ["NAME=macOS\nVERSION_ID=", version.split(|c: char| !c.is_ascii_digit()).next().unwrap_or("")].concat()
}

#[cfg(test)]
mod tests {
    use super::super::peek;
    use super::*;

    /// 进程 `pid` 的名字，另外问的。
    #[cfg(not(target_os = "macos"))]
    fn comm(pid: u32) -> Option<String> {
        Some(std::fs::read_to_string(["/proc/", &pid.to_string(), "/comm"].concat()).ok()?.trim_end().to_owned())
    }
    #[cfg(target_os = "macos")]
    fn comm(pid: u32) -> Option<String> {
        let mut path = [0u8; 4096];
        // SAFETY: 长度如实给出，交回写了几个字节。
        let n = unsafe { libc::proc_pidpath(pid as i32, path.as_mut_ptr().cast(), path.len() as u32) };
        // 名字就是程序文件的，系统只记开头的 15 个字节。
        let name = std::str::from_utf8(&path[..n.max(0) as usize]).ok()?.rsplit('/').next()?;
        Some(name.chars().take(15).collect::<String>()).filter(|s| !s.is_empty())
    }

    /// 改过名的程序，两个名字算同一个；别的只认一样的，读不到的都不算。
    #[test]
    fn a_program_goes_by_its_old_name_too() {
        for (its, mine, want) in [("a", "a", true), ("a", "b", true), ("b", "a", true), ("c", "a", false), ("a", "c", false), ("c", "c", true), ("", "", false), ("", "a", false), ("a b", "a", false)] {
            assert_eq!(same(its, mine, "a b"), want, "{its} {mine}");
        }
    }

    /// 从起它的那一个往上报，到说停为止；一直报就报到头一个进程。
    #[test]
    fn the_processes_above_are_named_from_the_nearest() {
        let comm = |pid: u32| comm(pid).unwrap();
        let (mut first, mut all) = (Vec::new(), Vec::new());
        above(&mut |name| {
            first.push(name.to_owned());
            false
        });
        above(&mut |name| {
            all.push(name.to_owned());
            true
        });
        assert_eq!(first, [comm(std::os::unix::process::parent_id())]);
        assert_eq!((&all[0], all.last().unwrap()), (&first[0], &comm(1)));
    }

    /// 程序的名字里有括号、空格的照样认得出，再往上也数得对。自己先改成那样的名字，再起一个自己来看。
    #[test]
    fn a_process_above_may_have_brackets_in_its_name() {
        const NAME: &str = "a) S 1 (b";
        let up = std::os::unix::process::parent_id();
        if let Ok(grand) = std::env::var("YUJIAN_TEST_ABOVE") {
            let mut all = Vec::new();
            above(&mut |name| {
                all.push(name.to_owned());
                all.len() < 2
            });
            return assert_eq!(all, [NAME, &grand]);
        }
        let me = concat!(module_path!(), "::a_process_above_may_have_brackets_in_its_name").split_once("::").unwrap().1;
        let exe = std::env::current_exe().unwrap();
        let start = |grand: &str| std::process::Command::new(&exe).args(["--exact", me]).env("YUJIAN_TEST_ABOVE", grand).output().unwrap();
        #[cfg(not(target_os = "macos"))]
        let out = {
            let grand = comm(up).unwrap();
            let was = std::fs::read("/proc/self/comm").unwrap();
            std::fs::write("/proc/self/comm", NAME).unwrap();
            let out = start(&grand);
            std::fs::write("/proc/self/comm", was.trim_ascii_end()).unwrap();
            out
        };
        // 改不了自己的名字：先拿这样取名的一份起中间那一个，由它再起一个来看。
        #[cfg(target_os = "macos")]
        let own = fsx::test_dir("sys-above").join(NAME);
        #[cfg(target_os = "macos")]
        let out = if std::env::var_os("YUJIAN_TEST_NAMED").is_some() {
            start(&comm(up).unwrap())
        } else {
            std::fs::copy(&exe, &own).unwrap();
            std::process::Command::new(own).args(["--exact", me]).env("YUJIAN_TEST_NAMED", "1").output().unwrap()
        };
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
    }

    /// 随机数填满整块；内核里没有这个调用的也一样。只让这一条线程看不到它。
    #[test]
    fn random_bytes_fill_the_whole_buffer_with_or_without_the_call() {
        let full = || {
            let mut buf = [0; 4096];
            assert!(random(&mut buf));
            assert!(buf.chunks(16).all(|c| c.iter().any(|b| *b != 0)));
        };
        full();
        #[cfg(not(target_os = "macos"))] // 那里一直有
        let blind = move || {
            deny(libc::SYS_getrandom, libc::ENOSYS);
            // SAFETY: 只问一声，不往哪里写。
            assert_eq!(unsafe { (libc::syscall(libc::SYS_getrandom, core::ptr::null_mut::<u8>(), 0, 0), fsx::errno()) }, (-1, libc::ENOSYS));
            full();
        };
        #[cfg(not(target_os = "macos"))]
        std::thread::spawn(blind).join().unwrap();
    }

    /// 要动整个进程的（信号、描述符）：在另起的一个进程里跑，就是这条测试自己，带着记号。交回现在是不是在那里面。
    fn alone(name: &str) -> bool {
        if std::env::var_os("YUJIAN_TEST_ALONE").is_some() {
            return true;
        }
        let me = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", &["base::sys::tests::", name].concat(), "--nocapture", "--test-threads=1"]).env("YUJIAN_TEST_ALONE", "1").output().unwrap();
        let said = String::from_utf8_lossy(&me.stdout);
        assert!(me.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&me.stderr));
        false
    }

    /// 文件里写着的几个进程号，等到有 `n` 个为止。
    #[cfg(not(target_os = "macos"))]
    fn pids(at: &Path, n: usize) -> Vec<i32> {
        for _ in 0..1000 {
            let all: Vec<i32> = std::fs::read_to_string(at).unwrap_or_default().split_terminator('\n').filter_map(|l| l.parse().ok()).collect();
            if all.len() == n {
                return all;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("等不到 {n} 个：{:?}", std::fs::read_to_string(at));
    }

    /// 没有了，或者只差人收。
    #[cfg(not(target_os = "macos"))]
    fn over(pid: i32) -> bool {
        std::fs::read(["/proc/", &pid.to_string(), "/stat"].concat()).map_or(true, |s| String::from_utf8_lossy(&s).rsplit(") ").next().unwrap().starts_with('Z'))
    }

    /// 都没有了；等了十秒还在的，结束它，免得留在电脑上。
    #[cfg(not(target_os = "macos"))]
    fn all_over(all: &[i32]) -> bool {
        for _ in 0..1000 {
            if all.iter().all(|&p| over(p)) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // SAFETY: 都是这条测试起的，刚看过还在。
        all.iter().filter(|&&p| !over(p)).for_each(|&p| _ = unsafe { libc::kill(p, libc::SIGKILL) });
        false
    }

    /// 正一个接一个起进程的，整组停得掉，起到一半的那一个也不漏下。漏下的自己过三秒也没了。
    #[test]
    fn a_group_that_keeps_starting_more_is_stopped_whole() {
        for n in 0..60 {
            let many = c"for i in 1 2 3 4 5 6 7 8; do for j in 1 2 3 4 5; do sleep 3 & done; done; wait";
            let mut child = spawn_piped(SH, &[c"-c", many], &|_| true, &[], c".").unwrap().0;
            let group = -(child.id() as i32);
            std::thread::sleep(std::time::Duration::from_micros(n * 100));
            assert!(kill_group(child.id()));
            child.wait(0);
            // SAFETY: 0 只问还有没有，什么都不发。
            let left = || unsafe { libc::kill(group, 0) == 0 };
            for _ in 0..1000 {
                if !left() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert!(!left(), "第 {n} 次漏下了");
        }
    }

    /// 停掉一条命令，它起的、自己另开了一组的也一起没了；丢掉它也一样。别的命令不碰。下面几条只有手机上这样停，靠 `/proc` 找，macOS 上不试。
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn what_moved_to_its_own_session_ends_with_the_command() {
        PHONE.set(true);
        let dir = fsx::test_dir("fell");
        let at = CString::new(dir.to_str().unwrap()).unwrap();
        let run = |name: &str| {
            let cmd = ["echo $$ >> ", name, "; setsid sh -c 'echo $$ >> ", name, "; setsid sleep 300 & echo $! >> ", name, "; sleep 300' & echo $! >> ", name, "; wait"].concat();
            (spawn_piped(SH, &[c"-c", &CString::new(cmd).unwrap()], &|_| true, &[], &at).unwrap().0, dir.join(name))
        };
        let (other, first, second) = (run("别的"), run("一"), run("二"));
        let [other_pids, one, two] = [&other, &first, &second].map(|(_, f)| pids(f, 4));
        fell(first.0.id());
        assert!(all_over(&one), "{one:?}");
        drop(second.0);
        assert!(all_over(&two), "{two:?}");
        assert!(other_pids.iter().all(|&p| !over(p)), "{other_pids:?}");
        fell(other.0.id());
        assert!(all_over(&other_pids));
    }

    /// 同上，像 PRoot 那样跟踪着里面每一个进程的：放到后台、父进程先退出、又另开了一组的，也一起没了。它看着的、比它早起来的别人不碰。
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn what_a_tracer_still_holds_ends_with_it() {
        let me = concat!(module_path!(), "::what_a_tracer_still_holds_ends_with_it").split_once("::").unwrap().1;
        let on = |pid: i32, call, data: libc::c_long| {
            // SAFETY: 只跟踪自己起的、测试交来的进程。
            unsafe { libc::ptrace(call, pid, core::ptr::null_mut::<libc::c_void>(), data) == 0 }
        };
        if let Ok(work) = std::env::var("YUJIAN_TEST_TRACE") {
            let (cmd, old) = work.split_once('|').unwrap();
            // SAFETY: 等着被跟踪的那一下只叫信号处理函数里也能叫的。
            let first = unsafe {
                let mut c = std::process::Command::new("sh");
                std::os::unix::process::CommandExt::pre_exec(c.args(["-c", cmd]), || if libc::ptrace(libc::PTRACE_TRACEME, 0, 0, 0) == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }).spawn().unwrap()
            };
            let mut st = 0;
            // SAFETY: st 是合法的出参。
            unsafe { libc::waitpid(first.id() as i32, &mut st, 0) };
            assert!(on(first.id() as i32, libc::PTRACE_SETOPTIONS, (libc::PTRACE_O_TRACEFORK | libc::PTRACE_O_TRACEVFORK | libc::PTRACE_O_TRACECLONE) as _));
            assert!(on(first.id() as i32, libc::PTRACE_CONT, 0));
            // `PTRACE_SEIZE`：`libc` 没有写 Android 的这个名字。
            let held = on(old.parse().unwrap(), 0x4206, 0);
            println!("看着：{held}");
            loop {
                // SAFETY: 同上。
                let pid = unsafe { libc::waitpid(-1, &mut st, libc::__WALL) };
                if pid < 0 {
                    return;
                }
                if libc::WIFSTOPPED(st) {
                    let sig = libc::WSTOPSIG(st);
                    on(pid, libc::PTRACE_CONT, if sig == libc::SIGTRAP || sig == libc::SIGSTOP { 0 } else { sig as _ });
                }
            }
        }
        PHONE.set(true);
        let dir = fsx::test_dir("traced");
        let at = CString::new(dir.to_str().unwrap()).unwrap();
        // SAFETY: 只叫 `prctl`：有的系统上（yama）只许跟踪自己起的，它自己说一声谁都可以。
        let mut old = unsafe { std::os::unix::process::CommandExt::pre_exec(std::process::Command::new("sleep").arg("300"), || { libc::prctl(libc::PR_SET_PTRACER, -1 as libc::c_long); Ok(()) }).spawn().unwrap() };
        // 早起来的，照系统的钟（一下 10 毫秒）看得出来。
        std::thread::sleep(std::time::Duration::from_millis(30));
        let work = ["YUJIAN_TEST_TRACE=(setsid sh -c 'echo $$ >> 里; exec sleep 300' &); echo $$ >> 里; exec sleep 300|", &old.id().to_string()].concat();
        let exe = CString::new(std::env::current_exe().unwrap().to_str().unwrap()).unwrap();
        let (tracer, said) = spawn_piped(&exe, &[c"--exact", &CString::new(me).unwrap(), c"--nocapture", c"--test-threads=1"], &|_| true, &[&CString::new(work).unwrap()], &at).unwrap();
        let inside = pids(&dir.join("里"), 2);
        fell(tracer.id());
        assert!(all_over(&inside), "{inside:?}");
        assert!(!over(old.id() as i32));
        let mut told = [0; 4096];
        let n = read(said.as_raw_fd(), &mut told);
        assert!(String::from_utf8_lossy(&told[..n as usize]).contains("看着：true"));
        old.kill().unwrap();
        old.wait().unwrap();
    }

    /// 名字断在半个字上（内核只留 15 个字节）、另开了一组的，也停得掉。
    /// 新的 Ubuntu 上 `sleep` 照自己的名字办事，改了名字就不能用，GNU 的那一个另叫 `gnusleep`。
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_name_cut_inside_a_character_is_found_too() {
        PHONE.set(true);
        let dir = fsx::test_dir("fell-name");
        let at = CString::new(dir.to_str().unwrap()).unwrap();
        let cmd = c"cp $(command -v gnusleep || command -v sleep) a备份数据库; echo $$ >> p; setsid ./a备份数据库 300 & echo $! >> p; wait";
        let c = spawn_piped(SH, &[c"-c", cmd], &|_| true, &[], &at).unwrap().0;
        let all = pids(&dir.join("p"), 2);
        let name = ["/proc/", &all[1].to_string(), "/comm"].concat();
        while !std::fs::read(&name).unwrap().starts_with(b"a") {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(String::from_utf8(std::fs::read(&name).unwrap()).is_err());
        fell(c.id());
        assert!(all_over(&all), "{all:?}");
    }

    /// 号已经是别人的了（不是自己那一组的头），什么都不碰：不停住它，也不找它起的。
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_number_that_is_not_the_commands_is_left_alone() {
        PHONE.set(true);
        let dir = fsx::test_dir("fell-other");
        let mut other = std::process::Command::new("sh").args(["-c", "echo $$ >> p; sleep 300 & echo $! >> p; wait"]).current_dir(&dir).spawn().unwrap();
        let all = pids(&dir.join("p"), 2);
        assert!(!fell(other.id()));
        let state = |pid: &i32| std::fs::read_to_string(["/proc/", &pid.to_string(), "/stat"].concat()).unwrap().rsplit(") ").next().unwrap().as_bytes()[0];
        // 收到了停住的信号，不一定马上就停。
        std::thread::sleep(std::time::Duration::from_millis(50));
        let states: Vec<u8> = all.iter().map(state).collect();
        // SAFETY: 都是这条测试起的，还没有回收。
        all.iter().rev().for_each(|&p| _ = unsafe { libc::kill(p, libc::SIGKILL) });
        other.wait().unwrap();
        assert!(states.iter().all(|s| !b"TtZX".contains(s)), "{states:?}");
    }

    /// 要停的那一条正是起了自己的那一条：别的都停了，自己接着做完。
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_one_that_looks_does_not_stop_itself() {
        PHONE.set(true);
        if let Ok(root) = std::env::var("YUJIAN_TEST_ROOT") {
            assert!(fell(root.parse().unwrap()));
            return std::fs::write("做完了", "").unwrap();
        }
        let me = concat!(module_path!(), "::the_one_that_looks_does_not_stop_itself").split_once("::").unwrap().1;
        let dir = fsx::test_dir("fell-self");
        let at = CString::new(dir.to_str().unwrap()).unwrap();
        let exe = CString::new(["EXE=", std::env::current_exe().unwrap().to_str().unwrap()].concat()).unwrap();
        let cmd = CString::new(["echo $$ >> p; export YUJIAN_TEST_ROOT=$$; setsid \"$EXE\" --exact ", me, " > out 2>&1 & echo $! >> p; wait"].concat()).unwrap();
        let c = spawn_piped(SH, &[c"-c", &cmd], &|_| true, &[&exe], &at).unwrap().0;
        assert!(all_over(&pids(&dir.join("p"), 2)));
        assert!(dir.join("做完了").exists(), "{:?}", std::fs::read_to_string(dir.join("out")));
        drop(c);
    }

    /// 找的时候还不停地起新的、各自另开一组的，停下以后一个都不剩。它们都带着同一个环境变量。
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn nothing_started_while_looking_is_missed() {
        PHONE.set(true);
        let dir = fsx::test_dir("fell-storm");
        let at = CString::new(dir.to_str().unwrap()).unwrap();
        let mark = CString::new(["FELL_MARK=", dir.to_str().unwrap()].concat()).unwrap();
        let has = |all: &[u8], what: &[u8]| all.split(|&b| b == 0).any(|v| v == what);
        let with = || fsx::names("/proc".as_ref()).unwrap().into_iter().filter_map(|n| n.parse::<i32>().ok()).filter(|&p| has(&std::fs::read(["/proc/", &p.to_string(), "/environ"].concat()).unwrap_or_default(), mark.to_bytes()) && !over(p)).collect::<Vec<_>>();
        let cmd = c"for i in 1 2 3 4 5 6; do sh -c 'for j in $(seq 200); do setsid sleep 60 & sleep 0.002; done' & done; echo $$ >> p; wait";
        for _ in 0..10 {
            let _ = std::fs::remove_file(dir.join("p"));
            let c = spawn_piped(SH, &[c"-c", cmd], &|_| true, &[&mark], &at).unwrap().0;
            pids(&dir.join("p"), 1);
            std::thread::sleep(std::time::Duration::from_millis(30));
            fell(c.id());
            drop(c);
            std::thread::sleep(std::time::Duration::from_millis(50));
            let left = with();
            assert!(all_over(&left) && left.is_empty(), "{left:?}");
        }
    }

    /// 在 `cwd` 里跑 `cmd`，交回它写的和退出码；起不来的是错误号。
    fn run(cmd: &CStr, cwd: &CStr) -> Result<(String, Option<i32>), i32> {
        run_program(SH, &[c"-c", cmd], cwd)
    }

    fn run_program(prog: &CStr, args: &[&CStr], cwd: &CStr) -> Result<(String, Option<i32>), i32> {
        let (mut child, pipe) = spawn_piped(prog, args, &|_| true, &[], cwd)?;
        let (mut all, mut buf) = (Vec::new(), [0; 4096]);
        while ready(raw(&pipe), false, 10_000) == 1 {
            match read(raw(&pipe), &mut buf) {
                n if n > 0 => all.extend_from_slice(&buf[..n as usize]),
                n if n < 0 && matches!(fsx::errno(), EAGAIN | EINTR) => {}
                _ => break,
            }
        }
        Ok((String::from_utf8(all).unwrap(), child.wait(0).and_then(|s| s.code())))
    }

    /// 三个标准流可以各接各的，也不会把别的描述符带过去。
    #[test]
    fn the_three_streams_of_a_child_can_be_told_apart() {
        let [(from, mut to), (out, theirs), (err, wrong)] = [(); 3].map(|_| std::io::pipe().unwrap());
        let fds = [from.as_raw_fd(), theirs.as_raw_fd(), wrong.as_raw_fd()];
        let mut child = spawn(SH, &[c"-c", c"read -r x; echo \"got $x\"; echo bad >&2; cat"], &|_| true, &[], Some((c"/", fds))).unwrap();
        drop((from, theirs, wrong));
        std::io::Write::write_all(&mut to, "一😀\n二\n".as_bytes()).unwrap();
        // 写的一头这里关了它才读得到头：没有别的一份留在子进程里。
        drop(to);
        let all = [out, err].map(|p| std::io::read_to_string(p).unwrap());
        assert_eq!(all, ["got 一😀\n二\n", "bad\n"]);
        assert_eq!(child.wait(0).and_then(|s| s.code()), Some(0));
    }

    /// 起不来的错误号。
    fn fault(prog: &CStr, args: &[&CStr], apart: bool) -> Option<i32> {
        spawn(prog, args, &|_| true, &[], apart.then_some((c"/", [0; 3]))).err()
    }

    /// 还有没有没收的子进程，本进程开着几个描述符。
    fn left() -> (i32, usize) {
        // SAFETY: 只问一声；这里没有别的子进程。
        let kid = unsafe { libc::waitpid(-1, core::ptr::null_mut(), libc::WNOHANG) };
        (kid, peek::opened().len())
    }

    /// 命令那边：不屏蔽信号；本程序不理的照样不理，只有 SIGPIPE、SIGCHLD 换回照常；自成一个会话；在写的目录里；只有三个标准流。起不来的错误号都
    /// 说得出，不留没有收的进程，也不多开描述符，本程序自己屏蔽哪些不变。
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_command_starts_clean_and_a_failure_says_why() {
        if !alone("a_command_starts_clean_and_a_failure_says_why") {
            return;
        }
        // 32 起的不看：Android 的 C 库自己留着几个，哪个进程都屏蔽。
        const OLD: u64 = (1 << 31) - 1;
        let sigs = |mask: bool| {
            let said = std::fs::read_to_string("/proc/thread-self/status").unwrap();
            u64::from_str_radix(said.lines().find_map(|l| l.strip_prefix(if mask { "SigBlk:" } else { "SigIgn:" })).unwrap().trim(), 16).unwrap() & OLD
        };
        let bit = |sig: i32| 1u64 << (sig - 1);
        // SAFETY: 这个进程里只有这一条测试。
        unsafe {
            [libc::SIGPIPE, libc::SIGUSR1].iter().for_each(|&s| _ = libc::signal(s, libc::SIG_IGN));
            let mut some: libc::sigset_t = core::mem::zeroed();
            libc::sigaddset(&mut some, libc::SIGWINCH);
            libc::pthread_sigmask(libc::SIG_BLOCK, &some, core::ptr::null_mut());
        }
        let was = (sigs(true), left());
        assert!(was.0 == bit(libc::SIGWINCH) && sigs(false) & bit(libc::SIGPIPE) != 0);
        // `read` 是 shell 自己做的：看的是它，不是它起的程序。
        let (said, code) = run(c"while read a b; do case $a in SigBlk:|SigIgn:) echo $b;; esac; done < /proc/$$/status; read a b c d e f g < /proc/$$/stat; echo $(($f-$$)) $(($e-$$)); pwd; exit 7", c"/proc").unwrap();
        let lines: Vec<&str> = said.lines().collect();
        let set = |k: usize| u64::from_str_radix(lines[k], 16).unwrap() & OLD;
        assert_eq!((set(0), set(1) & bit(libc::SIGUSR1), set(1) & (bit(libc::SIGPIPE) | bit(libc::SIGCHLD))), (0, bit(libc::SIGUSR1), 0), "{said}");
        assert_eq!((&lines[2..], code), (&["0 0", "/proc"][..], Some(7)));
        // Android 的 shell 一起来自己就不屏蔽了，所以屏蔽哪些另外看一个不是 shell 的。
        let cat = if cfg!(target_os = "android") { c"/system/bin/cat" } else { c"/bin/cat" };
        let (said, _) = run_program(cat, &[c"/proc/self/status"], c"/").unwrap();
        let mask = said.lines().find_map(|l| l.strip_prefix("SigBlk:")).unwrap().trim();
        assert_eq!(u64::from_str_radix(mask, 16).unwrap() & OLD, 0, "{said}");
        // 不理 SIGCHLD 的时候系统替它收，问不到退出码；命令那边照样是照常的。
        // SAFETY: 同上。
        unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
        let (said, _) = run(c"while read a b; do case $a in SigIgn:) echo $b;; esac; done < /proc/$$/status", c"/").unwrap();
        assert_eq!(u64::from_str_radix(said.trim(), 16).unwrap() & bit(libc::SIGCHLD), 0, "{said}");
        // SAFETY: 同上。
        unsafe { libc::signal(libc::SIGCHLD, libc::SIG_DFL) };
        let long = CString::new(vec![b'a'; 200 << 10]).unwrap();
        assert_eq!(run(c"echo x", c"/没有").err(), Some(libc::ENOENT));
        for apart in [true, false] {
            for (prog, args, why) in [(c"/no/such", &[][..], libc::ENOENT), (c"/proc/self/maps", &[], libc::EACCES), (c"/proc", &[], libc::EACCES), (SH, &[c"-c", c"true", &long], libc::E2BIG)] {
                assert_eq!(fault(prog, args, apart), Some(why), "{prog:?} {apart}");
            }
        }
        assert_eq!((sigs(true), left()), was);
    }

    /// 同上。那边屏蔽、不理哪几个，由 perl 自己问；单条参数再长也起得来，长过全部的上限才起不来。
    #[cfg(target_os = "macos")]
    #[test]
    fn a_command_starts_clean_and_a_failure_says_why() {
        if !alone("a_command_starts_clean_and_a_failure_says_why") {
            return;
        }
        // SAFETY: 这个进程里只有这一条测试；出参由系统填好。
        let blocked = || unsafe {
            let mut old: libc::sigset_t = core::mem::zeroed();
            libc::pthread_sigmask(libc::SIG_BLOCK, core::ptr::null(), &mut old);
            (1..32).filter(|&n| libc::sigismember(&old, n) == 1).collect::<Vec<_>>()
        };
        // SAFETY: 同上。
        unsafe {
            [libc::SIGPIPE, libc::SIGUSR1].iter().for_each(|&s| _ = libc::signal(s, libc::SIG_IGN));
            let mut some: libc::sigset_t = core::mem::zeroed();
            libc::sigaddset(&mut some, libc::SIGWINCH);
            libc::pthread_sigmask(libc::SIG_BLOCK, &some, core::ptr::null_mut());
        }
        let was = (blocked(), left());
        assert_eq!(was.0, [libc::SIGWINCH]);
        const ASK: &CStr = c"use POSIX; my $o = POSIX::SigSet->new; sigprocmask(SIG_BLOCK, POSIX::SigSet->new, $o); print join(' ', grep { $o->ismember($_) } 1..31), \"\\n\"; print join(' ', grep { my $a = POSIX::SigAction->new; sigaction($_, undef, $a); $a->handler eq 'IGNORE' } 1..31), \"\\n\"; print getpgrp() - $$, ' ', syscall(310, 0) - $$, \"\\n\", getcwd(), \"\\n\"; exit 7";
        // perl 自己不理 SIGFPE，起测试的那一层可能不理 SIGINT、SIGQUIT。
        let say = || {
            let (said, code) = run_program(c"/usr/bin/perl", &[c"-e", ASK], c"/usr").unwrap();
            let lines: Vec<&str> = said.lines().collect();
            let deaf: Vec<i32> = lines[1].split(' ').map(|n| n.parse().unwrap()).collect();
            assert_eq!([libc::SIGUSR1, libc::SIGPIPE, libc::SIGCHLD].map(|s| deaf.contains(&s)), [true, false, false], "{said}");
            assert_eq!((lines[0], &lines[2..], code), ("", &["0 0", "/usr"][..], Some(7)));
        };
        say();
        // 不理 SIGCHLD 的时候系统替它收，问不到退出码；命令那边照样是照常的。
        // SAFETY: 同上。
        unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
        assert_eq!(run(c"exit 7", c"/").unwrap().1, None);
        // SAFETY: 同上。
        unsafe { libc::signal(libc::SIGCHLD, libc::SIG_DFL) };
        let long = CString::new(vec![b'a'; 2 << 20]).unwrap();
        assert_eq!(run(c"echo x", c"/没有").err(), Some(libc::ENOENT));
        for apart in [true, false] {
            for (prog, args, why) in [(c"/no/such", &[][..], libc::ENOENT), (c"/etc/hosts", &[], libc::EACCES), (c"/etc", &[], libc::EACCES), (SH, &[c"-c", c"true", &long], libc::E2BIG)] {
                assert_eq!(fault(prog, args, apart), Some(why), "{prog:?} {apart}");
            }
        }
        // 没有起成的那个进程，系统过一小会儿才收走。
        for _ in 0..500 {
            if left() == was.1 {
                break;
            }
            ready(-1, false, 10);
        }
        assert_eq!((blocked(), left()), was);
    }

    /// 本程序自己的三个标准流关着哪几个，命令的都接得好，起不来的都说得出。
    #[test]
    fn a_command_has_its_streams_when_ours_are_closed() {
        if !alone("a_command_has_its_streams_when_ours_are_closed") {
            return;
        }
        let mut all = Vec::new();
        for shut in 1..8 {
            // SAFETY: 这个进程里只有这一条测试；先存一份，跑完放回去。
            let keep = unsafe { [0, 1, 2].map(|fd| libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 50)) };
            (0..3).filter(|fd| shut >> fd & 1 == 1).for_each(close);
            let got = (run(c"exec 9<&0 || exit 5; echo out; echo err >&2", c"/"), fault(c"/no/such", &[], true), fault(c"/no/such", &[], false));
            // SAFETY: 同上。
            (0..3).for_each(|fd| unsafe { _ = libc::dup2(keep[fd as usize], fd) });
            keep.into_iter().for_each(close);
            all.push((shut, got));
        }
        for (shut, got) in all {
            assert_eq!(got, (Ok(("out\nerr\n".into(), Some(0))), Some(libc::ENOENT), Some(libc::ENOENT)), "{shut:03b}");
        }
    }

    /// 起自己去问系统的那一份，不看本进程的环境：它在解析的线程上起，主线程可能正在换那张表。表的地址写成一个读不得的，看一眼就崩。
    #[cfg(target_os = "macos")]
    #[test]
    fn asking_the_system_does_not_look_at_our_environment() {
        use super::super::roots;
        if !alone("asking_the_system_does_not_look_at_our_environment") {
            return;
        }
        // 起来的还是这个测试程序，不认得这个参数，说一句就退出。
        assert!(!roots::attend(c"--no-such-option"));
        // SAFETY: 这个进程里只有这一条测试，换回来以前没有别的看它。
        let child = unsafe {
            let was = environ;
            environ = core::ptr::without_provenance(8);
            let child = roots::again(&[c"x"], [0; 3]);
            environ = was;
            child
        };
        assert!(child.unwrap().wait(0).is_some_and(|how| !how.success()));
    }

    /// 信号密集地来、别的线程不停地分配，几条线一起起命令：都起得来，错误号都对，什么都不留。
    #[test]
    fn commands_start_in_a_storm_of_signals() {
        use core::sync::atomic::AtomicBool;
        extern "C" fn hit(_: i32) {}
        if !alone("commands_start_in_a_storm_of_signals") {
            return;
        }
        // SAFETY: 这个进程里只有这一条测试。不带 SA_RESTART：系统调用会被打断。
        unsafe {
            let mut on: libc::sigaction = core::mem::zeroed();
            on.sa_sigaction = hit as extern "C" fn(i32) as usize;
            [libc::SIGALRM, libc::SIGCHLD].iter().for_each(|&s| _ = libc::sigaction(s, &on, core::ptr::null_mut()));
        }
        let (was, stop) = (left(), AtomicBool::new(false));
        std::thread::scope(|s| {
            s.spawn(|| {
                while !stop.load(Relaxed) {
                    std::hint::black_box((1..200).map(|n| vec![1u8; n * 37]).collect::<Vec<_>>());
                }
            });
            s.spawn(|| {
                while !stop.load(Relaxed) {
                    // SAFETY: 发给自己，上面接着。
                    unsafe { libc::kill(libc::getpid(), libc::SIGALRM) };
                    std::thread::sleep(core::time::Duration::from_micros(30));
                }
            });
            let one = |n: usize| {
                if n % 2 == 1 {
                    return fault(c"/no/such", &[], true) == Some(libc::ENOENT);
                }
                let mut child = spawn(SH, &[c"-c", c"exit 7"], &|_| true, &[], Some((c"/", [0; 3]))).unwrap();
                child.wait(0).and_then(|s| s.code()) == Some(7)
            };
            let all: Vec<_> = (0..4).map(|_| s.spawn(move || (0..60).filter(|&n| !one(n)).count())).collect();
            let bad: Vec<_> = all.into_iter().map(|t| t.join().unwrap_or(99)).collect();
            stop.store(true, Relaxed);
            assert_eq!(bad, [0; 4]);
        });
        assert_eq!(left(), was);
    }

    /// 开不了空设备的（系统盘坏了、沙箱里没有）：标准输入接一根没有人写的管道，一读就到头。
    #[test]
    fn a_command_without_the_null_device_reads_nothing() {
        if !alone("a_command_without_the_null_device_reads_nothing") {
            return;
        }
        let mut ends = [0; 2];
        // SAFETY: ends 是两个元素的数组。
        assert_eq!(unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        close(ends[1]);
        EMPTY.store(ends[0], Relaxed);
        assert_eq!(run(c"if read x; then echo 有; else echo 没有; fi; [ -p /dev/fd/0 ] && echo 管道", c"/"), Ok(("没有\n管道\n".into(), Some(0))));
    }

    /// 再起自己照真的路径；起得来，也不经 `/proc`。
    #[cfg(any(target_os = "android", target_os = "macos"))]
    #[test]
    fn this_program_is_started_by_its_real_path() {
        use std::os::unix::ffi::OsStrExt;
        let real = std::env::current_exe().unwrap();
        assert_eq!((own_exe().as_bytes(), own_path().as_deref().map(CStr::to_bytes)), (real.as_os_str().as_bytes(), Some(real.as_os_str().as_bytes())));
        assert!(!real.starts_with("/proc"));
    }
}
