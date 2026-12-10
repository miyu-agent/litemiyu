//! Linux、Android 上把自己代码段和纯只读段（`rodata`）的映射切成小段（VS-1，2026-12-07 帮手一百五十六；只读段 2026-12-09
//! 跟着合进来）。
//!
//! **为什么。** 内核给程序文件缺页时不只映射碰到的那一页：平常连同周围 64 kB 一起映射（fault-around，`mm/memory.c` 的
//! `do_fault_around`）；页缓存里这份文件是大页块时（顺着整份读过一遍文件就会有），7.x 的内核把整块映射进来
//! （`mm/filemap.c` 的 `filemap_map_folio_range`「Map the large folio fully where possible」），256 kB 到 1 MB。两样都出不了
//! 当前这一段映射（VMA）：前者把范围夹在 `vma_pages` 以内，后者要求整块「doesn't cross VMA boundary」。所以把代码段切成每段
//! [`SEGMENT`] 的小段，碰到一处最多带进那一段。纯只读的装载段（`PF_R`，不带执行和写）也一样：里面是字符串、表条目这些冷多
//! 热少的字，两种预读照样把整块 `rodata` 带进常驻集；它切得比代码段更细（每段 [`RO_SEGMENT`]），碰到一处带进的邻居少一半，
//! 代价是这一段多一倍的 VMA（量法和取舍同 VS-1）。
//!
//! **怎么切。** 一段 `PT_LOAD` 里相邻两片的 `vm_flags` 不同，内核就不把它们并成一段（`mm/vma.c` 的 `is_mergeable_vma`，只忽略
//! `VMA_STICKY_FLAGS`）。隔一片打一次 `MADV_DONTDUMP`：它只让 core dump 不写这一片，代码本来就在程序文件里，默认的
//! `coredump_filter` 也不写文件映射的私有页（`fs/coredump.c` 的 `vma_dump_size`）；不影响缺页、预读、`fork`（子进程照样
//! 带着这些段，`exec` 以后重新来过）。不用 `MADV_RANDOM`（老内核上关掉预读，冷着起时多读盘）、`MADV_DONTFORK`、
//! `MADV_WIPEONFORK`（子进程会缺代码）。
//!
//! **范围从哪儿来。** `getauxval` 交的程序头（`AT_PHDR`、`AT_PHNUM`），找带执行权限的 `PT_LOAD`（按 [`SEGMENT`] 切）和纯只读的
//! （`PF_R`，没有写、执行，按 [`RO_SEGMENT`] 切）；装载的偏移照 `PT_PHDR` 算，没有 `PT_PHDR` 的照 ELF 头算（`load_bias`）。
//! 有没有纯只读的装载段看链接器：lld 总把 `rodata` 单放一段；GNU ld 在 x86_64 上默认 `-z separate-code`，也单放；在 aarch64 等
//! 别的架构上默认 `-z noseparate-code`，`rodata`、`eh_frame` 和代码同在一段可执行的装载段里（CI-2，2026-12-10：GitHub 原生
//! arm64 机器上照 musl 目标编的就是这样），整段照 [`SEGMENT`] 切，没有另一段可切。
//! 不分配、不读文件。任何一步拿不到、`madvise` 报错
//! （比如映射段数到了 `vm.max_map_count`），就把整段的
//! `MADV_DONTDUMP` 撤掉（内核把撤掉以后一样的相邻段重新并起来），照原样跑，什么都不印。

use std::ffi::c_void;

/// 代码段每段多大（字节）。段越小常驻越少，内核为每一段多记一笔（`vm_area_struct` 和树的结点），缺页次数也多。
/// 系统的页比这个大时（有的 Android 是 16 kB 的页）照页的大小切。
pub const SEGMENT: usize = 16 * 1024;
/// 纯只读装载段（`PF_R`）每段多大（字节）。比代码段细一半：里面的字符串、表条目冷得多，碰到一处带进的邻居也少一半。
pub const RO_SEGMENT: usize = 8 * 1024;

const PT_LOAD: u32 = 1;
const PT_PHDR: u32 = 6;
const PF_X: u32 = 1;
const PF_W: u32 = 2;

