//! 超时和取消。

use std::io::{ErrorKind, Read};
use std::net::{TcpListener, TcpStream};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use lm2_net::{Cancel, Client, Error, Request, Sse, Url};

use crate::support::{Server, certs, client, get, server_tls, text, wait_close};

const SHORT: Duration = Duration::from_millis(300);

fn quick() -> Client {
    client().connect_timeout(SHORT).read_timeout(SHORT)
}

fn go(client: &Client, url: &Url, cancel: &Cancel) -> Result<lm2_net::Response, Error> {
    client.send(
        Request {
            method: "GET",
            url,
            headers: &[],
            body: None,
        },
        cancel,
    )
}

/// 过一会儿在另一条线程上取消。
fn cancel_later(cancel: &Cancel) -> thread::JoinHandle<()> {
    let cancel = cancel.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(200));
        cancel.cancel();
    })
}

/// 一个从不 accept 的监听口：等着的队列满了以后，系统丢掉新来的 SYN，连接就一直连不上。交回监听口和塞进去的连接（拿着才不放），
/// 连同一把锁：同一时刻只有一个黑洞。塞满一个要拿着一百多个连接（macOS 上实测 128 个），两条用黑洞的测试一起跑（CI 两条线程）
/// 就是两百五十多个，碰上 macOS 默认的软上限 256，塞到一半报 Too many open files（2026-12-17 帮手 h291 在借来的 Mac 上碰到）。
fn black_hole() -> (MutexGuard<'static, ()>, TcpListener, Vec<TcpStream>) {
    static ONE: Mutex<()> = Mutex::new(());
    let one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let mut held = Vec::new();
    let mut full = false;
    for _ in 0..4096 {
        match TcpStream::connect_timeout(&addr, Duration::from_millis(200)) {
            Ok(tcp) => held.push(tcp),
            Err(e) if e.kind() == ErrorKind::TimedOut => {
                full = true;
                break;
            }
            Err(e) => panic!("塞监听队列时出错：{e}"),
        }
    }
    assert!(
        full,
        "塞了 {} 条连接队列还没满（这个系统满了不丢 SYN？）",
        held.len()
    );
    (one, listener, held)
}

#[test]
fn connect_timeout() {
    let (_one, listener, _held) = black_hole();
    let addr = listener.local_addr().unwrap();
    let url = Url::parse(&format!("http://{addr}/")).unwrap();
    let started = Instant::now();
    let e = get(&quick(), &url).err().expect("连不上");
    assert!(matches!(e, Error::Timeout), "{e:?}");
    assert!(started.elapsed() < Duration::from_secs(3));
}

/// 连接一直连不上（只丢包不回）时按 Esc：200 毫秒内交回取消，不等连接的时限（清单甲 1；原来要等满 30 秒乘以地址个数）🛑。
#[test]
fn cancel_while_the_connection_hangs() {
    let (_one, listener, _held) = black_hole();
    let addr = listener.local_addr().unwrap();
    let url = Url::parse(&format!("http://{addr}/stuck")).unwrap();
    let slow = client().connect_timeout(Duration::from_secs(5));
    let cancel = Cancel::new();
    let at = std::sync::Arc::new(std::sync::Mutex::new(None));
    let later = (cancel.clone(), std::sync::Arc::clone(&at));
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        *later.1.lock().unwrap() = Some(Instant::now());
        later.0.cancel();
    });
    let e = go(&slow, &url, &cancel).err().expect("被取消");
    let done = Instant::now();
    assert!(matches!(e, Error::Cancelled), "{e:?}");
    let cancelled = at.lock().unwrap().expect("取消过");
    let took = done.duration_since(cancelled);
    assert!(
        took < Duration::from_millis(200),
        "取消以后过了 {took:?} 才交回"
    );
}

#[test]
fn read_timeout_waiting_for_the_head() {
    let server = Server::plain(|s, ctx| {
        ctx.request(s);
        wait_close(s);
    });
    let started = Instant::now();
    let e = get(&quick(), &server.url("/")).err().expect("等不到回应");
    assert!(matches!(e, Error::Timeout), "{e:?}");
    assert!(started.elapsed() >= SHORT && started.elapsed() < Duration::from_secs(3));
}

#[test]
fn read_timeout_in_the_middle_of_the_body() {
    let server = Server::plain(|s, ctx| {
        ctx.request(s);
        s.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n")
            .unwrap();
        wait_close(s);
    });
    let mut response = get(&quick(), &server.url("/")).unwrap();
    let mut abc = [0u8; 3];
    response.read_exact(&mut abc).unwrap();
    let e = response.read(&mut abc).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::TimedOut);
    assert!(matches!(Error::from(e), Error::Timeout));
    // 出过错的回应再读还是错，不会装作读完了。
    assert!(response.read(&mut abc).is_err());
}

