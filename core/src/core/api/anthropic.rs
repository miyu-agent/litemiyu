//! Anthropic Messages：请求里固定的字、一条回答怎么排成几块，流里哪个事件、哪个键放到哪。只有用它的人才载入，都标成少用的。
//!
//! 思考带着签名，签名盖着它前面的每一个字节：带回去的时候一个字都不能差，也不能只带一部分。记在日志的 `kept` 里，写法和旧版的一样，
//! 字不另存，只记各占多少个字节。

use crate::base::opt::index;
use crate::base::split::apart;
use crate::base::{fmt, json};

use super::responses::MARKED;
use super::row::{Cells, Seg, Span, ARGS, ID, LATE, NAME, REDACTED, SEAL, TEXT, THOUGHT, Units};
use super::Api;
use super::sse::{Piece, Reply, Sse, C_ARGS, C_SEAL, C_SMALL, C_TEXT, C_THOUGHT, ITEM, POLICY, SKIP, UNKNOWN};

pub const PATH: &str = "/messages";
/// 顶层的 `system`，中间是它的字；`system` 完了以后是 [`super::chat::HEAD_MESSAGES`]。前面的（工具说明也算）对方留着，下一次不用重读。
pub const SYSTEM_OPEN: &[u8] = b",\"system\":[{\"type\":\"text\",\"text\":\"";
pub const SYSTEM_CLOSE: &[u8] = b"\",\"cache_control\":{\"type\":\"ephemeral\"}}]";
/// 人这一边的一条消息：几个工具结果，然后一块字。一块字、一条消息的收尾，打了点的一块字的收尾。
pub const USER_OPEN: &[u8] = b"{\"role\":\"user\",\"content\":[";
pub const TEXT_OPEN: &[u8] = b"{\"type\":\"text\",\"text\":\"";
pub const TEXT_MARKED: &[u8] = b"\",\"cache_control\":{\"type\":\"ephemeral\"}}";
pub const RESULT_OPEN: &[u8] = b"{\"type\":\"tool_result\",";
pub const RESULT_BAD: &[u8] = b"\"is_error\":true,";
pub const RESULT_MARKED: &[u8] = b"\"cache_control\":{\"type\":\"ephemeral\"},";
pub const ASSISTANT_OPEN: &[u8] = b"{\"role\":\"assistant\",\"content\":[";
pub const CLOSE: &[u8] = b"]}";
/// 见 [`super::Api::part`]，一行一个。
pub const IMAGES: &str = apart!("cold", ",{\"type\":\"text\",\"text\":\"\n{\"type\":\"image\",\"source\":{\"type\":\"base64\",\"media_type\":\"\n\",\"data\":\"\n\"}}");
pub const TAIL_CLOSE: &[u8] = b",\"stream\":true";
/// 日志的 `kept` 里 `family` 的值；这一格开头的字，后面是各块，照收到的先后，收尾的见 [`super::responses::kept_end`]：
/// - 一块思考：`signature`，它占 `reasoning` 那一格的多少个字节（`reasoning` 是解掉转义以后的，`raw` 是原文，旧版不记 `raw`）；回答开始以后
///   才想的不在那一格里，字就在这一项的 `thinking` 里。被遮住的是 `redacted`。断在中间的那一块总在最后，不带。
/// - 一块字：`text` 是它多长。全是空白的对方不收，日志里不留，记成 0：后面的思考盖着它，也就带不回去。
/// - `{"call":n}`：第几个调用。
pub const FAMILY: &str = "\"anthropic\"";
pub const KEPT: &str = r#"{"family":"anthropic","blocks":["#;

