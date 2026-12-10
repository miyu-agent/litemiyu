//! Responses 的流式回答（[`super`] 的模块文档）：一个 SSE 事件一个事件地读，照 `data` 里的 `type` 认。

use lm2_json::Error;
use lm2_json::raw::{elements, fields};
use std::io::BufRead;

use crate::drivers::anthropic::common::{self, Kept};
use crate::drivers::anthropic::failure;
use crate::openai::{Call, Piece, Reply};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// 正文：`kept` 里第几项。
    Message(usize),
    /// 思考：`kept` 里第几项。
    Reasoning(usize),
    /// 工具调用：第几次。
    Call(usize),
    /// 不认的项（服务端工具这些）。
    Other,
}

struct Open {
    /// 线上的 `output_index`。
    at: u64,
    /// 项的 `id`：同一个 `output_index` 来了 `id` 不一样的一项是新的一项（同旧程序 LM-36）。
    id: String,
    kind: Kind,
    /// 流过字了。
    streamed: bool,
    /// 上一段摘要是第几段：换了一段先接一个空行。
    summary: Option<u64>,
    /// 调用攒着的参数。
    args: String,
    /// 调用的参数交过了。
    settled: bool,
}

#[derive(Default)]
struct State {
    open: Vec<Open>,
    kept: Vec<Kept>,
    /// 收尾的事件：`None` 是 `response.completed`，有的是 `response.incomplete` 的原因。
    ended: Option<Option<String>>,
}

enum Flow {
    Go,
    Stop,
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
            Err(e) => {
                keep(&mut reply, &st);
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
                keep(&mut reply, &st);
                if retry {
                    return Err(Box::new((reply, message)));
                }
                reply.finish = format!("error: {message}");
                return Ok(reply);
            }
            Err(_) => {
                keep(&mut reply, &st);
                // 读不懂的这一段：流完了才冲出来的是流断在半段 JSON 上，可以再来；别的是流里有一段不是 JSON（同旧程序）。
                return Err(Box::new((reply, {
                    let data = data.to_owned();
                    crate::drivers::unreadable(&data, sse.cut())
                })));
            }
        }
        if let Some(e) = crate::drivers::over(seen.get(), crate::drivers::CONTENT_LIMIT) {
            keep(&mut reply, &st);
            return Err(Box::new((reply, e)));
        }
    }
    let Some(ended) = st.ended.take() else {
        keep(&mut reply, &st);
        return Err(Box::new((
            reply,
            "流断了：没等到 response.completed".to_owned(),
        )));
    };
    // 没等到这一项完了的调用：照攒的交。
    for i in 0..st.open.len() {
        settle(&mut st, i, None, &mut reply, on);
    }
    keep(&mut reply, &st);
    reply.finish = match ended {
        None => "completed".to_owned(),
        // 写到了输出上限的照常说完（同旧程序）。
        Some(reason) if reason == "max_output_tokens" => reason,
        Some(reason) => format!("error: incomplete: {reason}"),
    };
    Ok(reply)
}

