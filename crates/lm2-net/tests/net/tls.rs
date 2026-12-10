//! TLS：握手、ALPN、复用、证书不对、对方不发 close_notify 就关。

use std::io::{ErrorKind, Write};
use std::sync::{Arc, Mutex};

use lm2_net::{Client, Error, Proxies, Url};
use rustls::ServerConnection;

use crate::support::{Server, certs, client, client_tls, get, server_tls, text};

fn https(server: &Server, host: &str) -> Url {
    Url::parse(&format!("https://{host}:{}/x", server.addr.port())).unwrap()
}

#[test]
fn chunked_over_tls_with_reuse_and_alpn() {
    let server = Server::tls(server_tls(&certs().good), |s, ctx| {
        while ctx.request(s).is_some() {
            s.write_all(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n",
            )
            .unwrap();
            s.flush().unwrap();
        }
    });
    let client = client();
    for host in ["localhost", "localhost", "127.0.0.1"] {
        assert_eq!(
            text(get(&client, &https(&server, host)).unwrap()).unwrap(),
            "abc"
        );
    }
    // localhost 和 127.0.0.1 是两个主机，各一条连接。
    assert_eq!(server.conns(), 2);
    assert!(server.heads()[0].contains(&format!("\r\nHost: localhost:{}\r\n", server.addr.port())));
}

#[test]
fn alpn_is_http11_even_if_the_caller_set_another() {
    let mut config = (*server_tls(&certs().good)).clone();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let server = Server::tls(Arc::new(config), move |s, ctx| {
        if ctx.request(s).is_some() {
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .unwrap();
            s.flush().unwrap();
        }
    });
    let mut caller = (*client_tls()).clone();
    caller.alpn_protocols = vec![b"h2".to_vec()];
    let client = Client::new(Arc::new(caller), Proxies::none());
    // 客户端要是照调用的一方说了 h2，服务器会选 h2，回的就不是 HTTP/1.1 了；这里读得出 HTTP/1.1 的回应。
    assert_eq!(
        get(&client, &https(&server, "localhost")).unwrap().status,
        200
    );
}

#[test]
fn server_sees_alpn_http11() {
    let alpn = Arc::new(Mutex::new(None));
    let record = Arc::clone(&alpn);
    let config = server_tls(&certs().good);
    // 自己起一个 TLS 服务器：要在握手后看连接上的 ALPN。
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        let mut stream = rustls::StreamOwned::new(ServerConnection::new(config).unwrap(), tcp);
        crate::support::read_request(&mut stream).unwrap();
        *record.lock().unwrap() = stream.conn.alpn_protocol().map(<[u8]>::to_vec);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
        stream.flush().unwrap();
    });
    let url = Url::parse(&format!("https://localhost:{port}/")).unwrap();
    assert_eq!(get(&client(), &url).unwrap().status, 200);
    assert_eq!(alpn.lock().unwrap().as_deref(), Some(&b"http/1.1"[..]));
}

#[test]
fn wrong_certificates_are_tls_errors() {
    let stranger = Server::tls(server_tls(&certs().stranger), |s, ctx| {
        ctx.request(s);
    });
    let e = get(&client(), &https(&stranger, "localhost"))
        .err()
        .expect("不认识的 CA");
    assert!(matches!(e, Error::Tls(_)), "{e:?}");

    let wrong_name = Server::tls(server_tls(&certs().wrong_name), |s, ctx| {
        ctx.request(s);
    });
    let e = get(&client(), &https(&wrong_name, "localhost"))
        .err()
        .expect("名字对不上");
    assert!(matches!(e, Error::Tls(_)), "{e:?}");
    assert_eq!(stranger.conns() + wrong_name.conns(), 2);
}

#[test]
fn read_until_close_without_close_notify_is_fine() {
    let server = Server::tls(server_tls(&certs().good), |s, ctx| {
        if ctx.request(s).is_some() {
            s.write_all(b"HTTP/1.1 200 OK\r\n\r\nto the end").unwrap();
            s.flush().unwrap();
        }
        // 直接扔掉连接：不发 close_notify。
    });
    assert_eq!(
        text(get(&client(), &https(&server, "localhost")).unwrap()).unwrap(),
        "to the end"
    );
}

#[test]
fn read_until_close_with_close_notify_is_fine() {
    // 要拿到服务器那边的 `conn` 发 close_notify，自己起服务器。
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let config = server_tls(&certs().good);
    std::thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        let mut stream = rustls::StreamOwned::new(ServerConnection::new(config).unwrap(), tcp);
        crate::support::read_request(&mut stream).unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\n\r\nnotified")
            .unwrap();
        stream.conn.send_close_notify();
        stream.flush().unwrap();
    });
    let url = Url::parse(&format!("https://localhost:{port}/")).unwrap();
    assert_eq!(text(get(&client(), &url).unwrap()).unwrap(), "notified");
}

