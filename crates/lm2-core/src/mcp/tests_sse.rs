//! 只会旧式 HTTP+SSE 传输（协议 2024-11-05）的服务：配置写了 `transport = "sse"` 的直接开事件流；只写了 `url` 的照规范先 POST，
//! 回 `400`、`404`、`405`（回应体不是 JSON-RPC 的错）的再 GET 等 `endpoint` 事件。假服务在 `tests_sse_fake.rs`。

use crate::mpsc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::tests::{Home, until};
use super::tests_sse_fake::{self as fake, Endpoint, Fake};
use super::*;

#[optimize(size)]
fn never() -> bool {
    false
}

#[optimize(size)]
fn quick() -> Options {
    Options {
        waits: Waits {
            probe: Duration::from_millis(500),
            answer: Duration::from_secs(5),
        },
        idle: IDLE,
    }
}

/// 配上 `fake`（另加 `more` 几行），在后台列完五件工具。
#[optimize(size)]
fn ready(home: &Home, fake: &Fake, more: &str) -> Servers {
    home.config(&format!("[mcp.old]\nurl = {:?}\n{more}", fake.url));
    let servers = Servers::read_with(&home.paths, &[], quick());
    servers.warm();
    until("列完了", || servers.face().specs.len() == 5);
    servers
}

#[optimize(size)]
fn log(home: &Home) -> String {
    std::fs::read_to_string(home.paths.state.join("logs/mcp-old.stderr")).unwrap_or_default()
}