/// `kept`：有加密的思考才留。
fn keep(reply: &mut Reply, st: &State) {
    let keeps = st
        .kept
        .iter()
        .any(|k| matches!(k, Kept::Reasoning { encrypted, .. } if !encrypted.is_empty()));
    reply.kept = if keeps {
        common::kept_json("openai-responses", "items", &st.kept)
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
    let (mut ty, mut at, mut delta, mut arguments, mut part, mut item, mut response) =
        (&b""[..], None, None, None, None, None, None);
    fields(data, &mut |k, v| {
        match k {
            "type" => ty = v,
            "output_index" => at = common::number(v),
            // 写成 `null` 的当没写（清单乙 1）。
            "delta" => delta = common::given(v),
            "arguments" => arguments = Some(v),
            "summary_index" => part = common::number(v),
            "item" => item = common::given(v),
            "response" => response = common::given(v),
            _ => {}
        }
        Ok(())
    })?;
    let found = |st: &State| at.and_then(|at| st.open.iter().rposition(|o| o.at == at));
    match ty {
        br#""response.output_item.added""# => {
            if let (Some(at), Some(item)) = (at, item) {
                opened(at, item, st, reply, on)?;
            }
        }
        br#""response.output_text.delta""# | br#""response.refusal.delta""# => {
            if let (Some(i), Some(d)) = (found(st), delta) {
                push(st, i, d, reply, on)?;
            }
        }
        br#""response.function_call_arguments.delta""# => {
            // 参数攒到这一项完了才交给界面。
            if let (Some(i), Some(d)) = (found(st), delta) {
                common::append(d, &mut st.open[i].args)?;
            }
        }
        br#""response.function_call_arguments.done""# => {
            if let (Some(i), Some(a)) = (found(st), arguments) {
                let whole = common::string(a);
                if !whole.is_empty() {
                    st.open[i].args = whole;
                }
            }
        }
        br#""response.reasoning_summary_text.delta""# | br#""response.reasoning_text.delta""# => {
            if let (Some(i), Some(d)) = (found(st), delta) {
                let (before, streamed) = (st.open[i].summary, st.open[i].streamed);
                if let (Some(part), Some(before)) = (part, before)
                    && part != before
                    && streamed
                {
                    push(st, i, br#""\n\n""#, reply, on)?;
                }
                if part.is_some() {
                    st.open[i].summary = part;
                }
                push(st, i, d, reply, on)?;
            }
        }
        br#""response.output_item.done""# => {
            if let (Some(at), Some(item)) = (at, item)
                && let Some(i) = opened(at, item, st, reply, on)?
            {
                done(st, i, item, reply, on)?;
            }
        }
        br#""response.completed""# | br#""response.incomplete""# => {
            let mut reason = None;
            if let Some(r) = response {
                fields(r, &mut |k, v| {
                    match k {
                        "usage" if v != b"null" => used(v, reply)?,
                        "incomplete_details" if v.starts_with(b"{") => {
                            fields(v, &mut |k, v| {
                                // 空的、`null` 的照没写（同旧程序写 `unknown`）。
                                if k == "reason" {
                                    reason = Some(common::string(v)).filter(|r| !r.is_empty());
                                }
                                Ok(())
                            })?;
                        }
                        _ => {}
                    }
                    Ok(())
                })?;
            }
            st.ended = Some(match ty {
                br#""response.completed""# => None,
                _ => Some(reason.unwrap_or_else(|| "unknown".to_owned())),
            });
            return Ok(Flow::Stop);
        }
        br#""response.failed""# => {
            // 报错在 `response` 那个对象的 `error` 里。
            let (retry, message) = failure::classify(response.unwrap_or(data));
            // 原文交给请求那一头照出错分类分（`turn/request.rs`）。
            reply.error = response.unwrap_or(data).to_vec();
            return Ok(Flow::Failed(retry, message));
        }
        br#""error""# => {
            let (retry, message) = failure::classify(data);
            reply.error = data.to_vec();
            return Ok(Flow::Failed(retry, message));
        }
        _ => {}
    }
    Ok(Flow::Go)
}

/// 用量：`input_tokens` 含命中的（就是 [`crate::record::Usage::input`]），命中的是 `input_tokens_details.cached_tokens`；这一家
/// 不报写缓存。没有 `input_tokens` 的不算用量。
fn used(v: &[u8], reply: &mut Reply) -> Result<(), Error> {
    let (mut input, mut cached, mut output) = (None, None, None);
    fields(v, &mut |k, v| {
        match k {
            "input_tokens" => input = common::number(v),
            "output_tokens" => output = common::number(v),
            "input_tokens_details" if v.starts_with(b"{") => fields(v, &mut |k, v| {
                if k == "cached_tokens" {
                    cached = common::number(v);
                }
                Ok(())
            })?,
            _ => {}
        }
        Ok(())
    })?;
    if let Some(input) = input {
        reply.usage.input = input;
        reply.usage.cache_read = cached.unwrap_or(0);
        reply.usage.cache_write = 0;
        reply.usage.output = output.unwrap_or(0);
    }
    Ok(())
}

/// 照 `item.type` 开一项；开过的不再开。交回这一项（不认的没有）。
fn opened(
    at: u64,
    item: &[u8],
    st: &mut State,
    reply: &mut Reply,
    on: &mut dyn FnMut(Piece<'_>),
) -> Result<Option<usize>, Error> {
    let (mut ty, mut id, mut name, mut call_id) = (&b""[..], String::new(), None, None);
    fields(item, &mut |k, v| {
        match k {
            "type" => ty = v,
            "id" => id = common::string(v),
            "name" => name = Some(v),
            "call_id" => call_id = Some(v),
            _ => {}
        }
        Ok(())
    })?;
    if let Some(i) = st.open.iter().rposition(|o| o.at == at) {
        let known = &st.open[i];
        // 同一个 `output_index` 来了 `id` 不一样的一项：照协议不会有；有的兼容层并行的几次调用都写 0，是新的一项。
        let new =
            known.kind != Kind::Other && !id.is_empty() && !known.id.is_empty() && known.id != id;
        if !new {
            return Ok((known.kind != Kind::Other).then_some(i));
        }
    }
    let kind = match ty {
        br#""message""# => {
            st.kept.push(Kept::Text(0));
            Kind::Message(st.kept.len() - 1)
        }
        br#""reasoning""# => {
            st.kept.push(Kept::Reasoning {
                len: 0,
                signature: String::new(),
                id: String::new(),
                encrypted: String::new(),
            });
            Kind::Reasoning(st.kept.len() - 1)
        }
        // 到了上限的不认（`openai::MOST_CALLS`，2026-11-28 帮手八十八）：当不认的项。
        br#""function_call""# if reply.calls.len() < crate::openai::MOST_CALLS => {
            let k = reply.calls.len();
            reply.calls.push(Call {
                id: call_id.map(common::string).unwrap_or_default(),
                name: name.map(common::string).unwrap_or_default(),
                arguments: String::new(),
            });
            st.kept.push(Kept::Call(k));
            on(Piece::Call {
                index: k,
                name: &reply.calls[k].name,
            });
            Kind::Call(k)
        }
        _ => Kind::Other,
    };
    st.open.push(Open {
        at,
        id,
        kind,
        streamed: false,
        summary: None,
        args: String::new(),
        settled: false,
    });
    Ok((kind != Kind::Other).then_some(st.open.len() - 1))
}

