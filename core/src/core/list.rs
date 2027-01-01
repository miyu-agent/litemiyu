//! 压缩掉的那一段日志写给模型看的样子（检查点）：人说的话、AI 的回答留原文，一次调用一行标题。
//!
//! 不存，每次请求照日志现写，边读边发：调用方照 [`List::want`] 读一块、交给 [`List::feed`]，写好的从 [`List::give`] 拿走；要先知道
//! 一共多长，就这样空走一遍。同一份日志每次写出来一个字节都不许差，不然前缀缓存全丢，所以只看 [`Fold::at`] 以前的行。
//!
//! 写出来的是 JSON 字符串的内容（还转义着）。日志里的原文也是，所以多半原样抄，不用解开。

use crate::base::split::lean;
use crate::base::{fmt, fsx};
use crate::base::json::{self, Ev, Walk};
use crate::base::opt::{index, nth};

use super::log::{self, Entry, Log};
use super::opt::SAID_TOKENS;
use super::prompt;
use super::tools::shell;

/// 日志里的一次压缩：换掉了哪几行（都从 0 数）。
#[derive(Clone, Copy)]
#[cfg_attr(any(test, feature = "testing"), derive(PartialEq, Debug))]
pub struct Fold {
    /// 记着它的那一行。以后写下的不看：它们不许改变已经发过的字。
    pub at: u32,
    /// 换掉前几行，清单从第几行起；这一次给没说完的那一轮写的摘要在第几行，清单以前的几轮合成的摘要在第几行（从 1 数，0 是没有）。
    pub upto: u32,
    pub from: u32,
    pub early: u32,
    pub merged: u32,
    /// 人在 `/compact` 后面附了要求写的摘要在第几行（0 是没有）：以后的压缩照原样带着，到又附一次要求、最早几轮合到了它讲到的那一行为止。
    pub asked: u32,
    /// 头几行是在旧版里用 `/clear` 清空的：不要了，连「读得回来」也不说。
    pub gone: u32,
    /// 写出来多长；没有数过的是 [`UNKNOWN`]。
    pub len: u64,
    /// 去日志里读不了的会话（不能运行命令）：怎么读回来的那几句不写。
    pub sealed: bool,
    /// 人的一句话至多留多少 token。数长度和写用同一个数，中途改了配置也不会对不上。
    pub said: u32,
}

pub const UNKNOWN: u64 = u64::MAX;

impl Fold {
    /// 记在第 `at` 行的那一次；还没数过多长。只有摘要、没有清单的（旧版写的）清单是空的，摘要就在这一行。
    #[lean]
    pub fn at(log: &Log, at: usize) -> Option<Fold> {
        let row = log.near(at, false);
        let num = |key| row.number(key).filter(|&n| n <= at as u64 + 1).map(|n| n as u32);
        let upto = num("\"upto\":").filter(|&n| n <= at as u32)?;
        let of = |key| num(key).unwrap_or(0);
        let (from, early, gone) = match num("\"list\":") {
            Some(n) => (n.saturating_sub(1).min(upto), of("\"early\":"), of("\"gone\":")),
            None if row.after("\"trigger\":\"clear\"").is_some() => (upto, 0, upto),
            None => (upto, at as u32 + 1, 0),
        };
        // 不在这一行里的，是以前的摘要，讲的是清单以前的几轮；没有清单的也是。
        let (early, merged) = match num("\"merged\":") {
            // 两样都写着的，各是各的。
            Some(merged) => (early, merged),
            None if early > at as u32 && from < upto => (early, 0),
            None => (0, early),
        };
        Some(Fold { at: at as u32, upto, from, early, merged, asked: of("\"asked\":"), gone, len: UNKNOWN, sealed: false, said: SAID_TOKENS.get() })
    }

    /// 人要求写的那一份讲的都在前 `row` 行里：合这几行时一起交给模型，合成的取代它。
    #[cold]
    pub fn covered(&self, log: &Log, row: u32) -> bool {
        self.asked > 0 && log.near(self.asked as usize - 1, false).number("\"upto\":").is_some_and(|n| n <= row as u64)
    }

