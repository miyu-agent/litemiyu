//! 网址的服务（照旧程序 `mcp/http/tests.rs`、`tests/session/mcp.rs` 的 `a_url_server_is_listed_and_called_with_its_headers`）：
//! 本机端口上一个假的 Streamable HTTP 服务，照方法回 JSON、SSE、`202`，记下收到的每个请求。

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::tests::{Home, until};
use super::*;

/// 收到的一个请求：头（名字小写）、正文。
#[derive(Clone, Debug)]
struct Seen {
    headers: HashMap<String, String>,
    body: String,
}

struct Fake {
    url: String,
    seen: Arc<Mutex<Vec<Seen>>>,
    /// 下一次 `tools/call` 回 `404`（会话过期）。
    expire: Arc<AtomicBool>,
}

#[optimize(size)]
fn id_of(body: &str) -> String {
    J::parse(body.as_bytes())
        .ok()
        .and_then(|m| m.get("id").map(J::to_text))
        .unwrap_or_default()
}

/// 照方法回：探 `server/discover` 回 JSON 的「没有这个方法」；握手回 JSON、带会话编号；通知回 `202`；列工具回 SSE；调 `echo`
/// 回 SSE，前面先夹一个反过来的 `ping`；调 `boom` 回 `500` 和一段不是 JSON 的字。
#[optimize(size)]
fn answer(
    body: &str,
    expire: &AtomicBool,
    sessions: &Mutex<u32>,
) -> (u16, Vec<(String, String)>, String) {
    let id = id_of(body);
    let json = |text: String| {
        (
            200,
            vec![("Content-Type".to_owned(), "application/json".to_owned())],
            text,
        )
    };
    let sse = |events: Vec<String>| {
        let text: String = events
            .iter()
            .map(|e| format!("event: message\ndata: {e}\n\n"))
            .collect();
        (
            200,
            vec![("Content-Type".to_owned(), "text/event-stream".to_owned())],
            text,
        )
    };
    if body.contains(r#""method":"server/discover""#) {
        return json(format!(
            r#"{{"jsonrpc":"2.0","id":{id},"error":{{"code":-32601,"message":"Method not found"}}}}"#
        ));
    }
    if body.contains(r#""method":"initialize""#) {
        let mut n = sessions.lock().unwrap();
        *n += 1;
        let (code, mut headers, text) = json(format!(
            r#"{{"jsonrpc":"2.0","id":{id},"result":{{"protocolVersion":"2025-06-18","capabilities":{{}},"serverInfo":{{"name":"web","version":"1"}}}}}}"#
        ));
        headers.push(("Mcp-Session-Id".to_owned(), format!("s{n}")));
        return (code, headers, text);
    }
    if !body.contains(r#""id""#) {
        return (202, Vec::new(), String::new());
    }
    if body.contains(r#""method":"tools/list""#) {
        return sse(vec![format!(
            r#"{{"jsonrpc":"2.0","id":{id},"result":{{"tools":[{{"name":"echo","inputSchema":{{"type":"object","properties":{{"text":{{"type":"string","x-mcp-header":"Text"}}}}}}}},{{"name":"boom","inputSchema":{{"type":"object"}}}}]}}}}"#
        )]);
    }
    if body.contains(r#""name":"echo""#) {
        if expire.swap(false, Ordering::SeqCst) {
            return (404, Vec::new(), String::new());
        }
        let text = J::parse(body.as_bytes()).unwrap();
        let said = text
            .get("params")
            .and_then(|p| p.get("arguments"))
            .and_then(|a| a.text("text"))
            .unwrap_or_default()
            .to_owned();
        return sse(vec![
            r#"{"jsonrpc":"2.0","id":"s-1","method":"ping"}"#.to_owned(),
            format!(
                r#"{{"jsonrpc":"2.0","id":{id},"result":{{"content":[{{"type":"text","text":"{said}"}}]}}}}"#
            ),
        ]);
    }
    if body.contains(r#""name":"boom""#) {
        return (
            500,
            vec![("Content-Type".to_owned(), "text/plain".to_owned())],
            "oops".to_owned(),
        );
    }
    json(format!(
        r#"{{"jsonrpc":"2.0","id":{id},"error":{{"code":-32601,"message":"Method not found"}}}}"#
    ))
}

#[optimize(size)]
fn start() -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://127.0.0.1:{}/mcp",
        listener.local_addr().unwrap().port()
    );
    let seen = Arc::new(Mutex::new(Vec::new()));
    let expire = Arc::new(AtomicBool::new(false));
    let (record, expiring) = (Arc::clone(&seen), Arc::clone(&expire));
    let sessions = Arc::new(Mutex::new(0u32));
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut headers = HashMap::new();
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap_or(0);
                    let trimmed = line.trim_end();
                    if trimmed.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = trimmed.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
                    }
                }
                let len: usize = headers
                    .get("content-length")
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0);
                let mut body = vec![0; len];
                let _ = reader.read_exact(&mut body);
                let body = String::from_utf8_lossy(&body).into_owned();
                record.lock().unwrap().push(Seen {
                    headers,
                    body: body.clone(),
                });
                let (status, extra, text) = answer(&body, &expiring, &sessions);
                let mut out = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n",
                    text.len()
                );
                for (k, v) in extra {
                    out.push_str(&format!("{k}: {v}\r\n"));
                }
                out.push_str("\r\n");
                out.push_str(&text);
                let _ = stream.write_all(out.as_bytes());
            }
        })
        .unwrap();
    Fake { url, seen, expire }
}

