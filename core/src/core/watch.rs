//! 别的程序里的会话怎么样了，当场告诉正看着会话列表的窗口。属于 core 层。
//!
//! 看列表的程序在数据目录里开一个信箱 `watch/<进程号>/sock`，不看了就收走；会话开始做、做完、打开、关上时，开着它的程序往每个信箱里投一句：
//! 编号、怎么样了、有没有还没有看过的。没有人看列表时没有这个目录，看一眼就完了。投的时候不等：那边停着、排满了的就算了，它重新得到焦点时会再列一遍。
//! 都在写盘线程里做，排在日志和 `meta.json` 后面，所以收到的时候盘上已经是新的。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use super::meta::Live;
use super::recent::{self, Top};
use crate::base::split::{boot, lean, left};
use crate::base::{disk, fmt, fsx, sys};

const DIR: &str = "watch";
const SOCK: &str = "sock";
/// 新开的信箱给别的投的一句。
const HELLO: &[u8] = b"+";
/// 一句有多长：编号、空格、两个数字。
const LEN: usize = 39;
/// Linux 上一个信箱默认排得下这么多句（`net.unix.max_dgram_qlen`），再来的投不进去。
pub const PILE: usize = 10;
/// 按 [`Live`] 的先后。
const ALL: [Live; 6] = [Live::Closed, Live::Idle, Live::Busy, Live::Elsewhere, Live::BusyElsewhere, Live::Halted];

/// 自己的信箱。放掉的时候收走。
pub struct Watch {
    dir: PathBuf,
    /// 还没有开好、开不成的是 0。
    sock: AtomicI32,
    /// 除了自己，可能还有别的信箱。侧边栏开着的窗口一直有信箱，多半只有它一个：没有别的就不用每一轮把目录列一遍。
    others: AtomicBool,
}

/// 交给写盘线程做的几样，会话的先后（见 [`recent`]）也在内。只用一种闭包：每一种都要一张指针表，见 DESIGN.md 的“构建”一节。
pub enum Do {
    Note(Arc<Mutex<Top>>, PathBuf, u64, bool),
    Open(Arc<Watch>),
    Shut(Arc<Watch>),
    Tell(PathBuf, [u8; 2], Option<Arc<Watch>>),
}

#[optimize(size)]
#[inline(never)]
pub fn send(what: Do) {
    let calls = matches!(what, Do::Open(_));
    let run = Box::new(move || {
        match what {
            Do::Note(top, dir, at, seen) => recent::noted(&top, &dir, at, seen),
            Do::Tell(dir, is, mine) => tell_all(&dir, is, mine.as_deref()),
            Do::Open(w) => open(&w),
            Do::Shut(w) => drop(w),
        }
        left();
    });
    disk::give(run, calls);
}

#[lean]
fn open(w: &Watch) {
    // 上一个用这个进程号的没有收走的。
    let _ = fsx::unlink(&w.dir.join(SOCK), false);
    if fsx::mkdir_p(&w.dir).is_ok() {
        w.sock.store(sys::mailbox(&w.dir).max(0), SeqCst);
    }
    // 信箱开好了才去看有谁、招呼一声：两边同时开，后看的那一个总看得到另一个。
    if let Some(all) = w.dir.parent() {
        post(all, HELLO, Some(w));
    }
}

impl Watch {
    /// 去开数据目录 `data` 的信箱，开好了叫一声事件循环。在写盘线程里开：以后才去列的会话，都在它开好以后才列，不会漏掉中间的变化。
    #[lean]
    pub fn start(data: &Path) -> Arc<Watch> {
        let mut pid = String::new();
        fmt::num(std::process::id() as u64, &mut pid);
        let w = Arc::new(Watch { dir: data.join(DIR).join(pid), sock: AtomicI32::new(0), others: AtomicBool::new(true) });
        send(Do::Open(w.clone()));
        w
    }

    /// 不看了：也在写盘线程里收走。
    #[lean]
    pub fn stop(self: Arc<Watch>) {
        send(Do::Shut(self));
    }

    #[cold]
    pub fn sock(&self) -> sys::Fd {
        self.sock.load(SeqCst)
    }

