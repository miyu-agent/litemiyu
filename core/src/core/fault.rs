//! 请求没成，该怎么办：过一会儿再来、再来也没用、对话太长。HTTP 的错、流里报的错、回答停下的原因都从这里分。
//!
//! 只认状态码和说法，不认是哪一家。说法收成一张表，被短的包住的去掉了，额度用完的照几家现在的文档补过。

use crate::base::split::lean;
use super::opt;
use crate::base::fmt;
use crate::base::split::apart;

/// 过一会儿就好的说法（`|` 隔开，不分大小写）。最先看：「Rate limit … quota」「… too many tokens per minute」不是额度用完，也不是太长。
const BUSY: &str = apart!("cold", "rate limit|rate_limit_exceeded|rate-limit|too many requests|throttling|service unavailable|per minute|每分钟|try again in|retry in|resource has been exhausted");
const LONG: &str = apart!("cold", "prompt is too long|prompt too long|input is too long|too large for model|request_too_large|context window|context_window|context length|context_length|context size|context limit|model token limit|token limit exceeded|too many tokens|max tokens allowed|reduce the length of the messages|longer than the model|maximum prompt length|maximum allowed input length|range of input length|input token count|prompt token count|prompt exceeds max length|tokens exceed the configured limit|exceed model maximum|decoded body exceeds|token length too long|prompt 超长");
/// 请求本身不收：内容、图片。整个的词照 OpenAI 的 `ResponseErrorCode`。
const HELD: &str = apart!("cold", "content_filter|content filter|content policy|content_policy|content-policy|contentpolicy|policy_violation|policyviolation|usage policy|prohibited use policy|safety system|content exists risk|cyber_policy|bio_policy|invalid_prompt|data_residency_mismatch|invalid_image|unsupported_image|base64_image|image_too_|image_size_exceeded|image_file_size_exceeded|image_parse_error|image_file_too_large|image_media_type|empty_image_file");
/// 流里报的密钥、账单，照 Anthropic 的 `error.type`。只在没有状态码时看：401、402、403 本来就不重试，别的状态码带着它们的是中转站的上游，再发会换一个。
const BARRED: &str = apart!("cold", "authentication_error|permission_error|billing_error");
/// 钱、额度、套餐的事。中文的和 `monthly limit exhausted` 起的几条是智谱、Z.AI 的。
const SPENT: &str = apart!("cold", "insufficient_quota|insufficient quota|insufficient_user_quota|current quota|current_quota|quota exceeded|quota_exceeded|insufficient balance|insufficient_balance|credit balance|credit_balance|spend_limit|usage limit|usage_limit|usagelimit|billing_hard_limit|billing_not_active|欠费|使用上限|套餐已到期|套餐已失效|套餐暂未开放|套餐场景|公平使用策略|monthly limit exhausted|package has expired|not yet include access|enterprise coding package");
/// 后面跟着要等多久的说法。
const WAIT: &str = "try again in|retry in|retry after";

/// 从这里起是对方抄回来的请求（校验没过的会抄），里面是人、模型写的字。
const ECHO: &str = apart!("cold", "'input':|\"input\":|input_value=|'role':|\"role\":|role\\\":");
/// 紧跟在输入的长度后面的说法。
const INPUT: &str = apart!("cold", " in the messages| input tokens| tokens from the input| of text input");

/// `list` 里头一个说到了的说法，后面跟着的那些字。
#[lean]
fn after<'a>(said: &'a [u8], list: &str) -> Option<&'a [u8]> {
    list.as_bytes().split(|c| *c == b'|').find_map(|w| Some(&said[fmt::find(said, w)? + w.len()..]))
}

/// 过一会儿就好。
#[cold]
fn busy(said: &[u8]) -> bool {
    let says = |list| after(said, list).is_some();
    // 种类只笼统地写着限速（`rate_limit_error`），`code` 写明额度、花费到顶的，照 `code`：OpenAI 的文档说种类说不准。Anthropic 每月的花费到顶也写成
    // 这一种，只有 `error_code` 不同。
    let spent = apart!("cold", "insufficient_quota|credit_balance_exhausted|spend_limit_exceeded|usage_limit_exceeded");
    (says(BUSY) || says(apart!("cold", "rate_limit")) && !says(spent)) && !says(apart!("cold", "enforced_spend_limit"))
}

