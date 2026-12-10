//! 测试用的本机明文 HTTP 假服务器：照给的几个回应一个连接回一个，记下收到的请求头。只给 [`super::tests_fetch`] 用。

use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// 回应的正文怎么发。
pub(super) enum Body {
    /// 带 `Content-Length` 的整段。
    Bytes(Vec<u8>),
    /// 报的长度是 `declared`，只发 `sent` 就关掉连接（半截断开）。
    Cut { declared: u64, sent: Vec<u8> },
    /// 不报长度、读到关：`n` 个空格。
    Spaces(u64),
}

pub(super) struct Reply {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Body,
    /// 读完请求以后等多久再回。
    pub delay: Duration,
}

impl Reply {
    /// 200，正文 `body`，带 `ETag`（空的不带）。
    pub(super) fn ok(body: &str, etag: &str) -> Reply {
        let headers = if etag.is_empty() {
            Vec::new()
        } else {
            vec![("ETag", etag.to_owned())]
        };
        Reply {
            status: 200,
            headers,
            body: Body::Bytes(body.as_bytes().to_vec()),
            delay: Duration::ZERO,
        }
    }

    /// 只有状态码、空的正文。
    pub(super) fn status(status: u16) -> Reply {
        Reply {
            status,
            headers: Vec::new(),
            body: Body::Bytes(Vec::new()),
            delay: Duration::ZERO,
        }
    }

    /// 200，正文是压缩过的 `gz`（`Content-Encoding: gzip`），带 `ETag`（空的不带）。
    pub(super) fn gzip(gz: Vec<u8>, etag: &str) -> Reply {
        let mut reply = Reply::bytes(Body::Bytes(gz));
        reply.headers.push(("Content-Encoding", "gzip".to_owned()));
        if !etag.is_empty() {
            reply.headers.push(("ETag", etag.to_owned()));
        }
        reply
    }

    /// 200，正文是 `body` 这些字节。
    pub(super) fn bytes(body: Body) -> Reply {
        Reply {
            status: 200,
            headers: Vec::new(),
            body,
            delay: Duration::ZERO,
        }
    }
}

pub(super) struct Server {
    /// `http://127.0.0.1:<端口>/api.json`。
    pub url: String,
    heads: Arc<Mutex<Vec<String>>>,
}

impl Server {
    /// 起来：一条小栈的线程，照先后接 `replies.len()` 个连接。
    pub(super) fn start(replies: Vec<Reply>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").expect("占得到端口");
        let port = listener.local_addr().expect("有地址").port();
        let heads = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&heads);
        std::thread::Builder::new()
            .name("catalog-test-server".into())
            .stack_size(128 * 1024)
            .spawn(move || {
                for reply in replies {
                    let Ok((stream, _)) = listener.accept() else {
                        return;
                    };
                    serve(stream, reply, &seen);
                }
            })
            .expect("起得了线程");
        Server {
            url: format!("http://127.0.0.1:{port}/api.json"),
            heads,
        }
    }

    /// 收到的请求头，照先后。
    pub(super) fn received(&self) -> Vec<String> {
        self.heads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// 把 `data` 包成一段 gzip（DEFLATE 的存储块，不压缩；测试自己造，不靠别的压缩程序）。
pub(super) fn stored_gzip(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
    let mut chunks = data.chunks(65_535).peekable();
    if data.is_empty() {
        out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(chunk) = chunks.next() {
        let len = chunk.len() as u16;
        out.push(u8::from(chunks.peek().is_none()));
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    let mut crc = !0u32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                0xedb8_8320 ^ (crc >> 1)
            } else {
                crc >> 1
            };
        }
    }
    out.extend_from_slice(&(!crc).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

/// 请求头 `head` 里叫 `name` 的那一个（不分大小写）。
pub(super) fn header(head: &str, name: &str) -> Option<String> {
    head.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case(name)
            .then(|| v.trim().to_owned())
    })
}

fn serve(mut stream: TcpStream, reply: Reply, heads: &Mutex<Vec<String>>) {
    let mut head = String::new();
    {
        let mut src = BufReader::new(&stream);
        loop {
            let mut line = String::new();
            match src.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) if line == "\r\n" => break,
                Ok(_) => head.push_str(&line),
            }
        }
    }
    heads
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(head);
    std::thread::sleep(reply.delay);
    let mut out = format!("HTTP/1.1 {} X\r\nConnection: close\r\n", reply.status);
    for (k, v) in &reply.headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    // 对方先断开的（太大、超时）不管：写不进就停。
    let _ = match reply.body {
        Body::Bytes(bytes) => {
            out.push_str(&format!("Content-Length: {}\r\n\r\n", bytes.len()));
            stream
                .write_all(out.as_bytes())
                .and_then(|()| stream.write_all(&bytes))
        }
        Body::Cut { declared, sent } => {
            out.push_str(&format!("Content-Length: {declared}\r\n\r\n"));
            stream
                .write_all(out.as_bytes())
                .and_then(|()| stream.write_all(&sent))
        }
        Body::Spaces(mut n) => {
            out.push_str("\r\n");
            let chunk = vec![b' '; 64 * 1024];
            let mut wrote = stream.write_all(out.as_bytes());
            while n > 0 && wrote.is_ok() {
                let take = n.min(chunk.len() as u64);
                wrote = stream.write_all(&chunk[..take as usize]);
                n -= take;
            }
            wrote
        }
    };
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Both);
}
