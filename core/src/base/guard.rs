//! 看门的：主程序突然没了（`kill -9`、崩溃），由它结束主程序交给它的那几组进程。一个主程序至多一个，有东西要看着时才有。
//!
//! 它就是本程序，另起的一份，读着一根管道：交给它的一组写 `+组号`，去掉的写 `-组号`，各一行。读到头是没有人写了：不管主程序是怎么没的，系统都会关上那
//! 一头。主程序手上最后一个 [`Line`] 放掉时也关上，那时看门的手上是空的，只是退出。不带主程序的环境变量、描述符，不在它的会话里，关终端、按键都碰不到它。
//!
//! 信号发错了会结束这个用户的全部进程（`kill(-1)`），所以写的一头、读的一头、发以前各核一遍，见 [`sane`]。

use std::ffi::CStr;
use std::os::fd::{AsRawFd, FromRawFd};
use std::sync::Arc;

use super::split::{self, Phdr, boot, lean};
use super::sys::{self, Fd, Pipe};
use super::{ev, fmt, fsx};
#[cfg(target_os = "macos")]
use super::mac as libc;

/// 至多看着这么多组，再多的不管。放在栈上，不经 `malloc`：[`watch`] 放掉代码页，碰不到它。
const MOST: usize = 1024;

/// 看得的、结束得的一组：0 是自己这一组，1 是所有的进程，也不能是自己。
fn sane(group: i32) -> bool {
    // SAFETY: 两个都只是读编号。
    group > 1 && unsafe { group != libc::getpid() && group != libc::getpgrp() }
}

/// 写给看门的那一头，和它的进程号。
pub struct Line(Pipe, i32);

/// 写一行；写不进去的（看门的被人结束了）交回假。管道不等人：读的那一头停住了，主程序也不能停。
///
/// 停住了、管道也满了的，结束它：它手上的以后都对不上，醒来会结束还在跑的，或者拿到了同一个号的别人。
#[lean]
fn tell(line: &Line, sign: &str, group: i32) -> bool {
    let mut text = String::from(sign);
    fmt::num(group as u64, &mut text);
    text.push('\n');
    // SAFETY: text 是合法的切片；这么短的一次写完，不会只写进去一半。
    let told = sane(group) && unsafe { libc::write(line.0.as_raw_fd(), text.as_ptr().cast(), text.len()) == text.len() as isize };
    if !told && sane(group) && fsx::errno() == libc::EAGAIN && sane(line.1) {
        // SAFETY: 读的一头只有它拿着。报满了，不是报没有人读，它就还在，号不会是别人的。
        unsafe { libc::kill(line.1, libc::SIGKILL) };
    }
    told
}

/// 它还在不在：写一个空行，读的那一头当作没有。
#[cold]
pub fn on(line: &Line) -> bool {
    // SAFETY: 一个字节的常量。
    unsafe { libc::write(line.0.as_raw_fd(), c"\n".as_ptr().cast(), 1) == 1 || fsx::errno() == libc::EAGAIN }
}

