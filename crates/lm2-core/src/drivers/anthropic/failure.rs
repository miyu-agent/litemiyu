//! 流里报的错怎么算（照旧程序 `drivers/classify.rs` 的 `classify`，没有状态码、没有响应头的那一路）：SSE 的 `error` 事件、
//! Responses 的 `response.failed`。
//!
//! 旧程序把它分成几类：上下文太长、内容审查、额度、认证、限流、可重试、没分出来的。这里只交回两样：还要不要再试一次
//! （可重试、限流算要，[`crate::turn`] 的请求照 `bad_stream` 重试），和报错的原话（取 `error.message` 这些，最长 2000 个字）。

use lm2_json::raw::fields;

use super::common::string;

/// 报错的原话最长这么多个字（同旧程序 `MESSAGE_LIMIT`）。
const MESSAGE_LIMIT: usize = 2000;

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

/// 报错里的几格（原文）。
#[derive(Default)]
struct Said<'a> {
    code: Option<&'a [u8]>,
    kind: Option<&'a [u8]>,
    message: Option<&'a [u8]>,
    detail: Option<&'a [u8]>,
}

impl<'a> Said<'a> {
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

/// 流里报的错（`raw` 是那一段 JSON）：交回要不要再试一次、报错的原话。
pub(in crate::drivers) fn classify(raw: &[u8]) -> (bool, String) {
    let (mut top, mut inner) = (Said::default(), Said::default());
    let mut error_text = None;
    let parsed = fields(raw, &mut |key, v| {
        if key == "error" {
            if v.starts_with(b"{") {
                fields(v, &mut |key, v| {
                    inner.set(key, v);
                    Ok(())
                })?;
            } else if v.starts_with(b"\"") {
                error_text = Some(v);
            }
        } else {
            top.set(key, v);
        }
        Ok(())
    })
    .is_ok();
    let (top, inner) = if parsed {
        (top, inner)
    } else {
        (Said::default(), Said::default())
    };
    let code_raw = inner.code.or(top.code);
    let code = code_raw.map_or_else(String::new, |v| match v.first() {
        Some(b'"') => string(v),
        _ => String::from_utf8_lossy(v).into_owned(),
    });
    let kind = inner.kind.or(top.kind).map(string).unwrap_or_default();
    let status = code_raw
        .filter(|v| v.first().is_some_and(u8::is_ascii_digit))
        .and_then(|v| std::str::from_utf8(v).ok()?.parse::<u16>().ok())
        .filter(|s| (400..600).contains(s));
    let raw_text = String::from_utf8_lossy(raw);
    let message = [
        inner.message.or(top.message),
        error_text,
        inner.detail.or(top.detail),
    ]
    .into_iter()
    .flatten()
    .filter(|v| v.starts_with(b"\""))
    .map(string)
    .find(|t| !t.is_empty())
    .unwrap_or_else(|| raw_text.trim().to_owned());
    let text = format!("{message}\n{code}\n{kind}\n{raw_text}").to_lowercase();
    let codes = [code.to_lowercase(), kind.to_lowercase()];
    let is_code = |list: &[&str]| codes.iter().any(|c| list.contains(&c.as_str()));
    let says = |list: &[&str]| list.iter().any(|p| text.contains(p));
    let client_side = status.is_none_or(|s| (400..500).contains(&s));
    let overflow = client_side
        && !says(&RATE_PHRASES)
        && (is_code(&OVERFLOW_CODES) || says(&OVERFLOW_PHRASES));
    // 上下文太长、内容审查、额度、认证：再试也一样。
    let fatal = overflow
        || status == Some(413)
        || (client_side && (is_code(&POLICY_CODES) || says(&POLICY_PHRASES)))
        || status == Some(402)
        || says(&QUOTA_PHRASES)
        || matches!(status, Some(401 | 403));
    // 限流：旧程序单分一类，等一会儿再试。
    let limited = status == Some(429) || (client_side && status.is_some() && says(&RATE_PHRASES));
    let retry = !fatal && (limited || matches!(status, None | Some(408 | 409 | 500..)));
    (retry, message.chars().take(MESSAGE_LIMIT).collect())
}

#[cfg(test)]
mod tests {
    use super::classify;

    #[test]
    fn overloaded_and_rate_limits_are_tried_again_and_the_rest_is_not() {
        let overloaded =
            br#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#;
        assert_eq!(classify(overloaded), (true, "Overloaded".to_owned()));
        let rate = br#"{"type":"error","code":"rate_limit_exceeded","message":"Rate limit reached. Please try again in 1.5s"}"#;
        assert_eq!(
            classify(rate),
            (
                true,
                "Rate limit reached. Please try again in 1.5s".to_owned()
            )
        );
        let long = br#"{"type":"error","error":{"type":"invalid_request_error","message":"prompt is too long: 210000 tokens > 200000 maximum"}}"#;
        assert!(!classify(long).0);
        let quota = br#"{"error":{"code":"insufficient_quota","message":"You exceeded your current quota"}}"#;
        assert!(!classify(quota).0);
        let auth = br#"{"error":{"code":401,"message":"bad key"}}"#;
        assert_eq!(classify(auth), (false, "bad key".to_owned()));
        assert_eq!(classify(b"not json"), (true, "not json".to_owned()));
    }
}
