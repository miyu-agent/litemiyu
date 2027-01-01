//! 收：SSE 的正文一块一块喂进来（[`Sse`]），变成对一次回答（[`Reply`]）的操作和要报出去的片段（[`Piece`]）。三种接口共用；
//! 哪个键放到哪，是各自的 `value`、`end`。

use crate::base::split::lean;
use crate::base::fmt;
use crate::base::json::{self, Tok};
use crate::core::log;
use crate::net::http;

use super::responses::Live;
use super::Api;

#[derive(Default)]
pub struct Call {
    /// 编号：名字到了、报出 `ToolCall` 时才定下（[`number`]），在那以前是空的。
    pub id: String,
    pub name: String,
    /// 参数：模型流过来的 JSON 字符串内容，原样接起来（仍带转义）。
    pub args: Vec<u8>,
    /// 对方给的下标、编号：只拿来认后面的续段是谁的（[`Sse::whose`]）。
    pub(super) tag: Option<u64>,
    pub(super) given: String,
    /// 参数不是一个 JSON 对象（[`Call::settle`] 判的）。
    pub bad: bool,
    /// 参数解掉转义以后是不是一个 JSON 对象，到一段看一段：不为了判这个把它整个解出来另放一份。
    pub(super) scan: json::Scan,
    shape: u8,
    /// 有一段原文写得不合法（[`json::Scan::flaw`]），收齐了重新写一遍。
    flaw: bool,
}

/// [`Call`] 的 `shape`：参数里还什么都没有（只有空白）、是一个对象、是别的（或者已经不合法了）。
const BLANK: u8 = 0;
const OBJECT: u8 = 1;
const OTHER: u8 = 2;

impl Call {
    /// 参数又来了一段（解掉转义的）。
    pub(super) fn watch(&mut self, mut b: &[u8]) {
        loop {
            let (n, tok) = self.scan.next(b);
            match tok {
                Tok::More => return,
                Tok::Bad => return self.shape = OTHER,
                Tok::Value if self.scan.depth() == 0 => self.shape = if b[n] == b'{' { OBJECT } else { OTHER },
                _ => {}
            }
            b = &b[n..];
        }
    }