#[cfg(target_pointer_width = "64")]
type Phdr = libc::Elf64_Phdr;
#[cfg(target_pointer_width = "32")]
type Phdr = libc::Elf32_Phdr;

/// 把自己的代码段（每段 [`SEGMENT`]）和纯只读段（每段 [`RO_SEGMENT`]）切成小段。要在别的线程起来以前调（`lm2` 的 `main`
/// 开头）。交回切成了几段；没切（拿不到范围、`madvise` 报错撤回了）交回 `None`。
pub fn split_code() -> Option<usize> {
    let page = aux(libc::AT_PAGESZ);
    if page == 0 || !page.is_power_of_two() {
        return None;
    }
    let table = phdrs()?;
    let bias = load_bias(table, page)?;
    let mut total = 0usize;
    for p in table.iter().filter(|p| p.p_type == PT_LOAD) {
        let step = if p.p_flags & PF_X != 0 {
            SEGMENT
        } else if p.p_flags & (PF_W | PF_X) == 0 {
            RO_SEGMENT
        } else {
            continue;
        };
        let Some((start, end)) = load_range(p, bias, page) else {
            continue;
        };
        if let Some(pieces) = split_range(start, end, step.div_ceil(page) * page) {
            total += pieces;
        }
    }
    (total > 0).then_some(total)
}

/// ELF 头开头到程序头项数为止的那一截（`Elf32_Ehdr`、`Elf64_Ehdr` 的前几项：地址、偏移在 32 位上是 4 字节、64 位上是 8 字节，
/// 同 `usize`）。libc 在 Android 上没有 `Elf*_Ehdr`，这里自己写；用不到的几项名字前面带 `_`。
#[repr(C)]
struct EhdrHead {
    e_ident: [u8; 16],
    _e_type: u16,
    _e_machine: u16,
    _e_version: u32,
    _e_entry: usize,
    e_phoff: usize,
    _e_shoff: usize,
    _e_flags: u32,
    _e_ehsize: u16,
    e_phentsize: u16,
    e_phnum: u16,
}

/// 装载的偏移：程序在内存里的地址减去文件里写的虚拟地址。有 `PT_PHDR` 的照它算。没有的照 ELF 头算：GNU ld 只给带解释器的程序写
/// `PT_PHDR`，它链的静态位置无关程序（`cargo build --target x86_64-unknown-linux-musl` 平常就是这样链的；发版排函数用 lld，有
/// `PT_PHDR`）没有，原来这里就整个不切了（CI-1，2026-12-10：GitHub 上 musl 的测试红在这里）。程序头表在文件开头那一段装载段
/// （`p_offset` 是 0）里、紧跟着 ELF 头，ELF 头在那一段映射的第一页开头；这一页就是程序头表所在的那一页（程序头的偏移不到一页），
/// 核对那里是 ELF 头、写的程序头偏移和项数正好对得上才用。
fn load_bias(table: &[Phdr], page: usize) -> Option<usize> {
    let at = table.as_ptr() as usize;
    if let Some(phdr) = table.iter().find(|p| p.p_type == PT_PHDR) {
        return Some(at.wrapping_sub(usize::try_from(phdr.p_vaddr).ok()?));
    }
    let first = table
        .iter()
        .find(|p| p.p_type == PT_LOAD && p.p_offset == 0)?;
    let header = at & !(page - 1);
    if std::mem::size_of::<EhdrHead>() > page {
        return None;
    }
    #[allow(unsafe_code, reason = "读程序头表所在那一页开头的 ELF 头，见下一行")]
    // SAFETY: `header` 是程序头表（`AT_PHDR`，内核交来的、上面 `phdrs` 当切片读着的那张表）所在那一页的开头：映射以页为单位、
    // 同一页的权限一样，这张表读得到，这一页从头到尾都读得到；`EhdrHead` 只有几十个字节、不超过一页（上面核对过），页的开头
    // 对齐到页，满足它的对齐。里面全是整数和字节，任何内容都是合法的值；读到的不是 ELF 头的，下面核对时不用。
    let head = unsafe { std::ptr::read(header as *const EhdrHead) };
    let ours = head.e_ident[..4] == *b"\x7fELF"
        && head.e_phoff == at - header
        && usize::from(head.e_phnum) == table.len()
        && usize::from(head.e_phentsize) == std::mem::size_of::<Phdr>();
    if !ours {
        return None;
    }
    let vaddr = usize::try_from(first.p_vaddr).ok()? & !(page - 1);
    Some(header.wrapping_sub(vaddr))
}