/// 一组交给看门的，写得进去的交回那一头，拿着它的那一条没了以前要 [`leave`]。
#[cold]
pub fn enter(line: &Arc<Line>, group: u32) -> Option<Arc<Line>> {
    tell(line, "+", group as i32).then(#[cold] || line.clone())
}

/// 去掉。要在回收那个进程以前：回收以后，组号可能已经是别人的。
#[lean]
pub fn leave(held: &mut Option<Arc<Line>>, group: u32) {
    if let Some(line) = held.take() {
        tell(&line, "-", group as i32);
    }
}

/// 起一个看门的，交回写给它的那一头，都放掉它就退出；起不来的是 `None`。`word` 是程序的 `main` 认得的那个参数，见 [`attend`]。
#[lean]
pub fn start(word: &CStr) -> Option<Arc<Line>> {
    let mut fds = [0; 2];
    // SAFETY: fds 是两个元素的数组，两个 fd 刚交回来，各自只包一次。
    let (reader, writer) = unsafe {
        if libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            return None;
        }
        (Pipe::from_raw_fd(fds[0]), Pipe::from_raw_fd(fds[1]))
    };
    // 读的一头接在它的标准输出上，见 [`attend`]。它什么时候没的都由 [`sys::reap`] 收。
    let it = sys::spawn(&sys::own_exe(), &[word], &#[cold] |_| false, &[], Some((c"/", [0, reader.as_raw_fd(), 0]))).ok()?;
    let line = Line(writer, it.id() as i32);
    it.loose(false);
    ev::nonblock(line.0.as_raw_fd());
    Some(Arc::new(line))
}

/// 程序的 `main` 头一件事：[`start`] 起的（没有环境变量，参数只有 `word`）去看门，看完了交回真，该退出了；别的什么都不做。
#[boot]
pub fn attend(word: &'static CStr) -> bool {
    #[cfg(target_os = "macos")]
    if super::roots::attend(word) {
        return true;
    }
    // SAFETY: 起来的时候系统把参数、一个空指针、环境变量挨着放：环境变量往前数第二格是最后一个参数，一个参数都没有时是零。
    unsafe {
        let env = sys::environ;
        let mine = (*env).is_null() && !(*env.sub(2)).is_null() && CStr::from_ptr(*env.sub(2)) == word;
        if mine {
            serve();
        }
        mine
    }
}

/// 三个标准流接空设备，别的描述符只留那根管道，然后看着它。
#[lean]
fn serve() {
    // SAFETY: 都是自己这个进程的描述符；0 已经是空设备。
    unsafe {
        libc::dup2(1, 3);
        libc::dup2(0, 1);
        libc::dup2(0, 2);
        // macOS 上起它的时候就只带来三个，见 [`sys::spawn`]。
        #[cfg(not(any(target_os = "android", target_os = "macos")))]
        libc::syscall(libc::SYS_close_range, 4, u32::MAX, 0);
        // Android 13 以前不许应用里的程序叫它，一叫就结束整个进程：照名单一个一个关。
        #[cfg(target_os = "android")]
        fsx::names("/proc/self/fd".as_ref()).into_iter().flatten().filter_map(|n| fmt::parse_u64(&n)).filter(|&fd| fd > 3).for_each(|fd| sys::close(fd as Fd));
        // 停着的时候只用得到这两个函数。切出来，走到它们不会连着周围的 64 kB 一起载入（见 [`split::seldom`]）。
        #[cfg(not(target_os = "macos"))]
        for f in [watch as fn(_, _, _) as usize, libc::syscall as unsafe extern "C" fn(_, ...) -> _ as usize] {
            libc::madvise((f & !(split::page() - 1)) as *mut _, 2 * split::page(), libc::MADV_DONTDUMP);
        }
    }
    watch(3, split::heads(), |group| _ = sys::fell(group as u32));
}

/// 读到头为止；那时手上还有的几组交给 `kill`。不是 `+组号`、`-组号` 的行，没有写完的行，当作没有。
///
/// `base`、`all` 见 [`split::heads`]：程序的代码和常量每次停下来等以前都放掉，一直占着的只有正在走的一两页。一段一段地放：两段之间的空当里可能有
/// 别的内存，C 库的 `malloc` 就映射在那里过。
#[lean]
fn watch(fd: Fd, (base, all): (usize, &[Phdr]), kill: fn(i32)) {
    // 一行读到了哪里：开头，正负号和它后面的数，坏了（等换行）。
    const START: (i32, i32) = (0, 0);
    const BAD: (i32, i32) = (2, 0);
    let (mut held, mut n, mut line, mut got) = ([0; MOST], 0, START, [0u8; 256]);
    let page = split::page();
    loop {
        for p in all {
            if p.p_type == libc::PT_LOAD && p.p_flags & split::PF_W == 0 {
                let (from, len) = (base + p.p_vaddr as usize, p.p_memsz as usize);
                // SAFETY: 放掉的是没有改过的文件页，再走到时内核照文件读回来。和下面的读经同一个函数，才只占它那一页。
                unsafe { libc::syscall(libc::SYS_madvise, from & !(page - 1), len + (from & (page - 1)), libc::MADV_DONTNEED) };
            }
        }
        // SAFETY: got 的长度如实给出。
        let read = unsafe { libc::syscall(libc::SYS_read, fd, got.as_mut_ptr(), got.len()) };
        if read == 0 || read < 0 && fsx::errno() != libc::EINTR {
            break;
        }
        for &b in &got[..read.max(0) as usize] {
            line = match (b, line) {
                (b'+', START) => (1, 0),
                (b'-', START) => (-1, 0),
                (b'0'..=b'9', (sign @ (1 | -1), g)) => g.checked_mul(10).and_then(|g| g.checked_add((b - b'0') as i32)).map_or(BAD, |g| (sign, g)),
                (b'\n', (1, g)) if g > 1 && n < MOST => {
                    held[n] = g;
                    n += 1;
                    START
                }
                (b'\n', (-1, g)) => {
                    if let Some(k) = held[..n].iter().position(|&h| h == g) {
                        n -= 1;
                        held[k] = held[n];
                    }
                    START
                }
                (b'\n', _) => START,
                _ => BAD,
            };
        }
    }
    held[..n].iter().filter(|&&g| sane(g)).for_each(|&g| kill(g));
}

/// 测试用：写的一头 `pipe`，看门的是 `pid`（0 是没有这个进程，不会去结束它）。
#[cfg(test)]
pub fn line(pipe: Pipe, pid: i32) -> Arc<Line> {
    Arc::new(Line(pipe, pid))
}

/// 测试用：等到有写来的，或者那一头关上了；等了二十秒还没有的是假。
#[cfg(test)]
pub fn heard(read: &std::io::PipeReader) -> bool {
    sys::ready(read.as_raw_fd(), false, 20_000) > 0
}

/// 测试用：等到写不进去了。读的一头刚关上，别的测试正在起的进程可能还拿着它一会儿。
#[cfg(test)]
pub fn until_unread(line: &Line) {
    // SAFETY: 空行，读的一头当作没有。
    while unsafe { libc::write(line.0.as_raw_fd(), c"\n".as_ptr().cast(), 1) } == 1 {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[cfg(test)]
mod tests {
    use super::super::peek;
    use super::*;

    fn pipe() -> (Pipe, Arc<Line>) {
        let (r, w) = std::io::pipe().unwrap();
        (r.into(), line(w.into(), 0))
    }

    /// 写满，以后写不进去的马上交回。
    fn fill(w: &Line) {
        ev::nonblock(w.0.as_raw_fd());
        // SAFETY: 写的是一个字节的空行。
        while unsafe { libc::write(w.0.as_raw_fd(), c"\n".as_ptr().cast(), 1) } == 1 {}
    }

    /// 自成一组的一条命令。
    fn run(command: &CStr) -> sys::Child {
        sys::spawn_piped(c"/bin/sh", &[c"-c", command], &|_| true, &[], c"/").unwrap().0
    }

    /// 一头没有人写了，结束的是手上还有的，整组；去掉了的不碰。
    #[test]
    fn what_is_still_held_ends_when_nobody_writes() {
        let (r, w) = pipe();
        let mut all: Vec<_> = (0..100).map(|_| run(c"sleep 300 & sleep 300")).collect();
        let watching = std::thread::spawn(move || watch(r.as_raw_fd(), split::heads(), |g| _ = sys::kill_group(g as u32)));
        assert!(all.iter().all(|c| tell(&w, "+", c.id() as i32)));
        assert!(all.iter().step_by(2).all(|c| tell(&w, "-", c.id() as i32)));
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(all.iter_mut().all(|c| c.try_wait().is_none()), "还有人写着，一个都不结束");
        drop(w);
        watching.join().unwrap();
        for (k, c) in all.iter_mut().enumerate() {
            if k % 2 == 1 {
                assert_eq!(c.wait(0).and_then(sys::exit_signal), Some(libc::SIGKILL), "{k}");
            } else {
                assert!(c.try_wait().is_none(), "{k}");
            }
        }
    }

    /// 照这几行，要结束的是哪几组。只记下来，一个信号都不发。
    fn told(text: &str) -> Vec<i32> {
        static SENT: std::sync::Mutex<Vec<i32>> = std::sync::Mutex::new(Vec::new());
        let (r, w) = pipe();
        let text = text.to_owned();
        // 一个字节一个字节地到，从哪里断开都一样。
        let writing = std::thread::spawn(move || text.bytes().for_each(|b| assert_eq!(unsafe { libc::write(w.0.as_raw_fd(), (&raw const b).cast(), 1) }, 1)));
        watch(r.as_raw_fd(), split::heads(), |g| SENT.lock().unwrap().push(g));
        writing.join().unwrap();
        core::mem::take(&mut SENT.lock().unwrap())
    }

    /// 坏的行、自己的号，一个信号都不发；坏的行也不碍着后面好的。同一个号写两遍的，去掉一次还剩一次。
    #[test]
    fn a_line_that_is_wrong_never_ends_in_a_signal() {
        // SAFETY: 只读编号。
        let (me, mine) = unsafe { (libc::getpid(), libc::getpgrp()) };
        for bad in ["+0", "+1", "-0", "-1", "+-1", "+-5", "-+5", "++5", "+", "-", "", "5", " +5", "+5 ", "+5\r", "+5😀", "+中文", "+99999999999", "+2147483648", "+4294967297", "+18446744073709551617", &"9".repeat(5000), &format!("+{}", "9".repeat(5000)), "+0x5", "\0", "+5\0", &format!("+{me}"), &format!("+{mine}")] {
            assert_eq!(told(&format!("{bad}\n")), [], "{bad:?}");
            assert_eq!(told(&format!("{bad}\n+77\n")), [77], "{bad:?}");
            assert_eq!(told(&format!("+77\n{bad}\n+78\n-77\n")), [78], "{bad:?}");
        }
        assert_eq!(told("+77\n+78"), [77], "没有写完的一行");
        assert_eq!(told("+77\n+78\n-7"), [77, 78]);
        assert_eq!(told("+2147483647\n+0077\n"), [i32::MAX, 77]);
        assert_eq!(told("+77\n+77\n-77\n"), [77]);
        assert_eq!(told(""), []);
        // 装不下的不管，不碍着前面的；空出来的地方接着用。
        let many: String = (0..MOST + 9).map(|k| format!("+{}\n", k + 10_000_000)).collect();
        assert_eq!(told(&many).len(), MOST);
        assert_eq!(told(&format!("{many}-10000000\n+77\n")).iter().filter(|&&g| g == 77 || g == 10_000_000).collect::<Vec<_>>(), [&77]);
        // 写的一头也不写。
        let (_r, w) = pipe();
        for g in [0, 1, -1, -5, i32::MIN, me, mine] {
            assert!(!tell(&w, "+", g), "{g}");
        }
    }

    /// 先结束组里剩下的、再去掉、再回收：回收以后组号可能已经是别人的；去掉了还没有结束的，这时主程序没了就漏下了。把管道写满，让它停在「去掉」那一步，
    /// 看这时进程收了没有，组里还有没有别的。
    #[test]
    fn a_group_is_let_go_before_it_is_reaped() {
        let (r, w) = pipe();
        let mut child = run(c"sleep 300 & exit 3");
        assert!(child.guard(&w, false));
        fill(&w);
        // SAFETY: 换回等得住的。
        unsafe { libc::fcntl(w.0.as_raw_fd(), libc::F_SETFL, 0) };
        let pid = child.id();
        let seen = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let there = !peek::busy(pid) && peek::state(pid) == Some('Z');
            // SAFETY: 读掉一些，让出地方。
            unsafe { libc::read(r.as_raw_fd(), [0u8; 64 << 10].as_mut_ptr().cast(), 64 << 10) };
            (there, r)
        });
        assert_eq!(child.wait(0).and_then(|s| s.code()), Some(3));
        assert!(seen.join().unwrap().0, "去掉以前就收了，或者组里还有别的");
    }

    /// 有人等着结果的那一个，收它的时候组里剩下的不动：剩没剩下要告诉 AI，先结束了就看不准了。已经在看门的手上的，再交也不多写一行。
    #[test]
    fn what_a_command_waited_for_left_is_still_there_when_it_is_reaped() {
        let (r, w) = pipe();
        let mut child = run(c"sleep 300 & exit 3");
        let id = child.id();
        assert!(child.guard(&w, false) && child.guard(&w, true));
        assert_eq!(child.wait(0).and_then(|s| s.code()), Some(3));
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(sys::kill_group(id), "收的时候就结束掉了");
        assert!(child.guard(&w, true) && Arc::strong_count(&w) == 1, "收了的不用交：号以后是别人的");
        drop(w);
        let mut told = String::new();
        std::io::Read::read_to_string(&mut std::fs::File::from(r), &mut told).unwrap();
        assert_eq!(told, format!("+{id}\n-{id}\n"));
    }

    /// 看门的停住了、管道满了，交不进去、去不掉的都结束它：它醒来会照旧的单子结束别人。
    #[test]
    fn a_guard_that_missed_a_line_is_ended() {
        for held in [false, true] {
            let mut stuck = run(c"sleep 300");
            let (r, w) = std::io::pipe().unwrap();
            let (r, w) = (Pipe::from(r), line(w.into(), stuck.id() as i32));
            let mut child = run(c"exit 3");
            assert!(!held || child.guard(&w, false));
            fill(&w);
            assert!(stuck.try_wait().is_none());
            assert!(held || !child.guard(&w, false));
            assert_eq!(child.wait(0).and_then(|s| s.code()), Some(3));
            // 没有结束的要红，不能等到它自己完。
            let ended = (0..2000).find_map(|_| stuck.try_wait().or_else(|| { std::thread::sleep(std::time::Duration::from_millis(5)); None }));
            assert_eq!(ended.and_then(sys::exit_signal), Some(libc::SIGKILL), "{held}");
            drop(r);
        }
    }

    /// 看门的没有了：说得出来，不碍别的事。
    #[test]
    fn without_a_reader_it_says_so() {
        let (r, w) = pipe();
        let mut child = run(c"exit 0");
        drop(r);
        until_unread(&w);
        assert!(!child.guard(&w, false));
        assert_eq!(child.wait(0).and_then(|s| s.code()), Some(0));
        assert!(child.guard(&w, false), "收了的不用交");
        assert_eq!(Arc::strong_count(&w), 1);
    }
}
