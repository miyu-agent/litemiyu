use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn bad(why: Bad) -> ! {
    panic!("{why}")
}

/// 一直都在的一份；测试里各用各的。
fn heap<const CHECK: bool>() -> &'static Heap<CHECK> {
    Box::leak(Box::new(Heap::new(bad)))
}

fn of(size: usize, align: usize) -> Layout {
    Layout::from_size_align(size, align).unwrap()
}

/// 随便的数，`seed` 一样的每次一样。
fn dice(seed: u64) -> impl FnMut(usize) -> usize {
    let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    move |n| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % n as u64) as usize
    }
}

fn full(p: *mut u8, n: usize, b: u8) -> bool {
    // SAFETY: 测试里手上的一块，写过了的。
    unsafe { core::slice::from_raw_parts(p, n) }.iter().all(|&g| g == b)
}

/// 从 `p` 起的 `n` 个字节里，占着内存的有几页。
fn there(p: *mut u8, n: usize) -> usize {
    let mut seen = vec![0u8; n.div_ceil(page())];
    // SAFETY: 只问；一页一格。
    assert_eq!(unsafe { libc::mincore(p.cast(), n, seen.as_mut_ptr().cast()) }, 0);
    seen.iter().filter(|&&b| b & 1 != 0).count()
}

impl<const CHECK: bool> Heap<CHECK> {
    /// 先不给人用的几块也真的还掉。
    fn settle(&self) {
        let late = self.with(|all| core::mem::replace(&mut all.late, [None; _]));
        // SAFETY: 都是还过的。
        late.into_iter().flatten().for_each(|one| unsafe { self.free(one) }.unwrap());
    }

    /// 几截、一共用着几格。
    fn size(&self) -> (usize, usize) {
        self.with(|all| {
            let (mut s, mut n, mut used) = (all.segs, 0, 0);
            // SAFETY: 见 [`All`]。
            while let Some(seg) = unsafe { s.as_ref() } {
                (s, n, used) = (seg.next, n + 1, used + CELLS - seg.free);
            }
            (n, used)
        })
    }
}

/// 乱要、乱还、乱改大小，几条线程一起，有时一条要的由另一条还：每一块的内容都是自己写的，互不重叠，对齐的。全还掉以后只剩一截，里面只有头一格。
fn churn<const CHECK: bool>(steps: usize) {
    let h = heap::<CHECK>();
    let shared: std::sync::Mutex<Vec<(usize, Layout, u8)>> = Default::default();
    let go = |seed: u64| {
        let (mut rnd, mut live) = (dice(seed), Vec::<(*mut u8, Layout, u8)>::new());
        for step in 0..steps {
            let grow = live.len() < 40 || step / 5000 % 2 == 0 && live.len() < 3000;
            // SAFETY: 都是从 `h` 要的，各还一次，大小照实说。
            unsafe {
                match rnd(5) {
                    0 | 1 if grow => {
                        let most = [400 << 10, 40 << 10, 40 << 10, 4 << 10, 4 << 10, 600, 600, 600][rnd(8)];
                        let l = of(1 + rnd(most), if rnd(9) == 0 { 1 << rnd(16) } else { 8 });
                        let b = rnd(256) as u8;
                        let p = if rnd(3) == 0 { h.alloc_zeroed(l) } else { h.alloc(l) };
                        assert!(!p.is_null() && p as usize % l.align() == 0);
                        p.write_bytes(b, l.size());
                        live.push((p, l, b));
                    }
                    2 if !live.is_empty() => {
                        let i = rnd(live.len());
                        let (p, l, b) = live[i];
                        let size = 1 + if rnd(3) == 0 { rnd(300 << 10) } else { rnd(l.size() * 2) };
                        let p = h.realloc(p, l, size);
                        assert!(!p.is_null() && p as usize % l.align() == 0 && full(p, size.min(l.size()), b));
                        p.write_bytes(b, size);
                        live[i] = (p, of(size, l.align()), b);
                    }
                    3 if !live.is_empty() => {
                        // 换一块给别的线程，把别的线程给的拿来。
                        let (p, l, b) = live.swap_remove(rnd(live.len()));
                        let mut all = shared.lock().unwrap();
                        all.push((p as usize, l, b));
                        let i = rnd(all.len());
                        let (p, l, b) = all.swap_remove(i);
                        live.push((p as *mut u8, l, b));
                    }
                    _ if !live.is_empty() => {
                        let (p, l, b) = live.swap_remove(rnd(live.len()));
                        assert!(full(p, l.size(), b));
                        h.dealloc(p, l);
                    }
                    _ => {}
                }
            }
            if step % 1000 == 0 {
                h.rest();
            }
        }
        for (p, l, b) in live {
            assert!(full(p, l.size(), b));
            // SAFETY: 同上。
            unsafe { h.dealloc(p, l) };
        }
    };
    std::thread::scope(|s| (1..5).for_each(|n| _ = s.spawn(move || go(n))));
    assert!(shared.into_inner().unwrap().is_empty());
    h.settle();
    h.rest();
    assert_eq!(h.size(), (1, 1));
    h.with(|all| {
        // SAFETY: 见 [`All`]。
        let s = unsafe { &*all.segs };
        assert!(s.wrote[0] == u64::MAX >> (64 - page() / STEP) && s.wrote[1..].iter().all(|&w| w == 0), "{:x?}", s.wrote);
        assert!(all.slabs.iter().all(|s| s.is_null()));
        assert_eq!(there(all.segs.cast(), SEG), 1);
    });
}

