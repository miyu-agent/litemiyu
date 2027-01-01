//! 请求体：开头（model、system）+ 日志里的消息逐条 + 结尾（tools、stream）。
//!
//! 长度不读日志就数得出：每条消息编码后的字节数在追加日志时已经算好、存在索引里（[`Plan::new`] 只为带图的工具结果
//! 和缺结果的调用读盘）。写的时候日志一块一块 `pread` 进一块借来的缓冲、编码（[`Enc`]）、接进发送缓冲：一行多长，
//! 内存里都只有这两块，不拼整行，更不拼整个请求体。数长度和写出走同一个排法（[`Walk`]），所以两边一致。

use crate::base::split::lean;
use std::fs::File;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::rc::Rc;

use crate::base::json::{self, Tok};
use crate::base::{fmt, fsx};
use crate::net::http::{self, BodySource, room};

use super::api::{self, anthropic, chat, rare, responses, Api, Enc, How, BASE, IMAGE, IMAGE_END, NL, TEXT};
use super::list::{self, Fold, List};
use super::log::{self, Entry, Log, Measure};
use super::route::{ODD, Route};
#[cfg(feature = "agent")]
use super::tools::kit::Def;
use super::{opt, pics, preset, prompt};

/// 要流式塞进请求的一个文件（base64）。
struct Cut {
    /// 在 `skel` 的哪个位置前面插。
    at: u32,
    path: PathBuf,
    size: u64,
}

/// 日志里没有、拼请求时补在第 `after` 行后面的：缺结果的调用补的占位结果、从一串工具结果里挪出来的图，各是一条消息；人贴的图接在那句话
/// 后面，`run` 是那条消息至早从第几行起（前面那条回答的下一行），别的是 `u32::MAX`。
struct Insert {
    after: u32,
    run: u32,
    skel: Vec<u8>,
    cuts: Vec<Cut>,
}