    /// 现在压的话换掉哪几行，`old` 是上一次的：至多换到第 `most` 行，日志末尾留下不超过 `tail` token 的原样，一条回答和它的结果
    /// 不拆开。`pics` 是带着图的几行，图另外算多少字节（见 [`super::pics::weigh`]）。没有可换的是 `None`。
    #[lean]
    pub fn next(e: &[Entry], old: Option<Fold>, most: u32, tail: u32, pics: &[(u32, u64)]) -> Option<Fold> {
        let start = old.map_or(0, |o| o.upto);
        let (mut upto, mut left, mut after) = (most, tail as u64 * 4, log::OTHER);
        for (i, e) in e.iter().enumerate().skip(start as usize).rev() {
            let Some(n) = left.checked_sub(e.enc as u64 + pics.iter().rev().find(|p| p.0 == i as u32).map_or(0, |p| p.1)) else { break };
            left = n;
            // 落在一串结果中间的话（见 [`super::body`]）前面不能断开。
            if i < most as usize && (e.kind == log::ASSISTANT || e.kind == log::USER && after != log::TOOL) {
                upto = i as u32;
            }
            if !matches!(e.kind, log::USER | log::OTHER) {
                after = e.kind;
            }
        }
        let upto = upto.max(start);
        // 没有一句话、一条回答可换的不算（剩下的是上一次压缩自己那一行、没有字的结尾），除非那次以后最早的几轮又合成了一份摘要。
        let any = old.is_some_and(|o| o.merged > o.at + 1) || e[start as usize..upto as usize].iter().any(|e| matches!(e.kind, log::USER | log::ASSISTANT));
        let (from, mut early, merged, asked, gone) = old.map_or((0, 0, 0, 0, 0), |o| (o.from, o.early, o.merged, o.asked, o.gone));
        // 都说完了：那一轮的摘要不用再带着。
        if upto <= done(e) {
            early = 0;
        }
        any.then(|| Fold { at: e.len() as u32, upto, from, early, merged, asked, gone, len: UNKNOWN, sealed: false, said: SAID_TOKENS.get() })
    }
}

/// 一次调用的标题最多这么多字节；没有写标题、用命令的第一行代替的，最多这么多。
const TITLE: usize = 1024;
const LINE: usize = 200;
/// 宿主的工具的标题排在第几（见 [`name`]）：比别的几样都大。
const HOSTED: u8 = 6;
/// 一次至多喂这么多字节：几块缓冲都跟着它长。写成 2048 的话一共到过 12.6 kB，这样是 3.1 kB；3 MB 的日志走一遍慢不到 1 毫秒。
pub const FEED: usize = 512;
/// 没成功的结果只读那一行末尾的这么多字节：怎么结束的写在输出的最后一行。
const LAST: usize = 256;

/// 正在读的这一行拿来做什么。
#[derive(Clone, Copy, Default, PartialEq)]
enum How {
    #[default]
    Idle,
    /// 人说的话。
    Said,
    /// 后台命令的回报、到点的定时：是哪一个、怎么了。
    Event,
    /// 一条没成功的结果。
    Fault,
    /// 回答，压缩那一行的摘要。
    Reply,
}

/// 写到哪、写好了什么。字节从哪来归 [`List`] 管。
#[derive(Default)]
struct Say {
    how: How,
    /// 正在写的这一行、它的结果到哪为止（行号，从 1 数）。
    n: u32,
    end: u32,
    /// 写好了还没拿走的；从第 `safe` 个字节起可能是半个收尾标签，这一行写完以前先不给。
    out: Vec<u8>,
    safe: usize,
    /// 人的一句话：一共多少字节、走过了多少、头尾各留多少、中间省了几个字。
    of: u32,
    run: u32,
    half: u32,
    lost: u64,
    /// 回答里有不是空白的字。
    ink: bool,
    /// 正文、标题写到哪一样了，见用它的地方；标题（原文，没有转义）。
    rank: u8,
    title: Vec<u8>,
    /// 一次调用的参数是套在字符串里的另一层 JSON：里面那一层，和解出来还没走的。
    args: Walk,
    stage: String,
    /// 这条回答的几个结果怎么没成功的，照先后，各有一个 0 收尾；成功了的是空的。
    bad: Vec<u8>,
}

