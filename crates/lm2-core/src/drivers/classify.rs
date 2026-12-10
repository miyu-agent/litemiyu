//! 出错分类（2026-11-27 帮手四十三，照 litemiyu `lm-kernel/src/drivers/classify.rs` 原样搬）：HTTP 状态、响应头、响应体，分成
//! 几类，附带要等多久、原话、上下文太长时报了的上限。三种接口的请求出错（不是 2xx）、流里报的错都走这里。
//!
//! 照 opencode 的先后，先对上的算：上下文超长、被内容策略拦截、额度用完、认证失败、限速、可重试（`x-should-retry` 说了的照它）、
//! 其他。说法的清单用 opencode、pi 收集的并集，全部小写以后找子串。分类的名字是会话日志、界面、`ask` 的 `class`
//! （[`ErrorClass::as_str`]）。

use lm2_json::raw::fields;

mod excess;

/// 出了错的一次请求：状态、响应头、响应体。流里报的错没有状态，也没有头。
#[derive(Debug, Clone, Copy)]
pub struct Failure<'a> {
    /// HTTP 状态；流里报的错没有。
    pub status: Option<u16>,
    /// 响应头，名字不分大小写。
    pub headers: &'a [(&'a str, &'a str)],
    /// 响应体。
    pub body: &'a [u8],
}

impl<'a> Failure<'a> {
    /// 流里报的错：只有一段 JSON。
    pub fn stream(body: &'a [u8]) -> Failure<'a> {
        Failure {
            status: None,
            headers: &[],
            body,
        }
    }
}

/// 分出来的类（同旧程序 `ErrorClass` 里分类这一层交得出的几种）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorClass {
    ContextTooLong,
    ContentPolicy,
    Quota,
    Auth,
    RateLimited,
    Retryable,
    Unclassified,
}

impl ErrorClass {
    /// 日志、界面、`ask` 里的写法（同旧程序 `ErrorClass` 的 serde 写法；没分出来的写 `other`）。
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorClass::ContextTooLong => "context_too_long",
            ErrorClass::ContentPolicy => "content_policy",
            ErrorClass::Quota => "quota",
            ErrorClass::Auth => "auth",
            ErrorClass::RateLimited => "rate_limited",
            ErrorClass::Retryable => "retryable",
            ErrorClass::Unclassified => "other",
        }
    }
}

/// 一次出错：分类、原话、HTTP 状态码、供应商说了要等多久。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallError {
    pub class: ErrorClass,
    pub message: String,
    pub status: Option<u16>,
    pub retry_after_ms: Option<u64>,
}

/// 分好的类。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classified {
    pub error: CallError,
    /// 超长的超了多少 token：原话里解析不出来的没有。
    pub excess: Option<u64>,
    /// 超长的报了的上限 N：记下用出来的窗口（[`crate::models::learned`]）。别的分类、原话里没说的没有。
    pub limit: Option<u64>,
}

/// 超长的报错原话（小写以后）里超了多少 token（[`excess::excess`]）：截短重试的摘要请求照它截（`turn/compact/summary.rs`）。
pub(crate) fn excess_in(text: &str) -> Option<u64> {
    excess::excess(text)
}

/// 原话最长多少字节：出错页可能是一整页 HTML。
pub const MESSAGE_LIMIT: usize = 2000;

const OVERFLOW_CODES: [&str; 3] = [
    "context_length_exceeded",
    "model_context_window_exceeded",
    "request_too_large",
];

const OVERFLOW_PHRASES: [&str; 23] = [
    "prompt is too long",
    "prompt too long",
    "input is too long",
    "too large for model",
    "exceeds the context window",
    "context window exceeds",
    "maximum context length",
    "context length exceeded",
    "context_length_exceeded",
    "context length is only",
    "greater than the context length",
    "longer than the model",
    "exceeds the available context size",
    "the configured context size",
    "exceeded model token limit",
    "token limit exceeded",
    "too many tokens",
    "tokens in request more than max tokens allowed",
    "reduce the length of the messages",
    "maximum prompt length is",
    "maximum allowed input length",
    "range of input length should be",
    "exceed context limit",
];

