//! 写盘线程：日志、后台命令的输出、输入历史、`meta.json`、设为默认时的配置都由它写。硬盘忙的时候一次写可能要等几秒，等的是它，事件循环不等。
//! 事件循环把字节排进队列就走；线程照先后一段一段写，写完的当场放掉，自己不攒东西，也不碰别的状态。
//!
//! 程序正常退出以前要调 [`wait`]。崩溃、被强制结束的，还排着的就丢了。

use crate::base::split::lean;
use std::ffi::OsString;
use std::fs::File;
use std::io::{Error, ErrorKind, Write};
use std::os::fd::{AsRawFd, IntoRawFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use super::fsx::{self, Stamp};
use super::{ev, sys};

/// 排着的超过这么多字节，就先不再从网络、后台命令的管道收（见 [`full`]）：硬盘停多久，内存都不接着涨。
const FULL: usize = 32 * 1024;

/// 一个只往末尾接的文件。排着的每一段都拿着它的一份 `Arc`：写完以前文件不会关，它的编号也就不会给了别的文件。
pub struct Out {
    /// 不直接写：写都经 [`Out::append`]。
    pub file: File,
    /// 会话日志旁边的套接字（见 [`sys::listen`]）和收件目录有什么新的，事件循环看见了就换成 0：[`Out::BIND`]、[`Out::MAIL`]，或者刚绑好的描述符。
    pub ear: AtomicI32,
    st: Mutex<State>,
    /// 接在它前面的一段。有的话，外面说的位置、长短都从那一段的开头数起。
    base: Option<Arc<Base>>,
}

/// 别的文件的头 `len` 个字节，只读：从别的会话分出来的，前面的对话在那一份日志里。
pub(crate) struct Base {
    pub file: File,
    pub len: u64,
    pub path: PathBuf,
}

struct State {
    /// 文件有多长、经这里接上去多少个字，都算上还排着的；有一段没写成以后，是真写进去的。
    end: u64,
    chars: u64,
    /// 最近一次写完以后文件的样子。
    stamp: Stamp,
    /// 有一段没写成：接在它后面的都不再写。
    lost: bool,
    /// 还没有建的，建在哪里（见 [`Out::later`]）。
    new: Option<Arc<Path>>,
}

struct Job {
    to: To,
    bytes: Vec<u8>,
}

enum To {
    /// 接在末尾，在文件的哪里、前面有多少个字（同 [`State`] 的两样）。
    End(Arc<Out>, u64, u64),
    /// 整个换掉这个路径上的文件，经旁边的临时文件；真的先把目录建好。
    Path(OsString, OsString, bool),
    /// 别的要等硬盘的事，见 [`task`]。
    /// 后一格：做完叫一声事件循环。
    Task(Mutex<Option<Task>>, bool),
}

type Task = Box<dyn FnOnce() + Send>;

struct Queue {
    /// 头一段正在写，后面一个文件至多一段，所以从头上拿掉一段不费什么。
    jobs: Vec<Arc<Job>>,
    /// 还没办完的有几段：写完、放掉了才算。
    left: usize,
    /// 线程起来了。
    on: bool,
    /// 事件循环在等：办完一段叫它一声。
    call: bool,
}

/// 队列；`moved` 在排进一段、办完一段时响。
struct Disk {
    queue: Mutex<Queue>,
    moved: Condvar,
}

impl Disk {
    const fn new() -> Disk {
        Disk { queue: Mutex::new(Queue { jobs: Vec::new(), left: 0, on: false, call: false }), moved: Condvar::new() }
    }

    /// 拿着队列，睡到 `until` 成立。
    fn sleep(&self, until: fn(&Queue) -> bool) -> MutexGuard<'_, Queue> {
        let mut q = lock(&self.queue);
        while !until(&q) {
            q = self.moved.wait(q).unwrap_or_else(PoisonError::into_inner);
        }
        q
    }
}

#[cfg(not(any(test, feature = "testing")))]
fn disk() -> &'static Disk {
    static DISK: Disk = Disk::new();
    &DISK
}

/// 测试是并行跑的：各有各的队列和写盘线程，一条测试把盘弄停了不碍着别的。
#[cfg(any(test, feature = "testing"))]
fn disk() -> &'static Disk {
    thread_local!(static MINE: &'static Disk = Box::leak(Box::new(Disk::new())));
    MINE.with(|d| *d)
}

/// 有几个字：UTF-8 里一个字只有头一个字节不是 `10xxxxxx`。
pub fn chars(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&b| b & 0xC0 != 0x80).count()
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

extern "C" fn run(disk: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    // SAFETY: [`Job::push`] 交来的是 [`disk`]，一直活着。
    let disk = unsafe { &*disk.cast::<Disk>() };
    #[cfg_attr(not(target_os = "macos"), crate::base::split::section(".bss.spare"))]
    static mut SPARE: core::mem::MaybeUninit<[u8; sys::SPARE]> = core::mem::MaybeUninit::uninit();
    sys::spare((&raw mut SPARE).cast());
    loop {
        let job = Arc::clone(&disk.sleep(|q| !q.jobs.is_empty()).jobs[0]);
        job.write();
        let tell = match &job.to {
            To::End(out, ..) => out.lost() || out.ear.load(Relaxed) > 0,
            To::Path(..) => false,
            To::Task(_, tell) => *tell,
        };
        drop(job);
        let done = lock(&disk.queue).jobs.remove(0);
        // 文件可能在这里关上，关也可能要等硬盘：这时不拿着队列。
        drop(done);
        let mut q = lock(&disk.queue);
        q.left -= 1;
        disk.moved.notify_all();
        if core::mem::take(&mut q.call) || tell {
            ev::poke();
        }
    }
}

