//! 自己的一份堆：小的挨着放，空出来的页还给系统。给系统的分配器太占地方的地方用：macOS 的那一份一种大小占一页，页是 16 kB，活着 20 kB 的东西要占掉
//! 三百多 kB。用不用由程序定（`#[global_allocator]`），这里没有全局的一份；库里别的文件也不知道有它。
//!
//! 向系统一次要一截（[`SEG`]，没有写过的页不占内存），切成 1 kB 的格子，从低的地址起找空的。大一点的占连着的几格；小的分成 [`SIZES`] 那几种，一格里
//! 放同样大的。再大的（[`BIG`]）单独映射，放掉时整块还回去。空出来的页等程序说安静了再还（[`Heap::rest`]）：放掉时就还，马上又要的话白跑两趟。
//!
//! 别处写坏了、还错了的，发行的只查得出一样：还了一块已经空着的，它那一页还给了系统的也算；那一处又给了别人的、整截都还了的、单独映射的查不出。
//! `CHECK` 的（平常编的、测试都是）每块后面多一截记号，见 [`Heap::seal`]。

use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::ptr::null_mut;

#[cfg(target_os = "macos")]
use super::mac as libc;
use super::split::page;

const CELL: usize = 1 << 10;
const SEG: usize = 4 << 20;
const CELLS: usize = SEG / CELL;
/// 写过没有，照这么大一块一块地记。没有比它小的页。
const STEP: usize = 4 << 10;
/// 从这么大起单独映射：同 [`super::sys::ALONE`]。
const BIG: usize = super::sys::ALONE;
/// 一格里放同样大的：有哪几种。
const SIZES: [usize; 13] = [16, 32, 48, 64, 80, 96, 112, 128, 160, 192, 240, 320, 496];
const HEAD: usize = 32;
/// [`Heap::rest`] 一次拿着锁还几段：还一段约 2.5 微秒，别的线程等不久。
const ONCE: usize = 64;

/// 一截的头，占它的第一格。
struct Seg {
    next: *mut Seg,
    /// 还空着几格。
    free: usize,
    /// 每格一位：用着的。
    used: [u64; CELLS / 64],
    /// 每 [`STEP`] 一位：给出去过、还没有还给系统的。
    wrote: [u64; SEG / STEP / 64],
}

/// 放小的的一格的头。还放得下的几格连成一串。
struct Slab {
    prev: *mut Slab,
    next: *mut Slab,
    /// 每个一位：空着的。
    free: u64,
}
const _: () = assert!(size_of::<Seg>() <= CELL && size_of::<Slab>() <= HEAD && SEG / CELL % 64 == 0);

struct All {
    segs: *mut Seg,
    slabs: [*mut Slab; SIZES.len()],
    /// 最近还的几块，还没有真的还，见 [`Heap::later`]；下一块放在哪里。
    late: [Option<(*mut u8, Layout)>; LATE],
    turn: usize,
}
const LATE: usize = if cfg!(debug_assertions) { 64 } else { 0 };

/// 还错了：说是哪一种。
type Bad = &'static str;
const TWICE: Bad = "freed twice";
const PAST: Bad = "written past its end, or freed with another size";
const AFTER: Bad = "written after it was freed";
const ALIEN: Bad = "not a block of this heap";

pub struct Heap<const CHECK: bool = { cfg!(debug_assertions) }> {
    lock: Lock,
    all: UnsafeCell<All>,
    bad: fn(Bad) -> !,
}
// SAFETY: `all` 只在拿着 `lock` 的时候碰。
unsafe impl<const CHECK: bool> Sync for Heap<CHECK> {}

/// 要等就睡着等的锁，自己不要内存。
#[cfg(not(target_os = "macos"))]
struct Lock(std::sync::Mutex<()>);
#[cfg(not(target_os = "macos"))]
impl Lock {
    const NEW: Lock = Lock(std::sync::Mutex::new(()));

    fn hold<T>(&self, f: impl FnOnce() -> T) -> T {
        let _held = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f()
    }