#[derive(Clone, Copy)]
enum Item {
    Lit(&'static [u8]),
    /// 工具说明里的第几个数。
    Told(usize),
    Head,
    /// 系统提示（转义以后的内容，不带引号）。
    System,
    /// 换掉的那几行：检查点。
    List,
    /// 第几行是坏行的那一句。
    Note(u32),
    Tail,
    /// 宿主的第几件工具，它的参数（不然是名字和说明）。
    #[cfg(feature = "agent")]
    Kit(u32, bool),
    Line(u32),
    Skel(u32, u32, u32),
    File(u32, u32),
}

/// 消息的排法：数长度和写出共用。
#[derive(Default)]
struct Walk {
    phase: u8,
    /// 前面有检查点：压缩的那一行，它带着那时的环境事实。
    old: Option<u32>,
    i: u32,
    /// 正在写一条 user 消息；它的内容是一个数组，后面有图。
    open: bool,
    parts: bool,
    prev_nl: bool,
    first: bool,
    ins: usize,
    /// 前面那条带调用的回答还差几个结果：收齐了，后面的工具结果是别的回答的。坏的一行也算一个（[`super::list`] 也这样数）：
    /// 它是其中的一个结果，或者前面本来就齐了、它是领着后面几个结果的那条回答，两种都不会多收。
    led: u16,
    /// 排这一串结果时放过去的头一句话在第几行：旧版在命令运行时当场把插的话写进日志，它就落在调用和结果中间，而接口要结果紧跟着调用。
    /// 0 是没有。
    held: u32,
    /// 这一行以前的坏行都说过了。
    noted: u32,
    /// 关了哪几样（见 [`preset::off`]）：关了的工具不带。
    off: u32,
    api: Api,
    /// anthropic：开着人这一边的一条消息（里面的一块字开没开着是 `open`）；最后一条发出去的回答在第几行。
    list: bool,
    last: u32,
    /// 模型看不了图：图写成的文字（[`log::DESCRIBED`]）也带上。
    blind: bool,
    /// 有别的模型替它看，见 [`Plan::aided`]。
    aided: bool,
    /// 见 [`Plan::equip`]。
    #[cfg(feature = "agent")]
    kit: Rc<[Def]>,
}

/// 关了几件工具的、别的接口的，请求里的 `tools` 和它后面固定的字：剩下的几件照原来的先后；一件都没有的不写（anthropic 写空的：历史里有
/// 调用而没有这一格的，它不收）。
#[cold]
#[inline(never)]
fn some(off: u32, api: Api, view: &'static str, items: &mut Vec<Item>) {
    let t = match api {
        Api::Chat => prompt::TOOLS,
        Api::Responses => prompt::flat(),
        Api::Anthropic => prompt::bare(),
    };
    // 照 [`Api`] 的先后。和上面写在一起，编译器会多做一张启动时要改写的表。
    let close = [chat::TAIL_CLOSE, responses::TAIL_CLOSE, anthropic::TAIL_CLOSE][api as usize];
    let open: &[u8] = if api == Api::Anthropic { b",{\"name\"" } else { b",{\"type\":\"function\"" };
    let cut = [preset::cut(t[1], open), preset::cut(t[5], open)];
    let more = if off & preset::TYPED == preset::TYPED { "" } else { prompt::word(prompt::word::MORE) };
    let lit = |s: &'static str| Item::Lit(s.as_bytes());
    let each = [
        &[lit(&t[0][1..]), Item::Told(0), lit(&t[1][..cut[0]])][..],
        &[lit(&t[1][cut[0] + 1..]), lit(more), lit(t[2]), Item::Told(1), lit(t[3]), Item::Told(2), lit(t[4]), Item::Told(3), lit(&t[5][..cut[1]])],
        &[lit(&t[5][cut[1] + 1..]), lit(view), lit(&t[6][..t[6].len() - 1])],
    ];
    let none = off & preset::CALLED == preset::CALLED;
    if none && api != Api::Anthropic {
        return items.extend([Item::Lit(chat::TAIL_BARE), Item::Lit(close)]);
    }
    items.push(Item::Lit(chat::TAIL_OPEN));
    if none {
        return items.extend([lit("[]"), Item::Lit(close)]);
    }
    let mut before = "[";
    for (_, tool) in each.iter().enumerate().filter(|t| off >> preset::TOOL >> t.0 & 1 == 0) {
        items.push(lit(core::mem::replace(&mut before, ",")));
        items.extend_from_slice(tool);
    }
    items.extend([lit("]"), Item::Lit(close)]);
}

/// 宿主的几件工具接在 [`some`] 写好的自带的几件后面，几种接口的写法同自带的。Responses 的 `strict` 照样写明不要：不写的话，对方把可选的参数都改成必填。
#[cfg(feature = "agent")]
fn add(kit: &[Def], off: u32, api: Api, items: &mut Vec<Item>) {
    let [open, args, shut] = match api {
        Api::Chat => ["{\"type\":\"function\",\"function\":{", ",\"parameters\":", "}}"],
        Api::Responses => ["{\"type\":\"function\",", ",\"parameters\":", ",\"strict\":false}"],
        Api::Anthropic => ["{", ",\"input_schema\":", "}"],
    };
    let lit = |s: &'static str| Item::Lit(s.as_bytes());
    if kit.is_empty() {
        return;
    }
    let close = items.pop().unwrap_or(Item::Tail);
    // 收尾前面的一格：自带的几件的 `]`；一件都没有的，是空的 `[]`，或者只有对话的 `]`。
    items.pop();
    let mut before = if off & preset::CALLED == preset::CALLED { "[" } else { "," };
    if before == "[" && api != Api::Anthropic {
        items.push(Item::Lit(chat::TAIL_OPEN));
    }
    for k in 0..kit.len() as u32 {
        items.extend([lit(before), lit(open), Item::Kit(k, false), lit(args), Item::Kit(k, true), lit(shut)]);
        before = ",";
    }
    items.extend([lit("]"), close]);
}

/// 这条回答发不发。没有字也没有调用的（想到一半停下的、只想不说的）不发：有的接口不收，会话从此说不了话。
fn sent(e: &Entry) -> bool {
    e.enc > 0 && (e.n > 0 || e.flags & log::INKED != 0)
}

/// 最后一条发出去的回答在第几行。展开在用它的两处：它们不在一处放，单独一份的话，用一处就要多载入另一处的一片。
#[inline(always)]
fn replied(rows: &[Entry]) -> Option<usize> {
    rows.iter().rposition(#[cold] |e| e.kind == log::ASSISTANT && sent(e))
}

/// 带图的一条 user 消息怎么开头：交回的接在 `items` 后面。
#[cold]
fn pictured(api: Api, items: &mut Vec<Item>) -> &'static [u8] {
    items.push(Item::Lit(chat::PARTS_OPEN.as_bytes()));
    api.part(TEXT)[1..].as_bytes()
}

pub(super) fn b64_len(n: u64) -> u64 {
    n.div_ceil(3) * 4
}

/// 一次请求的请求体：排法、长度，和写到哪了。
pub struct Plan {
    seen: u32,
    vision: bool,
    /// 见 [`Route::always`]。
    always: bool,
    /// 请求体的开头：模型名，到 `"messages":[` 为止。
    head: Vec<u8>,
    /// 系统提示：和配置共用一份。请求从数长度到发完都用这一份，中途重载了配置也不换。
    system: Rc<str>,
    sys_len: u64,
    /// 工具说明里的几个数，同样从数长度到发完都用这一份。
    told: [u32; 4],
    /// 正在写的那一句坏行的说明。
    note: Vec<u8>,
    /// 请求体的收尾：思考强度、最大输出（要写的才有）和最后的 `}`。
    tail: Vec<u8>,
    inserts: Vec<Insert>,
    /// 检查点。多数会话没有，发完就放掉。
    old: Option<Box<List>>,
    /// 带图的几行在这次请求里的编码长度，看不了图的还有哪几张写成了文字，见 [`Plan::known`]（行号, 长度, 一张一位）。
    special: Vec<(u32, u32, u32)>,
    total: u64,
    walk: Walk,
    items: Vec<Item>,
    at: usize,
    /// 当前这一项写了多少字节（日志的一行由 `enc` 记着走到哪，这里只数补的空格）。
    off: usize,
    enc: Option<Enc>,
    file: Option<File>,
    left: u64,
    /// 给人看的，见 [`Plan::show`]。
    bare: bool,
    /// 有一处读不全，补了空格，见 [`pad`]。
    holes: bool,
}

impl Walk {
    /// 排出下面几项；排完了交回 false。
    fn next(&mut self, entries: &[Entry], seen: u32, inserts: &[Insert], system: bool, items: &mut Vec<Item>) -> bool {
        items.clear();
        match self.phase {
            0 => {
                items.push(Item::Head);
                if self.api == Api::Anthropic {
                    self.top(entries, seen, system, items);
                } else {
                    if system {
                        items.extend([Item::Lit(chat::SYSTEM_OPEN), Item::System, Item::Lit(chat::USER_CLOSE)]);
                    }
                    self.first = !system;
                }
                self.phase = 1;
                if let Some(at) = self.old {
                    self.user(self.i, inserts, items);
                    items.push(Item::List);
                    if at != u32::MAX {
                        items.push(Item::Line(at));
                    }
                    self.prev_nl = true;
                }
            }
            // 这一串结果完了：退回去排放过去的话。结果没有调用领着了，不会再排一遍。
            1 if self.held > 0 && (self.led == 0 || self.i == seen || matches!(entries[self.i as usize].kind, log::ASSISTANT | log::END)) => {
                (self.i, self.held, self.led) = (self.held, 0, 0);
            }
            1 if self.i == seen => {
                self.notes(entries, seen, inserts, items);
                // 前面的都补完了，还剩一条的是写摘要、看图的请求。
                if inserts.len() > self.ins {
                    self.summarize(inserts, items);
                }
                self.close(true, items);
                let view = if self.aided || !self.blind { prompt::MULTI } else { "" };
                if self.off >> preset::TOOL != 0 || self.api != Api::Chat {
                    some(self.off, self.api, view, items);
                    #[cfg(feature = "agent")]
                    add(&self.kit, self.off, self.api, items);
                } else {
                    items.push(Item::Lit(chat::TAIL_OPEN));
                    const T: [&str; 7] = prompt::TOOLS;
                    let lit = |k: usize| Item::Lit(T[k].as_bytes());
                    items.extend([lit(0), Item::Told(0), lit(1), Item::Lit(prompt::word(prompt::word::MORE).as_bytes()), lit(2), Item::Told(1), lit(3), Item::Told(2), lit(4), Item::Told(3), lit(5), Item::Lit(view.as_bytes()), lit(6)]);
                    items.push(Item::Lit(chat::TAIL_CLOSE));
                }
                items.push(Item::Tail);
                self.phase = 2;
            }
            1 => {
                let i = self.i;
                let e = &entries[i as usize];
                self.i += 1;
                // 图写成的文字接在人这一边的话里。
                let kind = if e.kind == log::OTHER && e.enc > 0 { self.told() } else { e.kind };
                match kind {
                    // 带着的图也等退回来的时候再接。
                    log::USER if self.led > 0 => {
                        if self.held == 0 {
                            self.held = i;
                        }
                        return true;
                    }
                    log::USER | log::END => {
                        self.led = 0;
                        self.notes(entries, i, inserts, items);
                        if e.enc > 0 {
                            self.user(i, inserts, items);
                            items.push(if kind == log::USER && (e.n < log::MARK || e.flags & log::CUT == 0) { Item::Line(i) } else { Item::Lit(prompt::marked(e.n)) });
                            self.prev_nl = e.flags & NL != 0;
                        }
                    }
                    // 下一条别的消息前面再说：这里可能还在一串工具结果中间，插不进话。
                    log::BAD => self.led = self.led.saturating_sub(1),
                    log::ASSISTANT if sent(e) => {
                        self.notes(entries, i, inserts, items);
                        self.message(i, entries, seen, items);
                        self.led = e.n;
                    }
                    // 没有调用领着的工具结果（领着它的那一行坏了、被撤了）不发：接口不收。
                    log::TOOL if self.led > 0 => {
                        self.led -= 1;
                        self.message(i, entries, seen, items);
                    }
                    _ => {}
                }
                while let Some(ins) = inserts.get(self.ins).filter(|x| x.after == i) {
                    let mut from = 0;
                    // 补的结果自己是一块；图接在前面那一块里。
                    if self.api == Api::Anthropic && ins.skel.first() == Some(&b'{') {
                        self.block(items);
                    }
                    for (c, cut) in ins.cuts.iter().enumerate() {
                        items.push(Item::Skel(self.ins as u32, from, cut.at));
                        items.push(Item::File(self.ins as u32, c as u32));
                        from = cut.at;
                    }
                    items.push(Item::Skel(self.ins as u32, from, ins.skel.len() as u32));
                    self.ins += 1;
                }
            }
            _ => return false,
        }
        true
    }
}

impl Walk {
    /// 从换掉的那几行后面排起。
    fn new(old: Option<Fold>) -> Walk {
        let i = old.map_or(0, |o| o.upto);
        Walk { old: old.map(|o| o.at), i, noted: i, ..Walk::default() }
    }

