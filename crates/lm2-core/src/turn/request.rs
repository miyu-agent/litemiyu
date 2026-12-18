//! 发一次请求、流式收完回答，出了能再来的错就等一会儿再来（从 `turn.rs` 挪出来）。摘要请求（阶段 2 块三）也走
//! 这里的 [`send`]、[`again`]，只是正文不一样、收到的字交给别处。

use std::io;
use std::time::{Duration, Instant};

use lm2_net::{Cancel, Request};

use super::body::Body;
use super::{Conn, Event, Failure};
use crate::drivers::Driver;
use crate::openai::{self, Piece};
use crate::record;
use crate::store::Session;

mod ending;
mod parts;
pub(in crate::turn) use ending::SUPERSEDED;
pub(crate) use parts::error_message;
pub(super) use parts::{Got, To};
use parts::{blob, blob_lost, certificate, millis, news, on_piece, too_long};

/// 一次出错（[`Failure`]）：没说要等多久的。
pub(super) fn fail(class: &'static str, detail: impl Into<String>) -> Failure {
    Failure {
        class,
        detail: detail.into(),
        wait_ms: None,
    }
}

pub(super) mod backoff;
use backoff::{BUDGET, backoff, limit, second};

/// 供应商说要等的，最多等多久（同旧程序 `WAIT_LIMIT_MS`）：更久的不等，以出错收。
const WAIT_LIMIT_MS: u64 = 120_000;

/// 出错的响应体最多读多少（同旧程序 `ERROR_BODY_LIMIT`）。
const ERROR_BODY_LIMIT: u64 = 64 * 1024;

/// 一次说完了的请求：回答、出第一个字用了多久、整次多久（毫秒），带上了日志的前几行、每一块的起止（重开会话时照它画）。
pub(super) struct Answered {
    pub reply: openai::Reply,
    pub first_ms: Option<u64>,
    pub ms: u64,
    pub timing: record::Timing,
    /// 回答后面编的下一轮截掉了的（`turn/forged.rs`）：记进日志、交给界面截短。
    pub cut: Option<super::forged::Cut>,
}

/// 出了能再来的错就等一会儿再来（同 litemiyu：可重试、卡住、限速、流不对、回复是空的几类；供应商说了要等多久的照它，超过 2 分钟的
/// 不等，没说的照 [`backoff()`] 的表；卡住的连着两次就不再来；从头一次出错起超过 [`BUDGET`] 的不再来；重试不算步数）。`once` 交回的
/// 第二格是已经收到了一半字（摘要请求不再来）。每次要再来先交 `retry`（第几次、错）。
pub(super) fn again<T>(
    cancel: &Cancel,
    retry: &mut dyn FnMut(u32, &Failure),
    once: &mut dyn FnMut() -> Result<T, (Failure, bool)>,
) -> Result<T, Failure> {
    retrying(cancel, &mut |n, f, _| retry(n, f), once, false)
}

/// 同 [`again`]；`cut` 的收到了一半字的照样再来（主请求：半截已经写进日志，`retry` 的第三格是真，调的一方先记一句「回复被截断」，
/// 她接着往下说，同旧程序 `kernel/session/retry.rs`）。
fn retrying<T>(
    cancel: &Cancel,
    retry: &mut dyn FnMut(u32, &Failure, bool),
    once: &mut dyn FnMut() -> Result<T, (Failure, bool)>,
    cut: bool,
) -> Result<T, Failure> {
    retrying_by(cancel, retry, once, cut, second())
}

