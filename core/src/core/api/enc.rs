//! 发：日志的一行编成请求里的一条消息（[`Enc`]，一块一块走，不解码再编码）。一行里最外层的格子怎么找、怎么抄、怎么数，三种接口共用；
//! 回答那一行只有 chat 在这里走，别的接口排成几项，在 [`super::row`]。固定的字是各自的。

use crate::base::fmt;
use crate::base::json::{self, Tok};
use crate::base::opt::index;
use crate::base::sys;
use crate::core::log::{self, Measure, Meta};
use crate::core::prompt;
use crate::net::http::room;

use super::chat::{self, thought_key, thought_len, KEPT};
use super::row::Row;
use super::{anthropic, Api, How};

/// 索引项的 `flags`：人这一边的一块以换行结尾。
pub const NL: u8 = 1;
/// 索引项的 `flags`：工具结果带着图。
pub const HAS_IMG: u8 = log::PICTURE;
/// 索引项的 `flags`：这条回答的行里没有回答的字。
pub const NO_TEXT: u8 = 4;
/// 索引项的 `flags`：从这一位起的两位记着思考带不带得回去，chat 的是从哪一格来的（[`KEPT`] 的下标），别的见 [`super::row::OWN`]。
pub(super) const FROM: u8 = 32;
const _: () = assert!(log::KEPT == 2 * FROM);

pub const NEWLINE: &[u8] = b"\\n";

/// 一次最多往外接这么长的固定的字；[`Enc::encode`] 在 `out` 剩得比这少时就不往下走了。
pub const LIT: usize = 128;
const _: () = assert!(prompt::IMAGE_OMITTED_RAW.len() + NEWLINE.len() <= LIT && prompt::ATTACHMENTS_ONLY_RAW.len() <= LIT);

pub(super) const RUN: u8 = 0;
/// 回答开头的 `{"role":"assistant"` 还没出。
const OPEN: u8 = 1;
/// 工具结果收尾：占位的话和 `"}` 还没出。
const TAIL: u8 = 2;
pub(super) const DONE: u8 = 3;
pub(super) const BAD: u8 = 4;

/// 正在照抄一个值：整个原文、字符串引号里面的内容，或者（只数的时候）把它记到 `cap` 里。
const WHOLE: u8 = 1;
const INNER: u8 = 2;
const CAP: u8 = 3;
/// 整个原文，里面的字节换过，见 [`anthropic::tame`]。
const TAME: u8 = 4;
/// `slot` 的一个值：正在抄的是一个调用里的一样，不是最外层的。
const PART: u8 = 8;
/// 同上：后台命令的编号（`"j3"`），或者定时的（`"t1"`）。
const JOB: u8 = 9;
/// 同上：人贴的一张图的名字、路径。
const PIC: u8 = 10;