/// 建 `path`（连上级目录）、锁上，换到 `file` 的编号上：拿着这个编号的都不用改。`ear` 见 [`Out::ear`]。
fn make(file: &File, path: &Path, ear: &AtomicI32) -> Result<(), Error> {
    let dir = path.parent().unwrap_or(path);
    fsx::mkdir_p(dir)?;
    let new = fsx::open_append(path)?;
    // 刚建的会话日志没有别人拿着锁；输入历史几个进程都会写，锁不上也照样写。
    let _ = fsx::lock(&new);
    sys::renew(file.as_raw_fd(), new.into_raw_fd());
    if ear.load(Relaxed) == Out::BIND {
        // 绑不成的（这个文件系统不收套接字），只是没有人能敲它的门。
        ear.store(sys::listen(dir), Relaxed);
    }
    Ok(())
}

impl Job {
    fn write(&self) {
        let (Out { file, ear, st, .. }, at, before) = match &self.to {
            To::End(out, at, before) => (&**out, at, before),
            To::Path(path, tmp, new) => {
                // 没写成的不管：下一次整个重写。
                if *new && let Some(dir) = Path::new(path).parent() {
                    let _ = fsx::mkdir_p(dir);
                }
                let _ = fsx::write_atomic(path.as_ref(), tmp.as_ref(), &self.bytes);
                return;
            }
            To::Task(f, _) => {
                let f = lock(f).take();
                return f.into_iter().for_each(|f| f());
            }
        };
        let new = match &*lock(st) {
            now if now.lost => return,
            now => now.new.clone(),
        };
        let made = new.is_none_or(|path| make(file, &path, ear).is_ok());
        let mut left = &self.bytes[..];
        while made && !left.is_empty() {
            match (&*file).write(left) {
                Ok(n) if n > 0 => left = &left[n..],
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                _ => break,
            }
        }
        let stamp = fsx::fstat(file);
        let mut st = lock(st);
        st.new.take_if(|_| made);
        if !left.is_empty() {
            let done = &self.bytes[..self.bytes.len() - left.len()];
            (st.end, st.chars, st.lost) = (at + done.len() as u64, before + chars(done) as u64, true);
        }
        if let Ok(stamp) = stamp {
            st.stamp = stamp;
        }
    }

    fn push(mut self) {
        let disk = disk();
        let mut q = lock(&disk.queue);
        q.on = q.on || sys::thread(run, (&raw const *disk).cast_mut().cast(), 64 * 1024);
        if !q.on {
            // 起不了线程：自己写。
            return self.write();
        }
        // 同一个文件的并进排着的那一段：一次写的慢多半不看长短，少写几次就少等几次；整个换掉的只要最后那一份。
        // 头一段可能正写着，不动它；中间隔着别的事（[`task`]）的不并，它写的可能就是这个文件。
        let from = q.jobs.iter().rposition(|j| matches!(j.to, To::Task(..))).unwrap_or(0) + 1;
        for j in q.jobs.iter_mut().skip(from).filter_map(Arc::get_mut) {
            match (&j.to, &self.to) {
                (To::End(a, ..), To::End(b, ..)) if Arc::ptr_eq(a, b) => return j.bytes.append(&mut self.bytes),
                (To::Path(a, ..), To::Path(b, ..)) if a == b => return j.bytes = self.bytes,
                _ => {}
            }
        }
        q.jobs.push(Arc::new(self));
        q.left += 1;
        disk.moved.notify_all();
    }
}

impl Drop for Out {
    /// 套接字绑好了，会话却已经关了：没有人来取，也没有人关。
    #[cold]
    fn drop(&mut self) {
        let ear = *self.ear.get_mut();
        if ear > Out::MAIL {
            sys::close(ear);
        }
    }
}

impl Out {
    /// 建文件的时候在它旁边开一个套接字。
    pub(crate) const BIND: i32 = -1;
    /// 收件目录看过了一遍。描述符不会是它：0 到 2 是标准输入、输出、错误。
    pub(crate) const MAIL: i32 = 1;

    pub fn new(file: File) -> Result<Arc<Out>, Error> {
        let stamp = fsx::fstat(&file)?;
        Ok(Arc::new(Out { file, ear: AtomicI32::new(0), st: Mutex::new(State { end: stamp.size, chars: 0, stamp, lost: false, new: None }), base: None }))
    }

    /// 打开的 `file` 要是还有排着的，交回排着的那一个（还没写进去的也读得到），没有的另起一个。
    pub fn of(file: File) -> Result<Arc<Out>, Error> {
        let me = fsx::fstat(&file)?;
        let q = lock(&disk().queue);
        let same = q.jobs.iter().find_map(|j| match &j.to {
            To::End(out, ..) if out.stamp().same_file(&me) => Some(out.clone()),
            _ => None,
        });
        drop(q);
        same.map_or_else(|| Out::new(file), Ok)
    }

    /// 拿空文件占着位置的（[`fsx::nothing`]）：头一次往里写的时候，由写盘线程照 `path` 建一个换上。
    pub fn later(&self, path: &Path) {
        lock(&self.st).new = Some(path.into());
    }

