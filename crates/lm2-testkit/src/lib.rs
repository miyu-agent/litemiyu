//! 只给测试用的假模型服务器：本机回环上几十行的 HTTP/1.1，照剧本回（不进程序）。
//!
//! 照 litemiyu `02f0b081` 的 `lm_engine::http::testkit` 搬的，接口、回的字节都同它，只是换成标准库的线程和
//! [`TcpListener`]（旧的是 tokio）：第几个连接回剧本里的第几份；响应体用关连接来结束（不分块、不写长度），一片一片地写，
//! 中间可以等一会儿、停住不动、直接断开。收到的请求都记下来。

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

/// 一份回应。
#[derive(Debug, Clone)]
pub struct Reply {
    /// 状态码。
    pub status: u16,
    /// 响应头，照先后。
    pub headers: Vec<(String, String)>,
    /// 响应体，一步一步地写。
    pub body: Vec<Piece>,
}

/// 响应体的一步。
#[derive(Debug, Clone)]
pub enum Piece {
    /// 写这些字节。
    Bytes(Vec<u8>),
    /// 等一会儿。
    Wait(Duration),
    /// 停住不动，直到对方断开：连接留着不关，也不再写，一直读到对方关掉。
    Stall,
    /// 直接断开。
    Drop,
    /// 等别的连接也走到这一道闸，一起放行：几个连接得同时在才回得出来，证明对方是一起发的。旧的是 tokio 的
    /// `Barrier`，这里是标准库的。
    Gate(Arc<Barrier>),
    /// 放在最前面的：收完请求先等这么久再回响应头（模型想半天才回头的那种）。放在别处的不算数。
    HoldHead(Duration),
}

impl Reply {
    /// 200，事件流。
    pub fn stream(pieces: Vec<Piece>) -> Reply {
        Reply {
            status: 200,
            headers: vec![("Content-Type".to_string(), "text/event-stream".to_string())],
            body: pieces,
        }
    }

    /// 一个出错的状态，带着头和响应体。
    pub fn error(status: u16, headers: &[(&str, &str)], body: &str) -> Reply {
        Reply {
            status,
            headers: headers
                .iter()
                .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
                .collect(),
            body: vec![Piece::Bytes(body.as_bytes().to_vec())],
        }
    }
}

/// 收到的一个请求。
#[derive(Debug, Clone)]
pub struct Received {
    /// 方法，例如 `POST`。
    pub method: String,
    /// 路径，连同参数。
    pub path: String,
    /// 请求头，照先后。
    pub headers: Vec<(String, String)>,
    /// 请求体，整份。
    pub body: Vec<u8>,
}

impl Received {
    /// 名字不分大小写地找一个头。
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// 一个只往上数的数，可以等它数到几（旧的是 tokio 的 `watch`）。
#[derive(Default)]
struct Counter {
    count: Mutex<usize>,
    changed: Condvar,
}

impl Counter {
    fn bump(&self) {
        *self.count.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        self.changed.notify_all();
    }

    /// 等到数到 `count`，最多等 `limit`；等到了是真。
    fn wait_for(&self, count: usize, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        let mut now = self.count.lock().unwrap_or_else(PoisonError::into_inner);
        while *now < count {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            now = self
                .changed
                .wait_timeout(now, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }
}

/// 跑着的假服务器。
pub struct Server {
    /// `http://127.0.0.1:<端口>/v1`：驱动的路径接在后面。
    pub base_url: String,
    received: Arc<Mutex<Vec<Received>>>,
    /// 对方断开了几个连接。
    closed: Arc<Counter>,
    /// 几个连接回完了剧本里停住之前的那些，停住了。
    stalled: Arc<Counter>,
    /// 监听的端口（放掉时连一下叫醒等着接的线程）。
    port: u16,
    /// 放掉了：等着接连接的线程醒来以后不再接，监听口跟着关掉。
    stop: Arc<AtomicBool>,
}

/// 放掉服务器时监听口一起关掉（2026-11-27 帮手四十八）：原来等着接连接的线程一直跑到测试进程退出，监听口每条测试留一个，
/// 端到端整套跑下来同时开着几百个描述符（macOS 的软上限默认才 256）。已经接下的连接照旧回完。
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // 叫醒等在 `accept` 上的那条线程：它接下这一个、看到停了就退出；已经不在接的（剧本用完了），这里连不上，不管。
        if TcpStream::connect(("127.0.0.1", self.port)).is_err() {}
    }
}

/// 绑本机回环，交回监听的和端口。
fn bind() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("绑得上本机回环");
    let port = listener.local_addr().expect("有地址").port();
    (listener, port)
}