#[test]
fn blocks_never_overlap_and_everything_goes_back() {
    churn::<false>(60_000);
    churn::<true>(60_000);
}

/// 说是零的一定是零，那一块以前写过什么都一样；还给过系统的也是。
#[test]
fn what_should_be_zero_is_zero() {
    let (h, mut rnd) = (heap::<false>(), dice(7));
    for round in 0..40 {
        let all: Vec<_> = (0..200).map(|i| of(1 + rnd([500, 9000, 200_000][i % 3]), 8)).collect();
        // SAFETY: 要来的各还一次。
        unsafe {
            let all: Vec<_> = all.into_iter().map(|l| (h.alloc_zeroed(l), l)).collect();
            assert!(all.iter().all(|&(p, l)| full(p, l.size(), 0)), "{round}");
            for (p, l) in all {
                p.write_bytes(0xff, l.size());
                h.dealloc(p, l);
            }
        }
        if round % 3 == 0 {
            h.rest();
        }
    }
}

/// 空出来的页真的还了，旁边还活着的一个字节都没有变；整截空着的整截还，再要又有。页不管多大都对。
#[test]
fn empty_pages_go_back_to_the_system() {
    let h = heap::<false>();
    let l = of(3 << 10, 8);
    // SAFETY: 要来的各还一次。
    unsafe {
        let all: Vec<_> = (0..4000).map(|i| (h.alloc(l), i as u8)).collect();
        all.iter().for_each(|&(p, b)| p.write_bytes(b, l.size()));
        assert_eq!(h.size(), (3, 3 + 12_000));
        // 每 50 块留一块。
        let (stay, go): (Vec<_>, Vec<_>) = all.iter().enumerate().partition(|(i, _)| i % 50 == 0);
        go.iter().for_each(|(_, (p, _))| h.dealloc(*p, l));
        let segs = || h.with(|all| core::iter::successors(all.segs.as_mut(), |s| s.next.as_mut()).map(|s| (&raw mut *s).cast::<u8>()).collect::<Vec<_>>());
        let count = || segs().iter().map(|&s| there(s, SEG)).sum::<usize>();
        let before = count();
        h.rest();
        let most = 3 + stay.len() * 2;
        assert!(before >= (12_000 << 10) / page() && count() <= most, "{before} → {}，至多 {most}", count());
        assert!(stay.iter().all(|(_, (p, b))| full(*p, l.size(), *b)));
        // 马上又要：还过的照样能写。
        let more: Vec<_> = (0..3000).map(|_| h.alloc(l)).collect();
        more.iter().for_each(|p| p.write_bytes(9, l.size()));
        assert!(stay.iter().all(|(_, (p, b))| full(*p, l.size(), *b)) && h.size().0 == 3);
        more.iter().chain(stay.iter().map(|(_, (p, _))| p)).for_each(|p| h.dealloc(*p, l));
        h.rest();
        assert_eq!(h.size(), (1, 1));
        let again: Vec<_> = (0..4000).map(|_| h.alloc(l)).collect();
        again.iter().for_each(|p| p.write_bytes(1, l.size()));
        assert_eq!(h.size().0, 3);
    }
}

