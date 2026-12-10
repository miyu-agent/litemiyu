//! Anthropic 的流式回答（[`super`] 的模块文档）：一个 SSE 事件一个事件地读，照 `data` 里的 `type` 认。

use std::io::BufRead;

use lm2_json::Error;
use lm2_json::raw::fields;

use super::common::{self, Kept};
use super::failure;
use crate::openai::{Call, Piece, Reply};

/// 开了的一块是什么：正文、思考在 `kept` 里第几项，调用是第几次。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text(usize),
    Thinking(usize),
    Redacted,
    Tool(usize),
    /// 不认的（服务端工具这些）：它的增量不理。
    Other,
}

struct Block {
    /// 线上的 `index`。
    wire: u64,
    /// 工具调用的 `id`：同一个 `index` 又开了一块、`id` 不一样的是新的一次（同旧程序 LM-36）。
    id: String,
    kind: Kind,
}

#[derive(Default)]
struct State {
    blocks: Vec<Block>,
    kept: Vec<Kept>,
    /// `input_tokens`、`cache_read_input_tokens`、`cache_creation_input_tokens`、`output_tokens`：每一项最后一次报的。
    usage: [Option<u64>; 4],
    stop: Option<String>,
    /// 见到了 `message_stop`。
    stopped: bool,
}

/// 一个事件读完以后怎么走。
enum Flow {
    Go,
    Stop,
    /// 流里报了错：要不要再试一次、原话。
    Failed(bool, String),
}

pub(super) fn stream(
    body: &mut dyn BufRead,
    on: &mut dyn FnMut(Piece<'_>),
) -> Result<Reply, Box<(Reply, String)>> {
    let mut reply = Reply::default();
    let mut st = State::default();
    let mut sse = crate::drivers::sse(body);
    let seen = std::cell::Cell::new(0);
    let on = &mut crate::drivers::counted(on, &seen);
    loop {
        let data = match sse.next() {
            Ok(Some(d)) => d.trim(),
            Ok(None) => break,
            // 说了为什么停、只差 `message_stop` 时读不下去了：当说完了收尾（同旧程序，`turn/quiet.rs`）。
            Err(_) if st.stop.is_some() => break,
            Err(e) => {
                settle(&mut reply, &st);
                return Err(Box::new((reply, crate::drivers::broke(&e))));
            }
        };
        // 整段写成 `null` 的同旧程序不理（清单乙 1）。
        if data.is_empty() || data == "null" {
            continue;
        }
        match event(data.as_bytes(), &mut st, &mut reply, on) {
            Ok(Flow::Go) => {}
            Ok(Flow::Stop) => break,
            Ok(Flow::Failed(retry, message)) => {
                settle(&mut reply, &st);
                if retry {
                    return Err(Box::new((reply, message)));
                }
                reply.finish = format!("error: {message}");
                return Ok(reply);
            }
            Err(_) => {
                settle(&mut reply, &st);
                // 读不懂的这一段：流完了才冲出来的是流断在半段 JSON 上，可以再来；别的是流里有一段不是 JSON（同旧程序）。
                return Err(Box::new((reply, {
                    let data = data.to_owned();
                    crate::drivers::unreadable(&data, sse.cut())
                })));
            }
        }
        if let Some(e) = crate::drivers::over(seen.get(), crate::drivers::CONTENT_LIMIT) {
            settle(&mut reply, &st);
            return Err(Box::new((reply, e)));
        }
    }
    settle(&mut reply, &st);
    match st.stop {
        None if !st.stopped => Err(Box::new((
            reply,
            crate::drivers::ended_early("stop_reason", "message_stop"),
        ))),
        None => Ok(reply),
        Some(reason) => {
            reply.finish = match reason.as_str() {
                // 写到了输出上限、撑满了窗口的照常说完（同旧程序）。
                "end_turn"
                | "tool_use"
                | "stop_sequence"
                | "max_tokens"
                | "model_context_window_exceeded" => reason,
                // 拒答（旧程序算内容审查）、别的：算出错。
                _ => format!("error: stop_reason: {reason}"),
            };
            Ok(reply)
        }
    }
}

/// 收尾：用量、`kept`。
fn settle(reply: &mut Reply, st: &State) {
    let [input, read, write, output] = st.usage;
    // 没报 `input_tokens` 的不算用量（同旧程序）；`input_tokens` 是没命中的那一截，总的输入加上读、写缓存的。
    if let Some(input) = input {
        let (read, write) = (read.unwrap_or(0), write.unwrap_or(0));
        reply.usage.input = input + read + write;
        reply.usage.cache_read = read;
        reply.usage.cache_write = write;
        reply.usage.output = output.unwrap_or(0);
    }
    let keeps = st
        .kept
        .iter()
        .any(|k| matches!(k, Kept::Reasoning { .. } | Kept::Redacted(_)));
    reply.kept = if keeps {
        common::kept_json("anthropic", "blocks", &st.kept)
    } else {
        Vec::new()
    };
}

fn event(
    data: &[u8],
    st: &mut State,
    reply: &mut Reply,
    on: &mut dyn FnMut(Piece<'_>),
) -> Result<Flow, Error> {
    let (mut ty, mut index, mut block, mut delta, mut usage, mut message) =
        (&b""[..], None, None, None, None, None);
    fields(data, &mut |k, v| {
        match k {
            "type" => ty = v,
            "index" => index = common::number(v),
            // 写成 `null` 的当没写（清单乙 1）。
            "content_block" => block = common::given(v),
            "delta" => delta = common::given(v),
            "usage" => usage = common::given(v),
            "message" => message = common::given(v),
            _ => {}
        }
        Ok(())
    })?;
    match ty {
        br#""message_start""# => {
            if let Some(m) = message {
                fields(m, &mut |k, v| {
                    if k == "usage"
                        && let Some(v) = common::given(v)
                    {
                        used(v, st)?;
                    }
                    Ok(())
                })?;
            }
        }
        br#""content_block_start""# => {
            if let (Some(wire), Some(block)) = (index, block) {
                start(wire, block, st, reply, on)?;
            }
        }
        br#""content_block_delta""# => {
            if let (Some(wire), Some(delta)) = (index, delta) {
                more(wire, delta, st, reply, on)?;
            }
        }
        br#""message_delta""# => {
            if let Some(d) = delta {
                fields(d, &mut |k, v| {
                    if k == "stop_reason" && v.starts_with(b"\"") {
                        st.stop = Some(common::string(v));
                        crate::turn::quiet::finished();
                    }
                    Ok(())
                })?;
            }
            if let Some(u) = usage {
                used(u, st)?;
            }
        }
        br#""message_stop""# => {
            st.stopped = true;
            return Ok(Flow::Stop);
        }
        br#""error""# => {
            let (retry, message) = failure::classify(data);
            // 原文交给请求那一头照出错分类分（`turn/request.rs`）。
            reply.error = data.to_vec();
            return Ok(Flow::Failed(retry, message));
        }
        _ => {}
    }
    Ok(Flow::Go)
}

