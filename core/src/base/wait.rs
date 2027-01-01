//! 不靠 `SIGCHLD` 知道子进程没了：信号归使用这个库的程序，只有 [`crate::Agent`] 用这里的。
//!
//! 一个子进程一个描述符，没了就读得到：`pidfd`（Linux 5.3 起）；开不出来的（更早的内核、拦着的沙箱、别的系统），一个小线程停在 `waitid`
//! 里，回来时关上一根管道。只问自己起的那几个号，从不问「随便哪一个」。

use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;

use super::sys::{Fd, Pipe, thread};
use super::{door, fsx};
#[cfg(target_os = "macos")]
use super::mac as libc;

/// 等着的一个子进程。
pub struct Wait {
    pub pid: u32,
    fd: Option<Pipe>,
}

/// 它怎么样了。
pub enum Now {
    /// 还在。
    On,
    /// 没了，还没有人收：照常 `waitpid`。
    Over,
    /// 没了，也已经收走了：宿主不理 `SIGCHLD`，或者谁的子进程都收。怎么没的，系统还说得出的才有。
    Gone(Option<ExitStatus>),
}

/// 没了、还没有人收的，留在那里。
fn look(pid: u32, how: libc::c_int) -> Now {
    loop {
        // SAFETY: info 清零后由内核填；没有等到的，它里面的进程号是 0。
        let (rc, who) = unsafe {
            let mut info: libc::siginfo_t = core::mem::zeroed();
            let rc = libc::waitid(libc::P_PID, pid, &mut info, how | libc::WEXITED | libc::WNOWAIT);
            (rc, info.si_pid())
        };
        return match rc {
            0 if who == 0 => Now::On,
            0 => Now::Over,
            _ if fsx::errno() == libc::EINTR => continue,
            _ => Now::Gone(None),
        };
    }
}

impl Wait {
    pub fn new(pid: u32) -> Wait {
        Wait { pid, fd: door::farewell(pid).or_else(|| stay(pid)) }
    }

    /// 它没了就读得到；`None` 是一样都开不出来，只能过一会儿看一眼。
    pub fn fd(&self) -> Option<Fd> {
        self.fd.as_ref().map(|fd| fd.as_raw_fd())
    }

    pub fn now(&self) -> Now {
        let how = libc::WNOHANG;
        // macOS 先说它没了，过一小会儿才收得了：等那一会儿。
        #[cfg(target_os = "macos")]
        let how = if self.fd().is_some_and(|fd| super::sys::ready(fd, false, 0) == 1) { 0 } else { how };
        let now = look(self.pid, how);
        let (Now::Gone(_), Some(fd)) = (&now, self.fd()) else { return now };
        // `struct pidfd_info` 开头的 64 个字节：头八个是要哪几样，最后四个是退出状态，和 `waitpid` 交回的一个写法。
        const EXIT: u64 = 1 << 3;
        let mut info = [EXIT, 0, 0, 0, 0, 0, 0, 0];
        // SAFETY: 长度写在命令里，info 正好这么长。
        let rc = unsafe { libc::ioctl(fd, 0xC040_FF0B_u32 as _, &mut info) };
        match rc {
            0 if info[0] & EXIT != 0 => Now::Gone(Some(ExitStatus::from_raw((info[7] >> 32) as i32))),
            // 正在收：再过一会儿就说得出了。
            0 => Now::On,
            // Linux 6.15 以前说不出，管道更说不出。
            _ => now,
        }
    }
}

/// 起一个线程等着 `pid`，交回它没了就读得到的管道。
fn stay(pid: u32) -> Option<Pipe> {
    extern "C" fn run(arg: *mut libc::c_void) -> *mut libc::c_void {
        // SAFETY: 下面交来的那一份，只收这一次。
        let arg = unsafe { Box::from_raw(arg.cast::<(u32, Pipe)>()) };
        look(arg.0, 0);
        core::ptr::null_mut()
    }
    let mut ends = [0; 2];
    // SAFETY: ends 是两个元素的数组；两个描述符刚交回来，各归一个。
    let (here, there) = unsafe {
        if libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            return None;
        }
        (Pipe::from_raw_fd(ends[0]), Pipe::from_raw_fd(ends[1]))
    };
    let arg = Box::into_raw(Box::new((pid, there)));
    if thread(run, arg.cast(), 64 << 10) {
        return Some(here);
    }
    // SAFETY: 没有起成的线程没有拿走它。
    drop(unsafe { Box::from_raw(arg) });
    None
}

#[cfg(test)]
mod tests {
    use super::super::sys;
    use super::*;

    fn start(cmd: &std::ffi::CStr) -> sys::Child {
        sys::spawn(c"/bin/sh", &[c"-c", cmd], &|_| true, &[], Some((c"/", [0; 3]))).unwrap()
    }

    /// `ms` 毫秒里读得到了没有。
    fn ready(w: &Wait, ms: i32) -> bool {
        sys::ready(w.fd().unwrap(), false, ms) == 1
    }

    /// 还在的、没了没有人收的、已经收走的，分得清；收走了的，内核说得出就还问得到怎么没的。
    #[test]
    fn the_end_is_seen_before_and_after_it_is_reaped() {
        let mut child = start(c"read x < /dev/null; sleep 0.1; exit 3");
        let w = Wait::new(child.id());
        assert!(!ready(&w, 0) && matches!(w.now(), Now::On));
        assert!(ready(&w, 10_000) && matches!(w.now(), Now::Over));
        assert_eq!(child.wait(0).unwrap().code(), Some(3));
        let Now::Gone(how) = w.now() else { panic!("收走了的还说在") };
        assert!(how.is_none_or(|how| how.code() == Some(3)), "{how:?}");
    }

    /// 没有 pidfd 的由线程等；管道也开不出来的，看一眼还是看得出。macOS 上不能让它开不出来，直接走后面两样。
    #[test]
    fn without_pidfd_a_thread_or_a_look_will_do() {
        #[cfg(not(target_os = "macos"))]
        sys::deny(libc::SYS_pidfd_open, libc::ENOSYS);
        let child = start(c"sleep 0.1; kill -9 $$");
        let w = if cfg!(target_os = "macos") { Wait { pid: child.id(), fd: stay(child.id()) } } else { Wait::new(child.id()) };
        assert!(!ready(&w, 0) && ready(&w, 10_000) && matches!(w.now(), Now::Over));
        let child = start(c"sleep 100");
        #[cfg(not(target_os = "macos"))]
        sys::deny(libc::SYS_pipe2, libc::EMFILE);
        let w = if cfg!(target_os = "macos") { Wait { pid: child.id(), fd: None } } else { Wait::new(child.id()) };
        assert!(w.fd().is_none() && matches!(w.now(), Now::On));
        sys::kill_group(child.id());
        while matches!(w.now(), Now::On) {}
        assert!(matches!(w.now(), Now::Over));
    }
}
