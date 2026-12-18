//! 旧式的网址服务（MCP 2024-11-05 的「HTTP with SSE」，2025-03-26 起被 Streamable HTTP 取代）：GET 配置的网址开一条不结束的
//! 事件流，服务先发一个 `endpoint` 事件给出收消息的地址，客户端的每个请求、通知 POST 到那里，回应从事件流上回来。
//!
//! - 什么时候走这一路：配置写了 `transport = "sse"` 的直接走；只写了 `url` 的先照新式 POST，被拒了才走（[`Failed::Refused`]，
//!   `server.rs`）。
//! - 读：一条线程（[`READER_STACK`]）GET、等 `endpoint`、之后一个事件一条地读：回应交给在等的那一个，服务反过来的请求当场 POST
//!   回去（`ping` 回空的，别的「没有这个方法」），「工具变了」数一次。流完了、读断了、一个事件过了 [`LINE_LIMIT`]，这条连接就断了，
//!   在等的都收到 [`Failed::Closed`]。事件流用一个读不限时的客户端（安静的流不算断）；收掉服务、丢掉连接时取消它。
//! - `endpoint`：相对的地址对着事件流的地址解析；只认同源的（协议、主机、端口都相同），别的源不认、这次连不上（同官方 TypeScript
//!   SDK 的客户端：不然服务能让我们把带着令牌的请求发到别的主机上）。
//! - 发：调的那条线程 POST，一条小线程看着时限和停没停（同 `http.rs`）。回 `2xx` 的算送到了；`404` 的是服务不记得这条连接了，
//!   算断了；别的错同 `http.rs` 照 `-32000` 和一句原因交。
//! - 等：照编号等回应，每 [`TICK`] 看一眼停没停、到没到时限；不等了的发 `notifications/cancelled`（握手那几个不发）。
//! - 日志里不写网址（`endpoint` 的地址里常有会话编号，有的服务把密钥放在查询串里）。

use crate::mpsc;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use lm2_net::{Cancel, Client, Request, Sse as Events, Url};

use super::failed::{self, Failed, Incoming, LINE_LIMIT, Stop};
use super::json::J;

/// 读事件流那条线程的栈：要建连接（TLS 握手）、认 JSON（不递归），同后台起服务的线程。
const READER_STACK: usize = 256 * 1024;

/// 看着一次 POST、到点关掉它的那条小线程的栈（同 `http.rs`）。
const WATCH_STACK: usize = 32 * 1024;

/// 等回应时多久看一眼停没停。
const TICK: Duration = super::outlet::TICK;

/// 发通知、回服务的请求最多等多久（同 `http.rs`）。
const NOTICE_WAIT: Duration = Duration::from_secs(1);
const ANSWER_WAIT: Duration = Duration::from_secs(10);

/// POST 的回应体最多读多少（旧式服务回的是 `Accepted` 这一类）。
const REPLY_LIMIT: u64 = 64 * 1024;

/// 对方回错时当作的 JSON-RPC 错误码（同 `http.rs`）。
const HTTP_ERROR: i64 = -32000;

#[optimize(size)]
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 读的一头和发请求的一方共用的。
struct Shared {
    /// 发 POST 的客户端（读时限照默认）。
    client: Client,
    /// `endpoint` 事件给的地址：到了才有。
    endpoint: OnceLock<Url>,
    headers: Vec<(String, String)>,
    log: PathBuf,
    waiting: Mutex<HashMap<u64, mpsc::Sender<Result<J, J>>>>,
    open: AtomicBool,
    changes: AtomicU64,
    /// 关掉事件流。
    stream: Cancel,
}

/// 连着的一个旧式服务。
pub(crate) struct Sse {
    shared: Arc<Shared>,
    next: AtomicU64,
}

