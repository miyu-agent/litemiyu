//! 请求的错，和它在 `io::Error` 里进出的办法。

use std::fmt;
use std::io;

/// 请求的错。
#[derive(Debug)]
pub enum Error {
    /// 网址写得不对。
    Url(&'static str),
    /// 请求本身写得不对（方法、头的名字或者值里有不许有的字，例如换行；正文写出的长度和先报的不一样）。
    Request(&'static str),
    /// 连不上（解析不了主机名、拒绝连接、代理不让 CONNECT 等）。
    Connect(String),
    /// 超时：连接的或者读的。
    Timeout,
    /// 被 [`Cancel`](crate::Cancel) 取消了。
    Cancelled,
    /// TLS 出错（证书不对等）。
    Tls(String),
    /// 对方说的不是能认的 HTTP/1.1。
    Protocol(&'static str),
    /// 别的读写错。
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Url(why) => write!(f, "网址不对：{why}"),
            Error::Request(why) => write!(f, "请求不对：{why}"),
            Error::Connect(why) => write!(f, "连不上：{why}"),
            Error::Timeout => f.write_str("超时了"),
            Error::Cancelled => f.write_str("取消了"),
            Error::Tls(why) => write!(f, "TLS 出错：{why}"),
            Error::Protocol(why) => write!(f, "对方说的不是能认的 HTTP/1.1：{why}"),
            Error::Io(e) => write!(f, "读写出错：{e}"),
        }
    }
}

impl std::error::Error for Error {}

/// 把 `io::Error` 换回 [`Error`]：装着 [`Error`] 的取出来（[`crate::Response`] 读正文时交出的就是这种），超时的系统错
/// （`WouldBlock`、`TimedOut`）算 [`Error::Timeout`]，rustls 的错算 [`Error::Tls`]，别的算 [`Error::Io`]。
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Error {
        let e = match e.downcast::<Error>() {
            Ok(inner) => return inner,
            Err(e) => e,
        };
        if matches!(
            e.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
        ) {
            return Error::Timeout;
        }
        match e.downcast::<rustls::Error>() {
            Ok(tls) => Error::Tls(tls.to_string()),
            Err(e) => Error::Io(e),
        }
    }
}

/// 在 `Read` 里交出去的样子（见模块的说明）。
pub(crate) fn to_io(e: Error) -> io::Error {
    match e {
        Error::Io(e) => e,
        Error::Timeout => io::Error::new(io::ErrorKind::TimedOut, Error::Timeout),
        e @ (Error::Protocol(_) | Error::Tls(_)) => io::Error::new(io::ErrorKind::InvalidData, e),
        e => io::Error::other(e),
    }
}

/// 正文没读完连接就断了。
pub(crate) fn cut() -> Error {
    Error::Io(io::Error::new(
        io::ErrorKind::UnexpectedEof,
        "连接在回应读完以前断了",
    ))
}
