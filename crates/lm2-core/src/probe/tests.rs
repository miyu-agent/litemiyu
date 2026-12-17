//! 试一家通不通：全连本机现起的假服务器（不连外网）。照 litemiyu `02f0b081` 的 `lm-engine/src/providers/probe/tests.rs`：列得出、
//! key 只进请求头；每一种错分得清；地址不对、连不上；一直不回的到时限、叫停的不等时限。另加点名的模型发一句。

use crate::mpsc;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use super::*;

/// 一眼看得出是假的 key。
const FAKE: &str = "sk-FAKE-probe-core-0000-not-real";

/// 怎么回。
#[derive(Clone, Copy)]
enum Reply {
    /// 照原样写这些字节，然后关掉。
    Bytes(&'static [u8]),
    /// 一直不回，等对面关。
    Never,
}

/// 照先后一个连接回一份：交回地址，和每个连接收到的请求（头和体）。
fn serve(replies: Vec<Reply>) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let (sender, heard) = mpsc::channel();
    std::thread::Builder::new()
        .stack_size(64 * 1024)
        .spawn(move || {
            for reply in replies {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let head = read_head(&mut stream);
                let length = head
                    .lines()
                    .find_map(|l| {
                        let (name, value) = l.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                let mut body = vec![0u8; length];
                if stream.read_exact(&mut body).is_err() {
                    return;
                }
                if sender
                    .send(format!("{head}{}", String::from_utf8_lossy(&body)))
                    .is_err()
                {
                    return;
                }
                match reply {
                    Reply::Bytes(bytes) => if stream.write_all(bytes).is_err() {},
                    Reply::Never => while matches!(stream.read(&mut [0u8; 64]), Ok(n) if n > 0) {},
                }
            }
        })
        .unwrap();
    (base, heard)
}

/// 读到空行为止。
fn read_head(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && matches!(stream.read(&mut byte), Ok(1)) {
        head.push(byte[0]);
    }
    String::from_utf8_lossy(&head).into_owned()
}

/// 照地址、key 造一家（没有可试的模型）。
fn target(base: &str, key: Option<&str>) -> Target {
    Target {
        driver: Driver::Chat,
        base_url: base.to_owned(),
        key: key.map(str::to_owned),
        trial: None,
        chosen: false,
        headers: Vec::new(),
        written: Vec::new(),
    }
}

/// 试一次，不叫停。
fn probe(base: &str, wait: Duration) -> Outcome {
    let outcome = run(&target(base, Some(FAKE)), wait, &|| false).expect("没叫停");
    assert!(!format!("{outcome:?}").contains(FAKE), "结果里没有 key");
    if let Outcome::Listed(n) = outcome.0 {
        assert_eq!(outcome.1.len(), n, "列出几个交回几个模型名");
    } else {
        assert!(outcome.1.is_empty(), "没列出来的不交模型名");
    }
    outcome.0
}

const LIST: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 34\r\n\r\n{\"data\":[{\"id\":\"m1\"},{\"id\":\"m2\"}]}";

#[test]
fn a_listing_works_and_the_key_goes_only_into_the_header() {
    let (base, heard) = serve(vec![Reply::Bytes(LIST)]);
    let got = run(&target(&base, Some(FAKE)), Duration::from_secs(10), &|| {
        false
    });
    assert_eq!(
        got,
        Some((Outcome::Listed(2), vec!["m1".to_owned(), "m2".to_owned()]))
    );
    let head = heard.recv().unwrap();
    assert!(head.starts_with("GET /v1/models HTTP/1.1"), "{head}");
    let wanted = format!("authorization: bearer {}", FAKE.to_ascii_lowercase());
    assert!(head.to_ascii_lowercase().contains(&wanted), "{head}");
    assert!(!format!("{:?}", target(&base, Some(FAKE))).contains(FAKE));
}

#[test]
fn each_failure_is_told_apart() {
    let cases: [(&[u8], Outcome); 5] = [
        (
            b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n",
            Outcome::Auth(401),
        ),
        (
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n",
            Outcome::NotFound,
        ),
        (
            b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n",
            Outcome::Status(502),
        ),
        (
            b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n\xff\xfe<html>!",
            Outcome::Garbled,
        ),
        (
            b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n{\"data\":[",
            Outcome::Cut,
        ),
    ];
    for (reply, wanted) in cases {
        let (base, _heard) = serve(vec![Reply::Bytes(reply)]);
        assert_eq!(probe(&base, Duration::from_secs(10)), wanted);
    }
    // 回的不是 HTTP：认成别的，带原话。
    let (base, _heard) = serve(vec![Reply::Bytes(b"garbage\r\n\r\n")]);
    assert!(matches!(
        probe(&base, Duration::from_secs(10)),
        Outcome::Other(_)
    ));
}

#[test]
fn a_wrong_or_dead_address_is_told() {
    assert_eq!(
        probe("127.0.0.1:9/v1", Duration::from_secs(5)),
        Outcome::BadUrl
    );
    assert_eq!(probe("http:///v1", Duration::from_secs(5)), Outcome::BadUrl);
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    match probe(
        &format!("http://127.0.0.1:{port}/v1"),
        Duration::from_secs(5),
    ) {
        Outcome::Connect(why) => assert!(why.contains("refused"), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_silent_server_times_out_and_can_be_stopped() {
    let (base, _heard) = serve(vec![Reply::Never]);
    let started = Instant::now();
    assert_eq!(
        probe(&base, Duration::from_millis(300)),
        Outcome::Timeout(1)
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    // 叫停：不等时限，交回 None。
    let (base, heard) = serve(vec![Reply::Never]);
    let stop = Cancel::new();
    let stopper = stop.clone();
    let thread = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            run(&target(&base, None), Duration::from_secs(600), &|| {
                stop.is_cancelled()
            })
        })
        .unwrap();
    heard.recv().unwrap();
    stopper.cancel();
    assert_eq!(thread.join().unwrap(), None);
}

const SAID_OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"OK\"},\"finish_reason\":null}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
const DENIED: &[u8] = b"HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: 40\r\nConnection: close\r\n\r\n{\"error\":{\"message\":\"invalid api key\"}}";
const BUSY: &[u8] = b"HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: 34\r\nConnection: close\r\n\r\n{\"error\":{\"message\":\"overloaded\"}}";

/// 点名了模型：列得出也拿它发一句（最小的那一句、输出上限 16），照这一句报；列不出的拿挑好的模型发；发的那一句的错照分类说。
#[test]
fn a_chosen_model_is_always_asked_and_its_errors_are_told() {
    let listed: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 21\r\nConnection: close\r\n\r\n{\"data\":[{\"id\":\"m\"}]}";
    let (base, heard) = serve(vec![Reply::Bytes(listed), Reply::Bytes(SAID_OK)]);
    let mut chosen = target(&base, Some(FAKE));
    chosen.trial = Some(Ok("m-named".to_owned()));
    chosen.chosen = true;
    let (outcome, names) = run(&chosen, Duration::from_secs(10), &|| false).unwrap();
    assert!(
        matches!(&outcome, Outcome::Works { model, listed: Some(1), .. } if model == "m-named"),
        "{outcome:?}"
    );
    assert_eq!(names, ["m"]);
    heard.recv().unwrap();
    let said = heard.recv().unwrap();
    assert!(said.starts_with("POST /v1/chat/completions"), "{said}");
    assert!(said.contains(r#""model":"m-named""#), "{said}");
    assert!(said.contains("Reply with OK."), "{said}");
    assert!(said.contains(r#""max_tokens":16"#), "{said}");
    let not_found: &[u8] =
        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    for (reply, wanted) in [
        (SAID_OK, Outcome::Spoke("m1".to_owned())),
        (DENIED, Outcome::Auth(401)),
        (
            BUSY,
            Outcome::Request {
                model: "m1".to_owned(),
                why: "HTTP 503: overloaded".to_owned(),
            },
        ),
    ] {
        let (base, _heard) = serve(vec![Reply::Bytes(not_found), Reply::Bytes(reply)]);
        let mut fallback = target(&base, Some(FAKE));
        fallback.trial = Some(Ok("m1".to_owned()));
        assert_eq!(
            run(&fallback, Duration::from_secs(10), &|| false),
            Some((wanted, Vec::new()))
        );
    }
    // 认证错的不再发那一句。
    let (base, heard) = serve(vec![Reply::Bytes(DENIED), Reply::Bytes(SAID_OK)]);
    let mut denied = target(&base, Some(FAKE));
    denied.trial = Some(Ok("m1".to_owned()));
    denied.chosen = true;
    assert_eq!(
        run(&denied, Duration::from_secs(10), &|| false),
        Some((Outcome::Auth(401), Vec::new()))
    );
    heard.recv().unwrap();
    assert!(heard.recv_timeout(Duration::from_millis(200)).is_err());
}

/// 施工 PH-1、PH-3：配置里手写的头，没用到 `{model}` 这几格的列模型、发那一句都带（`{session_digest}` 照试连接的种子），用到的
/// 都不带；档案的头列模型照旧不带、发那一句带。
#[test]
fn written_headers_without_request_fields_go_on_the_listing_and_the_sentence() {
    use crate::models::headers::{resolve, with_written};
    let listed: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 21\r\nConnection: close\r\n\r\n{\"data\":[{\"id\":\"m\"}]}";
    let (base, heard) = serve(vec![Reply::Bytes(listed), Reply::Bytes(SAID_OK)]);
    let mut asked = target(&base, Some(FAKE));
    asked.trial = Some(Ok("m-named".to_owned()));
    asked.chosen = true;
    let mine = |t: &str| resolve(t, &|_| Some("tok-1".to_owned())).expect("取得到");
    asked.written = vec![
        (
            "X-Relay".to_owned(),
            mine("Bearer {secret:relay} s_{session_digest}"),
        ),
        ("X-Model".to_owned(), mine("{model}")),
    ];
    asked.headers = with_written(
        &[("x-opencode-client".to_owned(), "cli".to_owned())],
        &asked.written,
    );
    run(&asked, Duration::from_secs(10), &|| false).expect("没叫停");
    let relay = "x-relay: bearer tok-1 s_4892557fffff3dae4165d21094";
    let listing = heard.recv().unwrap().to_ascii_lowercase();
    assert!(listing.starts_with("get /v1/models"), "{listing}");
    assert!(listing.contains(relay), "{listing}");
    assert!(!listing.contains("x-model"), "{listing}");
    assert!(
        !listing.contains("x-opencode-client"),
        "档案的头列模型不带：{listing}"
    );
    let said = heard.recv().unwrap().to_ascii_lowercase();
    assert!(said.starts_with("post /v1/chat/completions"), "{said}");
    assert!(said.contains(relay), "{said}");
    assert!(!said.contains("x-model"), "{said}");
    assert!(said.contains("x-opencode-client: cli"), "{said}");
}