    /// 接着往一条 user 消息里写：没开着就开一条，开着就和前面的隔一个换行。写到了第 `at` 行；下一处要补的图所在的那条从它以前起的，就是这一条。
    fn user(&mut self, at: u32, inserts: &[Insert], items: &mut Vec<Item>) {
        if !self.open {
            if self.api == Api::Anthropic {
                self.block(items);
                items.push(Item::Lit(anthropic::TEXT_OPEN));
            } else {
                if !self.first {
                    items.push(Item::Lit(b","));
                }
                self.parts = inserts.get(self.ins).is_some_and(|x| x.run <= at);
                let open = if self.parts { pictured(self.api, items) } else { chat::USER_OPEN };
                items.push(Item::Lit(open));
            }
            self.open = true;
        } else if !self.prev_nl {
            items.push(Item::Lit(api::NEWLINE));
        }
        self.first = false;
    }

    /// 开着的 user 消息收口；`mark` 见 [`Walk::shut`]。
    fn close(&mut self, mark: bool, items: &mut Vec<Item>) {
        if self.api == Api::Anthropic {
            self.shut(mark, items);
        } else if self.open {
            items.push(Item::Lit(if self.parts { chat::PARTS_CLOSE } else { chat::USER_CLOSE }));
            self.open = false;
        }
    }

    /// 图写成的文字对这个模型是哪一种行：看得了图的不用它。
    #[cold]
    fn told(&self) -> u8 {
        if self.blind { log::USER } else { log::OTHER }
    }

    /// 末尾那条写摘要的指令，中间是人附的要求；带着图的是 [`Plan::look`] 的那一条，它自己是整条消息。
    #[cold]
    #[inline(never)]
    fn summarize(&mut self, inserts: &[Insert], items: &mut Vec<Item>) {
        let (k, len) = (self.ins as u32, inserts[self.ins].skel.len() as u32);
        if let [cut] = &inserts[self.ins].cuts[..] {
            return items.extend([Item::Skel(k, 0, cut.at), Item::File(k, 0), Item::Skel(k, cut.at, len)]);
        }
        self.user(self.i, inserts, items);
        let asked = Item::Skel(k, 0, len);
        items.extend([Item::Lit(prompt::SUMMARIZE[0].as_bytes()), asked, Item::Lit(prompt::SUMMARIZE[2].as_bytes())]);
    }

    /// 第 `i` 行自己是一条消息（回答、工具结果）。
    fn message(&mut self, i: u32, entries: &[Entry], seen: u32, items: &mut Vec<Item>) {
        if self.api == Api::Anthropic {
            return self.blocks(i, entries, seen, items);
        }
        self.close(false, items);
        if !self.first {
            items.push(Item::Lit(b","));
        }
        items.push(Item::Line(i));
        self.first = false;
    }

    /// Anthropic 请求的开头，到 `messages` 的括号为止。
    #[cold]
    #[inline(never)]
    fn top(&mut self, entries: &[Entry], seen: u32, system: bool, items: &mut Vec<Item>) {
        if system {
            items.extend([Item::Lit(anthropic::SYSTEM_OPEN), Item::System, Item::Lit(anthropic::SYSTEM_CLOSE)]);
        }
        items.push(Item::Lit(chat::HEAD_MESSAGES));
        self.last = replied(&entries[..seen as usize]).unwrap_or(0) as u32;
        self.first = true;
    }

    /// Anthropic：人这一边的又一块，没有开着消息的先开一条。连着的工具结果、后面人说的话都在同一条里，它要工具结果排在最前面。
    #[cold]
    #[inline(never)]
    fn block(&mut self, items: &mut Vec<Item>) {
        if !self.first {
            items.push(Item::Lit(b","));
        }
        if !core::mem::replace(&mut self.list, true) {
            items.push(Item::Lit(anthropic::USER_OPEN));
        }
        self.first = false;
    }

    /// Anthropic：人这一边的这一条收口；`mark` 是在最后那块字上打点。
    #[cold]
    #[inline(never)]
    fn shut(&mut self, mark: bool, items: &mut Vec<Item>) {
        if core::mem::take(&mut self.open) {
            items.push(Item::Lit(if mark { anthropic::TEXT_MARKED } else { chat::USER_CLOSE }));
        }
        if core::mem::take(&mut self.list) {
            items.push(Item::Lit(anthropic::CLOSE));
        }
    }

    /// Anthropic 的 [`Walk::message`]。打点的是最后一块、最后一条回答前面的那一块（上一次请求的最后一块）：对方从打点的地方往回只找二十块，
    /// 一次调用很多个工具的时候，光有最后一块就接不上了。
    #[cold]
    #[inline(never)]
    fn blocks(&mut self, i: u32, entries: &[Entry], seen: u32, items: &mut Vec<Item>) {
        let e = &entries[i as usize];
        if e.kind == log::ASSISTANT {
            self.shut(i == self.last, items);
            if !self.first {
                items.push(Item::Lit(b","));
            }
            items.extend([Item::Lit(anthropic::ASSISTANT_OPEN), Item::Line(i), Item::Lit(anthropic::CLOSE)]);
            self.first = false;
        } else {
            self.block(items);
            items.push(Item::Lit(anthropic::RESULT_OPEN));
            if e.flags & log::FAILED != 0 {
                items.push(Item::Lit(anthropic::RESULT_BAD));
            }
            // 后面夹着的不发的行不算。这一串里有坏行、有插的话的，后面还有一块字，点打在那块字上：两处都打，一次请求会超过四处。
            let to = if i < self.last { self.last } else { seen };
            let hushed = |e: &Entry| e.kind == log::COMPACT || e.kind == log::OTHER && !(self.blind && e.enc > 0) || e.kind == log::ASSISTANT && !sent(e);
            if entries[i as usize + 1..to as usize].iter().all(hushed) && entries[self.noted as usize..i as usize].iter().all(|e| !matches!(e.kind, log::BAD | log::USER)) {
                items.push(Item::Lit(anthropic::RESULT_MARKED));
            }
            items.push(Item::Line(i));
        }
    }