/// 一段字（JSON 字符串的原文）接进这一项：正文进 `text`，思考进 `reasoning`；空的不交。
fn push(
    st: &mut State,
    i: usize,
    v: &[u8],
    reply: &mut Reply,
    on: &mut dyn FnMut(Piece<'_>),
) -> Result<(), Error> {
    let (into, e, thinking) = match st.open[i].kind {
        Kind::Message(e) => (&mut reply.text, e, false),
        Kind::Reasoning(e) => (&mut reply.reasoning, e, true),
        Kind::Call(_) | Kind::Other => return Ok(()),
    };
    let at = common::append(v, into)?;
    let added = into.len() - at;
    if added == 0 {
        return Ok(());
    }
    st.open[i].streamed = true;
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

/// `response.output_item.done`：调用交参数；一个字都没流过来的照整段补上；思考有加密内容的记进 `kept`。
fn done(
    st: &mut State,
    i: usize,
    item: &[u8],
    reply: &mut Reply,
    on: &mut dyn FnMut(Piece<'_>),
) -> Result<(), Error> {
    let (mut id, mut encrypted, mut arguments, mut content, mut summary) =
        (None, None, None, None, None);
    fields(item, &mut |k, v| {
        match k {
            "id" => id = Some(v),
            "encrypted_content" => encrypted = Some(v),
            "arguments" => arguments = Some(v),
            "content" => content = Some(v),
            "summary" => summary = Some(v),
            _ => {}
        }
        Ok(())
    })?;
    let streamed = st.open[i].streamed;
    match st.open[i].kind {
        Kind::Call(_) => settle(st, i, arguments.map(common::string), reply, on),
        Kind::Message(_) if !streamed => {
            let mut said = Vec::new();
            for key in ["text", "refusal"] {
                texts(content, key, &mut said)?;
            }
            push_all(st, i, &said, "", reply, on)?;
        }
        Kind::Reasoning(_) if !streamed => {
            let mut said = Vec::new();
            texts(summary, "text", &mut said)?;
            push_all(st, i, &said, "\n\n", reply, on)?;
        }
        _ => {}
    }
    if let Kind::Reasoning(e) = st.open[i].kind
        && let (Some(id), Some(encrypted)) = (id, encrypted)
        && let Some(Kept::Reasoning {
            id: slot,
            encrypted: secret,
            ..
        }) = st.kept.get_mut(e)
    {
        let encrypted = common::string(encrypted);
        if !encrypted.is_empty() {
            *slot = common::string(id);
            *secret = encrypted;
        }
    }
    Ok(())
}

/// 一列对象（`content`、`summary`）里每个的 `key` 那一格（字符串的原文，空的不要）。
fn texts<'a>(list: Option<&'a [u8]>, key: &str, out: &mut Vec<&'a [u8]>) -> Result<(), Error> {
    let Some(list) = list.filter(|l| l.starts_with(b"[")) else {
        return Ok(());
    };
    elements(list, &mut |one| {
        if !one.starts_with(b"{") {
            return Ok(());
        }
        fields(one, &mut |k, v| {
            if k == key && v.starts_with(b"\"") && v.len() > 2 {
                out.push(v);
            }
            Ok(())
        })
    })
}

/// 几段字照先后接进这一项，中间接 `between`。
fn push_all(
    st: &mut State,
    i: usize,
    said: &[&[u8]],
    between: &str,
    reply: &mut Reply,
    on: &mut dyn FnMut(Piece<'_>),
) -> Result<(), Error> {
    let mut whole = String::new();
    for (n, v) in said.iter().enumerate() {
        if n > 0 {
            whole.push_str(between);
        }
        common::append(v, &mut whole)?;
    }
    let mut literal = Vec::with_capacity(whole.len() + 2);
    // 写进 Vec 不会出错。
    let _ = common::literal(&mut literal, &whole);
    push(st, i, &literal, reply, on)
}

/// 调用的参数交一整段（只交一次）：`whole` 是整段给的，空的、没有的照攒着的。
fn settle(
    st: &mut State,
    i: usize,
    whole: Option<String>,
    reply: &mut Reply,
    on: &mut dyn FnMut(Piece<'_>),
) {
    let open = &mut st.open[i];
    let Kind::Call(k) = open.kind else {
        return;
    };
    if open.settled {
        return;
    }
    open.settled = true;
    let args = whole
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| std::mem::take(&mut open.args));
    reply.calls[k].arguments = args;
    if !reply.calls[k].arguments.is_empty() {
        on(Piece::CallArgs {
            index: k,
            text: &reply.calls[k].arguments,
        });
    }
}
