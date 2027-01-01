//! 除了 chat 的几种接口，一条回答怎么数、怎么写。
//!
//! 它在请求里是好几项，先后也和日志里的不一样，跟着日志一个字节一个字节地走（[`super::Enc`]）排不出来。写的时候先扫一遍，只记下
//! 要的几样在这一行的哪里（[`Cells`]，固定的几格），排成几截（[`Seg`]），再照着抄。`kept`、`calls` 一次只看一项，有几十项的也只占
//! 这几格。一项长什么样由各种接口自己排，数和写排的是同一份，长度就对得上。

use crate::base::json::{self, Tok};
use crate::base::opt::index;
use crate::core::log::{self, Meta};
use crate::net::http;

use super::enc::{BAD, DONE, FROM, LIT, NO_TEXT, RUN};
use super::sse::Call;
use super::{anthropic, responses, Api, How};

/// 索引项的 `flags`：思考带得回去。占的是 chat 记「思考从哪一格来」的那两位，chat 用不到这个值。
pub const OWN: u8 = 3 * FROM;
/// 索引项的 `flags`：responses 的，没有 `phase` 的话补上（[`responses::MARK`]）。
const NOTE: u8 = 1;
/// 索引项的 `flags`：responses 的，思考带不回去，回答还是照 `kept` 一段一段写，每一段带着自己的 `phase`。和工具结果的「带着图」是同一位，各用各的。
const PHASED: u8 = 2;

/// 要找的几样，下标就是格子的编号：最外层的；`kept` 里面的；一项里面的（那里的 `text`、`reasoning` 是这一项占它们多长）。扫描器只留键的
/// 头 16 个字节。
const NAMES: &str = "text\nreasoning\ncalls\nkept\nmodel\nfamily\nitems\nid\nname\nargs\nencrypted_conten\nphase\nraw\n";
/// anthropic 的：同一格在它那里叫别的名字，还多两样。
const BLOCKS: &str = "text\nreasoning\ncalls\nkept\nmodel\nfamily\nblocks\nid\nname\nargs\nsignature\nredacted\nraw\ncall\nthinking\n";
pub const TEXT: usize = 0;
pub const THOUGHT: usize = 1;
const CALLS: usize = 2;
const KEPT: usize = 3;
const MODEL: usize = 4;
const FAMILY: usize = 5;
const ITEMS: usize = 6;
pub const ID: usize = 7;
pub const NAME: usize = 8;
pub const ARGS: usize = 9;
pub const SEAL: usize = 10;
pub const PHASE: usize = 11;
pub const REDACTED: usize = PHASE;
/// 这一项的思考在日志里占多少个字节（原文，带着转义）；第几个调用；回答开始以后才想的，字就写在这一项里。
const RAW: usize = 12;
const NTH: usize = 13;
pub const LATE: usize = 14;
const NONE: usize = 15;

/// 一项里面写成一个数的几样。
fn is_number(k: usize) -> bool {
    matches!(k, TEXT | THOUGHT | RAW | NTH)
}

/// 一样东西的原文从这一行的第几个字节起、多长；没有的是两个 0。
pub type Span = (u32, u32);
pub type Cells = [Span; NONE];