    /// 还没有建，或者没有建成。
    pub(crate) fn unborn(&self) -> bool {
        lock(&self.st).new.is_some()
    }

    /// 接在文件末尾（文件是只追加地打开的）。前面有一段没写成的，不要了。
    pub fn append(self: &Arc<Out>, bytes: Vec<u8>) {
        let mut st = lock(&self.st);
        if st.lost {
            return;
        }
        let (at, before) = (st.end, st.chars);
        st.end += bytes.len() as u64;
        st.chars += chars(&bytes) as u64;
        drop(st);
        Job { to: To::End(self.clone(), at, before), bytes }.push();
    }

    /// 没有排着的时候：截到 `len` 那么长。
    pub fn cut(&self, len: u64) -> Result<(), Error> {
        self.file.set_len(len - self.before())?;
        // 只在内存里的那种不是「只追加」的，见 [`fsx::nameless`]；macOS 上文件大小的上限照句柄自己的位置算，它不跟着截短。
        #[cfg(any(target_os = "android", target_os = "macos"))]
        std::io::Seek::seek(&mut &self.file, std::io::SeekFrom::Start(len - self.before()))?;
        let stamp = fsx::fstat(&self.file)?;
        let mut st = lock(&self.st);
        (st.end, st.stamp) = (len, stamp);
        Ok(())
    }

    /// 文件的最后一截（至多 `most` 个字节，还排着的也算）放进 `buf`，交回文件有多长、经这里接上去多少个字。全程拿着 `st`：
    /// 写盘线程随时会记下没写成，读到的和交回的要是同一刻的。没有排着的时候照文件现在的长短，它可能被别人截短了。
    #[lean]
    pub fn tail(&self, most: u64, buf: &mut Vec<u8>) -> Result<(u64, u64), Error> {
        let st = lock(&self.st);
        let end = if self.busy(false) { st.end } else { fsx::fstat(&self.file)?.size };
        let n = end.min(most);
        buf.resize(n as usize, 0);
        self.read_at(buf, end - n)?;
        Ok((end, st.chars))
    }

    /// 排着的几段里是这个文件的：在文件的哪里、字节。
    fn queued<'a>(&self, q: &'a Queue) -> impl Iterator<Item = (u64, &'a [u8])> {
        q.jobs.iter().filter_map(move |j| match &j.to {
            To::End(out, at, _) if core::ptr::eq(&**out, self) => Some((*at, &j.bytes[..])),
            _ => None,
        })
    }

    /// 从 `off` 起读满 `buf`（不越过末尾），还排着的从队列里读。
    pub fn read_at(&self, buf: &mut [u8], off: u64) -> Result<(), Error> {
        if self.base.is_some() {
            return self.fill(buf, off);
        }
        let filed = self.unfiled(buf, off);
        fsx::read_at(&self.file, &mut buf[..filed], off)
    }

    /// 同 [`Out::read_at`]，不等硬盘（见 [`fsx::read_some`]）：交回读到了多少，可能短一截。
    pub fn read_now(&self, buf: &mut [u8], off: u64, ahead: bool) -> Result<usize, Error> {
        if self.base.is_some() {
            return self.some(buf, off, false, ahead);
        }
        let filed = self.unfiled(buf, off);
        // 都还排着的不碰文件：它可能正在建，macOS 上换编号的那一下（[`make`]）谁读都不成。
        let n = if filed > 0 { fsx::read_some(&self.file, &mut buf[..filed], off, false, ahead)? } else { 0 };
        Ok(if n < filed { n } else { buf.len() })
    }

    /// 前面接上一段。只在还没有人拿着它的时候。
    #[cold]
    pub(crate) fn graft(self: &mut Arc<Out>, base: Arc<Base>) -> Result<(), Error> {
        let me = Arc::get_mut(self).ok_or(ErrorKind::ResourceBusy)?;
        me.st.get_mut().unwrap_or_else(PoisonError::into_inner).end += base.len;
        me.base = Some(base);
        Ok(())
    }

    #[cold]
    pub(crate) fn base(&self) -> Option<Arc<Base>> {
        self.base.clone()
    }

    /// 接在前面的一段有多长。
    #[inline]
    pub(crate) fn before(&self) -> u64 {
        self.base.as_ref().map_or(0, |b| b.len)
    }

    /// 从 `off` 起读一截，见 [`fsx::read_some`]；还排着的不看。平常的不走 [`Out::some`]：打开会话时少载入一片少用的代码。
    #[inline]
    pub(crate) fn peek(&self, buf: &mut [u8], off: u64, wait: bool, ahead: bool) -> Result<usize, Error> {
        if self.base.is_some() { self.some(buf, off, wait, ahead) } else { fsx::read_some(&self.file, buf, off, wait, ahead) }
    }

    /// 从 `off` 起读一截，一次只读一个文件里的，见 [`fsx::read_some`]。前面那一段读不满的（被别人截短了）报错，不当成到头了。
    #[cold]
    #[inline(never)]
    fn some(&self, buf: &mut [u8], off: u64, wait: bool, ahead: bool) -> Result<usize, Error> {
        let before = self.before();
        if let Some(b) = self.base.as_ref().filter(|_| off < before) {
            let n = buf.len().min((before - off) as usize);
            return match fsx::read_some(&b.file, &mut buf[..n], off, wait, ahead)? {
                0 if n > 0 => Err(ErrorKind::UnexpectedEof.into()),
                got => Ok(got),
            };
        }
        let filed = self.unfiled(buf, off);
        let n = if filed > 0 { fsx::read_some(&self.file, &mut buf[..filed], off - before, wait, ahead)? } else { 0 };
        Ok(if n < filed { n } else { buf.len() })
    }

    #[cold]
    #[inline(never)]
    fn fill(&self, mut buf: &mut [u8], mut off: u64) -> Result<(), Error> {
        while !buf.is_empty() {
            let n = self.some(buf, off, true, false)?;
            if n == 0 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            (buf, off) = (&mut buf[n..], off + n as u64);
        }
        Ok(())
    }

    /// `buf` 里还排着的那一截从队列里抄，交回前面有多少要从文件里读。
    fn unfiled(&self, buf: &mut [u8], off: u64) -> usize {
        // 排着的几段首尾相接，一直到末尾：文件里要读的是它们前面的那一截。
        let mut filed = buf.len();
        for (at, bytes) in self.queued(&lock(&disk().queue)) {
            let to = at.saturating_sub(off) as usize;
            if let (Some(buf), Some(part)) = (buf.get_mut(to..), bytes.get(off.saturating_sub(at) as usize..)) {
                let n = part.len().min(buf.len());
                buf[..n].copy_from_slice(&part[..n]);
                filed = filed.min(to);
            }
        }
        filed
    }

    /// 还有排着的没有。`call`：还有的，办完一段叫一声事件循环（[`ev::LANDED`]）。
    pub fn busy(&self, call: bool) -> bool {
        let mut q = lock(&disk().queue);
        let busy = self.queued(&q).next().is_some();
        q.call |= busy && call;
        busy
    }

    /// 文件有多长，还排着的也算；有一段没写成以后，是真写进去的。
    #[cold]
    pub fn size(&self) -> u64 {
        lock(&self.st).end
    }

    /// 有一段没写成，从它起的都没有写进文件。
    pub fn lost(&self) -> bool {
        lock(&self.st).lost
    }

    /// 最近一次写完以后文件的样子。
    pub fn stamp(&self) -> Stamp {
        lock(&self.st).stamp
    }
}