/// 请求体的收尾：思考强度（空的不写，照对方平常的；`on` 是只有开关的，打开）、最大输出（一定要写）。
#[cold]
#[inline(never)]
pub fn tail(model: &str, effort: &str, most: u32, out: &mut Vec<u8>) {
    if matches!(effort, "off" | "none") {
        out.extend_from_slice(b",\"thinking\":{\"type\":\"disabled\"}");
    } else if effort == "on" {
        // 别家的模型才只有开关，不一定认 `display`。
        out.extend_from_slice(b",\"thinking\":{\"type\":\"adaptive\"}");
    } else if !effort.is_empty() {
        // Claude 4.5 不认 `adaptive`（要先写好思考的预算），带着它整个请求都不收；强度照收。
        let old = |v: &[u8]| fmt::find(model.as_bytes(), v).is_some();
        if !old(b"4-5") && !old(b"4.5") {
            out.extend_from_slice(b",\"thinking\":{\"type\":\"adaptive\",\"display\":\"summarized\"}");
        }
        out.extend_from_slice(b",\"output_config\":{\"effort\":");
        json::esc(effort, out);
        out.push(b'}');
    }
    out.extend_from_slice(b",\"max_tokens\":");
    fmt::u64(most as u64, out);
}

/// 见 [`super::Api::tool`]；最前面的 [`RESULT_OPEN`] 由拼请求的一方写。
#[cold]
pub fn tool(output: bool, img: bool) -> &'static [u8] {
    match (output, img) {
        (false, _) => b"\"tool_use_id\":",
        (_, false) => b",\"content\":\"",
        _ => b",\"content\":[{\"type\":\"text\",\"text\":\"",
    }
}

/// 一段回答，一整块（空的不写；全是空白的对方不收，由调用方挡住）。每一块前面都有逗号。
#[cold]
pub fn said(text: Span, out: &mut Vec<Seg>) {
    if text.1 > 2 {
        words(Seg::Raw((text.0 + 1, text.1 - 2)), out);
    }
}

/// 一块字，`s` 是它不带引号的内容。
#[cold]
#[inline(never)]
pub fn words(s: Seg, out: &mut Vec<Seg>) {
    out.extend([Seg::Lit(b",{\"type\":\"text\",\"text\":\""), s, Seg::Lit(b"\"}")]);
}

/// `kept` 里的一块字（`ink` 是整条里有没有不是空白的字）、一块思考（`n` 是它们多长），或者被遮住的一块。没有签名的思考不写，对方不收。
#[cold]
#[inline(never)]
pub fn item(c: &Cells, n: u32, ink: bool, out: &mut Vec<Seg>) {
    if c[TEXT].1 > 0 {
        if n > 0 && ink {
            words(Seg::Next(TEXT, n), out);
        }
    } else if c[THOUGHT].1 > 0 && c[SEAL].1 > 2 {
        out.push(Seg::Lit(b",{\"type\":\"thinking\",\"thinking\":\""));
        let late = c[LATE].1 > 2;
        if late || n > 0 {
            out.push(if late { Seg::Raw((c[LATE].0 + 1, c[LATE].1 - 2)) } else { Seg::Next(THOUGHT, n) });
        }
        out.extend([Seg::Lit(b"\",\"signature\":"), Seg::Raw(c[SEAL]), Seg::Lit(b"}")]);
    } else if c[REDACTED].1 > 2 {
        out.extend([Seg::Lit(b",{\"type\":\"redacted_thinking\",\"data\":"), Seg::Raw(c[REDACTED]), Seg::Lit(b"}")]);
    }
}

/// 一个调用。`size` 是参数解掉一层转义以后多长；不是一个对象、补不成合法的是 `None`。
#[cold]
#[inline(never)]
pub fn call(c: &Cells, size: Option<u32>, out: &mut Vec<Seg>) {
    let blank = Seg::Lit(b"\"\"");
    out.extend([Seg::Lit(b",{\"type\":\"tool_use\",\"id\":"), if c[ID].1 > 0 { Seg::Id(c[ID]) } else { blank }]);
    out.extend([Seg::Lit(b",\"name\":"), if c[NAME].1 > 0 { Seg::Id(c[NAME]) } else { blank }]);
    out.extend([Seg::Lit(b",\"input\":"), size.map_or(Seg::Lit(b"{}"), |n| Seg::Args((c[ARGS].0 + 1, c[ARGS].1 - 2), n)), Seg::Lit(b"}")]);
}