#[test]
#[optimize(size)]
fn a_url_that_refuses_the_post_falls_back_to_the_old_transport() {
    for status in [405, 404, 400] {
        let fake = fake::start(Endpoint::Rooted);
        fake.refuse.store(status, Ordering::SeqCst);
        let home = Home::new(&format!("sse-fallback-{status}"));
        std::fs::write(home.paths.secrets_file(), "tok = \"t0k\"\n").unwrap();
        let servers = ready(&home, &fake, "bearer = { secret = \"tok\" }\n");
        let done = servers
            .call("mcp__old__echo", r#"{"text":"你好😀"}"#, &never)
            .unwrap();
        assert!(done.ok, "{status}: {}", done.output);
        assert_eq!(done.output, "你好😀");
        let seen = fake.seen.lock().unwrap().clone();
        assert!(
            seen[0].method == "POST" && seen[0].path == "/mcp/sse",
            "{status}: 照规范先 POST 那个网址：{:?}",
            seen[0]
        );
        let get = seen.iter().find(|s| s.method == "GET").expect("开了事件流");
        assert!(
            get.headers
                .get("accept")
                .is_some_and(|a| a.contains("text/event-stream")),
            "{get:?}"
        );
        let messages = fake.posts_to("/mcp/messages");
        assert!(
            messages.iter().chain(std::iter::once(get)).all(|s| s
                .headers
                .get("authorization")
                .map(String::as_str)
                == Some("Bearer t0k")),
            "令牌每次都带"
        );
        for method in [
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/call",
        ] {
            assert!(
                messages
                    .iter()
                    .any(|s| s.body.contains(&format!(r#""method":"{method}""#))),
                "{status}: {method} 发到了 endpoint 给的地址"
            );
        }
        assert!(
            messages
                .iter()
                .any(|s| s.body.contains(r#""id":"srv-1","result":{}"#)),
            "反过来的 ping 回过去了"
        );
        let text = log(&home);
        assert!(
            !text.contains("127.0.0.1") && !text.contains("session_id"),
            "日志里不写网址：{text}"
        );
    }
}

#[test]
#[optimize(size)]
fn big_and_failed_results_come_back_whole() {
    let fake = fake::start(Endpoint::Rooted);
    let home = Home::new("sse-big");
    let servers = ready(&home, &fake, "transport = \"sse\"\n");
    let big = servers.call("mcp__old__big", "{}", &never).unwrap();
    assert!(big.ok);
    assert!(
        big.output == fake::big_text(),
        "大的结果一字不差（长 {}，应为 {}）",
        big.output.len(),
        fake::big_text().len()
    );
    assert!(
        fake.split.load(Ordering::SeqCst) > 0,
        "分块的边界切开过多字节的字"
    );
    let boom = servers.call("mcp__old__boom", "{}", &never).unwrap();
    assert!(!boom.ok, "isError 的算出错");
    assert_eq!(boom.output, "坏了：磁盘满了💥");
}

#[test]
#[optimize(size)]
fn a_server_written_as_sse_opens_the_stream_without_posting_first() {
    for endpoint in [Endpoint::Relative, Endpoint::Absolute] {
        let fake = fake::start(endpoint);
        let home = Home::new("sse-direct");
        let servers = ready(&home, &fake, "transport = \"sse\"\n");
        let done = servers
            .call("mcp__old__echo", r#"{"text":"hi"}"#, &never)
            .unwrap();
        assert_eq!(done.output, "hi", "{endpoint:?}");
        assert!(
            fake.posts_to("/mcp/sse").is_empty(),
            "{endpoint:?}: 写明是 sse 的不先 POST"
        );
        let messages = fake.posts_to("/mcp/messages");
        assert!(
            !messages.is_empty()
                && messages
                    .iter()
                    .all(|s| s.path == "/mcp/messages?session_id=s1"),
            "{endpoint:?}: 相对的地址对着事件流的地址解析：{:?}",
            messages.iter().map(|s| &s.path).collect::<Vec<_>>()
        );
    }
}

#[test]
#[optimize(size)]
fn an_endpoint_on_another_origin_is_refused() {
    let fake = fake::start(Endpoint::Foreign);
    let home = Home::new("sse-foreign");
    home.config(&format!(
        "[mcp.old]\nurl = {:?}\ntransport = \"sse\"\n",
        fake.url
    ));
    let servers = Servers::read_with(&home.paths, &[], quick());
    assert!(
        servers.servers[0].client(&never).is_err(),
        "别的源的地址不认"
    );
    assert_eq!(fake.streams.load(Ordering::SeqCst), 1, "开过事件流");
    assert!(
        fake.posts_to("/mcp/messages").is_empty(),
        "一个请求都没往别的源发"
    );
    assert!(
        log(&home).contains("origin"),
        "日志写了原因：{}",
        log(&home)
    );
}

/// 在另一条线程上调 `hang`，交回结果的那一头和停的开关。
#[optimize(size)]
fn hang(servers: &Arc<Servers>) -> (mpsc::Receiver<Done>, Arc<AtomicBool>) {
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let (calling, stopping) = (Arc::clone(servers), Arc::clone(&stop));
    std::thread::Builder::new()
        .name("sse-hang".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let stop = move || stopping.load(Ordering::SeqCst);
            let _ = tx.send(calling.call("mcp__old__hang", "{}", &stop).unwrap());
        })
        .unwrap();
    (rx, stop)
}

#[test]
#[optimize(size)]
fn stopping_an_sse_call_returns_at_once_and_tells_the_server() {
    let fake = fake::start(Endpoint::Rooted);
    let home = Home::new("sse-stop");
    let servers = Arc::new(ready(&home, &fake, "transport = \"sse\"\n"));
    let (rx, stop) = hang(&servers);
    until("调用发出去了", || {
        fake.posts_to("/mcp/messages")
            .iter()
            .any(|s| s.body.contains(r#""name":"hang""#))
    });
    let pressed = Instant::now();
    stop.store(true, Ordering::SeqCst);
    let done = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("按了停十秒内回来");
    assert!(
        pressed.elapsed() < Duration::from_secs(3),
        "{:?}",
        pressed.elapsed()
    );
    assert!(
        !done.ok && done.output.contains("interrupted"),
        "{}",
        done.output
    );
    let messages = fake.posts_to("/mcp/messages");
    let call = messages
        .iter()
        .find(|s| s.body.contains(r#""name":"hang""#))
        .unwrap();
    let id = J::parse(call.body.as_bytes())
        .unwrap()
        .get("id")
        .unwrap()
        .to_text();
    until("取消的通知发到了", || {
        fake.posts_to("/mcp/messages").iter().any(|s| {
            s.body.contains("notifications/cancelled")
                && s.body.contains(&format!(r#""requestId":{id}"#))
        })
    });
}

#[test]
#[optimize(size)]
fn an_sse_call_without_an_answer_times_out() {
    let fake = fake::start(Endpoint::Rooted);
    let home = Home::new("sse-timeout");
    let servers = ready(&home, &fake, "transport = \"sse\"\ntimeout_ms = 1000\n");
    let started = Instant::now();
    let done = servers.call("mcp__old__hang", "{}", &never).unwrap();
    let took = started.elapsed();
    assert!(
        !done.ok && done.output.contains("did not answer within 1 seconds"),
        "{}",
        done.output
    );
    assert!(
        took >= Duration::from_millis(900) && took < Duration::from_secs(4),
        "照配置的时限：{took:?}"
    );
}

#[test]
#[optimize(size)]
fn a_broken_stream_fails_the_call_at_once_and_the_next_call_opens_a_new_one() {
    let fake = fake::start(Endpoint::Rooted);
    let home = Home::new("sse-cut");
    let servers = ready(&home, &fake, "transport = \"sse\"\n");
    let started = Instant::now();
    let cut = servers.call("mcp__old__cut", "{}", &never).unwrap();
    assert!(
        !cut.ok && cut.output.contains("not available right now"),
        "{}",
        cut.output
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "流断了当场回来，不等到时限：{:?}",
        started.elapsed()
    );
    let again = servers
        .call("mcp__old__echo", r#"{"text":"back"}"#, &never)
        .unwrap();
    assert_eq!(again.output, "back");
    assert_eq!(fake.streams.load(Ordering::SeqCst), 2, "重开了一条事件流");
}

#[test]
#[optimize(size)]
fn the_transport_key_takes_http_or_sse_and_only_with_url() {
    let url = "url = \"https://example.invalid/sse\"\n";
    for (text, ok) in [
        (format!("[mcp.a]\n{url}transport = \"sse\"\n"), true),
        (format!("[mcp.a]\n{url}transport = \"http\"\n"), true),
        (format!("[mcp.a]\n{url}transport = \"ws\"\n"), false),
        (format!("[mcp.a]\n{url}transport = 1\n"), false),
        (
            "[mcp.a]\ncommand = [\"x\"]\ntransport = \"sse\"\n".to_owned(),
            false,
        ),
    ] {
        let (servers, problems) = configured(&text);
        assert_eq!(
            (servers.len(), problems.is_empty()),
            (usize::from(ok), ok),
            "{text}: {problems:?}"
        );
    }
}

#[test]
#[optimize(size)]
fn the_endpoint_is_resolved_against_the_stream_and_must_be_the_same_origin() {
    let base = lm2_net::Url::parse("https://mcp.example.com:8443/v1/sse?key=k").unwrap();
    let path = |given: &str| super::sse::endpoint(&base, given).map(|url| url.path);
    assert_eq!(
        path("/messages?session_id=1").unwrap(),
        "/messages?session_id=1"
    );
    assert_eq!(
        path("messages?session_id=1").unwrap(),
        "/v1/messages?session_id=1"
    );
    assert_eq!(path("./a/../messages").unwrap(), "/v1/messages");
    assert_eq!(path("../messages#frag").unwrap(), "/messages");
    assert_eq!(path("?session_id=2").unwrap(), "/v1/sse?session_id=2");
    assert_eq!(
        path("https://MCP.example.com:8443/v1/messages?s=3").unwrap(),
        "/v1/messages?s=3"
    );
    assert_eq!(path("//mcp.example.com:8443/m").unwrap(), "/m");
    for foreign in [
        "https://other.example.com:8443/messages",
        "https://mcp.example.com/messages",
        "http://mcp.example.com:8443/messages",
        "//other.example.com:8443/m",
        "javascript:alert(1)",
        "ftp://mcp.example.com:8443/m",
    ] {
        let why = path(foreign).unwrap_err();
        assert!(
            why.contains("another origin") && !why.contains("example"),
            "{foreign}: {why}"
        );
    }
    for bad in ["", "/a b", "/a\nb"] {
        assert!(path(bad).is_err(), "{bad:?}");
    }
}