impl Sse {
    /// GET `url`（`stream` 是读不限时的客户端，`post` 发消息用），等 `endpoint` 事件最多 `wait`，`stop` 了不等。
    #[optimize(size)]
    pub(crate) fn open(
        (post, stream): (Client, Client),
        url: Url,
        headers: Vec<(String, String)>,
        log: PathBuf,
        (wait, stop): (Duration, Stop<'_>),
    ) -> Result<Sse, Failed> {
        let shared = Arc::new(Shared {
            client: post,
            endpoint: OnceLock::new(),
            headers,
            log,
            waiting: Mutex::new(HashMap::new()),
            open: AtomicBool::new(true),
            changes: AtomicU64::new(0),
            stream: Cancel::new(),
        });
        let (found, endpoint) = mpsc::channel::<Result<(), String>>();
        let reading = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("mcp-sse".into())
            .stack_size(READER_STACK)
            .spawn(move || listen(&stream, &url, &reading, &found))
            .map_err(|_| Failed::Closed)?;
        // 从这里起丢掉它就关掉事件流（[`Drop`]）。
        let sse = Sse {
            shared,
            next: AtomicU64::new(1),
        };
        let deadline = Instant::now() + wait;
        loop {
            match endpoint.recv_timeout(TICK) {
                Ok(Ok(())) => return Ok(sse),
                Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(Failed::Closed);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if stop() {
                return Err(Failed::Stopped);
            }
            if Instant::now() >= deadline {
                sse.shared.note("no endpoint event in time");
                return Err(Failed::TimedOut);
            }
        }
    }

    #[optimize(size)]
    pub(crate) fn is_open(&self) -> bool {
        self.shared.open.load(Ordering::SeqCst)
    }

    #[optimize(size)]
    pub(crate) fn changes(&self) -> u64 {
        self.shared.changes.load(Ordering::SeqCst)
    }

    /// 发请求 `method`，等回应（同 [`super::stdio::Pipe::ask`]）。
    #[optimize(size)]
    pub(crate) fn ask(
        &self,
        method: &str,
        params: J,
        wait: Option<Duration>,
        stop: Stop<'_>,
        cancel: bool,
    ) -> Result<J, Failed> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (reply, answer) = mpsc::channel();
        {
            let mut waiting = lock(&self.shared.waiting);
            if !self.is_open() {
                return Err(Failed::Closed);
            }
            waiting.insert(id, reply);
        }
        let deadline = wait.map(|w| Instant::now() + w);
        let sent = self
            .shared
            .post(&failed::request(id, method, params), deadline, stop);
        let mut gave_up = sent.err();
        while gave_up.is_none() {
            match answer.recv_timeout(TICK) {
                Ok(Ok(result)) => return Ok(result),
                Ok(Err(error)) => return Err(failed::rpc(&error)),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Failed::Closed),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if stop() {
                gave_up = Some(Failed::Stopped);
            } else if deadline.is_some_and(|d| Instant::now() >= d) {
                gave_up = Some(Failed::TimedOut);
            }
        }
        let why = gave_up.unwrap_or(Failed::Closed);
        let was_waiting = lock(&self.shared.waiting).remove(&id).is_some();
        if was_waiting && cancel && matches!(why, Failed::Stopped | Failed::TimedOut) {
            self.tell(
                "notifications/cancelled",
                J::obj()
                    .with("requestId", J::Num(id.to_string()))
                    .with("reason", J::str_of("the caller stopped waiting")),
            );
        }
        Err(why)
    }

    /// 发通知：最多等 [`NOTICE_WAIT`]，回什么都不管（出错的记一行）。
    #[optimize(size)]
    pub(crate) fn tell(&self, method: &str, params: J) {
        if self.is_open() {
            let until = Instant::now() + NOTICE_WAIT;
            let _ = self
                .shared
                .post(&failed::notice(method, params), Some(until), &|| false);
        }
    }

    /// 停：关掉事件流（读的那条线程随之收尾）。
    #[optimize(size)]
    pub(crate) fn finish(&self) {
        self.shared.close();
        self.shared.stream.cancel();
    }
}

impl Drop for Sse {
    #[optimize(size)]
    fn drop(&mut self) {
        self.finish();
    }
}

impl Shared {
    /// 断了：在等的都放下（它们收到 [`Failed::Closed`]）。
    #[optimize(size)]
    fn close(&self) {
        self.open.store(false, Ordering::SeqCst);
        lock(&self.waiting).clear();
    }

