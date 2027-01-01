//! 压缩：用量到线了自动压，或者人输入 `/compact`。平常发请求不走到这里（见 [`Core::start_request`]）。
//!
//! 说完的几轮在本地换成清单（[`List`]），够小了就当场换。正在干的那一轮只留标题会丢掉它做到哪了，所以还不够小的，请模型给它写一份摘要，
//! 和清单一起换上。摘要在后台写，请求照发；写好了，下一次发请求以前换上；下一次请求装不下了，才停下来等。连着几次没写成的，不等了，
//! 只用清单。换掉的几行原样留在日志里，一次压缩只往日志里多写一行。
//!
//! 清单越积越长，超过窗口的 `compaction.history` 时，压完以后在后台请模型把最早的几轮合成一份摘要（[`Core::merge`]），单独记一行，下一次压缩
//! 才用上：当场换要多丢一次前缀缓存。没有写成的不再试，下一次压缩以后再看；从不停下来等它。
//!
//! 换成清单省不下多少、清单又太长的（没有命令可换的会话都是这样），先不换：直接请模型合最早的几轮，写好了连同清单一起换，只丢一次前缀缓存。
//! 它和没说完那一轮的摘要一样，装不下了、人在等的才停下来等。
//!
//! 一个会话在哪一格：没有；数清单（`St::Fold`，压缩的那一行还没写）；在写、写好了（[`Session::gist`]）；等着（`St::Start`，摘要在写）。每一格
//! 碰上什么怎么办，见 `fold_tests.rs` 开头的表。

use crate::base::split::lean;
use super::log::Measure;
use super::tools::Arg::{N, S};
use super::*;
use crate::base::disk::Out;
use crate::base::opt::nth;

/// 人要的一次压缩。
#[derive(Default)]
pub struct Hand {
    /// `/compact` 附的要求。
    pub asked: String,
    /// 压完接着换的预设，是不是也设为默认（见 [`Core::compact_then`]）。
    pub then: Option<(String, bool)>,
}

/// 后台的一份摘要。
pub struct Gist {
    /// 换上以后换掉哪几行。
    fold: Fold,
    /// 日志的 [`Log::rev`] 是 `rev` 时照前 `rows` 行写的：它们变了就不作数了。
    rev: u32,
    rows: u32,
    /// 写它的那一次请求；写好了的没有。
    pub ask: Option<Ask>,
    /// 0 是没有停下来等它；等着的时候是从哪一刻起等的，写好了是等了几毫秒（至少 1）。
    wait: u64,
    /// 还没轮到它：等主请求发完了才握手、发请求（[`Core::follow`]）。地址是 IP 的可能已经接上了，只是不说话。
    pub held: bool,
    /// 讲的是最早的几轮，不是没说完的那一轮；写好了马上就压，不等下一次。
    pub early: bool,
    now: bool,
    pick: Pick,
    /// 写它用掉的，对方报得晚的是 0；用的是哪个模型。
    usage: log::Usage,
    route: Rc<Route>,
}

pub struct Ask {
    pub conn: Box<Conn>,
    pub plan: Plan,
    pub sse: api::Sse,
    pub reply: Reply,
}

/// 写出来的字交给谁：挑摘要的，图写成的文字。
pub enum Ear<'a> {
    Gist(&'a mut Pick),
    Look(&'a mut String),
}

impl Ask {
    /// 走一步，见 [`drive`]。两种请求共用这一个：各写各的，就各多一张闭包的指针表，那一段快到一页了。
    #[cold]
    pub fn step(&mut self, log: &Log, io: &mut [u8], tmp: &mut String, mut ear: Ear) -> (Step, Option<bool>) {
        drive(&mut self.conn, &mut self.plan, &mut self.sse, &mut self.reply, log, io, tmp, &mut #[cold] |_, piece| {
            if let Piece::Text { text, .. } = piece {
                match &mut ear {
                    Ear::Gist(pick) => pick.feed(text),
                    Ear::Look(said) => said.push_str(text),
                }
            }
        })
    }
}

/// 从流过来的回答里挑出摘要，一边收一边写进一个没有名字的文件（JSON 字符串的内容，换上时原样抄）：有 `<summary>` 的取它到最后一个
/// `</summary>` 之间的，没有收尾的取到末尾；草稿（`<analysis>`）里的不算，草稿没有收尾的才算。
pub struct Pick {
    pub out: Arc<Out>,
    /// 还没交去写的一小块；交去写了多少。
    pen: Vec<u8>,
    wrote: u64,
    /// 可能是半个标签的末尾。
    held: String,
    /// 在草稿里；在摘要里。
    draft: bool,
    on: bool,
    /// 摘要在文件里从哪到哪（两头的空白不算），最后一个收尾标签以前到哪。
    pub from: u64,
    pub to: u64,
    end: Option<u64>,
}

const TAGS: &str = "<analysis>\n</analysis>\n<summary>\n</summary>\n";
/// 摘要攒够这么多字节就交去写，换上时一次抄这么多。
const BLOCK: usize = 2048;

impl Pick {
    #[cold]
    pub fn new(out: Arc<Out>) -> Pick {
        Pick { out, pen: Vec::new(), wrote: 0, held: String::new(), draft: false, on: false, from: 0, to: 0, end: None }
    }

    #[lean]
    pub fn feed(&mut self, text: &str) {
        let mut all = core::mem::take(&mut self.held);
        all.push_str(text);
        let mut rest = &all[..];
        while let Some(n) = rest.bytes().position(|b| b == b'>') {
            let (some, more) = rest.split_at(n + 1);
            let k = (0..4).find(|&k| some.ends_with(nth(TAGS, '\n', k)));
            self.put(&some[..some.len() - k.map_or(0, |k| nth(TAGS, '\n', k).len())]);
            if let Some(k) = k {
                self.tag(k);
            }
            rest = more;
        }
        // 末尾可能是半个标签：最长的有 11 个字节。
        let cut = rest.bytes().rposition(|b| b == b'<').filter(|at| rest.len() - at < 11).unwrap_or(rest.len());
        self.put(&rest[..cut]);
        self.held.push_str(&rest[cut..]);
    }

    /// 碰到了第 `k` 种标签。正文里写着的、收尾的当成正文写下。
    #[lean]
    fn tag(&mut self, k: usize) {
        match k {
            0 if !self.on => self.draft = true,
            1 if self.draft => (self.draft, self.on, self.to, self.end) = (false, false, self.from, None),
            2 if self.draft || !self.on => {
                let at = self.wrote + self.pen.len() as u64;
                (self.on, self.from, self.to, self.end) = (true, at, at, None);
            }
            _ => {
                if k == 3 {
                    self.end = Some(self.to);
                }
                self.put(nth(TAGS, '\n', k));
            }
        }
    }

