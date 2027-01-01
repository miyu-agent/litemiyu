//! macOS 上解析域名。`getaddrinfo` 会把 libnetwork 和它带起的一串框架载入进来，不再放掉：在对话的进程里问一次就多占 0.7 MB（正好写 `localhost` 的不载入，
//! 只多约 0.1 MB）。所以先用 `dns_sd.h` 问同一个系统服务（mDNSResponder，`getaddrinfo` 底下问的也是它：`/etc/hosts`、VPN、按域名分的服务器都由它定）；一个
//! 地址都没有问到、问到的都去不了的，另起一份本程序用 `getaddrinfo` 再问一次，问完就退：它开始时先请系统检查去那里的路，苹果的源码说有的主机要由它触发
//! 别的动作；只有 IPv6 的网络上，它会把 IPv4 的地址换成去得了的 IPv6 地址（NAT64），这里不会。
//!
//! 那一份也没有问到、起不了它的（没有叫过 [`super::guard::attend`]：配置程序、用这个库的别的程序），照这里问到的算：去不了的几个照样交回，报出来的
//! 是网络不通，不是没有这个名字。系统说等到了时限、一个地址都没有的不起，再问一次只是再等一遍。
//!
//! 等多久由系统定，这里不设时限。问的人走了（按了 Esc，程序退出了），他手里那一头管道就关了：等着的线程和起来的那一份都看着它，马上收手。
//!
//! 出处：<https://developer.apple.com/documentation/dnssd/dnsservicegetaddrinfo(_:_:_:_:_:_:_:)>，
//! <https://github.com/apple-oss-distributions/Libinfo/blob/main/lookup.subproj/si_getaddrinfo.c>。

use std::ffi::{CStr, CString, c_char, c_void};
use std::io::Read;
use std::net::{IpAddr, SocketAddr, SocketAddrV6, ToSocketAddrs};
use std::os::fd::{AsRawFd, FromRawFd};
use std::ptr::null_mut;

use super::fsx;
use super::mac as libc;
use super::roots;
use super::split::lean;
use super::sys::{self, Fd, Pipe, raw};

/// 起来的那一份的第二个参数，后面跟着要解析的名字。
pub const ASK: &CStr = c"names";
/// 它那里解析的线程的栈，同 `net/dns.rs` 的。
const STACK: usize = 256 * 1024;
/// 一边的地址有路可走了，另一边至多再等多少毫秒（RFC 8305 第 3 节）：有的服务器从来不答 IPv6 的，不能每次都陪它等。
const LATE_MS: i32 = 50;
/// 一个地址在管道里占几个字节：写成 IPv6 的样子，后面是在哪个网口上。
const ONE: usize = 20;

// `dns_sd.h`：还有别的跟着来、是新添的；没有的也说一声、等多久由系统定；IPv4 和 IPv6；到了系统定的时限。
const MORE: u32 = 0x1;
const ADD: u32 = 0x2;
const FLAGS: u32 = 0x1000 | 0x10000;
const BOTH: u32 = 0x1 | 0x2;
const TIMED_OUT: i32 = -65568;

type Told = extern "C" fn(*mut c_void, u32, u32, i32, *const c_char, *const libc::sockaddr, u32, *mut c_void);
unsafe extern "C" {
    fn DNSServiceGetAddrInfo(it: *mut *mut c_void, flags: u32, on: u32, families: u32, host: *const c_char, told: Told, with: *mut c_void) -> i32;
    fn DNSServiceRefSockFD(it: *mut c_void) -> Fd;
    fn DNSServiceProcessResult(it: *mut c_void) -> i32;
    fn DNSServiceRefDeallocate(it: *mut c_void);
    fn inet_aton(host: *const c_char, to: *mut [u8; 4]) -> i32;
}

/// 问的人和做的人各拿一头：前面是做的人看着的。
pub fn pipe() -> Option<(Pipe, Pipe)> {
    let mut ends = [0; 2];
    // SAFETY: 两个元素的数组；开成了的，两个描述符各自只包一次。
    unsafe { (libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) == 0).then(|| (Pipe::from_raw_fd(ends[0]), Pipe::from_raw_fd(ends[1]))) }
}

/// 解析 `host`，交回的先后就是该试的先后；问不出来的是空的。问的人放掉管道的另一头，它就不等了。IP 的缩写（`127.1`）不用问。
#[lean]
pub fn find(host: &str, port: u16, stop: &Pipe) -> Vec<SocketAddr> {
    let Ok(host) = CString::new(host) else { return Vec::new() };
    let mut four = [0; 4];
    // SAFETY: 以零结尾的一串，四个字节。
    if unsafe { inet_aton(host.as_ptr(), &mut four) } != 0 {
        return vec![(four, port).into()];
    }
    let to = ask(&host, port, raw(stop));
    let more = if to.all.first().map_or(to.done != LATE, |a| a.0 == NOWHERE) && !gone(raw(stop)) { again(&host, port, raw(stop)) } else { Vec::new() };
    if more.is_empty() { to.all.into_iter().map(|a| a.1).collect() } else { more }
}