#[test]
fn truncated_tls_bodies_are_errors() {
    for answer in [
        "HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\nshort",
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n",
    ] {
        let server = Server::tls(server_tls(&certs().good), move |s, ctx| {
            if ctx.request(s).is_some() {
                s.write_all(answer.as_bytes()).unwrap();
                s.flush().unwrap();
            }
        });
        let e = text(get(&client(), &https(&server, "localhost")).unwrap()).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::UnexpectedEof, "{answer:?}: {e}");
    }
}

#[test]
fn plain_server_behind_https_url_is_an_error() {
    let server = Server::plain(|s, _| {
        s.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").unwrap();
        crate::support::wait_close(s);
    });
    let url = Url::parse(&format!("https://localhost:{}/", server.addr.port())).unwrap();
    let e = get(&client(), &url).err().expect("对方不说 TLS");
    assert!(matches!(e, Error::Tls(_)), "{e:?}");
}

/// 会话恢复的缓存改小了（`lm2_net::resuming`，记 8 台）照旧能恢复：同一份配置连同一台两次，第二次是恢复的握手；两台各记各的。
#[test]
fn a_small_session_cache_still_resumes() {
    let config = server_tls(&certs().good);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let kinds = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&kinds);
    let serve = move || {
        for tcp in listener.incoming() {
            let Ok(tcp) = tcp else { return };
            let conn = ServerConnection::new(Arc::clone(&config)).unwrap();
            let mut stream = rustls::StreamOwned::new(conn, tcp);
            if crate::support::read_request(&mut stream).is_none() {
                continue;
            }
            record.lock().unwrap().push(stream.conn.handshake_kind());
            let reply = b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";
            let _ = stream.write_all(reply);
            stream.conn.send_close_notify();
            let _ = stream.flush();
        }
    };
    std::thread::Builder::new().spawn(serve).unwrap();
    let caller = Arc::new(lm2_net::resuming((*client_tls()).clone()));
    // 每次一个新的客户端（连接不复用），共用一份配置（会话缓存在配置里）。
    let once = |host: &str| {
        let url = Url::parse(&format!("https://{host}:{port}/")).unwrap();
        let client = Client::new(Arc::clone(&caller), Proxies::none());
        assert_eq!(get(&client, &url).unwrap().status, 200);
    };
    for host in [
        "localhost",
        "localhost",
        "127.0.0.1",
        "127.0.0.1",
        "localhost",
    ] {
        once(host);
    }
    let resumed = Some(rustls::HandshakeKind::Resumed);
    let full = Some(rustls::HandshakeKind::Full);
    assert_eq!(
        kinds.lock().unwrap()[..],
        [full, resumed, full, resumed, resumed],
        "同一台第二次起是恢复的握手"
    );
}

/// `Client::later`（2026-12-04 帮手一百三十九）：只连 HTTP 明文的一次都不造 TLS 的配置（不读根证书）；头一次连 HTTPS 才造，
/// 造过的留着用；造不成的报 TLS 出错、带着原话，下一次再造。
#[test]
fn a_later_client_makes_its_tls_only_for_https() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let plain = Server::plain(crate::support::always(
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    ));
    let secure = Server::tls(server_tls(&certs().good), |s, ctx| {
        while ctx.request(s).is_some() {
            s.write_all("HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\n安全".as_bytes())
                .unwrap();
            s.flush().unwrap();
        }
    });
    let made = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&made);
    let client = Client::later(
        move || {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(client_tls())
        },
        Proxies::none(),
    );
    for _ in 0..3 {
        assert_eq!(text(get(&client, &plain.url("/x")).unwrap()).unwrap(), "ok");
    }
    assert_eq!(made.load(Ordering::SeqCst), 0, "只连 HTTP 的不造");
    for host in ["localhost", "127.0.0.1"] {
        assert_eq!(
            text(get(&client, &https(&secure, host)).unwrap()).unwrap(),
            "安全"
        );
    }
    assert_eq!(
        made.load(Ordering::SeqCst),
        1,
        "头一次连 HTTPS 造一次，之后留着用"
    );

    let tries = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&tries);
    let broken = Client::later(
        move || {
            count.fetch_add(1, Ordering::SeqCst);
            Err("找不到系统的证书库😀".to_owned())
        },
        Proxies::none(),
    );
    for _ in 0..2 {
        match get(&broken, &https(&secure, "localhost")) {
            Err(Error::Tls(why)) => assert_eq!(why, "找不到系统的证书库😀"),
            other => panic!("要报 TLS 出错：{:?}", other.map(|r| r.status)),
        }
    }
    assert_eq!(tries.load(Ordering::SeqCst), 2, "造不成的下一次再造");
    assert_eq!(text(get(&broken, &plain.url("/x")).unwrap()).unwrap(), "ok");
}
