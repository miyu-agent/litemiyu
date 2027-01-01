//! macOS 上的 `libc`：它自己的全部，加上 Linux 有、它没有的几个系统调用和常量，同名、同参数。base 里各文件写 `use super::mac as libc;`，Linux 那一份
//! 就不用动；意思不一样、包不成同名的，在各处按平台另写一份同名的函数。

#![allow(non_camel_case_types, non_upper_case_globals)]

pub use libc::*;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

pub use libc::{O_SEARCH as O_PATH, TCP_KEEPALIVE as TCP_KEEPIDLE, __error as __errno_location};

/// 算不算休眠的时间，两边的 `CLOCK_MONOTONIC` 正好相反：Linux 的不算，这里的算。不算的是这一个。
pub const CLOCK_MONOTONIC: clockid_t = CLOCK_UPTIME_RAW;
/// 对方关了连接时不要 SIGPIPE：这里写在套接字上，见 [`socket`]。
pub const MSG_NOSIGNAL: c_int = 0;
/// 收下的描述符换程序时关上：这里没有。有的当场就换好、关掉了；留着的（[`super::door::receive`]）也不会带给起的进程，那里只留写明的几个。
pub const MSG_CMSG_CLOEXEC: c_int = 0;
/// `socket`、`accept` 的两个标记，借没有人用的位。
pub const SOCK_CLOEXEC: c_int = 1 << 20;
pub const SOCK_NONBLOCK: c_int = 1 << 21;
/// `libc` 没有写的：起的进程自成一个会话。
pub const POSIX_SPAWN_SETSID: c_int = 0x0400;

/// Linux 的内核交给程序的几个数，没有的是 0。这里只有一页多大；程序头表没有，[`super::split`] 就什么都不放掉。
pub unsafe fn getauxval(what: usize) -> usize {
    // SAFETY: 只是查一个数。
    if what == AT_PAGESZ { unsafe { sysconf(_SC_PAGESIZE) as usize } } else { 0 }
}
pub const AT_PHDR: usize = 3;
pub const AT_PHNUM: usize = 5;
pub const AT_PAGESZ: usize = 6;
/// 程序头的一项，和对它做的几件事：一项都没有，只是让用它的几处照样编得过。
pub struct Elf64_Phdr {
    pub p_type: u32,
    pub p_flags: u32,
    pub p_vaddr: u64,
    pub p_memsz: u64,
}
pub const PT_LOAD: u32 = 1;
pub const MADV_DONTDUMP: c_int = -1;
pub const SYS_madvise: c_int = 75;
pub const SYS_read: c_int = 3;

/// 一条 TCP 连接的账：`libc` 的那一份把几个一位的格子当成一个一个的数，后面的都对不上。
#[repr(C)]
pub struct tcp_connection_info {
    _state: [u8; 4],
    _head: [u32; 7],
    /// 手里还没有确认的字节，连同还没有发出去的。
    pub tcpi_snd_sbbytes: u32,
    _more: [u32; 5],
    _packets: u64,
    /// 发过的字节，重发的也算。
    pub tcpi_txbytes: u64,
    _rest: [u64; 5],
}

/// 连上来的是哪个进程。
#[repr(C)]
pub struct ucred {
    pub pid: pid_t,
}

unsafe extern "C" {
    pub fn mkostemp(name: *mut c_char, flags: c_int) -> c_int;
    /// 起的进程留着 `fd`（见 [`super::sys::spawn`]）。
    pub fn posix_spawn_file_actions_addinherit_np(acts: *mut posix_spawn_file_actions_t, fd: c_int) -> c_int;
    #[cfg(test)]
    pub fn pthread_attr_setstack(attr: *mut pthread_attr_t, at: *mut c_void, len: size_t) -> c_int;
    /// 换这一个线程的工作目录，别的线程不变；-1 是换回和整个进程一样。
    pub fn pthread_fchdir_np(dir: c_int) -> c_int;
}

/// 新开出来的描述符照 `flags`（[`SOCK_CLOEXEC`]、[`SOCK_NONBLOCK`]）设好；没有开成的原样交回。系统不能一步开好：中间别的线程起了子进程，它会带走这一个，
/// 所以本程序自己起的只留写明的那几个，见 [`super::sys::spawn`]。
unsafe fn set(fd: c_int, flags: c_int) -> c_int {
    // SAFETY: 描述符刚交回来，只改它的标记。
    unsafe {
        if fd >= 0 && flags & SOCK_CLOEXEC != 0 {
            fcntl(fd, F_SETFD, FD_CLOEXEC);
        }
        if fd >= 0 && flags & SOCK_NONBLOCK != 0 {
            fcntl(fd, F_SETFL, O_NONBLOCK);
        }
    }
    fd
}

/// 套接字另外说一句不要 SIGPIPE。
unsafe fn quiet(fd: c_int, flags: c_int) -> c_int {
    let on: c_int = 1;
    // SAFETY: on 是合法的入参，长度如实给出；没有开成的只是报错，错误号要留着。
    unsafe {
        if set(fd, flags) >= 0 {
            setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, (&raw const on).cast(), 4);
        }
    }
    fd
}

pub unsafe fn socket(family: c_int, kind: c_int, proto: c_int) -> c_int {
    // SAFETY: 同系统的那一个。
    unsafe { quiet(libc::socket(family, kind & !(SOCK_CLOEXEC | SOCK_NONBLOCK), proto), kind) }
}

pub unsafe fn socketpair(family: c_int, kind: c_int, proto: c_int, ends: *mut c_int) -> c_int {
    // SAFETY: 同系统的那一个，`ends` 有两格。
    unsafe {
        let rc = libc::socketpair(family, kind & !(SOCK_CLOEXEC | SOCK_NONBLOCK), proto, ends);
        if rc == 0 {
            quiet(*ends, kind);
            quiet(*ends.add(1), kind);
        }
        rc
    }
}