    /// 第 `upto` 行以前还没说过的坏行，各说一句（在 user 消息里）。
    fn notes(&mut self, entries: &[Entry], upto: u32, inserts: &[Insert], items: &mut Vec<Item>) {
        for j in self.noted..upto {
            if entries[j as usize].kind == log::BAD {
                self.user(upto, inserts, items);
                items.push(Item::Note(j));
                self.prev_nl = true;
            }
        }
        self.noted = self.noted.max(upto);
    }
}

/// 写摘要的指令里人附的要求；没有附的是空的。它不跟在哪一行后面，排到末尾还剩着的就是它。
#[lean]
fn ask(asked: &str) -> Insert {
    let mut skel = Vec::new();
    if !asked.is_empty() {
        skel.extend_from_slice(prompt::SUMMARIZE[1].as_bytes());
        json::esc_inner(asked, &mut skel);
        skel.extend_from_slice(api::NEWLINE);
    }
    Insert { after: u32::MAX, run: u32::MAX, skel, cuts: Vec::new() }
}

/// 温度 `n`，百万分之一为单位；小数末尾的 0 不写。
#[lean]
fn temperature(n: u32, out: &mut Vec<u8>) {
    out.extend_from_slice(rare!(",\"temperature\":"));
    fmt::u64(n as u64 / 1_000_000, out);
    let mut rest = n % 1_000_000;
    if rest > 0 {
        out.push(b'.');
    }
    while rest > 0 {
        out.push(b'0' + (rest / 100_000) as u8);
        rest = rest % 100_000 * 10;
    }
}

impl Plan {
    /// 给日志的前 `seen` 行排一次请求，`old` 是里面换成了检查点的（数过多长了，见 [`tally`]）。`sum` 不是 `None` 的末尾接一条写摘要的
    /// 指令，里面是人附的要求（没有的是空的）。`id` 是会话编号。只为带图的工具结果和缺结果的调用读日志（经 `io` 一块一块读）。
    #[allow(clippy::too_many_arguments)]
    pub fn new(log: &Log, seen: usize, old: Option<Fold>, route: &Route, most: u32, system: &Rc<str>, vision: bool, off: u32, sum: Option<&str>, id: &str, io: &mut [u8]) -> Plan {
        let (model, effort, api) = (route.name(), route.effort.as_str(), route.api());
        let mut head = Vec::with_capacity(32 + model.len());
        head.extend_from_slice(chat::HEAD_MODEL);
        json::esc(model, &mut head);
        head.extend_from_slice(match api {
            Api::Chat => chat::HEAD_MESSAGES,
            Api::Responses => responses::HEAD_INPUT,
            // 还有 `system`，见 [`Walk::top`]。
            Api::Anthropic => b"",
        });
        // 系统提示不另存一份转义好的：这里只数它转义以后多长，写的时候一截一截转义。
        let (mut note, mut sys_len, mut at) = (Vec::new(), 0, 0);
        while at < system.len() {
            let end = piece(system, at, 256);
            note.clear();
            json::esc_inner(&system[at..end], &mut note);
            (sys_len, at) = (sys_len + note.len() as u64, end);
        }
        let mut tail = Vec::new();
        if api == Api::Responses {
            responses::tail(effort, route.thinks(), most, id, &mut tail);
        } else if api == Api::Anthropic {
            anthropic::tail(model, effort, most, &mut tail);
        } else {
            if route.habits & ODD != 0 {
                chat::special(route, id, &mut tail);
            } else if !effort.is_empty() {
                tail.extend_from_slice(chat::EFFORT);
                json::esc(effort, &mut tail);
            }
            if most > 0 {
                tail.extend_from_slice(chat::MAX_TOKENS);
                fmt::u64(most as u64, &mut tail);
            }
        }
        if route.temperature > 0 {
            temperature(route.temperature - 1, &mut tail);
        }
        tail.push(b'}');
        // 检查点还没有记进日志的（先合最早的几轮，见 `session/fold.rs`），它后面没有那一行可写。
        let at = old.map(#[cold] |o| if (o.at as usize) < log.len() { o.at } else { u32::MAX });
        let mut p = Plan {
            seen: seen as u32,
            vision,
            always: route.always() && api == Api::Chat,
            head,
            system: system.clone(),
            sys_len,
            told: prompt::told(),
            note,
            tail,
            inserts: Vec::new(),
            old: old.map(List::new),
            special: Vec::new(),
            total: 0,
            walk: Walk { off, api, old: at, blind: !vision, ..Walk::new(old) },
            items: Vec::new(),
            at: 0,
            off: 0,
            enc: None,
            file: None,
            left: 0,
            bare: false,
            holes: false,
        };
        p.extras(log, old.map_or(0, |o| o.upto as usize), io);
        if let Some(asked) = sum {
            p.inserts.push(ask(asked));
        }
        // 数长度：只看索引。
        let entries = log.entries();
        let mut walk = Walk { off, api, old: at, blind: !vision, ..Walk::new(old) };
        let mut items = Vec::new();
        let mut total = 0u64;
        while walk.next(entries, p.seen, &p.inserts, !system.is_empty(), &mut items) {
            for it in &items {
                total += match *it {
                    Item::Lit(l) => l.len() as u64,
                    Item::Told(k) => {
                        p.note.clear();
                        fmt::u64(p.told[k] as u64, &mut p.note);
                        p.note.len() as u64
                    }
                    Item::Head => p.head.len() as u64,
                    Item::System => p.sys_len,
                    Item::List => old.map_or(0, |o| o.len),
                    Item::Note(j) => {
                        p.note.clear();
                        prompt::log_damaged(j as u64 + 1, &mut p.note);
                        p.note.len() as u64
                    }
                    Item::Tail => p.tail.len() as u64,
                    #[cfg(feature = "agent")]
                    Item::Kit(..) => 0, // 这时还没有，[`Plan::equip`] 另外数
                    Item::Line(i) => p.line_enc(entries, i) as u64,
                    Item::Skel(_, a, b) => (b - a) as u64,
                    Item::File(k, c) => b64_len(p.inserts[k as usize].cuts[c as usize].size),
                };
            }
        }
        p.total = total;
        p.items = items;
        p.items.clear();
        p
    }

    /// 模型自己看不了图，`yes` 是有别的模型替它看：`view` 的说明照看得了图的写，见 [`prompt::MULTI`]。关了 `view` 的没有这一句。
    #[lean]
    pub fn aided(&mut self, yes: bool) {
        if yes && self.walk.blind && !self.walk.aided {
            self.walk.aided = true;
            self.total += if self.walk.off & preset::VIEW == 0 { prompt::MULTI.len() as u64 } else { 0 };
        }
    }

    /// 带上宿主的几件工具，排在自带的后面。`Agent` 总是关着在 `shell` 里用的几件，所以直接调用的三件都开着也走 [`some`]；
    /// 什么都没有关的走的是另一段，见 [`Walk::next`]。
    #[cfg(feature = "agent")]
    pub fn equip(&mut self, kit: &Rc<[Def]>) {
        if kit.is_empty() {
            return;
        }
        debug_assert!(self.walk.off >> preset::TOOL != 0);
        let mut items = Vec::new();
        let long = |items: &[Item]| -> u64 {
            let one = |it: &Item| match *it {
                Item::Lit(l) => l.len(),
                Item::Kit(k, args) => if args { kit[k as usize].schema.len() } else { kit[k as usize].head.len() },
                _ => 0, // 两边一样的几个数
            };
            items.iter().map(|it| one(it) as u64).sum()
        };
        some(self.walk.off, self.walk.api, "", &mut items);
        self.total -= long(&items);
        add(kit, self.walk.off, self.walk.api, &mut items);
        self.total += long(&items);
        self.walk.kit = kit.clone();
    }

    /// 单独请 `route` 把 `im`（日志里图片的一项）写成文字：没有系统提示、没有工具，只有一条，`asked`（JSON 字符串的内容）后面跟着那张图。图发不了
    /// 的（见 [`pics::sent`]）是 `None`。`id` 同 [`Plan::new`]。
    #[lean]
    pub fn look(log: &Log, route: &Route, most: u32, asked: &str, im: json::Raw, id: &str, io: &mut [u8]) -> Option<Plan> {
        let mut p = Plan::new(log, 0, None, route, most, &Rc::default(), true, preset::ALL, None, id, io);
        let api = route.api();
        let mut ins = Insert { after: u32::MAX, run: u32::MAX, skel: Vec::new(), cuts: Vec::new() };
        // 三种接口的开头、收尾都是这几个字。
        ins.lit(&[chat::PARTS_OPEN, &api.part(TEXT)[1..], asked]);
        ins.picture(log, im, "\"},", api).ok()?;
        ins.put("]}");
        p.total += ins.skel.len() as u64 + b64_len(ins.cuts[0].size);
        p.inserts.push(ins);
        Some(p)
    }

    /// 整个请求体写到 `out` 后面，给人看：图不带内容，那里是空的。日志在硬盘上的等它读完；读不全的什么都不写。
    #[lean]
    pub fn show(&mut self, log: &Log, io: &mut [u8], out: &mut Vec<u8>) {
        self.bare = true;
        let (mut piece, from) = (Vec::with_capacity(PIECE), out.len());
        loop {
            let mut body = Body::new(self, log);
            let more = body.fill(io, &mut piece);
            let wait = body.win.wait;
            out.append(&mut piece);
            if !more {
                return if self.holes { out.truncate(from) };
            }
            if wait {
                std::thread::sleep(core::time::Duration::from_millis(1));
            }
        }
    }

    /// 有带着图的几行，图照发，或者换成了一句话。
    pub fn pictured(&self) -> bool {
        !self.special.is_empty()
    }

    /// 请求里真的有图：换成了一句话的（文件没有了、太大）不算。
    #[cold]
    pub fn sent(&self) -> bool {
        self.inserts.iter().any(#[cold] |x| !x.cuts.is_empty())
    }

    fn line_enc(&self, entries: &[Entry], i: u32) -> u32 {
        let e = &entries[i as usize];
        if pics::pictured(e, log::TOOL) || pics::pictured(e, log::USER) {
            if let Some(s) = self.special.iter().find(|s| s.0 == i) {
                return s.1;
            }
        }
        e.enc + if self.always { chat::always(e).2 } else { 0 }
    }

    /// 从第 `i` 行起找出要补的：缺结果的调用、带图的工具结果、人贴的图。
    fn extras(&mut self, log: &Log, mut i: usize, io: &mut [u8]) {
        let entries = &log.entries()[..self.seen as usize];
        while i < entries.len() {
            let calls = entries[i].n as usize;
            i += 1;
            if pics::pictured(&entries[i - 1], log::USER) {
                self.pasted(log, io, i - 1);
            }
            if entries[i - 1].kind != log::ASSISTANT || calls == 0 {
                continue;
            }
            // 一条带调用的回答和它后面的工具结果（和 [`Walk::led`] 数的一样）。
            let (asst, mut left, mut tools, mut last) = (i - 1, calls, 0, i - 1);
            while left > 0 && i < entries.len() && matches!(entries[i].kind, log::TOOL | log::BAD | log::OTHER | log::USER) {
                left -= matches!(entries[i].kind, log::TOOL | log::BAD) as usize;
                if entries[i].kind == log::TOOL {
                    (tools, last) = (tools + 1, i);
                }
                i += 1;
            }
            if entries[asst + 1..i].iter().any(|e| pics::pictured(e, log::TOOL) || pics::pictured(e, log::USER)) {
                self.shown(log, io, asst, last, i, calls > tools);
            } else if calls > tools {
                self.missing(log, io, asst, asst + 1..last + 1, last as u32);
            }
        }
    }

    /// 第 `asst` 行的回答和它后面到第 `to` 行为止的一串里带着图的：结果到第 `last` 行为止，`lack` 是还缺几条。
    #[cold]
    #[inline(never)]
    fn shown(&mut self, log: &Log, io: &mut [u8], asst: usize, last: usize, to: usize, lack: bool) {
        let (own, chat) = (asst + 1..last + 1, self.walk.api == Api::Chat);
        let img = |t: &usize| pics::pictured(&log.entries()[*t], log::TOOL);
        if !self.vision {
            self.known(log, io);
        }
        let seen = self.vision && own.clone().any(|t| img(&t));
        // chat 的图放在这一串后面；别的放在各自那一条结果里，在补的结果前面。
        if seen && !chat {
            own.clone().filter(img).for_each(|t| self.images(log, io, t..t + 1, t as u32));
        }
        if lack {
            self.missing(log, io, asst, own.clone(), last as u32);
        }
        if seen && chat {
            self.images(log, io, own, last as u32);
        }
        // 落在这一串中间的话，等结果都排完了才排（见 [`Walk::held`]），带着的图跟着它。
        for t in asst + 1..to {
            if pics::pictured(&log.entries()[t], log::USER) {
                self.pasted(log, io, t);
            }
        }
    }

    /// 第 `asst` 行的回答里没有结果的调用：各补一条占位的结果。
    #[lean]
    fn missing(&mut self, log: &Log, io: &mut [u8], asst: usize, tools: core::ops::Range<usize>, after: u32) {
        // 有结果的那几个编号（原文），一行一个。
        let mut have: Vec<u8> = Vec::new();
        for t in tools.filter(|&t| log.entries()[t].kind == log::TOOL) {
            log.value(t, "id", io, &mut have);
            have.push(b'\n');
        }
        let (mut skel, mut id, api) = (Vec::new(), Vec::new(), self.walk.api);
        // 在 `calls` 的数组里；正在抄一个调用的编号。
        let (mut list, mut grab) = (false, false);
        log.scan(asst, io, &mut #[cold] |s, tok, used, first| {
            match (tok, s.depth()) {
                _ if grab => {
                    id.extend_from_slice(used);
                    grab = !(tok == Tok::End && s.depth() == 3);
                }
                (Tok::Value, 1) => list = s.key() == b"calls" && first == b'[',
                (Tok::Value, 2) if list => id.clear(),
                (Tok::Value, 3) if list && s.in_object() && s.key() == b"id" => grab = id.is_empty(),
                (Tok::End, 2) if list => {
                    let id: &[u8] = if id.is_empty() { b"\"\"" } else { &id };
                    if !have.split(|&b| b == b'\n').any(|h| h == id) {
                        let whole = api == Api::Anthropic;
                        if !whole || !skel.is_empty() {
                            skel.push(b',');
                        }
                        if whole {
                            skel.extend_from_slice(anthropic::RESULT_OPEN);
                            skel.extend_from_slice(anthropic::RESULT_BAD);
                        }
                        skel.extend_from_slice(api.tool(false, false));
                        if whole { anthropic::tame(id, true, true, &mut skel) } else { skel.extend_from_slice(id) }
                        skel.extend_from_slice(api.tool(true, false));
                        skel.extend_from_slice(prompt::NO_RESULT_RAW.as_bytes());
                        skel.extend_from_slice(b"\"}");
                    }
                }
                (Tok::End, 1) if list => return false,
                _ => {}
            }
            true
        });
        if !skel.is_empty() {
            self.inserts.push(Insert { after, run: u32::MAX, skel, cuts: Vec::new() });
        }
    }

    /// 一串工具结果里带图的（模型看得了图时）：图挪到这一串后面的一条 user 里，不然接在这一条结果里。
    #[cold]
    #[inline(never)]
    fn images(&mut self, log: &Log, io: &mut [u8], tools: core::ops::Range<usize>, after: u32) {
        let api = self.walk.api;
        let mut ins = Insert { after, run: u32::MAX, skel: Vec::new(), cuts: Vec::new() };
        if api == Api::Chat {
            ins.lit(&[",", chat::PARTS_OPEN, &api.part(TEXT)[1..], prompt::ATTACHMENTS_RAW, "\"}"]);
        }
        for t in tools.filter(|&t| pics::pictured(&log.entries()[t], log::TOOL)) {
            let (mut enc, all) = self.pictures(log, io, t);
            let Some(all) = json::root(&all) else { continue };
            all.each(&mut #[cold] |im| {
                if let Err(why) = ins.picture(log, im, ",", api) {
                    ins.lit(&[api.part(TEXT), &why, "\"}"]);
                }
            });
            if let Some(m) = enc.end() {
                // 只有图、没有字的：装字的那一块（`{"type":…,"text":"(no output)"}`）不要。这一行少写一截，停在它前面；头一张图前面的逗号
                // 换成空格。
                let block = match ins.skel.first_mut() {
                    Some(comma) if api != Api::Chat && enc.empty() => {
                        *comma = b' ';
                        api.tool(true, true).iter().rev().take_while(|b| **b != b'{').count() + "{\"}".len() + prompt::NO_OUTPUT_RAW.len()
                    }
                    _ => 0,
                };
                self.special.push((t as u32, m.enc - block as u32, 0));
            }
        }
        ins.put("]}");
        self.inserts.push(ins);
    }

