//! 画在 shell 提示符下面的那个进程和 shell 之间的交接（`head/shell.rs`）：分出一个留在后台的进程，下一次把终端交给它，有东西要画时告诉 shell。
//! 都只有装了 shell 集成的人用得到。

use crate::base::split::lean;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::sys::{EINTR, Fd, Pipe, STDERR, STDIN, STDOUT, raw, read, send};
#[cfg(target_os = "android")]
use super::sys;
use super::{ev, fsx};
#[cfg(target_os = "macos")]
use super::mac as libc;

/// 从 shell 的 `$(…)` 里运行的：标准输入、标准输出都换成标准错误接着的终端，交回原来的标准输出，写到那里的由 shell 收走。
#[cold]
pub fn face_tty() -> Fd {
    // SAFETY: 三个编号都开着；交回的是新的一个。
    unsafe {
        let out = libc::fcntl(STDOUT, libc::F_DUPFD_CLOEXEC, 3);
        libc::dup2(STDERR, STDIN);
        libc::dup2(STDERR, STDOUT);
        out
    }
}

#[cfg(not(any(target_os = "android", target_os = "macos")))]
unsafe extern "C" {
    /// 不替别的线程收拾锁的 `fork`：链接了那一个，平常每起一个线程都要多绕几步。
    fn _Fork() -> libc::pid_t;
}
/// Android 到 API 35 才有 `_Fork`，macOS 没有；它们的 `fork` 不会让起线程多绕几步。
#[cfg(any(target_os = "android", target_os = "macos"))]
use libc::fork as _Fork;

/// 分成两个进程：原来的交回 `true`；新的不在终端的会话里，人在那里按 `Ctrl+C`、关掉窗口，信号都到不了它。分不出来的，接着的都由原来的办。
/// 只在还没有起别的线程的时候调。
#[cold]
pub fn part() -> bool {
    // SAFETY: 只有这一个线程，新的那个里锁和堆都是好的。
    unsafe {
        let pid = _Fork();
        if pid <= 0 {
            libc::setsid();
        }
        pid > 0
    }
}

/// 一条连接的两头。
#[cold]
pub fn pair() -> (Option<Pipe>, Option<Pipe>) {
    let mut fds = [0; 2];
    // SAFETY: 填好的两个描述符归这里。
    unsafe { (libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0, fds.as_mut_ptr()) == 0).then(|| fds.map(|fd| Pipe::from_raw_fd(fd)).into()).unzip() }
}

/// 开一个套接字，照 `how`（`bind` 或者 `connect`）接到 `path` 上。
#[lean]
fn socket(path: &Path, how: unsafe extern "C" fn(Fd, *const libc::sockaddr, libc::socklen_t) -> Fd) -> Option<Pipe> {
    let path = path.as_os_str().as_bytes();
    // SAFETY: 全零的地址合法；路径比它放得下的短，后面还有零；开的描述符归这里。
    unsafe {
        let mut at: libc::sockaddr_un = core::mem::zeroed();
        at.sun_family = libc::AF_UNIX as _;
        // 空的不行：全是零的名字不在目录里，谁都连得上。
        if path.is_empty() || path.len() >= at.sun_path.len() {
            return None;
        }
        core::ptr::copy_nonoverlapping(path.as_ptr().cast(), at.sun_path.as_mut_ptr(), path.len());
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0);
        (fd >= 0).then(|| Pipe::from_raw_fd(fd)).filter(|_| how(fd, (&raw const at).cast(), size_of_val(&at) as _) == 0)
    }
}

/// 在 `path` 等人来连。上一个被强行结束的可能留下了文件，这时已经没有人在等了。
#[cold]
pub fn listen(path: &Path) -> Option<Pipe> {
    let _ = std::fs::remove_file(path);
    // SAFETY: 描述符开着。
    socket(path, libc::bind).filter(|p| unsafe { libc::listen(raw(p), 8) } == 0)
}

/// 连上在 `path` 等着的那个进程。
#[cold]
pub fn dial(path: &Path) -> Option<Pipe> {
    socket(path, libc::connect)
}

