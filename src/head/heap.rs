//! macOS、Android 上的堆（`base/heap.rs`）接到程序上：什么时候还页，分成两个进程时怎么办，坏了怎么说。macOS 系统的分配器一种大小占一页 16 kB，说过
//! 一句的会话多占一百来 kB，说过几十句的多占近 1 MB；Android 的一种占几页，多占一百五到三百 kB。哪个程序用它，由那个程序的 `main.rs` 定；
//! `crate::HEAP` 就是它写的那一份。

use crate::base::{door, ev::Loop, heap::Heap, sys};

pub const fn new() -> Heap {
    Heap::new(broken)
}

/// `lp` 安静下来的时候，空着的页还给系统。
pub fn mind(lp: &mut Loop) {
    lp.idle = || crate::HEAP.rest();
}

/// 同 [`door::part`]。它本来就只在还没有起别的线程时叫，那时没有人拿着堆的锁；照样拿着锁分，以后有人在前面起了线程，新的进程也不会在头一次要内存时停住。
pub fn part() -> bool {
    crate::HEAP.across(door::part)
}

/// 堆已经坏了，不能再要内存：直接写一句，照崩溃停下（记录在 `crash.log` 里）。
fn broken(why: &'static str) -> ! {
    [concat!(own!(), ": heap: "), why, "\n"].iter().for_each(|s| _ = sys::write_all(sys::STDERR, s.as_bytes()));
    std::process::abort()
}