/// 日志的一行编成请求里的东西。这一行不整个读进内存：一块一块喂进来，走扫描器，要用的值原样抄出去。
///
/// - `user`：只出字符串的**内容**（环境事实接着原话），外壳由拼请求的一方写，因为人这一边相邻的几块要并成一条；
///   贴了图、模型看不了的，每张换成一句，接在原话后面。`enc` 是内容的字节数，`flags` 记是不是以换行结尾，`n` 的低 [`prompt::FACTS`] 位记环境事实里有哪几样（见 [`prompt::seen`]），再上面记带不带图（[`log::pasted`]）。
/// - `end`：没走完的回合换成一句固定的话，`n` 是 [`prompt::ENDINGS`] 里第几个加一；走完的什么都不出（`enc` 是 0）。
/// - `assistant`、`tool`：一条完整的消息；`n` 是调用的个数，`flags` 记工具结果带不带图。
/// - `described`（一张图写成的文字）：同 `user`，只出内容，见 [`Enc::sight`]。
///
/// 启动后台命令、动了定时的那条工具结果，`n` 是它的编号；它的回报、到点的那一句（`user`），编号在那几位的上面。不是自己写的那种编号、
/// 大得放不下的是 0。
///
/// `enc` 是 0 的行不进请求。
///
/// 两种用法走同一套规则，所以数出来的长度和写出来的一样：
/// - 数（[`Enc::meter`]，经 [`Measure`]）：写日志、建索引时把一行喂一遍，得到索引里记的几个数。数的时候不管键的先后。
/// - 写（[`Enc::write`]、[`Enc::encode`]）：拼请求时从 [`Enc::pos`] 起一块一块喂。
///
/// 一条回答里的回答、思考、调用照行里的先后出（键的先后对接口没有意思），所以整行只读一遍；行里没有回答时
/// 开头就补上 `"content":null`（索引里有记号 [`NO_TEXT`]）。有两处的先后是定死的：一个调用里编号、名字、参数，
/// 工具结果里编号、输出。行里的先后和它对不上时（只出在外面改写过的行里）就多走几遍：每一遍只出轮到的，走到行尾
/// 还有没出的就回到行首再走（调用没出完时排在它后面的回答、思考也等到下一遍）。
///
/// 重名的键认头一个；只有 `user` 行例外，它重名的 `context`、`text` 照先后全接起来。
///
/// 别的接口：一条回答归 [`Row`]，别的几种照走，只是工具结果固定的字不一样。
pub struct Enc {
    how: How,
    row: Option<Box<Row>>,
    scan: json::Scan,
    kind: u8,
    vision: bool,
    count: bool,
    st: u8,
    /// 下一块要从这一行的哪里喂。
    pos: u32,
    /// 数的时候顺手记的，见 `log::Meta` 的 `parts`。
    parts: Vec<(u32, u16)>,
    /// 出了多少字节。
    len: u32,
    /// 写一条回答：这一行里没有回答，开头补 `"content":null`；没有思考，开头补 [`chat::NO_THOUGHT`]。
    null: bool,
    bare: bool,
    /// 写一条回答：最外层的哪几样已经出完了（回答、思考、调用，各一位）。
    sent: u8,
    /// 工具结果的最外层轮到第几样（写的时候）；这一遍见过最外层的哪几样。
    top: u8,
    seen: u8,
    /// 正在走 `calls`；它（工具结果是 `images`）是个数组，正在里面；`"tool_calls":[` 出了、还没收口。
    calls: bool,
    list: bool,
    opened: bool,
    /// 出完了几个调用（`end` 借它放那句话的下标加一，`user` 借它放有哪几样事实，后台命令借它放编号，都照 `n` 的样子）；这一遍走到第几个；轮到它的第几样；它的哪几样见过。
    call: u16,
    j: u16,
    part: u8,
    cseen: u8,
    /// 正在抄的值：怎么抄、它在第几层、是哪一样、抄了多少。
    copy: u8,
    depth: u8,
    slot: u8,
    copied: u32,
    images: u32,
    /// 人的话、工具的输出：是不是空的、是不是以换行结尾。
    empty: bool,
    nl: bool,
    flags: u8,
    /// 写一条回答：回答、思考的值是字符串（各一位）；回答里有没有不是空白的字（见 `log::INKED`）。
    strs: u8,
    ink: log::Ink,
    /// 数的时候思考的值多长；写带图的一行时借它放哪几张写成了文字，见 [`Enc::told`]。
    thought: u32,
    /// `end` 的 `reason`、回答的 `kept`（原文），前面这么多。
    cap: [u8; 56],
    /// 数的时候留着的环境事实（带引号的原文），走完就放掉。
    facts: Vec<u8>,
}

impl Enc {
    fn new(kind: u8, vision: bool, count: bool, flags: u8) -> Enc {
        // 压缩那一行只有环境事实进请求，照人说的一句写。
        let kind = if kind == log::COMPACT { log::USER } else { kind };
        Enc {
            how: How::default(),
            row: None,
            scan: json::Scan::default(),
            kind,
            vision,
            count,
            st: if kind == log::ASSISTANT { OPEN } else { RUN },
            pos: 0,
            parts: Vec::new(),
            len: 0,
            null: !count && flags & NO_TEXT != 0,
            bare: false,
            sent: 0,
            top: 0,
            seen: 0,
            calls: false,
            list: false,
            opened: false,
            call: 0,
            j: 0,
            part: 0,
            cseen: 0,
            copy: 0,
            depth: 0,
            slot: 0,
            copied: 0,
            images: 0,
            empty: true,
            nl: false,
            flags,
            strs: 0,
            ink: log::Ink::default(),
            thought: 0,
            cap: [0; 56],
            facts: Vec::new(),
        }
    }

    /// 数长度用的；`vision` 是模型看不看得了图（工具结果带图时两种编法不一样长）。
    pub fn meter(vision: bool) -> Enc {
        Enc::new(log::OTHER, vision, true, 0)
    }

