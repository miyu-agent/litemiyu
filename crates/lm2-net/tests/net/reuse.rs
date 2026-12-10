//! 复用空着的连接（清单乙 3，2026-11-28 帮手八十一）：拿出来以前先看一眼对方关没关，关了的换新的；请求写完以后才断的不重发。
//!
//! 原来这里有一条 `idle_connection_closed_by_peer_is_resent_once`：空着的连接被对方关了，请求照样写上去，读回应时断了再换一条
//! 新连接重发。现在改成 [`idle_connection_closed_by_peer_is_dropped_before_sending`]：结果一样（换了新连接、正文发了一遍），可
//! 那条死了的连接在写请求以前就认出来扔掉了，请求只写了一次。改它是因为「写完以后断了就重发」会把对方已经收下、开始算的请求
//! 再发一遍（可能计两遍费），这一条不再重发（[`a_request_written_in_full_is_not_resent`]）。

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use lm2_net::Error;

use crate::support::{Server, client, get, send, text};

#[test]
fn idle_connection_closed_by_peer_is_dropped_before_sending() {
    let posts = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&posts);
    let server = Server::plain(move |s, ctx| {
        while let Some(req) = ctx.request(s) {
            if req.head.starts_with("POST") {
                seen.fetch_add(1, Ordering::SeqCst);
            }
            let answer = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                req.body.len() + 1
            );
            s.write_all(answer.as_bytes()).unwrap();
            s.write_all(&[b'0' + ctx.index as u8]).unwrap();
            s.write_all(&req.body).unwrap();
            if ctx.index == 0 {
                // 第一条连接答完一个就关：客户端那边它还空着放在池子里。
                return;
            }
        }
    });
    let client = client();
    assert_eq!(text(get(&client, &server.url("/")).unwrap()).unwrap(), "0");
    thread::sleep(Duration::from_millis(100));
    let body = "再来一次：中文🙂".as_bytes();
    let response = send(&client, "POST", &server.url("/"), &[], Some(body)).unwrap();
    assert_eq!(
        text(response).unwrap(),
        format!("1{}", "再来一次：中文🙂"),
        "换了新连接"
    );
    assert_eq!(server.conns(), 2);
    assert_eq!(posts.load(Ordering::SeqCst), 1, "请求只发了一遍");
}

/// 复用的连接上请求写完了、对方收下以后才断（负载均衡器在模型想到一半时切断这类）：不悄悄重发，照出错交回 💸。
#[test]
fn a_request_written_in_full_is_not_resent() {
    let posts = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&posts);
    let server = Server::plain(move |s, ctx| {
        while let Some(req) = ctx.request(s) {
            if req.head.starts_with("POST") {
                // 收下了，一个字没回就断。
                seen.fetch_add(1, Ordering::SeqCst);
                return;
            }
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                .unwrap();
        }
    });
    let client = client();
    assert_eq!(text(get(&client, &server.url("/")).unwrap()).unwrap(), "ok");
    let result = send(
        &client,
        "POST",
        &server.url("/"),
        &[],
        Some("算一次 🧮".as_bytes()),
    );
    assert!(
        matches!(&result, Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof),
        "{:?}",
        result.err()
    );
    // 给服务器一点时间：原来重发的那一次要再连一次。
    thread::sleep(Duration::from_millis(200));
    assert_eq!(posts.load(Ordering::SeqCst), 1, "只收到一遍");
    assert_eq!(server.conns(), 1, "没有为重发再连");
}

/// 空着的连接还活着的照常复用（看一眼不会把它弄坏）。
#[test]
fn a_live_idle_connection_is_still_reused() {
    let server = Server::plain(|s, ctx| {
        while let Some(req) = ctx.request(s) {
            let answer = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                req.body.len()
            );
            s.write_all(answer.as_bytes()).unwrap();
            s.write_all(&req.body).unwrap();
        }
    });
    let client = client();
    for word in ["一", "二🙂", "三"] {
        let got = send(
            &client,
            "POST",
            &server.url("/"),
            &[],
            Some(word.as_bytes()),
        )
        .unwrap();
        assert_eq!(text(got).unwrap(), word);
    }
    assert_eq!(server.conns(), 1);
}