pub unsafe fn accept4(on: c_int, who: *mut sockaddr, len: *mut socklen_t, flags: c_int) -> c_int {
    // SAFETY: 同系统的 `accept`。收下的跟着监听的那一个不阻塞，要照 `flags` 说的来。
    unsafe {
        let fd = libc::accept(on, who, len);
        if fd >= 0 && flags & SOCK_NONBLOCK == 0 {
            fcntl(fd, F_SETFL, 0);
        }
        quiet(fd, flags)
    }
}

/// `flags` 是 `O_CLOEXEC`、`O_NONBLOCK`。
pub unsafe fn pipe2(ends: *mut c_int, flags: c_int) -> c_int {
    let mine = if flags & O_CLOEXEC != 0 { SOCK_CLOEXEC } else { 0 } | if flags & O_NONBLOCK != 0 { SOCK_NONBLOCK } else { 0 };
    // SAFETY: `ends` 有两格。
    unsafe {
        let rc = pipe(ends);
        if rc == 0 {
            set(*ends, mine);
            set(*ends.add(1), mine);
        }
        rc
    }
}

/// 两个一样的留着，不跟着「换程序时关上」；这里原来的那一个会关掉它。
pub unsafe fn posix_spawn_file_actions_adddup2(acts: *mut posix_spawn_file_actions_t, old: c_int, new: c_int) -> c_int {
    // SAFETY: 同系统的那一个。
    unsafe { if old == new { posix_spawn_file_actions_addinherit_np(acts, new) } else { libc::posix_spawn_file_actions_adddup2(acts, old, new) } }
}

pub unsafe fn dup3(old: c_int, new: c_int, _: c_int) -> c_int {
    // SAFETY: 同系统的 `dup2`。
    unsafe { set(dup2(old, new), SOCK_CLOEXEC) }
}

/// 见 [`queue`]：等的是哪一个、哪一种，怎么等。
pub fn event(ident: usize, filter: i16, flags: u16, fflags: u32, data: isize) -> kevent {
    kevent { ident, filter, flags, fflags, data, udata: core::ptr::null_mut() }
}

/// 照 `all` 改 `queue` 里等的，一样不成的不碍着别的。都成了没有，不成的那一样错误号在错误号里。
pub fn change(queue: &OwnedFd, all: &mut [kevent]) -> bool {
    all.iter_mut().for_each(|e| e.flags |= EV_RECEIPT);
    let len = all.len() as c_int;
    // SAFETY: 系统在原地写上各样成没成，长度如实给出。
    let n = unsafe { kevent(queue.as_raw_fd(), all.as_ptr(), len, all.as_mut_ptr(), len, core::ptr::null()) };
    let bad = all.iter().find(|e| n == len && e.data != 0);
    bad.inspect(|e| _ = super::fsx::fail(e.data as i32));
    n == len && bad.is_none()
}

/// 一个 `kqueue`，里面放好这几样：到了一样，它就读得到，没有人取走以前一直读得到。
pub fn queue(what: &[kevent]) -> Option<OwnedFd> {
    // SAFETY: 描述符刚交回来，归这里。
    let own = unsafe {
        let fd = set(kqueue(), SOCK_CLOEXEC);
        (fd >= 0).then(|| OwnedFd::from_raw_fd(fd))?
    };
    change(&own, &mut what.to_vec()).then_some(own)
}

/// `ms` 毫秒以后读得到的描述符，电脑休眠的时间也算在内。
pub fn clock(ms: u64) -> Option<OwnedFd> {
    let ns = ms.saturating_mul(1_000_000).min(isize::MAX as u64) as isize;
    queue(&[event(1, EVFILT_TIMER, EV_ADD | EV_ONESHOT, NOTE_NSECONDS | NOTE_MACH_CONTINUOUS_TIME, ns)])
}

/// 进程 `pid` 退出以后读得到的描述符；早就没有了的、退出了没有人收的，马上读得到。
pub fn farewell(pid: u32) -> Option<OwnedFd> {
    let end = queue(&[event(pid as usize, EVFILT_PROC, EV_ADD, NOTE_EXIT, 0)]);
    if end.is_none() && super::fsx::errno() == ESRCH { queue(&[event(1, EVFILT_USER, EV_ADD, NOTE_TRIGGER, 0)]) } else { end }
}

/// `fd` 是对面会没了的：管道、套接字。
pub fn ends(fd: c_int) -> bool {
    // SAFETY: 全零的 `stat` 合法，只由系统填。
    unsafe {
        let mut st: stat = core::mem::zeroed();
        fstat(fd, &mut st);
        matches!(st.st_mode & S_IFMT, S_IFIFO | S_IFSOCK)
    }
}

/// 进程 `pid` 的几样：它的上一层、名字、是谁的。没有了的是 `None`。
pub fn about(pid: i32) -> Option<proc_bsdshortinfo> {
    // SAFETY: 全零的是合法的；长度如实给出，没有填满的不算。
    unsafe {
        let mut one: proc_bsdshortinfo = core::mem::zeroed();
        let len = size_of_val(&one) as c_int;
        (proc_pidinfo(pid, PROC_PIDT_SHORTBSDINFO, 0, (&raw mut one).cast(), len) == len).then_some(one)
    }
}

/// 见 [`about`]：名字，至多 16 个字节。
pub fn name(one: &proc_bsdshortinfo) -> String {
    let all: Vec<u8> = one.pbsi_comm.iter().map(|&c| c as u8).take_while(|&c| c != 0).collect();
    String::from_utf8_lossy(&all).into_owned()
}