/// 同 [`retrying`]，表里的一秒是 `second`（测试里缩成几毫秒）。
fn retrying_by<T>(
    cancel: &Cancel,
    retry: &mut dyn FnMut(u32, &Failure, bool),
    once: &mut dyn FnMut() -> Result<T, (Failure, bool)>,
    cut: bool,
    second: Duration,
) -> Result<T, Failure> {
    let mut tried = 0u32;
    // 从头一次出错起花掉的：之后每一次请求本身用的时间，加上照表（或者供应商说的）等的时间。等的那几段照该等多久算，不照
    // 系统实际睡了多久：忙的机器上一次 `sleep` 会多睡一截，表里的一秒缩成几毫秒的测试里，几十次多睡加起来吃掉了表外那
    // 30 格的余量，最后一两次重试没发出去（CI-1，2026-12-10，GitHub 的 macOS 机器上）；真按秒等的时候这一截差不出什么。
    let mut used: Option<Duration> = None;
    let budget = second.saturating_mul(BUDGET as u32);
    loop {
        tried += 1;
        let began = Instant::now();
        let (f, partial) = match once() {
            Ok(answered) => return Ok(answered),
            Err(e) => e,
        };
        // 撤掉重发（`turn/supersede.rs`）：照新的日志马上再发，不等、不算次数、不报重试。
        if f.class == SUPERSEDED && !cancel.is_cancelled() {
            tried -= 1;
            continue;
        }
        let spent = used.map_or(Duration::ZERO, |used| used + began.elapsed());
        let table = backoff(f.class, tried, second);
        if (partial && !cut) || table.is_none() || cancel.is_cancelled() {
            return Err(f);
        }
        let wait = f
            .wait_ms
            .map_or_else(|| table.unwrap_or_default(), Duration::from_millis);
        if wait > Duration::from_millis(WAIT_LIMIT_MS) || spent + wait > budget {
            return Err(f);
        }
        used = Some(spent + wait);
        retry(tried, &f, partial);
        // 等的时候被取消的，交回这一次的错（调的一方照取消算）。每次最多睡 20 毫秒看一眼取消，最后一截只睡剩下的。
        let until = Instant::now() + wait;
        loop {
            if cancel.is_cancelled() {
                return Err(f);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            std::thread::sleep(left.min(Duration::from_millis(20)));
        }
    }
}

/// 回复写到一半断了、接着再来以前记的那一条（不是消息；拼请求时照 `resources/core/facts/reply-cut.txt` 的那一句出，`body/plan.rs`）。
pub(crate) const REPLY_CUT: &[u8] = br#"{"k":"cut"}"#;

/// 发一步的请求（[`retrying`]）：收到一半字就断了的，半截写进日志、记一句「回复被截断」（[`REPLY_CUT`]），等一会儿接着请求，她从
/// 断处接着说（同旧程序，和别的重试一起数次数）。没成的那几次报了的用量加进 `spent`（同旧程序每一次请求的用量都算，功能核对
/// D-5），成了的那一次的在回答里。
pub(super) fn request_again(
    s: &mut Session,
    conn: &Conn,
    cancel: &Cancel,
    on: &mut dyn FnMut(Event<'_>),
    spent: &mut record::Usage,
) -> Result<Answered, Failure> {
    // 几个闭包都要交事、写日志：经 `RefCell` 轮流借。
    let on = std::cell::RefCell::new(on);
    let s = std::cell::RefCell::new(s);
    // 刚没成的那一次报的用量。
    let lost = std::cell::RefCell::new(record::Usage::default());
    let spent = std::cell::RefCell::new(spent);
    let got = retrying(
        cancel,
        &mut |attempt, failure, partial| {
            if partial {
                // 写不进去的话下一次请求里没有这一句，她照样看得到半截。
                let _ = s.borrow_mut().append(REPLY_CUT);
            }
            let lost = std::mem::take(&mut *lost.borrow_mut());
            crate::price::bill::note(&s.borrow(), &lost, &conn.label);
            spent.borrow_mut().add(&lost);
            (on.borrow_mut())(Event::Retry {
                attempt,
                limit: limit(failure.class),
                failure,
                spent: &lost,
            });
        },
        &mut || {
            *lost.borrow_mut() = record::Usage::default();
            request(
                &mut s.borrow_mut(),
                conn,
                cancel,
                &mut **on.borrow_mut(),
                &mut lost.borrow_mut(),
            )
        },
        true,
    );
    if got.is_err() {
        spent.borrow_mut().add(&lost.borrow());
    }
    got
}

/// 一次出错（[`crate::drivers::classify`] 分好的）：上下文太长、报了上限的先记下用出来的窗口（[`Conn::learn`]）。
fn failed(conn: &Conn, got: &crate::drivers::classify::Classified) -> Failure {
    if let Some(limit) = got.limit {
        conn.learn(limit);
    }
    Failure {
        class: got.error.class.as_str(),
        detail: got.error.message.clone(),
        wait_ms: got.error.retry_after_ms,
    }
}

/// 发一次请求（正文是 `body`）、流式收完，收到的每一段交给 `piece`。出错的交回错和已经收到的那一截（流断在中间的）。
pub(super) fn send(
    conn: &Conn,
    to: &To<'_>,
    body: &mut dyn lm2_net::Body,
    cancel: &Cancel,
    piece: &mut dyn FnMut(Piece<'_>),
) -> Result<Got, Box<(Failure, Option<Got>)>> {
    use crate::drivers::classify::{self, Failure as Failed};
    // 用不上的模型（`setup/usable.rs`）：压缩的摘要这类旁路的请求也不发。
    if let Some(why) = conn.unusable() {
        return Err(Box::new((fail("no_model", why), None)));
    }
    let owned = conn.headers(to.seed);
    let headers: Vec<(&str, &str)> = owned
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let req = Request {
        method: "POST",
        url: to.url.unwrap_or(&conn.url),
        headers: &headers,
        body: Some(body),
    };
    let sent = Instant::now();
    // 不照安静了多久判错（U-3，`quiet.rs`）：只有说完了、只差 `[DONE]` 的再等一小截。
    let quiet = super::quiet::Quiet::start();
    // 连不上、断了的照 litemiyu 算可重试的（`retryable`）。
    let mut response = conn
        .client
        // 跟 HTTP 跳转（C-405，照旧程序 `http/resend.rs`；跳到别的主机不带密钥头，`lm2-net` 的 `redirect.rs`）。
        .send_following(req, cancel, Some(quiet.until()))
        .map_err(|e| {
            Box::new(match e {
                lm2_net::Error::Timeout => (quiet.timed_out(), None),
                // 编码要用的 blob 取不出来（2026-11-27 帮手四十一，同旧程序）：「其他」那一类，不重试。
                lm2_net::Error::Io(ref io) if blob(io).is_some() => {
                    (fail("other", blob(io).unwrap_or_default()), None)
                }
                // 重来也不会好的不重试（2026-11-28 帮手九十三，帮手六十九查出）：请求本身写得不对（头、地址里有不许有的字）同旧程序
                // `http/send.rs` 的 `misconfigured`，归「其他」；证书验不过的旧程序当连不上、照重试，这里有意比它严，当场报。
                lm2_net::Error::Url(_) | lm2_net::Error::Request(_) => {
                    (fail("other", e.to_string()), None)
                }
                lm2_net::Error::Tls(ref why) if certificate(why) => {
                    (fail("other", e.to_string()), None)
                }
                // 日志里有一条读不懂（日志坏了，2026-11-28 审计第 4 条）：重试也一样，不重试（[`request`] 补上第几行）。
                lm2_net::Error::Io(ref io) if record::unreadable::is(io) => {
                    (fail("other", io.to_string()), None)
                }
                _ => (fail("retryable", e.to_string()), None),
            })
        })?;
    if response.status / 100 != 2 {
        let mut text = Vec::new();
        // 报错的正文只读开头一截（同旧程序最多 64 KiB）：读不出来的就只照状态码、响应头分。
        let _ = io::Read::read_to_end(
            &mut io::Read::take(&mut response, ERROR_BODY_LIMIT),
            &mut text,
        );
        let heads: Vec<(&str, &str)> = response
            .headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let got = classify::classify(&Failed {
            status: Some(response.status),
            headers: &heads,
            body: &text,
        });
        return Err(Box::new((failed(conn, &got), None)));
    }
    let mut first = None;
    let mut spans = Vec::new();
    let decode = match conn.driver {
        Driver::Chat => openai::stream,
        Driver::Anthropic => crate::drivers::anthropic::stream,
        Driver::Responses => crate::drivers::responses::stream,
    };
    // 中转转来的拒绝说明先扣住（OpenAI Chat，`request/ending.rs` 的 [`ending::Hold`]）。
    let mut hold = ending::Hold::new(conn.driver);
    let reply = quiet.reading(|| {
        decode(&mut response, &mut |p| {
            on_piece(&p, millis(sent.elapsed()), &mut first, &mut spans);
            hold.pass(p, &mut *piece);
        })
    });
    let ms = millis(sent.elapsed());
    spans.sort_unstable();
    // 读到 `[DONE]` 就停了的，把正文剩下的（分块的结尾）读干净，连接才能还回去复用；读不完的照旧关掉。复用不了的连接（对方
    // 关了连接才算正文完了、对方说了要关）不读：读它就是等对方关，对方晚关多久这一轮就晚结束多久，回答画完了还一直「回答
    // 进行中」（2026-11-27 帮手四十六：发行版读到 `[DONE]` 当场收尾）。
    if response.reusable() {
        let _ = io::copy(
            &mut io::Read::take(&mut response, 64 * 1024),
            &mut io::sink(),
        );
    }
    let (mut reply, e) = match reply {
        Ok(reply) if reply.error.is_empty() => {
            hold.release(piece);
            // 停的原因不是正常说完的（`request/ending.rs`）：照流断在中间的那样收。
            let failure = ending::ending(conn.driver, &reply);
            let got = Got {
                reply,
                first,
                ms,
                spans,
            };
            return match failure {
                None => Ok(got),
                Some(f) => Err(Box::new((f, Some(got)))),
            };
        }
        Ok(reply) => (reply, String::new()),
        Err(cut) => *cut,
    };
    // 扣着拒绝说明流就出错了：整段丢掉，照内容被拦截报（同旧程序 `refusal.rs`）。
    if let Some(f) = hold.refused() {
        reply.text.clear();
        spans.retain(|s| s.0 != 1);
        let got = Got {
            reply,
            first,
            ms,
            spans,
        };
        return Err(Box::new((f, Some(got))));
    }
    // 流里报的错照出错分类分（同旧程序：没有状态、没有头）。
    let failure = match reply.error.is_empty() {
        false => failed(conn, &classify::classify(&Failed::stream(&reply.error))),
        // 流断在半段 JSON 上的同旧程序算临时的错（`retryable`），读着读着超时的（只有说完以后等 `[DONE]` 的那一小截会）同连不上，
        // 别的读不懂的是 `bad_stream`。
        true if e.starts_with(crate::drivers::CUT_JSON)
            || e.starts_with(crate::drivers::ENDED_EARLY) =>
        {
            fail("retryable", e)
        }
        true if e.ends_with(&lm2_net::Error::Timeout.to_string()) => quiet.timed_out(),
        // 流超了上限的不重试（同旧程序：同样的请求再发，对方照样回这么大的一条，白发几次、每次都计费）。
        true if crate::drivers::too_big(&e) => fail("other", e),
        true => fail("bad_stream", e),
    };
    let got = Got {
        reply,
        first,
        ms,
        spans,
    };
    Err(Box::new((failure, Some(got))))
}

/// 发一次请求、收完回答。回答写到一半被打断的，把已经收到的字写进日志（不带工具调用），交回的第二格是真；没成的这一次报了的用量
/// 记进 `lost`。回答后面模型编的下一轮先截掉（`turn/forged.rs`）；一个块都没有的照空回复再来；人在它一个字没回时又说了一句的
/// 撤掉重发（`turn/supersede.rs`）。
fn request(
    s: &mut Session,
    conn: &Conn,
    cancel: &Cancel,
    on: &mut dyn FnMut(Event<'_>),
    lost: &mut record::Usage,
) -> Result<Answered, (Failure, bool)> {
    // 先挂上撤掉重发、再定带上日志的前几行：之间落盘的那一句撤掉重发时一定带得上。
    let watch = conn.supersede();
    watch.arm(cancel);
    // 这一次带上日志的前几行：之后别的线程写进来的（回答进行中插的话）下一次再带。
    let seen = s.len();
    if let Some(f) = too_long(s, conn) {
        watch.disarm();
        return Err((f, false));
    }
    let mut plain = Body::new(conn, s, seen);
    // 记进回答的指纹（Anthropic 的思考块，CT-7a1）。
    let bound = plain.bound();
    // 前缀和上一次请求比变没变（同旧程序 `first_difference`）：照这一份请求的形状认。
    let changed = plain.shape().is_ok_and(|shape| conn.changed(shape));
    // 这一次请求里人这一边的外壳（认模型编的下一轮）。
    let shells = plain.shells();
    on(Event::Request {
        seen: seen as u64,
        changed,
    });
    // DeepSeek 接着写被打断的回复（`continuing.rs`）：改好的那一份、另一条路径。
    let (mut rewritten, url) = match super::continuing::body(conn, s, seen, &mut plain) {
        Some((bytes, url)) => (Some(super::continuing::Rewritten(bytes)), Some(url)),
        None => (None, None),
    };
    let to = To {
        url: url.as_ref(),
        ..To::session(s)
    };
    // 头一段内容到了以前撤掉了的，后面到的一段都不交（`turn/supersede.rs`）；头一段以前的空字不交。
    let (mut heard, mut dropped) = (false, false);
    // 思考块的签名对不上被拒的（Anthropic，CT-7a1，[`crate::drivers::anthropic::unbound`]）：一个思考块都不带再发一次，只再发
    // 一次。拒在出字以前，什么都没交出去。
    let mut alone = false;
    // 编码时才发现 blob 没有了的（FL-7）：重数再发一次（[`Body::recount`]），只再发一次。拒在发出以前，什么都没交出去。
    let mut recounted = false;
    let got = loop {
        let body: &mut dyn lm2_net::Body = match &mut rewritten {
            Some(r) => r,
            None => &mut plain,
        };
        let got = send(conn, &to, body, cancel, &mut |piece| {
            if dropped || (!heard && !news(&piece)) {
                return;
            }
            if !heard {
                heard = true;
                if !watch.hear() {
                    dropped = true;
                    return;
                }
            }
            match piece {
                Piece::Reasoning(t) => on(Event::Reasoning(t)),
                Piece::Text(t) => on(Event::Text(t)),
                Piece::Call { index, name } => on(Event::Call { index, name }),
                Piece::CallArgs { index, text } => on(Event::CallArgs { index, text }),
            }
        });
        match got {
            Err(e)
                if !alone
                    && e.1.is_none()
                    && rewritten.is_none()
                    && conn.driver == Driver::Anthropic
                    && crate::drivers::anthropic::unbound(&e.0.detail) =>
            {
                alone = true;
                plain.drop_thinking();
            }
            Err(e) if !recounted && rewritten.is_none() && blob_lost(&e) => {
                recounted = true;
                plain = plain.recount();
            }
            got => break got,
        }
    };
    if watch.disarm() {
        return Err((fail(SUPERSEDED, "撤掉重发"), false));
    }
    match got.map_err(|e| *e) {
        Ok(mut got) => {
            let cut = super::forged::cut(&mut got.reply, &shells);
            if got.reply.text.is_empty() {
                got.spans.retain(|s| s.0 != 1);
            }
            if let Some(f) = ending::empty(&got.reply) {
                *lost = got.reply.usage;
                return Err((f, false));
            }
            ending::number_calls(&mut got.reply, s.len());
            Ok(Answered {
                timing: record::Timing {
                    seen: seen as u64,
                    first: got.first,
                    ms: got.ms,
                    spans: got.spans,
                    bound,
                    alone,
                },
                reply: got.reply,
                first_ms: got.first,
                ms: got.ms,
                cut,
            })
        }
        Err((mut f, None)) => {
            record::unreadable::locate(&mut f.detail, s.log());
            Err((f, false))
        }
        Err((f, Some(mut partial))) => {
            *lost = partial.reply.usage;
            let cut = super::forged::cut(&mut partial.reply, &shells);
            let timing = record::Timing {
                seen: seen as u64,
                first: partial.first,
                ms: partial.ms,
                spans: partial.spans,
                bound,
                alone,
            };
            let partial = partial.reply;
            let got = !partial.text.is_empty() || !partial.reasoning.is_empty();
            if got {
                let kept = openai::Reply {
                    calls: Vec::new(),
                    ..partial
                };
                // 留下已经收到的字；写不进去的话下面报的错已经说明了。
                let _ = s.append(&record::assistant_cut(
                    &kept,
                    &conn.label,
                    Some(&timing),
                    cut.as_ref(),
                ));
            }
            Err((f, got))
        }
    }
}

#[cfg(test)]
mod tests;