/// 请求里的一截。
#[derive(Clone, Copy)]
pub enum Seg {
    Lit(&'static [u8]),
    Raw(Span),
    /// 回答、思考（[`TEXT`]、[`THOUGHT`]）里接下去的这么多个字节，照 [`Units`] 数。
    Next(usize, u32),
    /// 调用的编号，见 [`anthropic::tame`]。
    Id(Span),
    /// 调用的参数（不带引号），见 [`anthropic::Peel`]；解出来多长。
    Args(Span, u32),
    /// 不写什么，只给数的时候看：上面这一项思考的原文多长，没有记的是 [`UNTOLD`]，比哪一行都长。
    Mark(u32),
}

const UNTOLD: u32 = u32::MAX;

/// 一段 JSON 字符串的内容解掉转义以后有多长，可以分几块喂。代理对的前一半先当落单的算 3，紧跟着来了后一半再加 1：从哪里切开都一样。
#[derive(Clone, Default)]
pub struct Units {
    pub n: u32,
    /// 在转义里：过了反斜杠是 1，`\u` 的四位是 2 到 5。
    at: u8,
    hex: u16,
    half: bool,
}

impl Units {
    #[cold]
    #[inline(never)]
    pub fn feed(&mut self, b: &[u8]) {
        for &b in b {
            match self.at {
                0 if b == b'\\' => self.at = 1,
                1 if b == b'u' => (self.at, self.hex) = (2, 0),
                2..=5 => {
                    self.hex = self.hex << 4 | (b as char).to_digit(16).unwrap_or(0) as u16;
                    self.at += 1;
                    if self.at == 6 {
                        self.n += match self.hex {
                            0..=0x7F => 1,
                            0x80..=0x7FF => 2,
                            0xDC00..=0xDFFF if self.half => 1,
                            _ => 3,
                        };
                        (self.at, self.half) = (0, matches!(self.hex, 0xD800..=0xDBFF));
                    }
                }
                _ => (self.at, self.half, self.n) = (0, false, self.n + 1),
            }
        }
    }
}

/// 几截里不算 [`Seg::Next`] 的，一共多长。
#[cold]
#[inline(never)]
fn fixed(segs: &[Seg]) -> u32 {
    segs.iter().map(|s| if let Seg::Lit(l) = s { l.len() as u32 } else if let Seg::Raw(s) = s { s.1 } else { 0 }).sum()
}

/// 在看哪里：最外层；`kept` 里面；`kept` 的一项；一个调用；（写的时候）都排完了。
const TOP: u8 = 0;
const INSIDE: u8 = 1;
const ITEM: u8 = 2;
const CALL: u8 = 3;
const OVER: u8 = 4;

#[derive(Default)]
pub struct Row {
    how: How,
    count: bool,
    /// 写的时候：照 `kept` 一项一项写。
    own: bool,
    /// anthropic 正在看的一个调用的参数：解掉一层转义；解出来的是不是一个对象、多长。
    peel: anthropic::Peel,
    args: Call,
    size: u32,
    st: u8,
    place: u8,
    pos: u32,
    len: u32,
    scan: json::Scan,
    /// 最外层和 `kept` 里面的几样；正在看的一项里的几样。
    cells: [Cells; 2],
    /// 正在走的值：在哪一组、是哪一样（[`NONE`] 是不要的）。
    group: usize,
    hold: usize,
    /// 正在看的一项占思考、回答的多长（或者它是第几个调用）、[`RAW`]；到它为止的几项一共占多长（回答、思考）。
    n: [u32; 2],
    sum: [u32; 2],
    /// 走过的回答、思考有多长。
    units: [Units; 2],
    /// 排好的几截。前 `ready` 截定下要写了，后面的是还没有东西跟着的思考：排在最后的思考对方不收，等来了字、调用才写，等不到的不要。
    segs: Vec<Seg>,
    ready: usize,
    /// 少写了一样东西：排在它后面的思考盖着它，都不带。
    hole: bool,

    // 写的时候用的：
    /// 写到第几截、它的第几个字节；排好的写完了从哪里接着找；接着找的是数组里的下一项。
    at: usize,
    off: u32,
    then: u32,
    skip: bool,
    /// 回答、思考抄到哪里。
    from: [u32; 2],
    /// 下一个调用从哪里找；写完插在 `kept` 中间的这一个，回到哪里。
    call: u32,
    back: u32,

