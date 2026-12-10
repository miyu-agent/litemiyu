//! OpenAI 的 Responses 接口（`POST <base>/responses`，照 litemiyu 02f0b081 的 `lm-kernel/src/drivers/openai_responses*` 的行为
//! 和发出的字节，阶段 2 块四）。
//!
//! # 请求（[`write`]）
//!
//! 不存对话：每次带全部历史、`"store":false`，不用 `previous_response_id`。顶层照 `model`、`instructions`（系统提示，空的不写）、
//! `input`、`tools`、`"store":false`、`"stream":true`、`max_output_tokens`（没有的不写）、思考强度的先后写，别的字段不发。
//! 缓存是这一家自动按前缀做的，不打点。
//!
//! - `input` 里一条记录写成一项或几项：
//!   - 你说的话：`{"role":"user","content":…}`，摘要那一块 `before`、环境说明 `context`、这一句 `text`、摘要请求的指令
//!     `after` 照 OpenAI Chat 的拼法接成一个字符串（前一块不以换行结尾的中间接一个换行，空的不接）；模型看得了图、带着图的分成
//!     几段：`input_text`、`input_image`（`data:<类型>;base64,<内容>`，带名字的前后各一段标签），看不了的图换成占位那一句接进字里。
//!   - 回答：照 `kept`（见下）的先后写加密的思考 `{"type":"reasoning","id","summary","encrypted_content"}`（思考的字是空的写
//!     `"summary":[]`，别的写一段 `summary_text`）、正文 `{"role":"assistant","content":<字>}`（连着的接成一项）、调用
//!     `{"type":"function_call","call_id","name","arguments"}`（不写 `id`；参数不是 JSON 对象的写 `"{}"`）。没有 `kept` 的写正文、
//!     调用，思考不写。
//!   - 带 `phase` 的正文（施工 PH-1，照 Miyu ME-2）写成完整的 `message` 项
//!     `{"type":"message","role":"assistant","phase":<原样>,"content":[{"type":"output_text","text":<字>}]}`，连着的只有 `phase`
//!     一样的才接成一项；同一条回答里落在调用后面的 `commentary` 不写 `phase`（opencode PR #65774：Muse 收到会报 400），不分
//!     模型。不带的照上面的短写法，以前的会话编出来一个字节不变。
//!   - 工具结果：`{"type":"function_call_output","call_id","output"}`，没有输出的写「没有输出」那一句；没成不另写（这一家的结果
//!     没有这一格）。
//! - `tools`：`{"type":"function","name","description","parameters","strict":false}`，原文照抄；没有工具、历史里也没有调用的不发，
//!   有调用的没有工具也发一个空的。
//! - 思考强度：没有的、`on`（这一家没有开关）不写 `reasoning`，会思考的模型（[`Frame::thinks`]，施工 PH-1）只写
//!   `"include":["reasoning.encrypted_content"]`，不会思考的什么都不写；`off` 写 `"reasoning":{"effort":"none"}`；别的档位写
//!   `"reasoning":{"effort":<档位>,"summary":"auto"},"include":["reasoning.encrypted_content"]`。
//!
//! # 回答（[`stream`]）
//!
//! 一项（`output_item`）一块：`message` 的 `output_text`、`refusal` 增量进正文；`reasoning` 的摘要增量进思考，换了一段摘要先接一个
//! 空行；`function_call` 的参数攒到这一项完了照整段交（先照 `output_item.done` 的 `arguments`，再照
//! `function_call_arguments.done` 的，都没有的照攒的增量：有的中转站流过来的增量丢了开头）。一项里一个字都没流过来的照
//! `output_item.done` 给的整段补上。调用的编号 [`crate::openai::Call::id`] 是 `call_id`。`message` 项带的 `phase`（开项时、项完了时
//! 哪里给的都收，照原样，不只认 `commentary`；空的、不是字符串的不收）记进 `kept`（施工 PH-1）。不认的项不理。
//!
//! 说完是 `response.completed`（[`Reply::finish`] 写 `completed`）、`response.incomplete`（写到输出上限的写
//! `max_output_tokens`，照常说完；别的原因写成 `error: incomplete: <原因>`）。`response.failed`、`error` 事件照旧程序的分类：
//! 可重试、限流的交回 `Err`，别的写成 `error: <原话>`。没等到收尾的事件连接就关了的交回 `Err` 和半截。
//!
//! 用量取收尾事件的 `response.usage`：`input_tokens` 含命中的，就是 [`crate::record::Usage::input`]；命中的是
//! `input_tokens_details.cached_tokens`；这一家不报写缓存。
//!
//! # `kept`
//!
//! 回答里有带加密内容的思考的、有带 `phase` 的正文的，[`Reply::kept`] 记下每一项的先后：
//!
//! ```json
//! {"family":"openai-responses","items":[{"reasoning":12,"id":"rs_1","encrypted_content":"gAAA…"},{"text":15},{"call":0}]}
//! ```
//!
//! - `{"reasoning":<n>,"id":<id>,"encrypted_content":<加密的思考>}`：一项思考，占 `reasoning` 里（解码以后的）`n` 个字节；
//!   没有加密内容的不写 `id`、`encrypted_content`（回传时不写这一项，只占掉那几个字节）。几项思考在 `reasoning` 里直接接在一起。
//! - `{"text":<n>}`：一项正文，占 `text` 里的 `n` 个字节；带 `phase` 的写成 `{"text":<n>,"phase":<收到的原样>}`（施工 PH-1）。
//! - `{"call":<k>}`：`calls` 里的第 `k` 次调用（`function_call` 项自己的 `id` 回传时不写，不留）。
//!
//! 没有加密的思考、也没有带 `phase` 的正文的回答 `kept` 是空的。编码时只读 `family` 是 `openai-responses` 的；长度、编号对不上的当没有。

mod decode;
mod encode;
mod usage;

use std::io::{self, BufRead, Write};

use super::{Frame, Items, Media};
use crate::openai::{Piece, Reply};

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
mod tests;
#[cfg(test)]
mod tests_phase;
#[cfg(test)]
mod tests_streams;