    /// POST 一条到 `endpoint` 给的地址：一条小线程每个 [`TICK`] 看一眼，到了 `deadline`、`stop` 了就关掉这次的连接。
    #[optimize(size)]
    fn post(&self, line: &[u8], deadline: Option<Instant>, stop: Stop<'_>) -> Result<(), Failed> {
        let Some(endpoint) = self.endpoint.get() else {
            return Err(Failed::Closed);
        };
        let cancel = Cancel::new();
        let (done, finished) = mpsc::channel::<()>();
        let gave_up: Mutex<Option<Failed>> = Mutex::new(None);
        let (gave_up, watched) = (&gave_up, &cancel);
        std::thread::scope(|scope| {
            let watching = std::thread::Builder::new()
                .name("mcp-wait".into())
                .stack_size(WATCH_STACK)
                .spawn_scoped(scope, move || {
                    loop {
                        match finished.recv_timeout(TICK) {
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            _ => return,
                        }
                        let why = if stop() {
                            Some(Failed::Stopped)
                        } else if deadline.is_some_and(|d| Instant::now() >= d) {
                            Some(Failed::TimedOut)
                        } else {
                            None
                        };
                        if let Some(why) = why {
                            *lock(gave_up) = Some(why);
                            watched.cancel();
                            return;
                        }
                    }
                })
                .map_err(|_| Failed::Closed)?;
            let result = self.send(endpoint, line, &cancel);
            drop(done);
            let _ = watching.join();
            match lock(gave_up).take() {
                Some(why) => Err(why),
                None => result,
            }
        })
    }