    #[lean]
    fn put(&mut self, s: &str) {
        if !self.on {
            return;
        }
        let s = if self.to == self.from { s.trim_ascii_start() } else { s };
        let (ink, blank) = s.split_at(s.trim_ascii_end().len());
        json::esc_inner(ink, &mut self.pen);
        if !ink.is_empty() {
            self.to = self.wrote + self.pen.len() as u64;
        }
        json::esc_inner(blank, &mut self.pen);
        if self.pen.len() >= BLOCK {
            self.spill();
        }
    }

    #[cold]
    fn spill(&mut self) {
        self.wrote += self.pen.len() as u64;
        self.out.append(core::mem::take(&mut self.pen));
    }

    /// 收完了：有没有摘要，写进去了没有（盘满了）。
    #[lean]
    pub fn done(&mut self) -> bool {
        let held = core::mem::take(&mut self.held);
        self.put(&held);
        self.spill();
        self.to = self.end.unwrap_or(self.to);
        self.to > self.from && !self.out.lost()
    }
}

/// 正在写的压缩那一行（没有 `fold` 的，是最早几轮的摘要那一行）：摘要从 `text` 里抄，抄到 `from`、到 `to` 为止；没有摘要的一块都不用抄。
pub struct Copy {
    fold: Option<Fold>,
    pub text: Option<Arc<Out>>,
    from: u64,
    to: u64,
    /// 摘要后面的半行；这一行已经写了多少字节，记进索引的几个数。
    tail: String,
    wrote: u64,
    /// 写完就空闲了，没有请求在等它，见 [`Core::linger`]。
    last: bool,
    meta: log::Meta,
    before: u64,
    after: u64,
}

