//! 旧式 HTTP+SSE 传输（协议 2024-11-05）的假服务，给 `tests_sse.rs` 用：本机端口上，`GET /mcp/sse` 开一条不结束的事件流（分块
//! 传输，每块 4093 个字节：多字节的字会被切在两块之间），头一个事件是 `endpoint`；客户端往那个地址 POST，回 `202`，回应从
//! 事件流上回去。往 `/mcp/sse` POST 的（新式的客户端先试的那一次）照 [`Fake::refuse`] 回错。
//!
//! 工具：`echo` 先反过来发一个 `ping` 再回参数里的 `text`；`big` 回约 300 kB 的中文和表情；`boom` 回出错的结果；`hang` 不回；
//! `cut` 当场断掉事件流。

use crate::mpsc;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU16, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use super::json::J;

/// 事件流一块多少字节：单数，切得到多字节的字中间。
pub(super) const CHUNK: usize = 4093;

/// 收到的一个请求。
#[derive(Clone, Debug)]
pub(super) struct Seen {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: String,
}

/// `endpoint` 事件给哪种地址。
#[derive(Clone, Copy, Debug)]
pub(super) enum Endpoint {
    /// `/mcp/messages?session_id=…`
    Rooted,
    /// `messages?session_id=…`（对着 `/mcp/sse` 解析）
    Relative,
    /// `http://127.0.0.1:<端口>/mcp/messages?session_id=…`
    Absolute,
    /// `http://localhost:<端口>/mcp/messages?…`：同一个服务，换了主机名，不同源。
    Foreign,
}

enum Out {
    Event(String),
    Cut,
}

pub(super) struct Fake {
    /// 事件流的地址。
    pub url: String,
    pub seen: Arc<Mutex<Vec<Seen>>>,
    /// 往事件流的地址 POST 回什么状态。
    pub refuse: Arc<AtomicU16>,
    /// 开过几条事件流。
    pub streams: Arc<AtomicU32>,
    /// 大的结果切开了几个多字节的字（块的边界落在字的中间）。
    pub split: Arc<AtomicU32>,
}

impl Fake {
    #[optimize(size)]
    pub fn posts_to(&self, part: &str) -> Vec<Seen> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.method == "POST" && s.path.contains(part))
            .cloned()
            .collect()
    }
}

type Sessions = Arc<Mutex<HashMap<String, mpsc::Sender<Out>>>>;

#[optimize(size)]
pub(super) fn start(endpoint: Endpoint) -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fake = Fake {
        url: format!("http://127.0.0.1:{port}/mcp/sse"),
        seen: Arc::default(),
        refuse: Arc::new(AtomicU16::new(405)),
        streams: Arc::default(),
        split: Arc::default(),
    };
    let sessions: Sessions = Arc::default();
    let (seen, refuse, streams, split) = (
        Arc::clone(&fake.seen),
        Arc::clone(&fake.refuse),
        Arc::clone(&fake.streams),
        Arc::clone(&fake.split),
    );
    std::thread::Builder::new()
        .name("sse-fake".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let (seen, refuse, streams, split, sessions) = (
                    Arc::clone(&seen),
                    Arc::clone(&refuse),
                    Arc::clone(&streams),
                    Arc::clone(&split),
                    Arc::clone(&sessions),
                );
                let _ = std::thread::Builder::new()
                    .name("sse-fake-conn".into())
                    .stack_size(256 * 1024)
                    .spawn(move || {
                        let Some(seen_one) = read(&stream) else {
                            return;
                        };
                        seen.lock().unwrap().push(seen_one.clone());
                        let Seen {
                            method, path, body, ..
                        } = seen_one;
                        if method == "GET" && path == "/mcp/sse" {
                            let n = streams.fetch_add(1, Ordering::SeqCst) + 1;
                            let sid = format!("s{n}");
                            let (tx, rx) = mpsc::channel();
                            sessions.lock().unwrap().insert(sid.clone(), tx);
                            let at = match endpoint {
                                Endpoint::Rooted => format!("/mcp/messages?session_id={sid}"),
                                Endpoint::Relative => format!("messages?session_id={sid}"),
                                Endpoint::Absolute => {
                                    format!("http://127.0.0.1:{port}/mcp/messages?session_id={sid}")
                                }
                                Endpoint::Foreign => {
                                    format!("http://localhost:{port}/mcp/messages?session_id={sid}")
                                }
                            };
                            events(stream, &at, &rx, &split);
                        } else if method == "POST" && path == "/mcp/sse" {
                            let status = refuse.load(Ordering::SeqCst);
                            reply(stream, status, "Method Not Allowed");
                        } else if method == "POST" && path.starts_with("/mcp/messages") {
                            let sid = path.rsplit("session_id=").next().unwrap_or("").to_owned();
                            let Some(tx) = sessions.lock().unwrap().get(&sid).cloned() else {
                                reply(stream, 404, "Could not find session");
                                return;
                            };
                            reply(stream, 202, "Accepted");
                            for out in answer(&body) {
                                let _ = tx.send(out);
                            }
                        } else {
                            reply(stream, 404, "Not Found");
                        }
                    });
            }
        })
        .unwrap();
    fake
}