/// `out` 里从第 `at` 个字节起提前写出的收尾标签，`<` 后面插一个反斜杠。
#[lean]
fn defuse(out: &mut Vec<u8>, at: usize) {
    for tag in ["</history", "</summary", "</conversation-checkpoint"] {
        while let Some(i) = fmt::find(&out[at..], tag.as_bytes()) {
            let (i, end) = (at + i + 1, out.len());
            out.extend_from_slice(br"\\");
            out.copy_within(i..end, i + 2);
            out[i..i + 2].copy_from_slice(br"\\");
        }
    }
}

/// 标题的又一截 `p`（转义着）。`k` 是照哪一样写的：1 是工具的名字，2 是命令，3 是理由，4 是路径，5 是说明；大的压过小的，开头的空白不要，全是
/// 空白的不算。不内联：两处各抄一遍。
#[lean]
fn name(rank: &mut u8, title: &mut Vec<u8>, k: u8, p: &str) {
    if k < *rank || k == *rank && title.len() > TITLE {
        return;
    }
    let mut s = String::new();
    json::unescape(p, &mut s);
    let mut p = &s[..];
    if k > *rank {
        p = p.trim_start();
        if p.is_empty() {
            return;
        }
        *rank = k;
        title.clear();
        if k == 4 {
            title.extend_from_slice(b"view ");
        }
    }
    title.extend_from_slice(p.as_bytes());
}