/// 压缩 `o` 以后（没有压缩过的从头算），最早的几轮已经合成了一份摘要的：下一次压缩的清单从它讲到的后面起。它单独一行，
/// `{"k":"early","upto":讲前几行,"summary":…}`，读日志的不认，只在这里找。讲的都是整轮：最后一行不再是一轮的结尾的，那几轮撤掉了。
#[lean]
fn merged(log: &Log, o: Option<Fold>) -> Option<Fold> {
    let (e, first) = (log.entries(), o.map_or(0, |o| o.at as usize + 1));
    let o = o.unwrap_or(Fold { at: 0, upto: 0, from: 0, early: 0, merged: 0, asked: 0, gone: 0, len: list::UNKNOWN, sealed: false, said: 0 });
    let rows = (first..e.len()).rev().filter(#[cold] |&i| e[i].early());
    let mut all = rows.filter_map(#[cold] |i| Some((i as u32 + 1, log.near(i, false).number("{\"k\":\"early\",\"upto\":")? as u32)));
    let (row, from) = all.find(#[cold] |x| e.get((x.1 as usize).wrapping_sub(1)).is_some_and(|e| e.kind == log::END))?;
    let asked = if o.covered(log, from) { 0 } else { o.asked };
    Some(Fold { from, upto: o.upto.max(from), merged: row, asked, ..o })
}

/// 窗口的百分之 `part` 是多少 token。
#[cold]
fn share(window: u64, part: u32) -> u64 {
    window * part as u64 / 100
}

/// 人要的那一次压缩附了要求。
#[cold]
fn wants(s: &Session) -> bool {
    s.hand.as_ref().is_some_and(|h| !h.asked.is_empty())
}

/// 对方报太长了，还没压小；人照提示来压的也是：上一回合停在太长上。
#[cold]
fn long(s: &Session) -> bool {
    s.over || s.hand.is_some() && s.log.entries().iter().rposition(|e| e.kind == log::END).is_some_and(#[cold] |i| s.log.near(i, false).after(TOO_LONG).is_some())
}

/// 窗口有多大，现在用了多少（[`Core::used`]），检查点以后的图各算多长（[`Core::drawn`]）。
struct Load {
    window: u64,
    now: u64,
    /// 用量是现在的模型自己报的。
    own: bool,
    pics: Vec<(u32, u64)>,
}

impl Load {
    /// 第 `from` 行起、第 `to` 行以前的图一共算多少字节。
    #[cold]
    fn drawn(&self, from: u32, to: u32) -> u64 {
        self.pics.iter().filter(|p| (from..to).contains(&p.0)).map(|p| p.1).sum()
    }

    /// 同 [`super::size`]，图也算。
    #[cold]
    fn size(&self, s: &Session, upto: u32, len: u64) -> u64 {
        size(s, upto, len) + self.drawn(upto, u32::MAX)
    }
}

/// 下一次请求装不下了。
#[cold]
fn tight(l: &Load) -> bool {
    l.window > 0 && l.now + spare(l.window) > l.window
}

/// 请模型给前 `upto` 行写摘要的那一次请求有多少 token：和现在的历史一样，少了后面几行，多了那份指令。
#[lean]
fn ahead(s: &Session, l: &Load, upto: u32) -> u64 {
    (l.now + prompt::SUMMARIZE[0].len() as u64 / 4).saturating_sub(l.size(s, upto, 0) / 4)
}

/// 它连同写出来的，放得进人设的窗口：模型的窗口更大，对方不会报太长，要自己看。刚换过来的模型还没有报过、照本地估的超出一半以上，一定放不下，也不
/// 白发一次；差得不多的多半是估得不准。别的照旧由对方说。
#[cold]
#[inline(never)]
fn fits(s: &Session, l: &Load, upto: u32) -> bool {
    let need = ahead(s, l, upto);
    if s.cap == 0 { l.own || l.window == 0 || need <= l.window / 2 * 3 } else { need + spare(l.window) <= l.window }
}

/// 光换标题至少要省下百分之几：不压就发不出去的，短一点也好；压完就换预设的，缓存反正要从头算起，也是。
#[cold]
fn least(s: &Session, l: &Load) -> u8 {
    if long(s) || tight(l) || s.hand.as_ref().is_some_and(#[cold] |h| h.then.is_some()) { 0 } else { opt::LEAST.get() as u8 }
}

/// 压缩 `f` 以后，历史长到该合最早的几轮了（见 [`Core::merge`]）。没说完那一轮自己的摘要不算；写了 0、不知道窗口多大、不自动压的从不合。
#[cold]
fn lengthy(log: &Log, f: &Fold, window: u64) -> bool {
    let own = f.early.checked_sub(1).map_or(0, |at| log.line_len(at as usize) as u64);
    let most = share(window, opt::HISTORY.get()) * 4;
    most > 0 && line(window) < u64::MAX && f.len.saturating_sub(own) > most
}

/// 往日志里写一行：`head` 现在写，摘要和 `tail` 归 [`Core::copy`]。`sizes` 是压以前、以后占多少。
#[lean]
fn write(s: &mut Session, fold: Option<Fold>, gist: Option<Box<Gist>>, head: String, tail: String, sizes: (u64, u64)) {
    // 写摘要用掉的，界面算进会话的合计。说完了就收尾，用量来得更晚的不等。
    let tail = ["\"", &gist.as_ref().map_or_else(String::new, |g| bill(&g.usage, &g.route.model)), &tail].concat();
    // 摘要不进请求体的长度，数的时候当它是空的。
    let mut m = meter();
    m.start(if fold.is_some() { log::COMPACT } else { log::OTHER });
    [&head, tail.trim_ascii_end()].iter().for_each(|b| m.feed(b.as_bytes()));
    let mut meta = m.end().unwrap_or_default();
    if fold.is_none() {
        meta.n = log::EARLY;
    }
    // 前面有没写成的，这一行也写不成：收尾的时候报。
    let _ = s.log.mend();
    let wrote = head.len() as u64;
    s.log.out().append(head.into_bytes());
    let (text, from, to) = gist.map_or((None, 0, 0), |g| (Some(g.pick.out), g.pick.from, g.pick.to));
    s.st = St::Copy(Box::new(Copy { fold, text, from, to, tail, wrote, last: false, meta, before: sizes.0, after: sizes.1 }));
}

/// 最早几轮的摘要写好了，记一行；`last` 见 [`Copy::last`]。比那几轮的清单还长的不要，交回 false。
#[lean]
fn settle(s: &mut Session, last: bool) -> bool {
    let Some(g) = s.gist.take().filter(|g| g.pick.to - g.pick.from < g.fold.len) else { return false };
    let head = tools::fill("{\"k\":\"early\",\"upto\":%,\"summary\":\"", &[N(g.fold.upto as u64)]);
    write(s, None, Some(g), head, tools::fill(",\"at\":%}\n", &[N(fmt::now_ms())]), (0, 0));
    if let St::Copy(c) = &mut s.st {
        c.last = last;
    }
    true
}

/// 清单（在 `f` 里）太长了，从最早的起整轮整轮地合：到剩下的加上摘要约占窗口的 `compaction.merge_to` 为止，摘要照它的四分之一要。没有说完的一轮
/// 不合。`size` 是现在的请求里消息一共多少字节。
#[lean]
fn find(s: &mut Session, f: Fold, &Load { window, now, .. }: &Load, size: u64) {
    let mut l = List::new(f);
    // 换到窗口小的模型以后，历史可能比窗口还长：写摘要的请求自己也要放得下，留三成给找到头以前多出来的一轮和它写的。
    let fits = size * share(window, 70) / now.max(1);
    l.aim = Aim::Find(f.len.saturating_sub(share(window, opt::MERGE_TO.get()) * 3).min(fits), list::done(s.log.entries()));
    s.st = St::Fold(l);
}

/// 会话 `i` 这一刻还活着的几样：在跑的后台命令、挂着的定时和循环，都照内存里的写；派出去的子代理见 [`Core::going`]。是怎么起的、怎么停，写在要换掉的前 `upto` 行里的才写：
/// 留着的几行里有的，模型还看得到。一样都没有的一个字不写。`off` 见 [`Session::off`]。
#[lean]
fn active(i: usize, s: &Session, jobs: &[Job], upto: u32, off: u32, out: &mut String) {
    let e = &s.log.entries()[..upto as usize];
    for j in jobs {
        // 编号大得写不下的记的是 0。
        let its = #[cold] |e: &log::Entry| e.kind == log::TOOL && e.flags & log::JOB != 0 && (e.n == 0 || e.n as u32 == j.n);
        if j.session as usize == i && e.iter().any(its) {
            *out += &j.active();
        }
    }
    let Some(w) = s.wake.as_ref().filter(|_| !preset::denied(off, "schedule_wakeup")) else { return };
    let n = u16::try_from(w.id).unwrap_or(0);
    // 循环要做什么、多久一次，只有开它的那一行里有；约的一次，后来只改了几点的，要做什么还在前面那一次里。
    let its = #[cold] |e: &log::Entry| if w.pace != Pace::Once { e.kind == log::USER && e.flags & log::LOOP != 0 && numbered(e, n) } else { timed(e) && e.n == n };
    if e.iter().any(its) {
        *out += &wakeup::active(w);
    }
}

/// 没有摘要在写的时候该换掉哪几行、要不要先请模型写摘要；不用压、没有可压的是 `None`。`short` 是光换说完的几轮数过了，不够。
#[lean]
fn choose(s: &mut Session, short: bool, load: &Load) -> Option<(Fold, bool)> {
    let &Load { window, now, ref pics, .. } = load;
    // 正在重试的，历史没有变：不跟着一次一次地再写，对面断了几秒就把几次机会用完。
    if s.hand.is_none() && !s.over && (now <= line(window) || s.retry.n > 0) {
        return None;
    }
    let old = folded(s);
    let old = merged(&s.log, old).or(old);
    let e = s.log.entries();
    // 正在干的那一轮，最后一条回答和它的结果、模型还没看到的话总是留着。
    let (done, seen) = (list::done(e), e.iter().rposition(|e| e.kind == log::ASSISTANT).unwrap_or(0) as u32);
    // 报了太长的，没说完的那一轮也要压，用量到没到线都一样，不然提示就是空话。
    let over = long(s);
    // 窗口小的少留一些。不知道多大而报了太长的，它不会比现在用的大。
    let room = if window == 0 && over { now } else { window };
    let tail = opt::TAIL_TOKENS.get().min(if room > 0 { room as u32 / 5 } else { u32::MAX });
    let (next, start) = (|most, tail| Fold::next(e, old, most, tail, pics), old.map_or(0, |o| o.upto));
    let part = |from: u32, to: u32| e[from as usize..to as usize].iter().map(|e| e.enc as u64).sum::<u64>() + load.drawn(from, to);
    let mut all = next(seen.max(done), tail);
    // 系统提示、工具说明占得多的，照平常留着的那一段本身就放不下：只留最后一条回答和它的结果。说过的话一直留原文，省得下的只有命令的输出：
    // 它还没有剩下的多、不到窗口的五十分之一的，才是真的没有可压的。
    let output = #[cold] |to: u32| e[start as usize..to as usize].iter().filter(|e| e.kind == log::TOOL).map(|e| e.enc as u64).sum::<u64>() + load.drawn(start, to);
    if over && all.is_none_or(#[cold] |f| part(start, f.upto) < tail as u64 * 4)
        && let Some(f) = next(seen.max(done), 0)
        && output(f.upto) > load.size(s, f.upto, old.filter(|o| o.len != list::UNKNOWN).map_or(0, |o| o.len)).max(room / 50 * 4)
    {
        all = Some(f);
    }
    let all = all?;
    let asked = wants(s);
    // 数过了、不值得的不再数；那时要省下的和现在的不一样的除外。
    let (flat, again) = (s.flat, s.scant > 0 && s.scant != least(s, load));
    let shorter = #[cold] |f: &Fold| again || flat != f.upto ^ window as u32;
    // 人要压的不管上一次怎样，照平常的次数试。
    let tries = if s.dud && s.hand.is_none() { 1 } else { opt::TRIES.get() };
    if s.flops >= tries || !asked && all.upto <= done {
        return shorter(&all).then_some((all, false));
    }
    // 光换说完的几轮够不够，数过才知道（见 [`Core::fold`]）；报了太长的由对方说够不够，先换了马上再发。
    if !asked && (!short || s.over) && let Some(fold) = next(done, tail) && shorter(&fold) {
        return Some((fold, false));
    }
    // 写一份摘要要把整个历史再发一遍：换掉的还没有留着的多、不到窗口的百分之几的，省不下什么，不值得发一次请求、停下来等它。报了太长的，这时光换标题；换了
    // 也不变短的，还是写。人要压的照写。
    let worth = if s.hand.is_some() { 0 } else { share(room, opt::WORTH.get()) };
    let much = #[cold] |least: u64| part(done.max(start), all.upto) / 4 >= least.max(worth);
    if asked || over && (much(0) || !shorter(&all)) || now > line(window) / 2 && much(tail as u64) {
        return Some((all, true));
    }
    over.then_some((all, false))
}

impl Core {
    /// 人输入 `/compact`，`asked` 是附的要求（带了的一定请模型写，已经在写、写好了的不要了）。没有可压的、正忙着的交回 false。压完以前说的
    /// 话等着。
    #[cold]
    pub fn compact(&mut self, sid: SessionId, asked: &str, lp: &mut Loop) -> bool {
        self.squeeze(sid, Hand { asked: asked.into(), then: None }, lp)
    }

    #[lean]
    pub(super) fn squeeze(&mut self, sid: SessionId, hand: Hand, lp: &mut Loop) -> bool {
        let i = sid.0 as usize;
        let s = &mut self.sessions[i];
        if !matches!(s.st, St::Idle) || refresh(s, &mut self.io).is_err() {
            return false;
        }
        // 数过了、不值得的，人再要一次就再数一次：要说出只能短百分之几；上次没有合成的也再合一次。
        if s.scant > 0 || s.missed > 0 {
            s.flat = 0;
        }
        (s.tried, s.missed) = (0, 0);
        if !hand.asked.is_empty() && self.sessions[i].gist.as_ref().is_none_or(|g| !g.early) {
            self.forget(i, lp);
        }
        self.recheck(i, lp);
        // 上次没有取到资料的，再取一次；正取着的等这一次（同人说一句话）。
        self.again(i);
        self.foldable(i, hand) && self.press(i, lp)
    }

    /// 上下文是空的：还没有说过话，或者清空（[`Core::clear`]）以后还没有。
    #[lean]
    pub fn blank(&mut self, s: SessionId) -> bool {
        let s = &mut self.sessions[s.0 as usize];
        let old = folded(s);
        let after = &s.log.entries()[old.map_or(0, |o| o.at as usize + 1)..];
        old.is_none_or(|o| o.gone == o.upto) && !after.iter().any(#[cold] |e| matches!(e.kind, log::USER | log::ASSISTANT))
    }

    /// 人输入 `/clear`：以后的请求从这里起，前面的一句都不带；会话还是这一个，正文、日志都留着。是一次什么都不留下的压缩，日志里的那一行
    /// 记成一次没有摘要的压缩，撤回、重开时都照压缩办。上下文是空的、正忙着的、写不进日志的交回为什么。
    #[lean]
    pub fn clear(&mut self, sid: SessionId, lp: &mut Loop) -> Result<(), &'static str> {
        let i = sid.0 as usize;
        let s = &mut self.sessions[i];
        if !matches!(s.st, St::Idle) || refresh(s, &mut self.io).is_err() {
            return Err(NOT_READ);
        }
        if self.blank(sid) {
            return Err(NO_CONTEXT);
        }
        self.forget(i, lp);
        let s = &mut self.sessions[i];
        let n = s.log.len() as u32;
        s.hand = Some(Default::default());
        let fold = Fold { at: n, upto: n, from: n, early: 0, merged: 0, asked: 0, gone: n, len: list::UNKNOWN, sealed: false, said: 0 };
        let head = tools::fill("{\"k\":\"compact\",\"upto\":%,\"trigger\":\"clear\",\"summary\":\"", &[N(n as u64)]);
        write(s, Some(fold), None, head, tools::fill(",\"before\":0,\"after\":0,\"at\":%}\n", &[N(fmt::now_ms())]), (0, 0));
        let mut lost = false;
        self.copy(i, lp, &mut #[cold] |_, u| lost |= matches!(u, Update::TurnEnd { .. }));
        if lost { Err(NO_LOG) } else { Ok(()) }
    }

    /// 见 [`Load`]。
    #[cold]
    #[inline(never)]
    fn gauge(&self, i: usize) -> Load {
        let s = &self.sessions[i];
        let (from, own) = (s.fold.as_ref().map_or(0, |f| f.upto as usize), self.owns(i, told(&s.log).1).is_some());
        Load { window: self.window(SessionId(i as u32)), now: self.used(i), own, pics: self.drawn(i, from) }
    }

    /// 照人要的 `hand` 有没有可压的；有的记下来，没有的不记。
    #[lean]
    pub(crate) fn foldable(&mut self, i: usize, hand: Hand) -> bool {
        let mut load = self.gauge(i);
        let s = &mut self.sessions[i];
        // 检查点还没有数过多长的（刚打开），照本地历史估的里面没有它：先当成和换掉的几行一样长，压的时候数过了再看。
        if let Some(f) = folded(s).filter(#[cold] |f| f.len == list::UNKNOWN && !load.own) {
            load.now += (size(s, 0, 0) - size(s, f.upto, 0)) / 4;
        }
        s.hand = Some(hand.into());
        let some = s.gist.as_ref().is_some_and(|g| !g.early || g.ask.is_none()) || choose(s, false, &load).is_some();
        if !some {
            s.hand = None;
        }
        some
    }

    /// 停下来等着摘要：下一次请求装不下了，或者是 `/compact` 在等（先要取模型资料的也算）。头要显示它就读这里。不内联：头的几处各展开一份，
    /// 平常走的多四百来字节。
    #[inline(never)]
    pub fn folding(&self, s: SessionId) -> bool {
        let s = &self.sessions[s.0 as usize];
        matches!(s.st, St::Start) && (s.hand.is_some() || s.gist.as_ref().is_some_and(|g| g.wait > 0))
    }

    /// 人要的压缩还没压完：这时打断的是它，不是一个回合。
    pub fn compacting(&self, s: SessionId) -> bool {
        self.sessions[s.0 as usize].hand.is_some()
    }

    /// 只剩最早几轮的摘要在记进日志（见 [`Core::linger`]）：不是一个回合，记完没有要画的，也不报结束。
    #[cold]
    pub fn filing(&self, s: SessionId) -> bool {
        matches!(&self.sessions[s.0 as usize].st, St::Copy(c) if c.last)
    }

    /// 对方说太长了：压小了马上再发，不算重试。没有可压的交回 false。
    #[lean]
    pub fn shrink(&mut self, i: usize, lp: &mut Loop) -> bool {
        let load = self.gauge(i);
        let s = &mut self.sessions[i];
        s.over = true;
        if choose(s, false, &load).is_none() {
            // 能压的都压了，太长的是历史：上次没合成的，下一次说话再合。在等这一次请求发完的，它不会再发了，现在就轮到。
            (s.fresh, s.tried, s.flat) = (true, 0, 0);
            self.hand_over(i, lp);
            return false;
        }
        s.st = St::Start;
        kick(lp, i, 0);
        true
    }

    /// 会话是不是像卡住了（见 [`Core::clogged`]）。画每一帧都问，平常的会话在这里就答完了。
    pub fn strained(&self, sid: SessionId, used: u64, window: u64) -> bool {
        let s = &self.sessions[sid.0 as usize];
        s.flops > 0 || window.wrapping_sub(1) < used.saturating_sub(1)
    }

    /// 会话卡住了没有，上下文用了 `used`、窗口有 `window`（0 是不知道）：到了压缩线，而上一份摘要没有写成的是
    /// `Some(true)`；超出了窗口的是 `Some(false)`。正在压的、正在写摘要的不算。
    #[lean]
    pub fn clogged(&self, sid: SessionId, used: u64, window: u64) -> Option<bool> {
        let s = &self.sessions[sid.0 as usize];
        if window == 0 || s.hand.is_some() || s.gist.is_some() {
            return None;
        }
        let failed = used >= line(window) && s.flops > 0;
        (failed || used > window).then_some(failed)
    }

    /// 后台那一份不要了：在写的断开，写好的扔掉。
    #[lean]
    pub fn forget(&mut self, i: usize, lp: &mut Loop) {
        let s = &mut self.sessions[i];
        s.flops = 0;
        if let Some(ask) = s.gist.take().and_then(|g| g.ask) {
            lp.del(ask.conn.fd());
            lp.timer_del(K_GIST | i as u32);
        }
    }

    /// 等着的时候打断了：到以后再等它以前的这一段不算等。
    #[cold]
    pub(crate) fn unwait(&mut self, i: usize) {
        if let Some(g) = self.sessions[i].gist.as_mut().filter(|g| g.ask.is_some()) {
            g.wait = 0;
        }
    }

    /// 主请求发完了，或者停下来等它了：轮到后台那一份。握手是占得最多的时候，不和主请求的握手、一段一段生成的请求体叠在一起。
    /// 早就开始了的交回 false。
    #[cold]
    pub fn follow(&mut self, i: usize, lp: &mut Loop) -> bool {
        let held = self.sessions[i].gist.as_deref_mut().is_some_and(|g| core::mem::take(&mut g.held));
        if held {
            self.hear(i, lp);
        }
        held
    }

    /// 后台那一份讲的几行变了（撤回了、日志在外面改过）的话，不要了。
    #[cold]
    pub(crate) fn recheck(&mut self, i: usize, lp: &mut Loop) {
        let s = &self.sessions[i];
        if s.gist.as_ref().is_some_and(|g| s.log.kept(g.rev) < g.rows) {
            self.forget(i, lp);
        }
    }

    /// 发请求以前、`/compact` 和它等的东西到了：该压的压。交回 true 的停在这里，好了再来；false 的没有要等的，请求照发。
    #[lean]
    pub fn press(&mut self, i: usize, lp: &mut Loop) -> bool {
        if self.other(i) && self.recount(i, lp) {
            return true;
        }
        self.recheck(i, lp);
        let load = self.gauge(i);
        let s = &mut self.sessions[i];
        // 不能再往下走了：下一次请求装不下，或者人、报了太长的在等。
        let tight = tight(&load);
        // 不自动压的，连一条回答都放不下了，和对方报了太长一样办。
        s.over |= tight && line(load.window) == u64::MAX;
        let full = s.hand.is_some() || s.over || tight;
        // 压完以后顺手合的最早几轮从不等；装不下又有别的可压的，让给它。
        let busy = s.gist.as_ref().is_some_and(|g| g.early && !g.now && g.ask.is_some());
        // 检查点还没数过多长的，什么请求都拼不出来。
        let fold = if let Some(fold) = folded(s).filter(|f| f.len == list::UNKNOWN) {
            fold
        } else if busy && !full {
            return false;
        } else if let Some(g) = s.gist.as_mut().filter(|_| !busy) {
            if g.ask.is_some() {
                if !full {
                    g.wait = 0;
                } else if g.wait == 0 {
                    g.wait = fmt::mono_ms();
                }
                if full {
                    s.st = St::Start;
                    self.follow(i, lp);
                }
                return full;
            }
            if g.early {
                let now = g.now;
                if !settle(s, false) {
                    // 靠它压的，照没有写成的再看。
                    if !now {
                        return false;
                    }
                    (s.st, s.missed) = (St::Start, s.missed.saturating_add(1));
                }
                lp.timer(0, K_KICK | i as u32);
                return true;
            }
            // 又附了一次要求的，上一份不再带：写这一份时它在历史里。
            let f = g.fold;
            Fold { at: s.log.len() as u32, early: 0, asked: if wants(s) { 0 } else { f.asked }, ..f }
        } else {
            let next = choose(s, false, &load);
            if busy && next.is_some() {
                self.forget(i, lp);
            }
            match next {
                Some((fold, false)) => fold,
                Some((fold, true)) => return self.summarize(i, fold, None, lp),
                None => {
                    self.sessions[i].over = false;
                    return !busy && self.merge(i, lp);
                }
            }
        };
        let s = &mut self.sessions[i];
        s.st = St::Fold(List::new(Fold { sealed: preset::denied(s.off, "shell"), ..fold }));
        lp.timer(0, K_KICK | i as u32);
        true
    }

    /// 压完以后看一次：清单太长的（这一次给没说完的那一轮写的摘要不算，下一次就不带了）合最早的几轮，见 [`find`]；关掉了自动压缩的不合。交回
    /// true 的在找到哪为止。
    #[lean]
    fn merge(&mut self, i: usize, lp: &mut Loop) -> bool {
        let load = self.gauge(i);
        let s = &mut self.sessions[i];
        let Some(f) = s.fold.as_deref().copied().filter(|_| core::mem::take(&mut s.fresh)) else { return false };
        if !lengthy(&s.log, &f, load.window) || merged(&s.log, Some(f)).is_some() {
            return false;
        }
        let now = load.size(s, f.upto, f.len);
        find(s, f, &load, now);
        lp.timer(0, K_KICK | i as u32);
        true
    }

    /// 请模型写摘要，接在和请求一样的历史后面，前缀缓存都用得上。发不出去的也算一次没写成；少了密钥、地址的，再试也一样。
    /// `within` 不是 `None` 的合最早的几轮：历史只有它们的清单，写不超过这么多 token。
    #[lean]
    fn summarize(&mut self, i: usize, fold: Fold, within: Option<u64>, lp: &mut Loop) -> bool {
        // `/compact` 没有经过 [`Core::start_request`]：那里看的，这里也要看。
        let (lack, vision, load) = (self.lack(i, lp), self.vision(i), self.gauge(i));
        if lack.as_deref() != Some("") {
            let s = &mut self.sessions[i];
            s.st = St::Start;
            // 正在取资料的，取完了会叫醒它。
            if lack.is_some() {
                s.flops = opt::TRIES.get();
                lp.timer(0, K_KICK | i as u32);
            }
            return true;
        }
        let Core { conf, sessions, io, trust, .. } = self;
        let s = &mut sessions[i];
        s.st = St::Start;
        lp.timer(0, K_KICK | i as u32);
        // 同对方说它自己也太长了：不写了，只留标题。
        if within.is_none() && !fits(s, &load, fold.upto) {
            s.flops = opt::TRIES.get();
            return true;
        }
        let route = s.route(conf).clone();
        let (early, old) = (within.is_some(), if within.is_some() { Some(fold) } else { s.fold.as_deref().copied() });
        let asked = match within {
            Some(n) => tools::fill(prompt::WITHIN, &[N(n)]),
            None => String::from(s.hand.as_ref().map_or("", |h| &h.asked)),
        };
        let most = most(&route, if s.cap > 0 { ahead(s, &load, fold.upto) } else { load.now }, load.window);
        let sees = vision || conf.helper();
        // 不知道看不看得了图的，头一次没有写成就去掉图，可能就是为了它。
        let vision = vision && (s.flops == 0 && !s.dud || route.image.get() != Image::Unsure);
        let mut plan = Plan::new(&s.log, fold.upto as usize, old, &route, most, &s.conf(conf).system, vision, s.shut(), Some(&asked), s.seed(), io);
        #[cfg(feature = "agent")]
        plan.equip(&self.kit.defs);
        // 工具说明和平常的请求一样，缓存才用得上。
        plan.aided(sees);
        // 留着的那条连接是正在干活的一轮的：另开一条，写完就关。
        let (Ok(conn), Ok(out)) = (dial(&route, s.seed(), plan.len(), (most, s.cap), None, trust.clone(), io), fsx::nameless(&s.dir).and_then(Out::new)) else {
            s.flops += 1;
            return true;
        };
        let ask = Some(Ask { conn, plan, sse: api::Sse::new(route.api(), 0), reply: Reply::default() });
        // 检查点还没有记的，就是为了现在压；没有记的那一行撤不掉。
        let now = early && fold.at as usize >= s.log.len();
        s.gist = Some(Box::new(Gist { fold, rev: s.log.rev(), rows: fold.upto.max(old.filter(#[cold] |_| !now).map_or(0, |f| f.at + 1)), ask, wait: 0, held: true, early, now, pick: Pick::new(out), usage: Default::default(), route }));
        true
    }

    /// 写摘要的那条连接有动静了。写完了、没写成的，等着它的接着走；没有等着的什么都不做，下一次发请求以前再看。
    #[lean]
    pub fn hear(&mut self, i: usize, lp: &mut Loop) {
        self.recheck(i, lp);
        let Core { sessions, io, tmp, conf, .. } = self;
        let Session { gist, flops, missed, log, own, st, .. } = &mut sessions[i];
        // 还没轮到它的，是域名解析好了。
        let Some(Gist { ask, wait, early, now, pick, usage, route, held: false, .. }) = gist.as_deref_mut() else { return };
        let Some(one) = ask else { return };
        let asked = one.conn.asked();
        let (step, more) = one.step(log, io, tmp, Ear::Gist(pick));
        let Ask { conn, sse, reply, .. } = one;
        // 发完了，同 [`Core::net`]：生成正文用过的不留着。
        if !asked && conn.asked() {
            lp.spent();
        }
        let token = K_GIST | i as u32;
        // 说完了就收尾，不等它后面的用量。
        if step == Step::Pending && !reply.finished && !reply.done {
            watch(token, conn, lp);
            // 要发的还在硬盘上：同 [`Core::net`]。
            if let Some(moved) = more {
                lp.del(conn.fd());
                lp.timer(if moved { 0 } else { NAP_MAX_MS }, token);
            }
            return;
        }
        lp.del(conn.fd());
        if *wait > 0 {
            kick(lp, i, 0);
        }
        if reply.finished && reply.error.is_empty() && reply.fault.0.is_empty() && reply.calls.is_empty() && pick.done() {
            *usage = paid(reply, route, own.as_ref().unwrap_or(&conf.route));
            if *wait > 0 {
                *wait = (fmt::mono_ms() - *wait).max(1);
            }
            *ask = None;
        } else {
            let (status, said) = if reply.error.is_empty() { (conn.status(), &conn.said) } else { (reply.code, &reply.said) };
            // 正等着它、它带的思考对方又不认的：去掉再写，同发请求时一样。没有等着的，那一次请求自己会碰到；等着的时候打断了的也不写，
            // 重数完了就会接着发请求。
            let unsealed = sse.api.unsealed(status, said);
            let seal = *wait > 0 && matches!(st, St::Start) && unsealed;
            // 它自己也太长的，再写也一样；对方说不要再来的也是（去掉思考就不一样了的除外）：不再试，只留标题。
            let over = conn.fatal && !unsealed || fault::sort(status, said.as_bytes(), false).1;
            *missed = missed.saturating_add(*now as u8);
            *flops = if *early { *flops } else if over { opt::TRIES.get() } else { *flops + 1 };
            *gist = None;
            if seal {
                self.unsealed(i, lp);
            }
        }
    }

    /// 接着数检查点有多长。数完了：压缩的那一行已经写了的，接着走；还没写的，光换说完的几轮还过半，去写摘要，不然写下那一行。
    #[cold]
    #[inline(never)]
    pub fn fold(&mut self, i: usize, lp: &mut Loop, sink: Sink) {
        let s = &mut self.sessions[i];
        let St::Fold(l) = &mut s.st else { return };
        if let Some(moved) = body::tally(l, &s.log, &mut self.io) {
            let ms = s.nap(moved);
            return lp.timer(ms, K_KICK | i as u32);
        }
        let (mut fold, aim, upto) = (Fold { len: l.made, ..l.fold }, l.aim, l.i);
        s.st = St::Start;
        lp.timer(0, K_KICK | i as u32);
        match aim {
            // 找到到哪为止了：再数那几轮的清单有多长。
            Aim::Find(..) => {
                if upto > fold.from {
                    let asked = if fold.covered(&s.log, upto) { fold.asked } else { 0 };
                    let mut l = List::new(Fold { upto, early: 0, asked, ..fold });
                    l.aim = Aim::Early;
                    s.st = St::Fold(l);
                }
                return;
            }
            Aim::Early => {
                self.summarize(i, fold, Some(share(self.window(SessionId(i as u32)), opt::MERGE_TO.get()) / 4), lp);
                return;
            }
            Aim::All if (fold.at as usize) < s.log.len() => return (s.fold, s.fresh) = (Some(Box::new(fold)), true),
            Aim::All => {}
        }
        let load = self.gauge(i);
        let s = &mut self.sessions[i];
        // 压完占多少照字节数的比例估。教学压完还要再写一遍；头一次压的，`was` 里有原来的那一份。
        let sum = s.gist.as_ref().map_or(0, |g| g.pick.to - g.pick.from);
        let mut again = String::new();
        if s.fold.is_none() {
            prompt::guide(s.taught, &mut again);
        }
        // 记忆、技能的列表每次都要再抄一遍，`told` 的低 32 位是它们有多长。
        let (now, was) = (load.size(s, fold.upto, fold.len + sum + again.len() as u64 + s.told.iter().map(|t| *t as u32 as u64).sum::<u64>()), s.fold.as_ref().map_or_else(|| load.size(s, 0, 0), |f| load.size(s, f.upto, f.len)));
        let (before, window) = (load.now, load.window);
        let after = before * now / was.max(1);
        if s.gist.is_none() && after > line(window) / 2 && let Some((all, true)) = choose(s, true, &load).filter(#[cold] |x| fits(s, &load, x.0.upto)) {
            self.summarize(i, all, None, lp);
            return;
        }
        // 换上也短不了多少，前缀缓存就白丢一次。摘要太长的算没写成，人附了要求的照换；光换标题的，不值得写摘要就不压了（要短多少见 [`least`]）。
        let poor = #[cold] |least: u8| now >= was || now * 100 > was * (100 - least as u64);
        // 清单太长的，光是聊天的会话每次都不会变短：先合最早的几轮。合过了还是这样、没有合成的，才照平常的看；连着几次没有合成的，不压就发不出去了
        // 才再试。
        let key = fold.upto ^ window as u32;
        if s.gist.is_none() && s.tried != key && poor(opt::LEAST.get() as u8) && lengthy(&s.log, &fold, window) && ((s.missed as u32) < opt::TRIES.get() || least(s, &load) == 0) {
            s.tried = key;
            return find(s, fold, &load, was);
        }
        let least = if sum > 0 { 0 } else { least(s, &load) };
        if poor(least) && (sum == 0 || !wants(s)) {
            if sum > 0 {
                (s.gist, s.flops) = (None, s.flops + 1);
                return;
            }
            (s.flat, s.scant) = (key, if now < was { least } else { 0 });
            if s.hand.is_some() && choose(s, false, &load).is_none() {
                // 压完就换预设的，换了就好：头会说换成了哪一张。
                if s.hand.as_ref().is_some_and(|h| h.then.is_none()) {
                    let cut = 100_u64.saturating_sub((now * 100).div_ceil(was.max(1)));
                    let why = if cut > 0 { tools::fill("%%%", &[S(POOR_FOLD), N(cut), S("%")]) } else { NO_FOLD.into() };
                    sink(SessionId(i as u32), &Update::TurnEnd { stop: StopReason::EndTurn, error: Some(&why) });
                }
                self.done(i, true, lp);
            }
            return;
        }
        // 换掉的几行里带过的事实跟着没了：把那时最后的几样写在检查点后面。
        let (facts, taught, told) = (core::mem::take(&mut s.facts), s.taught, s.told);
        let [memory, list] = recall_facts(s, 0, fold.upto as usize, prompt::ALL_FACTS, &mut self.io);
        // 压完就换预设的照新的：刚关掉的不再告诉一遍。
        let off = s.hand.as_ref().and_then(|h| h.then.as_ref()).map_or(s.off, |t| preset::off(&t.0));
        preset::mute(off, &mut s.facts, &Default::default());
        let mut context = prompt::due(core::mem::replace(&mut s.facts, facts), &mut Default::default());
        // 教学也是：讲过的，照新的预设再讲一遍；只在留着的几行里讲过的，模型还看得到，不再讲。
        let gone = core::mem::replace(&mut s.taught, taught);
        if gone != 0 {
            let was = core::mem::replace(&mut s.off, off);
            let all = s.lessons();
            prompt::guide(all & (gone | !taught), &mut context);
            (s.off, s.taught) = (was, s.taught | all);
        }
        // 记忆、技能的列表只在换掉的几行里带过的才抄：在留着的几行里的，还看得到。
        s.told = told;
        if off & (preset::MEMORY | preset::SHELL) == 0 {
            context += &memory;
        }
        if off & preset::SHELL == 0 && list != skills::NONE {
            context += &list;
        }
        active(i, s, &self.jobs, fold.upto, off, &mut context);
        self.going(i, fold.upto, off, &mut context);
        let s = &mut self.sessions[i];
        let gist = s.gist.take();
        if gist.is_some() {
            // 有了摘要的，长度等那一行写完再数。
            *if wants(s) { &mut fold.asked } else { &mut fold.early } = fold.at + 1;
            fold.len = list::UNKNOWN;
        }
        let head = "{\"k\":\"compact\",\"upto\":%,\"trigger\":\"%\",\"list\":%,\"early\":%,\"merged\":%,\"asked\":%,\"gone\":%,\"context\":\"@\",\"summary\":\"";
        let by = if s.hand.is_some() { "manual" } else { "auto" };
        let head = tools::fill(head, &[N(fold.upto as u64), S(by), N(fold.from as u64 + 1), N(fold.early as u64), N(fold.merged as u64), N(fold.asked as u64), N(fold.gone as u64), S(&context)]);
        // 等了摘要多久，没有等的是 0。
        let ms = gist.as_ref().map_or(0, |g| g.wait);
        // 压完占多少，是照现在的模型估的：以后换了的不照它（[`told`]）。
        let tail = tools::fill(",\"for\":\"@\",\"ms\":%,\"before\":%,\"after\":%,\"at\":%}\n", &[S(&s.route(&self.conf).model), N(ms), N(before), N(after), N(fmt::now_ms())]);
        write(s, Some(fold), gist, head, tail, (before, after));
        self.copy(i, lp, sink);
    }

    /// 接着写压缩的那一行：写进盘一块再抄一块，多长的摘要都只占这两块。写完了，请求接着发；是 `/compact` 的到此为止，这时说过的话照平常说。
    #[lean]
    pub fn copy(&mut self, i: usize, lp: &mut Loop, sink: Sink) {
        let s = &mut self.sessions[i];
        let St::Copy(c) = &mut s.st else { return };
        let out = s.log.out();
        while let Some(text) = c.text.as_ref().filter(|_| c.from < c.to) {
            if s.log.landed().is_none() {
                return;
            }
            let n = BLOCK.min((c.to - c.from) as usize);
            match text.read_now(&mut self.io[..n], c.from, true) {
                Ok(n) if n > 0 => {
                    out.append(self.io[..n].to_vec());
                    (c.from, c.wrote) = (c.from + n as u64, c.wrote + n as u64);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return lp.timer(NAP_MAX_MS, K_KICK | i as u32),
                // 读不回来了：这一行到此为止，是坏行，当成没写进日志的报出来。
                _ => (s.fault, c.to, c.tail) = (true, c.from, "\n".into()),
            }
        }
        let St::Copy(c) = core::mem::replace(&mut s.st, St::Start) else { return };
        let (len, whole) = (c.wrote + c.tail.len() as u64, c.tail.len() > 1);
        out.append(c.tail.into_bytes());
        let kind = if !whole { log::BAD } else if c.fold.is_some() { log::COMPACT } else { log::OTHER };
        let wrote = if s.log.close(kind, len, c.meta) && whole { s.log.landed() } else { Some(false) };
        // 没有哪一轮等着它，后面不会再重写 `meta.json` 了：趁现在写，时刻不变。摘要太长的，从日志末尾看不出上一轮写完了（见 [`meta::read`]）。
        if c.last || s.hand.is_some() {
            write_meta(s, &self.conf);
        }
        lp.spent(); // 选哪几行、数长度、写那一行用过的，不和接着生成的请求叠在一起
        lp.timer(0, K_KICK | i as u32);
        let Some(fold) = c.fold else {
            if c.last {
                self.done(i, false, lp);
            }
            return;
        };
        self.drawn.set(None);
        // 有摘要的，长度还没有数。
        s.dud = fold.len != list::UNKNOWN && (s.dud || s.flops >= opt::TRIES.get());
        (s.fold, s.flops, s.missed, s.over, s.fresh) = (Some(Box::new(fold)), 0, 0, false, true);
        // 清空的没有抄事实，都要重新带。关着的几样没有抄，模型那边已经没有了，不用再说一声不再适用。
        if s.off != 0 || fold.gone == fold.upto {
            recall_facts(s, 0, s.log.len(), prompt::ALL_FACTS, &mut self.io);
        }
        s.stale = true;
        let sid = SessionId(i as u32);
        if wrote != Some(false) {
            sink(sid, &Update::Compacted { line: fold.at + 1, before: c.before, after: c.after });
        }
        // 抄事实走到了启动的那一段：回合还长着，不留到它结束。
        crate::base::split::settled();
        if s.hand.is_none() {
            return;
        }
        match wrote {
            Some(true) => {}
            Some(false) => refuse(i, NO_LOG, sink),
            // 还在写：没写成的到时候报出来（[`Core::landed`]）。
            None => s.owe(s.log.len() - 1, Said::default()),
        }
        // 知道没有写成的不换预设；还在写的先换了，后来没写成的照样报出来（同换模型：记不下的，这一次运行里照样算数）。
        self.done(i, wrote != Some(false), lp);
    }

    /// 说完就退出的，还有一件事没有做完：最早几轮的摘要在写的等它写好，记进日志，不然每次都从头写，会话越来越长。交回还要不要等。
    #[lean]
    pub fn linger(&mut self, sid: SessionId, lp: &mut Loop) -> bool {
        let i = sid.0 as usize;
        // 没有打开成的。
        if i >= self.sessions.len() {
            return false;
        }
        self.recheck(i, lp);
        let s = &mut self.sessions[i];
        // 正在记的不剩几下了，记完再走。
        if matches!(s.st, St::Copy(_)) {
            return true;
        }
        if core::mem::replace(&mut s.stays, 1) == 2 {
            return false;
        }
        let Some(g) = s.gist.as_ref().filter(|g| g.early && matches!(s.st, St::Idle)) else { return false };
        if g.ask.is_some() {
            self.follow(i, lp);
            return true;
        }
        lp.timer(0, K_KICK | i as u32);
        settle(s, true)
    }

    /// 别的窗口要打开会话 `i`：它只剩摘要没有写完的，不写了，让开（见 [`Core::linger`]），下次再写。交回让不让。程序还要等别的会话
    /// 做完的不算，它不会马上就走，见 [`Core::spare`]。
    #[lean]
    pub(super) fn leaves(&mut self, i: usize) -> bool {
        let more = self.standing(SessionId(i as u32)) != (0, None) || self.hosting();
        let s = &mut self.sessions[i];
        // 正在记摘要的，记完就空闲了；这时又说了话的不算。
        let done = s.idle() || matches!(&s.st, St::Copy(c) if c.last) && s.pending.is_empty();
        let yes = s.stays > 0 && done && !more && !s.roused();
        if yes {
            s.stays = 2;
        }
        yes
    }

    /// 人要的那一次到头了：说好压完就换的预设，`swap` 时换上；这时说过的话照平常说。
    #[lean]
    fn done(&mut self, i: usize, swap: bool, lp: &mut Loop) {
        let (s, sid) = (&mut self.sessions[i], SessionId(i as u32));
        let (hand, said) = (s.hand.take(), core::mem::take(&mut s.pending));
        s.st = St::Idle;
        if let Some((raw, usual)) = hand.and_then(|h| h.then).filter(|_| swap) {
            self.after(sid, raw, usual, lp);
        }
        self.change_over(i, lp);
        if !said.is_empty() {
            self.say_all(sid, said, lp);
        }
    }
}
