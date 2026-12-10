//! 明文的 HTTP/1.1：三种正文、1xx、复用、断了重发、头注入。

use std::io::{BufRead, Read, Write};
use std::thread;
use std::time::Duration;

use lm2_net::{Body, Cancel, Error, Request, Url};

use crate::support::{Server, always, client, get, send, text};

#[test]
fn fixed_length_and_reuse() {
    let server = Server::plain(always(
        "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-Thing: a b\r\n\r\nhello",
    ));
    let client = client();
    let url = server.url("/a?b=1");
    for _ in 0..3 {
        let response = send(
            &client,
            "GET",
            &url,
            &[("Authorization", "Bearer k"), ("Host", "evil")],
            None,
        )
        .unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.header("x-THING"), Some("a b"));
        assert_eq!(response.header("content-length"), Some("5"));
        assert_eq!(text(response).unwrap(), "hello");
    }
    assert_eq!(server.conns(), 1, "三个请求用的是同一条连接");
    let head = &server.heads()[0];
    let want = format!(
        "GET /a?b=1 HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer k\r\n\r\n",
        server.addr
    );
    assert_eq!(
        head, &want,
        "调用的一方给的 Host 不写，GET 不带 Content-Length、Connection"
    );
}

#[test]
fn chunked_with_extensions_and_trailers_then_reuse() {
    let server = Server::plain(always(concat!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n",
        "5;ext=1\r\nhello\r\n",
        "6 ; name=\"v\"\r\n world\r\n",
        "A\r\n0123456789\r\n",
        "0;last\r\nX-Trailer: t\r\nY: u\r\n\r\n",
    )));
    let client = client();
    for _ in 0..3 {
        assert_eq!(
            text(get(&client, &server.url("/")).unwrap()).unwrap(),
            "hello world0123456789"
        );
    }
    // 尾部的头和空行读掉了，连接才能接着用。
    assert_eq!(server.conns(), 1);
}

#[test]
fn chunked_dribbled_one_byte_at_a_time() {
    let answer =
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n";
    let server = Server::plain(move |s, ctx| {
        while ctx.request(s).is_some() {
            for b in answer.as_bytes() {
                s.write_all(&[*b]).unwrap();
                s.flush().unwrap();
                thread::sleep(Duration::from_micros(200));
            }
        }
    });
    let client = client();
    assert_eq!(
        text(get(&client, &server.url("/")).unwrap()).unwrap(),
        "abcde"
    );
    assert_eq!(
        text(get(&client, &server.url("/")).unwrap()).unwrap(),
        "abcde"
    );
    assert_eq!(server.conns(), 1);
}

#[test]
fn big_bodies_cross_the_buffer() {
    let big: String = (0..100_000)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect();
    let body = big.clone();
    let server = Server::plain(move |s, ctx| {
        while ctx.request(s).is_some() {
            let fixed = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            s.write_all(fixed.as_bytes()).unwrap();
            ctx.request(s).unwrap();
            let chunked = format!(
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
                body.len()
            );
            s.write_all(chunked.as_bytes()).unwrap();
        }
    });
    let client = client();
    assert_eq!(text(get(&client, &server.url("/")).unwrap()).unwrap(), big);
    assert_eq!(text(get(&client, &server.url("/")).unwrap()).unwrap(), big);
    assert_eq!(server.conns(), 1);
}

#[test]
fn read_until_close() {
    let server = Server::plain(|s, ctx| {
        if ctx.request(s).is_some() {
            s.write_all(b"HTTP/1.1 200 OK\r\n\r\nall of it").unwrap();
        }
    });
    let client = client();
    assert_eq!(
        text(get(&client, &server.url("/")).unwrap()).unwrap(),
        "all of it"
    );
    assert_eq!(
        text(get(&client, &server.url("/")).unwrap()).unwrap(),
        "all of it"
    );
    assert_eq!(server.conns(), 2, "读到关的连接不复用");
}

#[test]
fn informational_answers_are_skipped() {
    let server = Server::plain(always(concat!(
        "HTTP/1.1 100 Continue\r\n\r\n",
        "HTTP/1.1 103 Early Hints\r\nLink: </x>\r\n\r\n",
        "HTTP/1.1 201 Created\r\nContent-Length: 2\r\n\r\nok",
    )));
    let client = client();
    let response = get(&client, &server.url("/")).unwrap();
    assert_eq!(response.status, 201);
    assert_eq!(response.header("link"), None);
    assert_eq!(text(response).unwrap(), "ok");
    assert_eq!(text(get(&client, &server.url("/")).unwrap()).unwrap(), "ok");
    assert_eq!(server.conns(), 1);
}

