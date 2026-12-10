//! 建连接时能取消（清单甲 1）：解析卡住的、连接卡住的都在 Esc 以后很快交回。

use std::io;
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::{Waited, connect, wait_for};
use crate::{Cancel, Error};

/// 解析卡住（这里是一段睡两秒的活，代替卡住的 DNS）时取消：200 毫秒内交回取消，不等那条线程；那条线程之后自己结束 🧵。
#[test]
fn a_stuck_lookup_is_left_behind_when_cancelled() {
    let cancel = Cancel::new();
    let finished = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&finished);
    let later = cancel.clone();
    // 从真正取消的那一刻算（GitHub 的 macOS 机器上睡 100 毫秒的那条线程会晚醒，从开头算会把晚醒算进来，2026-12-10）。
    let cancelled_at = Arc::new(std::sync::Mutex::new(None::<Instant>));
    let at = Arc::clone(&cancelled_at);
    thread::Builder::new()
        .stack_size(64 * 1024)
        .spawn(move || {
            thread::sleep(Duration::from_millis(100));
            *at.lock().expect("没有中毒") = Some(Instant::now());
            later.cancel();
        })
        .expect("起得了线程");
    let got = wait_for(&cancel, move || {
        thread::sleep(Duration::from_secs(2));
        flag.store(true, Ordering::SeqCst);
        Ok::<_, io::Error>("解析完了：例子.测试")
    });
    let back = Instant::now();
    assert!(matches!(got, Err(Waited::Cancelled)), "{got:?}");
    let when = cancelled_at.lock().expect("没有中毒").expect("取消过");
    let took = back.duration_since(when);
    assert!(
        took < Duration::from_millis(200),
        "取消以后 200 毫秒内要交回，等了 {took:?}"
    );
    assert!(!finished.load(Ordering::SeqCst), "没等那条线程");
    // 那条线程睡完自己结束，交回的东西没人收（不留常驻的线程）。
    let deadline = Instant::now() + Duration::from_secs(10);
    while !finished.load(Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "解析的线程没有自己结束");
        thread::sleep(Duration::from_millis(20));
    }
}

/// 没取消的照常等到结果；出的错照原样交回。
#[test]
fn a_lookup_hands_back_its_result_or_error() {
    let cancel = Cancel::new();
    let got = wait_for(&cancel, || {
        thread::sleep(Duration::from_millis(120));
        Ok::<_, io::Error>(String::from("地址 ✅"))
    });
    assert_eq!(got.ok().as_deref(), Some("地址 ✅"));
    let got = wait_for(&cancel, || {
        Err::<(), _>(io::Error::other("解析不了：没有这个名字 🙅"))
    });
    assert!(
        matches!(&got, Err(Waited::Failed(e)) if e.to_string().contains("没有这个名字")),
        "{got:?}"
    );
    cancel.cancel();
    let got = wait_for(&cancel, || Ok::<_, io::Error>(()));
    assert!(matches!(got, Err(Waited::Cancelled)), "取消过的不再做");
}

/// IP 写的主机不经解析的线程，照常连上；名字写的（`localhost`）经线程解析，照常连上。
#[test]
fn literal_and_named_hosts_connect() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("监听得了");
    let port = listener.local_addr().expect("有地址").port();
    let cancel = Cancel::new();
    let tcp = connect("127.0.0.1", port, Some(Duration::from_secs(5)), &cancel).expect("连得上");
    assert_eq!(tcp.peer_addr().expect("有对端").port(), port);
    let named = connect("localhost", port, Some(Duration::from_secs(5)), &cancel);
    // 有的机器上 `localhost` 先解析出 `::1`：没有监听的那个拒绝，接着试 127.0.0.1。
    assert!(named.is_ok(), "{:?}", named.err());
}

/// 拒绝连接的照「连不上」报，不算超时。
#[test]
fn a_refused_port_is_a_connect_error() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").expect("监听得了");
        listener.local_addr().expect("有地址").port()
    };
    let got = connect(
        "127.0.0.1",
        port,
        Some(Duration::from_secs(5)),
        &Cancel::new(),
    );
    assert!(matches!(&got, Err(Error::Connect(_))), "{:?}", got.err());
}

/// U-3：连上的连接开了 TCP 保活，闲 60 秒起探、每 10 秒一次、6 次不应算断（OpenBSD 这类只开保活，用系统的时长）。读回答不再
/// 照安静了多久判错，连接真的断了靠它探出来。
#[test]
fn connections_keep_alive() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("绑得上本机回环");
    let port = listener.local_addr().expect("有地址").port();
    let tcp = connect(
        "127.0.0.1",
        port,
        Some(Duration::from_secs(5)),
        &Cancel::new(),
    )
    .expect("连得上");
    use rustix::net::sockopt;
    assert!(sockopt::socket_keepalive(&tcp).expect("读得到"), "开了保活");
    #[cfg(not(any(
        target_os = "haiku",
        target_os = "nto",
        target_os = "openbsd",
        target_os = "redox"
    )))]
    {
        assert_eq!(
            sockopt::tcp_keepidle(&tcp).expect("读得到"),
            Duration::from_secs(60)
        );
        assert_eq!(
            sockopt::tcp_keepintvl(&tcp).expect("读得到"),
            Duration::from_secs(10)
        );
        assert_eq!(sockopt::tcp_keepcnt(&tcp).expect("读得到"), 6);
    }
}
