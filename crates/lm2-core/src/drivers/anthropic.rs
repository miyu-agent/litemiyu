//! Anthropic 的消息接口（`POST <base>/messages`，照 litemiyu 02f0b081 的 `lm-kernel/src/drivers/anthropic*` 的行为和发出的
//! 字节，阶段 2 块四）。
//!
//! # 请求（[`write`]）
//!
//! 顶层照 `model`、`max_tokens`（没有的写 8192）、`system`（一块字，空的不写）、`tools`、`messages`、`"stream":true`、思考强度
//! 的先后写，别的字段不发。
//!
//! - `tools`：OpenAI Chat 写法的工具说明换成 `{"name","description","input_schema"}`，原文照抄；没有工具、历史里也没有调用的
//!   不发，有调用的没有工具也发一个空的。
//! - 消息：你说的话、工具结果写成 `user`，回答写成 `assistant`；相邻同角色的合成一条（一串工具结果和跟着的你说的话合成一条
//!   `user`），一块都没有的不发。你说的话一块一块写（摘要那一块 `before`、环境说明 `context`、这一句 `text`、摘要请求的指令
//!   `after`，空的不写），图跟在后面：模型看得了、媒体类型这一家收的（jpeg、png、gif、webp）写成 `image`（带名字的前后各一块
//!   标签），别的写占位那一句。工具结果是一块 `tool_result`，里面一块字（没有输出的写「没有输出」那一句），没成的另写
//!   `"is_error":true`。回答照 `kept`（见下）的先后写带签名的 `thinking`、`redacted_thinking`、`text`、`tool_use`（参数是一个
//!   JSON 对象的原样嵌进去，别的写 `{}`）；没有 `kept` 的写正文、调用，思考不写（没签名的发回去这一家报 400）。
//! - 思考块回传哪几条（CT-7a1，`encode.rs` 的 `Replay`）：签名绑着产生它时的 `system`、`tools` 和前面的消息。回答记着那一次
//!   的指纹（[`fingerprint`]）；和这一次不一样的、没记的、压缩以前产生的（[`Frame::stale_upto`]）过期，从最前面去到最后一条
//!   过期的为止（只从头连续地去掉），记着 `alone` 的那一条前面的全部去掉，[`Frame::drop_thinking`] 的一个都不带。被去掉的
//!   只是思考块，正文、调用照旧。
//! - 缓存打点 `"cache_control":{"type":"ephemeral"}`，接在一块的最后一格后面，最多三处：system 那一块（system 是空的打在最后
//!   一件工具上）；最后一条 `assistant` 前面那一条消息的最后一块（上一次请求的末尾）；最后一条消息的最后一块（这一次的末尾）。
//!   思考块不打，往前找这一条里能打的，整条都没有的这一处不打。
//! - 思考强度：没有的不写；`off` 写 `"thinking":{"type":"disabled"}`；`on` 写 `"thinking":{"type":"adaptive","display":
//!   "summarized"}`；别的档位写同样的 `thinking`，再写 `"output_config":{"effort":<档位>}`。
//!
//! 先走一遍 [`Items`] 只排版（打点要知道最后一条在哪、`tools` 要知道历史里有没有调用），再走一遍写。
//!
//! # 回答（[`stream`]）
//!
//! 认 `message_start`、`content_block_start`、`content_block_delta`（`text_delta`、`thinking_delta`、`signature_delta`、
//! `input_json_delta`）、`message_delta`（`stop_reason`、用量）、`message_stop`、`error`；不认的块（服务端工具这些）和它的增量
//! 不理。用量：`input_tokens` 是没命中的那一截，[`crate::record::Usage::input`] 写它加上 `cache_read_input_tokens`、
//! `cache_creation_input_tokens`；`message_delta` 里报了的项盖掉 `message_start` 的。`stop_reason` 写进
//! [`Reply::finish`]；`refusal` 和不认的写成 `error: stop_reason: <原因>`。`error` 事件照旧程序的分类：可重试、限流的（例如
//! `overloaded_error`）交回 `Err`，别的写成 `error: <原话>`。没等到 `stop_reason`、也没等到 `message_stop` 连接就关了的交回
//! `Err` 和半截。
//!
//! # `kept`
//!
//! 回答里有思考块（`thinking`、`redacted_thinking`）的，[`Reply::kept`] 记下每一块的先后：
//!
//! ```json
//! {"family":"anthropic","blocks":[{"reasoning":12,"signature":"sig"},{"redacted":"data"},{"text":9},{"call":0}]}
//! ```
//!
//! - `{"reasoning":<n>,"signature":<签名>}`：一块思考，占 `reasoning` 里（解码以后的）`n` 个字节；没有签名的不写
//!   `signature`（回传时不写这一块，只占掉那几个字节）。几块思考在 `reasoning` 里直接接在一起。
//! - `{"redacted":<data>}`：一块加密的思考。
//! - `{"text":<n>}`：一块正文，占 `text` 里的 `n` 个字节。
//! - `{"call":<k>}`：`calls` 里的第 `k` 次调用。
//!
//! 没有思考块的回答 `kept` 是空的。编码时只读 `family` 是 `anthropic` 的；长度、编号对不上的当没有。

// 两种接口共用的（Responses 也用）。
mod binding;
pub(in crate::drivers) mod common;
mod decode;
mod encode;
pub(in crate::drivers) mod failure;
mod replay;

use std::io::{self, BufRead, Write};

use super::{Frame, Items, Media};
use crate::openai::{Piece, Reply};

pub use binding::{fingerprint, unbound};

/// 列模型发到地址后面的这一截。
pub const MODELS_PATH: &str = "/models?limit=1000";
/// 版本头 `anthropic-version` 的值。
pub const VERSION: &str = "2023-06-01";

/// 写一整份请求体（[`super::write`]）。
///
/// # Errors
///
/// 读不懂的记录、工具说明；blob 读不了；写进 `out` 出的错。
pub fn write(
    frame: &Frame<'_>,
    media: &Media<'_>,
    items: &mut dyn Items,
    out: &mut dyn Write,
) -> io::Result<()> {
    encode::write(frame, media, items, out)
}

/// 读完一次流式回答（同 [`crate::openai::stream`]）。
///
/// # Errors
///
/// 中途出错的（连接断了、读不懂的一段、可重试的报错），连同已经收到的那一截交回。
pub fn stream(
    body: &mut dyn BufRead,
    on: &mut dyn FnMut(Piece<'_>),
) -> Result<Reply, Box<(Reply, String)>> {
    decode::stream(body, on)
}

#[cfg(test)]
pub(in crate::drivers) mod testing;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_binding;
#[cfg(test)]
mod tests_streams;