/// 一次拿着锁至多还 [`ONCE`] 段；还不成的那几格不再给人，别的照用。每一种大小的页都只还整页空着的。
#[test]
fn pages_that_could_not_go_back_are_not_used_again() {
    static ASKED: AtomicUsize = AtomicUsize::new(0);
    unsafe fn no(_: *mut u8, len: usize) -> bool {
        ASKED.fetch_add(len, Ordering::Relaxed);
        false
    }
    let l = of(CELL, 32);
    for size in [4 << 10, 16 << 10, 64 << 10] {
        let h = heap::<false>();
        // SAFETY: 要来的各还一次；`no` 什么都没有动。
        unsafe {
            let all: Vec<_> = (0..CELLS - 1).map(|_| h.alloc(l)).collect();
            assert_eq!(h.size(), (1, CELLS));
            // 每两页留一格。
            let keep = |p: *mut u8| p as usize % (2 * size) == CELL;
            all.iter().filter(|p| !keep(**p)).for_each(|p| h.dealloc(*p, l));
            ASKED.store(0, Ordering::Relaxed);
            let mut turns = 1;
            while h.with(|all| all.rest(size, no)) {
                turns += 1;
            }
            let half = SEG / size / 2;
            assert_eq!((ASKED.load(Ordering::Relaxed), turns), (half * size, half.div_ceil(ONCE)), "{size}");
            // 再问一次，没有要还的了。
            assert!(!h.with(|all| all.rest(size, no)) && ASKED.load(Ordering::Relaxed) == half * size);
            let (mut got, first) = (0, h.with(|all| all.segs as usize));
            loop {
                let p = h.alloc(l) as usize;
                if p - p % SEG != first {
                    break;
                }
                assert!(p % (2 * size) < size, "还不成的那一页又给了人");
                got += 1;
            }
            assert_eq!(got, half * (size / CELL - 1) - 1);
        }
    }
}

/// 很大的、对齐要求高的；在单独映射的界线两边来回改大小。
#[test]
fn big_and_aligned_blocks_keep_what_is_in_them() {
    fn go<const CHECK: bool>() {
        let h = heap::<CHECK>();
        for shift in 0..22 {
            for size in [1, 100, 5000, BIG - PAD - 1, BIG - PAD, BIG - 1, BIG, 3 << 20] {
                let l = of(size, 1 << shift);
                // SAFETY: 要来的各还一次。
                unsafe {
                    let p = h.alloc(l);
                    assert!(!p.is_null() && p as usize % l.align() == 0, "{l:?}");
                    p.write_bytes(shift as u8, size);
                    let (mut p, mut had) = (p, size);
                    for to in [size * 2, size / 2 + 1, BIG, BIG - 1, 40, 7 << 20, size] {
                        p = h.realloc(p, of(had, 1 << shift), to);
                        assert!(p as usize % l.align() == 0 && full(p, had.min(to), shift as u8), "{l:?} {had} → {to}");
                        p.write_bytes(shift as u8, to);
                        had = to;
                    }
                    h.dealloc(p, l);
                }
            }
        }
        h.settle();
        h.rest();
        assert_eq!(h.size(), (1, 1));
    }
    go::<false>();
    go::<true>();
}