/// 把 `path` 上的文件整个换成 `bytes`：先写旁边的临时文件再改名。同一个路径还没开始写的那一份不写了。
///
/// `new` 的连目录一起建好；别的，目录没有了就是有意删掉的（会话），不写。
pub fn replace(path: PathBuf, bytes: Vec<u8>, new: bool) {
    let path = path.into_os_string();
    let mut tmp = path.clone();
    tmp.push(".tmp");
    Job { to: To::Path(path, tmp, new), bytes }.push();
}

/// 在写盘线程里做 `f`，排在它前面的先写完；做完叫一声事件循环（[`ev::LANDED`]）。
#[cold]
pub fn task(f: Task) {
    give(f, true);
}

/// 同 [`task`]，`call` 是做完要不要叫一声。平常的会话也走。
pub fn give(f: Task, call: bool) {
    Job { to: To::Task(Mutex::new(Some(f)), call), bytes: Vec::new() }.push();
}

/// 排着的太多了。太多的，办完一段叫一声事件循环（[`ev::LANDED`]）。
pub fn full() -> bool {
    let mut q = lock(&disk().queue);
    let full = q.jobs.iter().map(|j| j.bytes.len()).sum::<usize>() > FULL;
    q.call |= full;
    full
}

/// 等到排着的都写完。
#[cold]
pub fn wait() {
    drop(disk().sleep(|q| q.left == 0));
}

/// 交给别的线程去 [`wait`]，等的是叫它的这个线程排的：程序里只有一条队列，测试里一个线程一条（见 [`disk`]）。
#[cfg(not(any(test, feature = "testing")))]
pub fn waiter() -> impl FnOnce() + Send {
    wait
}

#[cfg(any(test, feature = "testing"))]
pub fn waiter() -> impl FnOnce() + Send {
    let mine = disk();
    move || drop(mine.sleep(|q| q.left == 0))
}

#[cfg(any(test, feature = "testing"))]
#[cfg_attr(not(test), allow(dead_code, unused_imports))] // 里面的测试没有编进来
pub mod tests {
    use super::*;
    use crate::base::fsx::{open_append, test_dir};
    use std::fs;
    use std::io::{PipeReader, Read};
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::path::Path;

    /// 只装得下一页的管道，写的一头交给写盘线程。macOS 的能装多少改不了，是 [`ROOM`]。
    fn pipe() -> (PipeReader, Arc<Out>) {
        let (r, w) = std::io::pipe().unwrap();
        let w = File::from(OwnedFd::from(w));
        // SAFETY: 只改这根管道能装多少。
        #[cfg(not(target_os = "macos"))]
        unsafe { libc::fcntl(w.as_raw_fd(), libc::F_SETPIPE_SZ, 4096) };
        (r, Out::new(w).unwrap())
    }

    /// 硬盘忙得一次写回不来：这个线程排的写都停在这里，放掉它（drop）才接着走。
    pub fn stall() -> PipeReader {
        let (r, w) = pipe();
        #[cfg(target_os = "macos")]
        (&w.file).write_all(&[b'x'; ROOM]).unwrap();
        w.append(vec![b'x'; held()]);
        r
    }

    #[cfg(target_os = "macos")]
    const ROOM: usize = 64 << 10;

