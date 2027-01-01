//! OpenAI Responses：请求里固定的字、一条回答怎么排成几项，流里哪个事件、哪个键放到哪。只有用它的人才载入，都标成少用的。
//!
//! 对方不存对话（`store` 写假），思考加密了给回来，下一次原样带回：和 `phase`（这段话是过渡还是答复）一起记在日志的 `kept` 里，写法和旧版的
//! 一样，字不另存，只记各占多少个字节。

use crate::base::opt::index;
use crate::base::split::apart;
use crate::base::{fmt, json};
use crate::net::http;

use super::row::{Cells, Seg, Span, Units, ARGS, ID, NAME, PHASE, SEAL, TEXT, THOUGHT};
use super::sse::{Piece, Reply, Sse, CUT_SHORT, C_ARGS, C_SEAL, C_SMALL, C_TEXT, C_THOUGHT, ITEM, POLICY, SKIP, UNKNOWN};

pub const PATH: &str = "/responses";
pub const HEAD_INPUT: &[u8] = rare!(",\"input\":[");
pub const TAIL_CLOSE: &[u8] = rare!(",\"store\":false,\"stream\":true");
/// 后面接会话编号。
pub const CACHE_KEY: &[u8] = rare!(",\"prompt_cache_key\":");
/// 日志的 `kept` 里 `family` 的值；这一格两头的字，中间是各项。
pub const FAMILY: &str = "\"openai-responses\"";
/// [`Reply::from`]：`kept` 里有值得记下的（密文、`phase`）。
pub const MARKED: u8 = 3;
pub const KEPT: &str = apart!("cold", r#"{"family":"openai-responses","items":["#);

/// `kept` 的收尾，照 [`Reply::half`] 挑：断在一项中间的先把那一项收住，不然整行都不是合法的 JSON。那半项缺编号和长度，发请求时不写。
#[cold]
pub fn kept_end(half: u8) -> &'static str {
    &"\"}]}"[[2, 0, 1, 0][half as usize & 3]..]
}

/// 请求体的收尾：思考强度（空的是没有写；`thinks` 是知道它会思考）、要不要加密的思考、最大输出（0 是不写）、会话编号（对方照它把同一段对话放在一处，缓存才命中）。
/// 不会思考的模型带前两样，整个请求都不收。
#[cold]
#[inline(never)]
pub fn tail(effort: &str, thinks: bool, most: u32, id: &str, out: &mut Vec<u8>) {
    // `on` 是只有开关的：平常就思考，不写强度。
    let (off, effort) = (matches!(effort, "off" | "none"), if effort == "on" { "" } else { effort });
    if off || thinks || !effort.is_empty() {
        out.extend_from_slice(rare!(",\"reasoning\":{"));
        if !effort.is_empty() {
            out.extend_from_slice(b"\"effort\":");
            json::esc(if off { "none" } else { effort }, out);
        }
        if !off {
            out.extend_from_slice(&rare!(",\"summary\":\"auto\"")[effort.is_empty() as usize..]);
            out.extend_from_slice(rare!("},\"include\":[\"reasoning.encrypted_content\"]"));
        } else {
            out.push(b'}');
        }
    }
    if most > 0 {
        out.extend_from_slice(rare!(",\"max_output_tokens\":"));
        fmt::u64(most as u64, out);
    }
    out.extend_from_slice(CACHE_KEY);
    json::esc(id, out);
}

/// 见 [`super::Api::tool`]。
#[inline(never)]
#[cold]
pub fn tool(output: bool, img: bool) -> &'static [u8] {
    match (output, img) {
        (false, _) => rare!("{\"type\":\"function_call_output\",\"call_id\":"),
        (_, false) => b",\"output\":\"",
        // 图另起一条人的话，对方会当成新的一轮，前面几步的思考就不用了。
        _ => rare!(",\"output\":[{\"type\":\"input_text\",\"text\":\""),
    }
}

/// 见 [`super::Api::part`]，一行一个。
pub const IMAGES: &str = apart!("cold", ",{\"type\":\"input_text\",\"text\":\"\n{\"type\":\"input_image\",\"image_url\":\"data:\n;base64,\n\"}");

