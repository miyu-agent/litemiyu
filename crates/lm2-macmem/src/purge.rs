//! Android 上把分配器手里空着的还给系统（AD-96，2026-12-10 帮手一百四十二）：手机应用取一段历史（`_litemiyu/session/history`）、
//! 列你说过的话（`_litemiyu/session/spoken`）、载入一个会话以后，回答的 JSON 整块做出来又放掉，bionic 的分配器把空出来的页留在
//! 手里等着复用，核心常驻的内存一直不回落（帮手一百三十八在模拟器上量到 3000 轮的会话闲着 5.9 MB，取过一次 `history` 7.0 MB，
//! 又取过一次 `spoken` 9.2 MB）。
//!
//! bionic 的 `mallopt`（`malloc.h`）有两个选项是干这个的：`M_PURGE`（API 28 起）还空着的页；`M_PURGE_ALL`（API 34 起）另把每个
//! 线程手里缓存着的空块也收回来再还，多花一点时间。Android 11 起一般的设备用 Scudo，内存小的设备（Android Go）用 jemalloc，两样都
//! 认这两个选项；不认的（旧系统）交回 0，什么都不做。`mallopt` 本身 API 26 才有，核心最低 API 24（同应用的 `minSdk`），不能直接
//! 链它（API 24 的 libc 里没有这个符号，程序会起不来），起来以后用 `dlsym` 找，找不到就不还。
//!
//! 为什么非用 `unsafe` 不可：`dlsym` 和找到的函数只能经 FFI 调，标准库没有 `mallopt`。

use std::ffi::{c_int, c_void};
use std::sync::OnceLock;

/// bionic `malloc.h`：立刻把没在用的还给内核（API 28 起）。
const M_PURGE: c_int = -101;

/// bionic `malloc.h`：同 [`M_PURGE`]，另把各线程缓存着的空块收回来一起还（API 34 起）。
const M_PURGE_ALL: c_int = -104;

/// SAFETY: 签名照 bionic `malloc.h` 的 `int mallopt(int option, int value)`：认得这个选项、办了的交回 1，不认得的交回 0。
type Mallopt = unsafe extern "C" fn(c_int, c_int) -> c_int;

/// 找 `mallopt`（只找一次）；系统没有的（API 26 以前）是 `None`。
fn mallopt() -> Option<Mallopt> {
    static FOUND: OnceLock<Option<Mallopt>> = OnceLock::new();
    *FOUND.get_or_init(|| {
        // SAFETY: `RTLD_DEFAULT` 是 bionic 认的「照装载的先后找全局的符号」（`libc` 照 `dlfcn.h` 分 32、64 位写好了），名字是以零
        // 结尾的字符串；`dlsym` 只查表，找不到的交回空指针。
        #[allow(unsafe_code, reason = "见上面的 SAFETY")]
        let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"mallopt".as_ptr()) };
        if found.is_null() {
            return None;
        }
        // SAFETY: 这个符号是 bionic 的 libc 导出的 `mallopt`，签名照 `malloc.h` 写在 [`Mallopt`] 里；指针不是空的，函数指针和
        // 数据指针一样大。
        #[allow(unsafe_code, reason = "见上面的 SAFETY")]
        let function = unsafe { std::mem::transmute::<*mut c_void, Mallopt>(found) };
        Some(function)
    })
}

/// 把分配器手里空着的还给系统：先照 [`M_PURGE_ALL`]，系统不认得（API 34 以前）的照 [`M_PURGE`]。交回还了没有（系统两样都不认、
/// 没有 `mallopt` 的是假）。只还空着的，已经分出去的不动；分配器自己加锁，哪个线程调都行。要在回答发出去以后调：这一下要花
/// 时间（模拟器上量的：中位约 0.13 ms，最长约 0.7 ms）。
pub fn purge() -> bool {
    let Some(mallopt) = mallopt() else {
        return false;
    };
    // SAFETY: `mallopt` 照 `malloc.h` 收两个整数；这两个选项只让分配器把空着的页还给内核，值不看；不认得的选项交回 0，不出错。
    #[allow(unsafe_code, reason = "见上面的 SAFETY")]
    let done = unsafe { mallopt(M_PURGE_ALL, 0) == 1 || mallopt(M_PURGE, 0) == 1 };
    done
}