    /// [`stall`] 写多少字节：比 [`pipe`] 装得下的多一些。
    fn held() -> usize {
        // macOS 的先塞满了，再写多少都停住。
        if cfg!(target_os = "macos") { 5000 } else { crate::base::split::page() + 904 }
    }

    /// 放掉 [`stall`] 停住的，等排着的都写完。
    pub fn go_on(stuck: PipeReader) {
        drop(stuck);
        wait();
    }

    #[test]
    fn a_file_made_later_is_made_by_the_first_write() {
        let dir = test_dir("disk-later");
        let path = dir.join("上级/再上级/文件😀");
        let later = |path: &Path| {
            let out = Out::new(fsx::nothing().unwrap()).unwrap();
            out.later(path);
            out
        };
        let (out, bad) = (later(&path), later(&path.join("在一个文件下面")));
        let read = |n: usize| {
            let mut buf = vec![0; n];
            out.read_at(&mut buf, 0).unwrap();
            String::from_utf8(buf).unwrap()
        };
        let stuck = stall();
        out.append("第一段😀".into());
        bad.append("记不下来".into());
        assert!(!dir.join("上级").exists() && out.unborn() && read(13) == "第一段😀", "还排着的也读得到");
        drop(stuck);
        wait();
        out.append("，结尾是中文".into());
        wait();
        assert!(!out.unborn() && !out.lost() && out.stamp() == fsx::stat(&path).unwrap());
        assert_eq!((fs::read_to_string(&path).unwrap(), read(31)), ("第一段😀，结尾是中文".into(), "第一段😀，结尾是中文".into()));
        assert!(fsx::lock(&File::open(&path).unwrap()).is_err(), "锁上了，别的进程打不开");
        assert!(bad.unborn() && bad.lost());
    }

    /// 平常的会话每句都走的那一种，做完不叫醒事件循环。
    #[test]
    fn a_quiet_task_wakes_nobody() {
        let stuck = stall();
        give(Box::new(|| {}), false);
        task(Box::new(|| {}));
        let tells: Vec<bool> = lock(&disk().queue).jobs.iter().filter_map(|j| if let To::Task(_, tell) = &j.to { Some(*tell) } else { None }).collect();
        assert_eq!(tells, [false, true]);
        go_on(stuck);
    }

    /// 这个文件还排着多少字节。
    pub fn queued(out: &Out) -> usize {
        out.queued(&lock(&disk().queue)).map(|j| j.1.len()).sum()
    }

    /// 这个文件从此读不了（硬盘坏了那样）：它的编号换成了管道写的一头。
    pub fn spoil(out: &Out) {
        let (_r, w) = std::io::pipe().unwrap();
        // SAFETY: 两个编号都开着。
        assert!(unsafe { libc::dup2(w.as_raw_fd(), out.file.as_raw_fd()) } >= 0);
    }

    /// 句柄换成只能读的，已经交出去的那几份一起换；`yes` 是 false 的换回来。
    pub fn only_read(out: &Out, path: &Path, yes: bool) {
        let file = if yes { File::open(path) } else { open_append(path) };
        sys::renew(out.file.as_raw_fd(), file.unwrap().into_raw_fd());
    }

    /// 写什么都写不进去的一个。macOS 没有这样的设备：拿只能读的句柄。
    #[cfg(test)]
    fn full_disk() -> Arc<Out> {
        #[cfg(target_os = "macos")]
        return Out::new(fsx::nothing().unwrap()).unwrap();
        #[cfg(not(target_os = "macos"))]
        end(Path::new(sys::FULL))
    }

    fn end(path: &Path) -> Arc<Out> {
        Out::new(open_append(path).unwrap()).unwrap()
    }

    #[test]
    fn a_read_that_does_not_wait_gives_back_no_more_than_what_was_in_memory() {
        let path = test_dir("disk-now").join("文件");
        let text = "读到的，结尾是表情😀".repeat(20_000);
        fs::write(&path, &text).unwrap();
        fsx::cool(&path);
        let (out, mut all) = (end(&path), Vec::new());
        // 只有头一页读进了内存。
        // SAFETY: 只改这个打开的文件怎么预读。
        #[cfg(not(target_os = "macos"))]
        unsafe { libc::posix_fadvise(out.file.as_raw_fd(), 0, 0, libc::POSIX_FADV_RANDOM) };
        out.read_at(&mut [0; 9], 0).unwrap();
        while all.len() < text.len() {
            let mut buf = vec![0; 9000.min(text.len() - all.len())];
            match out.read_now(&mut buf, all.len() as u64, true) {
                Ok(n) => all.extend_from_slice(&buf[..n]),
                Err(e) => assert_eq!(e.kind(), ErrorKind::WouldBlock),
            }
            assert!(text.as_bytes().starts_with(&all), "{}", all.len());
        }
    }

    /// 要的都还排着：不碰文件，它这时读不了也没有关系。
    #[test]
    fn what_is_still_queued_is_read_without_the_file() {
        let text = "头一句，结尾是表情😀";
        let out = end(&test_dir("disk-queued").join("文件"));
        let stuck = stall();
        out.append(text.into());
        spoil(&out);
        // 最后一种要得比排着的长：照样算读满了，多出来的不动（日志只要到它自己的末尾，走不到）。
        for (off, len) in [(0, 9), (0, text.len()), (9, 3), (text.len() - 4, 4), (5, 0), (text.len() - 4, 20)] {
            for now in [true, false] {
                let mut buf = vec![0; len];
                let got = if now { out.read_now(&mut buf, off as u64, true) } else { out.read_at(&mut buf, off as u64).map(|()| len) };
                let want = [text, &"\0".repeat(16)].concat();
                assert_eq!((got.unwrap(), &buf[..]), (len, &want.as_bytes()[off..off + len]), "{off} {len} {now}");
            }
        }
        go_on(stuck);
    }