/// 补上的 `phase`（见 [`super::How::commentary`]），一条话因此长多少。
const COMMENTARY: &[u8] = b"\"commentary\"";
pub const MARK: u32 = ("\"phase\":".len() + COMMENTARY.len() + 1) as u32;

/// 一段回答，`text` 是它不带引号的内容。对方给的 `phase` 原样带回，没有给的、`mark` 时补上。每一项前面都有逗号。
#[cold]
#[inline(never)]
pub fn words(phase: Span, mark: bool, text: Seg, out: &mut Vec<Seg>) {
    if phase.1 > 0 || mark {
        out.push(Seg::Lit(rare!(",{\"role\":\"assistant\",\"phase\":")));
        out.push(if phase.1 > 0 { Seg::Raw(phase) } else { Seg::Lit(COMMENTARY) });
        out.push(Seg::Lit(b",\"content\":\""));
    } else {
        out.push(Seg::Lit(rare!(",{\"role\":\"assistant\",\"content\":\"")));
    }
    out.push(text);
    out.push(Seg::Lit(b"\"}"));
}

/// 没有记号的回答，一整段（空的不写）。
#[cold]
pub fn said(text: Span, mark: bool, out: &mut Vec<Seg>) {
    if text.1 > 2 {
        words((0, 0), mark, Seg::Raw((text.0 + 1, text.1 - 2)), out);
    }
}

/// `kept` 里的一项：一段加密的思考，或者一段回答（`n` 是它们多长）。别的不写：旧版记的调用在第几个（调用都排在后面，夹在调用中间的
/// 话有的对方整个请求都不收），没有密文的思考（对方认不出）。
#[cold]
#[inline(never)]
pub fn item(c: &Cells, n: u32, mark: bool, out: &mut Vec<Seg>) {
    if c[TEXT].1 > 0 && n > 0 {
        words(c[PHASE], mark, Seg::Next(TEXT, n), out);
    } else if c[THOUGHT].1 > 0 && c[ID].1 > 2 && c[SEAL].1 > 2 {
        out.extend([Seg::Lit(rare!(",{\"type\":\"reasoning\",\"id\":")), Seg::Raw(c[ID]), Seg::Lit(rare!(",\"summary\":["))]);
        if n > 0 {
            out.extend([Seg::Lit(rare!("{\"type\":\"summary_text\",\"text\":\"")), Seg::Next(THOUGHT, n), Seg::Lit(b"\"}")]);
        }
        out.extend([Seg::Lit(rare!("],\"encrypted_content\":")), Seg::Raw(c[SEAL]), Seg::Lit(b"}")]);
    }
}

/// 一个调用。不写它在对方那里的编号：对方没有存，会去找。
#[cold]
#[inline(never)]
pub fn call(c: &Cells, out: &mut Vec<Seg>) {
    let or = |k: usize, other: &'static [u8]| if c[k].1 > 0 { Seg::Raw(c[k]) } else { Seg::Lit(other) };
    out.extend([Seg::Lit(rare!(",{\"type\":\"function_call\",\"call_id\":")), or(ID, b"\"\""), Seg::Lit(b",\"name\":"), or(NAME, b"\"\"")]);
    out.extend([Seg::Lit(b",\"arguments\":"), or(ARGS, b"\"{}\""), Seg::Lit(b"}")]);
}

/// 流里认的键，下标加一是它在路径里的编号。扫描器只留头 16 个字节。
const KEYS: &str = apart!("cold", "type\ndelta\nitem\nresponse\nerror\nsummary_index\nid\ncall_id\nname\nphase\narguments\nencrypted_conten\ncontent\nsummary\ntext\nrefusal\n\
incomplete_detai\nreason\nusage\ninput_tokens\noutput_tokens\ninput_tokens_det\ncached_tokens\ncache_write_toke\n");
const TYPE: u8 = 0;
const DELTA: u8 = 1;
const THING: u8 = 2;
const RESPONSE: u8 = 3;
const ERROR: u8 = 4;
const INDEX: u8 = 5;
const ID_OF: u8 = 6;
const CALL_ID: u8 = 7;
const NAME_OF: u8 = 8;
const PHASE_OF: u8 = 9;
const ARGUMENTS: u8 = 10;
const SEALED: u8 = 11;
const CONTENTS: u8 = 12;
const SUMMARY: u8 = 13;
const TEXT_OF: u8 = 14;
const REFUSAL: u8 = 15;
const DETAILS: u8 = 16;
const REASON: u8 = 17;
const USAGE: u8 = 18;
const IN_TOKENS: u8 = 19;
const OUT_TOKENS: u8 = 20;
const IN_DETAILS: u8 = 21;
const CACHED: u8 = 22;
const WRITE: u8 = 23;

