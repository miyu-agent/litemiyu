//! 回答：旧程序记成 `message.assistant`（字、思考、调用，每块带驱动的私有数据），紧跟着一条 `model.called`（用量、出第一个字和
//! 整次的毫秒数、每一块的起止、出没出错）。新日志是一条 `assistant`：两条凑齐了写（[`Convert::called`]），后面不是
//! `model.called` 的照没有用量写（[`Convert::flush_reply`]）。
//!
//! 调用编号照供应商自己的（旧程序记在私有数据里，发请求时也照它发）；供应商私有的思考签名、加密的思考照新主干的 `kept` 写
//! （Anthropic 的 `blocks`、Responses 的 `items`），只有同一种接口的编码器读它。

use std::io;

use lm2_core::openai::{Call, Reply};
use lm2_core::record::{self, Timing, Usage};

use super::Convert;
use crate::json;
use crate::old::Event;
use lm2_json::Writer;

/// 一块在新日志里是哪一块：思考 0、正文 1、第几次调用加 2（新主干 `Timing::spans` 的编号）。
fn block_id(kind: &str, call: usize) -> u64 {
    match kind {
        "reasoning" => 0,
        "tool_call" => 2 + call as u64,
        _ => 1,
    }
}

/// `kept` 里的一项（新主干 `drivers/anthropic/common.rs` 的 `Kept`）。
enum Kept {
    Reasoning {
        len: usize,
        signature: String,
        id: String,
        encrypted: String,
    },
    Redacted(String),
    Text(usize),
    Call(usize),
}

/// 收着、等它的 `model.called` 的一条回答。
pub struct Pending {
    seq: u64,
    at: u64,
    model: String,
    seen: u64,
    reply: Reply,
    /// 每一块在新日志里是哪一块（照旧的先后）。
    blocks: Vec<u64>,
}

impl Pending {
    pub fn read(conv: &mut Convert<'_>, e: &Event<'_>) -> Pending {
        let b = e.body;
        let mut reply = Reply::default();
        let mut blocks = Vec::new();
        let mut kept: Vec<Kept> = Vec::new();
        let mut family = String::new();
        // OpenAI Chat 的思考从哪一格来的（旧程序记在私有数据的 `field` 里）：头一块思考的。
        let mut chat_field: Option<String> = None;
        if let Some(list) = json::get(b, "blocks") {
            json::array(list, &mut |blk| {
                let ty = json::get_text(blk, "type").unwrap_or_default();
                let private = json::get(blk, "private");
                let driver = private
                    .and_then(|p| json::get_text(p, "driver"))
                    .unwrap_or_default();
                let data = private.and_then(|p| json::get(p, "data"));
                let text = json::get_text(blk, "text").unwrap_or_default();
                match ty.as_str() {
                    "text" => {
                        reply.text.push_str(&text);
                        kept.push(Kept::Text(text.len()));
                    }
                    "reasoning" => {
                        reply.reasoning.push_str(&text);
                        let field =
                            |k: &str| data.and_then(|d| json::get_text(d, k)).unwrap_or_default();
                        if driver == "anthropic" || driver == "openai-responses" {
                            family.clone_from(&driver);
                        }
                        if chat_field.is_none() {
                            chat_field = Some(match driver.as_str() {
                                "openai-chat" => field("field"),
                                _ => String::new(),
                            });
                        }
                        match data.and_then(|d| json::get_text(d, "redacted")) {
                            Some(r) => kept.push(Kept::Redacted(r)),
                            None => kept.push(Kept::Reasoning {
                                len: text.len(),
                                signature: field("signature"),
                                id: field("id"),
                                encrypted: field("encrypted_content"),
                            }),
                        }
                    }
                    "tool_call" => {
                        let old_id = json::get_text(blk, "call_id").unwrap_or_default();
                        // 供应商自己的编号：OpenAI Chat、Anthropic 记 `id`，Responses 记 `call_id`。
                        let id = data
                            .and_then(|d| {
                                json::get_text(d, "id").or_else(|| json::get_text(d, "call_id"))
                            })
                            .unwrap_or_else(|| old_id.clone());
                        let name = json::get_text(blk, "name").unwrap_or_default();
                        kept.push(Kept::Call(reply.calls.len()));
                        conv.calls.insert(old_id, (id.clone(), name.clone()));
                        reply.calls.push(Call {
                            id,
                            name,
                            arguments: json::get_text(blk, "args").unwrap_or_default(),
                        });
                    }
                    _ => return,
                }
                blocks.push(block_id(&ty, reply.calls.len().saturating_sub(1)));
            });
        }
        reply.kept = kept_json(&family, &kept);
        // 照来路回传（新主干 `record.rs` 的 `came_from`）：思考从 `reasoning_content` 来的是平常的，不记；从别的格来的、没记来路的、
        // 别的接口的照旧程序记下，这样新版写回的和旧版一样（`reasoning` 写回 `reasoning`，别的不写回）。
        if reply.kept.is_empty()
            && let Some(field) = chat_field.filter(|f| f != "reasoning_content")
        {
            reply.kept = chat_kept(&field);
        }
        conv.tools
            .expect(reply.calls.iter().map(|c| c.id.clone()).collect());
        Pending {
            seq: e.seq,
            at: e.at,
            model: format!("{}/{}", e.by.endpoint, e.by.model),
            seen: json::get(b, "seen").and_then(json::u64_of).unwrap_or(0),
            reply,
            blocks,
        }
    }
}