#[optimize(size)]
fn never() -> bool {
    false
}

#[test]
#[optimize(size)]
fn a_url_server_is_listed_and_called_with_its_headers() {
    let fake = start();
    let home = Home::new("http");
    std::fs::write(home.paths.secrets_file(), "tok = \"t0k\"\n").unwrap();
    home.config(&format!(
        "[mcp.web]\nurl = {:?}\nbearer = {{ secret = \"tok\" }}\nheaders = {{ X-Team = \"core\" }}\n",
        fake.url
    ));
    let servers = Servers::read(&home.paths, &[]);
    servers.warm();
    until("列完了", || servers.face().specs.len() == 2);
    let done = servers
        .call("mcp__web__echo", r#"{"text":"hi"}"#, &never)
        .unwrap();
    assert!(done.ok, "{}", done.output);
    assert_eq!(done.output, "hi");
    let seen = fake.seen.lock().unwrap().clone();
    assert!(
        seen.iter()
            .all(|r| r.headers.get("x-team").map(String::as_str) == Some("core")),
        "配置写的请求头每次都带"
    );
    assert!(
        seen.iter()
            .all(|r| r.headers.get("authorization").map(String::as_str) == Some("Bearer t0k"))
    );
    assert!(
        seen.iter()
            .all(|r| r.headers.get("accept").map(String::as_str)
                == Some("application/json, text/event-stream"))
    );
    let call = seen.iter().find(|r| r.body.contains("tools/call")).unwrap();
    assert_eq!(
        call.headers.get("mcp-session-id").map(String::as_str),
        Some("s1")
    );
    assert_eq!(
        call.headers.get("mcp-protocol-version").map(String::as_str),
        Some("2025-06-18")
    );
    assert_eq!(
        call.headers.get("mcp-method").map(String::as_str),
        Some("tools/call")
    );
    assert_eq!(
        call.headers.get("mcp-name").map(String::as_str),
        Some("echo")
    );
    assert_eq!(
        call.headers.get("mcp-param-text").map(String::as_str),
        Some("hi"),
        "标了的参数镜像成请求头"
    );
    let shake = seen
        .iter()
        .find(|r| r.body.contains(r#""method":"initialize""#))
        .unwrap();
    assert!(
        !shake.headers.contains_key("mcp-protocol-version"),
        "握手那一次还没有版本，不带"
    );
    assert!(
        seen[0].body.contains("server/discover")
            && seen[0].headers.contains_key("mcp-protocol-version"),
        "探的那一次照它自己 _meta 里写的带"
    );
    assert!(
        seen.iter()
            .any(|r| r.body.contains(r#""id":"s-1","result":{}"#)),
        "反过来的 ping 回过去了"
    );
    // 回 500 的照它的原话交给模型。
    let boom = servers.call("mcp__web__boom", "{}", &never).unwrap();
    assert!(!boom.ok);
    assert_eq!(boom.output, "HTTP 500: oops");
    let log = std::fs::read_to_string(home.paths.state.join("logs/mcp-web.stderr")).unwrap();
    assert!(
        log.contains("HTTP 500: oops") && !log.contains("127.0.0.1"),
        "日志里不写网址：{log}"
    );
    // 会话过期：这一次说暂时不可用，下一次从认时代重来、换了会话编号。
    fake.expire.store(true, Ordering::SeqCst);
    let expired = servers
        .call("mcp__web__echo", r#"{"text":"x"}"#, &never)
        .unwrap();
    assert!(
        expired.output.contains("not available right now"),
        "{}",
        expired.output
    );
    let again = servers
        .call("mcp__web__echo", r#"{"text":"back"}"#, &never)
        .unwrap();
    assert_eq!(again.output, "back");
    let last = fake.seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!(
        last.headers.get("mcp-session-id").map(String::as_str),
        Some("s2")
    );
    let cached = std::fs::read_to_string(cache::path(&home.paths.cache, "web")).unwrap();
    assert!(
        !cached.contains("t0k") && !cached.contains("core"),
        "缓存里不记值：{cached}"
    );
}

#[test]
#[optimize(size)]
fn plain_http_to_another_machine_is_refused() {
    let home = Home::new("plain");
    home.config("[mcp.far]\nurl = \"http://192.0.2.1:9/mcp\"\n");
    let servers = Servers::read(&home.paths, &[]);
    assert!(
        servers.servers[0].client(&never).is_err(),
        "令牌不明文发到别的机器上"
    );
}