/// 有人来连了：接起来。
#[cold]
pub fn answer(door: Fd) -> Option<Pipe> {
    // SAFETY: 不要对方的地址；交回来的归调用的一方。
    unsafe {
        let fd = libc::accept4(door, core::ptr::null_mut(), core::ptr::null_mut(), libc::SOCK_CLOEXEC);
        (fd >= 0).then(|| Pipe::from_raw_fd(fd))
    }
}

/// 跟着一段字节一起交过去的几个描述符。
#[repr(C)]
struct Lot<const N: usize> {
    head: libc::cmsghdr,
    fds: [Fd; N],
}

impl<const N: usize> Lot<N> {
    fn new(fds: [Fd; N]) -> Lot<N> {
        // SAFETY: 全零的头合法。
        let mut head: libc::cmsghdr = unsafe { core::mem::zeroed() };
        // 不能写整个 `Lot` 的大小：末尾补齐的那几个字节会当成又一个描述符。
        (head.cmsg_len, head.cmsg_level, head.cmsg_type) = ((size_of::<libc::cmsghdr>() + size_of_val(&fds)) as _, libc::SOL_SOCKET, libc::SCM_RIGHTS);
        Lot { head, fds }
    }
}

/// 从那边拿来的环境变量：各项以 NUL 结尾的一整段，和指着它们的表。用着的时候不能丢。
pub type Env = (Vec<u8>, Vec<*const libc::c_char>);

/// `how` 和 `lot` 合成的消息；交来的三样都要活到用完它。
fn message<const N: usize>(io: &mut libc::iovec, how: &mut [u8], lot: &mut Lot<N>) -> libc::msghdr {
    *io = libc::iovec { iov_base: how.as_mut_ptr().cast(), iov_len: how.len() };
    // SAFETY: 全零的是一条空消息。
    let mut m: libc::msghdr = unsafe { core::mem::zeroed() };
    (m.msg_iov, m.msg_iovlen) = (io, 1);
    (m.msg_control, m.msg_controllen) = ((lot as *mut Lot<N>).cast(), size_of::<Lot<N>>() as _);
    m
}

/// [`offer`] 交得怎样。
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sent {
    All,
    /// 描述符和前面一段交过去了，后面的写不下。
    Part,
    /// 排满了，什么都没有交。
    Full,
    /// 对面没了，或者交不了。
    Gone,
}

/// 用 [`offer`] 交的每一行以它开头，JSON 里不会有没转义的这个字。对面只认最后一个后面的：写了一半的那一行没有末尾的换行，会和下一行连在一起。
pub const HEAD: u8 = 0x1e;

/// 把 `line` 连同描述符 `fd` 交给连接另一头的进程（见 [`receive`]），不等。自己手上的那一份照旧开着，是本机套接字的，关掉以前先叫 [`ev::Loop::lend`]，
/// 写了一半的也算交了。对面只叫了 `shutdown` 的，macOS 上也报排满（26.6 上实测），等不到头；这里没有哪里这样叫。
#[lean]
pub fn offer(peer: Fd, line: &mut [u8], fd: Fd) -> Sent {
    // 那里往外写不认 `MSG_DONTWAIT`，排满了会停住（26.6 上实测；收认得）。
    #[cfg(target_os = "macos")]
    ev::nonblock(peer);
    // SAFETY: 全零的 `iovec` 合法，几样都活到函数结束。
    let n = unsafe {
        let mut io = core::mem::zeroed();
        libc::sendmsg(peer, &message(&mut io, line, &mut Lot::new([fd])), libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT)
    };
    match n {
        n if n == line.len() as isize => Sent::All,
        0.. => Sent::Part,
        // 后两个是在路上的描述符太多、内核一时没有地方。
        _ if matches!(fsx::errno(), libc::EAGAIN | EINTR | libc::ETOOMANYREFS | libc::ENOBUFS) => Sent::Full,
        // 带着描述符的，那里排满了有时报头一个，不报 `EAGAIN`（26.6 上实测）；后一个是这一种协议的套接字一共占的内存到了上限（xnu
        // `uipc_socket.c` 的 `sosendcheck` 问的是 `proto_memacct_limited(so->so_proto)`，按协议算）。
        #[cfg(target_os = "macos")]
        _ if matches!(fsx::errno(), libc::EMSGSIZE | libc::ENOMEM) => Sent::Full,
        _ => Sent::Gone,
    }
}