/// 一段用量：有哪项盖哪项。
fn used(v: &[u8], st: &mut State) -> Result<(), Error> {
    fields(v, &mut |k, v| {
        let slot = match k {
            "input_tokens" => 0,
            "cache_read_input_tokens" => 1,
            "cache_creation_input_tokens" => 2,
            "output_tokens" => 3,
            _ => return Ok(()),
        };
        if let Some(n) = common::number(v) {
            st.usage[slot] = Some(n);
        }
        Ok(())
    })
}

/// `content_block_start`：照 `content_block.type` 开一块。
fn start(
    wire: u64,
    block: &[u8],
    st: &mut State,
    reply: &mut Reply,
    on: &mut dyn FnMut(Piece<'_>),
) -> Result<(), Error> {
    let (mut ty, mut text, mut thinking, mut signature, mut data, mut id, mut name) = (
        &b""[..],
        None,
        None,
        None,
        None,
        String::new(),
        String::new(),
    );
    fields(block, &mut |k, v| {
        match k {
            "type" => ty = v,
            "text" => text = Some(v),
            "thinking" => thinking = Some(v),
            "signature" => signature = Some(v),
            "data" => data = Some(v),
            "id" => id = common::string(v),
            "name" => name = common::string(v),
            _ => {}
        }
        Ok(())
    })?;
    // 同一个 `index` 又开一块：照协议不会有；有的兼容层并行的几次调用都写 0，`id` 不一样的是新的一次。别的只认第一次。
    if let Some(known) = st.blocks.iter().rev().find(|b| b.wire == wire)
        && (id.is_empty() || known.id.is_empty() || known.id == id)
    {
        return Ok(());
    }
    let kind = match ty {
        br#""text""# => {
            st.kept.push(Kept::Text(0));
            Kind::Text(st.kept.len() - 1)
        }
        br#""thinking""# => {
            st.kept.push(Kept::Reasoning {
                len: 0,
                signature: signature.map(common::string).unwrap_or_default(),
                id: String::new(),
                encrypted: String::new(),
            });
            Kind::Thinking(st.kept.len() - 1)
        }
        br#""redacted_thinking""# => {
            st.kept
                .push(Kept::Redacted(data.map(common::string).unwrap_or_default()));
            Kind::Redacted
        }
        // 到了上限的不认（`openai::MOST_CALLS`，2026-11-28 帮手八十八）：当不认的块，它的增量不理。
        br#""tool_use""# if reply.calls.len() < crate::openai::MOST_CALLS => {
            let k = reply.calls.len();
            reply.calls.push(Call {
                id: id.clone(),
                name,
                arguments: String::new(),
            });
            st.kept.push(Kept::Call(k));
            on(Piece::Call {
                index: k,
                name: &reply.calls[k].name,
            });
            Kind::Tool(k)
        }
        _ => Kind::Other,
    };
    let id = if matches!(kind, Kind::Tool(_)) {
        id
    } else {
        String::new()
    };
    st.blocks.push(Block { wire, id, kind });
    match (kind, text, thinking) {
        (Kind::Text(e), Some(t), _) => said(t, e, st, reply, on, false),
        (Kind::Thinking(e), _, Some(t)) => said(t, e, st, reply, on, true),
        _ => Ok(()),
    }
}