    // 数的时候用的：
    /// `family`、`model` 对上了几个字节；对上了几样。
    same: usize,
    mine: u8,
    /// `kept` 的各项（不算思考和回答的字）、各个调用一共多长。
    kept: u32,
    calls: u32,
    /// 其中回答的几段一共多长：思考带不回去的（[`PHASED`]）只写它们。
    said: u32,
    /// `kept` 里没有 `phase` 的话有几段。
    bare: u32,
    /// 带回去的几项思考的原文一共多长，其中有一项没有记的就加到最大；不带的几项里有没有占着字的。
    raw: u32,
    cut: bool,
    /// `kept` 里说到了几个调用；它和这一行别的地方对不上。
    called: u32,
    odd: bool,
    ink: log::Ink,
    pub meta: Meta,
}

impl Row {
    #[cold]
    #[inline(never)]
    pub fn count(how: &How) -> Box<Row> {
        Box::new(Row { how: how.clone(), count: true, hold: NONE, ..Row::default() })
    }

    /// `flags` 是数的时候定的：思考带不带得回去（[`OWN`]、[`PHASED`]），补不补 `phase`（[`NOTE`]），有没有不是空白的字。
    #[cold]
    #[inline(never)]
    pub fn write(api: Api, flags: u8) -> Box<Row> {
        let unsealed = flags & PHASED != 0;
        let how = How { api, who: None, commentary: flags & NOTE != 0, unsealed };
        let mut row = Row { how, own: unsealed || flags & OWN == OWN, hold: NONE, ..Row::default() };
        row.ink.any = flags & log::INKED != 0;
        Box::new(row)
    }

    /// 同 [`super::Enc::encode`]，交回下一块要从哪里喂、出了多少、走到了哪一步。
    #[cold]
    #[inline(never)]
    pub fn encode(&mut self, b: &[u8], out: &mut Vec<u8>) -> (u32, u32, u8) {
        let from = self.pos;
        // 要的不在手里这一块里的（换了地方），回去再要。
        while (self.count || self.st == RUN)
            && let Some(b) = b.get(self.pos.wrapping_sub(from) as usize..)
            && match (self.count, self.at < self.ready) {
                (true, _) => self.tally(b),
                (_, true) => self.put(b, out),
                _ => self.look(b),
            }
        {}
        (self.pos, self.len, self.st)
    }

    /// 扫描器走一步；正在走的值是要的，就看着它。
    #[cold]
    #[inline(never)]
    fn step(&mut self, b: &[u8]) -> (usize, Tok) {
        let (n, tok) = self.scan.next(b);
        let (used, k, last, messages) = (&b[..n], self.hold, tok == Tok::End, self.messages());
        self.pos += n as u32;
        if k == NONE {
            return (n, tok);
        }
        let cell = &mut self.cells[self.group][k];
        if self.group == 1 && is_number(k) {
            let n = &mut self.n[(k == RAW) as usize];
            used.iter().filter(|b| b.is_ascii_digit()).for_each(|b| *n = n.saturating_mul(10).saturating_add((b - b'0') as u32));
        } else if self.count && k <= THOUGHT && n > 0 {
            // 两头的引号不算。
            let inner = &used[(self.pos - n as u32 == cell.0) as usize..n - last as usize];
            self.units[k].feed(inner);
            if k == TEXT {
                self.ink.feed(inner);
            } else {
                self.meta.flags |= log::THOUGHT * !inner.is_empty() as u8;
                // 排在一行最前面的思考：记下它末尾的那个引号在哪。
                if last && cell.0 + 1 == log::THOUGHT_AT {
                    log::note(&mut self.meta.parts, self.pos - 1, 0);
                }
            }
        } else if self.count && matches!(k, FAMILY | MODEL) {
            let want = if k == MODEL { self.how.who.as_deref().unwrap_or("\n") } else if messages { anthropic::FAMILY } else { responses::FAMILY }.as_bytes();
            let left = &want[self.same.min(want.len())..];
            let n = left.len().min(n);
            self.same = if left[..n] == used[..n] { self.same + n } else { usize::MAX };
            self.mine += (last && self.same == want.len()) as u8;
        } else if k == ARGS && messages {
            let inner = &used[(self.pos - n as u32 == cell.0 && n > 0) as usize..n - last as usize];
            let mut out = Vec::with_capacity(1024);
            for b in inner.chunks(1024) {
                self.peel.feed(b, &mut out);
                self.args.watch(&out);
                self.size += out.len() as u32;
                out.clear();
            }
        }
        if last {
            (cell.1, self.hold) = (self.pos - cell.0, NONE);
        }
        (n, tok)
    }

