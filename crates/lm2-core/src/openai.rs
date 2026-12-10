//! OpenAI Chat 的流式回答（七之二第 3 条）：一个 SSE 事件一个事件地读，认 `content`、思考、`tool_calls`（参数分段送，照
//! `index` 找到是哪一次调用再接起来，见 [`Calls`]）、`finish_reason`、`usage`。
//!
//! 思考认三格（同旧程序 `openai_chat/decode.rs`，2026-11-27 帮手四十三补）：`reasoning_content`、`reasoning`、`reasoning_text`，
//! 一段里几格都有的照这个先后取头一个不空的。头一段思考从哪一格来记进回答的 `kept`（[`CAME_FROM`]），照来路回传时照它写回
//! （[`crate::record`]）：`reasoning_content` 是平常的，不记。

use std::io::BufRead;

use lm2_json::{Error, Reader};

use crate::record::Usage;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_usage;

#[derive(Default)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Default)]
pub struct Reply {
    pub text: String,
    pub reasoning: String,
    pub calls: Vec<Call>,
    pub finish: String,
    pub usage: Usage,
    /// 这一种接口要原样交回给它自己的私有数据（Anthropic 思考块的 `signature`、`redacted_thinking`，Responses 的 reasoning
    /// 项这类）：一个 JSON 对象的原文，`family` 是接口的名字（[`crate::drivers::Driver::name`]），别的格各接口自己定；没有的是
    /// 空的。写进 `assistant` 记录的 `kept`，下一次拼请求时只有同一种接口的编码器读它（阶段 2 块四）。
    pub kept: Vec<u8>,
    /// 流里报的错（SSE 的 `error` 事件这类）那一段 JSON 的原文：交给请求那一头照出错分类分（`turn/request.rs`，同旧程序
    /// `Failure::stream`）。没报错的是空的。
    pub error: Vec<u8>,
}

/// 思考的来路写进 `kept` 的样子（同旧程序记在私有数据里的 `{"field":…}`）：`family` 是这一种接口，别的接口的编码器不读它。
pub const CAME_FROM: &str = r#"{"family":"openai-chat","field":"#;

/// 一次回答里最多认几次工具调用（2026-11-28 帮手八十八，LM-34）。旧程序没有上限；这里定 256：平常一次回答并排的调用是个位数，
/// 到了几百次的只会是中转站、兼容层交出了离谱的东西。再多的调用不认（不派、不记），三种接口都照这个数。
pub const MOST_CALLS: usize = 256;

