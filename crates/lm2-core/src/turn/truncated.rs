//! 回复写到了输出上限（阶段 3；照 litemiyu `02f0b081` 的 `lm-kernel/src/kernel/session/truncated.rs`、`call/settle.rs`）：接口照常
//! 说完、却是写到上限停的（OpenAI Chat 的 `length`，Anthropic 的 `max_tokens`、`model_context_window_exceeded`，Responses 的
//! `max_output_tokens`）。回复里的工具调用一个都不派（最后一个只有半截参数，前面的是一整件事的前半），回复照留下的记。只截在正文里
//! 的照被打断的回复接着写（`reply-cut`），截掉了调用、什么正文都没写出来的告诉她拆小了接着做（`output-limit`）。马上再请求，不等、
//! 不算步数。一轮里连着 [`LIMIT`] 次以后，下一次再写到上限照出错收（`output_limit`）；照常说完、没写到上限的一次就清零。

use super::{Failure, fail};
use crate::openai::Reply;

/// 一轮里连着写到上限，最多接着几次（照 Claude Code 的恢复次数）。
pub(super) const LIMIT: u32 = 3;

/// 截掉了调用、什么正文都没写出来的那一句（不是消息；拼请求时照 `resources/core/facts/output-limit.txt` 出，`body/plan.rs`）。
pub(crate) const OUTPUT_LIMIT: &[u8] = br#"{"k":"cut","why":"output_limit"}"#;

/// 这一次是写到上限停的。
pub(super) fn short(reply: &Reply) -> bool {
    matches!(
        reply.finish.as_str(),
        "length" | "max_tokens" | "model_context_window_exceeded" | "max_output_tokens"
    )
}

/// 写到上限的回复记进日志的那一份：调用一个不留。
pub(super) fn kept(reply: &Reply) -> Reply {
    Reply {
        text: reply.text.clone(),
        reasoning: reply.reasoning.clone(),
        calls: Vec::new(),
        finish: reply.finish.clone(),
        usage: reply.usage,
        kept: reply.kept.clone(),
        error: Vec::new(),
    }
}

/// 记下的回复是空的（没有字、没有思考）：不记（旧程序「一个块都没有的不写回复」）。
pub(super) fn empty(reply: &Reply) -> bool {
    reply.text.is_empty() && reply.reasoning.is_empty()
}

/// 接着要记的那一条：只截在正文里的（写了字、原来没有调用）是 `reply-cut`，别的是 `output-limit`；这一轮已经连着接过 [`LIMIT`] 次
/// 的交回错（`count` 是连着几次，接着的加一）。
pub(super) fn follow(original: &Reply, count: &mut u32) -> Result<&'static [u8], Failure> {
    if *count >= LIMIT {
        return Err(fail(
            "output_limit",
            format!("回复连着 {} 次写到了输出上限", LIMIT + 1),
        ));
    }
    *count += 1;
    Ok(
        match !original.text.is_empty() && original.calls.is_empty() {
            true => super::request::REPLY_CUT,
            false => OUTPUT_LIMIT,
        },
    )
}
