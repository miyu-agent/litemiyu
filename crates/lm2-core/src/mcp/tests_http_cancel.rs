//! 网址的服务：打断一次调用以后发的 `notifications/cancelled` 不能让这一轮再等（2026-11-28 帮手七十五查出来的，并在审计第 10 条
//! 后面）。原来这一次通知自己不带取消、不限时，服务收了不回时照客户端的读时限（300 秒）等，`Esc` 按下去这一轮要再等这么久。
//!
//! 假服务每条连接一条线程：握手、列工具照常回；调 `hang` 一直不回；收到 `notifications/cancelled` 记下、也一直不回。

use crate::mpsc;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::tests::{Home, until};
use super::*;

#[optimize(size)]
fn id_of(body: &str) -> String {
    J::parse(body.as_bytes())
        .ok()
        .and_then(|m| m.get("id").map(J::to_text))
        .unwrap_or_default()
}

/// 读一个请求的正文；读不到的是 `None`。
#[optimize(size)]
fn request(reader: &mut BufReader<TcpStream>) -> Option<String> {
    let mut line = String::new();
    if reader.read_line(&mut line).ok()? == 0 {
        return None;
    }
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
    Some(String::from_utf8_lossy(&body).into_owned())
}

#[optimize(size)]
fn serve(stream: TcpStream, seen: &Mutex<Vec<String>>) {
    let Ok(clone) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(clone);
    let mut stream = stream;
    let Some(body) = request(&mut reader) else {
        return;
    };
    seen.lock().unwrap().push(body.clone());
    let id = id_of(&body);
    let text = if body.contains(r#""method":"initialize""#) {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"result":{{"protocolVersion":"2025-06-18","capabilities":{{}},"serverInfo":{{"name":"web","version":"1"}}}}}}"#
        )
    } else if body.contains(r#""method":"tools/list""#) {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"result":{{"tools":[{{"name":"hang","inputSchema":{{"type":"object"}}}}]}}}}"#
        )
    } else if body.contains(r#""method":"tools/call""#)
        || body.contains(r#""method":"notifications/cancelled""#)
    {
        // 收了不回：连接开着，直到对方关掉。
        let mut rest = Vec::new();
        let _ = reader.read_to_end(&mut rest);
        return;
    } else if !body.contains(r#""id""#) {
        let _ = stream
            .write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    } else {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"error":{{"code":-32601,"message":"Method not found"}}}}"#
        )
    };
    let out = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
    let _ = stream.write_all(out.as_bytes());
}

#[test]
#[optimize(size)]
fn stopping_a_call_does_not_wait_for_the_cancel_notice_to_be_answered() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://127.0.0.1:{}/mcp",
        listener.local_addr().unwrap().port()
    );
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let record = Arc::clone(&seen);
    std::thread::Builder::new()
        .name("mcp-cancel-fake".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let record = Arc::clone(&record);
                let _ = std::thread::Builder::new()
                    .name("mcp-cancel-conn".into())
                    .stack_size(256 * 1024)
                    .spawn(move || serve(stream, &record));
            }
        })
        .unwrap();
    let home = Home::new("http-cancel");
    home.config(&format!("[mcp.web]\nurl = {url:?}\n"));
    let servers = Arc::new(Servers::read(&home.paths, &[]));
    servers.warm();
    until("列完了", || servers.face().specs.len() == 1);
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let (calling, stopping) = (Arc::clone(&servers), Arc::clone(&stop));
    std::thread::Builder::new()
        .name("mcp-cancel-call".into())
        .spawn(move || {
            let stop = move || stopping.load(Ordering::SeqCst);
            let _ = tx.send(calling.call("mcp__web__hang", r#"{"text":"等着😀"}"#, &stop));
        })
        .unwrap();
    until("调用发出去了", || {
        seen.lock()
            .unwrap()
            .iter()
            .any(|b| b.contains("tools/call"))
    });
    let pressed = Instant::now();
    stop.store(true, Ordering::SeqCst);
    let done = match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(done) => done.unwrap(),
        Err(_) => panic!("按了停十秒都没回来（等着服务回取消的通知）"),
    };
    let took = pressed.elapsed();
    assert!(
        !done.ok && done.output.contains("interrupted"),
        "{}",
        done.output
    );
    assert!(
        took < Duration::from_secs(3),
        "最多等通知的短期限（一秒）：{took:?}"
    );
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .any(|b| b.contains("notifications/cancelled")),
        "取消的通知照旧发了"
    );
}