/// 同 [`offer`]，只问是不是都交了。
#[cfg(any(test, feature = "testing"))]
pub fn pass(peer: Fd, line: &mut [u8], fd: Fd) -> bool {
    offer(peer, line, fd) == Sent::All
}

/// 收下 [`offer`] 交来的，读进 `buf`：读到几个字节（同 [`read`]），和跟着来的描述符。
#[lean]
pub fn receive(peer: Fd, buf: &mut [u8]) -> (isize, Option<Pipe>) {
    // SAFETY: 同上；收到的描述符归这里，只包一次。没有收到的，`msg_controllen` 是 0。
    unsafe {
        let (mut io, mut lot) = (core::mem::zeroed(), core::mem::zeroed::<Lot<1>>());
        let mut m = message(&mut io, buf, &mut lot);
        let n = libc::recvmsg(peer, &mut m, libc::MSG_CMSG_CLOEXEC);
        let came = n > 0 && m.msg_controllen as usize >= size_of::<libc::cmsghdr>() + size_of::<Fd>();
        #[cfg(target_os = "macos")]
        if came {
            send(peer, b"\n");
        }
        (n, came.then(|| Pipe::from_raw_fd(lot.fds[0])))
    }
}

/// [`offer`] 交过去的，对面又收下了几个：[`receive`] 每收下一个回一个字节，那条连接上不说别的。对面没了的是 `None`。不等。
#[cfg(target_os = "macos")]
pub fn taken(peer: Fd) -> Option<usize> {
    let mut buf = [0u8; 64];
    // SAFETY: 长度如实给出。
    match unsafe { libc::recv(peer, buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT) } {
        n @ 1.. => Some(n as usize),
        0 => None,
        _ => matches!(fsx::errno(), libc::EAGAIN | EINTR).then_some(0),
    }
}

/// 把三个标准流、工作目录、环境变量连同 `how` 交给连接另一头的进程（见 [`take_over`]）。它收下了才是真的：正要退出的不会来收。
#[lean]
pub fn hand_over(peer: Fd, how: u8) -> bool {
    let mut how = [how];
    // SAFETY: 全零的 `Lot`、`iovec` 都合法，几样都活到函数结束；开的目录只关这一次。
    unsafe {
        let here = libc::open(c".".as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
        #[cfg(not(target_os = "macos"))]
        let env = libc::open(c"/proc/self/environ".as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC);
        #[cfg(target_os = "macos")]
        let (env, to) = {
            let mut ends = [-1; 2];
            libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC);
            ends.into()
        };
        let (mut io, mut lot) = (core::mem::zeroed(), Lot::new([STDIN, STDOUT, STDERR, here, env]));
        let sent = libc::sendmsg(peer, &message(&mut io, &mut how, &mut lot), libc::MSG_NOSIGNAL);
        libc::close(here);
        libc::close(env);
        // 环境变量比一根管道装得下的长，要等那边收下、开始读才写。那边没有收的，这里已经没有人读，马上写不进去。
        #[cfg(target_os = "macos")]
        {
            let mut var = super::sys::environ;
            while !(*var).is_null() && super::sys::write_all(to, core::ffi::CStr::from_ptr(*var).to_bytes_with_nul()) == 0 {
                var = var.add(1);
            }
            libc::close(to);
        }
        sent == 1 && read(peer, &mut how) == 1
    }
}