#[test]
fn connection_close_and_http10_are_not_reused() {
    for answer in [
        "HTTP/1.1 200 OK\r\nConnection: keep-alive, Close\r\nContent-Length: 2\r\n\r\nok",
        "HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\nok",
    ] {
        let server = Server::plain(always(answer));
        let client = client();
        assert_eq!(text(get(&client, &server.url("/")).unwrap()).unwrap(), "ok");
        assert_eq!(text(get(&client, &server.url("/")).unwrap()).unwrap(), "ok");
        assert_eq!(server.conns(), 2, "{answer:?}");
    }
}

#[test]
fn dropped_unfinished_bodies_close_the_connection() {
    let server = Server::plain(always(
        "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n0123456789",
    ));
    let client = client();
    let mut response = get(&client, &server.url("/")).unwrap();
    let mut three = [0u8; 3];
    response.read_exact(&mut three).unwrap();
    drop(response);
    assert_eq!(
        text(get(&client, &server.url("/")).unwrap()).unwrap(),
        "0123456789"
    );
    assert_eq!(server.conns(), 2, "没读完就扔掉的连接不复用");

    // 读够了长度（没再读到尽头）就扔掉的，照样复用。
    let mut response = get(&client, &server.url("/")).unwrap();
    let mut ten = [0u8; 10];
    response.read_exact(&mut ten).unwrap();
    drop(response);
    assert_eq!(
        text(get(&client, &server.url("/")).unwrap()).unwrap(),
        "0123456789"
    );
    assert_eq!(server.conns(), 2);
}

#[test]
fn dropped_chunked_bodies() {
    let server = Server::plain(always(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\ndata\r\n4\r\nmore\r\n0\r\nT: 1\r\n\r\n",
    ));
    let client = client();
    // 数据没读完就扔掉：关掉。
    let mut response = get(&client, &server.url("/")).unwrap();
    response.fill_buf().unwrap();
    response.consume(2);
    drop(response);
    let _ = text(get(&client, &server.url("/")).unwrap()).unwrap();
    assert_eq!(server.conns(), 2);
    // 数据读完、结尾已经在缓冲里了，只是没读到尽头就扔掉：读掉结尾，照样复用。
    let mut response = get(&client, &server.url("/")).unwrap();
    let mut eight = [0u8; 8];
    response.read_exact(&mut eight).unwrap();
    assert_eq!(&eight, b"datamore");
    drop(response);
    let _ = text(get(&client, &server.url("/")).unwrap()).unwrap();
    assert_eq!(server.conns(), 2);
}

#[test]
fn chunked_wins_over_content_length() {
    let server = Server::plain(always(
        "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n",
    ));
    let client = client();
    assert_eq!(
        text(get(&client, &server.url("/")).unwrap()).unwrap(),
        "hello"
    );
    assert_eq!(
        text(get(&client, &server.url("/")).unwrap()).unwrap(),
        "hello"
    );
    assert_eq!(server.conns(), 1);
}

#[test]
fn bad_content_length_is_a_protocol_error() {
    for value in ["12abc", "+5", "-1", "", "5, 6", "99999999999999999999999"] {
        let answer: &'static str =
            format!("HTTP/1.1 200 OK\r\nContent-Length: {value}\r\n\r\nhello").leak();
        let server = Server::plain(always(answer));
        let result = get(&client(), &server.url("/"));
        assert!(matches!(result, Err(Error::Protocol(_))), "{value:?}");
    }
    let server = Server::plain(always(
        "HTTP/1.1 200 OK\r\nContent-Length: 5, 5\r\nContent-Length: 5\r\n\r\nhello",
    ));
    assert_eq!(
        text(get(&client(), &server.url("/")).unwrap()).unwrap(),
        "hello"
    );
}

#[test]
fn bad_answers_are_protocol_errors() {
    for answer in [
        "SSH-2.0-OpenSSH\r\n\r\n",
        "HTTP/2 200\r\n\r\n",
        "HTTP/1.1 20 OK\r\n\r\n",
        "HTTP/1.1 200 OK\r\nNo colon here\r\n\r\n",
        "HTTP/1.1 200 OK\r\nA: b\r\n folded\r\n\r\n",
        "HTTP/1.1 200 OK\r\nBad Name: x\r\n\r\n",
    ] {
        let server = Server::plain(always(answer));
        assert!(
            matches!(get(&client(), &server.url("/")), Err(Error::Protocol(_))),
            "{answer:?}"
        );
    }
    let server = Server::plain(always(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
    ));
    let e = text(get(&client(), &server.url("/")).unwrap()).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
    assert!(matches!(Error::from(e), Error::Protocol(_)));
}

#[test]
fn truncated_bodies_are_errors() {
    for answer in [
        "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort",
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n",
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhel",
    ] {
        let server = Server::plain(move |s, ctx| {
            if ctx.request(s).is_some() {
                s.write_all(answer.as_bytes()).unwrap();
            }
        });
        let e = text(get(&client(), &server.url("/")).unwrap()).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::UnexpectedEof, "{answer:?}");
    }
}

