//! OpenAI Chat Completions：请求里固定的字、日志的一行怎么变成它的消息，流里哪个键放到哪。

use crate::base::split::lean;
use crate::base::json;
use crate::base::split::apart;
use crate::core::log::{self, Meta};
use crate::core::route::{CLEARED, ENABLE, KEYED, ROUTED, Route, TYPED};

use super::enc::{FROM, NO_TEXT};
use super::sse::{Call, Piece, Reply, Sse, CUT_SHORT, C_ARGS, C_SMALL, C_TEXT, C_THOUGHT, ITEM, POLICY, SKIP, UNKNOWN};

pub const HEAD_MODEL: &[u8] = b"{\"model\":";
pub const HEAD_MESSAGES: &[u8] = b",\"messages\":[";
pub const SYSTEM_OPEN: &[u8] = b"{\"role\":\"system\",\"content\":\"";
pub const USER_OPEN: &[u8] = b"{\"role\":\"user\",\"content\":\"";
pub const USER_CLOSE: &[u8] = b"\"}";
/// 带图的一条：内容是一个数组，里面是一段段的字和图（见 [`super::Api::part`]）。
pub const PARTS_OPEN: &str = apart!("cold", "{\"role\":\"user\",\"content\":[");
/// 见 [`super::Api::part`]，一行一个。
pub const IMAGES: &str = apart!("cold", ",{\"type\":\"text\",\"text\":\"\n{\"type\":\"image_url\",\"image_url\":{\"url\":\"data:\n;base64,\n\"}}");
pub const PARTS_CLOSE: &[u8] = b"\"}]}";
pub const TAIL_OPEN: &[u8] = b"],\"tools\":";
/// 没有工具的，代替 [`TAIL_OPEN`] 和工具说明。
pub const TAIL_BARE: &[u8] = b"]";
pub const TAIL_CLOSE: &[u8] = b",\"stream\":true,\"stream_options\":{\"include_usage\":true}";
pub const EFFORT: &[u8] = b",\"reasoning_effort\":";
pub const MAX_TOKENS: &[u8] = b",\"max_tokens\":";
pub const PATH: &str = "/chat/completions";

/// [`ODD`](crate::core::route::ODD) 的，照这一家的写法（见 [`Route::habits`]）写它自己的几格：打开、关掉思考，留着以前的思考（知道它会思考的
/// 才写：不会的多半不收），会话编号；还有思考强度。
#[lean]
pub fn special(route: &Route, id: &str, out: &mut Vec<u8>) {
    let (habits, effort) = (route.habits, &route.effort[..]);
    let on = match effort {
        "off" | "none" => Some(false),
        "on" => Some(true),
        _ => None,
    };
    out.extend_from_slice(if habits & TYPED != 0 {
        match (on, route.thinks() && habits & CLEARED != 0) {
            (Some(false), _) => rare!(",\"thinking\":{\"type\":\"disabled\"}"),
            (Some(true), false) => rare!(",\"thinking\":{\"type\":\"enabled\"}"),
            (Some(true), true) => rare!(",\"thinking\":{\"type\":\"enabled\",\"clear_thinking\":false}"),
            (None, true) => rare!(",\"thinking\":{\"clear_thinking\":false}"),
            (None, false) => b"",
        }
    } else {
        match on {
            Some(true) if habits & ENABLE != 0 => rare!(",\"enable_thinking\":true"),
            Some(false) if habits & ENABLE != 0 => rare!(",\"enable_thinking\":false"),
            Some(true) if habits & ROUTED != 0 => rare!(",\"reasoning\":{\"enabled\":true}"),
            Some(false) => rare!(",\"reasoning_effort\":\"none\""),
            _ => b"",
        }
    });
    if habits & KEYED != 0 {
        out.extend_from_slice(super::responses::CACHE_KEY);
        json::esc(id, out);
    }
    if on.is_none() && !effort.is_empty() {
        out.extend_from_slice(EFFORT);
        json::esc(effort, out);
    }
}

/// [`Sse`] 认的键；值是它在路径里的编号。键缓冲只有 16 个字节（[`json::Scan::key`]），更长的键照截断了的比。
const KEYS: [[u8; 16]; 20] = [
    wide(b"choices"),
    wide(b"usage"),
    wide(b"error"),
    wide(b"reasoning_conten"),
    wide(b"delta"),
    wide(b"finish_reason"),
    wide(b"content"),
    wide(b"tool_calls"),
    wide(b"index"),
    wide(b"id"),
    wide(b"function"),
    wide(b"name"),
    wide(b"arguments"),
    wide(b"prompt_tokens"),
    wide(b"completion_token"),
    wide(b"prompt_tokens_de"),
    wide(b"prompt_cache_hit"),
    wide(b"cached_tokens"),
    wide(b"cache_write_toke"),
    wide(b"refusal"),
];

/// 不足 16 个字节的键，后面用引号补满：键里不会有单独的引号，补过的不会和别的键相同。这样比的表里没有地址，启动时不用改写。
const fn wide(key: &[u8]) -> [u8; 16] {
    let mut all = [b'"'; 16];
    all.split_at_mut(key.len()).0.copy_from_slice(key);
    all
}

