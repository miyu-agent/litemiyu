//! 假服务器自己的测试：回的字节逐个比、记下的请求、停住、断开、等、闸、列模型不占剧本。

use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use super::{Piece, Reply, Server};

/// 客户端读的时候最多等多久：等不到的当服务器卡住了，测试红。
const READ_LIMIT: Duration = Duration::from_secs(10);

fn connect(server: &Server) -> TcpStream {
    let address = server
        .base_url
        .strip_prefix("http://")
        .and_then(|rest| rest.strip_suffix("/v1"))
        .expect("地址是 http://<主机:端口>/v1");
    let socket = TcpStream::connect(address).expect("连得上");
    socket
        .set_read_timeout(Some(READ_LIMIT))
        .expect("设得了读的时限");
    socket
}

/// 发一个带 `body` 的 POST（照 `Content-Length`）。
fn post(socket: &mut TcpStream, path: &str, body: &[u8]) {
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    socket.write_all(head.as_bytes()).expect("写得进");
    socket.write_all(body).expect("写得进");
}

/// 读到对方关掉为止。
fn read_all(socket: &mut TcpStream) -> Vec<u8> {
    let mut all = Vec::new();
    socket.read_to_end(&mut all).expect("读得完");
    all
}

/// 读到有 `needle` 为止（不等对方关）。
fn read_until(socket: &mut TcpStream, needle: &[u8]) -> Vec<u8> {
    let mut all = Vec::new();
    let mut buffer = [0u8; 1024];
    while !all.windows(needle.len()).any(|w| w == needle) {
        let n = socket.read(&mut buffer).expect("读得到");
        assert!(n > 0, "没读到就关了：{:?}", String::from_utf8_lossy(&all));
        all.extend_from_slice(&buffer[..n]);
    }
    all
}

#[test]
fn a_stream_reply_is_these_exact_bytes_closed_at_the_end() {
    let server = Server::start(vec![Reply::stream(vec![
        Piece::Bytes(b"data: {\"a\":1}\n\n".to_vec()),
        Piece::Bytes(b"data: [DONE]\n\n".to_vec()),
    ])]);
    let mut socket = connect(&server);
    post(&mut socket, "/v1/chat/completions", b"{}");
    let got = read_all(&mut socket);
    assert_eq!(
        String::from_utf8(got).expect("UTF-8"),
        "HTTP/1.1 200 X\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
         data: {\"a\":1}\n\ndata: [DONE]\n\n"
    );
    server.wait_closed(1);
}

#[test]
fn an_error_reply_carries_its_status_headers_and_body() {
    let server = Server::start(vec![
        Reply::error(
            401,
            &[("Content-Type", "application/json"), ("Retry-After", "3")],
            r#"{"error":{"message":"Invalid API key"}}"#,
        ),
        Reply::error(500, &[], "boom"),
    ]);
    let mut first = connect(&server);
    post(&mut first, "/v1/chat/completions", b"{}");
    assert_eq!(
        String::from_utf8(read_all(&mut first)).expect("UTF-8"),
        "HTTP/1.1 401 X\r\nContent-Type: application/json\r\nRetry-After: 3\r\nConnection: close\r\n\r\n\
         {\"error\":{\"message\":\"Invalid API key\"}}"
    );
    let mut second = connect(&server);
    post(&mut second, "/v1/chat/completions", b"{}");
    assert_eq!(
        read_all(&mut second),
        b"HTTP/1.1 500 X\r\nConnection: close\r\n\r\nboom"
    );
}

#[test]
fn requests_are_kept_whole_in_order_with_headers_found_by_any_case() {
    let server = Server::start(vec![Reply::stream(Vec::new()), Reply::stream(Vec::new())]);
    // 请求体比一次读的 4096 字节大、分两次写到：照 `Content-Length` 读全。
    let big: Vec<u8> = "中文和 ascii 混着".repeat(2000).into_bytes();
    let mut first = connect(&server);
    let head = format!(
        "POST /v1/chat/completions?x=1 HTTP/1.1\r\nAuthorization: Bearer sk-test\r\ncontent-length: {}\r\n\r\n",
        big.len()
    );
    first.write_all(head.as_bytes()).expect("写得进");
    first.write_all(&big[..100]).expect("写得进");
    first.flush().expect("写得进");
    std::thread::sleep(Duration::from_millis(50));
    first.write_all(&big[100..]).expect("写得进");
    read_all(&mut first);
    let mut second = connect(&server);
    post(&mut second, "/v1/second", b"two");
    read_all(&mut second);
    let received = server.received();
    assert_eq!(received.len(), 2);
    assert_eq!(received[0].method, "POST");
    assert_eq!(received[0].path, "/v1/chat/completions?x=1");
    assert_eq!(received[0].body, big);
    assert_eq!(received[0].header("AUTHORIZATION"), Some("Bearer sk-test"));
    assert_eq!(
        received[0].header("Content-Length"),
        Some(big.len().to_string().as_str())
    );
    assert_eq!(received[0].header("x-missing"), None);
    assert_eq!(received[1].path, "/v1/second");
    assert_eq!(received[1].body, b"two");
}

#[test]
fn a_stall_keeps_the_connection_open_and_silent_until_the_other_side_leaves() {
    let server = Server::start(vec![Reply::stream(vec![
        Piece::Bytes(b"data: before\n\n".to_vec()),
        Piece::Stall,
        Piece::Bytes(b"data: never\n\n".to_vec()),
    ])]);
    let mut socket = connect(&server);
    post(&mut socket, "/v1/chat/completions", b"{}");
    let got = read_until(&mut socket, b"data: before\n\n");
    assert!(got.starts_with(b"HTTP/1.1 200 X\r\n"));
    server.wait_stalled(1);
    // 停住了：不再写，也不关。
    socket
        .set_read_timeout(Some(Duration::from_millis(300)))
        .expect("设得了读的时限");
    let mut buffer = [0u8; 64];
    match socket.read(&mut buffer) {
        Err(error) => assert!(
            matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut),
            "{error}"
        ),
        Ok(n) => panic!(
            "停住的连接不该再写、不该关：读到 {n} 个字节 {:?}",
            &buffer[..n]
        ),
    }
    // 这一头关了，那一头才收。
    socket.shutdown(Shutdown::Both).expect("关得了");
    server.wait_closed(1);
}

