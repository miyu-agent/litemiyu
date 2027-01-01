//! 崩溃记录：程序因为自己的错收到信号时，在状态目录的 `crash.log` 末尾接一段：时刻、哪一个程序、哪种信号、停在哪里、从哪里一路叫过来。
//! 里面只有地址，没有内存里的内容，所以带不出密钥和说过的话。发行的程序没有符号，地址写成离程序开头多远，
//! `tools/cold.py <mi> crash <记录>` 照链接的清单换成函数的名字。
//!
//! 整个在信号处理函数里跑：不分配内存，不拿锁，只调那里能调的；栈只有约 4 kB 可以用。

use core::ffi::{CStr, c_int, c_void};

use crate::base::split::{self, apart, lean};
use crate::base::sys::{self, CRASHES};
use crate::base::{fmt, opt};

/// [`CRASHES`] 的名字，先后一样；最后的 SIGQUIT 不记，没有写。
const NAMES: &str = apart!("cold", "SIGILL\nSIGABRT\nSIGSEGV\nSIGBUS\nSIGFPE\nSIGTRAP\nSIGSYS\n");

/// 文件超过这么多字节的，清空再写：反复崩溃也不会一直变大。一段约 300 字节。
const MOST: libc::off_t = 64 << 10;
/// 栈上从崩溃的地方往外看多少个 512 字节，至多写几个地址。
const DEEP: usize = 128;
const CALLS: usize = 24;

/// 攒满了、[`Out::flush`] 时写给 `fd`。
struct Out {
    fd: c_int,
    buf: [u8; 512],
    n: usize,
}

impl Out {
    #[cold]
    fn put(&mut self, s: &[u8]) {
        for &b in s {
            if self.n == self.buf.len() {
                self.flush();
            }
            self.buf[self.n] = b;
            self.n += 1;
        }
    }

    /// `base` 进制，至少写 `least` 位。
    #[cold]
    fn num(&mut self, n: usize, base: usize, least: usize) {
        if n >= base || least > 1 {
            self.num(n / base, base, least.saturating_sub(1));
        }
        let d = (n % base) as u8;
        self.put(&[d + if d < 10 { b'0' } else { b'a' - 10 }]);
    }

    /// 交回全写出去了没有。
    #[cold]
    fn flush(&mut self) -> bool {
        let n = core::mem::take(&mut self.n);
        // SAFETY: 写的是 buf 里填过的那一截。
        unsafe { libc::write(self.fd, self.buf.as_ptr().cast(), n) == n as isize }
    }
}

/// 状态目录：从哪个目录起，再往下的几级，各以 NUL 结尾。同 [`crate::head::env::state_dir`]，那一个要分配内存。
#[lean]
fn place() -> Option<(&'static CStr, &'static str)> {
    // SAFETY: 名字以 NUL 结尾；本程序不改环境变量，交回的串一直在。
    let var = |name: &str| unsafe {
        let val = libc::getenv(name.as_ptr().cast());
        (!val.is_null()).then(|| CStr::from_ptr(val))
    };
    if let Some(own) = var(apart!("cold", concat!(own!("HOME"), "\0"))).filter(|v| !v.is_empty()) {
        return Some((own, apart!("cold", "state\0")));
    }
    let home = var(apart!("cold", "HOME\0")).filter(|v| v.to_bytes().starts_with(b"/"));
    Some((home?, apart!("cold", concat!(".", home!(), "\0state\0"))))
}

/// 打开一个目录只为往下走，不要读它的权限。
#[cfg(not(target_os = "macos"))]
const WALK: c_int = libc::O_PATH;
#[cfg(target_os = "macos")]
const WALK: c_int = libc::O_SEARCH;