/// 编号、工具名的原文的一段（`head`、`tail` 是带着开头、结尾的引号）：对方只收字母、数字、`_`、`-`，别的字节各换成其中的一个，长短不变。换成哪一个
/// 只看这个字节，不都换成同一个：同一条回答里的几个编号常常只差一个数字、一个汉字。
#[cold]
#[inline(never)]
pub fn tame(part: &[u8], head: bool, tail: bool, out: &mut Vec<u8>) {
    const TO: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    for (i, &b) in part.iter().enumerate() {
        let keep = head && i == 0 || tail && i + 1 == part.len() || b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
        out.push(if keep { b } else { TO[b as usize & 63] });
    }
}

/// 参数在日志里是一个字符串，在这里是一个对象：解掉一层转义，一块一块喂。解出来的不比原文长。
///
/// 写得不严的 JSON 也执行过（字符串里直接换行、`\d`），放在字符串里不要紧，拆出来整个请求就坏了，所以顺手补上转义。补不了的整个参数不要了：
/// `\u` 后面不是四个十六进制数字、落单的代理由调用方看出来，`01`、`1.` 这样的数字见 `num`。
#[derive(Default)]
pub struct Peel {
    /// 在原文的转义里：过了反斜杠是 1，`\u` 的四位是 2 到 5。
    at: u8,
    hex: u16,
    /// 在解出来的字符串里是 1，过了那里的反斜杠是 2，那里的 `\u` 的四位是 3 到 6。
    inner: u8,
    /// 字符串外面的一个数字：0 不在数字里；负号后是 1，打头的 0 后是 2，整数位 3，小数点后 4，小数位 5，`e` 后 6，指数的正负号后 7，
    /// 指数位 8。写得不对的是 [`WRONG`]，不再变。
    pub num: u8,
}
pub const WRONG: u8 = 9;

impl Peel {
    #[cold]
    #[inline(never)]
    pub fn feed(&mut self, b: &[u8], out: &mut Vec<u8>) {
        for &b in b {
            // 走完了的一个字，和它照样写成转义的样子（原文里不是转义的没有）；ASCII 以外的只认后一种。
            let (mut form, mut n) = ([b'\\', b, 0, 0, 0, 0], 2);
            let c = match self.at {
                0 if b == b'\\' => {
                    self.at = 1;
                    continue;
                }
                0 => {
                    n = 0;
                    b
                }
                1 if b == b'u' => {
                    (self.at, self.hex) = (2, 0);
                    continue;
                }
                1 => b"bfnrt".iter().position(|&l| l == b).map_or(b, |i| b"\x08\x0c\n\r\t"[i]),
                _ => {
                    self.hex = self.hex << 4 | (b as char).to_digit(16).unwrap_or(0) as u16;
                    self.at += 1;
                    if self.at < 6 {
                        continue;
                    }
                    (form[1], n) = (b'u', 6);
                    (2..6).for_each(|k| form[k] = b"0123456789abcdef"[self.hex as usize >> (20 - 4 * k) & 15]);
                    self.hex.try_into().unwrap_or(0xFF)
                }
            };
            self.at = 0;
            match self.inner {
                0 => {
                    self.inner = (c == b'"') as u8;
                    self.num = match (self.num, c) {
                        (0, b'-') => 1,
                        (0 | 1, b'0') => 2,
                        (0 | 1 | 3, b'0'..=b'9') => 3,
                        (2 | 3, b'.') => 4,
                        (4 | 5, b'0'..=b'9') => 5,
                        (2 | 3 | 5, b'e' | b'E') => 6,
                        (6, b'+' | b'-') => 7,
                        (6..=8, b'0'..=b'9') => 8,
                        (0, _) | (2 | 3 | 5 | 8, b',' | b']' | b'}' | b' ' | b'\t' | b'\r' | b'\n') => 0,
                        _ => WRONG,
                    };
                }
                1 if c == b'"' => self.inner = 0,
                1 if c == b'\\' => {
                    self.inner = 2;
                    continue;
                }
                1 => {}
                2 => {
                    out.push(b'\\');
                    if !b"\"\\/bfnrtu".contains(&c) {
                        out.push(b'\\');
                    }
                    self.inner = if c == b'u' { 3 } else { 1 };
                }
                6 => self.inner = 1,
                k => self.inner = k + 1,
            }
            if n == 6 && c >= 0x80 || self.inner > 0 && c < 0x20 {
                out.extend_from_slice(&form[..n]);
            } else {
                out.push(c);
            }
        }
    }
}

