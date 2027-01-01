//! 解析域名。系统的解析器是同步的，域名服务器不回话时一等好几秒：放到一条用完就退的线程上，事件循环不等它。
//!
//! 那条线程只做三件事：解析，把地址放进问的人的那一份 [`Lookup`]，叫醒事件循环（[`ev::poke`]）。一次请求一份，所以结果不会交给另一次；
//! 问的人走了（被打断、被掐断），线程手里的是最后一份，解析完一起放掉。等多久由系统的解析器定。
//!
//! macOS 上的问法不同，见 `base/names.rs`：线程手里的那一份不算数，问的人走了它马上就知道，不等解析完。

use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::base::{ev, sys};

/// 解析出来的地址，照系统给的先后。
pub type Addrs = std::vec::IntoIter<SocketAddr>;

/// 正在解析的线程有几条。
static LIVE: AtomicU32 = AtomicU32::new(0);

/// 线程的栈。glibc 要经 `/etc/nsswitch.conf` 里列的几个模块，实测用到 20 kB，别的模块可能更多；没碰到的页不占内存。
const STACK: usize = 256 * 1024;

pub struct Lookup {
    pub host: Box<str>,
    port: u16,
    /// 同时解析的至多几条线程：域名服务器不回话时连着打断、再发，线程不会越堆越多。满了的等前面的退一条。
    most: u32,
    found: Mutex<Option<Addrs>>,
    /// 问的人手里的那一头管道，跟着这一份放掉，见 [`run`]。
    #[cfg(target_os = "macos")]
    here: std::sync::OnceLock<sys::Pipe>,
}

impl Lookup {
    /// 开始解析。好了会叫醒事件循环（[`ev::LANDED`]）。
    pub fn new(host: &str, port: u16, most: u32) -> Arc<Lookup> {
        let l = Arc::new(Lookup {
            host: host.into(),
            port,
            most,
            found: Mutex::new(None),
            #[cfg(target_os = "macos")]
            here: Default::default(),
        });
        l.start();
        l
    }

    fn start(self: &Arc<Self>) {
        if LIVE.load(Ordering::Relaxed) >= self.most {
            return;
        }
        LIVE.fetch_add(1, Ordering::Relaxed);
        #[cfg(not(target_os = "macos"))]
        let mine = Arc::into_raw(self.clone()).cast_mut().cast();
        #[cfg(target_os = "macos")]
        let mine = Arc::downgrade(self).into_raw().cast_mut().cast();
        if !sys::thread(run, mine, STACK) {
            // 起不了线程：就地解析。
            run(mine);
        }
    }

    /// 解析出来的地址（解析不出来的是空的一串）；还没好的是 `None`。
    pub fn found(self: &Arc<Self>) -> MutexGuard<'_, Option<Addrs>> {
        let get = || self.found.lock().unwrap_or_else(PoisonError::into_inner);
        // 线程放好了才松手，所以先看有没有线程在做：没有、又没好的，是前面满了还没起。
        let left = if cfg!(target_os = "macos") { Arc::weak_count(self) == 0 } else { Arc::strong_count(self) == 1 };
        if left && get().is_none() {
            self.start();
        }
        get()
    }
}

#[cfg(not(target_os = "macos"))]
extern "C" fn run(mine: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    // SAFETY: [`Lookup::start`] 交来的那一份，只收这一次。
    let l = unsafe { Arc::from_raw(mine.cast_const().cast::<Lookup>()) };
    let addrs = resolve(&l.host, l.port);
    *l.found.lock().unwrap_or_else(PoisonError::into_inner) = Some(addrs);
    drop(l);
    LIVE.fetch_sub(1, Ordering::Relaxed);
    ev::poke();
    core::ptr::null_mut()
}

#[cfg(target_os = "macos")]
extern "C" fn run(mine: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    // SAFETY: [`Lookup::start`] 交来的那一份，只收这一次。
    let l = unsafe { std::sync::Weak::from_raw(mine.cast_const().cast::<Lookup>()) };
    let job = l.upgrade().and_then(|l| {
        let (stop, here) = crate::base::names::pipe()?;
        _ = l.here.set(here);
        Some((l.host.clone(), l.port, stop))
    });
    let addrs = job.map(|(host, port, stop)| resolve(&host, port, &stop)).unwrap_or_default();
    if let Some(l) = l.upgrade() {
        *l.found.lock().unwrap_or_else(PoisonError::into_inner) = Some(addrs);
    }
    drop(l);
    LIVE.fetch_sub(1, Ordering::Relaxed);
    ev::poke();
    core::ptr::null_mut()
}

/// macOS 上正好写 `localhost` 的，系统不载入那一串框架，照旧就地问。
fn resolve(host: &str, port: u16, #[cfg(target_os = "macos")] stop: &sys::Pipe) -> Addrs {
    #[cfg(test)]
    if let Some(addrs) = fake::find(host, port) {
        return addrs;
    }
    #[cfg(target_os = "macos")]
    if host != "localhost" {
        return crate::base::names::find(host, port, stop).into_iter();
    }
    (host, port).to_socket_addrs().unwrap_or_default()
}

/// 测试里自己定一个名字解析出哪几个地址、什么时候解析出来。各条测试用各的名字，并行跑也不碍着。
#[cfg(test)]
pub mod fake {
    use super::*;
    use std::net::IpAddr;
    use std::sync::Condvar;

    struct Name {
        host: String,
        addrs: Vec<IpAddr>,
        open: bool,
        asked: usize,
    }

    static NAMES: Mutex<Vec<Name>> = Mutex::new(Vec::new());
    static OPENED: Condvar = Condvar::new();

    pub fn name(host: &str, addrs: &[&str]) {
        slow(host, addrs);
        open(host);
    }

    /// [`open`] 以前一直解析不完。
    pub fn slow(host: &str, addrs: &[&str]) {
        let addrs = addrs.iter().map(|a| a.parse().unwrap()).collect();
        NAMES.lock().unwrap().push(Name { host: host.into(), addrs, open: false, asked: 0 });
    }

    pub fn open(host: &str) {
        NAMES.lock().unwrap().iter_mut().find(|n| n.host == host).unwrap().open = true;
        OPENED.notify_all();
    }

    /// 已经解析出来的一串，没有线程。
    pub fn known(addrs: Addrs) -> Arc<Lookup> {
        let l = Lookup::new("已经有了", 0, 0);
        *l.found.lock().unwrap() = Some(addrs);
        l
    }

    /// 问过几次。
    pub fn asked(host: &str) -> usize {
        NAMES.lock().unwrap().iter().find(|n| n.host == host).unwrap().asked
    }

    /// 正在解析的线程有几条。
    pub fn live() -> u32 {
        LIVE.load(Ordering::Relaxed)
    }

    pub(super) fn find(host: &str, port: u16) -> Option<Addrs> {
        let mut names = NAMES.lock().unwrap();
        let i = names.iter().position(|n| n.host == host)?;
        names[i].asked += 1;
        while !names[i].open {
            names = OPENED.wait(names).unwrap();
        }
        Some(names[i].addrs.iter().map(|&a| SocketAddr::new(a, port)).collect::<Vec<_>>().into_iter())
    }
}
