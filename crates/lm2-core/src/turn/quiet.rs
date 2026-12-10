//! 读回答时的时限（U-3，2026-12-06 项目主人：「当AI要编辑一个很长的文件，准备时间很长，会出现“模型过长时间没有相应”之类的报错，
//! 然后重新请求？这个设计去掉，毫无意义的设计」）：
//!
//! - **不照安静了多久判错。** 原来 180 秒（照思考强度乘 2～4 倍）没解出新的内容算卡住（`stalled`），整次 30 分钟算超时，丢掉这一次
//!   重发；中转站把整个工具调用攒齐了才发、这期间不发字或者只发保活的，长文件一直攒不完（`limits-audit.md` 第 2 条的实测）。现在
//!   模型不出字就一直等，人在场的用 `Esc` 两下、`Ctrl+C` 自己停；`ask` 有自己的 `--timeout`。连接真的断了（对端关了、重置了、
//!   TCP 保活探不到，`lm2-net` 的 `dial.rs`）照旧报、照旧走重试（[`super::request`]）。会话连模型的客户端不设两次读之间的时限
//!   （`setup/tls.rs` 的 `client_for`）。
//! - **说完了只差 `[DONE]` 的**（解码器报 [`finished`]）：最多再等 10 秒（[`FINISHED_GRACE`]），到了当说完了收尾，不算出错（同
//!   旧程序）。这是这里唯一的时限。
//!
//! 读连接的时限交给 `lm2_net`（[`lm2_net::Until`]：每次真去读以前照它定最多等多久），这里只在说完了的时候把它收短。

use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::Failure;

/// 说完了、只差 `[DONE]` 以后最多再等多久（同旧程序 `FINISHED_GRACE`）。
const FINISHED_GRACE: Duration = Duration::from_secs(10);

/// 一次请求「最晚读到什么时候」：起先不限，说完了收短成 [`FINISHED_GRACE`]。
pub(super) struct Quiet {
    until: lm2_net::Until,
}

thread_local! {
    /// 这条线程正在读的那一次请求：解码器报 [`finished`] 时照它收短。
    static READING: RefCell<Option<lm2_net::Until>> = const { RefCell::new(None) };
}

impl Quiet {
    /// 发出去的这一刻：不限。
    pub(super) fn start() -> Quiet {
        Quiet {
            until: Arc::new(Mutex::new(None)),
        }
    }

    pub(super) fn until(&self) -> lm2_net::Until {
        Arc::clone(&self.until)
    }

    /// 读着读着到了时限：只有说完了以后等 `[DONE]` 的那一小截会到（解码器多半已经当说完了收了），照连不上的那一类报。
    pub(super) fn timed_out(&self) -> Failure {
        super::fail("retryable", lm2_net::Error::Timeout.to_string())
    }

    /// 读这一次回答（`read` 里解码器报 [`finished`] 时照它收短）。
    pub(super) fn reading<T>(&self, read: impl FnOnce() -> T) -> T {
        let before = READING.with(|r| r.replace(Some(self.until())));
        let out = read();
        READING.with(|r| *r.borrow_mut() = before);
        out
    }
}

/// 解码器读到了说完的那一句（`finish_reason`、Anthropic 的 `stop_reason`）：只再等一小截（[`FINISHED_GRACE`]）。不在读请求的
/// 线程上调的什么都不做。
pub(crate) fn finished() {
    READING.with(|r| {
        if let Some(until) = r.borrow().as_ref() {
            let mut at = until.lock().unwrap_or_else(|e| e.into_inner());
            let soon = Instant::now() + FINISHED_GRACE;
            *at = Some(at.map_or(soon, |a| a.min(soon)));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{FINISHED_GRACE, Quiet, finished};
    use std::time::Instant;

    /// U-3：发出去以后不限，读多久都不判错；只有说完了（[`finished`]）才收短成一小截，不在读的线程上调的不动。
    #[test]
    fn there_is_no_limit_until_the_reply_has_finished() {
        let quiet = Quiet::start();
        assert_eq!(*quiet.until.lock().unwrap(), None, "发出去时不限");
        finished();
        assert_eq!(*quiet.until.lock().unwrap(), None, "没在读：不动");
        let before = Instant::now();
        quiet.reading(finished);
        let at = quiet.until.lock().unwrap().expect("说完了收短");
        assert!(at >= before + FINISHED_GRACE && at <= Instant::now() + FINISHED_GRACE);
    }
}
