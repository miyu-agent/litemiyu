//! 代理：CONNECT 隧道、被拒、明文目标的绝对网址、回环直连。
//!
//! 目标的主机名 `lm2-target.test` 不解析：经代理时由假代理把隧道接到本机的服务器上；直连的测试不用它（免得去问外面的
//! DNS）。`NO_PROXY` 的各种写法在 `src/proxy/tests.rs` 里测（发请求选代理只走那一个函数）。

use std::io::{self, Write};
use std::net::{Shutdown, SocketAddr, TcpListener};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use lm2_net::{Client, Error, Proxies, Url};

use crate::support::{Server, certs, client_tls, dial, get, read_request, server_tls, text};

struct FakeProxy {
    addr: SocketAddr,
    conns: Arc<AtomicUsize>,
    heads: Arc<Mutex<Vec<String>>>,
}

/// 假代理：收到 `CONNECT` 的，`answer` 是 `None` 时答 200 并把隧道接到 `target`，不然答 `answer`；别的请求都答 `answer`。
fn fake_proxy(answer: Option<&'static str>, target: Option<SocketAddr>) -> FakeProxy {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let conns = Arc::new(AtomicUsize::new(0));
    let heads = Arc::new(Mutex::new(Vec::new()));
    let (count, log) = (Arc::clone(&conns), Arc::clone(&heads));
    thread::spawn(move || {
        for tcp in listener.incoming() {
            let Ok(mut tcp) = tcp else { continue };
            count.fetch_add(1, Ordering::SeqCst);
            let log = Arc::clone(&log);
            thread::spawn(move || {
                while let Some(req) = read_request(&mut tcp) {
                    log.lock().unwrap().push(req.head.clone());
                    match (req.head.starts_with("CONNECT "), answer, target) {
                        (true, None, Some(target)) => {
                            tcp.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                                .unwrap();
                            let up = dial(target);
                            let (mut down_r, mut up_w) =
                                (tcp.try_clone().unwrap(), up.try_clone().unwrap());
                            let pump = thread::spawn(move || {
                                // 一边断了另一边跟着关；拷的错只是连接断了，不用管。
                                let _ = io::copy(&mut down_r, &mut up_w);
                                let _ = up_w.shutdown(Shutdown::Write);
                            });
                            let (mut up_r, mut down_w) = (up, tcp);
                            // 同上：拷到一边断了为止，错只是断了。
                            let _ = io::copy(&mut up_r, &mut down_w);
                            let _ = down_w.shutdown(Shutdown::Both);
                            pump.join().unwrap();
                            return;
                        }
                        (_, Some(answer), _) => tcp.write_all(answer.as_bytes()).unwrap(),
                        _ => return,
                    }
                }
            });
        }
    });
    FakeProxy { addr, conns, heads }
}

fn via(proxy: &FakeProxy, var: &str, userinfo: &str) -> Client {
    let value = format!("http://{userinfo}{}", proxy.addr);
    let var = var.to_owned();
    Client::new(
        client_tls(),
        Proxies::from_lookup(&move |name| (name == var).then(|| value.clone())),
    )
}

fn tls_target() -> Server {
    Server::tls(server_tls(&certs().good), |s, ctx| {
        while ctx.request(s).is_some() {
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\ntunnelled")
                .unwrap();
            s.flush().unwrap();
        }
    })
}

#[test]
fn https_goes_through_connect_with_basic_auth() {
    let target = tls_target();
    let proxy = fake_proxy(None, Some(target.addr));
    let client = via(&proxy, "HTTPS_PROXY", "user:pass@");
    let url = Url::parse("https://lm2-target.test:8443/v1/x").unwrap();
    assert_eq!(text(get(&client, &url).unwrap()).unwrap(), "tunnelled");
    assert_eq!(text(get(&client, &url).unwrap()).unwrap(), "tunnelled");
    assert_eq!(
        (proxy.conns.load(Ordering::SeqCst), target.conns()),
        (1, 1),
        "隧道复用"
    );
    let heads = proxy.heads.lock().unwrap().clone();
    assert_eq!(
        heads,
        [
            "CONNECT lm2-target.test:8443 HTTP/1.1\r\nHost: lm2-target.test:8443\r\nProxy-Authorization: Basic dXNlcjpwYXNz\r\n\r\n"
        ]
    );
    // 隧道里的请求不带代理的认证，Host 是目标。
    let inner = &target.heads()[0];
    assert!(
        inner.starts_with("GET /v1/x HTTP/1.1\r\nHost: lm2-target.test:8443\r\n"),
        "{inner}"
    );
    assert!(!inner.contains("Proxy-Authorization"));
}