/// 收下 [`hand_over`] 交来的：从这里起，三个标准流、工作目录、环境变量（放在 `env` 里）都是那边的。交回 `how`。
#[lean]
pub fn take_over(peer: Fd, env: &mut Env) -> Option<u8> {
    let mut how = [0];
    // SAFETY: 同上；收到的五个描述符归这里，换好以后各关一次。环境变量的表以空指针收尾，指着的都在 `env` 里；只有这个线程用它，旧的那份换掉
    // 以后才丢。
    unsafe {
        let (mut io, mut lot) = (core::mem::zeroed(), core::mem::zeroed::<Lot<5>>());
        let mut m = message(&mut io, &mut how, &mut lot);
        if libc::recvmsg(peer, &mut m, libc::MSG_CMSG_CLOEXEC) != 1 || (m.msg_controllen as usize) < size_of::<Lot<5>>() {
            return None;
        }
        for (to, &fd) in lot.fds[..4].iter().enumerate() {
            if to < 3 { libc::dup2(fd, to as Fd) } else { libc::fchdir(fd) };
            libc::close(fd);
        }
        // 那边还等着回音，读得完整。不用 `read_to_end`：它有约 900 字节，会落在平常走的一段里。
        let (mut all, mut buf) = (Vec::new(), [0; 4096]);
        while let n @ 1.. = read(lot.fds[4], &mut buf) {
            all.extend_from_slice(&buf[..n as usize]);
        }
        libc::close(lot.fds[4]);
        let list: Vec<*const libc::c_char> = all.split_inclusive(|&b| b == 0).map(|var| var.as_ptr().cast()).chain([core::ptr::null()]).collect();
        super::sys::environ = list.as_ptr();
        *env = (all, list);
    }
    send(peer, &how);
    Some(how[0])
}

/// 自己的终端，多开着一份。macOS 上没有人开着的终端就不记得是谁的了（xnu `bsd/kern/tty.c` 的 `ttyclose`）：直接由终端起的程序 [`step_aside`] 以后，
/// 按 `Ctrl+C`、关窗口都到不了它。
#[cfg(target_os = "macos")]
#[cold]
pub fn own_tty() -> Option<std::fs::File> {
    std::fs::File::open("/dev/tty").ok()
}

/// 三个标准流换成空设备，不再占着终端。
#[cold]
pub fn step_aside() {
    if let Ok(nul) = std::fs::File::options().read(true).write(true).open("/dev/null").map(OwnedFd::from) {
        // SAFETY: 四个编号都开着。
        (0..3).for_each(|fd| unsafe { _ = libc::dup2(raw(&nul), fd) });
    }
}

/// 画完以前等着，收到的信号转给在画的那个。`Ctrl+Z` 不理会：停得下的只有这个进程，在画的收不到，会接着画在提示符上。
#[cold]
pub fn attend(peer: &Pipe) {
    // SAFETY: 只改一种信号的处置。
    unsafe { libc::signal(libc::SIGTSTP, libc::SIG_IGN) };
    ev::relay(raw(peer));
    // 转信号的时候会被打断。
    while match read(raw(peer), &mut [0]) {
        n if n < 0 => fsx::errno() == EINTR,
        n => n > 0,
    } {}
}

/// 进程 `pid` 退出以后就读得到的描述符；系统没有这一样的是 `None`。Android 11 以前不许应用里的程序叫它，一叫就结束整个进程，所以先问版本：
/// 那时的，自己的子进程由线程等（[`super::wait`]），别人的隔几秒看一次（[`born`]）。
#[cold]
pub fn farewell(pid: u32) -> Option<Pipe> {
    #[cfg(target_os = "android")]
    if sys::api() < 30 {
        return None;
    }
    #[cfg(target_os = "macos")]
    return libc::farewell(pid);
    // SAFETY: 交回来的归调用的一方。
    #[cfg(not(target_os = "macos"))]
    unsafe {
        let fd = libc::syscall(libc::SYS_pidfd_open, pid, 0) as Fd;
        (fd >= 0).then(|| Pipe::from_raw_fd(fd))
    }
}

/// 进程 `pid` 是什么时候起的（开机以来多少格）；没有了的、退出了还没有人收的是 `None`。进程没了，它的号会给别的进程，那一个的不一样。
#[cfg(any(target_os = "android", all(test, not(target_os = "macos"))))]
#[lean]
pub fn born(pid: u32) -> Option<u64> {
    let stat = std::fs::read(["/proc/", &pid.to_string(), "/stat"].concat()).ok()?;
    // `1234 (zsh) S 1 …`：名字里什么字节都可能有，最后一个括号后面，头一格是状态，第二十格是它。
    let mut rest = core::str::from_utf8(stat.rsplit(|&b| b == b')').next()?).ok()?.split_ascii_whitespace();
    rest.next().filter(|s| !matches!(*s, "Z" | "X"))?;
    rest.nth(18)?.parse().ok()
}