/// 流里认的键，下标是它在路径里的编号。扫描器只留头 16 个字节。
const KEYS: &str = "type\nindex\nmessage\ncontent_block\ndelta\nusage\nerror\nid\nname\ntext\nthinking\nsignature\ndata\npartial_json\nstop_reason\n\
input_tokens\noutput_tokens\ncache_read_input\ncache_creation_i\nstop_details\nexplanation\n";
const TYPE: u8 = 0;
const INDEX: u8 = 1;
const MESSAGE: u8 = 2;
const BLOCK: u8 = 3;
const DELTA: u8 = 4;
const USAGE: u8 = 5;
const ERROR: u8 = 6;
const ID_OF: u8 = 7;
const NAME_OF: u8 = 8;
const TEXT_OF: u8 = 9;
const THINKING: u8 = 10;
const SIGNATURE: u8 = 11;
const DATA: u8 = 12;
const PARTIAL: u8 = 13;
const STOP: u8 = 14;
const IN_TOKENS: u8 = 15;
const WRITE: u8 = 18;
const DETAILS: u8 = 19;
const WHY: u8 = 20;

/// 一块的几种，下标加一是 `Live::kind`。别的（对方自己跑的工具）不看。
const KINDS: &str = "tool_use\nthinking\nredacted_thinking\n";
const CALL: u8 = 1;

/// 认的几种事件，下标加一是 `Live::event`；别的看里面有什么。
const EVENTS: &str = "message_stop\ncontent_block_stop\n";
const OVER: u8 = 1;
const CLOSED: u8 = 2;

/// [`Reply::half`]：停在一项的 `thinking` 里，签名还没有来。
const MUSING: u8 = 3;

impl Sse {
    /// 同 chat 的 [`Sse::value`]。
    #[cold]
    #[inline(never)]
    pub(super) fn begin_message(&mut self, first: u8) {
        let d = self.scan.depth() as usize;
        if d == 0 {
            // 又一个事件。
            self.stray.tag = None;
            self.stray.given.clear();
            self.stray.name.clear();
            self.stray.args.clear();
            (self.live().kind, self.live().event) = (0, 0);
        }
        if d == 0 || d >= self.path.len() {
            return;
        }
        let name = core::str::from_utf8(self.scan.key()).unwrap_or("");
        self.path[d] = if self.scan.in_object() { index(KEYS, b'\n', name).map_or(UNKNOWN, |k| k as u8) } else { ITEM };
        let (digit, live) = (first.is_ascii_digit(), self.live.get_or_insert_default());
        let cap = match self.path[1..=d] {
            [TYPE] | [BLOCK, TYPE | ID_OF | NAME_OF] | [DELTA, STOP] | [DELTA, DETAILS, WHY] => {
                self.small.clear();
                C_SMALL
            }
            [BLOCK] => return live.sealed = false,
            // 头几个字可以就在开头那一次里。
            [BLOCK | DELTA, TEXT_OF] => C_TEXT,
            [BLOCK | DELTA, THINKING] => C_THOUGHT,
            [BLOCK | DELTA, SIGNATURE] if !live.sealed => C_SEAL,
            [BLOCK, DATA] => C_SEAL,
            [DELTA, PARTIAL] => C_ARGS,
            [INDEX] if digit => return self.number(6),
            [USAGE, k @ IN_TOKENS..=WRITE] | [MESSAGE, USAGE, k @ IN_TOKENS..=WRITE] if digit => return self.number([0, 1, 2, 5][(k - IN_TOKENS) as usize]),
            [ERROR] => return self.error(),
            _ => return,
        };
        if first == b'"' {
            self.begin(cap);
        }
    }