/// 问的人走了。
fn gone(stop: Fd) -> bool {
    sys::ready(stop, false, 0) > 0
}

/// 等到 `fd` 有了动静，交回真；`stop` 那一头关了、过了 `ms` 毫秒（负数是一直等）的是假。来了信号的接着等：平常的几条线程都屏蔽着，起不了线程、
/// 就地解析的和另起的那一份没有。
fn wait(fd: Fd, stop: Fd, ms: i32) -> bool {
    let mut both = [fd, stop].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
    loop {
        // SAFETY: 两个合法的 pollfd。
        match unsafe { libc::poll(both.as_mut_ptr(), 2, ms) } {
            n if n < 0 && fsx::errno() == sys::EINTR => {}
            n => return n > 0 && both[1].revents == 0,
        }
    }
}

/// 问来的。
struct Heard {
    port: u16,
    /// 地址，和它排在第几等，见 [`rank`]；前面的等在前，同一等的照系统给的先后。
    all: Vec<(u8, SocketAddr)>,
    /// 哪一边答完了：1 是 IPv4，2 是 IPv6；到了系统定的时限的是 [`LATE`]。
    done: u8,
    /// 还有跟着来的。
    more: bool,
}

/// 两边都不用再等；一个地址都没有的，也不用另起一份再问。
const LATE: u8 = 7;

/// 用 `dns_sd.h` 问。
#[lean]
fn ask(host: &CStr, port: u16, stop: Fd) -> Heard {
    let (mut to, mut it) = (Heard { port, all: Vec::new(), done: 0, more: false }, null_mut());
    // SAFETY: 签名照系统的头文件；`to` 活到放掉它以后，`told` 只在 `DNSServiceProcessResult` 里叫。
    unsafe {
        if DNSServiceGetAddrInfo(&mut it, FLAGS, 0, BOTH, host.as_ptr(), told, (&raw mut to).cast()) == 0 {
            let fd = DNSServiceRefSockFD(it);
            while (to.done & 3 != 3 || to.more) && wait(fd, stop, if to.all.first().is_some_and(|a| a.0 < NOWHERE) { LATE_MS } else { -1 }) && DNSServiceProcessResult(it) == 0 {}
            DNSServiceRefDeallocate(it);
        }
    }
    to
}

/// 来了一个答复：一个地址，或者说这一边没有。
extern "C" fn told(_: *mut c_void, flags: u32, _: u32, err: i32, _: *const c_char, at: *const libc::sockaddr, _: u32, to: *mut c_void) {
    // SAFETY: `to` 是 [`ask`] 交来的；`at` 是空的，或者照它自己写的长度有那么大。
    unsafe {
        let to = &mut *to.cast::<Heard>();
        to.more = flags & MORE != 0;
        if at.is_null() || err == TIMED_OUT {
            to.done = if err == TIMED_OUT { LATE } else { 3 };
            return;
        }
        let four = i32::from((*at).sa_family) == libc::AF_INET;
        to.done |= if four { 1 } else { 2 };
        if err == 0 && flags & ADD != 0 {
            // 两种地址的端口在同一个位置，装得下 IPv6 的就都装得下。
            let mut full: libc::sockaddr_in6 = core::mem::zeroed();
            at.cast::<u8>().copy_to_nonoverlapping((&raw mut full).cast(), (*at).sa_len.min(size_of_val(&full) as u8).into());
            full.sin6_port = to.port.to_be();
            let ip = if four { (*at.cast::<libc::sockaddr_in>()).sin_addr.s_addr.to_ne_bytes().into() } else { IpAddr::from(full.sin6_addr.s6_addr) };
            let rank = rank(&full, four);
            let at = to.all.partition_point(|a| a.0 <= rank);
            to.all.insert(at, (rank, place(ip, to.port, if four { 0 } else { full.sin6_scope_id })));
        }
    }
}

fn place(ip: IpAddr, port: u16, on: u32) -> SocketAddr {
    match ip {
        IpAddr::V4(ip) => (ip, port).into(),
        IpAddr::V6(ip) => SocketAddrV6::new(ip, port, 0, on).into(),
    }
}

/// 没有路的排在第几等。
const NOWHERE: u8 = 3;