#[test]
fn tls_handshake_is_limited_by_the_connect_timeout() {
    let server = Server::plain(|s, _| wait_close(s));
    let client = client()
        .connect_timeout(SHORT)
        .read_timeout(Duration::from_secs(60));
    let url = Url::parse(&format!("https://localhost:{}/", server.addr.port())).unwrap();
    let started = Instant::now();
    let e = get(&client, &url).err().expect("握不了手");
    assert!(matches!(e, Error::Timeout), "{e:?}");
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn cancel_a_streaming_read_from_another_thread() {
    let server = Server::plain(|s, ctx| {
        ctx.request(s);
        s.write_all(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nd\r\ndata: first\n\n\r\n",
        )
        .unwrap();
        wait_close(s);
    });
    let client = client().read_timeout(Duration::from_secs(60));
    let cancel = Cancel::new();
    let mut response = go(&client, &server.url("/"), &cancel).unwrap();
    let mut sse = Sse::new(&mut response);
    assert_eq!(sse.next().unwrap(), Some("first"));
    let started = Instant::now();
    let canceller = cancel_later(&cancel);
    let e = sse.next().expect_err("被取消");
    assert!(started.elapsed() < Duration::from_secs(5), "没有等读的时限");
    assert_ne!(e.kind(), ErrorKind::Interrupted);
    assert!(matches!(Error::from(e), Error::Cancelled));
    canceller.join().unwrap();
    // 取消过的 Cancel 再拿来发，马上是取消。
    assert!(matches!(
        go(&client, &server.url("/"), &cancel),
        Err(Error::Cancelled)
    ));
    assert_eq!(server.conns(), 1);
}

#[test]
fn cancel_a_read_until_close_body() {
    // 读到关的正文：被关掉的连接读出 0，也要报取消，不能当读完了。
    let server = Server::plain(|s, ctx| {
        ctx.request(s);
        s.write_all(b"HTTP/1.1 200 OK\r\n\r\nsome").unwrap();
        wait_close(s);
    });
    let cancel = Cancel::new();
    let mut response = go(&client(), &server.url("/"), &cancel).unwrap();
    let canceller = cancel_later(&cancel);
    let mut all = String::new();
    let e = response.read_to_string(&mut all).unwrap_err();
    assert!(matches!(Error::from(e), Error::Cancelled));
    canceller.join().unwrap();
}

#[test]
fn cancel_while_waiting_for_the_head_and_the_handshake() {
    let plain = Server::plain(|s, ctx| {
        ctx.request(s);
        wait_close(s);
    });
    let silent = Server::plain(|s, _| wait_close(s));
    let tls_url = Url::parse(&format!("https://localhost:{}/", silent.addr.port())).unwrap();
    for url in [plain.url("/"), tls_url] {
        let cancel = Cancel::new();
        let canceller = cancel_later(&cancel);
        let started = Instant::now();
        let e = go(&client(), &url, &cancel).err().expect("被取消");
        assert!(matches!(e, Error::Cancelled), "{url:?}: {e:?}");
        assert!(started.elapsed() < Duration::from_secs(5));
        canceller.join().unwrap();
    }
}

#[test]
fn cancelled_before_sending() {
    let server = Server::plain(|s, _| wait_close(s));
    let cancel = Cancel::new();
    cancel.cancel();
    assert!(cancel.is_cancelled());
    assert!(matches!(
        go(&client(), &server.url("/"), &cancel),
        Err(Error::Cancelled)
    ));
    assert_eq!(server.conns(), 0);
}

#[test]
fn cancelling_after_a_finished_request_leaves_the_idle_connection_alone() {
    let server = Server::tls(
        server_tls(&certs().good),
        crate::support::always("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"),
    );
    let client = client();
    let url = Url::parse(&format!("https://localhost:{}/", server.addr.port())).unwrap();
    let cancel = Cancel::new();
    let response = go(&client, &url, &cancel).unwrap();
    assert_eq!(text(response).unwrap(), "ok");
    cancel.cancel();
    // 那条连接已经放回池子，不再归这个 Cancel 管：换一个 Cancel 接着用它。
    assert_eq!(
        text(go(&client, &url, &Cancel::new()).unwrap()).unwrap(),
        "ok"
    );
    assert_eq!(server.conns(), 1);
}

#[test]
fn an_old_response_dropped_late_does_not_disarm_the_next_request() {
    let server = Server::plain(|s, ctx| {
        ctx.request(s);
        s.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\nx\r\n")
            .unwrap();
        wait_close(s);
    });
    let client = client().read_timeout(Duration::from_secs(60));
    let cancel = Cancel::new();
    let old = go(&client, &server.url("/"), &cancel).unwrap();
    let mut new = go(&client, &server.url("/"), &cancel).unwrap();
    // 先发的回应在后发的请求开始以后才扔掉：不能把后一个请求的连接从 Cancel 里拿掉。
    drop(old);
    let mut x = [0u8; 1];
    new.read_exact(&mut x).unwrap();
    let canceller = cancel_later(&cancel);
    let started = Instant::now();
    let e = new.read(&mut x).unwrap_err();
    assert!(matches!(Error::from(e), Error::Cancelled));
    assert!(started.elapsed() < Duration::from_secs(5), "取消没有打断读");
    canceller.join().unwrap();
}