    #[test]
    fn several_files_queue_up_behind_a_stuck_write_and_read_back_whole() {
        let dir = test_dir("disk-order");
        let paths = ["甲", "乙"].map(|n| dir.join(n));
        paths.iter().for_each(|p| fs::write(p, "原来就有的😀").unwrap());
        let outs = [0, 1].map(|i| end(&paths[i]));
        let mut want = [0, 1].map(|_| "原来就有的😀".to_owned());
        let stuck = stall();
        for n in 0..40 {
            for i in 0..2 {
                let piece = format!("{i} 的第 {n} 段，结尾是表情😀").repeat(n % 3);
                outs[i].append(piece.clone().into());
                want[i] += &piece;
            }
        }
        // 硬盘还停着，两个文件都排得进来；读得到的和写完以后一样，不管切在哪里。
        let check = |when: &str| {
            for (out, want) in outs.iter().zip(&want) {
                for (off, len) in (0..want.len()).step_by(7).flat_map(|off| [1, 40, 700].map(|len| (off, len.min(want.len() - off)))) {
                    let mut got = vec![0; len];
                    out.read_at(&mut got, off as u64).unwrap();
                    assert_eq!(got, want.as_bytes()[off..off + len], "{when} {off} {len}");
                }
            }
        };
        check("停着");
        assert!(outs.iter().all(|o| o.busy(false)));
        assert!(paths.iter().all(|p| fs::read_to_string(p).unwrap() == "原来就有的😀"));
        drop(stuck);
        // 正写着的时候也一样。
        check("写着");
        wait();
        check("写完");
        for i in 0..2 {
            assert_eq!(fs::read_to_string(&paths[i]).unwrap(), want[i]);
            assert!(!outs[i].busy(false) && !outs[i].lost() && outs[i].stamp() == fsx::stat(&paths[i]).unwrap());
        }
    }

    #[test]
    fn a_file_let_go_with_pieces_waiting_stays_open_until_they_are_written() {
        let dir = test_dir("disk-handles");
        let stuck = stall();
        // 一百个文件，中间有一个写不进去的：编号过了 64 也各记各的。
        let mut full = Vec::new();
        for n in 0..100 {
            let file = open_append(&dir.join(n.to_string())).unwrap();
            fsx::lock(&file).unwrap();
            let out = Out::new(file).unwrap();
            ["第一段，", "第二段😀"].iter().for_each(|s| out.append(format!("{n} {s}").into()));
            if n % 10 == 5 {
                full.push(full_disk());
                full.last().unwrap().append(b"x".to_vec());
                full.push(out);
            }
        }
        // 外面都放手了，文件还没关（锁还在）：后来开的文件拿不到它们的编号。
        let locked = |n: usize| fsx::lock(&open_append(&dir.join(n.to_string())).unwrap()).is_err();
        assert!((0..100).all(locked));
        let later: Vec<_> = (100..200).map(|n| open_append(&dir.join(n.to_string())).unwrap()).collect();
        drop(stuck);
        wait();
        for n in 0..100 {
            assert_eq!(fs::read_to_string(dir.join(n.to_string())).unwrap(), format!("{n} 第一段，{n} 第二段😀"));
        }
        assert!(later.iter().all(|f| f.metadata().unwrap().len() == 0));
        assert!(full.chunks(2).all(|p| p[0].lost() && !p[1].lost()));
        // 写完就关了。
        for n in (0..100).filter(|n| n % 10 != 5) {
            let file = open_append(&dir.join(n.to_string())).unwrap();
            fsx::let_go(&file);
            fsx::lock(&file).unwrap();
        }
    }

    #[test]
    fn only_the_last_of_several_replacements_is_written_and_the_one_under_way_is_left_alone() {
        let dir = test_dir("disk-replace");
        let (p, q) = (dir.join("中文😀.json"), dir.join("别的.json"));
        let jobs = || lock(&disk().queue).jobs.len();
        let stuck = stall();
        for (path, text) in [(&p, "一"), (&q, "别的"), (&p, "二，长一点"), (&p, "三😀")] {
            replace(path.clone(), text.into(), false);
        }
        assert_eq!(jobs(), 3);
        drop(stuck);
        wait();
        assert_eq!((fs::read_to_string(&p).unwrap(), fs::read_to_string(&q).unwrap()), ("三😀".into(), "别的".into()));
        // 头一份正写到一半（临时文件是一根没人读的管道，打开就停在那里）：后来的排在它后面。
        let tmp = dir.join("中文😀.json.tmp");
        let name = std::ffi::CString::new(tmp.to_str().unwrap()).unwrap();
        // SAFETY: name 以 NUL 结尾。
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        replace(p.clone(), "四".into(), false);
        // 起它的一下还没轮到线程也不要紧：头一段一样不许动。
        replace(p.clone(), "五".into(), false);
        replace(p.clone(), "六，结尾是中文".into(), false);
        assert_eq!(jobs(), 2);
        let mut four = String::new();
        File::open(&tmp).unwrap().read_to_string(&mut four).unwrap();
        wait();
        assert_eq!((four, fs::read_to_string(&p).unwrap()), ("四".into(), "六，结尾是中文".into()));
        assert!(!tmp.exists());
    }