    /// 人贴的图（第 `t` 行）：接在那句话后面，在同一条消息里，每张两头写着它的名字、存在哪。
    #[cold]
    #[inline(never)]
    fn pasted(&mut self, log: &Log, io: &mut [u8], t: usize) {
        if !self.vision {
            return self.known(log, io);
        }
        let ((mut enc, all), api) = (self.pictures(log, io, t), self.walk.api);
        let Some(m) = enc.end() else { return };
        // 它自己在这次请求里不算图，长度另记。
        self.special.push((t as u32, m.enc, 0));
        // 同一条消息里的都在前面那条回答后面。
        let run = replied(&log.entries()[..t]).map_or(0, #[cold] |i| i as u32 + 1);
        let mut ins = Insert { after: t as u32, run, skel: Vec::new(), cuts: Vec::new() };
        ins.skel.extend_from_slice(if m.flags & NL != 0 { b"" } else { api::NEWLINE });
        let Some(all) = json::root(&all) else { return };
        all.each(&mut #[cold] |im| {
            ins.put("<image");
            for key in ["name", "path"] {
                if let Some(v) = im.child(key).and_then(|v| v.as_str_raw()) {
                    ins.lit(&[" ", key, "=\\\"", v, "\\\""]);
                }
            }
            ins.put(">\\n");
            match ins.picture(log, im, "\"},", api) {
                Ok(()) => ins.put(api.part(TEXT)),
                Err(why) => ins.lit(&[&why, "\\n"]),
            }
            ins.put("</image>\\n");
        });
        self.inserts.push(ins);
    }