/// 读到的一小段，交给界面。
pub enum Piece<'a> {
    Reasoning(&'a str),
    Text(&'a str),
    /// 回答里开始了第 `index` 次工具调用（照 `tool_calls` 的 `index`），叫 `name`。
    Call {
        index: usize,
        name: &'a str,
    },
    /// 第 `index` 次调用的参数又到了一段（JSON 原文的一截）。
    CallArgs {
        index: usize,
        text: &'a str,
    },
}

/// 读完一次流式回答。`on` 每读到一小段字调一次。中途出错的，连同已经收到的那一截交回。
pub fn stream(
    body: &mut dyn BufRead,
    on: &mut dyn FnMut(Piece<'_>),
) -> Result<Reply, Box<(Reply, String)>> {
    let mut reply = Reply::default();
    let mut calls = Calls::default();
    let mut sse = crate::drivers::sse(body);
    let seen = std::cell::Cell::new(0);
    let on = &mut crate::drivers::counted(on, &seen);
    loop {
        let data = match sse.next() {
            Ok(Some(d)) => d,
            // 没说完（没有 `[DONE]`、没有 `finish_reason`）连接就关了：回答是半截的。
            Ok(None) if reply.finish.is_empty() => {
                return Err(Box::new((
                    reply,
                    crate::drivers::ended_early("finish_reason", "[DONE]"),
                )));
            }
            Ok(None) => break,
            // 说完了、只差 `[DONE]` 时读不下去了（等了一小截、连接断了）：当说完了收尾（同旧程序）。
            Err(_) if !reply.finish.is_empty() => break,
            Err(e) => return Err(Box::new((reply, crate::drivers::broke(&e)))),
        };
        if data == "[DONE]" {
            break;
        }
        let mut src = data.as_bytes();
        let mut r = Reader::new(&mut src);
        let got = event(&mut r, &mut reply, &mut calls, on);
        // 读法放掉时才把读到的告诉底下（`lm2_json::Reader` 的 `Drop`）：先放掉，下面才能再看 `sse`。
        drop(r);
        if let Ok(true) = got {
            // 流里报了错：后面的不再读（同旧程序 `done || error`）。
            reply.error = data.as_bytes().to_vec();
            break;
        }
        if got.is_err() {
            // 读不懂的这一段：流完了才冲出来的（后面没有空行）是流断在半段 JSON 上，可以再来；别的是流里有一段不是 JSON（同旧程序
            // `openai_chat/decode.rs`）。
            return Err(Box::new((reply, {
                let data = data.to_owned();
                crate::drivers::unreadable(&data, sse.cut())
            })));
        }
        if let Some(e) = crate::drivers::over(seen.get(), crate::drivers::CONTENT_LIMIT) {
            return Err(Box::new((reply, e)));
        }
    }
    Ok(reply)
}

/// 一段事件；交回这一段是不是报了错（`error` 不是空的，同旧程序 `has_content`）。
fn event(
    r: &mut Reader<'_>,
    reply: &mut Reply,
    calls: &mut Calls,
    on: &mut dyn FnMut(Piece<'_>),
) -> Result<bool, Error> {
    let mut error = false;
    // 这一段报的用量：顶层的、头一个 `choices` 里的（Moonshot 写在这里）。两处都有的照后者（同旧程序 `openai_chat/decode.rs`）。
    let (mut at_chunk, mut at_choice) = (None, None);
    let mut head = true;
    r.object(&mut |k, r| match k {
        // 写成 `null` 的格当没写（同旧程序 serde 的 `Option`，清单乙 1：经代理的流里常见）。
        "choices" if r.null()? => Ok(()),
        "choices" => r.array(&mut |r| {
            let first = std::mem::replace(&mut head, false);
            r.object(&mut |k, r| match k {
                "usage" if first => usage(r).map(|u| at_choice = u.or(at_choice.take())),
                "delta" if r.null()? => Ok(()),
                "delta" => delta(r, reply, calls, on),
                "finish_reason" => {
                    if r.null()? {
                        return Ok(());
                    }
                    reply.finish.clear();
                    // 说完了，只差 `[DONE]`：只再等一小截（`turn/quiet.rs`）。
                    crate::turn::quiet::finished();
                    r.string_into(&mut reply.finish)
                }
                _ => r.skip(),
            })
        }),
        "usage" => usage(r).map(|u| at_chunk = u.or(at_chunk.take())),
        "error" => {
            // 空的（`null`、`false`、`0`、`""`、`[]`、`{}`）不算报错（同旧程序 `has_content`）。
            error = match r.peek()? {
                Some(lm2_json::Token::BeginObject) => {
                    let mut any = false;
                    r.object(&mut |_, r| {
                        any = true;
                        r.skip()
                    })?;
                    any
                }
                Some(lm2_json::Token::BeginArray) => {
                    let mut any = false;
                    r.array(&mut |r| {
                        any = true;
                        r.skip()
                    })?;
                    any
                }
                Some(lm2_json::Token::Str) => !r.string()?.is_empty(),
                Some(lm2_json::Token::Number) => r.f64()? != 0.0,
                Some(lm2_json::Token::True | lm2_json::Token::False) => r.bool()?,
                _ => {
                    r.skip()?;
                    false
                }
            };
            Ok(())
        }
        _ => r.skip(),
    })?;
    r.finish()?;
    // 报错的那一段不认用量（同旧程序：先看 `error`）。
    if let Some(found) = at_choice.or(at_chunk).filter(|_| !error) {
        reply.usage = found;
    }
    Ok(error)
}

/// 一段用量（同旧程序 `openai_chat/usage.rs`，2026-11-30 帮手一百零四照它补齐）：`prompt_tokens` 不是非负整数的（没写、`null`）
/// 整段不算（有的网关每一段都带一个空的 `usage`），算的这一段整份换掉上一段的。命中的先认 `prompt_tokens_details.cached_tokens`，
/// 再认 `prompt_cache_hit_tokens`（DeepSeek）、顶层的 `cached_tokens`；写缓存认 `prompt_tokens_details.cache_write_tokens`。
/// 不是对象的、各格不是非负整数的当没写。
fn usage(r: &mut Reader<'_>) -> Result<Option<Usage>, Error> {
    if r.peek()? != Some(lm2_json::Token::BeginObject) {
        r.skip()?;
        return Ok(None);
    }
    let (mut prompt, mut output, mut hit, mut top) = (None, None, None, None);
    let (mut details, mut write) = (None, None);
    r.object(&mut |k, r| match k {
        "prompt_tokens" => number(r).map(|n| prompt = n),
        "completion_tokens" => number(r).map(|n| output = n),
        "prompt_cache_hit_tokens" => number(r).map(|n| hit = n),
        "cached_tokens" => number(r).map(|n| top = n),
        "prompt_tokens_details" => {
            if r.peek()? != Some(lm2_json::Token::BeginObject) {
                return r.skip();
            }
            r.object(&mut |k, r| match k {
                "cached_tokens" => number(r).map(|n| details = n),
                "cache_write_tokens" => number(r).map(|n| write = n),
                _ => r.skip(),
            })
        }
        _ => r.skip(),
    })?;
    Ok(prompt.map(|input| Usage {
        input,
        output: output.unwrap_or(0),
        cache_read: details.or(hit).or(top).unwrap_or(0),
        cache_write: write.unwrap_or(0),
    }))
}

/// 一个非负整数；别的（`null`、字符串、带小数点的）当没写（同旧程序 `as_u64`）。
fn number(r: &mut Reader<'_>) -> Result<Option<u64>, Error> {
    match r.peek()? {
        Some(lm2_json::Token::Number) => match r.u64() {
            Ok(n) => Ok(Some(n)),
            Err(Error::Type { .. }) => Ok(None),
            Err(e) => Err(e),
        },
        _ => r.skip().map(|()| None),
    }
}

fn delta(
    r: &mut Reader<'_>,
    reply: &mut Reply,
    calls: &mut Calls,
    on: &mut dyn FnMut(Piece<'_>),
) -> Result<(), Error> {
    // 这一段的思考：哪一格（0、1、2 照上面的先后）、字。
    let mut thought: Option<(usize, String)> = None;
    let mut text_from = None;
    r.object(&mut |k, r| match k {
        "content" => {
            if r.null()? {
                return Ok(());
            }
            // 交给界面的放到这一段读完：同一段里的思考先交（同旧程序）。
            text_from = Some(reply.text.len());
            r.string_into(&mut reply.text)
        }
        "reasoning_content" | "reasoning" | "reasoning_text" => {
            if r.null()? {
                return Ok(());
            }
            let text = r.string()?;
            let slot = match k {
                "reasoning_content" => 0,
                "reasoning" => 1,
                _ => 2,
            };
            if !text.is_empty() && thought.as_ref().is_none_or(|(at, _)| slot < *at) {
                thought = Some((slot, text));
            }
            Ok(())
        }
        "tool_calls" if r.null()? => Ok(()),
        "tool_calls" => r.array(&mut |r| {
            let mut index = None;
            let mut call = Call::default();
            r.object(&mut |k, r| match k {
                "index" | "id" | "function" if r.null()? => Ok(()),
                "index" => r.u64().map(|i| index = Some(i)),
                "id" => r.string_into(&mut call.id),
                "function" => r.object(&mut |k, r| match k {
                    "name" | "arguments" if r.null()? => Ok(()),
                    "name" => r.string_into(&mut call.name),
                    "arguments" => r.string_into(&mut call.arguments),
                    _ => r.skip(),
                }),
                _ => r.skip(),
            })?;
            calls.take(index, call, reply, on);
            Ok(())
        }),
        _ => r.skip(),
    })?;
    if let Some((slot, text)) = thought {
        if reply.reasoning.is_empty() && slot > 0 {
            let field = ["reasoning_content", "reasoning", "reasoning_text"][slot];
            reply.kept = format!("{CAME_FROM}\"{field}\"}}").into_bytes();
        }
        reply.reasoning.push_str(&text);
        on(Piece::Reasoning(&text));
    }
    // 空的正文不交（同旧程序 `openai_chat/decode.rs`）：有的后端每一段思考都带一个 `"content":""`，交了的话界面当成开始说正文，
    // 每一段思考各成一条（2026-12-03 项目主人报，重写时漏搬的）。
    if let Some(start) = text_from
        && start < reply.text.len()
    {
        on(Piece::Text(&reply.text[start..]));
    }
    Ok(())
}

/// 这一次回答里收到过的工具调用（2026-11-28 帮手八十八，LM-34，照旧程序 `openai_chat/decode.rs` 的 `slot`）。`index` 只拿来认
/// 是哪一次，不当位置用：原来当 `Vec` 的下标，`index` 很大时要么越界、要么一下子申请几十 TB、要么造出成千上万次空的调用；同一个
/// `index` 来了几次 `id` 不一样的调用时接成了一次坏的。名字到了的才算开始，照名字到的先后排进 [`Reply::calls`]；一直没有名字的
/// 不交（同旧程序）。
#[derive(Default)]
struct Calls {
    seen: Vec<Seen>,
    /// 到了 [`MOST_CALLS`] 以后有一次新的调用没认：后面既没有 `index` 也没有 `id` 的片段算它的，一样不认。
    dropped: bool,
}

/// 收到过的一次调用：线上的 `index`、头一个不空的 `id`、在 [`Reply::calls`] 里第几次（名字到了以后才有），名字到之前先到的参数。
struct Seen {
    index: Option<u64>,
    id: String,
    at: Option<usize>,
    early: String,
}

impl Calls {
    /// 这一片属于哪一次调用：先按 `index`，没有再按 `id`，都没有就是最近的那一次；认不出的是新的一次。同一个 `index` 来了个
    /// 和那一次不一样的 `id`，也是新的一次（旧程序 LM-36，有的兼容层并行的几次都写 `index: 0`）；同一个 `index` 的照最近的
    /// 那一次认。交回 `None` 的是不认的那一片。
    fn slot(&mut self, index: Option<u64>, id: &str) -> Option<usize> {
        let found = match index {
            Some(index) => self
                .seen
                .iter()
                .rposition(|s| s.index == Some(index))
                .filter(|&at| {
                    let known = &self.seen[at].id;
                    id.is_empty() || known.is_empty() || known == id
                }),
            None if !id.is_empty() => self.seen.iter().position(|s| s.id == id),
            None if self.dropped => return None,
            None => self.seen.len().checked_sub(1),
        };
        if found.is_some() {
            return found;
        }
        if self.seen.len() >= MOST_CALLS {
            self.dropped = true;
            return None;
        }
        self.seen.push(Seen {
            index,
            id: String::new(),
            at: None,
            early: String::new(),
        });
        Some(self.seen.len() - 1)
    }

    /// 收下一片：编号、名字只认头一个不空的（同旧程序），参数接在后面。名字头一次到的那一刻算开始，之前先到的参数一起交出去。
    fn take(
        &mut self,
        index: Option<u64>,
        piece: Call,
        reply: &mut Reply,
        on: &mut dyn FnMut(Piece<'_>),
    ) {
        let Some(k) = self.slot(index, &piece.id) else {
            return;
        };
        let seen = &mut self.seen[k];
        if seen.id.is_empty() {
            seen.id.clone_from(&piece.id);
        }
        let at = match seen.at {
            Some(at) => at,
            None if piece.name.is_empty() => {
                // 名字还没到、参数先到的（极少见）：先攒着，不交给界面。
                seen.early.push_str(&piece.arguments);
                return;
            }
            None => {
                let at = reply.calls.len();
                seen.at = Some(at);
                reply.calls.push(Call {
                    id: seen.id.clone(),
                    name: piece.name,
                    arguments: std::mem::take(&mut seen.early) + &piece.arguments,
                });
                let call = &reply.calls[at];
                on(Piece::Call {
                    index: at,
                    name: &call.name,
                });
                if !call.arguments.is_empty() {
                    on(Piece::CallArgs {
                        index: at,
                        text: &call.arguments,
                    });
                }
                return;
            }
        };
        let call = &mut reply.calls[at];
        if call.id.is_empty() {
            call.id.clone_from(&seen.id);
        }
        if !piece.arguments.is_empty() {
            call.arguments.push_str(&piece.arguments);
            on(Piece::CallArgs {
                index: at,
                text: &piece.arguments,
            });
        }
    }
}
