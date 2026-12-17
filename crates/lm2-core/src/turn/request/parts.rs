//! 从 `request.rs` 挪出来的几样小的（那一份超了 500 行）：记每一块的起止、放不放得进窗口、供应商报错的原话、取不出的 blob、证书验不过、
//! 一次请求收完了的那几样（[`Got`]）、发给谁（[`To`]）。

use std::io;
use std::time::Duration;

use super::{Conn, Failure, Piece, Session, fail};
use crate::openai;

/// 记每一块的起止：块的编号（0 思考、1 回答、2 起是第几次调用加 2）、头一段和最后一段到的毫秒。
pub(super) fn mark(spans: &mut Vec<(u64, u64, u64)>, block: u64, now: u64) {
    match spans.iter_mut().find(|s| s.0 == block) {
        Some(span) => span.2 = now,
        None => spans.push((block, now, now)),
    }
}

pub(super) fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// 这一份请求放不进窗口（同旧程序 `route/choice.rs` 的 `fits`：用量不比窗口小）：不发，照上下文太长报（回合照它先压缩再来）。
/// 不知道窗口的照放得下。
pub(super) fn too_long(s: &Session, conn: &Conn) -> Option<Failure> {
    let window = conn.window_now()?;
    let used = crate::turn::compact::used(s, conn).ok()?;
    (used >= window).then(|| {
        fail(
            "context_too_long",
            format!(
                "request of about {used} tokens fits no candidate's window: {} {window}",
                conn.label
            ),
        )
    })
}

/// 供应商回的报错：JSON 里有 `error.message` 的取它，不然照原文。
pub(crate) fn error_message(text: &str) -> String {
    let mut message = String::new();
    let mut src = text.as_bytes();
    let mut r = lm2_json::Reader::new(&mut src);
    let found = r.object(&mut |k, r| {
        if k != "error" {
            return r.skip();
        }
        if r.peek()? == Some(lm2_json::Token::Str) {
            return r.string_into(&mut message);
        }
        r.object(&mut |k, r| {
            if k == "message" {
                r.string_into(&mut message)
            } else {
                r.skip()
            }
        })
    });
    if found.is_ok() && !message.is_empty() {
        message
    } else {
        text.trim().chars().take(300).collect()
    }
}

/// 拼请求体时编码要用的 blob 取不出来的那一句（[`crate::drivers::media::Unreadable`]）；别的错是 `None`。
pub(super) fn blob(e: &io::Error) -> Option<String> {
    e.get_ref()
        .and_then(|inner| inner.downcast_ref::<crate::drivers::media::Unreadable>())
        .map(ToString::to_string)
}

/// 什么都还没收到就报了编码要用的 blob 取不出来（[`blob`] 交回的那一句，FL-7 照它重数再发）。
pub(super) fn blob_lost(e: &(Failure, Option<Got>)) -> bool {
    e.1.is_none() && crate::drivers::media::Unreadable::said(&e.0.detail)
}

/// TLS 的错是证书验不过（rustls 的 `InvalidCertificate`、`NoCertificatesPresented`，连同主机名拿不来验证书）：重试也不会好。
pub(super) fn certificate(why: &str) -> bool {
    why.starts_with("invalid peer certificate")
        || why.starts_with("peer sent no certificates")
        || why == "主机名不能拿来验证书"
}

/// 这一段是新的内容：有字的回答、思考，开始一次调用，调用的参数又来了一段。
pub(super) fn news(p: &Piece<'_>) -> bool {
    match p {
        Piece::Reasoning(t) | Piece::Text(t) | Piece::CallArgs { text: t, .. } => !t.is_empty(),
        Piece::Call { .. } => true,
    }
}

/// 收到一段：头一段的时刻，这一块的起止（`now` 是发出去以后的毫秒）。
pub(super) fn on_piece(
    p: &Piece<'_>,
    now: u64,
    first: &mut Option<u64>,
    spans: &mut Vec<(u64, u64, u64)>,
) {
    first.get_or_insert(now);
    let block = match p {
        Piece::Reasoning(_) => 0,
        Piece::Text(_) => 1,
        Piece::Call { index, .. } | Piece::CallArgs { index, .. } => 2 + *index as u64,
    };
    mark(spans, block, now);
}

/// 一次请求收完了：回答、出第一个字、整次的毫秒、每一块的起止。
pub(in crate::turn) struct Got {
    pub reply: openai::Reply,
    pub first: Option<u64>,
    pub ms: u64,
    pub spans: Vec<(u64, u64, u64)>,
}

/// 发给谁：会话头的种子（[`crate::models::headers::seed`]），另走一条路径的（DeepSeek 接着写，`continuing.rs`）。
pub(in crate::turn) struct To<'a> {
    pub seed: &'a str,
    pub url: Option<&'a lm2_net::Url>,
}

impl<'a> To<'a> {
    /// 这个会话的请求，照平常的路径。
    pub fn session(s: &'a Session) -> To<'a> {
        To {
            seed: crate::models::headers::seed(&s.meta),
            url: None,
        }
    }
}