/// 去 `to` 这个地址排在第几等，见 [`class`]。
fn rank(to: &libc::sockaddr_in6, four: bool) -> u8 {
    let (mut from, mut len) = (*to, size_of_val(to) as libc::socklen_t);
    // SAFETY: 两个地址都装得下 IPv6 的，长度如实给出。UDP 的接上只是问系统走哪条路，什么都没有发出去。
    let on = unsafe {
        let fd = libc::socket(to.sin6_family.into(), libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0);
        let on = libc::connect(fd, (&raw const *to).cast(), to.sin6_len.into()) == 0 && libc::getsockname(fd, (&raw mut from).cast(), &mut len) == 0;
        sys::close(fd);
        on
    };
    class(four, on.then_some(from.sin6_addr.s6_addr[0]), to.sin6_addr.s6_addr[0])
}

/// 先试哪个，照 RFC 6724 第 6 节和 2.1 节的表：没有路的在最后（第 1 条）。IPv4 的两头总是同一类；IPv6 的有一头是内网的（`fc00::/7`），两头不是同一类
/// 的排在 IPv4 后面（第 5 条），都是内网的也在后面，它的次序是 3，IPv4 是 35（第 6 条）；两头都不是的在前，次序是 40、50。早已不用的几段（6to4、Teredo）
/// 不另分。同一等的照系统给的先后（第 10 条）。`from`、`to` 是两头地址的第一个字节，没有路的没有 `from`；IPv4 的不看。
fn class(four: bool, from: Option<u8>, to: u8) -> u8 {
    let ours = |first: u8| first & 0xfe == 0xfc;
    match from {
        None => NOWHERE,
        Some(_) if four => 1,
        Some(from) if ours(from) || ours(to) => 2,
        Some(_) => 0,
    }
}

/// 另起一份去问；起不来的、说得不成样子的（文件换成了别的版本）是空的。
#[lean]
fn again(host: &CStr, port: u16, stop: Fd) -> Vec<SocketAddr> {
    let Some((from, to)) = pipe() else { return Vec::new() };
    let Some(mut child) = roots::again(&[ASK, host], [stop, raw(&to), 0]) else { return Vec::new() };
    drop(to);
    let all = hear(from, stop);
    // 问的人走了的，丢掉它就是结束它。
    if gone(stop) {
        return Vec::new();
    }
    if child.wait(0).is_some_and(|how| how.success()) { read(&all, port) } else { Vec::new() }
}

/// 起来的那一份写的，见 [`put`]。
fn read(all: &[u8], port: u16) -> Vec<SocketAddr> {
    let one = |one: &[u8]| Some(place(IpAddr::from(*one.first_chunk::<16>()?).to_canonical(), port, u32::from_le_bytes(*one.last_chunk()?)));
    all.chunks_exact(ONE).filter_map(one).collect()
}

/// 一个地址写成 [`ONE`] 个字节。
fn put(at: SocketAddr, all: &mut Vec<u8>) {
    let (ip, on) = match at {
        SocketAddr::V4(a) => (a.ip().to_ipv6_mapped(), 0),
        SocketAddr::V6(a) => (*a.ip(), a.scope_id()),
    };
    all.extend_from_slice(&ip.octets());
    all.extend_from_slice(&on.to_le_bytes());
}

/// 读到头为止；`stop` 那一头关了的，读到哪里算哪里。
fn hear(from: Pipe, stop: Fd) -> Vec<u8> {
    let (mut all, mut buf, mut from) = (Vec::new(), [0; 256], std::fs::File::from(from));
    while wait(from.as_raw_fd(), stop, -1) && let Ok(n @ 1..) = from.read(&mut buf) {
        all.extend_from_slice(&buf[..n]);
    }
    all
}

/// 起来的那一份：交回要写给起它的那个进程的。标准输入那一头关了，就是问的人走了，不等了。
#[lean]
pub fn answer(host: &'static CStr) -> Vec<u8> {
    let Some((from, to)) = pipe() else { return Vec::new() };
    sys::aside(STACK, move || {
        let mut all = Vec::new();
        host.to_str().ok().and_then(|host| (host, 0).to_socket_addrs().ok()).into_iter().flatten().for_each(|at| put(at, &mut all));
        sys::write_all(raw(&to), &all);
    });
    hear(from, sys::STDIN)
}