#[test]
fn https_through_connect_on_default_port() {
    let target = tls_target();
    let proxy = fake_proxy(None, Some(target.addr));
    let client = via(&proxy, "ALL_PROXY", "");
    let url = Url::parse("https://lm2-target.test/").unwrap();
    assert_eq!(text(get(&client, &url).unwrap()).unwrap(), "tunnelled");
    let heads = proxy.heads.lock().unwrap().clone();
    assert_eq!(
        heads,
        ["CONNECT lm2-target.test:443 HTTP/1.1\r\nHost: lm2-target.test:443\r\n\r\n"]
    );
    assert!(target.heads()[0].contains("\r\nHost: lm2-target.test\r\n"));
}

#[test]
fn refused_connect_is_a_connect_error() {
    for (answer, code) in [
        (
            "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic\r\nContent-Length: 0\r\n\r\n",
            "407",
        ),
        (
            "HTTP/1.1 403 Forbidden\r\nContent-Length: 6\r\n\r\nnope!!",
            "403",
        ),
    ] {
        let proxy = fake_proxy(Some(answer), None);
        let client = via(&proxy, "HTTPS_PROXY", "user:hunter2@");
        let url = Url::parse("https://lm2-target.test/").unwrap();
        let e = get(&client, &url).err().expect("代理不让");
        assert!(matches!(e, Error::Connect(_)), "{e:?}");
        let shown = format!("{e} {e:?}");
        assert!(shown.contains(code), "{shown}");
        assert!(
            !shown.contains("hunter2") && !shown.contains("dXNlcjpodW50ZXIy"),
            "{shown}"
        );
    }
}

#[test]
fn http_target_uses_absolute_form() {
    let proxy = fake_proxy(
        Some("HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nproxied"),
        None,
    );
    let client = via(&proxy, "HTTP_PROXY", "u%20x:p@");
    let url = Url::parse("http://lm2-target.test:8080/p?q=1").unwrap();
    assert_eq!(text(get(&client, &url).unwrap()).unwrap(), "proxied");
    assert_eq!(text(get(&client, &url).unwrap()).unwrap(), "proxied");
    assert_eq!(proxy.conns.load(Ordering::SeqCst), 1);
    let heads = proxy.heads.lock().unwrap().clone();
    // base64("u x:p")
    let want = "GET http://lm2-target.test:8080/p?q=1 HTTP/1.1\r\nHost: lm2-target.test:8080\r\nProxy-Authorization: Basic dSB4OnA=\r\n\r\n";
    assert_eq!(heads, [want, want]);
}

#[test]
fn loopback_targets_skip_the_proxy() {
    let target = Server::plain(crate::support::always(
        "HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\ndirect",
    ));
    let proxy = fake_proxy(Some("HTTP/1.1 500 No\r\nContent-Length: 0\r\n\r\n"), None);
    // 回环地址不走代理，哪怕设了 ALL_PROXY。
    let client = via(&proxy, "ALL_PROXY", "");
    assert_eq!(
        text(get(&client, &target.url("/")).unwrap()).unwrap(),
        "direct"
    );
    let url = Url::parse(&format!("http://localhost:{}/", target.addr.port())).unwrap();
    assert_eq!(text(get(&client, &url).unwrap()).unwrap(), "direct");
    assert_eq!(proxy.conns.load(Ordering::SeqCst), 0);
}