/// 要不到的交回空的，原来的那一块不动，不算还错；以后照样要得到。
#[test]
fn what_cannot_be_had_is_null() {
    fn go<const CHECK: bool>() {
        let h = heap::<CHECK>();
        // SAFETY: 要来的还一次。
        unsafe {
            for size in [isize::MAX as usize - 7, isize::MAX as usize / 2] {
                assert!(h.alloc(of(size, 8)).is_null() && h.alloc_zeroed(of(size, 8)).is_null());
                for had in [40, 5000, 200_000] {
                    let p = h.alloc(of(had, 8));
                    p.write_bytes(5, had);
                    assert!(h.realloc(p, of(had, 8), size).is_null() && full(p, had, 5));
                    h.dealloc(p, of(had, 8));
                }
            }
        }
        // 一截也要不到的时候：在分出来的进程里不许它再多占地址。macOS 上要先说得出占着多少，那里不试。
        #[cfg(not(target_os = "macos"))]
        assert_eq!(end(kid(h, || {
            let none = libc::rlimit { rlim_cur: 1, rlim_max: 1 };
            // SAFETY: 只管这个进程自己；手里的一块还一次。
            unsafe {
                let (small, l) = (of(64, 8), of(2000, 8));
                let p = h.alloc(l);
                libc::setrlimit(libc::RLIMIT_AS, &none);
                let mut n = 0;
                while !h.alloc(l).is_null() {
                    n += 1;
                }
                // 小的那几格里还有空的；再没有了，也是空的。
                while !h.alloc(small).is_null() {}
                let ok = n > 1000 && h.alloc(of(BIG, 8)).is_null() && h.realloc(p, l, 100_000).is_null();
                h.dealloc(p, l);
                h.settle();
                ok && !h.alloc(l).is_null()
            }
        })), 0);
    }
    go::<false>();
    go::<true>();
}

/// 等自己起的这一个，说对了是 0。
fn end(pid: libc::pid_t) -> libc::c_int {
    let mut st = 0;
    // SAFETY: 是自己刚起的，还没有收走。
    unsafe { libc::waitpid(pid, &mut st, 0) };
    st
}

/// `f` 在分出来的进程里走一遍。走不完的由它自己的闹钟结束。
fn kid<const CHECK: bool>(h: &Heap<CHECK>, f: impl FnOnce() -> bool) -> libc::pid_t {
    // SAFETY: 新的进程里只用 `h` 和系统调用，走完就退出。
    unsafe {
        let pid = h.across(|| libc::fork());
        if pid == 0 {
            let mut none = core::mem::zeroed();
            libc::sigemptyset(&mut none);
            libc::pthread_sigmask(libc::SIG_SETMASK, &none, null_mut());
            libc::signal(libc::SIGALRM, libc::SIG_DFL);
            libc::alarm(20);
            libc::_exit(!f() as i32);
        }
        assert!(pid > 0);
        pid
    }
}

/// 别的线程正在要、正在还的时候分成两个进程：新的那个里照样要得到、还得掉，内容是对的；原来的那个接着用。
#[test]
fn a_forked_process_has_a_working_heap() {
    let (h, stop) = (heap::<false>(), AtomicBool::new(false));
    let l = of(3000, 8);
    // SAFETY: 要来的各还一次。
    unsafe {
        let mine = h.alloc(l);
        mine.write_bytes(7, l.size());
        std::thread::scope(|s| {
            for n in 0..4 {
                let stop = &stop;
                s.spawn(move || {
                    let mut rnd = dice(n);
                    while !stop.load(Ordering::Relaxed) {
                        let l = of(1 + rnd(3000), 8);
                        h.dealloc(h.alloc(l), l);
                    }
                });
            }
            let kids: Vec<_> = (0..60)
                .map(|n| {
                    kid(h, move || {
                        let p: [_; 40] = core::array::from_fn(|i| (h.alloc(of(1 + i * 90, 8)), i));
                        p.iter().for_each(|&(p, i)| p.write_bytes(n, 1 + i * 90));
                        let ok = full(mine, l.size(), 7) && p.iter().all(|&(p, i)| full(p, 1 + i * 90, n));
                        p.iter().for_each(|&(p, i)| h.dealloc(p, of(1 + i * 90, 8)));
                        h.dealloc(mine, l);
                        h.rest();
                        ok
                    })
                })
                .collect();
            let ends: Vec<_> = kids.into_iter().map(end).collect();
            stop.store(true, Ordering::Relaxed);
            assert!(ends.iter().all(|&st| st == 0), "{ends:?}");
        });
        assert!(full(mine, l.size(), 7));
    }
}

