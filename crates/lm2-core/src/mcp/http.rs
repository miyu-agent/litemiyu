//! 网址的服务（照旧程序 `mcp/http.rs`、`mcp/http/answer.rs`，Streamable HTTP）：每个请求、通知 POST 到网址，在调的那条线程上
//! 发完、读完（不用另起读的线程，也不开 GET 那条长连接）。
//!
//! - 每次 POST 带 `Accept: application/json, text/event-stream`、服务给过的 `Mcp-Session-Id`、协议版本 `MCP-Protocol-Version`
//!   （新时代照这一条自己 `_meta` 里写的，旧时代照握手认出来的，握手那一次还没有，不带）、规范的标准请求头、工具参数镜像的头、
//!   配置写的请求头（令牌已经换成 `Authorization`）。
//! - 回来的是 JSON 的整段读完（至多 [`LINE_LIMIT`]）当一条消息；是 SSE 的一个事件一条地读，读到这一次的回应为止，途中服务
//!   反过来的请求另 POST 回去（`ping` 回空的，别的「没有这个方法」），「工具变了」数一次；`202` 的什么都没有。
//! - 对方回错（4xx、5xx、连不上）：回应体是一条 JSON-RPC 错误的原样当它的错（新版服务的 `400` 都这样，探时代的那一头才认得
//!   出是新版的服务），不是的照 `-32000` 和一句原因（`HTTP 500: …`、`cannot reach the server: …`）；往服务的日志写一行。日志里
//!   不写网址：有的服务把密钥放在网址的查询串里。
//! - 会话过期（带着会话编号回 `404`）：这条连接断了（[`Failed::Closed`]），下一次调用从认时代重来。
//! - 不等了（人停了这一轮、到了时限）：一条小线程关掉那次 POST 的连接（新版规范里断开就是取消）；握过手的旧版服务另发一条
//!   `notifications/cancelled`。

use crate::mpsc;
use std::collections::HashMap;
use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use lm2_net::{Cancel, Client, Request, Sse, Url};

use super::failed::{self, Failed, Incoming, LINE_LIMIT, Stop};
use super::http_params::{self, Param};
use super::json::J;

/// 对方回错时当作的 JSON-RPC 错误码（实现自定的范围）。
const HTTP_ERROR: i64 = -32000;

/// 看着一次 POST、到点关掉它的那条小线程的栈。
const WATCH_STACK: usize = 32 * 1024;

/// 发通知、回服务的请求最多等多久（[`Http::post_watched`]）：原来不限，照客户端的读时限（300 秒）等，停下时发的取消也在调的那条
/// 线程上等这么久（2026-11-28 审计第 10 条一并查的）。
const NOTICE_WAIT: Duration = Duration::from_secs(1);
const ANSWER_WAIT: Duration = Duration::from_secs(10);

#[optimize(size)]
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 连着的一个网址。
pub(crate) struct Http {
    client: Client,
    url: Url,
    headers: Vec<(String, String)>,
    log: PathBuf,
    session: Mutex<Option<String>>,
    /// 握手认出来的协议版本（旧时代）。
    version: Mutex<Option<String>>,
    /// 列工具时记下的：工具名到镜像成请求头的参数。
    params: Mutex<HashMap<String, Vec<Param>>>,
    open: AtomicBool,
    next: AtomicU64,
    changes: AtomicU64,
}

/// 一次 POST 的结局：回应体（或者事件流）里认出的这一次的回应。
enum Got {
    Answer(Result<J, J>),
    Nothing,
}

impl Http {
    #[optimize(size)]
    pub(crate) fn new(
        client: Client,
        url: Url,
        headers: Vec<(String, String)>,
        log: PathBuf,
    ) -> Http {
        Http {
            client,
            url,
            headers,
            log,
            session: Mutex::new(None),
            version: Mutex::new(None),
            params: Mutex::new(HashMap::new()),
            open: AtomicBool::new(true),
            next: AtomicU64::new(1),
            changes: AtomicU64::new(0),
        }
    }