/// 最多重试几次（0 是再来也没用）、是不是对话太长、原话里说的要等多少毫秒。`status` 是对方给的状态码（没有的是 0），`said` 是它的
/// 原文（`code`、`type` 也在里面），`broken` 是收到的东西不成样子。
pub fn sort(status: u16, said: &[u8], broken: bool) -> (u32, bool, Option<u64>) {
    let said = own(said);
    let says = |list| after(said, list).is_some();
    let busy = busy(said);
    // 429 不是太快就是额度用完，5xx 是对方自己坏了：都不是太长。
    let long = status == 413 || status < 429 && !busy && says(LONG);
    let most = match status {
        _ if long || matches!(status, 300..=399 | 401 | 403) || !busy && (says(HELD) || says(SPENT) || matches!(status, 0 | 200) && says(BARRED)) => 0,
        0 | 200 if broken => opt::BAD_REPLY_RETRIES.get(),
        _ if busy || matches!(status, 0 | 200 | 408 | 409 | 429 | 500..=599) => opt::RETRIES.get(),
        _ => 0,
    };
    (most, long, after(said, WAIT).and_then(|rest| fmt::span(rest, 1000)))
}

/// 回合出的错（[`super::acp::Update::TurnEnd`] 的 `error`）属于哪一类，给照它分情形的程序看；认不出的是 `other`。
#[lean]
pub fn class(why: &str) -> &'static str {
    let said = own(why.as_bytes());
    let says = #[cold] |list| after(said, list).is_some();
    let status = why.strip_prefix("HTTP ").and_then(#[cold] |w| fmt::parse_u64(w.get(..3)?)).unwrap_or(0);
    let auth = apart!("cold", "auth");
    match status {
        _ if says("model must be <|no model is set|no base_url in|no valid key in") => "no_model",
        _ if status == 413 || status < 429 && !busy(said) && says(LONG) => apart!("cold", "context_too_long"),
        _ if says(HELD) => "content_policy",
        402 => "quota",
        _ if !busy(said) && says(SPENT) || says("billing_error") => "quota",
        401 | 403 => auth,
        _ if says("authentication_error|permission_error") => auth,
        429 => "rate_limited",
        _ if busy(said) => "rate_limited",
        408 | 409 | 500..=599 => "retryable",
        0 if says("connection closed|cannot connect to|cannot resolve |cannot send the request|cannot receive the reply|the proxy refused") => "retryable",
        0 if says("reply was empty") => "empty_reply",
        0 if says("output limit") => "output_limit",
        _ => "other",
    }
}

/// 报错里写着的 HTTP 状态码。
pub fn status(why: &str) -> Option<u64> {
    why.strip_prefix("HTTP ").and_then(#[cold] |w| fmt::parse_u64(w.get(..3)?))
}

/// 报错自己写的那一截。
#[lean]
fn own(said: &[u8]) -> &[u8] {
    &said[..ECHO.as_bytes().split(|c| *c == b'|').filter_map(|w| fmt::find(said, w)).min().unwrap_or(said.len())]
}

/// 对方说太长时写着的窗口有多大、这一次的输入有多长（`maximum context length is 131,072`、`prompt is too long: 213462 tokens > 200000`
/// 等几家的说法）；没有写的是 0。
#[lean]
pub fn limit(said: &[u8]) -> (u32, u32) {
    let said = own(said);
    let sum = after(said, "prompt is too long:|context limit:");
    let window = after(said, "maximum context length is|maximum context length of|maximum prompt length is|model token limit:|range of input length should be [1,").or_else(|| after(sum?, ">|u003e"));
    let input = sum.or_else(|| {
        let head = &said[..said.len() - after(said, INPUT)?.len()];
        let head = &head[..head.iter().rposition(u8::is_ascii_digit)? + 1];
        Some(&head[head.iter().rposition(|c| !c.is_ascii_digit() && *c != b',').map_or(0, |i| i + 1)..])
    });
    // 窗口不到一千的不会是它（`128k`）。
    (Some(number(window)).filter(|n| (1000..=100_000_000).contains(n)).unwrap_or(0), number(input))
}

/// 开头的那个数，里面可以有逗号；没有的是 0。
#[cold]
fn number(text: Option<&[u8]>) -> u32 {
    let digits = text.unwrap_or_default().trim_ascii_start().iter().filter(|c| **c != b',').take_while(|c| c.is_ascii_digit());
    digits.fold(0u32, |n, c| n.saturating_mul(10).saturating_add((c - b'0') as u32))
}

/// 带着图的请求这样被退回来，可能是模型不收图。各家的写法、状态码都不一样（llama.cpp 的服务是 500，别的多半是 400），认字认不全：先当成是，去掉图
/// 再试一次就知道。已经知道是为了什么的不算：密钥、额度、太忙、太长、内容违规、图片本身坏了或者太大。`inside` 是流里报的，没有状态码。
#[lean]
pub fn unclear(status: u16, said: &[u8], inside: bool) -> bool {
    let said = own(said);
    let says = |list| after(said, list).is_some();
    let refused = match status {
        401..=403 | 407..=409 | 413 | 429 => false,
        0 | 200 => inside,
        _ => matches!(status, 400..=501),
    };
    refused && !(busy(said) || says(LONG) || says(HELD) || says(SPENT) || says(BARRED))
}

#[cfg(test)]
#[path = "fault_tests.rs"]
mod tests;