    /// 数长度，照 `how`：索引里记的都是看不了图时的。
    pub fn by(how: &How) -> Enc {
        Enc { how: how.clone(), ..Enc::meter(false) }
    }

    /// 写第 `i` 行用的；`always` 见 [`chat::always`]。
    pub fn write(log: &log::Log, i: usize, api: Api, vision: bool, always: bool) -> Enc {
        let e = &log.entries()[i];
        let (flags, bare, _) = if always { chat::always(e) } else { (e.flags, false, 0) };
        // 要写的不算数的行只有这一种。
        let kind = if e.kind == log::OTHER { log::SIGHT } else { e.kind };
        let mut enc = Enc { bare, ..Enc::new(kind, vision, false, flags) };
        if api != Api::Chat {
            (#[cold] || {
                enc.how.api = api;
                enc.row = (e.kind == log::ASSISTANT).then(|| Row::write(api, e.flags));
            })();
        }
        enc
    }

    /// 第 `i` 行（带图的工具结果、人的话），看得了图时有多长、是不是以换行结尾。
    #[cold]
    #[inline(never)]
    pub fn seen(log: &log::Log, i: usize, api: Api) -> Enc {
        Enc { count: true, flags: log.entries()[i].flags & !NL, ..Enc::write(log, i, api, true, false) }
    }

    /// 要写的这一行里，头 32 张图哪几张写成了文字（一张一位）：它们的那一句短一截，见 [`Enc::unseen`]。
    #[cold]
    pub fn told(&mut self, which: u32) {
        self.thought = which;
    }

    pub fn pos(&self) -> u32 {
        self.pos
    }

    pub fn len(&self) -> u32 {
        self.len
    }

    /// 走完了的一条工具结果，输出是空的。
    pub fn empty(&self) -> bool {
        self.empty
    }

    /// 这一行走完了（或者走不下去了）。
    pub fn done(&self) -> bool {
        self.st >= DONE
    }

    /// 不内联：二十来处各抄一遍，最小构建多 1 kB。
    #[inline(never)]
    fn lit(&mut self, out: &mut Vec<u8>, b: &[u8]) {
        self.len += b.len() as u32;
        if !self.count {
            out.extend_from_slice(b);
        }
    }

    fn begin(&mut self, how: u8, slot: u8) {
        (self.copy, self.depth, self.slot, self.copied) = (how, self.scan.depth(), slot, 0);
    }

    /// 回到行首再走一遍。
    fn rewind(&mut self) {
        (self.scan, self.pos, self.seen, self.images) = (json::Scan::default(), 0, 0, 0);
    }

    /// 喂这一行从 [`Enc::pos`] 起的一块；编出来的接到 `out` 后面，不超过它的容量。能走多远走多远：`out` 快满了、
    /// 这一块用完了、或者要换个地方读了就回去，调用方照新的 [`Enc::pos`] 接着喂。
    pub fn encode(&mut self, b: &[u8], out: &mut Vec<u8>) {
        if let Some(row) = &mut self.row {
            return (self.pos, self.len, self.st) = row.encode(b, out);
        }
        let mut i = 0;
        loop {
            let room = if self.count { usize::MAX } else { room(out) };
            if room <= LIT || self.st == BAD {
                return;
            }
            if self.st == OPEN {
                self.lit(out, chat::ASSISTANT_OPEN);
                if self.null {
                    self.lit(out, chat::CONTENT_NULL);
                }
                if self.bare {
                    self.lit(out, chat::NO_THOUGHT);
                }
                self.st = RUN;
            }
            if self.st == TAIL {
                if self.images > 0 {
                    self.omit(out);
                } else {
                    self.lit(out, b"\"}");
                    self.st = DONE;
                }
                continue;
            }
            let rest = &b[i..];
            let (n, tok) = self.scan.next(&rest[..rest.len().min(room - LIT)]);
            let at = self.pos;
            i += n;
            self.pos += n as u32;
            if self.copy != 0 {
                self.take(&rest[..n], tok, out);
            } else if self.st == RUN {
                match tok {
                    Tok::Value => self.value(rest[n], out),
                    Tok::End => self.end_of(out),
                    _ => {}
                }
            }
            match tok {
                Tok::Bad => self.st = BAD,
                Tok::More if n == 0 => return,
                // 换了地方：手里这一块不接着用了。
                _ if self.pos != at + n as u32 => return,
                _ => {}
            }
        }
    }

    /// 正在抄的值又走了一步。
    fn take(&mut self, used: &[u8], tok: Tok, out: &mut Vec<u8>) {
        let last = tok == Tok::End && self.scan.depth() == self.depth;
        if self.count && (self.kind, self.slot) == (log::USER, 1) {
            if self.facts.is_empty() {
                self.facts.reserve(sys::ALONE);
            }
            self.facts.extend_from_slice(used);
        }
        let mut part = used;
        if self.copy == INNER {
            // 两头的引号不要。
            if self.copied == 0 && !part.is_empty() {
                (part, self.copied) = (&part[1..], 1);
            }
            if last {
                part = &part[..part.len() - 1];
            }
        }
        if self.kind == log::ASSISTANT && self.slot < 2 && self.strs >> self.slot & 1 == 1 && !part.is_empty() {
            // 两头的引号不算。
            let inner = &part[(self.copied == 0) as usize..part.len() - last as usize];
            match self.slot {
                0 => self.ink.feed(inner),
                _ if !inner.is_empty() => self.flags |= log::THOUGHT,
                _ => {}
            }
        }
        if self.copy == TAME && !self.count {
            anthropic::tame(part, self.copied == 0, last, out);
            self.len += part.len() as u32;
        } else if self.copy == CAP {
            let at = (self.copied as usize).min(self.cap.len());
            let n = part.len().min(self.cap.len() - at);
            self.cap[at..at + n].copy_from_slice(&part[..n]);
        } else {
            self.lit(out, part);
        }
        self.copied += part.len() as u32;
        if !last {
            return;
        }
        self.copy = 0;
        let moved = !self.count;
        if !self.facts.is_empty() {
            let facts = json::into_string(core::mem::take(&mut self.facts)).unwrap_or_default();
            prompt::seen(&facts, &mut |i, _| self.call |= 1 << (i % prompt::FACTS));
        }
        match (self.kind, self.slot) {
            (_, JOB) => {
                let n = self.cap.strip_prefix(b"\"j").or(self.cap.strip_prefix(b"\"t")).and_then(|c| core::str::from_utf8(&c[..c.iter().position(|&b| b == b'"')?]).ok());
                let one = if self.kind == log::USER { 1 << prompt::FACTS } else { 1 };
                self.call |= n.and_then(fmt::parse_u64).and_then(|n| n.checked_mul(one)?.try_into().ok()).unwrap_or(0);
            }
            (log::USER, _) | (log::TOOL, 1) => {
                // 引号算了一个进去。
                if self.copied > 1 {
                    (self.empty, self.nl) = (false, self.scan.ended_nl());
                }
                self.top = if moved { 2 } else { 0 };
            }
            // 成没成功、是不是命令：界面写概要用。
            (log::TOOL, 2) if self.cap[..5] != *b"true\0" => self.flags |= log::FAILED,
            (log::TOOL, 3) if self.cap[..7] == *b"\"shell\"" => self.flags |= log::COMMAND,
            (log::ASSISTANT, 1) if self.count => {
                self.thought = self.copied;
                // 排在一行最前面的思考：记下它末尾的那个引号在哪。
                if self.pos - self.copied + 1 == log::THOUGHT_AT {
                    log::note(&mut self.parts, self.pos - 1, 0);
                }
            }
            (log::ASSISTANT, 3) => {
                let kept = &self.cap[..(self.copied as usize).min(self.cap.len())];
                self.flags |= FROM * KEPT.iter().position(|k| k.as_bytes() == kept).unwrap_or(2) as u8;
            }
            (log::ASSISTANT, PART) if moved => self.part += 1,
            (log::TOOL, 0) if moved => self.top = 1,
            (log::SIGHT, _) => self.sighted(out),
            _ => {}
        }
    }

    /// 走到了一个值的开头；`first` 是它的头一个字节。
    fn value(&mut self, first: u8, out: &mut Vec<u8>) {
        let (depth, key) = (self.scan.depth(), self.scan.key());
        // 数组里的一项：调用的那一项要开个头，图只数个数。
        if depth == 2 && self.list {
            if self.kind == log::USER {
                self.pasted(0, out);
            } else if self.kind == log::TOOL {
                self.images += 1;
            } else {
                (self.j, self.cseen) = (self.j + 1, 0);
                if self.count {
                    log::note(&mut self.parts, self.pos, self.j);
                }
            }
            return;
        }
        if !self.scan.in_object() {
            return;
        }
        if depth == 3 && self.list && self.kind == log::ASSISTANT {
            let Some(p) = [&b"id"[..], b"name", b"args"].iter().position(|k| *k == key) else { return };
            let live = self.count || (self.j == self.call + 1 && p as u8 == self.part);
            if self.cseen >> p & 1 == 0 && live {
                self.part_open(p as u8, out);
                self.begin(WHOLE, PART);
            }
            self.cseen |= 1 << p;
            return;
        }
        if depth != 1 {
            if depth == 3 && self.list && self.kind == log::USER && first == b'"' {
                self.pasted(1, out);
            }
            return;
        }
        let s: u8 = match self.kind {
            log::USER if first == b'"' && (key == b"context" || key == b"text") => return self.begin(INNER, (key == b"context") as u8),
            log::USER if key == b"reason" && self.flags & log::JOB == 0 => return self.flags |= log::GONE,
            log::USER if key == b"shell" => return self.flags |= log::SHELL,
            log::USER if key == b"cut" => return self.flags |= log::CUT,
            // 开循环的那一句是人说的，不论 `woke` 写在它的前面还是后面。
            log::USER if key == b"typed" && self.flags & log::WOKE != 0 => return self.flags ^= log::WOKE | log::TYPED | log::LOOP,
            log::USER if key == b"typed" => return self.flags |= log::TYPED,
            log::USER if key == b"from" || key == b"peer" => return self.flags |= log::PEER,
            log::USER if key == b"agent" => return self.flags |= log::GONE,
            log::USER | log::TOOL if key == b"job" || key == b"woke" => {
                self.flags |= match (key == b"job", self.kind) {
                    (true, log::USER) => log::WOKE | log::JOB,
                    (true, _) => log::JOB,
                    (_, log::USER) if self.flags & log::TYPED != 0 => log::LOOP,
                    (_, log::USER) => log::WOKE,
                    _ => log::TIMED,
                };
                if self.count {
                    self.cap = [0; 56];
                    self.begin(CAP, JOB);
                }
                return;
            }
            log::TOOL if key == b"cancelled" && first == b't' => return self.flags |= log::CANCELLED,
            log::END if key == b"reason" && self.seen == 0 => {
                self.seen = 1;
                return self.begin(CAP, 0);
            }
            log::ASSISTANT if key == b"kept" && self.count => return self.begin(CAP, 3),
            log::ASSISTANT if key == b"text" => 0,
            log::ASSISTANT if key == b"reasoning" => 1,
            log::ASSISTANT if key == b"calls" => 2,
            log::USER | log::TOOL if key == b"images" => return self.list = first == b'[',
            log::USER if key == b"pasted" => return self.call |= log::PASTED,
            log::TOOL if key == b"id" => 0,
            log::TOOL if key == b"output" => 1,
            log::TOOL if key == b"ok" => 2,
            log::TOOL if key == b"name" => 3,
            log::SIGHT if first == b'"' => return self.sight(out),
            _ => return,
        };
        if self.seen >> s & 1 == 1 {
            return;
        }
        self.seen |= 1 << s;
        if self.kind == log::ASSISTANT {
            // 出过的不重出；调用要走几遍才出得完的时候，它后面的回答、思考等它收了口再出（下一遍）。
            if self.sent >> s & 1 == 1 || (s < 2 && self.opened) {
                return;
            }
            if s == 2 {
                if !self.opened {
                    self.lit(out, chat::CALLS_OPEN);
                    self.opened = true;
                }
                (self.calls, self.list, self.j) = (true, first == b'[', 0);
            } else {
                self.sent |= 1 << s;
                // 数的时候来路排在后面，还不知道：先照平常的数，走完了再改（见 `end_of`）。
                let key = if s == 0 { chat::CONTENT_KEY } else { thought_key(self.flags * !self.count as u8) };
                if key.is_empty() {
                    return;
                }
                self.lit(out, key);
                self.strs |= ((first == b'"') as u8) << s;
                self.begin(WHOLE, s);
            }
            return;
        }
        // 工具结果的 `ok`、`name` 不进请求，只在数的时候看一眼。
        if s > 1 {
            if self.count {
                self.cap = [0; 56];
                self.begin(CAP, s);
            }
            return;
        }
        // 轮到的才出；排在前面放过去了的，走到行尾会再走一遍。
        if !self.count && s != self.top {
            return;
        }
        if s == 0 {
            self.tool(false, out);
            return self.begin(if self.how.api == Api::Anthropic { TAME } else { WHOLE }, 0);
        }
        self.tool(true, out);
        // 不是字符串的输出当成空的。
        if first != b'"' {
            return self.top = if self.count { 0 } else { 2 };
        }
        self.begin(INNER, 1)
    }

    fn tool(&mut self, output: bool, out: &mut Vec<u8>) {
        self.lit(out, self.how.api.tool(output, self.vision && self.flags & HAS_IMG != 0));
    }

    /// 看不了图：工具结果里的一张图换成占位的一句，接在字后面。
    #[cold]
    fn omit(&mut self, out: &mut Vec<u8>) {
        if !self.nl {
            self.lit(out, NEWLINE);
        }
        self.lit(out, &prompt::IMAGE_OMITTED_RAW.as_bytes()[..prompt::IMAGE_HERE]);
        self.unseen(out);
        (self.nl, self.images) = (false, self.images - 1);
    }

    /// 那一句的后一截。写成了文字的只剩句号，见 [`prompt::IMAGE_OMITTED_RAW`]；没有的说这个模型看不了：不能让 AI 以为自己看到了。
    #[cold]
    fn unseen(&mut self, out: &mut Vec<u8>) {
        let from = prompt::IMAGE_HERE + if self.thought & 1 == 1 { prompt::IMAGE_UNSEEN } else { 0 };
        self.lit(out, &prompt::IMAGE_OMITTED_RAW.as_bytes()[from..]);
        self.thought >>= 1;
    }

    /// 人贴的一张图，看得了图的只记下有。看不了的换成一句：`An image was attached here (名字, from 路径), but …`。
    /// `at` 是走到了哪：0 是开头，1 是它的名字、路径，2 是走完了。
    #[cold]
    #[inline(never)]
    fn pasted(&mut self, at: u8, out: &mut Vec<u8>) {
        self.call |= log::PICTURED;
        if self.vision || at == 1 && !matches!(self.scan.key(), b"name" | b"path") {
            return;
        }
        match at {
            0 => {
                if !self.nl {
                    self.lit(out, NEWLINE);
                }
                self.lit(out, &prompt::IMAGE_OMITTED_RAW.as_bytes()[..prompt::IMAGE_HERE]);
                self.part = 0;
            }
            1 => {
                self.lit(out, if self.part == 0 { b" (" } else { b", from " });
                self.part = 1;
                self.begin(INNER, PIC);
            }
            _ => {
                self.lit(out, &b")"[..self.part as usize]);
                self.unseen(out);
                self.lit(out, NEWLINE);
                self.nl = true;
            }
        }
    }

    /// 一张图写成的文字：两头套上标签，名字写在开头的那个里。它的一格走到了。
    #[cold]
    #[inline(never)]
    fn sight(&mut self, out: &mut Vec<u8>) {
        let named = match self.scan.key() {
            // 旧版写的没有名字；排在文字后面的不要。
            b"name" if self.seen == 0 => true,
            b"text" if self.seen & 1 == 0 => false,
            _ => return,
        };
        if named || self.seen == 0 {
            self.lit(out, if named { prompt::SIGHT_NAMED } else { prompt::SIGHT_OPEN }.as_bytes());
        }
        self.seen |= 1 + named as u8;
        self.begin(INNER, named as u8);
    }

    /// 同上，这一格抄完了。
    #[cold]
    fn sighted(&mut self, out: &mut Vec<u8>) {
        if self.slot == 1 {
            return self.lit(out, prompt::SIGHT_NAME_END.as_bytes());
        }
        if !self.scan.ended_nl() {
            self.lit(out, NEWLINE);
        }
        self.lit(out, prompt::SIGHT_CLOSE.as_bytes());
        self.flags |= NL;
    }

    /// 工具结果最外层的第 `s` 样在这一行里没有：补上空的。
    fn absent(&mut self, s: u8, out: &mut Vec<u8>) {
        self.tool(s > 0, out);
        if s == 0 {
            self.lit(out, b"\"\"");
        }
        if !self.count {
            self.top = s + 1;
        }
    }

    /// 一个调用的第 `p` 样前面的固定的字。
    fn part_open(&mut self, p: u8, out: &mut Vec<u8>) {
        if p == 0 && self.call > 0 {
            self.lit(out, b",");
        }
        self.lit(out, [chat::CALL_ID, chat::CALL_NAME, chat::CALL_ARGS][p as usize]);
    }

    /// 一个值走完了（不是正在抄的那个）。
    fn end_of(&mut self, out: &mut Vec<u8>) {
        match self.scan.depth() {
            2 if self.list && self.kind == log::ASSISTANT => {
                // 一个调用走完了：轮到它的话，没有的几样补上空的；有但是排在前面放过去了的，下一遍再出。
                if !self.count && self.j != self.call + 1 {
                    return;
                }
                for p in self.part..3 {
                    if self.cseen >> p & 1 == 0 {
                        self.part_open(p, out);
                        self.lit(out, if p == 2 { b"\"{}\"" } else { b"\"\"" });
                    } else if !self.count {
                        return self.part = p;
                    }
                }
                self.lit(out, chat::CALL_CLOSE);
                (self.call, self.part) = (self.call + 1, 0);
            }
            2 if self.list && self.kind == log::USER => self.pasted(2, out),
            1 => {
                // 这一遍里的调用都出完了才收口；不然下一遍接着出。
                if self.calls && self.j == self.call {
                    self.lit(out, b"]");
                    (self.opened, self.sent) = (false, self.sent | 4);
                }
                (self.calls, self.list) = (false, false);
            }
            0 => {
                // 还有没出完的调用、等着它收口的回答和思考：再走一遍。
                if self.opened || (self.kind == log::ASSISTANT && self.seen & !self.sent != 0) {
                    return self.rewind();
                }
                if self.kind == log::TOOL {
                    for s in self.top..2 {
                        if self.seen >> s & 1 == 0 {
                            self.absent(s, out);
                        } else if !self.count {
                            // 有，但是这一遍没轮到它。
                            return self.rewind();
                        }
                    }
                }
                self.st = DONE;
                match self.kind {
                    log::USER if self.nl => self.flags |= NL,
                    log::END => {
                        let reason = core::str::from_utf8(&self.cap[..(self.copied as usize).min(self.cap.len())]).unwrap_or("");
                        let reason = reason.strip_prefix('"').and_then(|r| r.strip_suffix('"'));
                        if let Some(i) = reason.and_then(|r| index(prompt::ENDINGS, b'\n', r)) {
                            (self.call, self.flags, self.len) = (i as u16 + 1, NL, prompt::ended(i).len() as u32);
                        }
                    }
                    log::ASSISTANT => {
                        if self.count && self.seen & 1 == 0 {
                            self.lit(out, chat::CONTENT_NULL);
                            self.flags |= NO_TEXT;
                        }
                        if self.ink.any {
                            self.flags |= log::INKED;
                        }
                        if self.count && self.seen & 2 != 0 {
                            self.len = self.len - thought_len(0, self.thought) + thought_len(self.flags, self.thought);
                        }
                        self.lit(out, b"}");
                    }
                    log::TOOL => {
                        self.st = TAIL;
                        if self.images > 0 {
                            self.flags |= HAS_IMG;
                        }
                        if self.images > 0 && !self.vision {
                            self.nl |= self.empty;
                        } else {
                            if self.empty {
                                self.lit(out, if self.images > 0 && self.how.api == Api::Chat { prompt::ATTACHMENTS_ONLY_RAW } else { prompt::NO_OUTPUT_RAW }.as_bytes());
                            }
                            self.images = 0;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

impl Measure for Enc {
    fn start(&mut self, kind: u8) {
        *self = Enc { how: core::mem::take(&mut self.how), ..Enc::new(kind, self.vision, true, 0) };
        if self.how.api != Api::Chat {
            (#[cold] || self.row = (kind == log::ASSISTANT).then(|| Row::count(&self.how)))();
        }
    }

    fn feed(&mut self, b: &[u8]) {
        self.encode(b, &mut Vec::new());
    }

    fn end(&mut self) -> Option<Meta> {
        if self.row.is_some() {
            return (#[cold] || self.row.take().filter(|_| self.st == DONE).map(|row| row.meta))();
        }
        // 里面的字符串抄进请求会不合法的，和不是 JSON 的一样算坏行：不然以后每次请求都被拒。
        (self.st == DONE && !self.scan.flaw).then_some(Meta { enc: self.len, flags: self.flags, n: self.call, parts: core::mem::take(&mut self.parts) })
    }
}

#[cfg(test)]
#[path = "enc_tests.rs"]
mod tests;