    #[optimize(size)]
    pub(crate) fn is_open(&self) -> bool {
        self.open.load(Ordering::SeqCst)
    }

    #[optimize(size)]
    pub(crate) fn changes(&self) -> u64 {
        self.changes.load(Ordering::SeqCst)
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
        if !self.is_open() {
            return Err(Failed::Closed);
        }
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let line = failed::request(id, method, params.clone());
        let got = match self.post_watched(method, &params, &line, Some(id), (wait, stop)) {
            Ok(got) => got,
            Err(why @ (Failed::Stopped | Failed::TimedOut)) => {
                // 新版服务：断开就是取消；握过手的旧版服务另发一条通知。
                if cancel && lock(&self.version).is_some() {
                    self.tell(
                        "notifications/cancelled",
                        J::obj()
                            .with("requestId", J::Num(id.to_string()))
                            .with("reason", J::str_of("the caller stopped waiting")),
                    );
                }
                return Err(why);
            }
            Err(e) => return Err(e),
        };
        match got {
            Got::Answer(Ok(mut result)) => {
                if let Some(version) = result.text("protocolVersion") {
                    *lock(&self.version) = Some(version.to_owned());
                }
                if method == "tools/list" {
                    for line in http_params::screen(&mut result, &mut lock(&self.params)) {
                        self.note(&line);
                    }
                }
                Ok(result)
            }
            Got::Answer(Err(error)) => Err(failed::rpc(&error)),
            Got::Nothing => Err(Failed::Malformed(format!("{method} got no answer"))),
        }
    }

    /// 发通知：回什么都不管（出错的记一行）。
    #[optimize(size)]
    pub(crate) fn tell(&self, method: &str, params: J) {
        if self.is_open() {
            let line = failed::notice(method, params.clone());
            let _ = self.post_watched(method, &params, &line, None, (Some(NOTICE_WAIT), &|| false));
        }
    }