    /// 看不了图的：图换成占位的一句，索引里的长度就是照它算的。请求里读得到文字的几张，那一句短一截（[`Enc::told`]）。头一次来就把请求里带图的
    /// 几行都找出来。文字的那一行在发请求以前就写好了，所以以前发过的不会变；只有那时没有看成、后来看成了的变一次。写摘要的只到日志的
    /// 一半，后一半里写成的也算：它的前面要和平常的请求一样，缓存才用得上。
    #[lean]
    fn known(&mut self, log: &Log, io: &mut [u8]) {
        if self.pictured() {
            return;
        }
        let (entries, from, to) = (log.entries(), self.walk.i as usize, self.seen as usize);
        let told = pics::told(log, from, entries.len(), io);
        for t in from..to {
            let e = &entries[t];
            if !pics::shows(e) {
                continue;
            }
            let (mut raw, mut which, mut one) = (Vec::new(), 0u32, 1u32);
            if !told.is_empty() {
                log.value(t, "images", io, &mut raw);
            }
            if let Some(all) = json::root(&String::from_utf8_lossy(&raw)) {
                all.each(&mut #[cold] |im| {
                    let (blob, name) = pics::who(im);
                    which |= one * told.iter().any(#[cold] |t| entries[t.0].enc > 0 && pics::same(t, &blob, &name)) as u32;
                    one <<= 1;
                });
            }
            self.special.push((t as u32, e.enc.saturating_sub(which.count_ones() * prompt::IMAGE_UNSEEN as u32), which));
        }
    }

    /// 要写的第 `i` 行 `enc` 带着图、还没有动笔的，告诉它哪几张写成了文字。
    #[lean]
    fn tell(special: &[(u32, u32, u32)], i: u32, enc: &mut Enc) {
        if let Some(s) = special.iter().find(#[cold] |s| s.0 == i && enc.len() == 0) {
            enc.told(s.2);
        }
    }