    /// 走到了对象里的一个值，头一个字节是 `first`：在第 `group` 组的 `part` 里的，记下它从哪里起。重名的认头一个，不是该有的样子的不算。
    #[cold]
    #[inline(never)]
    fn open(&mut self, group: usize, part: core::ops::Range<usize>, first: u8) -> usize {
        let name = core::str::from_utf8(self.scan.key()).unwrap_or("");
        let known = index(if self.messages() { BLOCKS } else { NAMES }, b'\n', name).filter(|&k| self.scan.in_object() && (part.contains(&k) || group == 1 && is_number(k)));
        let Some(k) = known.filter(|&k| self.cells[group][k].0 == 0) else { return NONE };
        let want = match k {
            CALLS | ITEMS => b'[',
            KEPT => b'{',
            _ if group == 1 && is_number(k) && first.is_ascii_digit() => first,
            _ => b'"',
        };
        if first != want {
            return NONE;
        }
        // anthropic 的 `kept` 怎么排，要看有没有字、有没有调用：它们排在 `kept` 后面的，数的时候还不知道。
        self.odd |= self.messages() && self.cells[0][KEPT].0 > 0 && group == 0 && matches!(k, TEXT | CALLS);
        self.cells[group][k].0 = self.pos;
        if !matches!(k, CALLS | ITEMS | KEPT) {
            (self.group, self.hold, self.same) = (group, k, 0);
        }
        k
    }

    #[cold]
    fn messages(&self) -> bool {
        self.how.api == Api::Anthropic
    }

    /// 看完了一项：排成几截。交回真的是 `kept` 说这里有一个调用。
    #[cold]
    #[inline(never)]
    fn lay(&mut self) -> bool {
        let (messages, ink, mark, bald) = (self.messages(), self.ink.any, !self.count && self.how.commentary, self.how.unsealed);
        let Row { cells: [top, c], segs, args, n: [n, raw], called, odd, hole, said, bare, .. } = self;
        let had = segs.len();
        let nth = messages && self.place == ITEM && c[NTH].1 > 0;
        // 来了字、调用：等着的思考可以写了。
        let firm = match (self.place, messages) {
            (CALL, false) => {
                responses::call(c, segs);
                true
            }
            (CALL, true) => {
                // 不是一个对象的，它写成 `{}`。
                args.settle();
                anthropic::call(c, Some(self.size).filter(|_| args.args.is_empty() && !args.scan.flaw && self.peel.num != anthropic::WRONG), segs);
                true
            }
            _ if nth => {
                *odd |= n != called;
                *called += 1;
                // 断了的回答不留调用。
                *hole |= top[CALLS].0 == 0;
                top[CALLS].0 > 0
            }
            _ => {
                let text = c[TEXT].1 > 0;
                if messages {
                    anthropic::item(c, *n, ink, segs);
                    *hole |= segs.len() == had;
                } else if text || !bald {
                    responses::item(c, *n, mark, segs);
                }
                *said += if text { fixed(&segs[had..]) } else { 0 };
                *bare += (text && *n > 0 && c[PHASE].1 == 0) as u32;
                if !text && segs.len() > had {
                    segs.push(Seg::Mark(if c[RAW].1 > 0 || *n == 0 { *raw } else { UNTOLD }));
                }
                text && segs.len() > had
            }
        };
        (*c, self.n, self.peel, self.args, self.size) = Default::default();
        if firm {
            self.ready = self.segs.len();
        } else if self.hole {
            self.forgo(had);
        }
        nth && firm
    }