#[test]
#[should_panic(expected = "五秒内没有连接停住")]
fn waiting_for_a_stall_that_never_comes_fails_after_five_seconds() {
    let server = Server::start(Vec::new());
    server.wait_stalled(1);
}

#[test]
fn a_drop_cuts_the_body_where_it_stands() {
    let server = Server::start(vec![Reply::stream(vec![
        Piece::Bytes(br#"data: {"choices":[{"index":0,"delta":{"content":"half"#.to_vec()),
        Piece::Drop,
        Piece::Bytes(b"rest".to_vec()),
    ])]);
    let mut socket = connect(&server);
    post(&mut socket, "/v1/chat/completions", b"{}");
    let got = String::from_utf8(read_all(&mut socket)).expect("UTF-8");
    assert!(
        got.ends_with(r#"data: {"choices":[{"index":0,"delta":{"content":"half"#),
        "{got}"
    );
    server.wait_closed(1);
}

#[test]
fn a_wait_pauses_the_body_and_a_leading_hold_pauses_the_head() {
    let server = Server::start(vec![
        Reply::stream(vec![
            Piece::Bytes(b"one".to_vec()),
            Piece::Wait(Duration::from_millis(300)),
            Piece::Bytes(b"two".to_vec()),
        ]),
        Reply::stream(vec![
            Piece::HoldHead(Duration::from_millis(300)),
            Piece::Bytes(b"late".to_vec()),
            // 不在最前面的不算数。
            Piece::HoldHead(Duration::from_secs(30)),
        ]),
    ]);
    let mut socket = connect(&server);
    post(&mut socket, "/v1/chat/completions", b"{}");
    read_until(&mut socket, b"one");
    let started = Instant::now();
    let rest = read_all(&mut socket);
    assert_eq!(rest, b"two");
    assert!(started.elapsed() >= Duration::from_millis(250));

    let mut held = connect(&server);
    post(&mut held, "/v1/chat/completions", b"{}");
    let started = Instant::now();
    // 回应的头和 `late` 可能在同一段里到（机器忙的时候常见）：读到头时多读进来的那些要接上，不能扔。
    let mut whole = read_until(&mut held, b"HTTP/1.1");
    assert!(started.elapsed() >= Duration::from_millis(250));
    whole.extend(read_all(&mut held));
    assert!(
        whole.ends_with(b"late"),
        "{:?}",
        String::from_utf8_lossy(&whole)
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "后面那个不算数"
    );
}

#[test]
fn a_gate_lets_connections_through_only_together() {
    let gate = Arc::new(Barrier::new(2));
    let gated = |text: &[u8]| {
        Reply::stream(vec![
            Piece::Gate(Arc::clone(&gate)),
            Piece::Bytes(text.to_vec()),
        ])
    };
    let server = Server::start(vec![gated(b"first"), gated(b"second")]);
    let mut first = connect(&server);
    post(&mut first, "/v1/chat/completions", b"{}");
    // 只有一个连接到了闸：响应头写了，后面的出不来。
    read_until(&mut first, b"\r\n\r\n");
    first
        .set_read_timeout(Some(Duration::from_millis(300)))
        .expect("设得了读的时限");
    let mut buffer = [0u8; 16];
    assert!(first.read(&mut buffer).is_err(), "闸前出不来");
    first
        .set_read_timeout(Some(READ_LIMIT))
        .expect("设得了读的时限");
    let mut second = connect(&server);
    post(&mut second, "/v1/chat/completions", b"{}");
    assert!(read_all(&mut second).ends_with(b"second"));
    assert_eq!(read_all(&mut first), b"first");
}

#[test]
fn start_takes_only_as_many_connections_as_replies_in_their_order() {
    let server = Server::start(vec![
        Reply::stream(vec![Piece::Bytes(b"A".to_vec())]),
        Reply::stream(vec![Piece::Bytes(b"B".to_vec())]),
    ]);
    for want in [b"A", b"B"] {
        let mut socket = connect(&server);
        post(&mut socket, "/v1/chat/completions", b"{}");
        assert!(read_all(&mut socket).ends_with(want));
    }
    server.wait_closed(2);
    // 剧本用完，监听的关了：再连连不上，或者连上了什么都读不到。
    std::thread::sleep(Duration::from_millis(100));
    let address = server
        .base_url
        .trim_start_matches("http://")
        .trim_end_matches("/v1")
        .to_string();
    if let Ok(mut socket) = TcpStream::connect(address) {
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("设得了读的时限");
        let mut buffer = [0u8; 16];
        drop(socket.write_all(b"GET / HTTP/1.1\r\n\r\n"));
        assert!(!matches!(socket.read(&mut buffer), Ok(n) if n > 0));
    }
}

#[test]
fn listing_answers_model_gets_without_eating_the_script() {
    let models = Reply::error(
        200,
        &[("Content-Type", "application/json")],
        r#"{"data":[]}"#,
    );
    let server = Server::start_listing(
        vec![Reply::stream(vec![Piece::Bytes(
            b"data: talk\n\n".to_vec(),
        )])],
        models,
    );
    let mut listing = connect(&server);
    listing
        .write_all(b"GET /v1/models HTTP/1.1\r\nHost: x\r\n\r\n")
        .expect("写得进");
    assert_eq!(
        String::from_utf8(read_all(&mut listing)).expect("UTF-8"),
        "HTTP/1.1 200 X\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"data\":[]}"
    );
    let mut talk = connect(&server);
    post(&mut talk, "/v1/chat/completions", b"{\"m\":1}");
    assert!(read_all(&mut talk).ends_with(b"data: talk\n\n"));
    // 剧本用完的：记下请求，不回就关。
    let mut extra = connect(&server);
    post(&mut extra, "/v1/chat/completions", b"{\"m\":2}");
    assert!(read_all(&mut extra).is_empty());
    server.wait_closed(3);
    let received = server.received();
    let seen: Vec<(&str, &str, &[u8])> = received
        .iter()
        .map(|r| (r.method.as_str(), r.path.as_str(), r.body.as_slice()))
        .collect();
    assert_eq!(
        seen,
        [
            ("GET", "/v1/models", &b""[..]),
            ("POST", "/v1/chat/completions", &b"{\"m\":1}"[..]),
            ("POST", "/v1/chat/completions", &b"{\"m\":2}"[..]),
        ]
    );
}