    /// 投来的下一句：哪个会话，怎么样了，[`super::Meta::unseen`]。读不懂的跳过，没有了的是 `None`。
    #[lean]
    pub fn next(&self) -> Option<(String, Live, u8)> {
        let mut buf = [0; LEN + 1];
        while sys::waits(self.sock()) {
            // 看到了、还没有收走的时候记下：[`Watch::alone`] 要么看得到还没收的，要么看得到这个。这时投来的那一头信箱已经开好，别处正列着目录的，抹掉以后也列得到它。
            self.others.store(true, SeqCst);
            let n = sys::recv(self.sock(), &mut buf).max(0);
            let said = core::str::from_utf8(&buf[..n as usize]).unwrap_or_default();
            if let Some((id, is)) = said.split_at_checked(LEN - 2)
                && let &[live @ b'0'..=b'5', unseen @ b'0'..=b'2'] = is.as_bytes()
                && fmt::is_uuid(id.trim_ascii_end())
            {
                return Some((id.trim_ascii_end().into(), ALL[(live - b'0') as usize], unseen - b'0'));
            }
        }
        None
    }
}

impl Watch {
    /// 只有自己一个信箱：没有别的，也没有谁刚来招呼。
    #[boot("turn")]
    fn alone(&self) -> bool {
        self.sock() > 0 && !sys::waits(self.sock()) && !self.others.load(SeqCst)
    }
}

impl Drop for Watch {
    #[lean]
    fn drop(&mut self) {
        if self.sock() > 0 {
            sys::close(self.sock());
        }
        clear(&self.dir);
    }
}

/// 收走信箱 `dir`；是最后一个的，上面那一级也收走。
#[lean]
fn clear(dir: &Path) {
    let _ = fsx::unlink(&dir.join(SOCK), false);
    let _ = fsx::unlink(dir, true);
    let _ = dir.parent().map(#[cold] |up| fsx::unlink(up, true));
}

/// 目录是 `dir` 的会话怎么样了，告诉看着列表的几个窗口。`mine` 是自己的信箱。
#[boot("turn")]
pub fn tell(dir: &Path, live: Live, unseen: u8, mine: Option<Arc<Watch>>) {
    send(Do::Tell(dir.to_owned(), [b'0' + live as u8, b'0' + unseen], mine));
}

/// 平常没有人看列表，看一眼目录在不在就完了。
#[boot("turn")]
#[inline(never)]
fn tell_all(dir: &Path, is: [u8; 2], mine: Option<&Watch>) {
    if mine.is_some_and(Watch::alone) {
        return;
    }
    if let Some(data) = dir.parent().and_then(Path::parent) {
        let all = data.join(DIR);
        if fsx::stat(&all).is_ok() {
            tell_each(&all, dir, is, mine);
        }
    }
}

#[lean]
fn tell_each(all: &Path, dir: &Path, is: [u8; 2], mine: Option<&Watch>) {
    let mut said = dir.file_name().unwrap_or_default().as_encoded_bytes().to_vec();
    said.push(b' ');
    said.extend_from_slice(&is);
    post(all, &said, mine);
}

/// 往 `all` 里的每个信箱投一句 `said`，自己的不投；有没有别的记进 `mine`。主人已经没有了的（被强行结束的）收走。
#[lean]
fn post(all: &Path, said: &[u8], mine: Option<&Watch>) {
    // 先当作没有再去看：看的时候才来的会来招呼，记上了就不会再抹掉。
    if let Some(w) = mine {
        w.others.store(false, SeqCst);
    }
    for e in std::fs::read_dir(all).into_iter().flatten().flatten() {
        let name = e.file_name().into_encoded_bytes();
        let Some(pid) = core::str::from_utf8(&name).ok().and_then(fmt::parse_u64).filter(#[cold] |&n| n > 0 && n <= i32::MAX as u64 && n != std::process::id() as u64) else { continue };
        if !sys::post(&e.path(), said) && sys::dead(pid as i32) {
            clear(&e.path());
        } else if let Some(w) = mine {
            w.others.store(true, SeqCst);
        }
    }
}