    /// 见 [`Heap::across`]。这种锁只是内存里的一个数，不记是谁拿的：两个进程各有一份，各放各的。
    fn across<T>(&self, f: impl FnOnce() -> T) -> T {
        self.hold(f)
    }
}

/// 标准库在 macOS 上的那一份头一次用时要内存，所以用系统的。
#[cfg(target_os = "macos")]
struct Lock(UnsafeCell<libc::os_unfair_lock>);
#[cfg(target_os = "macos")]
impl Lock {
    const NEW: Lock = Lock(UnsafeCell::new(libc::OS_UNFAIR_LOCK_INIT));

    fn hold<T>(&self, f: impl FnOnce() -> T) -> T {
        // SAFETY: 锁一直在原地；同一个线程拿、放，`f` 里不再拿它。
        unsafe {
            libc::os_unfair_lock_lock(self.0.get());
            let got = f();
            libc::os_unfair_lock_unlock(self.0.get());
            got
        }
    }

    /// 见 [`Heap::across`]。这种锁记着是哪个线程拿的，新的进程里线程换了号，放不开（当场就停），写回没有人拿着的样子：那里只有这一个线程。
    fn across<T>(&self, f: impl FnOnce() -> T) -> T {
        // SAFETY: 同上；新的进程里没有别的线程碰它。
        unsafe {
            let me = libc::getpid();
            libc::os_unfair_lock_lock(self.0.get());
            let got = f();
            if libc::getpid() == me {
                libc::os_unfair_lock_unlock(self.0.get());
            } else {
                self.0.get().write(libc::OS_UNFAIR_LOCK_INIT);
            }
            got
        }
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Slab(usize),
    Cells(usize),
    Big,
}

fn kind(l: Layout) -> Kind {
    let (size, align) = (l.size(), l.align());
    if size >= BIG || align > CELL {
        Kind::Big
    } else if align > 16 || size > SIZES[SIZES.len() - 1] {
        Kind::Cells(size.div_ceil(CELL).max(1))
    } else if size <= 128 {
        Kind::Slab(size.div_ceil(16).max(1) - 1)
    } else {
        Kind::Slab(8 + SIZES[8..].iter().position(|&s| size <= s).unwrap_or(0))
    }
}

fn all_free(k: usize) -> u64 {
    u64::MAX >> (64 - (CELL - HEAD) / SIZES[k])
}

/// 向系统要 `len` 个字节，在 `at`（空的由它定）；要不到的是空的。
unsafe fn raw(at: *mut u8, len: usize, flags: libc::c_int) -> *mut u8 {
    // macOS 上写在描述符那里的是标记，`vmmap`、`footprint` 里认得出是它（240 起留给程序自己用）。
    let tag = if cfg!(target_os = "macos") { 240 << 24 } else { -1 };
    // SAFETY: 没有写明要占掉别人的（`MAP_FIXED`），不碰已经有的映射；写明的由叫的一方保证。
    let at = unsafe { libc::mmap(at.cast(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON | flags, tag, 0) };
    if at == libc::MAP_FAILED { null_mut() } else { at.cast() }
}

/// 同 [`raw`]，开头对齐到 `align`，`len` 是整页的。
unsafe fn map(len: usize, align: usize) -> *mut u8 {
    // SAFETY: 多要的两头是自己刚要来的，没有人用。
    unsafe {
        let more = if align > page() { align } else { 0 };
        let Some(whole) = len.checked_add(more) else { return null_mut() };
        let at = raw(null_mut(), whole, 0);
        if at.is_null() || more == 0 {
            return at;
        }
        let skip = at.align_offset(align);
        if skip > 0 {
            libc::munmap(at.cast(), skip);
        }
        if more > skip {
            libc::munmap(at.add(skip + len).cast(), more - skip);
        }
        at.add(skip)
    }
}

/// 整页的一段还给系统，还能照样用，读出来是零；还不成的是假。
///
/// macOS 上照原样再映射一遍（换不成的，系统把原来的放回去）。那里的 `MADV_FREE_REUSABLE` 对 `fork` 过的进程什么都不做，还说成了；`MADV_FREE`
/// 不算还了。别处的 `MADV_DONTNEED` 不动映射。
unsafe fn clear(at: *mut u8, len: usize) -> bool {
    // SAFETY: 这一段是自己要来的，里面没有活着的东西。
    #[cfg(target_os = "macos")]
    return unsafe { !raw(at, len, libc::MAP_FIXED).is_null() };
    // SAFETY: 同上。
    #[cfg(not(target_os = "macos"))]
    return unsafe { libc::madvise(at.cast(), len, libc::MADV_DONTNEED) == 0 };
}

/// 从低的一头起，连着 `n` 格空的从哪里起。
fn find(used: &[u64; CELLS / 64], n: usize) -> Option<usize> {
    let (mut at, mut run) = (0, 0);
    for (w, &word) in used.iter().enumerate() {
        let mut bit = 0;
        while bit < 64 {
            let rest = word >> bit;
            let free = (rest.trailing_zeros() as usize).min(64 - bit);
            if free > 0 {
                if run == 0 {
                    at = w * 64 + bit;
                }
                run += free;
                if run >= n {
                    return Some(at);
                }
                bit += free;
            } else {
                run = 0;
                bit += rest.trailing_ones() as usize;
            }
        }
    }
    None
}

/// 从 `at` 起的 `n` 位落在哪几个字里，各是哪几位。
fn bits(at: usize, n: usize) -> impl Iterator<Item = (usize, u64)> {
    (at / 64..(at + n).div_ceil(64)).map(move |w| {
        let (from, to) = (at.max(w * 64) - w * 64, (at + n).min(w * 64 + 64) - w * 64);
        (w, u64::MAX >> (64 - (to - from)) << from)
    })
}

impl Seg {
    fn take(&mut self, at: usize, n: usize) {
        bits(at, n).for_each(|(w, m)| self.used[w] |= m);
        let (from, to) = (at * CELL / STEP, ((at + n) * CELL).div_ceil(STEP));
        bits(from, to - from).for_each(|(w, m)| self.wrote[w] |= m);
        self.free -= n;
    }

    fn give(&mut self, at: usize, n: usize) -> Result<(), Bad> {
        if bits(at, n).any(|(w, m)| self.used[w] & m != m) {
            return Err(TWICE);
        }
        bits(at, n).for_each(|(w, m)| self.used[w] &= !m);
        self.free += n;
        Ok(())
    }

    /// 第 `p` 页空着，并且给出去过。
    fn idle(&self, p: usize, page: usize) -> bool {
        bits(p * page / STEP, page / STEP).any(|(w, m)| self.wrote[w] & m != 0) && bits(p * page / CELL, page / CELL).all(|(w, m)| self.used[w] & m == 0)
    }
}

/// `p` 在哪一截的第几格。
///
/// # Safety
/// `p` 是格子里的一块。
unsafe fn seat(p: *mut u8) -> (*mut Seg, usize) {
    let off = p as usize % SEG;
    // SAFETY: 每一截照自己的大小对齐。
    (unsafe { p.sub(off) }.cast(), off / CELL)
}

// SAFETY（下面几个都是）：只在拿着锁时叫；连在一起的几截、几格都是自己写好的头，还没有还给系统。收 `p` 的，`p` 和大小（照它算出来的 `kind`、几格）是
// 当初给出去的那一块；还过了的也收，要说得出来，所以先看那一格是不是用着，再看格子里写的。
impl All {
    unsafe fn cells(&mut self, n: usize) -> *mut u8 {
        unsafe {
            let mut s = self.segs;
            loop {
                if s.is_null() {
                    s = map(SEG, SEG).cast();
                    if s.is_null() {
                        return null_mut();
                    }
                    // Linux 会把没有写过的页也一起凑成 2 MB 的大页，占得多，还也还不干净。
                    #[cfg(any(target_os = "linux", target_os = "android"))]
                    libc::madvise(s.cast(), SEG, libc::MADV_NOHUGEPAGE);
                    s.write(Seg { next: self.segs, free: CELLS, used: [0; _], wrote: [0; _] });
                    (*s).take(0, 1);
                    self.segs = s;
                }
                if (*s).free >= n && let Some(at) = find(&(*s).used, n) {
                    (*s).take(at, n);
                    return s.cast::<u8>().add(at * CELL);
                }
                s = (*s).next;
            }
        }
    }

    unsafe fn small(&mut self, k: usize) -> *mut u8 {
        unsafe {
            let mut s = self.slabs[k];
            if s.is_null() {
                s = self.cells(1).cast();
                if s.is_null() {
                    return null_mut();
                }
                s.write(Slab { prev: null_mut(), next: null_mut(), free: all_free(k) });
                self.slabs[k] = s;
            }
            let i = (*s).free.trailing_zeros() as usize;
            (*s).free &= (*s).free - 1;
            if (*s).free == 0 {
                self.unlink(k, s);
            }
            s.cast::<u8>().add(HEAD + i * SIZES[k])
        }
    }

    unsafe fn unlink(&mut self, k: usize, s: *mut Slab) {
        unsafe {
            let Slab { prev, next, .. } = *s;
            if prev.is_null() { self.slabs[k] = next } else { (*prev).next = next }
            if !next.is_null() {
                (*next).prev = prev;
            }
        }
    }

    unsafe fn put(&mut self, p: *mut u8, kind: Kind) -> Result<(), Bad> {
        unsafe {
            let k = match kind {
                Kind::Big => return Ok(()),
                Kind::Cells(n) => {
                    let (s, at) = seat(p);
                    return (*s).give(at, n);
                }
                Kind::Slab(k) => k,
            };
            let off = p as usize % CELL;
            let s = p.sub(off).cast::<Slab>();
            // 那一格已经空了的，头可能连同页一起还掉了，不能信它。
            let (seg, at) = seat(s.cast());
            if (*seg).used[at / 64] >> (at % 64) & 1 == 0 {
                return Err(TWICE);
            }
            let (was, one) = ((*s).free, 1 << ((off - HEAD) / SIZES[k]));
            if was & one != 0 {
                return Err(TWICE);
            }
            (*s).free |= one;
            if (*s).free == all_free(k) {
                if was != 0 {
                    self.unlink(k, s);
                }
                return (*seg).give(at, 1);
            }
            if was == 0 {
                (*s).prev = null_mut();
                (*s).next = self.slabs[k];
                if !(*s).next.is_null() {
                    (*(*s).next).prev = s;
                }
                self.slabs[k] = s;
            }
            Ok(())
        }
    }

    /// 占 `a` 格的一块原地改成 `b` 格；后面不空的是假。
    unsafe fn fit(&mut self, p: *mut u8, a: usize, b: usize) -> Result<bool, Bad> {
        unsafe {
            let (s, at) = seat(p);
            if b < a {
                (*s).give(at + b, a - b)?;
            } else if b > a {
                if at + b > CELLS || bits(at + a, b - a).any(|(w, m)| (*s).used[w] & m != 0) {
                    return Ok(false);
                }
                (*s).take(at + a, b - a);
            }
            Ok(true)
        }
    }

    /// 空着的页用 `clear` 还给系统，至多 [`ONCE`] 段；整截都空着的整截还，只剩一截的留着。交回还有没有没还的。
    ///
    /// 没还成的那几格从此算用着，不再给人：不管那里还有没有映射，都写不到上面去。
    #[cfg_attr(target_os = "android", super::split::lean)] // 安静下来才叫，紧接着就把少用的一段放掉；那里平常的一段快满了
    unsafe fn rest(&mut self, page: usize, clear: unsafe fn(*mut u8, usize) -> bool) -> bool {
        unsafe {
            let (mut link, mut did) = (&raw mut self.segs, 0);
            while !(*link).is_null() {
                let s = *link;
                if (*s).free == CELLS - 1 && !((*s).next.is_null() && link == &raw mut self.segs) {
                    *link = (*s).next;
                    libc::munmap(s.cast(), SEG);
                    return true;
                }
                let mut p = 0;
                while p < SEG / page {
                    let from = p;
                    while p < SEG / page && (*s).idle(p, page) {
                        p += 1;
                    }
                    if p == from {
                        p += 1;
                        continue;
                    }
                    if did == ONCE {
                        return true;
                    }
                    did += 1;
                    let (at, len) = (from * page, (p - from) * page);
                    if !clear(s.cast::<u8>().add(at), len) {
                        (*s).take(at / CELL, len / CELL);
                    }
                    bits(at / STEP, len / STEP).for_each(|(w, m)| (*s).wrote[w] &= !m);
                }
                link = &raw mut (*s).next;
            }
            false
        }
    }
}

/// `CHECK` 的每块后面多这么一截；还掉的写满 `GONE`。
const PAD: usize = 2 * size_of::<usize>();
const MARK: usize = 0x5eed_ab1e_5eed_ab1e_u64 as usize;
const GONE: u8 = 0xdf;

impl<const CHECK: bool> Heap<CHECK> {
    /// 查出还错了的，放开锁以后叫 `bad` 说一声。堆已经坏了，`bad` 里只能写一句、结束进程，不能要内存。
    pub const fn new(bad: fn(Bad) -> !) -> Self {
        Heap { lock: Lock::NEW, all: UnsafeCell::new(All { segs: null_mut(), slabs: [null_mut(); _], late: [None; _], turn: 0 }), bad }
    }

    fn with<T>(&self, f: impl FnOnce(&mut All) -> T) -> T {
        // SAFETY: 拿着锁，只有这一个在碰它。
        self.lock.hold(|| f(unsafe { &mut *self.all.get() }))
    }

    /// 空着的页还给系统。等程序安静了叫：正忙着时叫，还掉的多半马上又要。
    pub fn rest(&self) {
        // SAFETY: 见 [`All`]。
        while self.with(|all| unsafe { all.rest(page(), clear) }) {}
    }

    /// `f` 会分成两个进程（`fork`）：拿着锁叫它，新的那个里堆是好的，锁也没有留在哪个已经不在的线程手里。`f` 里不能要内存。
    pub fn across<T>(&self, f: impl FnOnce() -> T) -> T {
        self.lock.across(f)
    }

    unsafe fn get(&self, l: Layout) -> *mut u8 {
        // SAFETY: 见 [`All`]。
        match kind(l) {
            Kind::Big => l.size().checked_next_multiple_of(page()).map_or(null_mut(), |len| unsafe { map(len, l.align()) }),
            Kind::Cells(n) => self.with(|all| unsafe { all.cells(n) }),
            Kind::Slab(k) => self.with(|all| unsafe { all.small(k) }),
        }
    }

    unsafe fn put(&self, p: *mut u8, l: Layout) {
        let kind = kind(l);
        // SAFETY: 见 [`All`]；单独映射的是自己要来的一整块。
        let ok = match kind {
            Kind::Big => {
                unsafe { libc::munmap(p.cast(), l.size().next_multiple_of(page())) };
                Ok(())
            }
            _ => self.with(|all| unsafe { all.put(p, kind) }),
        };
        ok.unwrap_or_else(|why| (self.bad)(why))
    }

    /// 从 `a` 原地改成 `b`；改不成的是假，什么都没有动。
    unsafe fn fit(&self, p: *mut u8, a: Layout, b: Layout) -> bool {
        match (kind(a), kind(b)) {
            (Kind::Slab(a), Kind::Slab(b)) => a == b,
            // SAFETY: 见 [`All`]。
            (Kind::Cells(a), Kind::Cells(b)) => self.with(|all| unsafe { all.fit(p, a, b) }).unwrap_or_else(|why| (self.bad)(why)),
            (Kind::Big, Kind::Big) => {
                let (Some(a), Some(b)) = (a.size().checked_next_multiple_of(page()), b.size().checked_next_multiple_of(page())) else { return false };
                // SAFETY: 去掉的是这一块的尾巴；后面正好空着的才接着要，不在后面的马上还掉。
                unsafe {
                    if b < a {
                        libc::munmap(p.add(b).cast(), a - b);
                    } else if b > a {
                        let more = raw(p.wrapping_add(a), b - a, 0);
                        if more != p.wrapping_add(a) {
                            if !more.is_null() {
                                libc::munmap(more.cast(), b - a);
                            }
                            return false;
                        }
                    }
                }
                true
            }
            _ => false,
        }
    }

    /// `CHECK` 的多要一截。
    fn room(l: Layout) -> Layout {
        if CHECK { Layout::from_size_align(l.size() + PAD, l.align()).unwrap_or(l) } else { l }
    }

    /// 在这一块的后面写上它有多大、在哪里。还的时候核对，写过了头的、大小说得不一样的、不是从这里要的，都对不上。
    unsafe fn seal(p: *mut u8, size: usize) {
        // SAFETY: [`Heap::room`] 多要的那一截。
        unsafe { p.add(size).cast::<[usize; 2]>().write_unaligned([size ^ MARK, p as usize ^ MARK]) };
    }

    unsafe fn sealed(p: *mut u8, size: usize) -> Result<(), Bad> {
        // SAFETY: 同上。
        match unsafe { p.add(size).cast::<[usize; 2]>().read_unaligned() } {
            [a, b] if [a, b] == [size ^ MARK, p as usize ^ MARK] => Ok(()),
            [a, b] if [a, b] == [usize::from_ne_bytes([GONE; _]); 2] => Err(TWICE),
            _ => Err(PAST),
        }
    }

    /// `CHECK` 的这样还：写满 [`GONE`]，先不给人用，等后面又还了 [`LATE`] 块再真的还；那时不是原样的，就是还掉以后又写了。
    unsafe fn later(&self, p: *mut u8, l: Layout) -> Result<(), Bad> {
        // SAFETY: 这一块还没有给别人；换出来的那一块也是。
        unsafe {
            Self::sealed(p, l.size())?;
            let l = Self::room(l);
            if matches!(kind(l), Kind::Big) {
                self.put(p, l);
                return Ok(());
            }
            let ours = self.with(|all| {
                let mut s = all.segs;
                while !s.is_null() && s != seat(p).0 {
                    s = (*s).next;
                }
                !s.is_null()
            });
            if !ours {
                return Err(ALIEN);
            }
            p.write_bytes(GONE, l.size());
            let out = self.with(|all| {
                all.turn += 1;
                let at = all.turn % LATE.max(1);
                all.late.get_mut(at).map_or(Some((p, l)), |was| was.replace((p, l)))
            });
            out.map_or(Ok(()), |out| self.free(out))
        }
    }

    unsafe fn free(&self, (p, l): (*mut u8, Layout)) -> Result<(), Bad> {
        // SAFETY: 见 [`Heap::later`]。
        unsafe {
            if core::slice::from_raw_parts(p, l.size()).iter().any(|&b| b != GONE) {
                return Err(AFTER);
            }
            self.put(p, l);
        }
        Ok(())
    }
}

// SAFETY: 每一块都是没有给别人的，够大，照 `l` 对齐；要不到的交回空的，原来的那一块不动。
unsafe impl<const CHECK: bool> GlobalAlloc for Heap<CHECK> {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        unsafe {
            let p = self.get(Self::room(l));
            if CHECK && !p.is_null() {
                Self::seal(p, l.size());
            }
            p
        }
    }

    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        unsafe {
            let p = self.alloc(l);
            // 单独映射的是新的，本来就是零。
            if !p.is_null() && !matches!(kind(Self::room(l)), Kind::Big) {
                p.write_bytes(0, l.size());
            }
            p
        }
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe {
            if CHECK {
                self.later(p, l).unwrap_or_else(|why| (self.bad)(why));
            } else {
                self.put(p, l);
            }
        }
    }

    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        unsafe {
            if CHECK {
                Self::sealed(p, l.size()).unwrap_or_else(|why| (self.bad)(why));
            }
            let to = Layout::from_size_align_unchecked(size, l.align());
            if self.fit(p, Self::room(l), Self::room(to)) {
                if CHECK {
                    Self::seal(p, size);
                }
                return p;
            }
            let new = self.alloc(to);
            if !new.is_null() {
                core::ptr::copy_nonoverlapping(p, new, l.size().min(size));
                self.dealloc(p, l);
            }
            new
        }
    }
}

#[cfg(test)]
#[path = "heap_tests.rs"]
mod tests;
