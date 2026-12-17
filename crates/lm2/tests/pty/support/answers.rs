//! 照请求现回的假服务器（从 `support.rs` 挪出来：那一份长过了 500 行）。

use std::io::{Read, Write};

/// 照请求现回的假服务器（几个会话的请求谁先到不一定时用，同 lm-engine 测试的 `Script::answers`）：一个连接一个线程，读完
/// 请求体交给 `answer` 定回哪一份 SSE 的流。一直跑到测试进程退出；请求体不记。
pub fn served_by(answer: fn(&str) -> String) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑得上本机回环");
    let port = listener.local_addr().expect("有地址").port();
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let Ok(socket) = socket else {
                return;
            };
            std::thread::spawn(move || reply_to(socket, answer));
        }
    });
    format!("http://127.0.0.1:{port}/v1")
}

/// 照请求现回、一段段流出去的一份里的一段（[`served_by_streams`]）。
pub enum Stream {
    /// 写这些字（SSE 的事件，带 `data: ` 和空行）。
    Send(String),
    /// 放一个空文件（告诉测试流到了这里）。
    Touch(std::path::PathBuf),
    /// 等到这个文件出现（数着最多等 30 秒）再往下写：测试照屏幕上看到的放文件，不靠睡几毫秒碰运气。
    Until(std::path::PathBuf),
}

/// 同 [`served_by`]，`answer` 交回的一段段照先后写，中间能停下等测试放一个文件（模型正在流的时候测试去点、去切）。
pub fn served_by_streams(answer: fn(&str) -> Vec<Stream>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑得上本机回环");
    let port = listener.local_addr().expect("有地址").port();
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let Ok(socket) = socket else {
                return;
            };
            std::thread::spawn(move || {
                let Some((mut socket, body)) = read_request(socket) else {
                    return;
                };
                let head = "HTTP/1.1 200 X\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                if socket.write_all(head.as_bytes()).is_err() {
                    return;
                }
                for piece in answer(&body) {
                    match piece {
                        Stream::Send(text) => {
                            if socket.write_all(text.as_bytes()).is_err() || socket.flush().is_err()
                            {
                                return;
                            }
                        }
                        Stream::Touch(file) => if std::fs::write(file, "").is_err() {},
                        Stream::Until(file) => {
                            let mut left = 600;
                            while !file.exists() && left > 0 {
                                std::thread::sleep(std::time::Duration::from_millis(50));
                                left -= 1;
                            }
                        }
                    }
                }
            });
        }
    });
    format!("http://127.0.0.1:{port}/v1")
}

/// 读一个请求（头里的 `Content-Length` 那么长的体），回 `answer` 定的那一份，关连接。
fn reply_to(socket: std::net::TcpStream, answer: fn(&str) -> String) {
    let Some((mut socket, body)) = read_request(socket) else {
        return;
    };
    let reply = format!(
        "HTTP/1.1 200 X\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{}",
        answer(&body)
    );
    if socket.write_all(reply.as_bytes()).is_err() {}
}

/// 读一个请求：头里的 `Content-Length` 那么长的体。连接断了的交回 `None`。
fn read_request(mut socket: std::net::TcpStream) -> Option<(std::net::TcpStream, String)> {
    let mut got = Vec::new();
    let mut chunk = [0u8; 8192];
    let (head_end, length) = loop {
        let Ok(n) = socket.read(&mut chunk) else {
            return None;
        };
        if n == 0 {
            return None;
        }
        got.extend_from_slice(&chunk[..n]);
        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&got[..at]).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            break (at + 4, length);
        }
    };
    while got.len() < head_end + length {
        match socket.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(n) => got.extend_from_slice(&chunk[..n]),
        }
    }
    let body = String::from_utf8_lossy(&got[head_end..]).into_owned();
    Some((socket, body))
}