    /// 发一次 POST、读掉回应。
    #[optimize(size)]
    fn send(&self, endpoint: &Url, line: &[u8], cancel: &Cancel) -> Result<(), Failed> {
        let mut headers: Vec<(&str, &str)> = vec![("Content-Type", "application/json")];
        headers.extend(self.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        let mut body = line.strip_suffix(b"\n").unwrap_or(line);
        let request = Request {
            method: "POST",
            url: endpoint,
            headers: &headers,
            body: Some(&mut body),
        };
        let mut response = match self.client.send(request, cancel) {
            Ok(response) => response,
            Err(lm2_net::Error::Cancelled) => return Err(Failed::Stopped),
            Err(e) => return Err(self.failed(&format!("cannot reach the server: {e}"))),
        };
        let status = response.status;
        let mut text = Vec::new();
        let _ = (&mut response).take(REPLY_LIMIT).read_to_end(&mut text);
        if (200..300).contains(&status) {
            return Ok(());
        }
        if status == 404 {
            self.note("the server no longer knows this connection (HTTP 404)");
            self.close();
            return Err(Failed::Closed);
        }
        let shown: String = String::from_utf8_lossy(&text).chars().take(200).collect();
        Err(self.failed(&format!("HTTP {status}: {}", shown.trim())))
    }

    /// 对方回错：记一行，当一条 JSON-RPC 错误交回。
    #[optimize(size)]
    fn failed(&self, why: &str) -> Failed {
        self.note(why);
        Failed::Rpc {
            code: HTTP_ERROR,
            message: why.to_owned(),
            data: None,
        }
    }

    /// 事件流上来的一条消息：回应交给在等的，服务的请求当场回，通知照种类办。
    #[optimize(size)]
    fn handle(&self, data: &str) {
        match failed::parse(data.as_bytes()) {
            Incoming::Answer(id, outcome) => {
                if let Some(reply) = lock(&self.waiting).remove(&id) {
                    let _ = reply.send(outcome);
                }
            }
            Incoming::Request(id, method) => {
                let until = Instant::now() + ANSWER_WAIT;
                let _ = self.post(&failed::answer(id, &method), Some(until), &|| false);
            }
            Incoming::Notice(method, _) => {
                if method == "notifications/tools/list_changed" {
                    self.changes.fetch_add(1, Ordering::SeqCst);
                    super::keeper::poke();
                }
            }
            Incoming::Bad => {}
        }
    }

    /// 往服务的日志追加一行。写不进的不管。
    #[optimize(size)]
    fn note(&self, line: &str) {
        if let Ok(mut file) = super::stdio::stderr(&self.log) {
            let _ = writeln!(file, "{line}");
        }
    }
}

/// 读事件流的那条线程：等到 `endpoint` 的告诉 `found`，之后一直读到流断了。不是被关掉的，原因记进日志（还在等 `endpoint` 的
/// 那一方也收到）。
#[optimize(size)]
fn listen(client: &Client, url: &Url, shared: &Shared, found: &mpsc::Sender<Result<(), String>>) {
    let why = match read(client, url, shared, found) {
        Ok(()) => "the event stream ended".to_owned(),
        Err(why) => why,
    };
    if !shared.stream.is_cancelled() {
        shared.note(&why);
        let _ = found.send(Err(why));
    }
    shared.close();
}

/// GET、认 `endpoint`、一个事件一条地交给 [`Shared::handle`]。流正常完了的是 `Ok`，别的是原因。
#[optimize(size)]
fn read(
    client: &Client,
    url: &Url,
    shared: &Shared,
    found: &mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    let mut headers: Vec<(&str, &str)> = vec![
        ("Accept", "text/event-stream"),
        ("Cache-Control", "no-cache"),
    ];
    headers.extend(shared.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let request = Request {
        method: "GET",
        url,
        headers: &headers,
        body: None,
    };
    let mut response = client
        .send(request, &shared.stream)
        .map_err(|e| format!("cannot reach the server: {e}"))?;
    let status = response.status;
    let events = response
        .header("content-type")
        .is_some_and(|kind| kind.starts_with("text/event-stream"));
    if !(200..300).contains(&status) || !events {
        return Err(format!("HTTP {status} to the GET, not an event stream"));
    }
    let mut events = Events::new(&mut response).limits(LINE_LIMIT, u64::MAX);
    loop {
        let data = match events.next() {
            Ok(Some(data)) => data.to_owned(),
            Ok(None) => return Ok(()),
            Err(e) if Events::too_big(&e) => {
                return Err(format!("an event is longer than {LINE_LIMIT} bytes"));
            }
            Err(e) => {
                return Err(format!(
                    "the event stream broke off: {}",
                    lm2_net::Error::from(e)
                ));
            }
        };
        let known = shared.endpoint.get().is_some();
        match events.event() {
            "endpoint" if !known => {
                let _ = shared.endpoint.set(endpoint(url, data.trim())?);
                let _ = found.send(Ok(()));
            }
            "" | "message" if known => shared.handle(&data),
            _ => {}
        }
    }
}

/// `endpoint` 事件给的地址 `given` 对着事件流的地址 `base` 解析：绝对的、`//` 开头的、`/` 开头的、`?` 开头的、相对的路径
/// （`.`、`..` 照 RFC 3986 去掉）。不同源的（协议、主机、端口有一样不同）不认。原因里不写地址。
#[optimize(size)]
pub(crate) fn endpoint(base: &Url, given: &str) -> Result<Url, String> {
    let bad = || "the endpoint event does not hold an address".to_owned();
    let given = given.split('#').next().unwrap_or_default();
    if given.is_empty() || given.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(bad());
    }
    let lower = given.to_ascii_lowercase();
    let scheme = if base.https { "https:" } else { "http:" };
    let at = if lower.starts_with("http://") || lower.starts_with("https://") {
        Url::parse(given).map_err(|_| bad())?
    } else if given.starts_with("//") {
        Url::parse(&format!("{scheme}{given}")).map_err(|_| bad())?
    } else if given
        .split(['/', '?'])
        .next()
        .is_some_and(|head| head.contains(':'))
    {
        return Err("the endpoint event names another origin, which is refused".to_owned());
    } else {
        let path = base.path.split('?').next().unwrap_or("/");
        let joined = if given.starts_with('/') {
            given.to_owned()
        } else if given.starts_with('?') {
            format!("{path}{given}")
        } else {
            let dir = &path[..path.rfind('/').map_or(0, |at| at + 1)];
            format!("{dir}{given}")
        };
        Url {
            path: tidy(&joined),
            ..base.clone()
        }
    };
    if (at.https, at.host.as_str(), at.port) != (base.https, base.host.as_str(), base.port) {
        return Err("the endpoint event names another origin, which is refused".to_owned());
    }
    Ok(Url {
        path: tidy(&at.path),
        ..at
    })
}

/// 路径里的 `.`、`..` 去掉（查询照原样）。
#[optimize(size)]
fn tidy(path: &str) -> String {
    let (path, query) = match path.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (path, None),
    };
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    let mut kept: Vec<&str> = Vec::new();
    for (at, part) in parts.iter().enumerate() {
        match *part {
            "." => {}
            ".." => {
                kept.pop();
            }
            part => kept.push(part),
        }
        if at + 1 == parts.len() && matches!(*part, "." | "..") {
            kept.push("");
        }
    }
    let mut out = format!("/{}", kept.join("/"));
    if let Some(query) = query {
        out.push('?');
        out.push_str(query);
    }
    out
}