/// 认的几种事件，下标加一是 [`Live::event`]；别的不看。参数的增量也不看：有的中转站丢了它的开头，收尾那一项里的整段才是对的。
const EVENTS: &str = apart!("cold", "response.output_text.delta\nresponse.refusal.delta\nresponse.reasoning_summary_text.delta\nresponse.reasoning_text.delta\n\
response.output_item.added\nresponse.output_item.done\nresponse.completed\nresponse.incomplete\nresponse.failed\nerror\n");
const ADDED: u8 = 5;
const DONE: u8 = 6;

/// 一项的几种，下标加一是 [`Live::kind`]：前两种减一是 [`TEXT`]、[`THOUGHT`]。
const KINDS: &str = apart!("cold", "message\nreasoning\nfunction_call\n");
const CALL: u8 = 3;

/// 两段思考中间的空行（JSON 字符串的内容）。
const BLANK: &[u8] = b"\\n\\n";

/// 流走到了哪一项。
#[derive(Default)]
pub struct Live {
    /// 这个事件、这一项是哪一种；还没见到 `type` 的、不认识的是 0。
    pub(super) event: u8,
    pub(super) kind: u8,
    /// 有一项来过开头，还没来收尾。
    open: bool,
    /// 正在来的一项里，回答、思考流过字了：收尾给的整段不要。
    streamed: [bool; 2],
    /// 摘要走到第几段。
    part: Option<u64>,
    /// 收尾给的整段是摘要里的。
    summary: bool,
    /// 记进日志的回答、思考一共多长，到上一项为止多长。
    pub(crate) units: [Units; 2],
    pub(super) mark: [u32; 2],
    /// 这一项的编号、`phase`（原文，不带引号）。
    id: Vec<u8>,
    phase: Vec<u8>,
    /// `kept` 里写下过一项了；anthropic 这一项的签名写下了。
    pub(super) any: bool,
    pub(super) sealed: bool,
    /// 上一项以后来的思考的原文多长。
    pub(super) raw: u32,
    /// anthropic：前面的几块里有过不是空白的字。
    pub(super) spoke: bool,
}

impl Sse {
    #[cold]
    pub(super) fn live(&mut self) -> &mut Live {
        self.live.get_or_insert_default()
    }

    /// 要记进日志的又一截。
    #[inline(never)]
    #[cold]
    pub(super) fn grew(&mut self, k: usize, raw: &str) {
        let live = self.live();
        live.units[k].feed(raw.as_bytes());
        live.raw += if k == THOUGHT { raw.len() as u32 } else { 0 };
    }