    /// 参数收齐了：不是一个 JSON 对象的记下来；它和空白的参数在日志里都记成 `{}`。
    pub fn settle(&mut self) {
        self.bad = self.shape != BLANK && !(self.shape == OBJECT && self.scan.end() && !self.scan.odd);
        if self.bad || self.shape == BLANK {
            self.args.clear();
            self.args.extend_from_slice(b"{}");
        } else if self.flaw {
            (#[cold] || self.args = json::mend(core::str::from_utf8(&self.args).unwrap_or("")).into())();
        }
    }
}

/// 状态是 200 而回来的不是一条流，后面是对方的原话。
pub const NOT_A_STREAM: &str = "the reply was not a stream: ";
/// 回答没有说完就结束了。
pub const CUT_SHORT: &str = "the reply ended before it was finished";
/// 对方照自己的规定停下的（[`Reply::fault`]）。
pub const POLICY: &str = "the reply was stopped by the provider's content policy";

#[derive(Default)]
pub struct Reply {
    pub calls: Vec<Call>,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub usage_known: bool,
    /// 收到了 `finish_reason` 或 `[DONE]`。
    pub finished: bool,
    /// 写到了输出上限。
    pub full: bool,
    /// 对方说的停的原因是出了错：给人看的话，和它相当于哪个状态码（400 是再来也没用）。
    pub fault: (&'static str, u16),
    /// 收到了 `[DONE]`，或者流里报了错：后面的不看了。
    pub done: bool,
    /// 流里有一段读不懂（`error` 里说的就是它）。
    pub broken: bool,
    /// 思考是从哪一格来的（[`super::chat::KEPT`] 的下标），或者 [`super::responses::MARKED`]。
    pub from: u8,
    /// `kept` 里最后一项写到了哪：写完了、密文写了一半、只差收口的括号、思考写了一半。照它挑 [`super::responses::kept_end`]。
    pub half: u8,
    /// 对方明说思考是摘要：里面单独一行的加粗是标题，原样的思考里那样写的只是加粗。照头一段算。
    pub summary: bool,
    /// 流里报的错，它带的数字 `code`（没有的是 0）、分是哪一种错用的（见 [`http::reason`]）。
    pub error: String,
    pub code: u16,
    pub said: String,
}

/// 编号最长这么多字节：有的接口不收更长的。
const ID_MAX: usize = 64;

/// 定下第 `k` 个调用的编号：用对方给的；空的、太长的、和别的调用一样的换成 `call_<日志第几行>_<第几个>`，不然对方会拒掉以后的
/// 每一次请求。
#[inline(never)] // 抄进 `Sse::call` 里反而大一点
fn number(calls: &mut [Call], k: usize, line: u32) {
    let (mut id, mut n) = (calls[k].given.clone(), k as u64);
    while id.is_empty() || id.len() > ID_MAX || calls.iter().any(|c| c.id == id) {
        n += 1;
        id.clear();
        id.push_str("call_");
        fmt::num(line as u64, &mut id);
        id.push('_');
        fmt::num(n, &mut id);
    }
    calls[k].id = id;
}

pub enum Piece<'a> {
    /// 回答的一段：`raw` 是流过来的 JSON 字符串内容（仍带转义，写日志直接用；对方写得不合法的已经改好了），`text` 是解掉转义的。
    Text { raw: &'a str, text: &'a str },
    Thought { raw: &'a str, text: &'a str },
    /// 第 `index` 个调用的参数又来了一段（解掉转义的）；`first` 是头一次见到这个调用。
    Call { index: usize, first: bool, delta: &'a str },
    /// 要原样记进日志 `kept` 那一格的一段，不给人看。
    Kept(&'a str),
    /// 后面的思考是摘要，见 [`Reply::summary`]。
    Summary,
}

/// 数组里的一项；不认识的键。
pub(super) const ITEM: u8 = 254;
pub(super) const UNKNOWN: u8 = 255;

/// [`Sse`] 在一行里走到了哪：0 到 4 是在对 `data:` 的第几个字节，然后是它后面的空格、JSON、别的字（`[DONE]`）、
/// 这一行剩下的不看；上一行的 JSON 没写完就换行了（后面再有东西才算坏了，没有的是断在这里）。
const SPACE: u8 = 5;
const JSON: u8 = 6;
const WORD: u8 = 7;
pub(super) const SKIP: u8 = 8;
const TORN: u8 = 9;

/// [`Sse`] 正在收的值：回答、思考、调用参数（字符串，到一截交一截）；一个数；攒在 `small` 里的短东西（调用的
/// 编号、名字，流里报的错）。
pub(super) const C_TEXT: u8 = 1;
pub(super) const C_THOUGHT: u8 = 2;
pub(super) const C_ARGS: u8 = 3;
const C_NUM: u8 = 4;
pub(super) const C_SMALL: u8 = 5;
const C_ERROR: u8 = 6;
/// 思考的密文：到一截记一截（[`Piece::Kept`]）。
pub(super) const C_SEAL: u8 = 7;

/// `small` 里至多攒这么多。
const SMALL: usize = 2048;

/// 一次回答的 SSE 正文，一块一块喂（[`Sse::feed`]），块怎么切都行：行、`data:` 前缀、JSON 都不用整个在内存里。
/// 回答、思考到一截交一截；调用的参数到一截接一截。一行多长，这里留着的都只有几个固定的小缓冲。
///
/// 只有一处要等：调用项。它的下标、编号、名字可以排在参数后面（有的中转站照字母序出键），不走完认不出是哪个调用的，所以先
/// 放在 `stray` 里，这一项走完了再并进调用、报出去；头一次并的时候参数的原文直接换过去，不另拷一份。
#[derive(Default)]
pub struct Sse {
    pub api: Api,
    /// chat 用不到的几样。
    pub(super) live: Option<Box<Live>>,
    /// 这条回答会写在日志的第几行。
    line: u32,
    pub(super) at: u8,
    pub(super) scan: json::Scan,
    /// 正在走的值的路径：第几层是哪个键（[`KEYS`] 的下标）。
    pub(super) path: [u8; 8],
    pub(super) cap: u8,
    /// `cap` 的值刚开头（字符串的前引号还没过）。
    fresh: bool,
    /// 上一截留下的半个转义、半个字。
    carry: [u8; 12],
    clen: u8,
    /// 不是 JSON 的 `data:`（只认 `[DONE]`）：头几个字节和总长。
    word: [u8; 8],
    wlen: u8,
    /// 正在读的数：值、是不是一串纯数字、读完放到哪。
    num: u64,
    plain: bool,
    slot: u8,
    /// 用量的几个数（[`IN_TOKENS`] 起的几个键，`details` 里的两个排在后面）和哪几个有。
    pub(super) usage: [u64; 6],
    pub(super) have: u8,
    /// 这一行里已经从 choice 里取过用量：两处都有时取它（Moonshot）。
    pub(super) chose: bool,
    /// 这一行以前的用量、有没有用量、说完了没有：这一行后面要是报了错就退回去，报错的那一行只认错误。
    was: ([u64; 4], bool, bool),
    /// 这一行的 delta 里已经收过一个思考（几种叫法只认头一个不空的字符串）；正在收的是哪一种（[`KEPT`] 的下标）。
    pub(super) thought: bool,
    pub(super) from: u8,
    /// `choices` 走到第几项（从 1 数）。
    pub(super) choice: u16,
    /// 正在走的调用项。
    pub(super) stray: Call,
    pub(super) small: Vec<u8>,
    /// 说不清的时候从里面找原因（见 [`Sse::last_words`]），至多 [`SMALL`] 个字节：还看不出是一条流（没来过 `data:`、注释）的，收到的
    /// 都在；看得出的，是最近一段。
    pub(super) raw: Vec<u8>,
    stream: bool,
    /// 回答、思考末尾扣着的前一半代理（原文；没有的是 0）：供应商会把一个表情拆在两个事件里送。
    half: [[u8; 6]; 2],
    /// 回答里有没有不是空白的字；还没有的时候，收到的空白扣在 `lead` 里（原文，至多 [`SMALL`] 字节，再多的不要），有了字才跟着交：
    /// 后面又来的思考仍排在回答的前面，几 MB 的空白也不留着。说完了都没有字的，由调用方记进日志。
    pub(super) ink: log::Ink,
    pub lead: String,
}

impl Sse {
    pub fn new(api: Api, line: u32) -> Sse {
        Sse { api, line, ..Sse::default() }
    }

    /// 喂一块正文。`tmp` 是借来放解转义结果的。
    pub fn feed(&mut self, reply: &mut Reply, mut data: &[u8], tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        // 报了错就到此为止：那一行剩下的、后面的行都不看。
        while !data.is_empty() && reply.error.is_empty() {
            if self.at == TORN {
                return self.broke(reply, tmp, out);
            }
            let nl = data.iter().position(|&c| c == b'\n');
            let (line, mut part) = (&data[..nl.map_or(data.len(), |n| n + 1)], &data[..nl.unwrap_or(data.len())]);
            // 注释也只有流里才有。一行断在中间、后一截正好以 `:` 开头的不是。
            self.stream |= self.at == 0 && line[0] == b':';
            while self.at < JSON && !part.is_empty() {
                let c = part[0];
                self.at = match self.at {
                    SPACE if c == b'{' => {
                        self.raw.clear();
                        JSON
                    }
                    SPACE if c != b' ' => WORD,
                    // 流的开头可以有个 BOM，不算。
                    at if at < SPACE && c != b"data:"[at as usize] && (at > 0 || !matches!(c, 0xEF | 0xBB | 0xBF)) => SKIP,
                    at => {
                        part = &part[1..];
                        at + (at < SPACE && c.is_ascii()) as u8
                    }
                };
            }
            self.stream |= matches!(self.at, SPACE | JSON | WORD);
            let kept = if self.at == JSON { part } else if self.stream { b"" } else { line };
            fmt::keep(&mut self.raw, kept, SMALL);
            match self.at {
                JSON => self.json(reply, part, tmp, out),
                WORD => {
                    let at = (self.wlen as usize).min(self.word.len());
                    let n = part.len().min(self.word.len() - at);
                    self.word[at..at + n].copy_from_slice(&part[..n]);
                    self.wlen = self.wlen.saturating_add(part.len().min(255) as u8);
                }
                _ => {}
            }
            let Some(nl) = nl.filter(|_| reply.error.is_empty()) else { return };
            // 一行完了。
            if self.at == WORD && self.wlen <= 8 && self.word[..self.wlen as usize].trim_ascii_end() == b"[DONE]" {
                reply.finished = true;
                self.over(reply, tmp, out);
            }
            // 说完了以后才坏的不要紧，这一行里说完的也是。
            let torn = self.at == JSON && !reply.finished;
            (self.at, self.scan, self.cap, self.clen, self.wlen, self.chose, self.thought) = (TORN * torn as u8, json::Scan::default(), 0, 0, 0, false, false);
            self.was = ([reply.input, reply.output, reply.cache_read, reply.cache_write], reply.usage_known, reply.finished);
            data = &data[nl + 1..];
        }
    }

    /// 一行 JSON 的一截。
    fn json(&mut self, reply: &mut Reply, mut b: &[u8], tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        while self.at == JSON {
            let (n, tok) = self.scan.next(b);
            if self.cap != 0 {
                self.take(reply, &b[..n], tok == Tok::End, tmp, out);
            }
            b = &b[n..];
            match tok {
                Tok::More => return,
                Tok::Bad => self.broke(reply, tmp, out),
                Tok::Value => match self.api {
                    Api::Chat => self.value(b[0]),
                    Api::Responses => self.begin_response(b[0]),
                    Api::Anthropic => self.begin_message(b[0]),
                },
                Tok::End => match self.api {
                    Api::Chat => self.end(reply, tmp, out),
                    Api::Responses => self.end_response(reply, tmp, out),
                    Api::Anthropic => self.end_message(reply, tmp, out),
                },
            }
        }
    }

    pub(super) fn begin(&mut self, cap: u8) {
        (self.cap, self.fresh, self.clen) = (cap, true, 0);
    }

    pub(super) fn number(&mut self, slot: u8) {
        (self.num, self.plain, self.slot) = (0, true, slot);
        self.begin(C_NUM);
    }

    /// 走到了流里报的错。
    #[cold]
    pub(super) fn error(&mut self) {
        self.small.clear();
        self.slot = self.scan.depth();
        self.begin(C_ERROR);
    }

    /// 走完了用量的那一格：收到的几个数记下来。
    pub(super) fn used(&mut self, reply: &mut Reply) {
        let u = |slot: usize| (self.have >> slot & 1 == 1).then_some(self.usage[slot]);
        (reply.input, reply.usage_known, reply.output) = (self.usage[0], true, u(1).unwrap_or(0));
        reply.cache_read = u(2).or(u(3)).or(u(4)).unwrap_or(0);
        reply.cache_write = u(5).unwrap_or(0);
    }

    /// 正在收的值又走了一截（`used`）；`last` 是它走完了。
    fn take(&mut self, reply: &mut Reply, mut used: &[u8], last: bool, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        match self.cap {
            C_NUM => {
                for &c in used.iter().filter(|&&c| c != b'"') {
                    let next = self.num.checked_mul(10).and_then(|n| n.checked_add((c as u64).wrapping_sub(b'0' as u64)));
                    (self.num, self.plain) = (next.unwrap_or(0), self.plain && c.is_ascii_digit() && next.is_some());
                }
                if !last {
                    return;
                }
                match self.slot {
                    6 => self.stray.tag = self.plain.then_some(self.num),
                    slot if self.plain && slot < 6 => {
                        self.usage[slot as usize] = self.num;
                        self.have |= 1 << slot;
                    }
                    _ => {}
                }
            }
            C_ERROR => {
                fmt::keep(&mut self.small, used, SMALL);
                // 错误这个值自己走完了（它里面的值走完时层数更深）。
                if !(last && self.scan.depth() == self.slot) {
                    return;
                }
                if !nothing(&self.small) {
                    reply.code = http::reason(b"{\"error\":", &self.small, &mut reply.error, &mut reply.said).0;
                    self.fail(reply, tmp, out);
                }
            }
            _ => {
                // 字符串：两头的引号不要。
                if self.fresh && !used.is_empty() {
                    (used, self.fresh) = (&used[1..], false);
                }
                if last {
                    used = &used[..used.len() - 1];
                }
                // 上一截留下的半个转义、半个字：接上几个字节，收全了多少先交多少。没收全的至多 11 个字节，格子放得下。
                while self.clen > 0 && !used.is_empty() {
                    self.carry[self.clen as usize] = used[0];
                    self.clen += 1;
                    used = &used[1..];
                    let (held, len) = (self.carry, self.clen as usize);
                    let n = json::whole(&held[..len]);
                    if n > 0 {
                        self.carry.copy_within(n..len, 0);
                        self.clen -= n as u8;
                        self.piece(reply, &held[..n], tmp, out);
                    }
                }
                let n = if last { used.len() } else { json::whole(used) };
                if n > 0 {
                    self.piece(reply, &used[..n], tmp, out);
                }
                if self.clen == 0 {
                    let rest = &used[n..];
                    self.carry[..rest.len()].copy_from_slice(rest);
                    self.clen = rest.len() as u8;
                }
                // 字符串完了还留着的（落单的半个转义）：照原样交。
                if last && self.clen > 0 {
                    let (held, n) = (self.carry, self.clen as usize);
                    self.clen = 0;
                    self.piece(reply, &held[..n], tmp, out);
                }
            }
        }
        if last {
            self.cap = 0;
        }
    }

    /// 正在收的字符串的一截（还带着转义，不切在转义、字的中间）。
    pub(super) fn piece(&mut self, reply: &mut Reply, raw: &[u8], tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        // 前面一截已经坏了，剩下的不要。
        if self.at != JSON {
            return;
        }
        let Ok(raw) = core::str::from_utf8(raw) else { return self.broke(reply, tmp, out) };
        if self.cap == C_THOUGHT {
            (self.thought, reply.from) = (true, self.from);
        }
        self.put(self.cap, reply, raw, tmp, out);
    }

    /// `cap` 的一截原文放到它该去的地方。
    fn put(&mut self, cap: u8, reply: &mut Reply, raw: &str, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        let fixed;
        // 参数收齐了再改（[`Call::settle`]）：一个字可以拆在两段里，中间又夹着别的调用。
        let raw = if cap != C_ARGS && (self.scan.flaw || self.half[(cap == C_THOUGHT) as usize][0] != 0) {
            fixed = self.mend(cap, raw);
            &fixed
        } else {
            raw
        };
        match cap {
            C_SMALL => fmt::keep(&mut self.small, raw.as_bytes(), SMALL),
            C_ARGS => self.stray.args.extend_from_slice(raw.as_bytes()),
            C_SEAL if self.api == Api::Anthropic => self.sign(raw, reply, tmp, out),
            C_SEAL => self.seal(raw, reply, out),
            C_TEXT => {
                let mut ink = self.ink;
                ink.feed(raw.as_bytes());
                if ink.any {
                    // 日志里思考那一格到这里收口了：扣着的半个先交，再记下回答开始了，它才算进思考的长度。换成调用的不算：调用前后的回答在
                    // 日志里是接着的。
                    self.loose(C_THOUGHT, reply, tmp, out);
                }
                self.ink = ink;
                if !self.ink.any && self.lead.len() + raw.len() > SMALL {
                    return;
                }
                if self.api != Api::Chat {
                    self.grew(0, raw);
                }
                if !self.ink.any {
                    return self.lead.push_str(raw);
                }
                let lead = core::mem::take(&mut self.lead);
                give(cap, reply, &lead, tmp, out);
                give(cap, reply, raw, tmp, out);
            }
            _ => {
                // 回答开始以后才到的思考不进日志的那一格。
                if self.api != Api::Chat {
                    self.mused(raw, reply, tmp, out);
                }
                give(cap, reply, raw, tmp, out);
            }
        }
    }

    /// 这一截写得不合法，或者前面还扣着半个：重新写一遍（[`json::mend`]）。回答、思考末尾落单的前一半代理扣下，后一半可能在下一个
    /// 事件里。
    #[lean]
    fn mend(&mut self, cap: u8, mut raw: &str) -> String {
        let mut all = String::new();
        if matches!(cap, C_TEXT | C_THOUGHT) {
            let half = &mut self.half[(cap == C_THOUGHT) as usize];
            if half[0] != 0 {
                all.push_str(core::str::from_utf8(half).unwrap_or(""));
            }
            let later;
            (raw, later) = raw.split_at(raw.len() - 6 * json::half(raw.as_bytes()) as usize);
            *half = later.as_bytes().try_into().unwrap_or_default();
        }
        all.push_str(raw);
        json::mend(&all)
    }

    /// 这一行读不懂（JSON 坏了，或者不是 UTF-8）：缺了一截的回答不能当完整的用，到这里为止，重来。说完了以后才坏的不要紧。
    #[lean]
    fn broke(&mut self, reply: &mut Reply, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        self.at = SKIP;
        if !self.was.2 {
            reply.broken = true;
            reply.error.push_str("part of the reply was not valid JSON");
            self.fail(reply, tmp, out);
        }
    }

    /// 报了错：这一行别的都不算，后面的也不看了。
    pub(super) fn fail(&mut self, reply: &mut Reply, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        ([reply.input, reply.output, reply.cache_read, reply.cache_write], reply.usage_known, reply.finished) = self.was;
        self.at = SKIP;
        self.over(reply, tmp, out);
    }

    /// 流完了，对方没有照规矩收尾：它多半说了为什么，只是没写在该写的地方。找到了就当流里报了错。
    #[lean]
    pub fn last_words(&mut self, reply: &mut Reply) {
        let (mut why, mut said) = (String::new(), String::new());
        let (code, found) = http::reason(b"", &self.raw, &mut why, &mut said);
        // 平常的一段（有的每段都带着 `"code":200,"message":"Success"`），或者一整份回答：说的不是哪里错了。不是流而 `choices` 空着的，是报错。
        let key = self.api.whole();
        let full = |i| self.stream || self.raw[i + key.len()..].iter().filter(|c| !c.is_ascii_whitespace()).take(3).eq(b":[{");
        let plain = code < 400 && fmt::find(&self.raw, key).is_some_and(full);
        if self.raw.trim_ascii().is_empty() || self.stream && (!found || plain) {
            return;
        }
        if !self.stream {
            reply.error.push_str(if plain { "the provider sent the whole reply at once instead of a stream: " } else if why.is_empty() { "the reply was not a stream" } else { NOT_A_STREAM });
        }
        reply.error.push_str(&why);
        // 整份给的，再来还是整份，每次都照整条收费。
        (reply.code, reply.said) = (if plain { 400 } else { code }, said);
    }

    /// 后面不会再有东西了。
    pub(super) fn over(&mut self, reply: &mut Reply, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        reply.done = true;
        self.loose(C_THOUGHT, reply, tmp, out);
        self.loose(C_TEXT, reply, tmp, out);
    }

    /// 扣着的半个等不到后一半了：照落单的交。
    pub(super) fn loose(&mut self, cap: u8, reply: &mut Reply, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        if self.half[(cap == C_THOUGHT) as usize][0] != 0 {
            self.put(cap, reply, "", tmp, out);
        }
    }

    /// 走完一个调用项：并进它是的那个调用，报出去。
    pub(super) fn call(&mut self, reply: &mut Reply, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
        let Some(index) = self.whose(&reply.calls) else { return };
        if index == reply.calls.len() {
            reply.calls.push(Call { tag: self.stray.tag, ..Call::default() });
        }
        let call = &mut reply.calls[index];
        // 编号、名字只认头一个不空的。
        for (to, from) in [(&mut call.given, &self.stray.given), (&mut call.name, &self.stray.name)] {
            if to.is_empty() {
                to.push_str(from);
            }
        }
        call.flaw |= self.scan.flaw;
        // 名字到了才报。
        if call.id.is_empty() && !call.name.is_empty() {
            number(&mut reply.calls, index, self.line);
            out(reply, Piece::Call { index, first: true, delta: "" });
        }
        // 参数一截一截过一遍（判形状、报出去）；头一次来的，原文整个换给调用，不另拷。
        let mut args = core::mem::take(&mut self.stray.args);
        let mut at = 0;
        while at < args.len() {
            let block = &args[at..args.len().min(at + 4096)];
            let n = if at + block.len() == args.len() { block.len() } else { json::whole(block) };
            let Ok(raw) = core::str::from_utf8(&block[..n]) else { break };
            at += n;
            tmp.clear();
            json::unescape(raw, tmp);
            let call = &mut reply.calls[index];
            call.watch(tmp.as_bytes());
            if !call.id.is_empty() {
                out(reply, Piece::Call { index, first: false, delta: tmp });
            }
        }
        let call = &mut reply.calls[index];
        if call.args.is_empty() {
            core::mem::swap(&mut call.args, &mut args);
        } else {
            call.args.extend_from_slice(&args);
        }
        self.stray.args = args;
    }

    /// 手里这一项是第几个调用的；头一次见到的排在最后，不要的是 `None`。对方给的下标只当标签：有的从 1 起，有的跳号，有的几个调用都写
    /// 0，有的不写。先找编号也对得上的，再找最近一个标签一样的（没有标签的就是最近一个）；没带名字的总是它的续段。
    fn whose(&self, calls: &[Call]) -> Option<usize> {
        let Call { tag, given, name, args, .. } = &self.stray;
        let same = |c: &Call| tag.is_none() || c.tag == *tag;
        let known = || calls.iter().rposition(|c| same(c) && !given.is_empty() && c.given == *given);
        let new = Some(calls.len()).filter(|&n| n < u16::MAX as usize); // 几个调用在日志的索引里是 16 位的。
        let Some(k) = known().or_else(|| calls.iter().rposition(same)) else { return new };
        let c = &calls[k];
        // 从来没给过下标、编号的；编号换了的；参数已经写完整、换了名字或者又从头给一份的。写到一半换名字的还是它：有的续段把名字换一种写法。
        let bare = tag.is_none() && given.is_empty() && c.given.is_empty();
        let moved = |new: &str, old: &str| !new.is_empty() && !old.is_empty() && new != old;
        let whole = c.shape == OBJECT && c.scan.depth() == 0;
        let other = moved(given, &c.given) || whole && moved(name, &c.name);
        match whole && !bare && !other && *args == c.args {
            // 同一个又给了一遍：不要，不能跑两次。
            true => None,
            false if !name.is_empty() && (other || whole && (bare || args.first() == Some(&b'{'))) => new,
            false => Some(k),
        }
    }
}

/// 回答、思考的一截交出去。
fn give(cap: u8, reply: &Reply, raw: &str, tmp: &mut String, out: &mut dyn FnMut(&Reply, Piece)) {
    if raw.is_empty() {
        return;
    }
    tmp.clear();
    json::unescape(raw, tmp);
    out(reply, if cap == C_TEXT { Piece::Text { raw, text: tmp } } else { Piece::Thought { raw, text: tmp } });
}

/// `error` 的这个值（原文）是空的：`null`、`false`、`0`、`""`、`[]`、`{}`。有的网关每一段都带一个，不是出错。
fn nothing(v: &[u8]) -> bool {
    match v {
        [b'"', ..] => v.len() == 2,
        [b'{' | b'[', inner @ .., _] => inner.trim_ascii().is_empty(),
        [b't', ..] => false,
        _ => !v.iter().take_while(|c| !matches!(c, b'e' | b'E')).any(|c| matches!(c, b'1'..=b'9')),
    }
}

#[cfg(test)]
#[path = "sse_tests.rs"]
mod tests;