/// 问的是真的系统服务：只问本机自己答得出来的。它不答话、慢慢答的，见 `tools/pty-drive.py` 里假的那一个。
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn at(all: &[&str]) -> Vec<SocketAddr> {
        all.iter().map(|a| a.parse().unwrap()).collect()
    }

    /// `/etc/hosts` 里的、本机的、没有的。两边都有的，IPv6 在前。`localhost` 前面带着别的字的，macOS 26 起系统才认（mDNSResponder-2881 的
    /// `mDNS_StartQuery_internal` 改成 `localhost` 再问，15 的 2600 没有这一段），`getaddrinfo` 也是问它：认不认都要一样。
    #[test]
    fn the_system_service_knows_what_the_hosts_file_says() {
        let (stop, _here) = pipe().unwrap();
        assert_eq!(find("broadcasthost", 80, &stop), at(&["255.255.255.255:80"]));
        assert_eq!(find("LOCALHOST", 1, &stop), at(&["[::1]:1", "127.0.0.1:1"]));
        let sort = |mut all: Vec<SocketAddr>| {
            all.sort();
            all
        };
        let there = ("模型.localhost", 1).to_socket_addrs().map(|all| all.collect()).unwrap_or_default();
        assert_eq!(sort(find("模型.localhost", 1, &stop)), sort(there));
        assert_eq!(find("nowhere.invalid", 80, &stop), []);
        assert_eq!(find("一半\0一半", 80, &stop), []);
        assert_eq!(find("127.1", 9, &stop), at(&["127.0.0.1:9"]));
    }

    /// 先后。IPv6 该不该排在 IPv4 前面，照 RFC 6724 重算一遍：2.1 节的表里用得到的三行抄在这里（次序、标签），先比标签（第 5 条），再比次序（第 6 条）。
    #[test]
    fn addresses_are_tried_in_the_order_of_the_standard() {
        const TABLE: [(&str, u32, u32, u32); 3] = [("::1", 128, 50, 0), ("fc00::", 7, 3, 13), ("::", 0, 40, 1)];
        const FOUR: (u32, u32) = (35, 4);
        let bits = |ip: &str| ip.parse::<std::net::Ipv6Addr>().unwrap().to_bits();
        let look = |ip: &str| {
            let hit = |&&(net, len, ..): &&(&str, u32, u32, u32)| (bits(ip) ^ bits(net)).checked_shr(128 - len).unwrap_or(0) == 0;
            let &(_, _, order, label) = TABLE.iter().find(hit).unwrap();
            (order, label)
        };
        let first = |ip: &str| bits(ip).to_be_bytes()[0];
        let four = class(true, Some(0), 0);
        let (net, other, ours, office) = ("2001:db8::1", "2606:4700::1", "fd00::1", "fc12::1");
        for (from, to) in [(net, other), ("::1", "::1"), (ours, office), (office, ours), (ours, other), (net, office), (ours, ours)] {
            let ((_, mine), (order, label)) = (look(from), look(to));
            // IPv4 的两头总是同一个标签。
            let six_first = mine == label && order > FOUR.0;
            assert_eq!(class(false, Some(first(from)), first(to)) < four, six_first, "{from} → {to}");
        }
        // 没有路的不管是哪一种都在最后（第 1 条）。
        assert_eq!([class(false, None, first(other)), class(false, None, first(ours)), class(true, None, 0)], [NOWHERE; 3]);
        assert!(NOWHERE > class(false, Some(first(ours)), first(other)) && NOWHERE > four);
    }

    /// 收到的答复怎样记：哪一边答完了、还有没有跟着来的，地址照先后排好（真的问一遍系统：两个本机的地址有路，
    /// 在一个不存在的网口上的没有；广播的有没有，看那里的网络）。
    #[test]
    fn what_the_system_service_says_is_put_in_order() {
        let mut to = Heard { port: 9, all: Vec::new(), done: 0, more: false };
        let mut say = |ip: &str, flags: u32, err: i32| {
            // SAFETY: 全是零的地址是合法的；长度、种类照各自的写。
            let mut six: libc::sockaddr_in6 = unsafe { core::mem::zeroed() };
            let (ip, on) = ip.split_once('%').unwrap_or((ip, "0"));
            match ip.parse::<IpAddr>().unwrap() {
                IpAddr::V4(ip) => {
                    let four = (&raw mut six).cast::<libc::sockaddr_in>();
                    // SAFETY: IPv6 的装得下 IPv4 的。
                    unsafe { ((*four).sin_len, (*four).sin_family, (*four).sin_addr.s_addr) = (16, libc::AF_INET as u8, u32::from_ne_bytes(ip.octets())) };
                }
                IpAddr::V6(ip) => (six.sin6_len, six.sin6_family, six.sin6_addr.s6_addr, six.sin6_scope_id) = (28, libc::AF_INET6 as u8, ip.octets(), on.parse().unwrap()),
            }
            told(null_mut(), flags, 0, err, null_mut(), (&raw const six).cast(), 0, (&raw mut to).cast());
            (to.done, to.more)
        };
        assert_eq!(say("127.0.0.1", ADD | MORE, 0), (1, true));
        assert_eq!(say("127.0.0.2", MORE, 0), (1, true), "拿掉的不算");
        assert_eq!(say("fe80::1%9999", ADD | MORE, 0), (3, true));
        assert_eq!(say("::1", ADD, 0), (3, false));
        assert_eq!(say("::", ADD, -65554), (3, false), "说没有的不是地址");
        assert_eq!(to.all.iter().map(|a| a.1).collect::<Vec<_>>(), at(&["[::1]:9", "127.0.0.1:9", "[fe80::1%9999]:9"]));
        to.done = 0;
        told(null_mut(), 0, 0, -65537, null_mut(), null_mut(), 0, (&raw mut to).cast());
        assert_eq!((to.done, to.all.len()), (3, 3));
    }

    /// 系统说等到了时限的，两边都不再等，和别的没有问到分得开。
    #[test]
    fn a_time_limit_of_the_system_is_told_apart() {
        for (err, done) in [(-65537, 3), (TIMED_OUT, LATE)] {
            let mut to = Heard { port: 9, all: Vec::new(), done: 0, more: true };
            told(null_mut(), 0, 0, err, null_mut(), null_mut(), 0, (&raw mut to).cast());
            assert_eq!((to.done, to.more, to.all.len()), (done, false, 0));
        }
    }

    /// 窗口改大小、子进程退出都来信号，会打断等待：接着等，不当成问的人走了，后来的一个字节都不少。
    #[test]
    fn a_signal_is_not_the_asker_leaving() {
        use std::os::unix::thread::JoinHandleExt;
        use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
        static HITS: AtomicU32 = AtomicU32::new(0);
        extern "C" fn hit(_: i32) {
            HITS.fetch_add(1, Relaxed);
        }
        let ((stop, _here), (from, to)) = (pipe().unwrap(), pipe().unwrap());
        // SAFETY: 全是零的是合法的（不带 SA_RESTART）。平常不理这个信号，这个测试程序里没有别的在用。
        let old = unsafe {
            let (mut on, mut old): (libc::sigaction, libc::sigaction) = (core::mem::zeroed(), core::mem::zeroed());
            on.sa_sigaction = hit as extern "C" fn(i32) as usize;
            libc::sigaction(libc::SIGWINCH, &on, &mut old);
            old
        };
        let waits = std::thread::spawn(move || (wait(raw(&from), raw(&stop), -1), hear(from, raw(&stop))));
        for _ in 0..100 {
            // SAFETY: 只给上面那一条自己的线程，还没有收它，号有效。
            assert_eq!(unsafe { libc::pthread_kill(waits.as_pthread_t(), libc::SIGWINCH) }, 0);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(sys::write_all(raw(&to), "结尾是中文".as_bytes()), 0);
        drop(to);
        assert_eq!(waits.join().unwrap(), (true, "结尾是中文".as_bytes().to_vec()));
        assert!(HITS.load(Relaxed) > 50);
        // SAFETY: 换回原来的。
        unsafe { libc::sigaction(libc::SIGWINCH, &old, null_mut()) };
    }

    /// 起来的那一份写的，读回来一样；说到一半的，读得出几个算几个。
    #[test]
    fn what_the_other_process_writes_reads_back_the_same() {
        let (all, mut said) = (vec!["10.1.2.3:443".parse().unwrap(), place("fe80::1".parse().unwrap(), 443, 7), "[2001:db8::2]:443".parse().unwrap()], Vec::new());
        all.iter().for_each(|&a| put(a, &mut said));
        assert_eq!((said.len(), read(&said, 443)), (3 * ONE, all.clone()));
        assert_eq!(read(&said[..2 * ONE + 5], 443), all[..2]);
        assert_eq!(read(&[], 443), []);
    }

    /// 问的人走了，正等着的马上收手，读到的不再要。
    #[test]
    fn nobody_waits_once_the_asker_has_left() {
        let ((stop, here), (from, _to)) = (pipe().unwrap(), pipe().unwrap());
        assert!(!gone(raw(&stop)) && !wait(raw(&from), raw(&stop), 10));
        let t0 = Instant::now();
        std::thread::scope(|s| {
            s.spawn(|| assert_eq!(hear(from, raw(&stop)), []));
            std::thread::sleep(std::time::Duration::from_millis(50));
            drop(here);
        });
        assert!(gone(raw(&stop)) && t0.elapsed().as_secs() < 20);
    }
}