const RATE_PHRASES: [&str; 5] = [
    "rate limit",
    "rate_limit",
    "too many requests",
    "throttling",
    "service unavailable",
];

const POLICY_CODES: [&str; 8] = [
    "content_filter",
    "responsibleaipolicyviolation",
    "content_policy_violation",
    "image_content_policy_violation",
    "refusal",
    "cyber_policy",
    "bio_policy",
    "misalignment_policy_violation",
];

const POLICY_PHRASES: [&str; 8] = [
    "violating our usage policy",
    "prohibited use policy",
    "blocked by content filtering policy",
    "content policy",
    "content-policy",
    "content_policy",
    "contentpolicy",
    "rejected as a result of our safety system",
];

const QUOTA_PHRASES: [&str; 9] = [
    "insufficient_quota",
    "insufficient quota",
    "insufficient balance",
    "insufficient_balance",
    "exceeded your current quota",
    "quota exceeded",
    "billing_hard_limit_reached",
    "credit balance is too low",
    "usagelimiterror",
];

/// 分类。
pub fn classify(failure: &Failure<'_>) -> Classified {
    let raw = String::from_utf8_lossy(failure.body);
    let said = Said::read(failure.body, &raw);
    let status = failure.status.or(said.status);
    let text = said.text.to_lowercase();
    let codes = [said.code.to_lowercase(), said.kind.to_lowercase()];
    let is_code = |list: &[&str]| codes.iter().any(|code| list.contains(&code.as_str()));
    let says = |list: &[&str]| list.iter().any(|phrase| text.contains(phrase));
    let client_side = status.is_none_or(|status| (400..500).contains(&status));
    let should_retry = header(failure.headers, "x-should-retry");
    let overflow = client_side
        && !says(&RATE_PHRASES)
        && (is_code(&OVERFLOW_CODES) || says(&OVERFLOW_PHRASES));
    let class = if overflow || status == Some(413) {
        ErrorClass::ContextTooLong
    } else if client_side && (is_code(&POLICY_CODES) || says(&POLICY_PHRASES)) {
        ErrorClass::ContentPolicy
    } else if status == Some(402) || says(&QUOTA_PHRASES) {
        ErrorClass::Quota
    } else if matches!(status, Some(401 | 403)) {
        ErrorClass::Auth
    } else if status == Some(429) || (client_side && status.is_some() && says(&RATE_PHRASES)) {
        ErrorClass::RateLimited
    } else if let Some(retry) = should_retry {
        if retry.eq_ignore_ascii_case("true") {
            ErrorClass::Retryable
        } else {
            ErrorClass::Unclassified
        }
    } else {
        match status {
            None | Some(408 | 409 | 500..) => ErrorClass::Retryable,
            Some(_) => ErrorClass::Unclassified,
        }
    };
    let too_long = class == ErrorClass::ContextTooLong;
    let excess = too_long.then(|| excess::excess(&text)).flatten();
    let limit = too_long.then(|| excess::limit(&text)).flatten();
    let message = match failure.status {
        Some(status) => format!("HTTP {status}: {}", said.message),
        None => said.message,
    };
    Classified {
        error: CallError {
            class,
            message: clip(&message, MESSAGE_LIMIT).to_string(),
            status: failure.status,
            retry_after_ms: retry_after(failure.headers, &text),
        },
        excess,
        limit,
    }
}

/// 响应体里说的：错误码、类型、原话，和找说法用的全部的字。
struct Said {
    code: String,
    kind: String,
    /// 响应体里的 `code` 是数字、又像 HTTP 状态的（流里报的错）。
    status: Option<u16>,
    message: String,
    text: String,
}

/// 报错对象里的几格（原文）：`error` 里的和顶层的各一份，`error` 里的在前（同旧程序 `field`）。
#[derive(Default)]
struct Slots<'a> {
    code: Option<&'a [u8]>,
    kind: Option<&'a [u8]>,
    message: Option<&'a [u8]>,
    detail: Option<&'a [u8]>,
}