    /// 从第 `from` 截起的几项思考不带。
    #[cold]
    fn forgo(&mut self, from: usize) {
        for s in &self.segs[from..] {
            if let (true, &Seg::Next(k, n)) = (self.count, s) {
                (self.cut, self.sum[k]) = (true, self.sum[k].saturating_add(n));
            }
        }
        self.segs.truncate(from);
    }

    /// 定下的几截，从第 `from` 截起的用过了。
    #[cold]
    fn shift(&mut self, from: usize) {
        self.segs.copy_within(self.ready.., from);
        self.segs.truncate(self.segs.len() - self.ready + from);
        self.ready = 0;
    }

    /// 回答的字，一整段。
    #[cold]
    fn said(&mut self) {
        let text = self.cells[0][TEXT];
        if !self.messages() {
            responses::said(text, self.how.commentary, &mut self.segs);
        } else if self.ink.any {
            anthropic::said(text, &mut self.segs);
        }
        self.ready = self.segs.len();
    }

    /// `kept` 里没有说到的半句话（断在那里了），排在最后。
    #[cold]
    fn rest(&mut self, text: Span) {
        let (text, had) = (Seg::Raw(text), self.segs.len());
        if self.messages() { anthropic::words(text, &mut self.segs) } else { responses::words((0, 0), self.how.commentary, text, &mut self.segs) }
        self.said += fixed(&self.segs[had..]);
        self.ready = self.segs.len();
    }

    /// 数：走一步，走完了这一块的是 false。
    #[cold]
    #[inline(never)]
    fn tally(&mut self, b: &[u8]) -> bool {
        let (n, tok) = self.step(b);
        let first = *b.get(n).unwrap_or(&0);
        // 一项在第几层。
        let item = match self.place {
            CALL => 2,
            ITEM => 3,
            _ => u8::MAX,
        };
        match (tok, self.scan.depth()) {
            (Tok::More, _) => return n > 0,
            (Tok::Bad, _) => self.st = BAD,
            (Tok::Value, 1) => {
                self.place = match self.open(0, TEXT..FAMILY, first) {
                    CALLS => CALL,
                    KEPT => INSIDE,
                    _ => TOP,
                }
            }
            (Tok::Value, 2) if matches!(self.place, INSIDE | ITEM) => self.place = if self.open(0, FAMILY..ID, first) == ITEMS { ITEM } else { INSIDE },
            (Tok::Value, d) if d == item => {
                if d == 2 {
                    self.meta.n += 1;
                    log::note(&mut self.meta.parts, self.pos, self.meta.n);
                }
            }
            (Tok::Value, d) if d == item.wrapping_add(1) => drop(self.open(1, ID..NONE, first)),
            (Tok::End, 0) => self.end(),
            (Tok::End, d) if d == item => {
                let had = self.segs.len();
                self.lay();
                let n = self.add(if d == 2 { had } else { 0 });
                *if d == 2 { &mut self.calls } else { &mut self.kept } += n;
            }
            _ => {}
        }
        self.st != BAD
    }

    /// 定下的几截，从第 `from` 截起有多长；思考和回答的字只记下说的是多长。
    #[cold]
    #[inline(never)]
    fn add(&mut self, from: usize) -> u32 {
        let mut all = 0;
        for &s in &self.segs[from..self.ready] {
            all += match s {
                Seg::Lit(l) => l.len() as u32,
                Seg::Raw(s) | Seg::Id(s) => s.1,
                Seg::Args(_, n) => n,
                Seg::Next(k, n) => {
                    self.sum[k] = self.sum[k].saturating_add(n);
                    0
                }
                Seg::Mark(n) => {
                    self.raw = self.raw.saturating_add(n);
                    0
                }
            };
        }
        self.shift(from);
        all
    }