fn split_range(start: usize, end: usize, seg: usize) -> Option<usize> {
    // 段的边界照虚拟地址对齐到段长（fault-around 的窗口也照虚拟地址对齐，`do_fault_around` 的 `ALIGN_DOWN`）：一段落在一个
    // 64 kB 的窗口里，切过的常驻不会比不切的多。开头那一段到第一个对齐的边界为止。
    let Some(mut at) = (start + 1).checked_next_multiple_of(seg) else {
        return Some(1);
    };
    let mut pieces = 1;
    while at < end {
        let len = seg.min(end - at);
        if !advise(at, len, libc::MADV_DONTDUMP) {
            // 撤回：整段的 DONTDUMP 去掉，内核把一样的相邻段并回去。
            advise(start, end - start, libc::MADV_DODUMP);
            return None;
        }
        pieces += 1;
        at += len;
        if at < end {
            pieces += 1;
            at += seg.min(end - at);
        }
    }
    Some(pieces)
}

fn aux(kind: libc::c_ulong) -> usize {
    #[allow(unsafe_code, reason = "调 libc 的 getauxval，见下一行")]
    // SAFETY: `getauxval` 只读内核交给进程的辅助向量，没有的项交回 0；musl、glibc、bionic 都有（bionic 从 API 18 起）。
    let v = unsafe { libc::getauxval(kind) };
    usize::try_from(v).unwrap_or(0)
}

fn phdrs() -> Option<&'static [Phdr]> {
    let at = aux(libc::AT_PHDR);
    let n = aux(libc::AT_PHNUM);
    if at == 0 || n == 0 || !at.is_multiple_of(std::mem::align_of::<Phdr>()) {
        return None;
    }
    #[allow(unsafe_code, reason = "把内核交来的程序头当成切片读，见下一行")]
    // SAFETY: `AT_PHDR` 是内核装载程序时交来的程序头表在内存里的地址（`fs/binfmt_elf.c` 的 `create_elf_tables`），`AT_PHNUM`
    // 是表里的项数；这张表在程序的只读段里，进程活着就一直映射着、没人改；上面核对过非空、对齐。
    Some(unsafe { std::slice::from_raw_parts(at as *const Phdr, n) })
}

/// 一段 `PT_LOAD` 在内存里的范围，对齐到页（起点向下、终点向上：内核映射时也是这样取整的）。
fn load_range(p: &Phdr, bias: usize, page: usize) -> Option<(usize, usize)> {
    let lo = bias.wrapping_add(usize::try_from(p.p_vaddr).ok()?);
    let hi = lo.checked_add(usize::try_from(p.p_memsz).ok()?)?;
    let start = lo & !(page - 1);
    let end = hi.checked_add(page - 1)? & !(page - 1);
    (end > start).then_some((start, end))
}

fn advise(at: usize, len: usize, how: libc::c_int) -> bool {
    #[allow(unsafe_code, reason = "调 libc 的 madvise，见下一行")]
    // SAFETY: 范围是自己代码段的映射（对齐到页）；`MADV_DONTDUMP`、`MADV_DODUMP` 只改这段映射在 core dump 时写不写，
    // 不动内容、权限，不让任何页失效。
    let r = unsafe { libc::madvise(at as *mut c_void, len, how) };
    r == 0
}

#[cfg(test)]
mod tests {
    use super::{PF_W, PF_X, PT_LOAD, RO_SEGMENT, SEGMENT};