impl<'a> Slots<'a> {
    fn set(&mut self, key: &str, v: &'a [u8]) {
        match key {
            "code" => self.code = Some(v),
            "type" => self.kind = Some(v),
            "message" => self.message = Some(v),
            "detail" => self.detail = Some(v),
            _ => {}
        }
    }
}

/// 一段 JSON 字符串的原文解出来；不是字符串的没有。
fn text_of(v: &[u8]) -> Option<String> {
    if !v.starts_with(b"\"") {
        return None;
    }
    let mut src = v;
    lm2_json::Reader::new(&mut src).string().ok()
}

impl Said {
    fn read(body: &[u8], raw: &str) -> Said {
        let (mut top, mut inner) = (Slots::default(), Slots::default());
        let mut error_text = None;
        let parsed = fields(body, &mut |key, v| {
            if key == "error" {
                if v.starts_with(b"{") {
                    fields(v, &mut |key, v| {
                        inner.set(key, v);
                        Ok(())
                    })?;
                } else {
                    error_text = Some(v);
                }
            } else {
                top.set(key, v);
            }
            Ok(())
        })
        .is_ok();
        let (top, inner, error_text) = match parsed {
            true => (top, inner, error_text),
            false => (Slots::default(), Slots::default(), None),
        };
        // 字符串照字，数照原文（同旧程序 `string`：数照 `to_string`），别的是空的。
        let string = |v: Option<&[u8]>| match v {
            Some(v) if v.starts_with(b"\"") => text_of(v).unwrap_or_default(),
            Some(v) if v.first().is_some_and(|c| c.is_ascii_digit() || *c == b'-') => {
                String::from_utf8_lossy(v).into_owned()
            }
            _ => String::new(),
        };
        let code_raw = inner.code.or(top.code);
        let code = string(code_raw);
        let kind = string(inner.kind.or(top.kind));
        let status = code_raw
            .filter(|v| v.iter().all(u8::is_ascii_digit))
            .and_then(|v| std::str::from_utf8(v).ok()?.parse::<u64>().ok())
            .and_then(|code| u16::try_from(code).ok())
            .filter(|code| (400..600).contains(code));
        let message = [
            inner.message.or(top.message),
            error_text,
            inner.detail.or(top.detail),
        ]
        .into_iter()
        .flatten()
        .filter_map(text_of)
        .find(|t| !t.is_empty())
        .unwrap_or_else(|| raw.trim().to_string());
        let text = format!("{message}\n{code}\n{kind}\n{raw}");
        Said {
            code,
            kind,
            status,
            message,
            text,
        }
    }
}

/// 名字不分大小写地找一个头。
fn header<'a>(headers: &[(&str, &'a str)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
}

/// 要等多久：`retry-after-ms`、`retry-after` 的秒数、原话里的 `try again in …`，先有的算。
fn retry_after(headers: &[(&str, &str)], text: &str) -> Option<u64> {
    header(headers, "retry-after-ms")
        .and_then(|value| millis(value, 1.0))
        .or_else(|| header(headers, "retry-after").and_then(|value| millis(value, 1000.0)))
        .or_else(|| try_again_in(text))
}

/// 一个非负的数乘上倍数，成了毫秒。
fn millis(number: &str, scale: f64) -> Option<u64> {
    let value: f64 = number.parse().ok()?;
    (value.is_finite() && value >= 0.0).then(|| (value * scale).round() as u64)
}

/// 原话里的 `try again in 6.5s`、`try again in 500ms`、`try again in 20 seconds`。
fn try_again_in(text: &str) -> Option<u64> {
    let (_, rest) = text.split_once("try again in")?;
    let rest = rest.trim_start();
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(rest.len());
    let (number, unit) = rest.split_at(end);
    let unit = unit.trim_start();
    if unit.starts_with("ms") {
        millis(number, 1.0)
    } else if unit.starts_with('s') {
        millis(number, 1000.0)
    } else {
        None
    }
}

/// 截到最多 `limit` 字节，截在字的边界上。
fn clip(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests;
