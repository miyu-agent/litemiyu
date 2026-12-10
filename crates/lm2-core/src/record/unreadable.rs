//! 拼请求时日志里有一条读不懂的记录（2026-11-28 审计第 4 条）：不是这一刻读不了，过一会儿重试也一样坏。原来这个错跟着拼请求的
//! 读写错一起被算成可重试的（`retryable`），日志坏了以后每一轮白重试五次、一个请求也发不出去；现在认得出它，照「其他」报、不重试，
//! 报的时候说日志第几行坏了（`turn/request.rs`）。

use std::fmt;
use std::io;

/// 读不懂的那一条为什么读不懂。
#[derive(Debug)]
pub struct Unreadable(String);

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "日志里有一条读不懂的记录：{}", self.0)
    }
}

impl std::error::Error for Unreadable {}

/// 包成读写错交出去（字和原来一样）。
pub(crate) fn wrap(e: impl fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, Unreadable(e.to_string()))
}

/// `e` 是读不懂的记录（`wrap` 包的）。
pub fn is(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<Unreadable>())
}

/// 拼请求时日志坏了（`detail` 是 [`wrap`] 包的那个错的字）：从头核一遍日志，照实说第几行坏了。别的错不动。
pub(crate) fn locate(detail: &mut String, log: &crate::store::Log) {
    if detail.contains("日志里有一条读不懂的记录")
        && let Ok(Some(bad)) = log.unsound()
    {
        *detail = format!("会话日志第 {} 行坏了，{detail}", bad + 1);
    }
}