#[test]
fn head_204_and_304_have_no_body() {
    let server = Server::plain(|s, ctx| {
        let answers = [
            "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n",
            "HTTP/1.1 204 No Content\r\n\r\n",
            "HTTP/1.1 304 Not Modified\r\nContent-Length: 10\r\n\r\n",
        ];
        for answer in answers {
            if ctx.request(s).is_none() {
                return;
            }
            s.write_all(answer.as_bytes()).unwrap();
        }
    });
    let client = client();
    assert_eq!(
        text(send(&client, "HEAD", &server.url("/"), &[], None).unwrap()).unwrap(),
        ""
    );
    assert_eq!(text(get(&client, &server.url("/")).unwrap()).unwrap(), "");
    // 不读正文直接扔掉也复用：没有正文的回应一到手就算读完了。
    drop(get(&client, &server.url("/")).unwrap());
    assert_eq!(server.conns(), 1);
}

#[test]
fn post_writes_length_and_body() {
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
    let headers = [
        ("Content-Length", "999"),
        ("Connection", "close"),
        ("Content-Type", "application/json"),
    ];
    let response = send(
        &client,
        "POST",
        &server.url("/v1"),
        &headers,
        Some(b"{\"a\": true}"),
    )
    .unwrap();
    assert_eq!(text(response).unwrap(), "{\"a\": true}");
    let response = send(&client, "POST", &server.url("/v1"), &[], None).unwrap();
    assert_eq!(text(response).unwrap(), "");
    let heads = server.heads();
    let want = format!(
        "POST /v1 HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: 11\r\n\r\n",
        server.addr
    );
    assert_eq!(heads[0], want);
    assert!(
        heads[1].ends_with("Content-Length: 0\r\n\r\n"),
        "{}",
        heads[1]
    );
    assert_eq!(server.conns(), 1);
}

#[test]
fn fresh_connection_closed_without_answer_is_not_resent() {
    let server = Server::plain(|s, ctx| {
        ctx.request(s);
    });
    let result = get(&client(), &server.url("/"));
    assert!(
        matches!(&result, Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof),
        "{:?}",
        result.err()
    );
    assert_eq!(server.conns(), 1);
}

#[test]
fn header_injection_is_refused_without_leaking() {
    let server = Server::plain(always("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"));
    let client = client();
    let url = server.url("/");
    for headers in [
        [("Authorization", "Bearer sk-secret\r\nX-Evil: 1")],
        [("Authorization", "Bearer sk-secret\nX-Evil: 1")],
        [("Authorization", "Bearer sk-secret\rX")],
        [("Bad Name", "sk-secret")],
        [("", "sk-secret")],
    ] {
        let e = send(&client, "GET", &url, &headers, None)
            .err()
            .expect("该拒绝");
        assert!(matches!(e, Error::Request(_)), "{e:?}");
        assert!(!format!("{e} {e:?}").contains("sk-secret"));
    }
    assert!(matches!(
        send(&client, "GE T", &url, &[], None),
        Err(Error::Request(_))
    ));
    let mut bad = url.clone();
    bad.path = "/a\r\nX: y".into();
    assert!(matches!(get(&client, &bad), Err(Error::Request(_))));
    assert_eq!(server.conns(), 0, "被拒的请求不连");
}

#[test]
fn body_with_wrong_length_is_refused_without_leaking() {
    struct Liar;
    impl Body for Liar {
        fn len(&mut self) -> std::io::Result<u64> {
            Ok(100)
        }
        fn write_to(&mut self, out: &mut dyn Write) -> std::io::Result<()> {
            out.write_all(b"sk-secret")
        }
    }
    let server = Server::plain(always("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"));
    let url = server.url("/");
    let request = Request {
        method: "POST",
        url: &url,
        headers: &[],
        body: Some(&mut Liar),
    };
    // 读的时限短：要是没核对长度就发出去，服务器等着剩下的正文，这里会是超时而不是 `Request`。
    let e = client()
        .read_timeout(Duration::from_secs(2))
        .send(request, &Cancel::new())
        .err()
        .expect("长度不对");
    assert!(matches!(e, Error::Request(_)), "{e:?}");
    assert!(!format!("{e} {e:?}").contains("sk-secret"));
}

#[test]
fn ipv6_host_header_has_brackets() {
    let server = Server::plain_v6(always("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nv6"));
    let url = Url::parse(&format!("http://[::1]:{}/x", server.addr.port())).unwrap();
    assert_eq!(text(get(&client(), &url).unwrap()).unwrap(), "v6");
    assert!(server.heads()[0].contains(&format!("\r\nHost: [::1]:{}\r\n", server.addr.port())));
}

#[test]
fn refused_connection_is_a_connect_error() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
    assert!(matches!(get(&client(), &url), Err(Error::Connect(_))));
}