    /// 同 chat 的 [`Sse::end`]。
    #[cold]
    #[inline(never)]
    pub(super) fn end_message(&mut self, reply: &mut Reply, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        let d = self.scan.depth() as usize;
        if d == 0 {
            self.happened(reply, tmp, out);
            return self.at = SKIP;
        }
        if d >= self.path.len() {
            return;
        }
        // 收满了的可能停在半个字上，拒答的说明有这么长：切掉那半个。
        let small = core::str::from_utf8(&self.small[..json::whole(&self.small)]).unwrap_or("");
        let live = self.live.get_or_insert_default();
        match self.path[1..=d] {
            [TYPE] => live.event = index(EVENTS, b'\n', small).map_or(0, |i| i as u8 + 1),
            [BLOCK, TYPE] => live.kind = index(KINDS, b'\n', small).map_or(0, |i| i as u8 + 1),
            [BLOCK, ID_OF] => json::unescape(small, &mut self.stray.given),
            [BLOCK, NAME_OF] => json::unescape(small, &mut self.stray.name),
            [BLOCK | DELTA, k @ (SIGNATURE | DATA)] if reply.half == 1 => {
                let n = live.units[THOUGHT].n - core::mem::replace(&mut live.mark[THOUGHT], live.units[THOUGHT].n);
                let raw = core::mem::take(&mut live.raw);
                (live.sealed, reply.half) = (true, 0);
                (self.from, reply.from) = (MARKED, MARKED);
                let mut s = String::from("\"");
                if k == SIGNATURE {
                    s.push_str(",\"reasoning\":");
                    fmt::num(n as u64, &mut s);
                    s.push_str(",\"raw\":");
                    fmt::num(raw as u64, &mut s);
                }
                s.push('}');
                out(reply, Piece::Kept(&s));
            }
            // 为什么拒答，给人看的（没有的是 `null`）。
            [DELTA, DETAILS, WHY] => json::unescape(small, &mut reply.said),
            // 没见过的说法当说完。
            [DELTA, STOP] if !small.is_empty() => {
                reply.finished = true;
                match small {
                    "max_tokens" => reply.full = true,
                    "refusal" => reply.fault = (POLICY, 400),
                    "model_context_window_exceeded" => reply.fault = ("stop_reason: model_context_window_exceeded", 400),
                    _ => {}
                }
                self.told(reply, tmp, out);
            }
            // 开头报一次，末尾又报一次，那时常常只有输出：各记各的，后报的盖过先报的。没有命中、命中、写进缓存的三样加起来才是输入。
            [USAGE] | [MESSAGE, USAGE] if self.have & 1 == 1 => {
                self.used(reply);
                reply.input += reply.cache_read + reply.cache_write;
            }
            // 说请求写得不对的，再发也一样。
            [ERROR] if reply.code == 0 && fmt::find(reply.said.as_bytes(), b"invalid_request_error").is_some() => reply.code = 400,
            _ => {}
        }
    }

