//! 日志里的记录（中立的写法）和把它们换成 OpenAI Chat 消息的编码器。
//!
//! 每条记录是一个 JSON 对象，`k` 是种类：
//! - `user`：`text`（这一句），第一句另有 `context`（前面的环境说明，单独存，拼请求时接在话前面）。
//! - `assistant`：`text`、`reasoning`（思考）、`calls`（`[{"id","name","args"}]`，`args` 是 JSON 文本的字符串）、`usage`、
//!   `model`。没有的格不写。
//! - `tool`：`id`、`name`、`ok`、`output`。
//! - `user` 里人用 `!` 打的命令（[`shell`]）：`text` 是交给模型的那一块（命令、输出、怎么结束的），另记 `shell`（命令行）、
//!   `exit`、`signal`、`ms`、`reason`（异常结束的）给界面重开会话时画。
//! - `revert`、`withdraw`：撤掉一轮、退回排着队的话（阶段 2 块一）。`skip` 是拼请求时要跳过的几段行（`[[从, 到), …]`，行从 0
//!   数），`revert` 另记那一轮的编号 `turn`（[`marks`]）。
//! - `end`：一轮结束了（阶段 2 块二）：`reason`，出错的另有 `class`、`error`。
//! - `ask`、`answer`：问人确认、模型问人，问了、答了（阶段 3，[`asking`]）。
//!
//! 阶段 2 块二起每条另记时刻 `at` 和重开会话时画要的几格（[`write`] 的模块文档）；读回来给界面画用 [`read`]。
//!
//! 编码时不解码字符串：用 [`lm2_json::raw`] 认出每个值的原文，照原文拼进请求（字符串在日志里本来就是转义好的 JSON）。
//! 输出的字段次序同 litemiyu 2026.11.2 发出的请求。

use std::io::{self, Write};

mod asking;
pub mod chat;
mod marks;
mod pasted;
pub mod read;
mod tool;
pub mod turns;
pub mod unreadable;
mod write;

use lm2_json::Error;

use crate::drivers::Media;
use lm2_json::raw::{elements, fields};

pub use asking::{answer, ask};
pub use marks::{
    Compaction, Mark, compact, effort, mark_of, model, revert, revert_by, skip_of, unrevert,
    withdraw,
};
pub use pasted::user_pasted;
pub use read::Record;
use tool::tool_content;
pub use tool::{tool_files, tool_images, tool_output_words};
pub(crate) use write::assistant_cut;
pub use write::{
    Timing, assistant, assistant_timed, end, end_paused, looped, peer_idle, shell, tool,
    tool_pieces, tool_said, tool_with, user, user_by, user_cli, user_from, user_told, user_with,
    user_woke,
};

/// 一次请求的用量。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Usage {
    pub fn add(&mut self, other: &Usage) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
    }
}

fn io_err(e: Error) -> io::Error {
    unreadable::wrap(e)
}

/// 几个 JSON 字符串的原文（带引号）接成一个：去掉中间的引号。
pub(crate) fn joined(out: &mut dyn Write, parts: &[&[u8]]) -> io::Result<()> {
    let last = parts.len().saturating_sub(1);
    for (i, p) in parts.iter().enumerate() {
        let from = usize::from(i > 0);
        let to = if i == last { p.len() } else { p.len() - 1 };
        out.write_all(&p[from..to])?;
    }
    Ok(())
}

/// 一个 JSON 字符串的原文（带引号）是不是以换行结尾（`\n` 前面的反斜杠是单数个）。
pub fn ends_with_newline(literal: &[u8]) -> bool {
    let body = &literal[..literal.len().saturating_sub(1)];
    let Some(rest) = body.strip_suffix(b"n") else {
        return false;
    };
    rest.iter().rev().take_while(|&&b| b == b'\\').count() % 2 == 1
}