    /// 第 `t` 行带着的图（`images` 那一格的原文），和走完了的这一行：它在这次请求里有多长。
    #[cold]
    #[inline(never)]
    fn pictures(&self, log: &Log, io: &mut [u8], t: usize) -> (Enc, String) {
        let (mut enc, mut raw) = (Enc::seen(log, t, self.walk.api), Vec::new());
        log.scan(t, io, &mut #[cold] |_, _, used, _| {
            enc.feed(used);
            true
        });
        log.value(t, "images", io, &mut raw);
        (enc, String::from_utf8(raw).unwrap_or_default())
    }
}

// 只有放图的走得到，写在这里和它们一起载入。
impl Api {
    /// 有图的一条里固定的字，第 `k` 样是 [`TEXT`]、[`IMAGE`]、[`BASE`]、[`IMAGE_END`]。
    #[inline(never)]
    #[cold]
    pub fn part(self, k: usize) -> &'static str {
        let all = match self {
            Api::Chat => chat::IMAGES,
            Api::Responses => responses::IMAGES,
            Api::Anthropic => anthropic::IMAGES,
        };
        crate::base::opt::nth(all, '\n', k)
    }
}

impl Insert {
    #[cold]
    fn put(&mut self, s: &str) {
        self.skel.extend_from_slice(s.as_bytes());
    }

    #[cold]
    fn lit(&mut self, parts: &[&str]) {
        parts.iter().for_each(#[cold] |p| self.put(p));
    }

    /// 接上日志里记着的一张图，前面先写 `before`。发不了的（见 [`pics::sent`]）什么都不写，交回换成的那一句。
    #[cold]
    #[inline(never)]
    fn picture(&mut self, log: &Log, im: json::Raw, before: &str, api: Api) -> Result<(), String> {
        let (path, size) = pics::sent(log, im)?;
        let mime = im.child("type").and_then(|v| v.as_str_raw()).unwrap_or("");
        self.lit(&[before, api.part(IMAGE), mime, api.part(BASE)]);
        self.cuts.push(Cut { at: self.skel.len() as u32, path, size });
        self.put(api.part(IMAGE_END));
        Ok(())
    }
}

impl Plan {
    /// 请求体一共多少字节。
    pub fn len(&self) -> u64 {
        self.total
    }
}

/// `s` 从 `at` 起至多 `max` 个字节的一截到哪为止（不切在一个字中间）。
fn piece(s: &str, at: usize, max: usize) -> usize {
    let mut end = s.len().min(at + max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    end
}

/// 一次 `drive` 期间借着日志的请求体。读够了 `request.send_kb`、或者接下去的还在硬盘上，就先发读到的，下一次 `drive` 接着来。
pub struct Body<'a> {
    plan: &'a mut Plan,
    log: &'a Log,
    pub win: Win,
}

impl Body<'_> {
    pub fn new<'a>(plan: &'a mut Plan, log: &'a Log) -> Body<'a> {
        Body { plan, log, win: Win::new() }
    }
}

/// [`Plan::show`] 一次写多少字节。
const PIECE: usize = 16 << 10;

/// 借来的读缓冲里现在是日志文件从 `at` 起的 `n` 个字节。
pub struct Win {
    at: u64,
    n: usize,
    /// 这一次还读多少字节。
    pub left: usize,
    /// 接下去的还在硬盘上：过一会儿再来。
    pub wait: bool,
}

impl Win {
    fn new() -> Win {
        // 一次读满 `Core::io`（8160 字节），照整块的 1024 算会每次多读一块。
        Win { at: 0, n: 0, left: opt::SEND_KB.get() as usize * 1020, wait: false }
    }

    /// 日志文件里从 `at` 起的至多 `max` 个字节：`io` 里有就不读盘；读的时候读满一块，紧跟着的几行接着用。这一次读不了了的是 `None`。
    fn get<'a>(&mut self, log: &Log, io: &'a mut [u8], at: u64, max: usize) -> Option<&'a [u8]> {
        if at < self.at || at >= self.at + self.n as u64 {
            (self.at, self.n) = (at, 0);
            if self.left == 0 {
                return None;
            }
            let got = log.read_now(at, io, true);
            self.wait = got.is_none();
            self.n = got?;
            self.left = self.left.saturating_sub(self.n);
        }
        let from = (at - self.at) as usize;
        Some(&io[from..self.n][..max.min(self.n - from)])
    }
}

/// 给清单读一块；这一次读不了了的是 false。
#[lean]
fn pull(list: &mut List, log: &Log, win: &mut Win, io: &mut [u8]) -> bool {
    let Some((row, off)) = list.want(log) else { return true };
    let left = log.line_len(row).saturating_sub(off as usize);
    let Some(b) = win.get(log, io, log.entries()[row].off + off as u64, left.min(list::FEED)) else { return false };
    list.feed(log, b);
    true
}

/// 空走一遍，数检查点有多长（[`List::made`]）：一次至多读 `request.send_kb`。数完了是 `None`；没有的交回这一次有没有进展，没有的是
/// 在等硬盘。
#[lean]
pub fn tally(list: &mut List, log: &Log, io: &mut [u8]) -> Option<bool> {
    let (mut win, mut out) = (Win::new(), Vec::new());
    let had = win.left;
    while !list.over() {
        if !pull(list, log, &mut win, io) {
            return Some(win.left < had);
        }
        list.give(usize::MAX, &mut out);
        out.clear();
    }
    None
}

/// 换了接口、换了一家，日志重数一遍：工具结果只有固定的字不一样，一次改完；人的话一样；回答一条一条重读。
pub struct Recount {
    i: usize,
    off: usize,
    m: Enc,
    /// 第几行以前的思考不带。
    bare: usize,
    /// 数完了，索引就是照它数的。
    pub how: How,
}

impl Recount {
    /// 原来是照 `from` 那种接口数的。第 `bare` 行以前的思考一个都不带。
    #[lean]
    pub fn new(log: &mut Log, from: Api, how: How, bare: usize) -> Box<Recount> {
        let fixed = |api: Api| (api.tool(false, false).len() + api.tool(true, false).len()) as u32;
        for e in log.entries_mut().iter_mut().filter(|e| e.kind == log::TOOL && e.enc > 0) {
            e.enc = e.enc - fixed(from) + fixed(how.api);
        }
        Box::new(Recount { i: 0, off: 0, m: Enc::by(&How { unsealed: bare > 0, ..how.clone() }), bare, how })
    }
}