    /// 一个事件走完了：这时才一定知道开头的那一块是哪一种（有的把 `type` 排在后面）。
    #[cold]
    #[inline(never)]
    fn happened(&mut self, reply: &mut Reply, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        let (kind, event) = (self.live().kind, self.live().event);
        if kind == CALL {
            self.told(reply, tmp, out);
            let n = reply.calls.len();
            self.call(reply, tmp, out);
            if reply.calls.len() > n {
                self.note("{\"call\":", n as u64, reply, out);
            }
        } else if kind > 0 {
            // 想完了才给字的，这里就说一声开始想了。
            out(reply, Piece::Thought { raw: "", text: "" });
        } else if !self.stray.args.is_empty() && reply.calls.iter().any(|c| c.tag == self.stray.tag) {
            self.call(reply, tmp, out);
        }
        match event {
            OVER => self.over(reply, tmp, out),
            CLOSED => self.told(reply, tmp, out),
            _ => {}
        }
    }

    /// 签名、被遮住的思考的一段：头一次来的先写开头。
    #[cold]
    #[inline(never)]
    pub(super) fn sign(&mut self, raw: &str, reply: &mut Reply, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        if reply.half != 1 {
            self.loose(C_THOUGHT, reply, tmp, out);
            let data = self.path[2] == DATA;
            if reply.half == MUSING && !data {
                out(reply, Piece::Kept("\",\"signature\":\""));
            } else {
                self.told(reply, tmp, out);
                self.more(if data { "{\"redacted\":\"" } else { "{\"signature\":\"" }, reply, out);
            }
            reply.half = 1;
        }
        out(reply, Piece::Kept(raw));
    }

    /// 思考的一段。回答开始以后才来的，日志里思考那一格已经收口了，写在 `kept` 的这一项里。
    #[cold]
    #[inline(never)]
    pub(super) fn mused(&mut self, raw: &str, reply: &mut Reply, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        if !self.ink.any && !self.live().spoke {
            self.grew(THOUGHT, raw);
        } else if self.api == Api::Anthropic && !raw.is_empty() {
            if reply.half != MUSING {
                self.told(reply, tmp, out);
                self.more("{\"thinking\":\"", reply, out);
                reply.half = MUSING;
            }
            out(reply, Piece::Kept(raw));
        }
    }

    /// 到这里为止新来的字，在 `kept` 里记一项；后面再来的字是另一块。全是空白的一块不进日志。
    #[cold]
    #[inline(never)]
    fn told(&mut self, reply: &mut Reply, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        self.loose(C_TEXT, reply, tmp, out);
        let mut blank = Units::default();
        blank.feed(core::mem::take(&mut self.lead).as_bytes());
        let ink = core::mem::take(&mut self.ink).any;
        let live = self.live();
        live.spoke |= ink;
        live.units[0].n -= blank.n;
        let n = live.units[0].n - core::mem::replace(&mut live.mark[0], live.units[0].n);
        for (n, some) in [(n, n > 0), (0, blank.n > 0)] {
            if some {
                self.note("{\"text\":", n as u64, reply, out);
            }
        }
    }

    /// `kept` 里只有一个数的一项。
    #[cold]
    #[inline(never)]
    fn note(&mut self, key: &str, n: u64, reply: &mut Reply, out: &mut dyn FnMut(&Reply, Piece)) {
        let mut s = String::from(key);
        fmt::num(n, &mut s);
        s.push('}');
        self.more(&s, reply, out);
    }

    /// `kept` 里又起一项：前一项是没有等到签名的思考的，先收住。
    #[cold]
    #[inline(never)]
    fn more(&mut self, new: &str, reply: &mut Reply, out: &mut dyn FnMut(&Reply, Piece)) {
        let any = core::mem::replace(&mut self.live().any, true);
        let musing = core::mem::take(&mut reply.half) == MUSING;
        out(reply, Piece::Kept(if musing { "\"}," } else { &","[!any as usize..] }));
        out(reply, Piece::Kept(new));
    }
}

#[cfg(test)]
#[path = "anthropic_tests.rs"]
mod tests;