/// 有计划地停下的那一轮 `end` 记的原因（阶段 3 P5）：重开的窗口照它接着做。
pub const RESTARTED: &str = "restarted";

/// 一个换行（JSON 字符串的原文）：几块字并成一段时，前一块不以换行结尾的中间接一个（旧程序 `drivers/media.rs` 的 `join`）。
pub(crate) const NEWLINE: &[u8] = br#""\n""#;

/// 几块字（JSON 字符串的原文）并成一段的一条 user 消息，中间照 [`NEWLINE`] 接。
pub fn user_message_joined(parts: &[&[u8]], out: &mut dyn Write) -> io::Result<()> {
    let mut all: Vec<&[u8]> = Vec::with_capacity(parts.len() * 2);
    for (i, p) in parts.iter().enumerate() {
        if i > 0 && !ends_with_newline(parts[i - 1]) {
            all.push(NEWLINE);
        }
        all.push(p);
    }
    out.write_all(br#"{"role":"user","content":"#)?;
    joined(out, &all)?;
    out.write_all(b"}")
}

/// 只有一段字的一条 user 消息：`text` 是 JSON 字符串的原文（带引号）。
pub fn user_message(text: &[u8], out: &mut dyn Write) -> io::Result<()> {
    out.write_all(br#"{"role":"user","content":"#)?;
    out.write_all(text)?;
    out.write_all(b"}")
}

/// 把一条记录（原文）写成 OpenAI Chat 的一条消息，交回里面有几次工具调用（拼请求时照它认出后面跟着几条工具结果）。
pub fn openai_chat(line: &[u8], media: &Media<'_>, out: &mut dyn Write) -> io::Result<usize> {
    openai_chat_around(line, None, None, media, out)
}

/// 照来路回传时思考写回哪一格（同旧程序 `openai_chat/messages.rs` 的 `came_from`）：回答的 `kept` 是这一种接口的、记着来路的照它
/// （`reasoning_content`、`reasoning`；`reasoning_text` 不回传，不知道上游收不收）；别的接口的不回传；没有 `kept` 的是这一版平常
/// 收到的（思考从 `reasoning_content` 来，[`crate::openai::CAME_FROM`] 不记它）。
fn came_from(kept: Option<&[u8]>) -> Option<&'static str> {
    let Some(kept) = kept else {
        return Some("reasoning_content");
    };
    let (mut family, mut field) = (None, None);
    let _ = fields(kept, &mut |k, v| {
        match k {
            "family" => family = Some(v),
            "field" => field = Some(v),
            _ => {}
        }
        Ok(())
    });
    if family != Some(&br#""openai-chat""#[..]) {
        return None;
    }
    match field? {
        br#""reasoning_content""# => Some("reasoning_content"),
        br#""reasoning""# => Some("reasoning"),
        _ => None,
    }
}

/// 同 [`openai_chat`]；是你说的话的，前面接 `before`、后面接 `after`（都是 JSON 字符串的原文，带引号），并成一段字（压缩以后
/// 摘要那一块接在头一句前面、摘要请求的指令接在最后一句后面，阶段 2 块三）。别的种类不接。
pub fn openai_chat_around(
    line: &[u8],
    before: Option<&[u8]>,
    after: Option<&[u8]>,
    media: &Media<'_>,
    out: &mut dyn Write,
) -> io::Result<usize> {
    let mut images = None;
    let mut kept = None;
    let (mut k, mut text, mut context, mut reasoning, mut calls, mut id, mut output): (
        &[u8],
        _,
        _,
        _,
        _,
        _,
        _,
    ) = (b"", None, None, None, None, None, None);
    fields(line, &mut |key, v| {
        match key {
            "k" => k = v,
            "text" => text = Some(v),
            "context" => context = Some(v),
            "reasoning" => reasoning = Some(v),
            "calls" => calls = Some(v),
            "id" => id = Some(v),
            "output" => output = Some(v),
            "images" => images = Some(v),
            "kept" => kept = Some(v),
            _ => {}
        }
        Ok(())
    })
    .map_err(io_err)?;
    match k {
        br#""user""# if images.is_some() => {
            let images = crate::drivers::media::images(images.unwrap_or(b"[]")).map_err(io_err)?;
            let empty: &[u8] = br#""""#;
            let said: Vec<&[u8]> = [context, text.or(Some(empty))]
                .into_iter()
                .flatten()
                .collect();
            chat::user(&said, &images, before, after, media, out).map(|()| 0)
        }
        br#""user""# => {
            out.write_all(br#"{"role":"user","content":"#)?;
            let empty: &[u8] = br#""""#;
            let said: Vec<&[u8]> = [context, text.or(Some(empty))]
                .into_iter()
                .flatten()
                .collect();
            let mut parts: Vec<&[u8]> = Vec::with_capacity(6);
            if let Some(b) = before {
                parts.push(b);
                if !ends_with_newline(b) {
                    parts.push(NEWLINE);
                }
            }
            parts.extend_from_slice(&said);
            if let Some(a) = after {
                if said.last().is_some_and(|t| !ends_with_newline(t)) {
                    parts.push(NEWLINE);
                }
                parts.push(a);
            }
            joined(out, &parts)?;
            out.write_all(b"}").map(|()| 0)
        }
        br#""assistant""# => {
            out.write_all(br#"{"role":"assistant","content":"#)?;
            out.write_all(text.unwrap_or(b"null"))?;
            // 思考照这一家的写法写回（[`crate::models::Replay`]，同旧程序 `openai_chat/messages.rs`）：没有思考、要每条都带的写空串。
            let replayed = match media.replay {
                crate::models::Replay::Echo => came_from(kept).zip(reasoning),
                crate::models::Replay::Drop => None,
                crate::models::Replay::Field { field, always } => reasoning
                    .map(|r| (field, r))
                    .or_else(|| always.then_some((field, &br#""""#[..]))),
            };
            if let Some((field, r)) = replayed {
                write!(out, r#","{field}":"#)?;
                out.write_all(r)?;
            }
            let mut count = 0;
            if let Some(c) = calls {
                out.write_all(br#","tool_calls":["#)?;
                let mut first = true;
                let mut failed = None;
                elements(c, &mut |call| {
                    let (mut cid, mut name, mut args): (&[u8], &[u8], &[u8]) =
                        (br#""""#, br#""""#, br#""{}""#);
                    fields(call, &mut |key, v| {
                        match key {
                            "id" => cid = v,
                            "name" => name = v,
                            "args" => args = v,
                            _ => {}
                        }
                        Ok(())
                    })?;
                    let r = (|| -> io::Result<()> {
                        if !first {
                            out.write_all(b",")?;
                        }
                        out.write_all(br#"{"id":"#)?;
                        out.write_all(cid)?;
                        out.write_all(br#","type":"function","function":{"name":"#)?;
                        out.write_all(name)?;
                        out.write_all(br#","arguments":"#)?;
                        out.write_all(args)?;
                        out.write_all(b"}}")
                    })();
                    first = false;
                    count += 1;
                    if let Err(e) = r {
                        failed = Some(e);
                    }
                    Ok(())
                })
                .map_err(io_err)?;
                if let Some(e) = failed {
                    return Err(e);
                }
                out.write_all(b"]")?;
            }
            out.write_all(b"}").map(|()| count)
        }
        br#""tool""# => {
            out.write_all(br#"{"role":"tool","tool_call_id":"#)?;
            out.write_all(id.unwrap_or(br#""""#))?;
            out.write_all(br#","content":"#)?;
            tool_content(output, images, media, out)?;
            out.write_all(b"}").map(|()| 0)
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "日志里有一条认不出种类的记录",
        )),
    }
}

/// 一条回答里有几次工具调用（拼请求时照它认出后面跟着几条工具结果）；不是回答的、读不懂的是 0。
pub fn call_count(line: &[u8]) -> usize {
    if !line.starts_with(br#"{"k":"assistant""#) {
        return 0;
    }
    let mut count = 0;
    let _ = fields(line, &mut |key, v| {
        if key == "calls" {
            elements(v, &mut |_| {
                count += 1;
                Ok(())
            })?;
        }
        Ok(())
    });
    count
}

/// 一条回答记下的「这一次请求带上了日志的前几行」（[`Timing::seen`]）；不是回答的、没记的是 `None`。
pub fn seen_of(line: &[u8]) -> Option<usize> {
    if !line.starts_with(br#"{"k":"assistant""#) {
        return None;
    }
    let mut seen = None;
    let _ = fields(line, &mut |key, v| {
        if key == "seen" {
            seen = std::str::from_utf8(v).ok().and_then(|v| v.parse().ok());
        }
        Ok(())
    });
    seen
}

/// 一轮结束的那一条（[`end`]）的原因；不是这一种的是 `None`。
pub fn end_reason(line: &[u8]) -> Option<&str> {
    if !line.starts_with(br#"{"k":"end""#) {
        return None;
    }
    let mut reason = None;
    let _ = fields(line, &mut |key, v| {
        if key == "reason" {
            reason = std::str::from_utf8(v)
                .ok()
                .and_then(|v| v.strip_prefix('"')?.strip_suffix('"'));
        }
        Ok(())
    });
    reason
}

/// 拼请求时日志里的这一条要不要写进请求（标记一类的不写）。
pub fn is_message(line: &[u8]) -> bool {
    [
        &br#"{"k":"user""#[..],
        br#"{"k":"assistant""#,
        br#"{"k":"tool""#,
    ]
    .iter()
    .any(|p| line.starts_with(p))
}

/// 这一条是你说的话（拼请求时，落在一次调用和它的结果中间的往后挪，[`crate::turn`]）。
pub fn is_user(line: &[u8]) -> bool {
    line.starts_with(br#"{"k":"user""#)
}

/// 这一条是工具的结果。
pub fn is_tool(line: &[u8]) -> bool {
    line.starts_with(br#"{"k":"tool""#)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openai::{Call, Reply};

    fn wire(line: &[u8]) -> String {
        let mut out = Vec::new();
        let media = Media {
            sees: true,
            blobs: std::path::Path::new("/nonexistent"),
            counting: false,
            replay: crate::models::Replay::Echo,
        };
        openai_chat(line, &media, &mut out).expect("编得出");
        String::from_utf8(out).expect("utf8")
    }

    #[test]
    fn user_with_context_joins_into_one_string() {
        assert_eq!(
            wire(&user("第1轮：\"好\"", Some("<env/>\n"))),
            r#"{"role":"user","content":"<env/>\n第1轮：\"好\""}"#
        );
        assert_eq!(wire(&user("hi", None)), r#"{"role":"user","content":"hi"}"#);
    }

    #[test]
    fn assistant_and_tool_match_the_old_wire() {
        let reply = Reply {
            text: String::new(),
            reasoning: "想\n一想".into(),
            calls: vec![Call {
                id: "call_1".into(),
                name: "shell".into(),
                arguments: r#"{"command":"ls"}"#.into(),
            }],
            ..Reply::default()
        };
        assert_eq!(
            wire(&assistant(&reply, "p/m")),
            r#"{"role":"assistant","content":null,"reasoning_content":"想\n一想","tool_calls":[{"id":"call_1","type":"function","function":{"name":"shell","arguments":"{\"command\":\"ls\"}"}}]}"#
        );
        let said = Reply {
            text: "好的".into(),
            ..Reply::default()
        };
        assert_eq!(
            wire(&assistant(&said, "p/m")),
            r#"{"role":"assistant","content":"好的"}"#
        );
        assert_eq!(
            wire(&tool("call_1", "shell", true, "a\tb\n")),
            r#"{"role":"tool","tool_call_id":"call_1","content":"a\tb\n"}"#
        );
        assert!(is_message(&tool("x", "y", false, "")));
    }

    /// 思考照来路回传（2026-11-27 帮手四十三，同旧程序 `came_from`）：从 `reasoning` 来的写回 `reasoning`，`reasoning_text` 来的、
    /// 别的接口的不写回，没记来路的照 `reasoning_content`。解码交出的 `kept` 就是记下的来路。
    #[test]
    fn reasoning_is_replayed_into_the_field_it_came_from() {
        let decoded = |field: &str| {
            let data = format!(
                "data: {{\"choices\":[{{\"delta\":{{\"{field}\":\"想\",\"content\":\"答\"}}}}]}}\n\n\
                 data: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\ndata: [DONE]\n\n"
            );
            let mut order = Vec::new();
            let reply = crate::openai::stream(&mut data.as_bytes(), &mut |p| {
                order.push(matches!(p, crate::openai::Piece::Reasoning(_)));
            })
            .map_err(|e| e.1)
            .expect("读得懂");
            assert_eq!(order, [true, false], "同一段里思考先交");
            assert_eq!(reply.reasoning, "想");
            wire(&assistant(&reply, "p/m"))
        };
        assert_eq!(
            decoded("reasoning_content"),
            r#"{"role":"assistant","content":"答","reasoning_content":"想"}"#
        );
        assert_eq!(
            decoded("reasoning"),
            r#"{"role":"assistant","content":"答","reasoning":"想"}"#
        );
        assert_eq!(
            decoded("reasoning_text"),
            r#"{"role":"assistant","content":"答"}"#
        );
        let anthropic = Reply {
            text: "答".into(),
            reasoning: "想".into(),
            kept: br#"{"family":"anthropic","blocks":[]}"#.to_vec(),
            ..Reply::default()
        };
        assert_eq!(
            wire(&assistant(&anthropic, "p/m")),
            r#"{"role":"assistant","content":"答"}"#,
            "别的接口的思考不写回"
        );
        // 一段里几格都有的照先后取头一个（不重复接）。
        let both = "data: {\"choices\":[{\"delta\":{\"reasoning\":\"甲\",\"reasoning_content\":\"乙\"}}]}\n\n\
                    data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n";
        let reply = crate::openai::stream(&mut both.as_bytes(), &mut |_| {})
            .map_err(|e| e.1)
            .expect("读得懂");
        assert_eq!(reply.reasoning, "乙");
        assert!(reply.kept.is_empty(), "从 reasoning_content 来的不记");
    }

    /// 流里报的错（2026-11-27 帮手四十三）：原文交出来，后面的不读；空的 `error` 不算。
    #[test]
    fn a_stream_error_is_kept_for_the_classifier() {
        let data = "data: {\"choices\":[{\"delta\":{\"content\":\"半\"}}]}\n\n\
                    data: {\"error\":{\"message\":\"overloaded\"}}\n\n\
                    data: {\"choices\":[{\"delta\":{\"content\":\"不读\"}}]}\n\n";
        let reply = crate::openai::stream(&mut data.as_bytes(), &mut |_| {})
            .map_err(|e| e.1)
            .expect("读得懂");
        assert_eq!(reply.text, "半");
        assert_eq!(reply.error, br#"{"error":{"message":"overloaded"}}"#);
        let empty = "data: {\"error\":null,\"choices\":[{\"delta\":{\"content\":\"好\"},\"finish_reason\":\"stop\"}]}\n\n";
        let reply = crate::openai::stream(&mut empty.as_bytes(), &mut |_| {})
            .map_err(|e| e.1)
            .expect("读得懂");
        assert!(reply.error.is_empty());
        assert_eq!(reply.text, "好");
    }
}