    /// 真切一遍这个测试程序自己的代码段和只读段，再照程序头逐段核对 `/proc/self/maps`：每一段该切的装载段（带执行权限的照
    /// [`SEGMENT`]、纯只读的照 [`RO_SEGMENT`]）在 maps 里至少有它该切成的那么多段，各段该切成的加起来就是交回的段数。
    /// 有没有纯只读的那一段看链接器（见本文件开头）：aarch64 上 GNU ld 链的没有，`rodata` 在可执行的那一段里一起切。
    #[test]
    fn splits_own_code() {
        let pieces = super::split_code().expect("切得成");
        assert!(pieces > 1, "代码段比一段长，至少切成两段：{pieces}");
        let page = super::aux(libc::AT_PAGESZ);
        let table = super::phdrs().expect("读得到程序头");
        let exe = std::fs::read_link("/proc/self/exe").expect("读得到 /proc/self/exe");
        let exe = exe.to_string_lossy().into_owned();
        let maps = std::fs::read_to_string("/proc/self/maps").expect("读得到 /proc/self/maps");
        // 映射这个程序文件的每一段：起、止、权限、文件里的偏移。
        let mine: Vec<(usize, usize, &str, usize)> = maps
            .lines()
            .filter(|l| l.ends_with(exe.as_str()))
            .map(|l| {
                let mut f = l.split_whitespace();
                let (lo, hi) = f
                    .next()
                    .and_then(|r| r.split_once('-'))
                    .expect("maps 的地址");
                let perms = f.next().expect("maps 的权限");
                let off = f.next().expect("maps 的偏移");
                let hex = |x: &str| usize::from_str_radix(x, 16).expect("十六进制");
                (hex(lo), hex(hi), perms, hex(off))
            })
            .collect();
        // 装载的偏移不借 `load_bias` 算：maps 里文件偏移是 0 的那一段就是文件开头那一段装载段映射的地方。
        let first = table
            .iter()
            .find(|p| p.p_type == PT_LOAD && p.p_offset == 0)
            .expect("有一段从文件开头装载");
        let head = mine
            .iter()
            .find(|m| m.3 == 0)
            .expect("maps 里有程序文件开头那一段")
            .0;
        let bias = head.wrapping_sub(usize::try_from(first.p_vaddr).expect("地址") & !(page - 1));
        let mut want_total = 0usize;
        let mut code_split = false;
        let mut ro_loads = 0usize;
        for p in table.iter().filter(|p| p.p_type == PT_LOAD) {
            let code = p.p_flags & PF_X != 0;
            let step = if code {
                SEGMENT
            } else if p.p_flags & PF_W == 0 {
                ro_loads += 1;
                RO_SEGMENT
            } else {
                continue;
            };
            let step = step.div_ceil(page) * page;
            let lo = bias.wrapping_add(usize::try_from(p.p_vaddr).expect("地址"));
            let start = lo & !(page - 1);
            let end = (lo + usize::try_from(p.p_memsz).expect("大小")).next_multiple_of(page);
            // 边界照虚拟地址对齐到段长：起止之间有几个边界，就切成几段加一。
            let want = 1 + (end - 1) / step - start / step;
            let got = mine
                .iter()
                .filter(|m| m.0 >= start && m.1 <= end)
                .filter(|m| {
                    if code {
                        m.2.contains('x')
                    } else {
                        m.2.contains('r') && !m.2.contains('w') && !m.2.contains('x')
                    }
                })
                .count();
            assert!(
                got >= want,
                "{start:#x}-{end:#x}（{}）该切成 {want} 段，maps 里只有 {got} 段",
                if code { "代码" } else { "只读" }
            );
            code_split |= code && want > 1;
            want_total += want;
        }
        assert!(code_split, "代码段比一段长，maps 里该切成至少两段");
        assert_eq!(
            pieces, want_total,
            "交回的段数和照程序头算的对不上（纯只读的装载段 {ro_loads} 段）"
        );
        // x86_64 上 GNU ld（默认 `-z separate-code`）、lld 都把 `rodata` 单放一段纯只读的装载段，这里一定核对到了它。
        #[cfg(target_arch = "x86_64")]
        assert!(ro_loads > 0, "x86_64 上该有一段纯只读的装载段");
    }
}
