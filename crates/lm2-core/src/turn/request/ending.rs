//! 一次请求收完了、流本身没报错时，照回答的样子再看一遍是不是正常说完（2026-11-28 帮手九十一，功能核对 D-1、D-2、D-3、D-4、D-7，
//! 照旧程序搬）：
//!
//! - 停的原因（[`ending`]）：OpenAI Chat 的 `finish_reason` 照旧程序 `openai_chat/decode.rs` 的 `ending_error`（`content_filter`
//!   算内容被拦截，`network_error` 算临时的错、留下半截接着写，没见过的算「其他」）；另两种接口解码器记成 `error: …` 的（Anthropic
//!   的 `stop_reason`、Responses 的 `incomplete`），拒答、内容审查同旧程序算内容被拦截（`anthropic/decode.rs`、
//!   `openai_responses/decode.rs`），别的算「其他」。出错的照流断在中间的那样收：留下已经收到的字、工具调用一个不派。
//! - 中转转来的 Google 拒绝说明（[`Hold`]，旧程序 `openai_chat/refusal.rs`，施工 AG-1）。
//! - 空回复（[`empty`]，旧程序 `call/settle.rs` 的 `EmptyReply`）：可以再来。
//! - 没带编号的工具调用补一个（[`number_calls`]，旧程序 `openai_chat/messages.rs` 的 `id`）。

use super::{Failure, Piece, fail, news};
use crate::drivers::Driver;
use crate::openai::Reply;

/// 撤掉重发的那一次（`turn/supersede.rs`）：不是错，[`super::retrying`] 马上照新的日志再发，不等、不算次数。
pub(in crate::turn) const SUPERSEDED: &str = "superseded";

/// 回答收完了，看停的原因：不是正常说完的交回错（`None` 是说完了）。
pub(super) fn ending(driver: Driver, reply: &Reply) -> Option<Failure> {
    if let Some(message) = reply.finish.strip_prefix("error: ") {
        let policy = message == "stop_reason: refusal" || message == "incomplete: content_filter";
        return Some(fail(
            if policy { "content_policy" } else { "other" },
            message,
        ));
    }
    if driver != Driver::Chat {
        return None;
    }
    let class = match reply.finish.as_str() {
        // 没有 `finish_reason`、等到了 `[DONE]` 的也算说完了（同旧程序）。
        "" | "stop" | "tool_calls" | "function_call" | "length" | "end" => return None,
        "content_filter" => "content_policy",
        "network_error" => "retryable",
        _ => "other",
    };
    Some(fail(class, format!("finish_reason: {}", reply.finish)))
}

/// 回复里一个块都没有（没有字、没有思考、没有调用，也没有要原样交回的私有数据），又不是写到上限停的：交回可以再来的错（同旧程序
/// 的 `EmptyReply`，原话照旧）。
pub(super) fn empty(reply: &Reply) -> Option<Failure> {
    let nothing = reply.text.is_empty()
        && reply.reasoning.is_empty()
        && reply.calls.is_empty()
        && reply.kept.is_empty();
    (nothing && !crate::turn::truncated::short(reply))
        .then(|| fail("empty_reply", "回复里一个块都没有"))
}

/// 供应商没给编号的调用补一个（OpenAI Chat 有的兼容服务不给；照空的编号发回去，真接口报 400、会话卡死）：同旧程序写
/// `call_<这条回答的序号>_<第几次调用>`，序号是它记进日志的第几行（从 1 数，`line` 是现在日志有几行）。
pub(super) fn number_calls(reply: &mut Reply, line: usize) {
    for (k, call) in reply.calls.iter_mut().enumerate() {
        if call.id.is_empty() {
            call.id = format!("call_{}_{}", line + 1, k + 1);
        }
    }
}

/// 拒绝说明开头的那一句（同旧程序 `refusal.rs`）。
const OPENING: &str = "The prompt could not be submitted.";

/// Google 生成式 AI 禁用政策的链接（不带协议、`www`，照子串比）。
const POLICY_LINK: &str = "policies.google.com/terms/generative-ai/use-policy";

/// `text` 是中转转来的 Google 拒绝说明：开头那一句、政策链接都在。
fn is_refusal(text: &str) -> bool {
    text.trim_start().starts_with(OPENING) && text.contains(POLICY_LINK)
}

/// 照内容策略出错：说明写拒绝的原话（最长 500 个字）。
pub(super) fn refused(text: &str) -> Failure {
    fail(
        "content_policy",
        text.trim().chars().take(500).collect::<String>(),
    )
}

/// 中转把上游的拒绝说明当正文流回来（OpenAI Chat，同旧程序 `refusal.rs`）：回复的头一段正文里拒绝的开头那一句和政策链接同时在，
/// 先扣住不交；后面来了别的内容、正常说完了，照原样交出去（只晚一段）；流出错了，整段丢掉，照内容被拦截报（[`refused`]）。
pub(super) enum Hold {
    /// 还没收到内容，看头一段。
    Watching,
    Held(String),
    Off,
}

impl Hold {
    pub(super) fn new(driver: Driver) -> Hold {
        if driver == Driver::Chat {
            Hold::Watching
        } else {
            Hold::Off
        }
    }

    /// 收到一段：扣着的、要扣的照上面的规矩办，别的交给 `piece`。
    pub(super) fn pass(&mut self, p: Piece<'_>, piece: &mut dyn FnMut(Piece<'_>)) {
        match self {
            Hold::Off => {}
            Hold::Watching if !news(&p) => {}
            Hold::Watching => match &p {
                Piece::Text(t) if is_refusal(t) => {
                    *self = Hold::Held((*t).to_owned());
                    return;
                }
                _ => *self = Hold::Off,
            },
            Hold::Held(_) => self.release(piece),
        }
        piece(p);
    }

    /// 扣着的照原样交出去。
    pub(super) fn release(&mut self, piece: &mut dyn FnMut(Piece<'_>)) {
        if let Hold::Held(text) = std::mem::replace(self, Hold::Off) {
            piece(Piece::Text(&text));
        }
    }

    /// 流出错了：扣着的整段丢掉，交回照内容被拦截报的错。
    pub(super) fn refused(&mut self) -> Option<Failure> {
        match std::mem::replace(self, Hold::Off) {
            Hold::Held(text) => Some(refused(&text)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