    /// 发一次 POST：一条小线程每 50 毫秒看一眼，`wait` 到了、`stop` 了就关掉这次的连接。
    #[optimize(size)]
    fn post_watched(
        &self,
        method: &str,
        params: &J,
        line: &[u8],
        id: Option<u64>,
        (wait, stop): (Option<Duration>, Stop<'_>),
    ) -> Result<Got, Failed> {
        let cancel = Cancel::new();
        let deadline = wait.map(|w| Instant::now() + w);
        let (done, finished) = mpsc::channel::<()>();
        let gave_up: Mutex<Option<Failed>> = Mutex::new(None);
        let (gave_up, cancel) = (&gave_up, &cancel);
        std::thread::scope(|scope| {
            let watching = std::thread::Builder::new()
                .name("mcp-wait".into())
                .stack_size(WATCH_STACK)
                .spawn_scoped(scope, move || {
                    loop {
                        match finished.recv_timeout(Duration::from_millis(50)) {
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
                            cancel.cancel();
                            return;
                        }
                    }
                })
                .map_err(|_| Failed::Closed)?;
            let result = self.post(method, params, line, id, cancel);
            drop(done);
            let _ = watching.join();
            match lock(gave_up).take() {
                Some(why) => Err(why),
                None => result,
            }
        })
    }

    /// 发一次 POST、读回应。
    #[optimize(size)]
    fn post(
        &self,
        method: &str,
        params: &J,
        line: &[u8],
        id: Option<u64>,
        cancel: &Cancel,
    ) -> Result<Got, Failed> {
        let session = lock(&self.session).clone();
        let asked = params
            .get("_meta")
            .and_then(|meta| meta.text("io.modelcontextprotocol/protocolVersion"))
            .map(str::to_owned);
        let version = asked.or_else(|| lock(&self.version).clone());
        let mut extra = http_params::standard(method, params);
        if method == "tools/call" {
            let name = params.text("name").unwrap_or_default();
            if let Some(marked) = lock(&self.params).get(name) {
                extra.extend(http_params::headers(
                    marked,
                    params.get("arguments").unwrap_or(&J::Null),
                ));
            }
        }
        let mut headers: Vec<(&str, &str)> = vec![
            ("Accept", "application/json, text/event-stream"),
            ("Content-Type", "application/json"),
        ];
        if let Some(session) = &session {
            headers.push(("Mcp-Session-Id", session));
        }
        if let Some(version) = &version {
            headers.push(("MCP-Protocol-Version", version));
        }
        headers.extend(extra.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        headers.extend(self.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        let mut body = line.strip_suffix(b"\n").unwrap_or(line);
        let request = Request {
            method: "POST",
            url: &self.url,
            headers: &headers,
            body: Some(&mut body),
        };
        let mut response = match self.client.send(request, cancel) {
            Ok(response) => response,
            Err(lm2_net::Error::Cancelled) => return Err(Failed::Stopped),
            Err(e) => return self.failed(id, &format!("cannot reach the server: {e}")),
        };
        let status = response.status;
        if status == 404 && session.is_some() {
            self.note("session expired");
            self.open.store(false, Ordering::SeqCst);
            return Err(Failed::Closed);
        }
        if let Some(given) = response.header("mcp-session-id") {
            *lock(&self.session) = Some(given.to_owned());
        }
        let sse = response
            .header("content-type")
            .is_some_and(|kind| kind.starts_with("text/event-stream"));
        let ok = (200..300).contains(&status);
        if sse && ok {
            return self.stream(&mut response, id, cancel);
        }
        let body = match read_body(&mut response) {
            Ok(body) => body,
            Err(_) if cancel.is_cancelled() => return Err(Failed::Stopped),
            Err(why) => return self.failed(id, &why),
        };
        if !ok {
            if let Some((error, said)) = rpc_error(&body, sse) {
                self.note(&format!("HTTP {status}: {said}"));
                return Ok(match id {
                    Some(_) => Got::Answer(Err(error)),
                    None => Got::Nothing,
                });
            }
            let shown: String = String::from_utf8_lossy(&body).chars().take(200).collect();
            // 规范的向后兼容：探时代、握手的那一次被 400、404、405 拒了（回应体不是 JSON-RPC 的错）的，交给认时代的一方退回握手、
            // 再交给起服务的一方试旧式的 HTTP+SSE（`sse.rs`）。
            if id.is_some()
                && session.is_none()
                && matches!(status, 400 | 404 | 405)
                && matches!(method, "server/discover" | "initialize")
            {
                self.note(&format!("HTTP {status}: {}", shown.trim()));
                return Err(Failed::Refused(status));
            }
            return self.failed(id, &format!("HTTP {status}: {shown}"));
        }
        let text = String::from_utf8_lossy(&body);
        let text = text.trim();
        if text.is_empty() {
            return Ok(Got::Nothing);
        }
        Ok(match J::parse(text.as_bytes()) {
            Ok(message) => self.handled(message, id).unwrap_or(Got::Nothing),
            Err(_) => Got::Nothing,
        })
    }

    /// 一段 SSE 回应：一个事件一条地认，读到这一次的回应为止。
    #[optimize(size)]
    fn stream(
        &self,
        response: &mut lm2_net::Response,
        id: Option<u64>,
        cancel: &Cancel,
    ) -> Result<Got, Failed> {
        // 一个事件攒过 [`LINE_LIMIT`] 的边读边停（清单戊 2：原来整个事件攒完了才查，攒的时候不限）；这条流上来回的事件不止这一次
        // 的回应，加起来不限。
        let mut events = Sse::new(response).limits(LINE_LIMIT, u64::MAX);
        loop {
            let data = match events.next() {
                Ok(Some(data)) => data.to_owned(),
                Ok(None) => return Ok(Got::Nothing),
                Err(_) if cancel.is_cancelled() => return Err(Failed::Stopped),
                Err(e) if Sse::too_big(&e) => {
                    return self
                        .failed(id, &format!("the answer is longer than {LINE_LIMIT} bytes"));
                }
                Err(e) => return self.failed(id, &format!("the answer broke off: {e}")),
            };
            if data.len() > LINE_LIMIT {
                return self.failed(id, &format!("the answer is longer than {LINE_LIMIT} bytes"));
            }
            if let Ok(message) = J::parse(data.as_bytes())
                && let Some(got) = self.handled(message, id)
            {
                return Ok(got);
            }
        }
    }

    /// 收到的一条：是这一次的回应的交回；服务反过来的请求回过去，通知照种类办，交回 `None`。
    #[optimize(size)]
    fn handled(&self, message: J, id: Option<u64>) -> Option<Got> {
        match failed::sort(message) {
            Incoming::Answer(got, outcome) if Some(got) == id => Some(Got::Answer(outcome)),
            Incoming::Answer(..) | Incoming::Bad => None,
            Incoming::Request(asked, method) => {
                let line = failed::answer(asked, &method);
                let _ =
                    self.post_watched("", &J::obj(), &line, None, (Some(ANSWER_WAIT), &|| false));
                None
            }
            Incoming::Notice(method, _) => {
                if method == "notifications/tools/list_changed" {
                    self.changes.fetch_add(1, Ordering::SeqCst);
                    super::keeper::poke();
                }
                None
            }
        }
    }

    /// 对方回错：记一行；有编号的当一条 JSON-RPC 错误了结这次请求。
    #[optimize(size)]
    fn failed(&self, id: Option<u64>, why: &str) -> Result<Got, Failed> {
        self.note(why);
        Ok(match id {
            Some(_) => Got::Answer(Err(J::obj()
                .with("code", J::Num(HTTP_ERROR.to_string()))
                .with("message", J::str_of(why)))),
            None => Got::Nothing,
        })
    }

    /// 往服务的日志追加一行。写不进的不管：这只是给人看的线索。
    #[optimize(size)]
    fn note(&self, line: &str) {
        if let Ok(mut file) = super::stdio::stderr(&self.log) {
            let _ = writeln!(file, "{line}");
        }
    }
}

/// 读完一段回应：读断了、超过 [`LINE_LIMIT`] 的交回原因。
#[optimize(size)]
fn read_body(response: &mut lm2_net::Response) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let read = response
        .take(LINE_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("the answer broke off: {}", lm2_net::Error::from(e)))?;
    if read > LINE_LIMIT {
        return Err(format!("the answer is longer than {LINE_LIMIT} bytes"));
    }
    Ok(bytes)
}

/// 回错的回应体（`sse` 的取头一个事件，拆不出的照整段读）是一条 JSON-RPC 错误的：交回那个错和记日志的一句（码和原话）。
#[optimize(size)]
fn rpc_error(body: &[u8], sse: bool) -> Option<(J, String)> {
    let first = sse
        .then(|| {
            let mut src: &[u8] = body;
            let mut events = Sse::new(&mut src as &mut dyn BufRead);
            events.next().ok().flatten().map(str::to_owned)
        })
        .flatten();
    let text = first.unwrap_or_else(|| String::from_utf8_lossy(body).trim().to_owned());
    let message = J::parse(text.as_bytes()).ok()?;
    let error = message.get("error")?.clone();
    let code = error.get("code")?.as_i64()?;
    let said: String = error
        .text("message")
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect();
    Some((error, format!("{code} {said}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_json_rpc_error_body_is_handed_back_as_it_is() {
        let body = br#"{"jsonrpc":"2.0","id":"x","error":{"code":-32022,"message":"unsupported","data":{"supported":["2026-07-28"]}}}"#;
        let (error, said) = rpc_error(body, false).unwrap();
        assert_eq!(said, "-32022 unsupported");
        assert!(error.get("data").is_some());
        let sse = b"event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":-1,\"message\":\"no\"}}\n\n";
        assert_eq!(rpc_error(sse, true).unwrap().1, "-1 no");
        assert!(rpc_error(b"<html>oops</html>", false).is_none());
        assert!(rpc_error(br#"{"result":{}}"#, false).is_none());
    }
}