impl Server {
    /// 在本机回环上起一个，端口由系统挑。剧本有几份就接几个连接，第几个连接回第几份，接完了不再接。
    ///
    /// # Panics
    ///
    /// 本机回环上绑不了端口。
    pub fn start(replies: Vec<Reply>) -> Server {
        let (listener, port) = bind();
        let server = Server::empty(port);
        let log = Arc::clone(&server.received);
        let closed = Arc::clone(&server.closed);
        let stalled = Arc::clone(&server.stalled);
        let stop = Arc::clone(&server.stop);
        std::thread::spawn(move || {
            for reply in replies {
                let Ok((socket, _)) = listener.accept() else {
                    return;
                };
                if stop.load(Ordering::Acquire) {
                    return;
                }
                let (log, closed, stalled) =
                    (Arc::clone(&log), Arc::clone(&closed), Arc::clone(&stalled));
                std::thread::spawn(move || {
                    serve(socket, reply, &log, &stalled);
                    closed.bump();
                });
            }
        });
        server
    }

    /// 同 [`Server::start`]，只是列模型的 GET（路径以 `/models` 结尾）一律照 `models` 回、不占剧本：真的供应商列模型和说话是两个
    /// 地址，界面在后台列模型不该吃掉剧本里给说话准备的那一份。剧本照收到请求的先后一份份回，用完了的只记下请求、不回就关；
    /// 收到的请求连同这些 GET 照样记下。
    ///
    /// # Panics
    ///
    /// 本机回环上绑不了端口。
    pub fn start_listing(replies: Vec<Reply>, models: Reply) -> Server {
        let (listener, port) = bind();
        let server = Server::empty(port);
        let log = Arc::clone(&server.received);
        let closed = Arc::clone(&server.closed);
        let stalled = Arc::clone(&server.stalled);
        let stop = Arc::clone(&server.stop);
        let script = Arc::new(Mutex::new(std::collections::VecDeque::from(replies)));
        std::thread::spawn(move || {
            loop {
                let Ok((mut socket, _)) = listener.accept() else {
                    return;
                };
                if stop.load(Ordering::Acquire) {
                    return;
                }
                let (log, script, models) = (Arc::clone(&log), Arc::clone(&script), models.clone());
                let (closed, stalled) = (Arc::clone(&closed), Arc::clone(&stalled));
                std::thread::spawn(move || {
                    // 同旧的：请求读不全的不算一个断开的连接。
                    let Some(request) = read_request(&mut socket) else {
                        return;
                    };
                    // 带参数的也算（Anthropic 列模型是 `/models?limit=1000`，2026-11-28 帮手六十四：原来它取走了一份剧本）。
                    let path = request.path.split('?').next().unwrap_or_default();
                    let listing = request.method == "GET" && path.ends_with("/models");
                    let reply = match listing {
                        true => Some(models),
                        false => script
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .pop_front(),
                    };
                    log.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(request);
                    if let Some(reply) = reply {
                        respond(socket, reply, &stalled);
                    }
                    closed.bump();
                });
            }
        });
        server
    }