/// OpenAI Chat 的思考来路写成 `kept`（新主干 `openai.rs` 的 `CAME_FROM`）。
fn chat_kept(field: &str) -> Vec<u8> {
    let mut out = lm2_core::openai::CAME_FROM.as_bytes().to_vec();
    let _ = Writer::new(&mut out).string(field);
    out.push(b'}');
    out
}

/// 照新主干的写法拼 `kept`（`{"family":…,"blocks"|"items":[…]}`）：Anthropic 有思考就留，Responses 有加密的思考才留，别的不留。
fn kept_json(family: &str, kept: &[Kept]) -> Vec<u8> {
    let (list, keeps) = match family {
        "anthropic" => (
            "blocks",
            kept.iter()
                .any(|k| matches!(k, Kept::Reasoning { .. } | Kept::Redacted(_))),
        ),
        "openai-responses" => (
            "items",
            kept.iter()
                .any(|k| matches!(k, Kept::Reasoning { encrypted, .. } if !encrypted.is_empty())),
        ),
        _ => return Vec::new(),
    };
    if !keeps {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut w = Writer::new(&mut out);
    let _ = (|| -> io::Result<()> {
        w.begin_object()?;
        w.key("family")?;
        w.string(family)?;
        w.key(list)?;
        w.begin_array()?;
        for k in kept {
            w.begin_object()?;
            match k {
                Kept::Reasoning {
                    len,
                    signature,
                    id,
                    encrypted,
                } => {
                    w.key("reasoning")?;
                    w.u64(*len as u64)?;
                    for (key, v) in [
                        ("signature", signature),
                        ("id", id),
                        ("encrypted_content", encrypted),
                    ] {
                        if !v.is_empty() {
                            w.key(key)?;
                            w.string(v)?;
                        }
                    }
                }
                Kept::Redacted(data) => {
                    w.key("redacted")?;
                    w.string(data)?;
                }
                Kept::Text(n) => {
                    w.key("text")?;
                    w.u64(*n as u64)?;
                }
                Kept::Call(k) => {
                    w.key("call")?;
                    w.u64(*k as u64)?;
                }
            }
            w.end_object()?;
        }
        w.end_array()?;
        w.end_object()
    })();
    out
}

impl Convert<'_> {
    /// `model.called`：收着的回答凑齐了写；出错的记下（这一轮出错结束时 `end` 带上它）。辅助请求（摘要、起标题、回顾）不出行。
    pub(super) fn called(&mut self, e: &Event<'_>) -> io::Result<()> {
        let b = e.body;
        if let Some(er) = json::get(b, "error") {
            let class = json::get_text(er, "class").unwrap_or_default();
            let message = json::get_text(er, "message").unwrap_or_default();
            if e.turn.is_some() && json::get(b, "purpose").is_none() {
                self.failure = Some((class, message));
            }
        }
        if json::get(b, "compaction").is_some()
            && let Some(u) = json::get(b, "usage")
        {
            let n = |k: &str| json::get(u, k).and_then(json::u64_of).unwrap_or(0);
            self.summary = Some((
                n("uncached") + n("cache_read") + n("cache_write"),
                n("output"),
            ));
        }
        let Some(mut pending) = self.reply.take() else {
            return Ok(());
        };
        if let Some(u) = json::get(b, "usage") {
            let n = |k: &str| json::get(u, k).and_then(json::u64_of).unwrap_or(0);
            pending.reply.usage = Usage {
                input: n("uncached") + n("cache_read") + n("cache_write"),
                output: n("output"),
                cache_read: n("cache_read"),
                cache_write: n("cache_write"),
            };
        }
        let mut spans: Vec<(u64, u64, u64)> = Vec::new();
        if let Some(list) = json::get(b, "blocks") {
            let mut k = 0;
            json::array(list, &mut |s| {
                let n = |key: &str| json::get(s, key).and_then(json::u64_of).unwrap_or(0);
                if let Some(&id) = pending.blocks.get(k) {
                    match spans.iter_mut().find(|(b, _, _)| *b == id) {
                        Some(span) => {
                            span.1 = span.1.min(n("start_ms"));
                            span.2 = span.2.max(n("end_ms"));
                        }
                        None => spans.push((id, n("start_ms"), n("end_ms"))),
                    }
                }
                k += 1;
            });
        }
        spans.sort_unstable();
        let timing = Timing {
            seen: 0,
            first: json::get(b, "first_token_ms").and_then(json::u64_of),
            ms: json::get(b, "duration_ms")
                .and_then(json::u64_of)
                .unwrap_or(0),
            spans,
            // 旧程序的回答不记指纹（CT-7a1）：思考块的签名绑着旧程序的系统提示和工具，接着说时当成未知、不回传。
            ..Timing::default()
        };
        self.write_reply(pending, timing)
    }

    /// 收着的回答没等到它的 `model.called`：照没有用量写。
    pub(super) fn flush_reply(&mut self) -> io::Result<()> {
        match self.reply.take() {
            Some(pending) => self.write_reply(pending, Timing::default()),
            None => Ok(()),
        }
    }

    fn write_reply(&mut self, pending: Pending, mut timing: Timing) -> io::Result<()> {
        // 一块都没有的回答新主干不记（旧程序也不出消息）。
        let r = &pending.reply;
        if r.text.is_empty() && r.reasoning.is_empty() && r.calls.is_empty() {
            return Ok(());
        }
        timing.seen = self.lines_before(pending.seen + 1) as u64;
        let rec = record::assistant_timed(&pending.reply, &pending.model, Some(&timing));
        self.emit(pending.seq, rec, pending.at)
    }
}