    /// 同 chat 的 [`Sse::value`]。
    #[cold]
    #[inline(never)]
    pub(super) fn begin_response(&mut self, first: u8) {
        let d = self.scan.depth() as usize;
        if d == 0 || d >= self.path.len() {
            return;
        }
        let name = core::str::from_utf8(self.scan.key()).unwrap_or("");
        self.path[d] = if self.scan.in_object() { index(KEYS, b'\n', name).map_or(UNKNOWN, |k| k as u8) } else { ITEM };
        let string = first == b'"';
        let live = self.live.get_or_insert_default();
        let cap = match self.path[1..=d] {
            [THING] => {
                live.kind = 0;
                live.id.clear();
                self.stray.given.clear();
                self.stray.name.clear();
                return;
            }
            [TYPE] | [THING, TYPE | ID_OF | CALL_ID | NAME_OF | PHASE_OF] | [RESPONSE, DETAILS, REASON] => {
                self.small.clear();
                C_SMALL
            }
            [DELTA] | [THING, ARGUMENTS] => C_ARGS,
            // 不知道是哪一种的先留着，走完了再说。
            [THING, CONTENTS | SUMMARY, ITEM, TEXT_OF | REFUSAL] if live.event != ADDED && !(matches!(live.kind, 1 | 2) && live.streamed[live.kind as usize - 1]) => {
                live.summary = self.path[2] == SUMMARY;
                if live.summary && !self.stray.args.is_empty() {
                    self.stray.args.extend_from_slice(BLANK);
                }
                C_ARGS
            }
            // 开头的那一次也可能带着，不全。
            [THING, SEALED] if live.event == DONE || live.event == 0 && live.open => C_SEAL,
            [ERROR] | [RESPONSE, ERROR] => return self.error(),
            [INDEX] if first.is_ascii_digit() => return self.number(6),
            [RESPONSE, USAGE] => return self.have = 0,
            [RESPONSE, USAGE, k @ (IN_TOKENS | OUT_TOKENS)] if first.is_ascii_digit() => return self.number(k - IN_TOKENS),
            [RESPONSE, USAGE, IN_DETAILS, k @ (CACHED | WRITE)] if first.is_ascii_digit() => return self.number(if k == CACHED { 2 } else { 5 }),
            _ => return,
        };
        if string {
            self.begin(cap);
        }
    }

    /// 同 chat 的 [`Sse::end`]。
    #[cold]
    #[inline(never)]
    pub(super) fn end_response(&mut self, reply: &mut Reply, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        let d = self.scan.depth() as usize;
        if d == 0 {
            self.event(reply, tmp, out);
            return self.at = SKIP;
        }
        if d >= self.path.len() {
            return;
        }
        let small = core::str::from_utf8(&self.small).unwrap_or("");
        let live = self.live.get_or_insert_default();
        match self.path[1..=d] {
            [TYPE] => live.event = index(EVENTS, b'\n', small).map_or(0, |i| i as u8 + 1),
            [THING, TYPE] => live.kind = index(KINDS, b'\n', small).map_or(0, |i| i as u8 + 1),
            [THING, ID_OF] => live.id.extend_from_slice(small.as_bytes()),
            [THING, PHASE_OF] if !small.is_empty() => live.phase = small.into(),
            [THING, CALL_ID] => json::unescape(small, &mut self.stray.given),
            [THING, NAME_OF] => json::unescape(small, &mut self.stray.name),
            [THING, SEALED] if reply.half == 1 => {
                reply.half = 2;
                out(reply, Piece::Kept("\""));
            }
            [RESPONSE, DETAILS, REASON] => match small {
                "max_output_tokens" => reply.full = true,
                "content_filter" => reply.fault = (POLICY, 400),
                _ => {}
            },
            [RESPONSE, USAGE] if self.have & 1 == 1 => self.used(reply),
            _ => {}
        }
    }