    fn empty(port: u16) -> Server {
        Server {
            base_url: format!("http://127.0.0.1:{port}/v1"),
            received: Arc::default(),
            closed: Arc::default(),
            stalled: Arc::default(),
            port,
            stop: Arc::default(),
        }
    }

    /// 收到的请求，照先后。
    pub fn received(&self) -> Vec<Received> {
        self.received
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// 等到有 `count` 个连接断开，最多等五秒。
    ///
    /// # Panics
    ///
    /// 五秒内没等到。
    pub fn wait_closed(&self, count: usize) {
        let waited = self.closed.wait_for(count, Duration::from_secs(5));
        assert!(waited, "五秒内对方没有断开连接");
    }

    /// 等到有 `count` 个连接停住（剧本里停住之前的都回完了），最多等五秒。
    ///
    /// # Panics
    ///
    /// 五秒内没等到。
    pub fn wait_stalled(&self, count: usize) {
        let waited = self.stalled.wait_for(count, Duration::from_secs(5));
        assert!(waited, "五秒内没有连接停住");
    }
}

/// 一个连接：读请求，照剧本回。停住的时候说一声。
fn serve(mut socket: TcpStream, reply: Reply, log: &Mutex<Vec<Received>>, stalled: &Counter) {
    let Some(request) = read_request(&mut socket) else {
        return;
    };
    log.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(request);
    respond(socket, reply, stalled);
}

/// 读完请求以后照 `reply` 回：`HTTP/1.1 <状态> X`、剧本的头、`Connection: close`，再一步一步写响应体，写完关掉写的那一半。
fn respond(mut socket: TcpStream, reply: Reply, stalled: &Counter) {
    for piece in &reply.body {
        match piece {
            Piece::HoldHead(wait) => std::thread::sleep(*wait),
            _ => break,
        }
    }
    let mut head = format!("HTTP/1.1 {} X\r\n", reply.status);
    for (name, value) in &reply.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("Connection: close\r\n\r\n");
    if socket.write_all(head.as_bytes()).is_err() {
        return;
    }
    for piece in reply.body {
        match piece {
            Piece::Bytes(bytes) => {
                if socket.write_all(&bytes).is_err() || socket.flush().is_err() {
                    return;
                }
            }
            Piece::Wait(duration) => std::thread::sleep(duration),
            Piece::Stall => {
                // 停住，直到对方断开：读到 0 个字节（或者读出错）就是断开了。
                stalled.bump();
                let mut buffer = [0u8; 64];
                while matches!(socket.read(&mut buffer), Ok(read) if read > 0) {}
                return;
            }
            Piece::Drop => return,
            Piece::Gate(gate) => {
                gate.wait();
            }
            Piece::HoldHead(_) => {}
        }
    }
    // 同旧的 tokio `shutdown`：只关写的那一半，对方读到结尾。
    if socket.shutdown(Shutdown::Write).is_err() {}
}

/// 读一个请求：请求行、头、照 `Content-Length` 读请求体。
fn read_request(socket: &mut TcpStream) -> Option<Received> {
    let mut data = Vec::new();
    let mut buffer = [0u8; 4096];
    let head_end = loop {
        if let Some(position) = find(&data, b"\r\n\r\n") {
            break position;
        }
        let read = socket.read(&mut buffer).ok()?;
        if read == 0 {
            return None;
        }
        data.extend_from_slice(&buffer[..read]);
    };
    let head = String::from_utf8_lossy(&data[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_string();
    let path = first.next()?.to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse().ok())
        .unwrap_or(0);
    let mut body = data[head_end + 4..].to_vec();
    while body.len() < length {
        let read = socket.read(&mut buffer).ok()?;
        if read == 0 {
            return None;
        }
        body.extend_from_slice(&buffer[..read]);
    }
    Some(Received {
        method,
        path,
        headers,
        body,
    })
}

fn find(data: &[u8], needle: &[u8]) -> Option<usize> {
    data.windows(needle.len())
        .position(|window| window == needle)
}