/// `content_block_delta`：正文、思考、参数的一段，思考的签名；没开的块、不认的块、对不上的种类不理。
fn more(
    wire: u64,
    delta: &[u8],
    st: &mut State,
    reply: &mut Reply,
    on: &mut dyn FnMut(Piece<'_>),
) -> Result<(), Error> {
    let Some(kind) = st
        .blocks
        .iter()
        .rev()
        .find(|b| b.wire == wire)
        .map(|b| b.kind)
    else {
        return Ok(());
    };
    let (mut ty, mut value) = (&b""[..], None);
    let field = match kind {
        Kind::Text(_) => "text",
        Kind::Thinking(_) => "thinking",
        Kind::Tool(_) => "partial_json",
        Kind::Redacted | Kind::Other => return Ok(()),
    };
    let mut signature = None;
    fields(delta, &mut |k, v| {
        match k {
            "type" => ty = v,
            "signature" => signature = Some(v),
            k if k == field => value = Some(v),
            _ => {}
        }
        Ok(())
    })?;
    match (kind, ty, value) {
        (Kind::Text(e), br#""text_delta""#, Some(t)) => said(t, e, st, reply, on, false),
        (Kind::Thinking(e), br#""thinking_delta""#, Some(t)) => said(t, e, st, reply, on, true),
        (Kind::Thinking(e), br#""signature_delta""#, _) => {
            // 签名只认第一次（同旧程序）。
            if let (Some(Kept::Reasoning { signature: s, .. }), Some(v)) =
                (st.kept.get_mut(e), signature)
                && s.is_empty()
            {
                *s = common::string(v);
            }
            Ok(())
        }
        (Kind::Tool(k), br#""input_json_delta""#, Some(t)) => {
            let at = common::append(t, &mut reply.calls[k].arguments)?;
            let args = &reply.calls[k].arguments[at..];
            if !args.is_empty() {
                on(Piece::CallArgs {
                    index: k,
                    text: args,
                });
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// 一段正文（`thinking` 是思考）：接上、记进这一块的长度、交给界面；空的不交。
fn said(
    v: &[u8],
    e: usize,
    st: &mut State,
    reply: &mut Reply,
    on: &mut dyn FnMut(Piece<'_>),
    thinking: bool,
) -> Result<(), Error> {
    let into = if thinking {
        &mut reply.reasoning
    } else {
        &mut reply.text
    };
    let at = common::append(v, into)?;
    let added = into.len() - at;
    if added == 0 {
        return Ok(());
    }
    if let Some(Kept::Text(len) | Kept::Reasoning { len, .. }) = st.kept.get_mut(e) {
        *len += added;
    }
    let piece = &into[at..];
    on(if thinking {
        Piece::Reasoning(piece)
    } else {
        Piece::Text(piece)
    });
    Ok(())
}