/// 攒好的标题写成一行：照命令写的（`rank` 是 2）只要第一行，换行换成空格，太长的截断、末尾写 `…`。
#[lean]
fn one_line(rank: u8, mut title: Vec<u8>) -> Vec<u8> {
    let (line, mut out) = (rank == 2, Vec::new());
    if line {
        title.truncate(title.iter().position(#[cold] |&b| b == b'\n').unwrap_or(title.len()));
    }
    title.iter_mut().for_each(#[cold] |b| if matches!(*b, b'\n' | b'\r') { *b = b' ' });
    let all = core::str::from_utf8(&title).unwrap_or_default().trim_end();
    let n = all.floor_char_boundary(if line || cfg!(feature = "agent") && rank == HOSTED { LINE } else { TITLE });
    json::esc_inner(&all[..n], &mut out);
    if n < all.len() {
        out.extend_from_slice("…".as_bytes());
    }
    out
}

/// 没成功的一条结果的末尾 `b`：输出的最后一行（还转义着）。
#[lean]
fn fault(b: &[u8]) -> &[u8] {
    const KEY: &[u8] = b"\"output\":\"";
    // 这一截的开头可能切在键的中间，也可能切在一个字、一个转义的中间：前面不是反斜杠的头一个字，从它起读得对。
    let cut = || (1..KEY.len()).find(|&k| b.starts_with(&KEY[k..])).map(|k| KEY.len() - k);
    let whole = || (1..b.len()).find(|&i| b[i - 1] != b'\\' && b[i] & 0xC0 != 0x80).unwrap_or(0);
    let mut i = fmt::find(b, KEY).map(|i| i + KEY.len()).or_else(cut).unwrap_or_else(whole);
    let b = [shell::LEFT, shell::LOST].iter().fold(b, |b, said| &b[..fmt::find(b, &said.as_bytes()[..20]).unwrap_or(b.len())]);
    let (mut from, mut to, mut fresh) = (i, i, false);
    while i < b.len() && b[i] != b'"' {
        let (at, nl) = (i, b[i..].starts_with(br"\n"));
        i += 1 + (b[i] == b'\\') as usize;
        if !nl {
            (from, to) = (if fresh { at } else { from }, i);
        }
        fresh = nl;
    }
    b.get(from..to).unwrap_or_default()
}

impl Say {
    #[lean]
    fn put(&mut self, b: &[u8]) {
        self.out.extend_from_slice(b);
    }

    /// `#行号`，`end` 不是 0 的是 `#行号-到哪`。
    #[cold]
    fn number(&mut self, end: u32) {
        self.put(b"#");
        fmt::u64(self.n as u64, &mut self.out);
        if end > 0 {
            self.put(b"-");
            fmt::u64(end as u64, &mut self.out);
        }
    }

    /// 日志里来的一截字（原文）。
    #[cold]
    fn text(&mut self, p: &[u8]) {
        self.put(p);
        defuse(&mut self.out, self.safe);
        // 半个标签至多 24 个字节。
        self.safe = self.safe.max(self.out.len().saturating_sub(24));
    }

    /// 人的一句话的一截：太长的只写头尾。
    #[lean]
    fn said(&mut self, p: &str) {
        let (b, a, tail) = (p.as_bytes(), self.run, self.of.saturating_sub(self.half));
        self.run += b.len() as u32;
        if tail <= self.half {
            return self.text(b);
        }
        let cut = |to: u32| json::whole(&b[..b.len().min(to.saturating_sub(a) as usize)]);
        let (x, y) = (cut(self.half), cut(tail));
        self.text(&b[..x]);
        json::unescape(&p[x..y], &mut self.stage);
        self.lost += self.stage.chars().count() as u64;
        self.stage.clear();
        if self.run > tail {
            self.gap();
            self.text(&b[y..]);
        }
    }

    /// 省掉了的那一截写成一句。
    #[cold]
    fn gap(&mut self) {
        if self.lost > 0 {
            self.put(prompt::OMITTED.0.as_bytes());
            fmt::u64(self.lost, &mut self.out);
            self.put(prompt::OMITTED.1.as_bytes());
            self.lost = 0;
        }
    }

    /// 扫描器在这一行里碰到的一样东西。
    #[lean]
    fn on(&mut self, w: &Walk, ev: Ev) {
        let key = w.key(1);
        match (self.how, w.depth(), ev) {
            (How::Said, 1, Ev::Str(p)) if key == "text" => self.said(p),
            (How::Event, 1, Ev::Str(p) | Ev::Scalar(p)) => {
                // 日志里就是这个先后；`LEAD` 是各自前面写的，一行对一行。
                const KEYS: &str = "title\nwoke\nreason\nreport\nexit\nsignal\n";
                const LEAD: &str = "\nscheduled-task \n (\n (\n, exit status \n, killed by signal \n";
                let Some(k) = index(KEYS, b'\n', key) else { return };
                if self.rank != k as u8 + 1 {
                    self.rank = k as u8 + 1;
                    self.put(nth(LEAD, '\n', k).as_bytes());
                }
                self.text(p.as_bytes());
            }
            // 摘要讲的是前多少行，它那一行自己写着，在摘要前面。
            (How::Reply, 1, Ev::Scalar(p)) if key == "upto" => self.end = fmt::parse_u64(p).unwrap_or(0) as u32,
            (How::Reply, 1, Ev::Str(p)) if self.ink && matches!(key, "text" | "summary") => {
                if self.rank == 0 {
                    self.rank = 1;
                    let sum = key == "summary";
                    self.number(self.end * sum as u32);
                    self.put(if sum { br" summary\n" } else { br" assistant\n" });
                }
                self.text(p.as_bytes());
            }
            (How::Reply, 1, Ev::End) if self.rank == 1 => {
                self.put(br"\n");
                self.rank = 0;
            }
            (How::Reply, 3, Ev::Str(p)) if key == "calls" => match w.key(3) {
                "name" => name(&mut self.rank, &mut self.title, 1, p),
                // 宿主的工具，参数是什么意思不知道：标题写它的名字和参数的开头。
                #[cfg(feature = "agent")]
                "args" if self.rank == HOSTED || self.rank == 1 && !matches!(&self.title[..], b"shell" | b"view" | b"schedule_wakeup") => {
                    if self.rank != HOSTED {
                        self.rank = HOSTED;
                        self.title.push(b' ');
                    }
                    name(&mut self.rank, &mut self.title, HOSTED, p);
                }
                "args" => {
                    let Say { args, stage, rank, title, .. } = self;
                    json::unescape(p, stage);
                    let used = args.feed(stage.as_bytes(), false, &mut #[cold] |w, ev| {
                        let (Ev::Str(p), 1) = (ev, w.depth()) else { return };
                        let k = match w.key(1) {
                            "command" => 2,
                            "reason" => 3,
                            "path" => 4,
                            "description" => 5,
                            _ => return,
                        };
                        name(rank, title, k, p);
                    });
                    stage.drain(..used);
                }
                _ => {}
            },
            // 一次调用走完了：写它那一行。
            (How::Reply, 3, Ev::Close) if key == "calls" => {
                self.number(self.end);
                self.put(b" ");
                let title = core::mem::take(&mut self.title);
                self.text(&one_line(self.rank, title));
                let bad = core::mem::take(&mut self.bad);
                let n = bad.iter().position(|&b| b == 0).unwrap_or(0);
                if n > 0 {
                    self.put(b" (");
                    self.text(&bad[..n]);
                    self.put(b")");
                }
                self.bad.extend_from_slice(bad.get(n + 1..).unwrap_or_default());
                self.put(br"\n");
                (self.rank, self.args) = (0, Walk::default());
                self.stage.clear();
            }
            _ => {}
        }
    }

    /// 这一行走完了。
    #[cold]
    fn done(&mut self) {
        match self.how {
            How::Said => self.gap(),
            How::Event if self.rank > 2 => self.put(b")"),
            _ => {}
        }
        if self.how != How::Reply {
            self.put(br"\n");
        }
        self.bad.clear();
        self.how = How::Idle;
    }
}

/// 说完了的到第几行为止：最后一个说完的回合后面。打断、出错的不算，它的结论还没说出来。
#[cold]
pub fn done(e: &[Entry]) -> u32 {
    e.iter().rposition(|e| e.kind == log::END && e.n == 0).map_or(0, |i| i as u32 + 1)
}

pub struct List {
    pub fold: Fold,
    /// 轮到哪一样，见 [`List::want`]。
    step: u8,
    /// 清单写到第几行；它是回答的话，它的结果看到第几行。
    pub i: u32,
    k: u32,
    /// 正在读的是第几行、从它的第几个字节起还没读。
    row: u32,
    off: u32,
    walk: Walk,
    /// 读来了还没走的：至多半个转义、半个字；没成功的结果是整个末尾。
    raw: Vec<u8>,
    say: Say,
    /// 拿走了多少字节。
    pub made: u64,
    pub aim: Aim,
}

/// 数长度是为了什么。
#[derive(Clone, Copy, PartialEq)]
pub enum Aim {
    /// 换掉的那几行。
    All,
    /// 找最早的几轮到哪为止：写了这么多字节以后的第一轮的开头，至多到这一行。停在 [`List::i`]。
    Find(u64, u32),
    /// 要合成一份摘要的那几轮。
    Early,
}

impl List {
    /// 不内联：三处各抄一份，多出约 1 kB。
    #[lean]
    pub fn new(fold: Fold) -> Box<List> {
        // 一个 token 照 4 个字节算，同索引里的 `enc`。
        let say = Say { half: fold.said * 2, ..Say::default() };
        // 换掉的都是清空的：什么都不写。
        let step = if fold.gone < fold.upto { 0 } else { 6 };
        Box::new(List { fold, step, i: fold.from, k: fold.from + 1, row: 0, off: 0, walk: Walk::default(), raw: Vec::new(), say, made: 0, aim: Aim::All })
    }

    /// 写了的都是整轮，下一行是一轮的开头。
    fn whole(&self, e: &[Entry]) -> bool {
        self.i > self.fold.from && e[self.i as usize - 1].kind == log::END
    }

    /// 都写完、拿走了。
    pub fn over(&self) -> bool {
        self.step > 5 && self.say.how == How::Idle && self.say.out.is_empty()
    }

    /// 写好的拿走至多 `room` 个字节，接到 `out` 后面；交回能拿的拿完了没有。
    #[lean]
    pub fn give(&mut self, room: usize, out: &mut Vec<u8>) -> bool {
        let say = &mut self.say;
        let all = if say.how == How::Idle { say.out.len() } else { say.safe };
        let n = all.min(room);
        out.extend(say.out.drain(..n));
        say.safe = say.safe.saturating_sub(n);
        self.made += n as u64;
        n == all
    }

    /// 接下去要读第几行、从它的第几个字节起。不用再读了的是 `None`。
    #[lean]
    pub fn want(&mut self, log: &Log) -> Option<(usize, u32)> {
        let e = log.entries();
        while self.say.how == How::Idle {
            match self.step {
                0 => self.say.put(prompt::CHECKPOINT[0].as_bytes()),
                1..=3 => {
                    let row = [self.fold.asked, self.fold.early, self.fold.merged][self.step as usize - 1].wrapping_sub(1);
                    if e.get(row as usize).is_some_and(|e| matches!(e.kind, log::COMPACT | log::OTHER)) {
                        (self.say.n, self.say.ink) = (self.fold.gone + 1, true);
                        self.read(log, row, How::Reply);
                    }
                }
                4 if self.i < self.fold.upto => {
                    if let Aim::Find(made, row) = self.aim
                        && (self.i >= row || self.made + self.say.out.len() as u64 >= made && self.whole(e))
                    {
                        self.step = 6;
                        continue;
                    }
                    self.line(log);
                    continue;
                }
                5 => self.close(log),
                4 => {}
                _ => return None,
            }
            self.step += 1;
        }
        Some((self.row as usize, self.off))
    }

    /// 清单的下一行。
    #[lean]
    fn line(&mut self, log: &Log) {
        let (i, e) = (self.i, log.entries());
        let Entry { kind, flags, n, .. } = e[i as usize];
        // 回答先看它的结果：没成功的，说法写在标题后面。结果照调用的先后记，坏了的一行也占一个。
        while kind == log::ASSISTANT && self.k < self.fold.upto && matches!(e[self.k as usize].kind, log::TOOL | log::BAD | log::OTHER | log::USER) {
            let (k, Entry { kind, flags, .. }) = (self.k, e[self.k as usize]);
            self.k += 1;
            if kind == log::TOOL && flags & log::FAILED != 0 {
                return self.read(log, k, How::Fault);
            }
            if matches!(kind, log::TOOL | log::BAD) {
                self.say.bad.push(0);
            }
        }
        (self.i, self.k, self.say.n) = (i + 1, i + 2, i + 1);
        match kind {
            log::USER if flags & log::CUT == 0 => {
                self.say.number(0);
                // 没说完的那一轮里，定时、循环的一次留原文：要做什么只写在这一句里。同一个的后面又来过的，只留最后那一次的：一轮干得久的，
                // 每一次都留会攒到窗口装不下。子代理的报告照一句话留：里面是它做出来的东西，不是一句「结束了」。
                let its = |x: &Entry| x.kind == log::USER && x.flags & (log::WOKE | log::JOB | log::GONE) == log::WOKE;
                let same = |x: &Entry| its(x) && x.n >> prompt::FACTS == n >> prompt::FACTS;
                let whole = its(&e[i as usize]) && i >= done(&e[..self.fold.at as usize]) && !e[i as usize + 1..self.fold.upto as usize].iter().any(same);
                let event = flags & log::WOKE != 0 && flags & log::AGENT != log::AGENT && !whole;
                self.say.put(if event { b" " } else { br" user\n" });
                (self.say.run, self.say.of) = (0, e[i as usize].enc);
                self.read(log, i, if event { How::Event } else { How::Said });
            }
            log::ASSISTANT if n > 0 || flags & log::INKED != 0 => {
                self.say.end = until(e, i, self.fold);
                self.say.ink = flags & log::INKED != 0;
                self.read(log, i, How::Reply);
            }
            _ => {}
        }
    }

    /// 从头读第 `row` 行。回答的思考不要，跳过去（没有字的直接跳到头一个调用）：它占一条回答的大半。
    #[lean]
    fn read(&mut self, log: &Log, row: u32, how: How) {
        (self.say.how, self.say.rank, self.say.safe) = (how, 0, self.say.out.len());
        (self.row, self.off, self.walk) = (row, 0, Walk::default());
        if how == How::Fault {
            self.off = log.line_len(row as usize).saturating_sub(LAST) as u32;
        } else if how == How::Reply {
            let (at, part) = log.part(row as usize, !self.say.ink as u16);
            if at > 0 {
                self.walk.feed(if part == 0 { b"{\"reasoning\":\"" } else { b"{\"calls\":[" }, false, &mut |_, _| {});
                self.off = at;
            }
        }
    }

    /// 要的那一行接着来的一块；空的是读不到了。
    #[lean]
    pub fn feed(&mut self, log: &Log, b: &[u8]) {
        self.raw.extend_from_slice(b);
        self.off += b.len() as u32;
        let last = b.is_empty() || self.off as usize >= log.line_len(self.row as usize);
        let List { walk, raw, say, .. } = self;
        if say.how != How::Fault {
            let used = walk.feed(raw, last, &mut |w, ev| say.on(w, ev));
            raw.drain(..used);
            if last {
                say.done();
            }
        } else if last {
            say.bad.extend_from_slice(fault(raw));
            say.bad.push(0);
            say.how = How::Idle;
        }
        if last {
            raw.clear();
        }
    }

    /// 清单后面的几句：压掉的是哪几行、怎么读回来。
    #[lean]
    fn close(&mut self, log: &Log) {
        let e = log.entries();
        let Fold { upto, from, gone, sealed, .. } = self.fold;
        let (say, text) = (&mut self.say, &prompt::CHECKPOINT);
        say.put(text[1].as_bytes());
        if sealed {
            return say.put(text[7].as_bytes());
        }
        say.put(text[2].as_bytes());
        fmt::u64(gone as u64 + 1, &mut say.out);
        say.put(b"-");
        fmt::u64(upto as u64, &mut say.out);
        say.put(text[3].as_bytes());
        say.put(log.place(self.fold.at as usize).as_bytes());
        say.put(text[4].as_bytes());
        if fsx::SEALS && fsx::sealed(&log.place(0)) {
            say.put(br"; only `view` can open that file, shell commands cannot.\n");
            return say.put(text[7].as_bytes());
        }
        // 举例的那一次调用：过半以后的头一次，没有的是前面最近的一次。
        let mut some = None;
        for k in (from..upto).filter(|&k| e[k as usize].kind == log::ASSISTANT && e[k as usize].n > 0) {
            some = Some(k);
            if k >= from + (upto - from) / 2 {
                break;
            }
        }
        if let Some(k) = some {
            say.put(text[5].as_bytes());
            fmt::u64(k as u64 + 1, &mut say.out);
            say.put(b",");
            fmt::u64(until(e, k, self.fold) as u64, &mut say.out);
            say.put(b"p");
        }
        say.put(text[6].as_bytes());
        say.put(text[7].as_bytes());
    }
}

/// 第 `i` 行的回答和它的结果到哪为止（行号）：下一条回答那一行；没有的是最后一条结果那一行。
#[cold]
fn until(e: &[Entry], i: u32, fold: Fold) -> u32 {
    let mut end = i;
    for k in i + 1..fold.at {
        match e[k as usize].kind {
            log::ASSISTANT => return k + 1,
            log::TOOL if k < fold.upto => end = k,
            _ => {}
        }
    }
    end + 1
}

#[cfg(test)]
#[path = "list_tests.rs"]
mod tests;
