//! 程序自己映射着的那几段代码（`tools/cold.ld`、`tools/apart.py`）：少用的一段切成一片一片，用过一阵又用不到的（起来时走的、TLS，安静下来以后少用的）放掉。
//! 拿不到程序头、系统不答应的，照原样跑。

use core::ops::Range;
#[cfg(target_os = "macos")]
use super::mac as libc;

#[cfg(target_pointer_width = "32")]
pub use libc::Elf32_Phdr as Phdr;
#[cfg(target_pointer_width = "64")]
pub use libc::Elf64_Phdr as Phdr;

const PIECE: usize = 8 * 1024;

/// 程序头里写的：这一段能执行、能写。`libc` 没有写 Android 的。
#[cfg_attr(target_os = "macos", allow(dead_code))]
const PF_X: u32 = 1;
pub const PF_W: u32 = 2;

/// 标在函数前面：只有起来的时候（和重新读配置、开新会话的时候）走到。它们单独放一段，走完就放掉，见 [`settled`]。起来以后还会走到的写上是哪一组
/// （`#[boot("turn")]`）：同一组的在这一段里挨着放，走到时只载入那几片，有哪几组见 `tools/cold.ld`。
#[doc(hidden)]
#[macro_export]
macro_rules! __boot {
    attr() { $(#[$note:meta])* $vis:vis fn $name:ident $($rest:tt)* } => {
        #[cfg_attr(not(target_os = "macos"), unsafe(link_section = concat!(".text.boot.", stringify!($name))))]
        $(#[$note])*
        $vis fn $name $($rest)*
    };
    attr($part:literal) { $(#[$note:meta])* $vis:vis fn $name:ident $($rest:tt)* } => {
        #[cfg_attr(not(target_os = "macos"), unsafe(link_section = concat!(".text.boot.", $part, ".", stringify!($name))))]
        $(#[$note])*
        $vis fn $name $($rest)*
    };
}
pub use __boot as boot;

/// 标在函数前面：平常的会话走不到。放进少用的一段（`#[cold]`），并且照最省体积的办法编：里面叫的小函数不抄开，一处一份。自己也不抄进叫它的函数里：
/// 抄进去的，cold.ld 照名字认不出来，就不能和一起用到的挨着放。只有几行、本来就该抄进去的，和标不了宏的闭包，写 `#[cold]`。
#[doc(hidden)]
#[macro_export]
macro_rules! __lean {
    attr() { $($item:tt)* } => {
        #[cold]
        #[optimize(size)]
        #[inline(never)]
        $($item)*
    };
}
pub use __lean as lean;

/// 标在一个静态的量前面：放在哪一段，写的是 ELF 的名字。macOS 的段名是另一种写法，那里还没有分段；起来时要叫的一定要放对。
#[doc(hidden)]
#[macro_export]
macro_rules! __section {
    attr(".init_array") { $($item:tt)* } => {
        #[cfg_attr(target_os = "macos", unsafe(link_section = "__DATA,__mod_init_func"))]
        #[cfg_attr(not(target_os = "macos"), unsafe(link_section = ".init_array"))]
        $($item)*
    };
    attr($name:literal) { $($item:tt)* } => {
        #[cfg_attr(not(target_os = "macos"), unsafe(link_section = $name))]
        $($item)*
    };
}
pub use __section as section;

/// 平常也走的函数里，少见的分支才用到的一段字，不和常用的只读数据放在一起：`"cold"` 跟着少用的代码，`"boot"` 跟着起来时走的代码。
/// 用它的函数本来就标着 `#[cold]`、[`boot`] 的不用写：链接时自己会分开（`tools/apart.py`）。反过来，只有这样的函数写着它、平常却要读的，写
/// `"usual"`，留在常用的只读数据里。
#[doc(hidden)]
#[macro_export]
macro_rules! __apart {
    ($text:expr) => { $text };
    ("usual", $text:expr) => { $crate::__apart!(@ ".rodata", $text) };
    ($part:literal, $text:expr) => { $crate::__apart!(@ concat!(".rodata.", $part), $text) };
    (@ $section:expr, $text:expr) => {{
        const TEXT: &str = $text;
        #[cfg_attr(not(target_os = "macos"), unsafe(link_section = $section))]
        static BYTES: [u8; TEXT.len()] = *TEXT.as_bytes().first_chunk().unwrap();
        // SAFETY: 就是上面那段字的字节。
        unsafe { core::str::from_utf8_unchecked(&BYTES) }
    }};
}
pub use __apart as apart;

/// 一页多大。`madvise` 的地址不照它对齐，内核不收，那一处就白做了。别的 CPU 要问内核：aarch64 有 4、16、64 kB 三种，龙芯多半是 16 kB；
/// x86-64 的 Android 模拟器也有 16 kB 的。
#[inline(always)]
pub fn page() -> usize {
    // SAFETY: 只是查内核交来的一个数。万一没有，当作 4 kB：对不齐的内核不收，不会放错地方。
    if cfg!(all(target_arch = "x86_64", not(target_os = "android"))) { 4096 } else { unsafe { libc::getauxval(libc::AT_PAGESZ) as usize }.max(4096) }
}

/// 程序映射在哪里，和它的程序头表。
#[inline(always)]
pub fn heads() -> (usize, &'static [Phdr]) {
    // SAFETY: 程序头表是内核交来的，一直都在。
    let (at, all) = unsafe {
        let (at, n) = (libc::getauxval(libc::AT_PHDR) as usize, libc::getauxval(libc::AT_PHNUM) as usize);
        (at, if at == 0 { &[] } else { core::slice::from_raw_parts(at as *const Phdr, n) })
    };
    // ELF 头在头一页的开头，程序头紧跟着它，离开头不到 4 kB：和一页多大没有关系。
    (at & !4095, all)
}

/// `f` 所在的那一段代码从哪到哪。和平常的代码（这个函数）在一段里的不算：没有分段编的。
fn part(f: usize) -> Option<Range<usize>> {
    let (base, all) = heads();
    all.iter().filter(|p| p.p_type == libc::PT_LOAD).find_map(|p| {
        let from = base + p.p_vaddr as usize;
        let here = from..from + p.p_memsz as usize;
        (here.contains(&f) && !here.contains(&(part as fn(usize) -> _ as usize))).then_some(here)
    })
}

/// 程序自己的代码里的一个地址，离程序的开头多远；别处的没有。不分配内存，信号处理函数里也能用。
#[cfg(target_os = "macos")]
#[lean]
pub fn offset(a: usize) -> Option<usize> {
    // 链接器给的：程序的开头，代码从哪到哪。
    unsafe extern "C" {
        #[link_name = "\x01segment$start$__TEXT"]
        static HEAD: u8;
        #[link_name = "\x01section$start$__TEXT$__text"]
        static FROM: u8;
        #[link_name = "\x01section$end$__TEXT$__text"]
        static TO: u8;
    }
    (&raw const FROM as usize..&raw const TO as usize).contains(&a).then(|| a - &raw const HEAD as usize)
}

/// 程序自己的代码里的一个地址，离程序的开头多远；别处的没有。不分配内存，信号处理函数里也能用。
#[cfg(not(target_os = "macos"))]
#[lean]
pub fn offset(a: usize) -> Option<usize> {
    let (base, all) = heads();
    let far = a.checked_sub(base)?;
    let code = |p: &&Phdr| p.p_type == libc::PT_LOAD && p.p_flags & PF_X != 0;
    all.iter().filter(code).any(|p| (far as u64).checked_sub(p.p_vaddr as u64).is_some_and(|n| n < p.p_memsz as u64)).then_some(far)
}

/// 内核给程序文件缺页时把对齐的 64 kB 一起映射进来，但不越过一段映射的边界：切开以后，碰到一个少用的函数至多带进一片。
/// 办法：隔一片打一个不影响运行的标记，相邻两片标记不同，内核就分开记。
#[boot]
pub fn seldom() {
    // 随便一个少用的函数：认出是哪一段。
    cut(super::sys::lend as fn(&_, &_, &_) -> _ as usize);
    // 起来时的那一段也切：起来以后还会走到几个，每个回合以前又要读一遍技能（`tools/cold.ld`），不切的话，走到一个就带回 64 kB。
    cut(seldom as fn() as usize);
}

/// 切开 `f` 所在的那一段；切过的再切一遍没有影响。
#[inline(never)]
pub fn cut(f: usize) {
    let Some(part) = part(f) else { return };
    for (at, len) in marked(part, page()) {
        // SAFETY: `MADV_DONTDUMP` 只是转储内存时不写这一片（程序文件的页本来就不写），内容和权限都不变。
        unsafe { libc::madvise(at as *mut _, len, libc::MADV_DONTDUMP) };
    }
}

/// 打标记的是哪几片：开头、多长。从这一段的开头数，不照绝对地址对齐：载入的地址每次不一样，挨着放的一组要几片却应当是一样的。页比一片大的，一页是一片。
#[inline(always)]
fn marked(part: Range<usize>, page: usize) -> impl Iterator<Item = (usize, usize)> {
    let (piece, end) = (PIECE.max(page), part.end);
    ((part.start & !(page - 1)) + piece..end).step_by(2 * piece).map(move |a| (a, piece.min(end - a)))
}

/// 栈上可以还的一截（[`SPENT`] 那么长）从哪里起，`mark` 是正在用的最里面的一个变量。它所在的那一页不动，再往下留一页：编译器可能用着这个函数的栈下面一小截。
#[inline(always)]
fn spent(mark: usize, page: usize) -> usize {
    (mark & !(page - 1)) - page - SPENT
}
const SPENT: usize = 128 * 1024;

/// 起来的事做完了：标着 [`boot`] 的那一段不再占着。放掉的是程序文件的页，不是真省下了内存：页缓存里还在，再走到时内核接着映射进来。
pub fn settled() {
    shed(seldom as fn() as usize);
}

/// 同 [`settled`]，给别的线程：起来以后又走到了标着 [`boot`] 的，走完马上放掉。不动栈。主线程正好也在走的，接着走就载入回来。
#[inline(never)]
pub fn left() {
    let _ = empty(seldom as fn() as usize);
}

/// 安静下来了，少用的那一段放掉。它和 [`shed`] 要在平常的一段里：在少用的那段里放，返回时又带回一片。同样只有主线程叫它。
pub fn rest() {
    shed(super::sys::lend as fn(&_, &_, &_) -> _ as usize); // 同 [`seldom`]，随便一个少用的函数
}

/// 给大半时间只是等着的小程序：每一段代码都切开，平常的也切，之后 [`doze`] 才放得掉。和界面不一样，它醒来多缺几次页没有人看得出。
#[boot]
pub fn thin() {
    let (base, all) = heads();
    for p in all.iter().filter(|p| p.p_type == libc::PT_LOAD && p.p_flags & PF_X != 0) {
        let from = base + p.p_vaddr as usize;
        for (at, len) in marked(from..from + p.p_memsz as usize, page()) {
            // SAFETY: 同 [`cut`]。
            unsafe { libc::madvise(at as *mut _, len, libc::MADV_DONTDUMP) };
        }
    }
}

/// 安静下来了：代码和常量都还给系统，只剩接着走的几片；栈上空着的一截也还。同 [`rest`]，只有主线程叫它。
#[inline(never)]
pub fn doze() {
    rest();
    let (base, all) = heads();
    let page = page();
    for p in all.iter().filter(|p| p.p_type == libc::PT_LOAD && p.p_flags & PF_W == 0) {
        let from = base + p.p_vaddr as usize;
        let at = from & !(page - 1);
        // SAFETY: 放掉的是没有改过的文件页，再用到时内核照文件读回来。
        unsafe { libc::madvise(at as *mut _, from + p.p_memsz as usize - at, libc::MADV_DONTNEED) };
    }
}

/// `f` 所在的那一段代码眼下用不到了，和栈上用过、现在空着的一截一起还给系统。只有主线程叫它：别的线程的栈小，再往下可能是别人的。
#[inline(never)]
pub fn shed(f: usize) {
    // 没有分段编的程序（用这个库的别的程序）什么都不放：在哪个线程里、它的栈有多大都不知道，下面那一截可能是别人的内存。
    if empty(f).is_none() {
        return;
    }
    let mark = 0u8;
    let from = spent(&raw const mark as usize, page());
    // SAFETY: 这一截在栈顶以下，没有活着的东西，再用到时是新的零页；没映射到的内核跳过。
    unsafe { libc::madvise(from as *mut _, SPENT, libc::MADV_DONTNEED) };
}

/// `f` 所在的那一段代码还给系统。没有分段编的是 `None`。
#[inline(always)]
fn empty(f: usize) -> Option<()> {
    let part = part(f)?;
    let from = part.start & !(page() - 1);
    // SAFETY: 放掉的是没有改过的文件页，再用到时内核照文件读回来。
    unsafe { libc::madvise(from as *mut _, part.end - from, libc::MADV_DONTNEED) };
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGES: [usize; 3] = [4096, 16 << 10, 64 << 10];

    /// 标记隔一片打一个，从头打到尾，每一片都从一页的开头起。
    #[test]
    fn every_other_piece_is_marked_whatever_the_page_is() {
        for page in PAGES {
            let part = 0x7f00_0001_0f40..0x7f00_0008_12cf;
            let (got, piece): (Vec<_>, _) = (marked(part.clone(), page).collect(), page.max(8 << 10));
            assert_eq!(got[0].0, (part.start & !(page - 1)) + piece, "头一片不打：{page}");
            assert!(got.iter().all(|&(at, len)| at % page == 0 && at + len <= part.end && len <= piece), "{page}：{got:x?}");
            assert!(got.windows(2).all(|w| w[1].0 - (w[0].0 + w[0].1) == piece), "{page}：{got:x?}");
            assert!(got.last().is_some_and(|&(at, len)| part.end - (at + len) <= piece), "{page}：{got:x?}");
            assert_eq!(marked(part.start..part.start + 9, page).count(), 0, "不到一片的");
        }
    }

    /// 还给系统的那一截对齐到页，离正在用的至少一页。
    #[test]
    fn the_stack_in_use_is_never_given_back() {
        for page in PAGES {
            for mark in [0, 1, 7, page / 2, page - 1].map(|n| 0x7ffc_1234_0000 + n) {
                let used = spent(mark, page);
                assert!(used % page == 0 && (page..2 * page).contains(&(mark - (used + SPENT))), "{page}：{mark:x} {used:x}");
            }
        }
    }

    /// macOS 上一样都不放掉（没有 [`marked`] 的那几段），不用试。
    /// 这台机器上算出来的地址，内核真的收：页大小算错的话全部被退回，程序照常，只是一直多占。
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_kernel_takes_every_address_that_is_worked_out_here() {
        const LEN: usize = 1 << 20;
        // SAFETY: 都落在刚映射来的一整块里，没有别人用它。
        unsafe {
            let all = libc::mmap(core::ptr::null_mut(), LEN, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) as usize;
            assert!(marked(all + 0xf40..all + LEN, page()).all(|(at, len)| libc::madvise(at as *mut _, len, libc::MADV_DONTDUMP) == 0));
            (all as *mut u8).write_bytes(7, LEN);
            let used = spent(all + LEN - 9, page());
            assert_eq!(libc::madvise(used as *mut _, SPENT, libc::MADV_DONTNEED), 0);
            assert!(core::slice::from_raw_parts(all as *const u8, LEN).iter().enumerate().all(|(i, &b)| b == if (used..used + SPENT).contains(&(all + i)) { 0 } else { 7 }));
            libc::munmap(all as *mut _, LEN);
        }
    }

    /// 别的程序在自己的线程里用这个库，栈可能很小，紧挨着它下面的是别人的内存：放掉用过的栈，不能把那里也清空。
    #[test]
    fn what_lies_under_a_small_stack_is_left_alone() {
        const UNDER: usize = 256 * 1024;
        const STACK: usize = 64 * 1024;
        extern "C" fn run(_: *mut libc::c_void) -> *mut libc::c_void {
            settled();
            rest();
            core::ptr::null_mut()
        }
        // SAFETY: 一整块刚映射来的内存，上面一截给线程当栈，等它退了才读下面的。
        unsafe {
            let all = libc::mmap(core::ptr::null_mut(), UNDER + STACK, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0).cast::<u8>();
            all.write_bytes(7, UNDER);
            let (mut attr, mut id) = (core::mem::zeroed(), core::mem::zeroed());
            libc::pthread_attr_init(&mut attr);
            assert_eq!(libc::pthread_attr_setstack(&mut attr, all.add(UNDER).cast(), STACK), 0);
            assert_eq!(libc::pthread_create(&mut id, &attr, run, core::ptr::null_mut()), 0);
            assert_eq!(libc::pthread_join(id, core::ptr::null_mut()), 0);
            assert!(core::slice::from_raw_parts(all, UNDER).iter().all(|&b| b == 7));
        }
    }
}