    /// 目录没有了的（会话删掉了）不会又建出来；说了是新的，连目录一起建。
    #[test]
    fn only_a_new_file_brings_its_folder_along() {
        let dir = test_dir("disk-new").join("没有的😀/里面");
        replace(dir.join("a"), "一".into(), false);
        wait();
        assert!(!dir.exists());
        replace(dir.join("a"), "二，结尾是中文".into(), true);
        wait();
        assert_eq!(fs::read_to_string(dir.join("a")).unwrap(), "二，结尾是中文");
    }

    /// 中间隔着一件别的事的，后来换的那一份不越过它，也不顶掉它前面的那一份。
    #[test]
    fn a_later_replacement_does_not_jump_over_a_task() {
        let path = test_dir("disk-jump").join("中文😀.json");
        let seen = Arc::new(Mutex::new(String::new()));
        let stuck = stall();
        replace(path.clone(), "一".into(), false);
        let (p, s) = (path.clone(), seen.clone());
        task(Box::new(move || *s.lock().unwrap() = fs::read_to_string(p).unwrap()));
        replace(path.clone(), "二，结尾是表情😀".into(), false);
        drop(stuck);
        wait();
        assert_eq!((seen.lock().unwrap().as_str(), &*fs::read_to_string(&path).unwrap()), ("一", "二，结尾是表情😀"));
    }

    #[test]
    fn nothing_is_written_after_a_piece_that_failed() {
        // 写不进去是一时的（管道满了就报错），后来又写得进去了：断掉的半段后面不许接东西。排着的时候一共的字算上还没写的，
        // 没写成以后只算写进去的：管道装得下的那么多（一页），最后一个字只有头一个字节。
        let (mut r, w) = pipe();
        ev::nonblock(w.file.as_raw_fd());
        let had = |w: &Out| {
            let st = lock(&w.st);
            (st.end, st.chars)
        };
        let stuck = stall();
        // SAFETY: 只问这根管道能装多少。
        #[cfg(not(target_os = "macos"))]
        let room = unsafe { libc::fcntl(w.file.as_raw_fd(), libc::F_GETPIPE_SZ) } as u64;
        #[cfg(target_os = "macos")]
        let room = ROOM as u64;
        w.append("长".repeat(room as usize / 4).into());
        w.append("长".repeat(room as usize / 4).into());
        assert_eq!(had(&w), (room / 2 * 3, room / 2));
        drop(stuck);
        wait();
        assert!(w.lost());
        assert_eq!(had(&w), (room, room.div_ceil(3)));
        let mut buf = vec![0; 2 * room as usize];
        assert_eq!(r.read(&mut buf).unwrap() as u64, room);
        w.append("后面的一段😀".into());
        wait();
        assert_eq!(had(&w), (room, room.div_ceil(3)));
        drop(w);
        assert_eq!(r.read(&mut buf).unwrap(), 0);
    }

    #[test]
    fn the_end_of_a_file_is_the_same_while_it_waits_and_after_it_is_written() {
        let path = test_dir("disk-tail").join("a");
        fs::write(&path, "原来的").unwrap();
        let (out, other) = (end(&path), end(&path.with_file_name("b")));
        let mut stuck = Some(stall());
        other.append(b"x".to_vec());
        out.append("第一段，".into());
        out.append("第二段😀".into());
        // 照路径另外打开的，和手里这一个读到的一样。
        let look = |most: u64| {
            let by_path = Out::of(File::open(&path).unwrap()).unwrap();
            [&out, &by_path].map(|o| {
                let mut buf = vec![7; 3];
                let (size, _) = o.tail(most, &mut buf).unwrap();
                (size, String::from_utf8(buf).unwrap())
            })
        };
        let both = |size: usize, s: &str| [(size as u64, s.to_owned()), (size as u64, s.to_owned())];
        let whole = "原来的第一段，第二段😀";
        for when in ["排着", "写完"] {
            for s in [whole, "段，第二段😀", "段😀", ""] {
                assert_eq!(look(s.len() as u64), both(whole.len(), s), "{when}");
            }
            assert_eq!(look(1000), both(whole.len(), whole), "{when}");
            assert_eq!(out.tail(9, &mut Vec::new()).unwrap().1, 8, "{when}：接上去的字");
            if when == "排着" {
                assert_eq!(fs::read_to_string(&path).unwrap(), "原来的");
                drop(stuck.take());
                wait();
            }
        }
        // 被别人截短了：照现在的长短读。
        fs::write(&path, "短😀").unwrap();
        assert_eq!(look(1000), both(7, "短😀"));
    }

    #[test]
    fn too_much_waiting_is_full_until_it_is_written() {
        let out = end(&test_dir("disk-full").join("a"));
        let Some(room) = FULL.checked_sub(held()) else { return }; // 一页 64 kB 的，堵住管道的那些就已经太多了
        let stuck = stall();
        out.append(vec![b'a'; room]);
        assert!(!full());
        out.append(vec![b'a'; 1]);
        assert!(full());
        drop(stuck);
        wait();
        assert!(!full());
    }