/// 打开 `crash.log`，没有的目录、文件建好；打不开的是负数。`O_NONBLOCK`：换成了管道的，不等人来读。
#[lean]
fn open((dir, below): (&CStr, &str)) -> c_int {
    // SAFETY: 每个名字都以 NUL 结尾。描述符不关：写完进程就没了。
    unsafe {
        let mut at = libc::open(dir.as_ptr(), WALK | libc::O_DIRECTORY | libc::O_CLOEXEC);
        for part in below.split_inclusive('\0') {
            libc::mkdirat(at, part.as_ptr().cast(), 0o700);
            at = libc::openat(at, part.as_ptr().cast(), WALK | libc::O_DIRECTORY | libc::O_CLOEXEC);
        }
        let file = libc::openat(at, FILE.as_ptr().cast(), libc::O_WRONLY | libc::O_APPEND | libc::O_CREAT | libc::O_NONBLOCK | libc::O_CLOEXEC, 0o600);
        if libc::lseek(file, 0, libc::SEEK_END) > MOST {
            libc::ftruncate(file, 0);
        }
        file
    }
}
const FILE: &str = apart!("cold", "crash.log\0");

/// 崩溃时在执行哪里、栈顶在哪里。
#[cfg(all(target_arch = "x86_64", not(target_os = "macos")))]
fn regs(c: &libc::ucontext_t) -> (usize, usize) {
    let r = &c.uc_mcontext.gregs;
    (r[libc::REG_RIP as usize] as usize, r[libc::REG_RSP as usize] as usize)
}

#[cfg(all(target_arch = "aarch64", target_os = "macos"))]
fn regs(c: &libc::ucontext_t) -> (usize, usize) {
    // SAFETY: 系统交来的，处理函数返回以前一直在。
    let r = unsafe { &(*c.uc_mcontext).__ss };
    (r.__pc as usize, r.__sp as usize)
}

/// 别的 CPU 的寄存器还没有写：只有 SIGILL 这几种说得出停在哪里。不写 `ucontext_t`：MIPS64 的，`libc` 没有。
#[cfg(not(any(all(target_arch = "x86_64", not(target_os = "macos")), all(target_arch = "aarch64", target_os = "macos"))))]
fn regs(_: &c_void) -> (usize, usize) {
    (0, 0)
}

/// 栈上从 `from` 起的 `len` 个字节抄进 `to`，读不了的交回负数。
#[cfg(target_os = "macos")]
fn peek(from: usize, to: &mut [usize; 64], len: usize) -> isize {
    unsafe extern "C" {
        static mach_task_self_: libc::mach_port_t;
        fn mach_vm_read_overwrite(task: libc::mach_port_t, from: u64, len: u64, to: u64, got: *mut u64) -> c_int;
    }
    // SAFETY: `to` 装得下 `len` 个字节；`from` 读不了的，系统报错。
    let rc = unsafe { mach_vm_read_overwrite(mach_task_self_, from as u64, len as u64, to.as_mut_ptr() as u64, &mut 0) };
    if rc == 0 { len as isize } else { -1 }
}

/// 这个程序文件的路径，以 NUL 结尾；太长的是空的。
#[cfg(target_os = "macos")]
fn itself() -> [u8; 1024] {
    unsafe extern "C" {
        fn _NSGetExecutablePath(path: *mut u8, len: *mut u32) -> c_int;
    }
    let mut path = [0; 1024];
    // SAFETY: 长度如实给出。
    unsafe { _NSGetExecutablePath(path.as_mut_ptr(), &mut (path.len() as u32)) };
    path
}

/// 地址是程序自己的代码的，写成离程序开头多远。
#[cold]
fn code(a: usize, out: &mut Out) -> bool {
    let far = split::offset(a);
    if let Some(far) = far {
        out.put(b" +");
        out.num(far, 16, 1);
    }
    far.is_some()
}