const CHOICES: u8 = 0;
const USAGE: u8 = 1;
const ERROR: u8 = 2;
const REASONING: u8 = 3;
const DELTA: u8 = 4;
const FINISH: u8 = 5;
const CONTENT: u8 = 6;
const TOOL_CALLS: u8 = 7;
const INDEX: u8 = 8;
const ID: u8 = 9;
const FUNCTION: u8 = 10;
const NAME: u8 = 11;
const ARGUMENTS: u8 = 12;
const IN_TOKENS: u8 = 13;
const OUT_TOKENS: u8 = 14;
const DETAILS: u8 = 15;
const HIT: u8 = 16;
const CACHED: u8 = 17;
const WRITE: u8 = 18;
const REFUSAL: u8 = 19;

impl Sse {
    /// 走到了一个值的开头；`first` 是它的头一个字节。
    pub(super) fn value(&mut self, first: u8) {
        let d = self.scan.depth() as usize;
        if d == 0 || d >= self.path.len() {
            return;
        }
        self.path[d] = match self.scan.in_object() {
            true => {
                let key = wide(self.scan.key());
                KEYS.iter().position(|k| *k == key).map_or(UNKNOWN, |k| k as u8)
            }
            false => ITEM,
        };
        // 几种叫法的思考：`reasoning_content`、`reasoning`、`reasoning_text`。
        let other = [&b"reasoning"[..], b"reasoning_text"].iter().position(|k| *k == self.scan.key());
        if d == 4 && other.is_some() {
            self.path[d] = REASONING;
        }
        let (digit, string) = (first.is_ascii_digit(), first == b'"');
        // 第一个 choice 里面的东西单看；别的 choice 不看。
        let (inner, top) = match &self.path[1..=d] {
            [CHOICES] => return self.choice = 0,
            [CHOICES, ITEM] => return self.choice += 1,
            [CHOICES, ITEM, inner @ ..] if self.choice == 1 => (inner, false),
            [CHOICES, ..] => return,
            top => (top, true),
        };
        match *inner {
            [USAGE] => self.have = 0,
            [USAGE, k @ (IN_TOKENS | OUT_TOKENS | HIT | CACHED)] if digit => self.number(match k {
                IN_TOKENS => 0,
                OUT_TOKENS => 1,
                HIT => 3,
                _ => 4,
            }),
            [USAGE, DETAILS, k @ (CACHED | WRITE)] if digit => self.number(if k == CACHED { 2 } else { 5 }),
            [ERROR] if top => self.error(),
            _ if top => {}
            // 拒答的话另有一格，也是给人看的：不认的话这条回答是空的，会原样再请求几次。
            [DELTA, CONTENT | REFUSAL] if string => self.begin(C_TEXT),
            [DELTA, REASONING] if string && !self.thought => {
                self.from = other.map_or(0, |i| i as u8 + 1);
                self.begin(C_THOUGHT);
            }
            [DELTA, TOOL_CALLS, ITEM] => {
                self.stray.tag = None;
                self.stray.given.clear();
                self.stray.name.clear();
                self.stray.args.clear();
            }
            // 写成字符串的（`"0"`）也认。
            [DELTA, TOOL_CALLS, ITEM, INDEX] if digit || string => self.number(6),
            [FINISH] | [DELTA, TOOL_CALLS, ITEM, ID] | [DELTA, TOOL_CALLS, ITEM, FUNCTION, NAME] => {
                self.small.clear();
                if string {
                    self.begin(C_SMALL);
                }
            }
            [DELTA, TOOL_CALLS, ITEM, FUNCTION, ARGUMENTS] if string => self.begin(C_ARGS),
            _ => {}
        }
    }

    /// 一个值刚走完。
    pub(super) fn end(&mut self, reply: &mut Reply, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        let d = self.scan.depth() as usize;
        if d == 0 {
            return self.at = SKIP;
        }
        if d >= self.path.len() {
            return;
        }
        let first = self.choice == 1;
        match self.path[1..=d] {
            [USAGE] | [CHOICES, ITEM, USAGE] => {
                let top = d == 1;
                if self.have & 1 == 0 || (top && self.chose) || (!top && !first) {
                    return;
                }
                self.chose |= !top;
                self.used(reply);
            }
            // 有的每一段都带一个空的，不算。没见过的说法当说完。
            [CHOICES, ITEM, FINISH] if first && !self.small.is_empty() => {
                reply.finished = true;
                self.small.make_ascii_lowercase();
                match &self.small[..] {
                    b"length" | b"max_tokens" | b"max_output_tokens" => reply.full = true,
                    b"content_filter" | b"sensitive" => reply.fault = (POLICY, 400),
                    b"model_context_window_exceeded" => reply.fault = ("finish_reason: model_context_window_exceeded", 400),
                    b"network_error" | b"insufficient_system_resource" | b"aborted" | b"error" => reply.fault = (CUT_SHORT, 0),
                    _ => {}
                }
            }
            [CHOICES, ITEM, DELTA, TOOL_CALLS, ITEM, k @ ID] | [CHOICES, ITEM, DELTA, TOOL_CALLS, ITEM, FUNCTION, k @ NAME] if first => {
                let to = if k == ID { &mut self.stray.given } else { &mut self.stray.name };
                to.clear();
                json::unescape(core::str::from_utf8(&self.small).unwrap_or(""), to);
            }
            [CHOICES, ITEM, DELTA, TOOL_CALLS, ITEM] if first => self.call(reply, tmp, out),
            _ => {}
        }
    }
}