    /// 能屏蔽的都屏蔽了，它自己崩溃的几种留着；起它的线程自己的屏蔽没有变。macOS 上问不到别的线程屏蔽了哪些，让它自己说。
    #[cfg(target_os = "macos")]
    #[test]
    fn the_writer_takes_no_signals() {
        // SAFETY: `old` 由系统填好。
        let blocked = || unsafe {
            let mut old = core::mem::zeroed();
            libc::pthread_sigmask(libc::SIG_BLOCK, core::ptr::null(), &mut old);
            (1..32).filter(|&n| libc::sigismember(&old, n) == 1).collect::<Vec<_>>()
        };
        let (tell, told) = std::sync::mpsc::channel();
        task(Box::new(move || tell.send(blocked()).unwrap()));
        let own = &sys::CRASHES[..sys::OWN];
        assert_eq!(told.recv().unwrap(), (1..32).filter(|n| ![libc::SIGKILL, libc::SIGSTOP].contains(n) && !own.contains(n)).collect::<Vec<_>>());
        assert_eq!(blocked(), []);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_writer_takes_no_signals() {
        // 等写盘线程真写起来：刚起的线程，头一刻屏蔽的还不是交给它的那一份。读走一个字节，它照旧停着。
        let mut stuck = stall();
        stuck.read_exact(&mut [0]).unwrap();
        // 能屏蔽的都屏蔽了：1–31 里除了 SIGKILL、SIGSTOP；它自己崩溃的几种留着，才记得下来、终端才还得回去。
        let own = sys::CRASHES[..sys::OWN].iter().fold(0u64, |m, n| m | 1 << (n - 1));
        let all = (1..32).filter(|n| ![libc::SIGKILL, libc::SIGSTOP].contains(n)).fold(0u64, |m, n| m | 1 << (n - 1)) & !own;
        let blocked = |status: String| {
            let mask = status.lines().find_map(|l| l.strip_prefix("SigBlk:")).unwrap().trim().to_owned();
            u64::from_str_radix(&mask, 16).unwrap() & (all | own) == all
        };
        // 一直屏蔽着的就是写盘线程：别的线程起子进程、起线程的那一瞬间也屏蔽，所以隔一会儿看一次。每次都重新列：列到一半，
        // 排在它前面的线程正好没了，这一次就会漏掉它。
        let mut seen = std::collections::HashMap::new();
        for _ in 0..20 {
            for t in fs::read_dir("/proc/self/task").unwrap().flatten() {
                let Ok(status) = fs::read_to_string(t.path().join("status")) else { continue };
                let (times, always) = seen.entry(t.file_name()).or_insert((0, true));
                (*times, *always) = (*times + 1, *always && blocked(status));
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(seen.values().any(|&(times, always)| always && times > 15), "{seen:?}");
        // 起它的线程自己的屏蔽没有变。
        assert!(!blocked(fs::read_to_string("/proc/thread-self/status").unwrap()));
    }

    /// 没有名字的、只在内存里的：截短了再写，从截的地方接下去，中间没有空的。
    #[test]
    fn a_file_in_memory_goes_on_from_where_it_was_cut() {
        for dir in [Path::new(""), &test_dir("disk-cut")] {
            let out = Arc::new(Out::new(fsx::nameless(dir).unwrap()).unwrap());
            let all = || {
                wait();
                let mut buf = Vec::new();
                out.tail(1000, &mut buf).unwrap();
                String::from_utf8(buf).unwrap()
            };
            out.append("一二三😀".into());
            assert_eq!(all(), "一二三😀");
            for (cut, then, want) in [(6, "四", "一二四"), (0, "五😀", "五😀"), (3, "", "五")] {
                out.cut(cut).unwrap();
                out.append(then.into());
                assert_eq!(all(), want);
            }
        }
    }

    /// macOS 上造不出这种情形：那里的上限只管进程，不管线程。
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn without_a_thread_the_caller_writes_itself() {
        // 线程数的上限是整个用户的：在另起的一个进程里跑（就是这条测试自己，带着记号）。
        let Some(dir) = std::env::var_os("YUJIAN_TEST_NO_THREAD") else {
            let me = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "base::disk::tests::without_a_thread_the_caller_writes_itself", "--nocapture", "--test-threads=1"])
                .env("YUJIAN_TEST_NO_THREAD", test_dir("disk-no-thread"))
                .output()
                .unwrap();
            assert!(me.status.success(), "{}{}", String::from_utf8_lossy(&me.stdout), String::from_utf8_lossy(&me.stderr));
            return;
        };
        // SAFETY: 入参合法；getuid 不会出错。
        let root = unsafe {
            let none = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
            libc::setrlimit(libc::RLIMIT_NPROC, &none);
            libc::getuid() == 0
        };
        if root {
            return; // 这个上限不管 root。
        }
        let (a, m) = (Path::new(&dir).join("a"), Path::new(&dir).join("m.json"));
        let (out, full) = (end(&a), full_disk());
        for n in 1..3 {
            out.append("一段😀".into());
            // 回来的时候已经在文件里了。
            assert_eq!(fs::read_to_string(&a).unwrap(), "一段😀".repeat(n));
            assert!(!out.busy(true) && !out.lost() && out.stamp() == fsx::stat(&a).unwrap());
        }
        full.append(b"x".to_vec());
        assert!(full.lost());
        replace(m.clone(), "整个换掉".into(), false);
        assert_eq!(fs::read_to_string(&m).unwrap(), "整个换掉");
        wait();
        assert!(!lock(&disk().queue).on);
    }
}