    /// 一行走完了，定下长度。`kept` 和真有的对不上的当没有。
    #[cold]
    #[inline(never)]
    fn end(&mut self) {
        let [text, thought, ..] = self.cells[0];
        let whole = self.messages();
        // 有没有字要写：全是空白的 anthropic 不收。
        let (had, heard) = (self.units.each_ref().map(|u| u.n), !whole || self.ink.any);
        // 后面没有调用的，不是过渡的一句。调用可能排在 `kept` 后面，走完了才知道有没有。
        self.how.commentary &= self.meta.n > 0;
        // 等着的几项思考：后面还有半句话的、（responses）还有调用的，写；没有的不带。
        if heard && had[TEXT] > self.sum[TEXT] {
            self.rest((0, 0));
        } else if !whole && self.meta.n > 0 {
            self.ready = self.segs.len();
        }
        self.forgo(self.ready);
        self.kept += self.add(0);
        self.odd |= whole && self.meta.n > 0 && self.called != self.meta.n as u32;
        // 各项说的长度加起来该是真有的那么多。真有的多出一截，是断在那里了，哪一项都没有说到它；思考多出来的、不带的，原文多长要有记的才知道。
        let words = !heard || self.sum[TEXT] <= had[TEXT];
        let full = !self.cut && self.sum[THOUGHT] == had[THOUGHT];
        let part = self.sum[THOUGHT] <= had[THOUGHT] && self.raw <= thought.1;
        let fit = self.cells[0][ITEMS].0 > 0 && self.mine == 2 && !self.odd && words;
        let own = fit && self.kept > 0 && !self.how.unsealed && (full || part);
        // 官方要每一段话留着自己的 `phase`，它和密文、密钥都没有关系。
        let phased = fit && !own && !whole && self.said > 0;
        let mut all = self.calls;
        if own || phased {
            all += if phased { self.said } else { self.kept + if full { thought.1.saturating_sub(2) } else { self.raw } };
            all += if heard { text.1.saturating_sub(2) } else { 0 };
            all += if self.how.commentary { self.bare * responses::MARK } else { 0 };
        } else {
            self.said();
            all += self.add(0);
        }
        // 头一项前面的逗号由拼请求的一方写。
        self.meta.enc = all - (all > 0) as u32;
        // 同 [`super::Enc`] 的：抄进请求会不合法的算坏行。
        self.st = if self.scan.flaw { BAD } else { DONE };
        self.meta.flags |= if own { OWN } else { log::KEPT * (self.cells[0][KEPT].0 > 0) as u8 | PHASED * phased as u8 } | NO_TEXT * (text.1 == 0) as u8 | log::INKED * self.ink.any as u8 | NOTE * self.how.commentary as u8;
    }

    /// 写：往下找一步，要更多的字节才走得动的是 false。
    #[cold]
    #[inline(never)]
    fn look(&mut self, b: &[u8]) -> bool {
        if self.skip {
            // 扫描器从一项的头一个字节起看，两项中间的归这里走。
            let n = b.iter().position(|c| !matches!(c, b',' | b' ' | b'\t' | b'\r')).unwrap_or(b.len());
            self.pos += n as u32;
            match b.get(n) {
                None => return n > 0,
                Some(b']') => self.turn(),
                _ => self.skip = false,
            }
        } else {
            let (n, tok) = self.step(b);
            match (tok, self.scan.depth()) {
                (Tok::More, _) => return n > 0,
                (Tok::Bad, _) => self.st = BAD,
                (Tok::Value, 1) => {
                    let (group, part) = match self.place {
                        TOP => (0, TEXT..FAMILY),
                        INSIDE => (0, FAMILY..ID),
                        _ => (1, ID..NONE),
                    };
                    self.open(group, part, b[n]);
                }
                (Tok::End, 0) => self.turn(),
                _ => {}
            }
        }
        true
    }