/// 读一个请求：请求行、头（名字小写）、照 `Content-Length` 的正文。
#[optimize(size)]
fn read(stream: &TcpStream) -> Option<Seen> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    if reader.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let mut words = line.split_whitespace();
    let method = words.next()?.to_owned();
    let path = words.next()?.to_owned();
    let mut headers = HashMap::new();
    loop {
        line.clear();
        reader.read_line(&mut line).ok()?;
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
    reader.read_exact(&mut body).ok()?;
    Some(Seen {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

#[optimize(size)]
fn reply(mut stream: TcpStream, status: u16, text: &str) {
    let out = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
    let _ = stream.write_all(out.as_bytes());
}

/// 事件流：先 `endpoint`，之后照 `rx` 来的发，分块传输，每块至多 [`CHUNK`] 个字节。`Cut` 了的、对方关了的就停。
#[optimize(size)]
fn events(mut stream: TcpStream, at: &str, rx: &mpsc::Receiver<Out>, split: &AtomicU32) {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nTransfer-Encoding: chunked\r\n\r\n";
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    let mut send = |text: &str| -> bool {
        let mut out = Vec::new();
        let mut from = 0;
        while from < text.len() {
            let to = (from + CHUNK).min(text.len());
            if !text.is_char_boundary(to) {
                split.fetch_add(1, Ordering::SeqCst);
            }
            out.extend_from_slice(format!("{:x}\r\n", to - from).as_bytes());
            out.extend_from_slice(&text.as_bytes()[from..to]);
            out.extend_from_slice(b"\r\n");
            from = to;
        }
        stream.write_all(&out).and_then(|()| stream.flush()).is_ok()
    };
    if !send(&format!("event: endpoint\ndata: {at}\n\n")) {
        return;
    }
    loop {
        match rx.recv_timeout(std::time::Duration::from_secs(30)) {
            Ok(Out::Event(data)) => {
                if !send(&format!("event: message\ndata: {data}\n\n")) {
                    return;
                }
            }
            Ok(Out::Cut) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            // 隔一会儿发一行注释（同常见的旧式服务的保活）。
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !send(": ping\n\n") {
                    return;
                }
            }
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

#[optimize(size)]
fn id_of(body: &str) -> String {
    J::parse(body.as_bytes())
        .ok()
        .and_then(|m| m.get("id").map(J::to_text))
        .unwrap_or_default()
}

/// 大的结果：约 300 kB（98 002 个字，在给模型的结果截断的上限 10 万个字以内）的中文，头尾是表情和多字节的字。
#[optimize(size)]
pub(super) fn big_text() -> String {
    format!("😀{}尾", "很长的结果，含表情🎉和中文。".repeat(7000))
}

/// 照请求回什么（写到事件流上的）。
#[optimize(size)]
fn answer(body: &str) -> Vec<Out> {
    let id = id_of(body);
    let result = |r: &str| Out::Event(format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{r}}}"#));
    // 照原样写进 JSON（不转义成 `\uXXXX`）：多字节的字原样上线，才切得到字的中间。参数里只有不用转义的字。
    let text = |t: &str| format!(r#"{{"content":[{{"type":"text","text":"{t}"}}]}}"#);
    if body.contains(r#""method":"initialize""#) {
        return vec![result(
            r#"{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"old","version":"1"},"instructions":"Old rules."}"#,
        )];
    }
    if !body.contains(r#""method""#) || id.is_empty() {
        return Vec::new();
    }
    if body.contains(r#""method":"tools/list""#) {
        return vec![result(
            r#"{"tools":[{"name":"echo","inputSchema":{"type":"object","properties":{"text":{"type":"string"}}}},{"name":"big","inputSchema":{"type":"object"}},{"name":"boom","inputSchema":{"type":"object"}},{"name":"hang","inputSchema":{"type":"object"}},{"name":"cut","inputSchema":{"type":"object"}}]}"#,
        )];
    }
    let message = J::parse(body.as_bytes()).unwrap_or(J::Null);
    let params = message.get("params").cloned().unwrap_or(J::Null);
    match (message.text("method"), params.text("name")) {
        (Some("tools/call"), Some("echo")) => {
            let said = params
                .get("arguments")
                .and_then(|a| a.text("text"))
                .unwrap_or_default()
                .to_owned();
            vec![
                Out::Event(r#"{"jsonrpc":"2.0","id":"srv-1","method":"ping"}"#.to_owned()),
                result(&text(&said)),
            ]
        }
        (Some("tools/call"), Some("big")) => vec![result(&text(&big_text()))],
        (Some("tools/call"), Some("boom")) => vec![result(
            r#"{"content":[{"type":"text","text":"坏了：磁盘满了💥"}],"isError":true}"#,
        )],
        (Some("tools/call"), Some("hang")) => Vec::new(),
        (Some("tools/call"), Some("cut")) => vec![Out::Cut],
        _ => vec![Out::Event(format!(
            r#"{{"jsonrpc":"2.0","id":{id},"error":{{"code":-32601,"message":"Method not found"}}}}"#
        ))],
    }
}