/// 还错了的、写坏了的说得出是哪一种；说的时候没有拿着锁。
#[test]
fn a_misused_block_is_told() {
    /// `f` 里还错了，说的是什么。
    fn told<const CHECK: bool>(f: impl FnOnce(&Heap<CHECK>)) -> Option<String> {
        let h = heap::<CHECK>();
        let said = std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| f(h))).err().map(|e| *e.downcast::<String>().unwrap());
        // 锁还拿着的，这里会停住。
        h.rest();
        said
    }
    let sizes = [1, 16, 17, 100, 496, 497, 3000, 100_000, 300_000];
    // SAFETY: 就是要还错，看说不说得出；写过头的那几个字节还在同一页上。
    unsafe {
        for l in sizes.map(|n| of(n, 8)) {
            assert_eq!(told::<true>(|h| h.dealloc(h.alloc(l), l)), None, "{l:?}");
            assert_eq!(told::<true>(|h| { let p = h.alloc(l); p.add(l.size()).write(p.add(l.size()).read() ^ 1); h.dealloc(p, l) }).as_deref(), Some(PAST), "{l:?}");
            assert_eq!(told::<true>(|h| { let p = h.alloc(l); h.dealloc(p, of(l.size() + 1, 8)) }).as_deref(), Some(PAST), "{l:?}");
            assert_eq!(told::<true>(|h| { let p = h.alloc(l); p.add(l.size()).write(p.add(l.size()).read() ^ 1); h.realloc(p, l, 9); }).as_deref(), Some(PAST), "{l:?}");
            if l.size() < BIG {
                assert_eq!(told::<true>(|h| { let p = h.alloc(l); h.dealloc(p, l); h.dealloc(p, l) }).as_deref(), Some(TWICE), "{l:?}");
                assert_eq!(told::<true>(|h| { let p = h.alloc(l); h.dealloc(p, l); p.write(1); (0..LATE).for_each(|_| h.dealloc(h.alloc(of(8, 8)), of(8, 8))) }).as_deref(), Some(AFTER), "{l:?}");
                assert_eq!(told::<false>(|h| { let (p, _more) = (h.alloc(l), h.alloc(l)); h.dealloc(p, l); h.dealloc(p, l) }).as_deref(), Some(TWICE), "{l:?}");
                // 只有它一块的，那一格已经空了。
                assert_eq!(told::<false>(|h| { let p = h.alloc(l); h.dealloc(p, l); h.dealloc(p, l) }).as_deref(), Some(TWICE), "{l:?}");
            }
        }
        // 那一页已经还给系统了的也说得出，说完堆还是好的：接着要的两两不重叠。
        for n in [40, 400, 3000] {
            let h = heap::<false>();
            let (keep, p) = (h.alloc(of(47 * CELL, 8)), h.alloc(of(n, 8)));
            h.dealloc(p, of(n, 8));
            h.rest();
            let said = std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| h.dealloc(p, of(n, 8)))).err().map(|e| *e.downcast::<String>().unwrap());
            assert_eq!(said.as_deref(), Some(TWICE), "{n}");
            let mut all: Vec<_> = (0..60).map(|i| of(if i % 2 == 0 { n } else { 900 }, 8)).map(|l| (h.alloc(l) as usize, l)).collect();
            all.sort_by_key(|a| a.0);
            assert!(all.windows(2).all(|w| w[0].0 + w[0].1.size() <= w[1].0), "{n}：{all:?}");
            all.iter().for_each(|&(p, l)| h.dealloc(p as *mut u8, l));
            h.dealloc(keep, of(47 * CELL, 8));
        }
        // 别处的一块，连记号都一样。
        let other = heap::<true>();
        let (p, l) = (other.alloc(of(40, 8)), of(40, 8));
        assert_eq!(told::<true>(|h| h.dealloc(p, l)).as_deref(), Some(ALIEN));
        other.dealloc(p, l);
    }
}