    /// 写：这一处看完了（`skip` 是数组到头了），定下排什么、接着看哪里。
    #[cold]
    #[inline(never)]
    fn turn(&mut self) {
        let top = self.cells[0];
        let list = |k: usize| top[k].0 + 1;
        let (calls, items, kept) = (list(CALLS), list(ITEMS), top[KEPT].0);
        let end = if calls > 1 { (CALL, calls) } else { (OVER, 0) };
        (self.place, self.then) = match self.place {
            TOP => {
                (self.from, self.call) = ([list(TEXT), list(THOUGHT)], calls);
                if self.own {
                    (INSIDE, kept)
                } else {
                    self.said();
                    end
                }
            }
            INSIDE => (ITEM, items),
            // 插在中间的一个调用写完了：接着看 `kept`。
            CALL if self.back > 0 => {
                if !self.skip {
                    self.lay();
                    self.call = self.pos;
                }
                (ITEM, core::mem::take(&mut self.back))
            }
            ITEM if self.skip => {
                let (from, over, whole) = (self.from[TEXT], top[TEXT].0 + top[TEXT].1, self.messages());
                if (!whole || self.ink.any) && from + 1 < over {
                    self.rest((from, over - 1 - from));
                }
                if whole { (OVER, 0) } else { end }
            }
            CALL if self.skip => (OVER, 0),
            place => {
                if self.lay() {
                    self.back = self.pos;
                    (CALL, self.call)
                } else {
                    (place, self.pos)
                }
            }
        };
        (self.scan, self.skip) = (json::Scan::default(), matches!(self.place, ITEM | CALL));
        self.next();
    }

    /// 写：定下的都写完了的，接着找，或者整行到此为止。
    #[cold]
    fn next(&mut self) {
        if self.at == self.ready {
            self.shift(0);
            (self.at, self.pos) = (0, self.then);
            self.st = if self.place == OVER { DONE } else { RUN };
        }
    }

    /// 写：往外接一截里的一段，放不下了、手里的抄完了的是 false。
    #[cold]
    #[inline(never)]
    fn put(&mut self, b: &[u8], out: &mut Vec<u8>) -> bool {
        let room = http::room(out);
        if room <= LIT {
            return false;
        }
        let seg = self.segs[self.at];
        let from = match seg {
            Seg::Lit(_) | Seg::Mark(_) => self.pos,
            Seg::Raw((at, _)) | Seg::Id((at, _)) | Seg::Args((at, _), _) => at + self.off,
            Seg::Next(k, _) => self.from[k],
        };
        if self.pos != from {
            self.pos = from;
            return true;
        }
        let b = &b[..b.len().min(room - LIT)];
        let mut n = 0;
        let done = match seg {
            Seg::Lit(l) => {
                let l = &l[(self.len == 0) as usize..];
                out.extend_from_slice(l);
                self.len += l.len() as u32;
                true
            }
            Seg::Mark(_) => true,
            Seg::Raw((_, all)) | Seg::Id((_, all)) | Seg::Args((_, all), _) => {
                n = b.len().min((all - self.off) as usize);
                self.off + n as u32 == all
            }
            Seg::Next(k, more) => {
                let (u, goal) = (&mut self.units[k], self.sum[k] + more);
                // 够了也要走到一个字的开头。
                while n < b.len() && (u.n < goal || u.at > 0 || b[n] & 0xC0 == 0x80) {
                    u.feed(&b[n..n + 1]);
                    n += 1;
                }
                let done = n < b.len();
                (self.from[k], self.sum[k]) = (from + n as u32, if done { goal } else { self.sum[k] });
                done
            }
        };
        let had = out.len();
        match seg {
            Seg::Id(_) => anthropic::tame(&b[..n], self.off == 0, done, out),
            Seg::Args(..) => self.peel.feed(&b[..n], out),
            _ => out.extend_from_slice(&b[..n]),
        }
        (self.pos, self.off, self.len) = (self.pos + n as u32, self.off + n as u32, self.len + (out.len() - had) as u32);
        if done {
            (self.at, self.off) = (self.at + 1, 0);
            self.next();
        }
        done || n > 0
    }
}

#[cfg(test)]
#[path = "row_tests.rs"]
mod tests;
