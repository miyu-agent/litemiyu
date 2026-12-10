//! 阻塞式的 HTTP/1.1 客户端，直接架在 rustls 上。
//!
//! 不用异步：一次请求在调用的那条线程上做完，回应的正文边读边交（[`Response`] 是 [`BufRead`](std::io::BufRead)），SSE
//! 用 [`Sse`] 一个事件一个事件地读。取消靠另一条线程叫 [`Cancel::cancel`]：它关掉连接，正在读写的那一方马上出错。
//!
//! 只说 HTTP/1.1。加密、证书校验用 rustls（ring），调用的一方给 [`rustls::ClientConfig`]（信哪些根证书由它定）；这里把 ALPN
//! 定成 `http/1.1`。
//!
//! 要有的：
//! - 网址：`http`、`https`，主机名、IPv4、方括号的 IPv6，端口，路径和查询原样。
//! - 请求：方法、头、正文（[`Body`]：先问长度写 `Content-Length`，再写进连接；不要求调用的一方先拼出整份）。
//! - 回应：状态行、头（名字不分大小写）、正文：`Content-Length`、`Transfer-Encoding: chunked`、都没有的读到关。`1xx` 跳过。
//! - 代理：照环境变量 `HTTPS_PROXY`、`HTTP_PROXY`、`ALL_PROXY`、`NO_PROXY`（小写的也认，同 litemiyu），只认 `http://` 的代理
//!   （可以带 `user:pass@`，发 `Proxy-Authorization: Basic`）。`https` 的目标走 `CONNECT`，`http` 的目标照绝对网址发给代理。
//!   回环地址（`localhost`、`127.0.0.0/8`、`::1`）一律直连。
//! - 超时：连接（默认 30 秒，同 litemiyu）、读（两次读到字节之间最多等多久，默认 5 分钟：模型想得久的时候连接上很久没有字）。
//! - 连接复用：同一个主机（连同端口、代理）留一条空着的连接，上一个回应读到了头、对方没说 `Connection: close` 才留。拿空着
//!   的连接发请求以前先不阻塞地看一眼对方关没关（对方关掉闲着的连接很常见），关了的换一条新的；请求还没写完就断了的，换一条
//!   新连接重发一次。写完以后才断的不重发，照出错交回（对方可能已经收下了，2026-11-28 帮手八十一，清单乙 3）。
//! - 错：分清连不上、超时、被取消、TLS、对方说的不是 HTTP，报给人看的字里不带请求的正文和头里的 key。
//!
//! - 解压：取模型目录时请求 gzip，[`Gunzip`] 边读边解（RFC 1952，2026-12-01 帮手一百一十八）。
//!
//! 正文在 [`Response`] 的 `Read`/`BufRead` 上读，出的错是 [`std::io::Error`]，里面装着 [`Error`]：用 `Error::from(io_err)`
//! 换回来。超时的 `kind()` 是 `TimedOut`；取消的是 `Other`，内容是 [`Error::Cancelled`]；正文没读完连接就断了的是
//! `UnexpectedEof`；对方说的不对是 `InvalidData`。

mod cancel;
mod client;
mod conn;
mod dial;
mod error;
pub mod gzip;
mod proxy;
mod redirect;
mod response;
mod sse;
mod tls;
mod url;

pub use cancel::Cancel;
pub use client::Client;
pub use conn::Until;
pub use error::Error;
pub use gzip::Gunzip;
pub use proxy::Proxies;
pub use response::Response;
pub use sse::{EVENT_LIMIT, Sse, TOTAL_LIMIT};
pub use tls::provider;
pub use url::Url;

use std::io::{self, Write};

/// 请求的正文：先问长度，再写。两次之间内容不许变。拿空着的连接发、还没写完对方就关了的，会换一条连接再调一次 `write_to`，
/// 所以 `write_to` 要能从头再写一遍。
// `len` 是定好的接口；空的正文照样写 `Content-Length: 0`，用不着 `is_empty`。
#[allow(clippy::len_without_is_empty)]
pub trait Body {
    fn len(&mut self) -> io::Result<u64>;
    fn write_to(&mut self, out: &mut dyn Write) -> io::Result<()>;
}

/// 一段现成的字节当正文。
impl Body for &[u8] {
    fn len(&mut self) -> io::Result<u64> {
        Ok(<[u8]>::len(self) as u64)
    }
    fn write_to(&mut self, out: &mut dyn Write) -> io::Result<()> {
        out.write_all(self)
    }
}

/// 一次请求。
pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a Url,
    /// 额外的头。`Host`、`Content-Length`、`Transfer-Encoding`、`Connection` 由客户端定，这里给了的不写。
    pub headers: &'a [(&'a str, &'a str)],
    pub body: Option<&'a mut dyn Body>,
}

/// 会话恢复只记几台服务器（帮手五十八，2026-11-27）：rustls 默认记 256 个会话，照每台 8 个分是 32 台，建配置时先把 32 台的
/// 位置分配好（约 15.9 kB）。这个程序同时来往的就几台（模型的服务、取模型目录、MCP），记 8 台：64 个会话。每台照旧最多记 8 个
/// TLS 1.3 的票，TLS 1.2 照旧能用会话编号和票恢复，同默认的一样，只是位置少；超过 8 台时最早记的那台让出来，下次连它完整握手。
pub fn resuming(mut config: rustls::ClientConfig) -> rustls::ClientConfig {
    config.resumption = rustls::client::Resumption::in_memory_sessions(SESSIONS);
    config
}

/// [`resuming`] 记几个会话：rustls 照每台 8 个分成 8 台。
pub const SESSIONS: usize = 64;
