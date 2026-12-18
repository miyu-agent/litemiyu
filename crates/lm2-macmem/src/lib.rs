//! 现在也放 Linux、Android 上启动时切代码段和只读段的映射（`split_code`，VS-1，见下面最后一段）。
//!
//! macOS 上把放掉的堆还给系统（照 litemiyu 的 `lm-heap` 在 macOS 上的那一部分搬来，LM-46；2026-11-27 帮手四十八）。
//!
//! **为什么非用 `unsafe` 不可。** macOS 的分配器把放掉的块留在手里等着复用，照旧算在进程的 `phys_footprint`（活动监视器「内存」
//! 那一列）里：32 KiB 以上、几兆以下的块在「中等块」区，放掉以后只标成可以回收；小块区空出来的页也要内存紧了才还。2026-11-27
//! 在一台 M1 上量的：新主干拟真剧本 40 轮以后 `phys_footprint` 14 MB，默认的分配区里活着的只有 621 kB，放掉了还脏着的 11.8 MB
//! （`MALLOC_MEDIUM (empty)` 一区 7.9 MB），80 轮 15 MB；旧版有这两样，9 MB。要还，只有两条路：自己当全局分配器、大块直接
//! `mmap`/`munmap`（[`Direct`]），和调 libSystem 的 `malloc_zone_pressure_relief`（[`trim`]）。全局分配器的接口
//! （`GlobalAlloc`）本身是 `unsafe` 的，那两个系统调用和 `malloc_zone_pressure_relief` 也只能经 FFI 调，标准库、rustix 都没有
//! 安全的包装（rustix 的 `mmap_anonymous` 也是 `unsafe fn`）。环境变量 `MallocMediumZone=0` 同样有效，但要在程序起来以前设，
//! 程序自己设不了。
//!
//! Linux 的 musl 分配器放掉就还。
//!
//! macOS 上另有两件（MC-4，2026-12-08 帮手一百六十三）：读钥匙串用到时才 `dlopen` Security、CoreFoundation（[`trusted_roots`]，
//! 程序不再在链接时链这两个框架）；长时间开着的入口起来时让系统的分配器省着用内存（[`thrifty`]，要在进程起来以前设环境变量，
//! 只能换上设好的环境再 `exec` 自己一次）。都要调 libSystem，也只能经 FFI。
//!
//! Linux、Android 上另有一件同样非用 `unsafe` 不可的事放在这里（`split_code`，VS-1）：启动时把自己代码段和只读段的映射切成小段，
//! 要 `getauxval` 读程序头、`madvise` 改映射的标记，标准库没有，rustix 的 `madvise` 也是 `unsafe fn`。别的系统上这个 crate 是空的。
//!
//! Android 上另有一件（`purge`，AD-96）：手机应用取完一段历史、载入完会话以后把分配器手里空着的还给系统，要经 `dlsym` 找 bionic
//! 的 `mallopt` 来调，也只能经 FFI。

#[cfg(any(target_os = "linux", target_os = "android"))]
mod split;
// Android 上取完历史、载入完会话以后把分配器手里空着的还给系统（AD-96，`src/purge.rs`）。
#[cfg(target_os = "android")]
mod purge;
#[cfg(target_os = "android")]
pub use purge::purge;
#[cfg(any(target_os = "linux", target_os = "android"))]
pub use split::{SEGMENT, split_code};

#[cfg(target_os = "macos")]
mod direct;
#[cfg(target_os = "macos")]
pub use direct::{DIRECT_FROM, Direct};

#[cfg(target_os = "macos")]
mod keychain;
#[cfg(target_os = "macos")]
pub use keychain::trusted_roots;

#[cfg(target_os = "macos")]
mod thrifty;
#[cfg(target_os = "macos")]
pub use thrifty::{THRIFTY, thrifty};

/// 把分配器手里空着的还给系统：调 `malloc_zone_pressure_relief`（内存紧了时系统替每个进程调的那一步，只还空着的，已经分出去的
/// 不动）。交回还了没有。在一轮结束的时候调（`lm2-ui` 的 `relay.rs`），不起定时器：闲着时什么都不做。
#[cfg(target_os = "macos")]
pub fn trim() -> bool {
    // 声明 libSystem 的一个函数（`malloc/malloc.h`，10.7 起）：`zone` 是空指针时每个分配区都还，`goal` 是 0 时能还多少还多少，
    // 交回还了多少字节。
    #[allow(unsafe_code, reason = "声明 libSystem 的 malloc_zone_pressure_relief")]
    // SAFETY: 只是声明，签名照 `malloc/malloc.h`：`size_t malloc_zone_pressure_relief(malloc_zone_t *zone, size_t goal)`。
    unsafe extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
    }
    #[allow(
        unsafe_code,
        reason = "调 libSystem 的 malloc_zone_pressure_relief，见下一行"
    )]
    // SAFETY: `malloc_zone_pressure_relief` 只把分配器手里空着的页、缓存着的空块还给系统，已经分出去的不动；参数是文档写明认的
    // 「所有分配区」（空指针）和「能还多少还多少」（0）。分配器自己加锁，哪个线程调都行。
    let released = unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
    released > 0
}

#[cfg(all(test, target_os = "macos"))]
mod tests;