/// 记一段，并且在标准错误上说 `said`，后面接着文件在哪里。写不了文件的、`file` 说不许写的，那一段就写在标准错误上。
/// `line` 接在停在哪里后面，没有的是空的。`who` 是哪个程序。
///
/// # Safety
/// 只能在 `SA_SIGINFO` 的信号处理函数里调，后三个参数是系统交来的。
#[lean]
pub unsafe fn record(who: &str, said: &str, file: bool, line: &str, sig: c_int, info: *const libc::siginfo_t, ctx: *const c_void) {
    #[cfg(not(target_os = "macos"))]
    let exe = apart!("cold", "/proc/self/exe\0");
    #[cfg(target_os = "macos")]
    let exe = itself();
    // SAFETY: 系统交来的，处理函数返回以前一直在；`si_addr` 只拿来比大小。`stat` 清零是合法的，路径以 NUL 结尾。
    let (addr, (at, top), size) = unsafe {
        let mut own: libc::stat = core::mem::zeroed();
        libc::stat(exe.as_ptr().cast(), &mut own);
        ((*info).si_addr() as usize, regs(&*ctx.cast()), own.st_size as usize)
    };
    let mut out = Out { fd: sys::STDERR, buf: [0; 512], n: 0 };
    let (y, m, d, h, mi, _) = fmt::civil((fmt::now_ms() / 1000) as i64);
    out.put("── ".as_bytes());
    for (n, end) in [(y as u64, b'-'), (m, b'-'), (d, b' '), (h, b':'), (mi, b' ')] {
        out.num(n as usize, 10, 2);
        out.put(&[end]);
    }
    [apart!("cold", "UTC "), who, apart!("cold", concat!(" ", env!("CARGO_PKG_VERSION"), " "))].iter().for_each(|s| out.put(s.as_bytes()));
    // 版本一样、编的时候不一样的，看程序有多大。
    out.num(size, 10, 1);
    out.put(b"\n");
    let name = CRASHES.iter().position(|&s| s == sig).map_or("", |i| opt::nth(NAMES, '\n', i));
    out.put(name.as_bytes());
    // 碰的地方就在栈顶上下：栈用完了。
    if top != 0 && addr.abs_diff(top) < 64 << 10 {
        out.put(apart!("cold", " stack overflow").as_bytes());
    }
    code(if at == 0 { addr } else { at }, &mut out);
    out.put(line.as_bytes());
    out.put(b"\n");
    // 栈上像是返回地址的，近的在前，写过的不再写：没有展开表，只能这样找，偶尔有早就返回了的。经系统读：栈用完时栈顶那一页读不了。
    let (mut seen, mut n, mut from) = ([0; CALLS], 0, top & !7);
    for _ in 0..DEEP {
        let (mut words, len) = ([0usize; 64], 512 - from % 512);
        #[cfg(target_os = "macos")]
        let got = peek(from, &mut words, len);
        #[cfg(not(target_os = "macos"))]
        let to = libc::iovec { iov_base: words.as_mut_ptr().cast(), iov_len: len };
        #[cfg(not(target_os = "macos"))]
        let of = libc::iovec { iov_base: from as *mut c_void, iov_len: len };
        // SAFETY: `to` 是 words 的一截；`of` 读不了的，系统报错。
        #[cfg(not(target_os = "macos"))]
        let got = unsafe { libc::process_vm_readv(libc::getpid(), &to, 1, &of, 1, 0) };
        if got <= 0 {
            from = (from | 4095) + 1;
            continue;
        }
        for a in words {
            if n < CALLS && !seen.contains(&a) && code(a, &mut out) {
                seen[n] = a;
                n += 1;
            }
        }
        from += len;
    }
    out.put(b"\n\n");
    let at = place().filter(|_| file);
    let len = out.n;
    out.fd = at.map_or(-1, open);
    let wrote = out.flush();
    out.fd = sys::STDERR;
    match at.filter(|_| wrote) {
        Some((dir, below)) => {
            [who.as_bytes(), b": ", said.as_bytes(), dir.to_bytes(), b"/"].iter().for_each(|s| out.put(s));
            [below, FILE].iter().flat_map(|s| s.bytes()).for_each(|b| out.put(&[if b == 0 { b'/' } else { b }]));
            // 最后一个 NUL 换成的那个斜杠。
            out.n -= 1;
            out.put(b"\n");
        }
        None => out.n = len,
    }
    out.flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::{ffi::OsStrExt, fs::PermissionsExt};

    /// 还没有的那几级目录、文件，崩溃时建的也只有自己能读。
    #[test]
    fn what_a_crash_makes_is_only_for_its_owner() {
        let dir = crate::base::fsx::test_dir("crash-modes");
        let at = std::ffi::CString::new(dir.as_os_str().as_bytes()).unwrap();
        assert!(open((&at, "数据😀\0state\0")) >= 0);
        let mode = |p: &str| std::fs::metadata(dir.join(p)).unwrap().permissions().mode() & 0o777;
        assert_eq!(["数据😀", "数据😀/state", "数据😀/state/crash.log"].map(mode), [0o700, 0o700, 0o600]);
    }
}