    /// 一个事件走完了：这时才一定知道它是哪一种（有的把 `type` 排在字后面）。
    #[cold]
    #[inline(never)]
    fn event(&mut self, reply: &mut Reply, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        let mut held = core::mem::take(&mut self.stray.args);
        let (part, ink) = (self.stray.tag.take(), self.ink.any);
        let live = self.live.get_or_insert_default();
        let (event, kind) = (core::mem::take(&mut live.event), live.kind);
        // 密文不是一项思考的（不认识的一项、一段回答带着它）：就地收住。
        if reply.half > 0 && (event, kind as usize) != (DONE, THOUGHT + 1) {
            reply.half = 0;
            out(reply, Piece::Kept("}"));
        }
        if live.units[THOUGHT].n == 0 && !ink && !held.is_empty() && !reply.summary && (event == 3 || event == DONE && kind as usize == THOUGHT + 1 && live.summary) {
            // 没有密文的也记：日志里「是摘要」写在 `kept` 后面。回答开始以后才到的不进日志，不说。
            (self.from, reply.from, reply.summary) = (MARKED, MARKED, true);
            out(reply, Piece::Summary);
        }
        match event {
            1 | 2 => self.words(TEXT, &held, reply, tmp, out),
            3 | 4 => {
                // 换了一段摘要、换了一项思考：中间空一行。
                let next = if live.streamed[THOUGHT] { part != live.part } else { live.units[THOUGHT].n > 0 && !ink };
                live.part = part;
                if next {
                    self.words(THOUGHT, BLANK, reply, tmp, out);
                }
                self.words(THOUGHT, &held, reply, tmp, out);
            }
            ADDED | DONE if kind == CALL => {
                if event == DONE {
                    self.stray.args = core::mem::take(&mut held);
                }
                // 开头那一次只报名字。
                self.call(reply, tmp, out);
            }
            ADDED => live.open = true,
            DONE if kind > 0 => {
                let k = kind as usize - 1;
                if !live.streamed[k] {
                    // 收尾时才整段给的，和一截一截来的一样空一行。
                    if k == THOUGHT && !held.is_empty() && live.units[k].n > 0 && !ink {
                        self.words(k, BLANK, reply, tmp, out);
                    }
                    self.words(k, &held, reply, tmp, out);
                }
                self.loose([C_TEXT, C_THOUGHT][k], reply, tmp, out);
                self.keep(k, reply, out);
            }
            7 | 8 => {
                reply.finished = true;
                if event == 8 && !reply.full && reply.fault.0.is_empty() {
                    reply.fault = (CUT_SHORT, 0);
                }
                self.over(reply, tmp, out);
            }
            // `error` 里没有写的，原因平铺在这个事件里。
            9 | 10 => {
                reply.code = http::reason(b"", &self.raw, &mut reply.error, &mut reply.said).0;
                self.fail(reply, tmp, out);
            }
            _ => {}
        }
        held.clear();
        if self.stray.args.is_empty() {
            self.stray.args = held;
        }
        self.stray.args.clear();
    }

    /// 回答、思考的一段。
    #[cold]
    #[inline(never)]
    fn words(&mut self, k: usize, raw: &[u8], reply: &mut Reply, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        if !raw.is_empty() {
            self.live().streamed[k] = true;
            self.cap = if k == TEXT { C_TEXT } else { C_THOUGHT };
            self.piece(reply, raw, tmp, out);
        }
    }

    /// 一段密文：头一次来的先写开头。一项里写了两遍的认头一遍。
    #[cold]
    #[inline(never)]
    pub(super) fn seal(&mut self, raw: &str, reply: &mut Reply, out: &mut dyn FnMut(&Reply, Piece)) {
        if reply.half == 0 {
            reply.half = 1;
            let more = core::mem::replace(&mut self.live().any, true);
            out(reply, Piece::Kept(&apart!("cold", ",{\"encrypted_content\":\"")[!more as usize..]));
        }
        if reply.half == 1 {
            out(reply, Piece::Kept(raw));
        }
    }

    /// 回答、思考的一项走完了：它占多长、它的记号写进 `kept`。没有密文的思考不写，对方认不出。
    #[cold]
    #[inline(never)]
    fn keep(&mut self, k: usize, reply: &mut Reply, out: &mut dyn FnMut(&Reply, Piece)) {
        let live = self.live.get_or_insert_default();
        let n = live.units[k].n - core::mem::replace(&mut live.mark[k], live.units[k].n);
        (live.open, live.streamed[k], live.part) = (false, false, None);
        let mut s = String::new();
        let raw = |b| core::str::from_utf8(b).unwrap_or("");
        if k == THOUGHT && core::mem::take(&mut reply.half) > 0 {
            fmt::put(&mut s, &[",\"id\":\"", raw(&live.id), "\",\"reasoning\":"]);
        } else if k == TEXT {
            if core::mem::replace(&mut live.any, true) {
                s.push(',');
            }
            s.push('{');
            if !live.phase.is_empty() {
                fmt::put(&mut s, &["\"phase\":\"", raw(&live.phase), "\","]);
            }
            s.push_str("\"text\":");
        } else {
            return;
        }
        if k == THOUGHT || !live.phase.is_empty() {
            (self.from, reply.from) = (MARKED, MARKED);
        }
        live.phase.clear();
        fmt::num(n as u64, &mut s);
        s.push('}');
        out(reply, Piece::Kept(&s));
    }
}

#[cfg(test)]
#[path = "responses_tests.rs"]
pub(super) mod tests;