/// 往下数一截：一次至多读 `request.send_kb`。交回的同 [`tally`]。
#[lean]
pub fn recount(r: &mut Recount, log: &mut Log, io: &mut [u8]) -> Option<bool> {
    let mut win = Win::new();
    let had = win.left;
    while let Some(e) = log.entries().get(r.i) {
        if (r.i, r.off) == (r.bare, 0) {
            r.m = Enc::by(&r.how);
        }
        if e.kind == log::ASSISTANT {
            if r.off == 0 {
                r.m.start(log::ASSISTANT);
            }
            let left = log.line_len(r.i).saturating_sub(r.off);
            let b = if left > 0 { win.get(log, io, e.off + r.off as u64, left) } else { Some(&b""[..]) };
            let Some(b) = b else { return Some(win.left < had) };
            r.m.feed(b);
            r.off += b.len();
            if !b.is_empty() {
                continue;
            }
            // 走完了；读不到的也到这里，它进不了请求。
            let (e, m) = (&mut log.entries_mut()[r.i], r.m.end().unwrap_or_default());
            (e.enc, e.n, e.flags) = (m.enc, m.n, m.flags);
        }
        (r.i, r.off) = (r.i + 1, 0);
    }
    None
}

/// 长度已经报出去了，出来的比它短 `short` 个字节（读不到、被人改了）：拿空格补齐，请求多半会被拒，但不会卡住连接。补过的记进 `holes`。交回补完了没有。
fn pad(short: usize, off: &mut usize, holes: &mut bool, buf: &mut Vec<u8>) -> bool {
    *holes |= short > 0;
    let n = (short - *off).min(room(buf));
    buf.resize(buf.len() + n, b' ');
    *off += n;
    *off == short
}

fn copy(src: &[u8], off: &mut usize, room: usize, buf: &mut Vec<u8>) -> bool {
    let n = (src.len() - *off).min(room);
    buf.extend_from_slice(&src[*off..*off + n]);
    *off += n;
    *off == src.len()
}

impl BodySource for Body<'_> {
    fn fill(&mut self, io: &mut [u8], buf: &mut Vec<u8>) -> bool {
        loop {
            if self.plan.at == self.plan.items.len() {
                let p = &mut *self.plan;
                p.at = 0;
                if !p.walk.next(self.log.entries(), p.seen, &p.inserts, !p.system.is_empty(), &mut p.items) {
                    return false;
                }
                continue;
            }
            let room = room(buf);
            if room <= api::LIT {
                return true;
            }
            let p = &mut *self.plan;
            let item = p.items[p.at];
            let done = match item {
                Item::Lit(l) => copy(l, &mut p.off, room, buf),
                Item::Told(k) => {
                    // 剩的地方比 `api::LIT` 多，一个数写得下。
                    fmt::u64(p.told[k] as u64, buf);
                    true
                }
                Item::Head => copy(&p.head, &mut p.off, room, buf),
                Item::System => {
                    // 一个字节转义以后至多变成六个。
                    let end = piece(&p.system, p.off, room / 6);
                    json::esc_inner(&p.system[p.off..end], buf);
                    p.off = end;
                    end == p.system.len()
                }
                Item::List => {
                    let Some(list) = &mut p.old else { return false };
                    let want = list.fold.len;
                    // 多出来的不发，少的补齐，同下面的一行。
                    while list.give((want - list.made).min(http::room(buf) as u64) as usize, buf) && !list.over() {
                        if !pull(list, self.log, &mut self.win, io) {
                            return true;
                        }
                    }
                    let done = list.made == want || list.over() && pad((want - list.made) as usize, &mut p.off, &mut p.holes, buf);
                    if done {
                        p.old = None;
                    }
                    done
                }
                Item::Note(j) => {
                    if p.off == 0 {
                        p.note.clear();
                        prompt::log_damaged(j as u64 + 1, &mut p.note);
                    }
                    copy(&p.note, &mut p.off, room, buf)
                }
                Item::Tail => copy(&p.tail, &mut p.off, room, buf),
                #[cfg(feature = "agent")]
                Item::Kit(k, args) => {
                    let def = &p.walk.kit[k as usize];
                    copy(if args { def.schema.as_bytes() } else { &def.head }, &mut p.off, room, buf)
                }
                Item::Skel(k, a, b) => copy(&p.inserts[k as usize].skel[a as usize..b as usize], &mut p.off, room, buf),
                Item::Line(i) => {
                    let want = p.line_enc(self.log.entries(), i);
                    let (start, len) = (self.log.entries()[i as usize].off, self.log.line_len(i as usize) as u64);
                    let enc = p.enc.get_or_insert_with(|| Enc::write(self.log, i as usize, p.walk.api, p.vision, p.always));
                    if !p.special.is_empty() {
                        Plan::tell(&p.special, i, enc);
                    }
                    let ended = loop {
                        // 已经补了空格的，后来又读得到了也不接着写：补多长是照那时缺多少算的。
                        if enc.done() || p.off > 0 {
                            break true;
                        }
                        if http::room(buf) <= api::LIT {
                            break false;
                        }
                        let (pos, made) = (enc.pos() as u64, enc.len());
                        let Some(b) = self.win.get(self.log, io, start + pos, len.saturating_sub(pos) as usize) else { return true };
                        enc.encode(b, buf);
                        // 长度已经报出去了：这一行刚被人改长了的，多出来的不发。
                        buf.truncate(buf.len() - (enc.len() - made).min(enc.len().saturating_sub(want)) as usize);
                        // 一步都没走：这一行读不到了。
                        if (enc.pos() as u64, enc.len()) == (pos, made) && !enc.done() {
                            break true;
                        }
                    };
                    ended && pad(want.saturating_sub(enc.len()) as usize, &mut p.off, &mut p.holes, buf)
                }
                Item::File(..) if p.bare => true,
                Item::File(k, c) => {
                    let cut = &p.inserts[k as usize].cuts[c as usize];
                    if p.off == 0 {
                        p.file = File::open(&cut.path).ok();
                        p.left = cut.size;
                        p.off = 1;
                    }
                    self.win.n = 0;
                    if self.win.left == 0 {
                        return true;
                    }
                    // 一次读 3 的整数倍，只有最后一段带补位。文件在数长度以后变短了的拿零补（长度已经报出去了）。
                    let want = (p.left.min(io.len() as u64 / 3 * 3) as usize).min(room / 4 * 3);
                    let mut got = 0;
                    while got < want {
                        match p.file.as_ref().map(|f| fsx::read_some(f, &mut io[got..want], cut.size - p.left + got as u64, false, true)) {
                            Some(Ok(n)) if n > 0 => got += n,
                            // 后面的还在硬盘上：先发读到的，留下凑不满 3 个的零头，下一次从它读起。
                            Some(Err(e)) if e.kind() == ErrorKind::WouldBlock => {
                                got -= got % 3;
                                self.win.wait = true;
                                break;
                            }
                            _ => {
                                io[got..want].fill(0);
                                got = want;
                            }
                        }
                    }
                    fmt::base64(&io[..got], buf);
                    self.win.left = self.win.left.saturating_sub(got);
                    p.left -= got as u64;
                    if self.win.wait {
                        return true;
                    }
                    if p.left == 0 {
                        p.file = None;
                    }
                    p.left == 0
                }
            };
            if done {
                p.at += 1;
                p.off = 0;
                p.enc = None;
            }
        }
    }
}

#[cfg(test)]
#[path = "body_tests.rs"]
mod tests;