pub(super) const ASSISTANT_OPEN: &[u8] = b"{\"role\":\"assistant\"";
pub(super) const CONTENT_KEY: &[u8] = b",\"content\":";
pub(super) const CONTENT_NULL: &[u8] = b",\"content\":null";
/// 没有思考的回答补的一格：DeepSeek 官方每条回答都要有，缺了整个请求都不收；写空的它收。
pub const NO_THOUGHT: &[u8] = b",\"reasoning_content\":\"\"";
pub(super) const REASONING_KEY: &[u8] = b",\"reasoning_content\":";
pub(super) const CALLS_OPEN: &[u8] = b",\"tool_calls\":[";
pub(super) const CALL_ID: &[u8] = b"{\"id\":";
pub(super) const CALL_NAME: &[u8] = b",\"type\":\"function\",\"function\":{\"name\":";
pub(super) const CALL_ARGS: &[u8] = b",\"arguments\":";
pub(super) const CALL_CLOSE: &[u8] = b"}}";
pub(super) const TOOL_OPEN: &[u8] = b"{\"role\":\"tool\",\"tool_call_id\":";
pub(super) const TOOL_CONTENT: &[u8] = b",\"content\":\"";

/// 思考的来路，记在日志的 `kept` 里（名字和写法和旧版的一样）：从哪一格来的就写回哪一格，有的服务只认自己的那个名字。依次是
/// `reasoning_content`（平常的，不记；旧版早先记）、`reasoning`、`reasoning_text`（没有人试过哪一家收，不带回；别的接口留下的也不带回）。
pub const KEPT: [&str; 3] =
    [r#"{"family":"openai-chat","field":"reasoning_content"}"#, r#"{"family":"openai-chat","field":"reasoning"}"#, r#"{"family":"openai-chat","field":"reasoning_text"}"#];

/// 思考写回去用的键（空的是不带回），和连着它的值（`n` 个字节）一共多长。
pub(super) fn thought_key(flags: u8) -> &'static [u8] {
    [REASONING_KEY, b",\"reasoning\":", b"", b""][(flags / FROM & 3) as usize]
}

/// 每条回答都要有 `reasoning_content` 的供应商，只认这一格：从 `reasoning` 来的思考也写进去，没有思考、思考带不回去的写空的。交回这一行照
/// 它写用的 `flags`、要不要补 [`NO_THOUGHT`]、因此比索引里记的长多少。
pub fn always(e: &log::Entry) -> (u8, bool, u32) {
    let from = e.flags / FROM & 3;
    if e.kind != log::ASSISTANT {
        (e.flags, false, 0)
    } else if e.flags & log::THOUGHT == 0 || from > 1 {
        (e.flags, true, NO_THOUGHT.len() as u32)
    } else {
        // `reasoning_content` 比 `reasoning` 长的几个字节。
        (e.flags - from * FROM, false, from as u32 * "_content".len() as u32)
    }
}

pub(super) fn thought_len(flags: u8, n: u32) -> u32 {
    let key = thought_key(flags).len() as u32;
    key + n * (key > 0) as u32
}

/// 一条回答编进请求以后的长度等：不读日志，照写进去的字数算（和 [`Enc`] 对同一条记录数出来的一样，有测试盯着）。`from` 是思考的
/// 来路（[`KEPT`] 的下标）。
pub fn assistant_meta(st: &log::Streamed, calls: &[Call], from: u8) -> Meta {
    let (mut enc, mut flags) = (ASSISTANT_OPEN.len() as u32, from * FROM);
    if st.reasoning > 0 {
        enc += thought_len(flags, st.reasoning + 2);
        flags |= log::THOUGHT;
    }
    if st.ink.any {
        flags |= log::INKED;
    }
    if st.text > 0 {
        enc += CONTENT_KEY.len() as u32 + st.text + 2;
    } else {
        enc += CONTENT_NULL.len() as u32;
        flags |= NO_TEXT;
    }
    if !calls.is_empty() {
        let mut tmp = Vec::new();
        for c in calls {
            json::esc(&c.id, &mut tmp);
            json::esc(&c.name, &mut tmp);
            enc += (CALL_ID.len() + CALL_NAME.len() + CALL_ARGS.len() + CALL_CLOSE.len() + c.args.len() + 2) as u32;
        }
        enc += (CALLS_OPEN.len() + tmp.len() + calls.len() - 1 + 1) as u32;
    }
    Meta { enc: enc + 1, flags, n: calls.len() as u16, parts: st.parts.clone() }
}