/// 告诉那个 shell 有东西要画。用 `SIGURG`：没有接它的程序收到了也不会退出，人可能已经在那里 `exec` 了别的。
#[cold]
pub fn ring(pid: u32) {
    // SAFETY: 只发一个信号。
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGURG) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::sys::{EAGAIN, ready};

    /// 没有地方放的、路径太长的都开不了。
    #[test]
    fn a_door_needs_a_place() {
        for path in ["", &"长".repeat(99)] {
            assert!(listen(Path::new(path)).is_none(), "{path}");
        }
    }

    /// 交过去的那一份和原来的是同一条连接，自己的一份关了也照样用；没有带描述符的照普通的读。那边不收、没了的说得出来，不等。
    #[test]
    fn an_open_connection_is_passed_on() {
        let two = || { let (a, b) = pair(); (a.unwrap(), b.unwrap()) };
        let ((here, there), (near, far)) = (two(), two());
        assert!(pass(raw(&here), &mut "甲😀\n".to_owned().into_bytes(), raw(&far)));
        let mut lp = ev::Loop::new();
        lp.lend(Some(raw(&here)), Some(raw(&far)));
        drop(far);
        let mut buf = [0; 64];
        let (n, got) = receive(raw(&there), &mut buf);
        assert_eq!(&buf[..n as usize], "甲😀\n".as_bytes());
        lp.lend(None, None);
        let got = got.unwrap();
        send(raw(&got), b"ok");
        assert_eq!((read(raw(&near), &mut buf), &buf[..2]), (2, &b"ok"[..]));
        drop(got);
        assert_eq!(read(raw(&near), &mut buf), 0, "只有那一份还开着");
        send(raw(&here), b"x");
        assert!(matches!(receive(raw(&there), &mut buf), (1, None)));
        let mut big = vec![b'x'; 60_000];
        assert!((0..100).any(|_| !pass(raw(&here), &mut big, raw(&near))), "没有人读，总会排满");
        // 排满了和对面没了要分得开：当成没了的，会另起一个来换掉它，在路上的几条都断开。
        let full = (0..10_000).map(|_| offer(raw(&here), &mut [b'x'; 100], raw(&near))).find(|s| !matches!(s, Sent::All | Sent::Part));
        assert_eq!(full, Some(Sent::Full), "{}", fsx::errno());
        drop(there);
        // 别的测试正在起子进程的话，那个子进程换成新程序以前手里也有一份：读到头，才是都关了。头前面可能还有收下时回的字节；`pass` 把它设成了不等的。
        while {
            ready(raw(&here), false, -1);
            let n = read(raw(&here), &mut buf);
            n > 0 || n < 0 && fsx::errno() == EAGAIN
        } {}
        assert_eq!(offer(raw(&here), &mut [1], raw(&near)), Sent::Gone);
        let (here, there) = two();
        drop(there);
        assert!(matches!(receive(raw(&here), &mut buf), (0, None)));
    }

    /// 同一个进程每次问都一样，后起的不比先起的早；没有了的、没有人收的、没有这个号的都问不到。
    #[cfg(not(target_os = "macos"))] // 那里 [`farewell`] 一直开得出来，用不到它
    #[test]
    fn a_process_is_known_by_when_it_was_born() {
        let me = born(std::process::id()).unwrap();
        let mut child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        let its = born(child.id()).unwrap();
        assert!(its >= me && born(child.id()) == Some(its) && born(std::process::id()) == Some(me));
        child.kill().unwrap();
        // 还没有收的，`/proc` 里还在。
        while born(child.id()).is_some() {
            std::thread::yield_now();
        }
        child.wait().unwrap();
        assert_eq!([born(child.id()), born(0), born(u32::MAX)], [None; 3]);
    }

    /// 这里的系统让叫的，子进程退出以后读得到。
    #[test]
    fn the_end_of_a_process_can_be_waited_for() {
        #[cfg(target_os = "android")]
        assert!((24..100).contains(&sys::api()), "{}", sys::api());
        let mut child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        if let Some(end) = farewell(child.id()) {
            assert_eq!(super::super::sys::ready(raw(&end), false, 0), 0);
            child.kill().unwrap();
            assert_eq!(super::super::sys::ready(raw(&end), false, 10_000), 1);
        }
        let _ = child.kill();
        child.wait().unwrap();
    }
}
