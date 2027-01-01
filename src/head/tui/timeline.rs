//! 正文：一个会话的条目（用户的话、回答、步骤段、结束行）的排版和视口。属于 head 层。
//!
//! 界面不保存对话。这里只有一张条目索引（每条 12 字节：对应日志的哪几行、种类、当前宽度下的行高），
//! 排好的行只为和视口相交的那几个条目留着，滚出去就丢，翻回来时从日志读了重排。
//! 一条可以有几千行（一个回合几百次请求的步骤段、一条长回答、点开的一步的全文）：它只留视口用得到的那一截，
//! 另记一张「从哪接着排」的记号表（每个记号 12 字节：步骤段大约每次请求一个，一段字每 4 kB 一个），
//! 滚到哪就从最近的记号排出那一屏。
//! 正在收的那一次回答（日志里还没有的那一行）当作日志的下一行，索引不分这两种来源；它的思考、字都向核心读。
//! 正在收的字界面只留最后一个记号以后的那一截（`Live::tail`）：流式的每一帧从那个记号接着排，不读盘；
//! 再往前的向核心读，写进日志以后从日志排。
//! 滚动位置是「条目序号 + 条目内的行偏移」，不需要知道整段历史有多高。
//! 日志的一行可以有几百 kB（一段长思考加几十条命令）：核心记着里面几个部件在哪，这里一次只读一步（一段思考、一次调用），
//! 用一块 4 kB 的缓冲分块扫，只留画得出来的那几行（[`Step`]），用的内存不随一行有多长涨。进行中的段和走完的段是同一种
//! 排法。

use crate::base::split::lean;
use super::geo::{self, Geo};
use super::jobs::{self, Ended};
use super::md::{LONG, Md, NO_OFF, block_start, flank};
use super::md_table::Table;
use super::screen::{Screen, fnv};
use super::style::{BOLD, Bg, DECOR, FILE, LIT, Line, REVERSE, Role, Sty, UNDER};
use super::term::Clip;
use super::win::{self, Mark, Meta, Win};
use super::{meter, opt, path, text, theme, titles, tx, words};
use crate::base::split::boot;
use crate::base::{fmt, json};
use crate::core::acp::{NO_LOG, StopReason, ToolStatus, Update};
use crate::core::{Core, SessionId, log, peers};
use bang::Own;

pub mod export;

pub const UNK: u16 = u16::MAX;
/// 段的头一行只算它的调用（它的思考和字属于前面的条目）。
const CALLS_ONLY: u8 = 1;
/// 走完以后不收成概要的段：人点开了的；配置写了不收的（`tui.timeline_fold`），一来就是。
const EXPANDED: u8 = 2;
/// 走完了、人可能还在看里面的步骤的段：先不收成概要，见 [`View::shut`]。
const STAY: u8 = 8;
/// 一条回答接在断了的一截后面，中间隔着思考（见 [`View::carry`]）。
const AFTER_CUT: u8 = 4;
/// 人在它最新的那一行看过的回答：写过一屏也不停在它的开头，见 [`View::draw`]。
const SEEN: u8 = 16;
/// 配置写了不收的时候，走完了、头上也没有概要那一行的段，见 [`View::single`]。
const SINGLE: u8 = 32;
/// 正在流的参数只留开头这么长（预览用不到更多）。
const KEEP_MAX: usize = 4096;
/// 读日志的一块。
pub const CHUNK: usize = 4096;
/// 正在收的回答新到的字攒到这么多还没有人排（不画帧的时候），就不再往下攒，见 [`View::sync`]、[`View::apply`]。
const UNLAID: usize = 4 * CHUNK;
/// 思考至少留最后这么多字节（80 列的窗口里预览十五行都在里面，默认是十行），每多出一个 `TAIL_STEP` 丢掉前面的几行。
/// 预览的几行中文比它长的时候（十五行时是宽过 256 列）多留，见 [`thought_keep`]。
const TAIL_KEEP: usize = 6144;
const TAIL_STEP: usize = 2048;
/// 命令预览的一行（收拾好的）、标题里的说明最多留这么多字节（画的时候本来就截到一行宽）。
pub const LINE_KEEP: usize = 1024;
/// 跟着底部时步骤段比一屏多留这么几行：尾巴重排以后矮了几行（打断的命令收起输出）不用回头去日志里补。
const TAIL_SLACK: usize = 16;
/// 一行的尾巴读这么多：回答的用量、型号、几个时刻都在里面（型号长得出奇的那一行就整行读）。
const TAIL_READ: usize = 512;
/// 最近排过的几步（见 [`View::near`]）合计至多这么重。
const NEAR_KEEP: usize = 12 << 10;
/// [`Step::rows`] 里，上一行折下来的一行的开头有它。留着的字里没有制表符：早换成了空格。
const FOLDED: char = '\t';
/// 步骤段的记号之间至少隔这么多行。
const STEP_GAP: usize = 16;
/// 滚出视口的条目留一个壳（记号表和概要行；排好的行放掉），回来的时候不用把它从头数一遍。
/// 至多留这么几个，记号一共至多这么多个（每个 12 字节）；多出来的从最久没看的丢起。
const SHELLS: usize = 6;
const SHELL_MARKS: usize = 512;

/// 见 [`View::place`]。
pub type Place = (u32, u8, u16);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    User,
    Reply,
    Steps,
    Done,
    Compact,
    Preset,
}

/// 索引里的一条。`n`：步骤段是它占日志的几行，结束行是它在用量表里的下标，断了接着说的回答是头一截后面还有几行（见 [`end_of`]）。`open` 是点开的那一步（从 1 数，0 是没有）。
#[derive(Clone, Copy)]
struct Item {
    line: u32,
    n: u16,
    h: u16,
    open: u16,
    kind: Kind,
    flags: u8,
}

const _: () = assert!(core::mem::size_of::<Item>() == 12);

/// 后台命令结束了、回报还没有交给模型的，日志里还没有它：`line` 是这一位加上命令的编号，排在所有别的后面（见 [`View::dues`]）。
const LATE: u32 = 1 << 31;

/// 一条回答的末一截在日志的哪一行：断了又接着说、中间没有别的，几截是同一条。
fn end_of(it: &Item) -> u32 {
    it.line + it.n as u32
}

/// 一行的槽里画什么（`Meta::gut`）。`Meta::hit` 是点它点了什么：1 是概要行，再大是第几步加 2（一步的标题、预览、点开的内容
/// 都是它，照旧版整块可点）。
const G_BAR: u8 = 1;
const G_SPIN: u8 = 2;
const G_QUEUED: u8 = 3;
const G_DIM_BAR: u8 = 4;

/// 步骤段的记号落在写进了日志的一步的前面：`off` 是段的第几行日志，`aux` 的低 16 位是到这里排了几步，高 16 位是这一步是
/// 这一行的第几个部件（0 是思考，k 是第 k 个调用）。这几步有没有结果都一样：一步占几行只看它自己，除了点开着的、预览着
/// 输出的那一步（见 [`View::recount`]）。
const NO: u32 = 0xffff;
/// 一段字的记号（`kind` 是这一条里的第几段）：从原文的 `off` 起解出来的字去掉头 `aux` 个字节，就是第 `rows` 行的开头。
/// 带这一位的是另一种：这一段一共 `rows` 行。
const END: u8 = 0x80;
/// 带这一位的是自动展开的一段思考里的：是第几步记在 `aux` 的第 15 位起的 16 位，见 [`View::unfold`]。
const AUTO: u8 = 0x40;
const AUTO_AT: u32 = 15;
/// 从这样的起点接着读命令：这是参数的开头，命令要照 JSON 从头找（见 [`pour`]）。
const HEAD: u32 = 1 << 31;
/// 一段字攒到这么长还没换行就先把折好的行排出去。
const FLUSH: usize = 2048;

struct Laid {
    item: u32,
    /// 只留一截：`rows` 的头一行是这一条的第 `at` 行。`meta` 和它一样长。
    rows: Vec<Line>,
    meta: Vec<Meta>,
    at: u16,
    marks: Vec<Mark>,
    /// 点开的那一步、用户的话里面的记号。
    subs: Vec<Mark>,
    /// 回答里最近排过的那张表格的列宽。
    tab: Table,
    /// 走完的段的概要行。
    sum: Line,
    /// 0 是新的；1 是尾巴要重排；2 是整个重排。
    stale: u8,
    /// 行高是 16 位的，一条至多 `UNK - 1` 行：超出来的不排，最后一行改成写明省略了这么多行（0 是没有超）。
    /// `plus`：这个数只少不多（尾巴是从一个行号已经顶到头的记号接着数的）。
    more: u32,
    plus: bool,
    /// 进行中的段：上一次排的时候，没有结果的头一步是第几步（都有了就是下一步）。从它起画的样子会变。
    loose: u16,
    /// 正在收一条回答：到第几行为止都定了，手里有的留着，不再读。前面的步都算，正在收的思考点开着的，到它里面最后一个记号为止。没有在收的是 0。
    solid: u16,
    /// 那时还差几个结果（[`View::pending`]）：下一次排的时候照它算正在跑的换到了哪一步。
    wait: u16,
}

/// 一个回合的用量，画结束行用。
#[derive(Clone, Copy, Default)]
struct Stat {
    ms: u32,
    tokens: u32,
    input: u32,
    cache: u32,
    rate: u16,
    /// 结束时的本地时刻（一天里的第几分钟）。
    minute: u16,
    model: u8,
}

/// 正在跑的回合攒着的数。
#[derive(Default)]
struct Acc {
    on: bool,
    at: u64,
    input: u64,
    output: u64,
    cache: u64,
    gen_out: u64,
    gen_ms: u64,
    model: u8,
}

/// 思考的尾巴：预览只画最后几行（`tui.timeline_thought_rows`），整段不留着。
#[derive(Default)]
struct Tail {
    s: String,
    /// 一共多少字节；`s` 前面丢掉了多少（开头的空白不算）。
    len: u64,
    cut: u32,
    /// 对方明说是摘要：里面有标题，见 [`titles`]。
    summary: bool,
}

impl Tail {
    /// `width` 是预览折行的宽度：前面只在折出来的一行的开头丢，留下的照样折，和整段从头折是同样的行。
    fn feed(&mut self, p: &str, width: usize) {
        self.len += p.len() as u64;
        let keep = thought_keep(width);
        let step = |t: &Tail| (t.cut as usize + t.s.len()).saturating_sub(keep) / TAIL_STEP * TAIL_STEP;
        let before = step(self);
        self.s.push_str(if self.s.is_empty() && self.cut == 0 { p.trim_start() } else { p });
        // 丢到哪只看内容、总长和宽度，和这一段是分几次到的无关：正在收的和事后从日志读的留下的是同一截。
        // 总长每过一个 `TAIL_STEP` 的倍数丢一次（丢到的地方在这个倍数前面一点，不是每来一截都重算）。
        let target = step(self);
        if target > before {
            let t = target - self.cut as usize;
            let bytes = self.s.as_bytes();
            let from = bytes[..t].iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
            let end = bytes[t..].iter().position(|&b| b == b'\n').map_or(bytes.len(), |i| t + i);
            let mut rows = Vec::new();
            text::wrap(&self.s[from..end], width, &mut rows);
            let n = from + rows.iter().rev().find(|r| r.0 as usize <= t - from).map_or(0, |r| r.0 as usize);
            if self.summary {
                return self.shed(n);
            }
            self.s.drain(..n);
            self.cut += n as u32;
        }
    }

    /// 从头读一遍。
    #[cold]
    fn soak(&mut self, src: &mut Src, buf: &mut Vec<u8>, spot: Spot, width: usize) {
        pour(src, buf, spot, 0, &mut #[cold] |_, _, p| {
            self.feed(p, width);
            true
        });
    }

    /// 摘要丢掉前面的 `n` 个字节：最近的标题在里面的，留着。
    #[cold]
    fn shed(&mut self, n: usize) {
        let front = titles::front(&self.s[..n]);
        self.s.replace_range(0..n, &front);
        self.cut += (n - front.len()) as u32;
    }
}

/// 排得满 `rows` 行、每行 `width` 列要多少字节：一行中文每列 1.5 字节，再留一点余量。
fn fill(rows: opt::Opt, width: usize) -> usize {
    rows.get() as usize * 8 / 5 * width
}

/// 正在收的参数，看开头多少字节。
fn look_at(width: usize) -> usize {
    KEEP_MAX.max(fill(opt::PREVIEW_ROWS, width))
}

/// 思考的尾巴留多少字节。
fn thought_keep(width: usize) -> usize {
    TAIL_KEEP.max(fill(opt::THOUGHT_ROWS, width))
}

/// 内容宽 `cw` 列时思考的预览折成多宽（前面有两格的竖线）。
fn thought_w(cw: usize) -> usize {
    cw.saturating_sub(2)
}

/// `s` 开头不超过 `room` 字节、又不切开一个字的那一截有多长。
fn keep(s: &str, room: usize) -> usize {
    (0..=room.min(s.len())).rev().find(|&n| s.is_char_boundary(n)).unwrap_or(0)
}

/// `s` 从第 `n` 个字节起的，`n` 落在半个字上的从那个字起，过了末尾的是空的。正在收的回答，前面一截要从日志读回来（见 [`Live::tail`]），
/// 日志在外面被改过，读回来的就不是收到的那些字，照它数的位置在两边都不作数：按位置取字的都经过这里和 [`keep`]。
fn rest(s: &str, n: u32) -> &str {
    &s[keep(s, n as usize)..]
}

/// 一次调用的参数里排版用得到的。命令和点开的全文一样折行（见 [`Flow`]），`win` 只留预览的头几行，别的只数有几行。
struct Args<'a> {
    name: String,
    desc: String,
    path: String,
    head: String,
    cmd: Flow<'a>,
    win: Win<'a>,
}

/// 折命令时手里拿着的：还没折完的一行、折在哪几处、折好的头几行。
type Room = (String, Vec<(u32, u32)>, Vec<Line>, Vec<Meta>);

/// 一步（一段思考、一次调用）画出来是什么样：标题，和标题下面预览的几行（折好、截好了）。大小和它在日志里有多长无关。
struct Step {
    line: u32,
    /// 是日志第 `line` 行的第几个部件：0 是思考，k 是第 k 个调用。
    part: u16,
    icon: char,
    /// 图标的样式。
    tone: Sty,
    /// `named`：标题是模型写的说明。
    label: String,
    named: bool,
    shell: bool,
    /// 每行后面带换行，几行接成一段字：一行一份的话，分配器的格子和 `String` 自己占的比短的行还多。
    rows: String,
    /// 命令后面还有几行没预览（折好以后数的）。
    more: u32,
    /// 命令的输出的最后几行（见 [`cut`]，和 `rows` 一样是一段字），和它们是照日志第几行的结果取的；0 是还在跑。
    out: (u32, String),
}

impl Step {
    /// 在堆上占多少字节。
    fn weight(&self) -> usize {
        size_of::<Step>() + self.label.capacity() + self.rows.capacity() + self.out.1.capacity()
    }

    /// 一段思考。`ms` 是想了多久，`len` 是它的原文有多长（还转义着；照它估 token 数）。
    fn thought(t: &Tail, line: u32, ms: u64, len: u32, running: bool, cw: usize) -> Step {
        let mut label = String::from((if running { tx::THINKING } else { tx::THOUGHT }).get());
        label.push_str(words::sep());
        meter::elapsed(ms, &mut label);
        if len > 0 {
            label.push_str(words::sep());
            meter::short((len as u64 / 3).max(1), &mut label);
        }
        Step { line, part: 0, icon: opt::ICON_THINK.char(), tone: theme::DIM, label, named: false, shell: false, rows: last_rows(&t.s, cw), more: 0, out: Default::default() }
    }

    /// 同上，是摘要。
    #[cold]
    fn summary(t: &Tail, line: u32, ms: u64, len: u32, running: bool, cw: usize) -> Step {
        let mut step = Step::thought(t, line, ms, len, running, cw);
        step.titled(&t.s, running, cw);
        step
    }

    /// 思考是摘要 `s`：最近的标题写在「思考中」「已思考」的位置，几行预览里不再有它。
    #[lean]
    fn titled(&mut self, s: &str, running: bool, cw: usize) {
        let (title, rest) = titles::split(s);
        self.rows = last_rows(&rest, cw);
        titles::name(title, &mut self.label, running, cw);
    }

    /// 一次调用。`writing` 是参数还在流。
    fn call(a: Args, line: u32, part: u16, writing: bool) -> Step {
        let (shell, mut buf, mut label) = (a.name == "shell", String::new(), String::new());
        // 命令的说明一写出来，标题就和跑着时一样是它。
        let prepare = writing && !(shell && !a.desc.is_empty());
        let (lead, said) = match a.name.as_str() {
            _ if prepare => ("", &a.name),
            "shell" => ("", &a.desc),
            "view" => (tx::VIEW.get(), &a.path),
            "schedule_wakeup" => (tx::WAKEUP.get(), &a.desc),
            _ => ("", &a.name),
        };
        let icon = match a.name.as_str() {
            "shell" => opt::ICON_SHELL,
            "view" => opt::ICON_VIEW,
            "schedule_wakeup" => opt::ICON_WAKEUP,
            _ => opt::ICON_TOOL,
        }
        .char();
        label.push_str(lead);
        // 定时触发没写理由的只有前面那几个字。
        if !lead.is_empty() && !said.is_empty() {
            label.push_str(words::sep());
        }
        let said = text::one_line(said, &mut buf);
        if prepare {
            let known = crate::base::opt::index("shell\nview\nschedule_wakeup\n", b'\n', said);
            tx::PREPARE.at(known.unwrap_or(3)).put(&[fmt::Arg::S(said)], &mut label);
        } else {
            label.push_str(said);
        }
        let named = shell && !prepare && !label.is_empty();
        let mut step = Step { line, part, icon, tone: theme::DIM, label, named, shell, rows: String::new(), more: 0, out: Default::default() };
        if shell && (step.label.is_empty() || a.win.hi > 0) {
            step.shown(&a);
        }
        step
    }

    /// 命令没有说明的（它就没有运行）标题写什么，和要预览的几行。
    #[lean]
    fn shown(&mut self, a: &Args) {
        if self.label.is_empty() {
            self.label = first_line(&a.head, LINE_KEEP, "");
        }
        if self.label.is_empty() {
            self.label.push_str(tx::RUN_COMMAND.get());
        }
        self.rows = stack(&a.win.rows.iter().map(#[cold] |l| (l.joined, &l.text[..])).collect::<Vec<_>>());
        self.more = (a.win.row - a.win.rows.len()) as u32;
    }
}

/// 几行接成 [`Step::rows`] 那样的一段，正好够大。前一格是不是上一行折下来的。
fn stack(rows: &[(bool, &str)]) -> String {
    let mut out = String::with_capacity(rows.iter().map(|r| r.0 as usize + r.1.len() + 1).sum());
    for &(folded, l) in rows {
        if folded {
            out.push(FOLDED);
        }
        out.push_str(l);
        out.push('\n');
    }
    out
}

/// 一段思考折行以后的最后几行（`tui.timeline_thought_rows`），写法见 [`Step::rows`]。
fn last_rows(s: &str, cw: usize) -> String {
    let (n, mut buf, mut wrap, mut out) = (opt::THOUGHT_ROWS.get() as usize, String::new(), Vec::new(), Vec::new());
    let s = washed(s, false, &mut buf).trim_end();
    // 从后往前取够逻辑行，先数折完有几行，多的从前面去掉。
    for l in s.rsplit('\n').take(n) {
        text::wrap(l, thought_w(cw), &mut wrap);
        out.extend(wrap.iter().rev().take(n - out.len()).map(|&(a, b)| (a > 0, &l[a as usize..b as usize])));
        if out.len() == n {
            break;
        }
    }
    out.reverse();
    stack(&out)
}

/// 固定在顶上的那句话连它下面空的一行（见 [`View::pin`]）；正文区不到这么高就不固定（照旧版）。
const PIN_ROWS: u16 = 2;
const PIN_MIN: u16 = 4;

/// 正文里的一格：从高位到低位是第几条（32 位）、这一条的第几行、这一行内容（槽后面）的第几列（各 16 位），比大小就是比先后。
/// 列记成两倍，加 1 的是这一格，不加的是它左边的缝（这一格不算在内）。
pub type Pos = u64;

/// 选中的两头，前一个是按下的地方；一样的是还没有选中字。
pub type Ends = Option<(Pos, Pos)>;

pub fn pos(i: u32, k: u16, x: u16) -> Pos {
    (i as u64) << 32 | (k as u64) << 16 | (x << 1 | 1) as u64
}

/// `s` 的第 `x` 个字节在一对方括号里（括号也算）的话，它们从哪到哪。
#[cold]
fn bracket(s: &str, x: usize) -> Option<(usize, usize)> {
    let b = s.as_bytes();
    let from = b[..=x].iter().rposition(|&c| c == b'[')?;
    let to = from + b[from..].iter().position(|&c| c == b']')? + 1;
    (x < to).then_some((from, to))
}

/// 从 `ends` 的一头到另一头，在 `at` 这一行（`l`）里是哪几个字节：碰到半个的字算整个，开头的装饰不算。没有的是空的。
#[cold]
#[inline(never)]
pub fn chosen(ends: Ends, at: Pos, l: &Line) -> (usize, usize) {
    let ((a, b), at) = (ends.unwrap_or_default(), at >> 16);
    if a == b || at < a >> 16 || at > b >> 16 || l.lead == DECOR {
        return (0, 0);
    }
    let from = if at == a >> 16 { a as u16 } else { 0 };
    let to = if at == b >> 16 { b as u16 } else { UNK };
    let [x, y] = [from, to].map(#[cold] |x| text::fit(&l.text, (x >> 1) as usize).0);
    let (x, more) = (x.max(l.lead as usize), if to & 1 != 0 { text::cluster(&l.text[y..]).0 } else { 0 });
    (x, x.max(y + more))
}

/// 复制的时候手里没有的行一次排这么多。
const PICK: u16 = 128;

/// 没有哪一行的 `Meta::hit` 是它。
const NEVER: u16 = u16::MAX;

/// 一条正在跑的后台命令，它的那一步画成什么样（见 [`View::jobs`]）。
struct Job {
    /// 编号；启动它的结果在日志的哪一行；画在第几条的哪一步（它的 `Meta::hit`，还没排过的是 `NEVER`）。
    no: u32,
    line: u32,
    item: u32,
    hit: u16,
    /// `text` 是照现在的输出留的；命令已经结束了，那一步还没照结束了的重排；点开着（`text` 是输出的最后一截，不然只是预览的那几行）。
    fresh: bool,
    over: bool,
    whole: bool,
    /// 人往上翻着，正在看它点开的输出的中间：不换成最新的（见 [`View::reading`]）。
    read: bool,
    text: String,
}

/// 一次请求记在行尾的几样，和它的用量从这一行的哪里起（思考、字、调用都在它前面）。
#[derive(Default)]
struct Bill {
    usage: log::Usage,
    /// 压缩那一行的：压以前、压以后占多少。
    was: u64,
    now: u64,
    first: u64,
    ms: u64,
    at: u64,
    model: String,
    from: u32,
}

#[derive(Default)]
struct Live {
    on: bool,
    line: u32,
    thought: Tail,
    /// 到了几个调用（名字、参数在核心那里，见 [`Src::call`]）。
    calls: u16,
    /// 最后一个调用的编号（只记散列），它的参数到了多少字节。
    last: (u64, usize),
    /// 头一个调用到的时候，前面的那一段有几行（见 [`Item::n`]；没有的是 0）。
    was: u16,
    /// 回答的字从第 `tail_at` 个字节（解了转义以后数）起的那一截：回答最后一个作数的记号在这里，流式的每一帧
    /// 从它接着排。更早的向核心读。
    tail: String,
    tail_at: u32,
    /// 上一次排到底的时候一共到了多少字节：以后新到的太多还没人排，见 [`UNLAID`]。
    laid: u32,
    /// 回答里几处解了转义以后的偏移和核心那边原文的偏移（每隔至少 `win::GAP` 字节记一处，头一处是 (0, 0)）：
    /// 向核心读更早的字时从最近的一处读起，不用从头读。
    map: Vec<(u32, u32)>,
    /// 接着上一截说的（见 [`end_of`]）：前面几截在日志里一共多少字节，数过了才有（见 [`View::join`]）。
    /// 这以后上面的几个偏移都从头一截的开头数起。
    base: u32,
    /// 回答里有了不是空白的字。
    texted: bool,
    /// 点开着的话，思考里最后一个记号在原文的哪里、是解了转义以后的第几个字节：以后的从 `thought` 里排，不读盘，见 [`View::flow`]。
    open: (u32, u64),
    /// 思考从什么时候到什么时候（单调钟；`t0` 是 0 表示没有，`t1` 是 0 表示还在想）。
    t0: u64,
    t1: u64,
}

impl Live {
    /// 点开着的思考，从它的一个记号（在原文的 `off`）起往后的：都在手里才有。
    #[lean]
    fn after(&self, off: u32) -> Option<&str> {
        let (s, left) = (&self.thought.s, (self.thought.len - self.open.1) as usize);
        (off == self.open.0 && left <= TAIL_KEEP).then(|| rest(s, s.len().saturating_sub(left) as u32))
    }

    /// 从 `from` 那个记号（最后一个）排到底了，一共来了 `got` 字节，到新记的最后一个记号（没有新的是 0）为止 `noted`；`n` 是这一趟以前有几个
    /// 记号。交回最后一个记号在第几行。
    #[lean]
    fn mark(&mut self, from: u32, n: usize, (got, noted): (usize, usize), subs: &mut Vec<Mark>) -> usize {
        let base = if from == 0 { 0 } else { self.open.1 };
        let whole = base + got as u64 == self.thought.len;
        // 和收到的不一样多，是没有读全：这一趟记的不要，下一帧再从原来的记号读。
        if !whole {
            subs.truncate(n);
        }
        // 自动展开着的别的几步，记号也在这里面（见 [`View::unfold`]）：只认它自己的。
        let last = subs.iter().rfind(|m| m.kind == 0).copied().unwrap_or_default();
        if whole {
            self.open = (last.off, base + noted as u64);
        }
        last.rows as usize
    }
}

enum Part {
    User,
    Thought,
    Text,
    Calls(u16),
    Tool,
    Report,
    End,
    Compact,
    Preset,
}

/// 读日志的口子：一共几行、索引重建过几次、会话在不在跑、第 i 行是哪一种、
/// 把第 i 行从第几个字节起的一块读进缓冲（交回读到了多少，到行尾为止）。
pub struct Src<'a> {
    pub len: u32,
    /// 核心把日志的索引重建过几次；照 [`View::rev`] 那一次建的索引，前几行还作数。
    pub rev: u32,
    pub kept: u32,
    pub busy: bool,
    pub kind: &'a mut dyn FnMut(u32) -> u8,
    /// 第 i 行有多少字节；第 i 行里某个部件前面最近记着的一处（在这一行的哪里、是第几个部件，见 `Log::part`）。这两样
    /// 核心的索引里有，不用读盘。
    pub size: &'a mut dyn FnMut(u32) -> u32,
    pub mark: &'a mut dyn FnMut(u32, u16) -> (u32, u16),
    /// 第 i 行索引项的 `flags`（回答行带 `log::THOUGHT`、`log::INKED`，工具结果带 `log::FAILED`、`log::CANCELLED`、`log::COMMAND`）和 `n`
    ///（回答行是调用的个数）：核心建索引时整行扫过记下的，也不用读盘。
    pub bits: &'a mut dyn FnMut(u32) -> (u8, u16),
    /// 末一个是 false 的不等硬盘：还不在内存里的叫系统去读，交回 `None`（见 `Log::read_now`；缓冲不越过这一行）。
    pub part: &'a mut dyn FnMut(u32, u32, &mut [u8], bool) -> Option<usize>,
    /// 整行读来留着的那一行（见 [`Src::hold`]）：第几行、它的原文。
    pub held: (u32, Vec<u8>),
    /// 正在收的那条回答里已经到了的思考、字（还转义着），同样一块一块读。
    pub live: &'a mut dyn FnMut(u32, &mut [u8]) -> usize,
    pub said: &'a mut dyn FnMut(u32, &mut [u8]) -> usize,
    /// 正在收的思考到了多少字节（还转义着）；正在收的第几个调用（从 1 数）的名字、参数（还转义着）。都在核心的内存里。
    pub thought: u32,
    pub call: &'a mut dyn FnMut(u16, &mut dyn FnMut(&str, &[u8])),
    /// 正在跑的命令到现在的输出的最后一截（核心内存里的，至多 4 kB），接到字符串后面；交回它前面是不是还有输出。
    pub run: &'a mut dyn FnMut(&mut Vec<u8>, &mut String) -> bool,
    /// 正在跑的是人自己的命令（`!`）的话，是哪一条。
    pub bang: Option<&'a str>,
    /// 日志第 i 行的结果启动的那条后台命令还在跑的话，它的编号；它的输出文件的最后一截，从一行的开头起（文件没了的是 `None`）。
    pub job: &'a mut dyn FnMut(u32) -> Option<u32>,
    pub job_out: &'a mut dyn FnMut(u32, &mut Vec<u8>) -> Option<String>,
    /// 有没有还没交给模型的；其中第几条结束了的后台命令、子代理，要不要连全文，见 [`Core::late`]。
    pub owes: bool,
    pub late: &'a mut dyn FnMut(usize, bool) -> Option<(u32, Vec<u8>)>,
}

pub struct View {
    pub sid: SessionId,
    /// 第几层的子代理（见 [`Core::sub`]），不是的是 0：退出时停下的一轮不自己接着做（见 [`Core::carry_on`]），不说重新打开后继续。
    pub sub: u8,
    items: Vec<Item>,
    stats: Vec<Stat>,
    models: Vec<String>,
    /// 日志的前多少行已经进了索引，和建索引时日志的重建次数。
    seen: u32,
    rev: u32,
    /// 前多少行花掉的已经算进 [`View::usage`]、[`View::cost`] 了：撤回以后重建那一轮，不再算一遍。
    billed: u32,
    /// 还没收口的步骤段。
    seg: Option<u32>,
    /// `items` 的末尾有几条是还没有写进日志的回报（见 [`LATE`]）。
    due: u16,
    /// 配置写了走完的步骤不收（`tui.timeline_fold`）的是 [`EXPANDED`]，不然是 0：新来的段带上它，[`View::relay`] 看它换了没有。
    kept: u8,
    /// 停着看其中点开着的一条：它的标题在屏上第几行（从 1 数），没有是 0。见 [`View::eyes_on`]、[`View::eye`]。
    eyed: u16,
    /// 带着 [`STAY`] 的几段里头一段是第几条，没有是 `u32::MAX`。
    stay: u32,
    /// 自动展开着的思考，人收起了的几段：在日志的第几行。
    shut: Vec<u32>,
    /// 这个回合从日志的哪一行开始。
    turn_line: u32,
    /// 从日志的第几行画起：分出来的子代理是它自己的头一句（见 [`log::Log::top`]），别的是 0。
    top_line: u32,
    /// 还没有结果的调用有几个。
    pending: u16,
    /// 上一截回答断了，叫模型接着说了：随后来的字是它的后半截。
    cut: bool,
    acc: Acc,
    live: Live,
    /// 正在跑的那个调用（没有结果的头一个）是段里的第几步（从 1 数；还没排到过是 0）。它的输出要画的时候向核心读（见 [`Src::run`]），
    /// 点开着才留画着的那一截，和它从这一条的第几行起：核心只给最后几 kB，人往上翻着的时候换成新的一截，屏上的字就往前跑。
    /// `held`：核心那里有新的，没有换（见 [`View::hold`]）。
    run_no: u16,
    run: String,
    run_at: u16,
    held: bool,
    /// 人自己正在运行的命令，见 `timeline/bang.rs`。
    own: Option<Box<Own>>,
    busy: bool,
    /// 回合停下来在等压缩写完，见 [`Core::folding`]。
    folding: bool,
    need_sync: bool,
    reindex: bool,
    cache: Vec<Laid>,
    /// 视口最上面一行在哪；`None` 是跟着最新的。`tail`：停在这里等点开的命令的头一段输出，来了就跟着。
    top: Option<(u32, u16)>,
    tail: Option<(u32, u16)>,
    /// 清过屏：跟着最新的时候，日志的这一行以前的内容留在视口上面（往上滚还看得到）。
    /// 记的是日志的行号，不是条目的序号：索引照日志重建以后（撤回、日志被外面改过）它照样作数。
    floor: u32,
    /// 人不在底部的时候下面来了新内容。
    pub fresh: bool,
    /// 正在写的回答在日志的哪一行，画到它比一屏长时替人停在开头。停过了、写完又画过了是 `u32::MAX`。
    wrote: u32,
    pub width: u16,
    /// 上一帧画在哪、哪几行在转圈（条目、条目里第几行、屏幕行）。
    area: (u16, u16),
    spin: Vec<(u32, u16, u16)>,
    /// 上一帧正文区的每一行画的是什么：条目、条目里第几行（空行是 `UNK`）、点它是点了什么（[`Meta::hit`]）。点击照它认，
    /// 所以点中的总是画出来的那一行，画完以后内容又变了也一样。每行 8 字节，行数是视口的高。固定在顶上的那句话是它那一条、`UNK`、1。
    drawn: Vec<(u32, u16, u16)>,
    /// 选中的两头，先按下的在前；两头是同一格的是刚按下，还没有选中什么。
    pub sel: Option<(Pos, Pos)>,
    /// 跟着最新的时候按着拖：视口先停在 `top`，松开再跟（见 [`View::let_go`]）。这时总有 `sel`。
    pub still: bool,
    /// 动过鼠标：从这以后排的才记下链接的地址，见 [`View::aim`]。
    pub hand: bool,
    /// 鼠标停在哪一块上（见 [`View::target`]）：它次要的字亮着。
    pub over: Option<(u32, u16)>,
    /// 鼠标底下能打开的路径，头一格和末一格。
    pub mark: Option<(Pos, Pos)>,
    /// 右边的滚动条，鼠标停在那一列上、正按着它的时候才有。
    pub bar: Option<bar::Bar>,
    /// 固定在顶上的那句话在日志的哪一行（没有是 `u32::MAX`）、排好的样子，见 [`View::pin`]。只留最近固定的这一句。
    pinned: (u32, Line),
    /// 这一帧该固定的那句话还在硬盘上，已经叫系统去读了：过一会儿再画一帧。
    pub cold: bool,
    /// 视口第一行往前最近的一句你说的话在日志的第几行（侧边栏里带箭头的），跟着最新的是 `u32::MAX`，前面没有的是 0。画正文的时候顺手记下。
    pub spoken: u32,
    /// 排的时候顺路找这一步（从 1 数）的标题在第几行，找到了记在 `found`。
    seek: u16,
    found: u16,
    pub usage: super::footer::Usage,
    /// 这个回合开始时的用量（回合照日志重建时退回到这里再数）。
    usage0: super::footer::Usage,
    /// 累计的花费，回合开始时的它自己记着。
    pub cost: super::super::cost::Spent,
    /// 正文区最多还能高出几行（输入框比一行高出的那几行，界面每帧画之前设）：排视口时往下多排这么几行，
    /// 输入框变矮的那一帧新露出来的行手里已经有了（跟着底部时往上露出来的由 `TAIL_SLACK` 管）。
    pub room: u16,
    buf: Vec<u8>,
    /// 最近排过的几步，最近的在最后，合计不超过 [`NEAR_KEEP`]：跑着命令的时候每一帧都要重排它那一步，在展开的段里滚动
    /// 每一帧都要视口两头的那几步，不用每帧去读。回合没在跑、手里也没有展开着的段就不留。
    near: Vec<Step>,
    /// 接在 shell 的提示符下面画的，见 `timeline/strip.rs`；全屏的是 `None`。
    strip: Option<Strip>,
    /// 正在跑的后台命令。这些步排成什么样只照这里留的字，不临时去读：输出变了、命令结束了，要等
    /// 那一步画在屏上时才照现在的重读、重排（[`View::renew`]），滚出去的、人正在看着中间的停在原来的样子，不读盘、不重画。
    jobs: Vec<Job>,
}

/// 输出的最后一截从一行的开头起（`more` 是它前面还有），除非只剩一个换行。
#[lean]
fn from_line(mut out: String, more: bool) -> String {
    match out.bytes().position(|b| b == b'\n') {
        Some(n) if more && n + 1 < out.len() => out.split_off(n + 1),
        _ => out,
    }
}

/// 日志第 `line` 行启动的后台命令，输出的最后一截（见 [`Core::job_output`]），从一行的开头起。
#[cold]
pub fn job_tail(core: &Core, sid: SessionId, line: u32, buf: &mut Vec<u8>) -> Option<String> {
    let mut out = String::new();
    core.job_output(sid, line, buf, &mut out).map(|more| from_line(out, more))
}

/// `s` 的第一个非空行，截到 `width` 列；后面还有的接上 `more`。
pub fn first_line(s: &str, width: usize, more: &str) -> String {
    let (s, mut said) = (s.trim(), String::new());
    let end = s.bytes().position(|b| b == b'\n');
    text::truncate(text::one_line(&s[..end.unwrap_or(s.len())], &mut String::new()), width, &mut said);
    if end.is_some() {
        said.push_str(more);
    }
    said
}

/// 输出 `s` 的最后 `rows` 行（至少一行），收拾好了（见 [`washed`]）、截到 `width` 列：预览画的就是这几行，每行后面带换行。
#[lean]
pub fn cut(s: &str, rows: u32, width: usize) -> String {
    let (mut buf, mut out) = (String::new(), String::new());
    let (s, mut left) = (washed(s, true, &mut buf).trim_end(), rows);
    let first = s.bytes().rposition(|b| {
        left -= (b == b'\n') as u32;
        left == 0
    });
    for l in s[first.map_or(0, |i| i + 1)..].lines() {
        text::truncate(l, width, &mut out);
        out.push('\n');
    }
    out
}

fn row(parts: &[(&str, Sty)]) -> Line {
    let mut l = Line::new();
    for &(s, sty) in parts {
        l.push(s, sty);
    }
    l
}

/// 「⋮ 已省略 N 行」；`plus`：不止这么多。
#[cold]
#[inline(never)]
pub fn omitted(n: u32, plus: bool, sty: Sty) -> Line {
    let mut said = String::new();
    words::put(opt::ICON_OMITTED.char(), "", &mut said);
    tx::OMITTED.put(&[fmt::Arg::N(n as u64), fmt::Arg::S(if plus { "+" } else { "" })], &mut said);
    row(&[(&said, sty)])
}

/// 一个字照 [`text::strip`] 洗好接到 `out` 后面，制表符换成几个空格（正文里折行要知道它占几列）。
fn wash(esc: &mut u8, c: char, out: &mut String) {
    if c == '\t' {
        *esc = 0;
        out.extend(core::iter::repeat_n(' ', opt::TAB.get() as usize));
    } else {
        text::strip(esc, c, out);
    }
}

/// 洗过的 `s`（见 [`wash`]，换行留着）：没有要洗的交回 `s` 本身，有的洗进 `buf` 交回它。
/// `cr`：回车把一行里它前面的盖掉（命令的输出），不然回车照别的控制字符去掉。
pub fn washed<'a>(s: &'a str, cr: bool, buf: &'a mut String) -> &'a str {
    if !s.contains(|c| text::barred(c) && c != '\n') {
        return s;
    }
    buf.clear();
    for (i, l) in s.split('\n').enumerate() {
        if i > 0 {
            buf.push('\n');
        }
        let l = if cr { l.strip_suffix('\r').unwrap_or(l).rsplit('\r').next().unwrap_or("") } else { l };
        let mut esc = 0;
        l.chars().for_each(|c| wash(&mut esc, c, buf));
    }
    buf
}

impl Src<'_> {
    /// 接下来要看第 `l` 行好几处（排一步要它的时刻、思考、调用）：放得进一块的整行读来留着，只读一次。
    fn hold(&mut self, l: u32) {
        let size = (self.size)(l) as usize;
        if self.held.0 != l && size <= CHUNK {
            self.held = (l, vec![0; size]);
            let n = (self.part)(l, 0, &mut self.held.1, true).unwrap_or(0);
            self.held.1.truncate(n);
        }
    }

    /// 第 `l` 行从第 `off` 个字节起的一块，留着的那一行不用读盘。交回有多少字节。
    fn read(&mut self, l: u32, off: u32, buf: &mut [u8]) -> usize {
        match self.held.1.get(off as usize..) {
            Some(mut rest) if self.held.0 == l => std::io::Read::read(&mut rest, buf).unwrap_or(0),
            _ => (self.part)(l, off, buf, true).unwrap_or(0),
        }
    }
}

/// 从日志的一行里记着的一处（见 `Log::part`）接着读：扫描器先喂它前面的开头，后面就和从行首读过来一样。
fn resume(from: (u32, u16)) -> json::Walk {
    let mut w = json::Walk::default();
    if from.0 > 0 {
        w.feed(if from.1 == 0 { b"{\"reasoning\":\"" } else { b"{\"calls\":[" }, false, &mut |_, _| {});
    }
    w
}

/// 把日志的第 `l` 行从 `from`（行首是 (0, 0)）起一块一块喂给扫描器。`f` 还收到这件事后面的头一个字节在这一行的哪里；
/// 它交回 false 就不再往下读。
fn walk(src: &mut Src, l: u32, from: (u32, u16), buf: &mut Vec<u8>, f: &mut dyn FnMut(&json::Walk, u32, json::Ev) -> bool) {
    buf.resize(CHUNK, 0);
    let (mut w, mut off, mut go) = (resume(from), from.0, true);
    loop {
        let n = src.read(l, off, buf);
        let used = w.feed(&buf[..n], n < CHUNK, &mut |w, ev| go = go && f(w, off + w.at() as u32, ev));
        off += used as u32;
        if !go || n < CHUNK || used == 0 {
            return;
        }
    }
}

/// 第 `l` 行最外层的一个字符串值，解了转义接到 `out` 后面。
#[inline(always)]
fn field(src: &mut Src, l: u32, buf: &mut Vec<u8>, key: &str, out: &mut String) {
    walk(src, l, (0, 0), buf, &mut #[inline(never)] |w, _, ev| {
        if let (json::Ev::Str(p), 1, true) = (ev, w.depth(), w.key(1) == key) {
            json::unescape(p, out);
        }
        true
    });
}

/// 人说的第 `l` 行里的话一截一截交给 `f`，连同它在第几段：贴的长的字（日志的 `pasted`）把话分成几段，从 0 数，单数的是贴的。
/// 一截至多到一个换行为止；`f` 交回 false 就不再读。中间那一个是文件的块上写的字，见 [`Cuts::name`]。
#[cold]
#[inline(never)]
fn parts(src: &mut Src, l: u32, buf: &mut Vec<u8>, f: &mut dyn FnMut(usize, &str, &str) -> bool) {
    let (mut cuts, mut at) = (Cuts::default(), (0, 0));
    walk(src, l, (0, 0), buf, &mut #[cold] |w, _, ev| cut_at(w, ev, &mut cuts));
    pour(src, buf, Spot::Field(l, "text"), 0, &mut #[cold] |_, _, p| part(&cuts.at, &mut at, p, &mut #[cold] |k, p| f(k, cuts.name(k, p), p)));
}

/// 日志的 `pasted`：各段的头尾，和各段的块上写什么。贴的字没有记，照界面的语言现写；文件是 `[main.rs]`。
#[derive(Default)]
pub struct Cuts {
    pub at: Vec<usize>,
    names: Vec<String>,
}

impl Cuts {
    /// 第 `k` 段是一个文件的话，块上写什么，别的是空的；`p` 是它的头一截。旧版给贴的长的字也记了，写着的不是几行。
    #[inline(always)]
    pub fn name(&self, k: usize, p: &str) -> &str {
        if self.names.is_empty() { "" } else { self.named(k, p) }
    }

    #[cold]
    #[inline(never)]
    fn named(&self, k: usize, p: &str) -> &str {
        let file = k % 2 == 1 && p.trim_start_matches(['\'', '"']).starts_with('/');
        if file { self.names.get(k / 2).map_or("", |s| s) } else { "" }
    }
}

/// 收下 `pasted` 里的一个位置，或者块上写的字。不内联：借用的闭包在程序里有两份。
#[cold]
#[inline(never)]
pub fn cut_at(w: &json::Walk, ev: json::Ev, cuts: &mut Cuts) -> bool {
    match (ev, w.depth(), w.key(1)) {
        (json::Ev::Scalar(n), 3, "pasted") => cuts.at.push(fmt::parse_u64(n).unwrap_or(0) as usize),
        (json::Ev::Str(p), 3, "pasted") if w.key(3) == "label" => {
            cuts.names.resize(cuts.at.len().div_ceil(2), String::new());
            if let Some(name) = cuts.names.last_mut() {
                json::unescape(p, name);
            }
        }
        _ => {}
    }
    true
}

/// 块上写的字 `name` 接到 `out` 后面；空的、不止一行的是贴的字，有 `n` 行。
#[inline(always)]
pub fn chip(name: &str, n: u64, out: &mut String) {
    if name.is_empty() || n > 1 { tx::PASTE.num(n, out) } else { file_chip(name, out) }
}

/// 文件的块上写的字，太长的截掉中间。
#[cold]
#[inline(never)]
pub fn file_chip(name: &str, out: &mut String) {
    let mut buf = String::new();
    text::middle(text::one_line(name, &mut buf), CHIP_COLS, out);
}

/// 文件的块至多占几列，连方括号；太长的名字截掉中间（照旧版的 `input/label.rs`：名字 24 列）。
const CHIP_COLS: usize = 26;

/// 来了一截话，在 `cuts` 那几个位置切开交给 `f`；`at` 是到了第几段、第几个字节。不内联，同上。
#[cold]
#[inline(never)]
pub fn part(cuts: &[usize], (k, at): &mut (usize, usize), mut p: &str, f: &mut dyn FnMut(usize, &str) -> bool) -> bool {
    while !p.is_empty() {
        // 日志可能被外面改过：不在两个字中间切。
        let n = cuts.get(*k).map_or(p.len(), |c| p.ceil_char_boundary(c.saturating_sub(*at)));
        if !f(*k, &p[..n]) {
            return false;
        }
        (*at, p) = (*at + n, &p[n..]);
        *k += cuts.get(*k).is_some_and(|c| *at >= *c) as usize;
    }
    true
}

/// 收着的话里一块的两头（洗过的字里没有它们，折行时不占地方）：贴的长的字、图片的名字。
const FOLD: char = '\u{1}';
const PIC: char = '\u{2}';
/// 同 [`FOLD`]，这一段是一个文件。
const FILED: char = '\u{3}';

/// 第 `l` 行的话带着的几张图在话里写成什么，一张一行。
#[cold]
#[inline(never)]
fn names(src: &mut Src, l: u32, buf: &mut Vec<u8>, out: &mut String) {
    walk(src, l, (0, 0), buf, &mut #[cold] |w, _, ev| {
        if w.depth() == 3 && w.key(1) == "images" && w.key(3) == "name" {
            if out.is_empty() || out.ends_with('\n') {
                out.push('[');
            }
            if let json::Ev::Str(p) = ev {
                json::unescape(p, out);
            } else {
                out.push_str("]\n");
            }
        }
        true
    });
}

/// 把（可能还没写完的）参数原文喂给它自己的扫描器：最外层的每个字符串参数一截一截交出去（名字，解了转义的一截）。
/// 交回用掉了多少字节。
fn args_feed(inner: &mut json::Walk, args: &str, last: bool, tmp: &mut String, f: &mut dyn FnMut(&str, &str)) -> usize {
    inner.feed(args.as_bytes(), last, &mut |w, ev| {
        if let (json::Ev::Str(p), 1) = (ev, w.depth()) {
            tmp.clear();
            json::unescape(p, tmp);
            f(w.key(1), tmp);
        }
    })
}

impl<'a> Args<'a> {
    /// 照内容宽 `cw` 列收，命令预览头 `most` 行。
    fn new(cw: usize, most: usize, (line, wrap, rows, meta): &'a mut Room) -> Args<'a> {
        let look = Look { width: cw.saturating_sub(2), lead: "", sty: theme::TEXT, meta: Meta::default(), cr: true, trim: 0 };
        let win = Win { rows, meta, at: 0, row: 0, lo: 0, hi: most, keep: 0 };
        Args { name: String::new(), desc: String::new(), path: String::new(), head: String::new(), cmd: Flow::new(look, line, wrap), win }
    }

    /// 要预览的命令又来了一截。
    #[lean]
    fn preview(&mut self, piece: &str) {
        piece.split_inclusive('\n').for_each(#[cold] |p| self.cmd.piece(&mut self.win, &mut Vec::new(), NO_OFF, p));
    }

    /// 参数里的一个字符串又来了一截（解了转义的）。
    fn take(&mut self, key: &str, piece: &str) {
        match key {
            "command" if self.win.hi > 0 => self.preview(piece),
            // `schedule_wakeup` 的标题写它的 `reason`（照旧版）。
            // 不预览命令的，留它的开头：没有说明的标题写它的头一行。
            "command" | "description" | "path" | "reason" if key != "reason" || self.name == "schedule_wakeup" => {
                let to = match key {
                    "path" => &mut self.path,
                    "command" => &mut self.head,
                    _ => &mut self.desc,
                };
                to.push_str(&piece[..keep(piece, LINE_KEEP - to.len())]);
            }
            _ => {}
        }
    }
}

/// 日志第 `l` 行的第 `k` 个调用（从 1 数）；`cw`、`most` 见 [`Args::new`]。
fn read_call(src: &mut Src, l: u32, k: u16, cw: usize, most: usize, buf: &mut Vec<u8>) -> Step {
    src.hold(l);
    let from = (src.mark)(l, k);
    // 走过了几个调用（记着的一处在第几个调用的开头，它前面的都走过了）。
    let mut room = Room::default();
    let (mut no, mut a) = (from.1.saturating_sub(1), Args::new(cw, most, &mut room));
    // 参数是套在字符串里的另一层 JSON：解出来的一截接在 `stage` 后面，再喂给里面那一层的扫描器。
    let (mut tmp, mut tmp2, mut stage, mut inner) = (String::new(), String::new(), String::new(), json::Walk::default());
    walk(src, l, from, buf, &mut |w, _, ev| {
        // `calls` 数组里的每一项都算一个调用，不是对象的（外面改写的）也算：核心的索引、拼出去的请求都是这样数的。
        if w.key(1) != "calls" || w.in_object(2) {
            return true;
        }
        match (ev, w.depth()) {
            (json::Ev::Open, 3) | (json::Ev::Scalar(_) | json::Ev::End, 2) => no += 1,
            (json::Ev::Close, 3) => return no < k,
            (json::Ev::Str(p), 3) if no == k && w.in_object(3) => match w.key(3) {
                "name" => json::unescape(p, &mut a.name),
                "args" => {
                    tmp.clear();
                    json::unescape(p, &mut tmp);
                    stage.push_str(&tmp);
                    let used = args_feed(&mut inner, &stage, false, &mut tmp2, &mut |k, p| a.take(k, p));
                    stage.drain(..used);
                }
                _ => {}
            },
            _ => {}
        }
        no <= k
    });
    args_feed(&mut inner, &stage, true, &mut tmp2, &mut |k, p| a.take(k, p));
    a.cmd.end(&mut a.win);
    Step::call(a, l, k, false)
}

/// 正在收的第 `k` 个调用（从 1 数）：参数只看开头 `KEEP_MAX` 个字节，预览的行数改大了照行数多看。`full` 收下命令的原文。
fn live_call(src: &mut Src, line: u32, k: u16, cw: usize, full: &mut String) -> Step {
    let mut room = Room::default();
    let (mut a, mut args, mut tmp) = (Args::new(cw, opt::PREVIEW_ROWS.get() as usize, &mut room), String::new(), String::new());
    (src.call)(k, &mut #[inline(never)] |name, raw| {
        a.name.push_str(name);
        let raw = &raw[..raw.len().min(look_at(cw))];
        json::unescape(core::str::from_utf8(&raw[..json::whole(raw)]).unwrap_or(""), &mut args);
    });
    args_feed(&mut json::Walk::default(), &args, true, &mut tmp, &mut #[inline(never)] |k, p| {
        a.take(k, p);
        if k == "command" {
            full.push_str(p);
        }
    });
    a.cmd.end(&mut a.win);
    Step::call(a, line, k, true)
}

/// 从日志第 `l` 行一个字符串中间的第 `at` 个字节起，越过几个字节才是一个字的开头、又不在一个转义里面。
fn split_at(src: &mut Src, l: u32, at: u32, buf: &mut Vec<u8>) -> u32 {
    buf.resize(CHUNK, 0);
    let n = src.read(l, at, &mut buf[..TAIL_READ]);
    let run = |from: usize, f: &dyn Fn(u8) -> bool| buf[from..n].iter().position(|&b| !f(b)).map_or(n, |k| from + k);
    let half = |b: u8| b & 0xc0 == 0x80;
    let past = run(run(0, &half), &|b| b == b'\\') + 1;
    run(past.min(n), &half) as u32
}

/// 日志第 `l` 行的思考。长的只读最后那一截：从前面找一个换行读起（折出来的行和从头折一样），折出来不够几行就再往前。`bare`：不预览，只要标题。
fn read_thought(src: &mut Src, l: u32, cw: usize, bare: bool, buf: &mut Vec<u8>) -> Step {
    let (open, thought, _, end) = times(src, l, buf);
    let (noted, width) = ((src.mark)(l, 0).0, thought_w(cw));
    let mut back = thought_keep(width) as u32;
    let tail = loop {
        if bare {
            break Tail::default();
        }
        let from = if noted > back + log::THOUGHT_AT { noted - back } else { 0 };
        // 起点可能在一个字、一个转义的中间：越过半个字、一串反斜杠和它后面的那个字，再往后就分得清转义了。
        let from = if from == 0 { 0 } else { from + split_at(src, l, from, buf) };
        let (mut t, mut on) = (Tail::default(), from == 0);
        // 从中间读起的，头一行的缩进是它自己的，不当成整段开头的空白去掉。
        t.cut = (from > 0) as u32;
        pour(src, buf, Spot::Field(l, "reasoning"), from, &mut #[inline(never)] |_, _, p| {
            if on {
                t.feed(p, width);
            }
            on |= p.ends_with('\n');
            true
        });
        if from == 0 || last_rows(&t.s, cw).bytes().filter(|&b| b == b'\n').count() >= opt::THOUGHT_ROWS.get() as usize {
            break t;
        }
        back *= 2;
    };
    let mut step = Step::thought(&tail, l, thought - open, end - log::THOUGHT_AT.min(end), false, cw);
    if (src.bits)(l).0 & log::KEPT != 0 {
        retitle(src, l, cw, buf, &mut step);
    }
    step
}

/// 日志第 `l` 行的思考只有几个空白：读开头的几个字节就知道。
#[lean]
fn blank(src: &mut Src, l: u32) -> bool {
    let mut b = [0; 64];
    let n = src.read(l, log::THOUGHT_AT, &mut b);
    let mut s = &b[..n];
    while let [b' ', rest @ ..] | [b'\\', b'n' | b'r' | b't', rest @ ..] = s {
        s = rest;
    }
    s.first() == Some(&b'"')
}

/// 日志第 `l` 行的结果里输出的最后一截，从一行的开头起；长的只读末尾那一块，和正在跑的一样长。没有输出的是空的。
#[lean]
fn output(src: &mut Src, l: u32, buf: &mut Vec<u8>) -> String {
    let (mut said, mut from) = (String::new(), (src.size)(l).saturating_sub(CHUNK as u32));
    // 短的从头读：输出前面还有几格。
    from = if from < CHUNK as u32 { 0 } else { from + split_at(src, l, from, buf) };
    pour(src, buf, Spot::Field(l, "output"), from, &mut #[cold] |_, _, p| {
        said.push_str(p);
        true
    });
    if said == log::NO_OUTPUT { String::new() } else { from_line(said, from > 0) }
}

/// 日志第 `l` 行的回答不是走 chat 来的：思考是摘要的（核心把这一格写在用量的紧前面），从头读一遍，标题可能在很前面。
#[cold]
#[inline(never)]
fn retitle(src: &mut Src, l: u32, cw: usize, buf: &mut Vec<u8>, step: &mut Step) {
    let (from, mut b) = (bill_of(src, l, buf).from, [0; log::SUMMED.len()]);
    src.read(l, from.saturating_sub(b.len() as u32), &mut b);
    if b == *log::SUMMED.as_bytes() {
        let mut t = Tail { summary: true, ..Tail::default() };
        t.soak(src, buf, Spot::Field(l, "reasoning"), thought_w(cw));
        step.titled(&t.s, false, cw);
    }
}

/// 工具的结果记着这几位（见 [`log::FAILED`]）的，是不是出了错：你打断的不算（照旧版）。
fn broke(bits: u8) -> bool {
    bits & (log::FAILED | log::CANCELLED) == log::FAILED
}

/// 从日志第 `l` 行起的下一个工具结果；先碰到下一条回答、这一轮的结尾的没有。命令运行时插的话收住了那一段，它后面的结果还是那一段的。
fn result(src: &mut Src, facts: impl Fn(&mut Src, u32) -> (u8, u8, u16), l: u32) -> Option<u32> {
    (l..src.len).map(|l| (l, facts(src, l).0)).take_while(|r| !matches!(r.1, log::ASSISTANT | log::END | log::COMPACT)).find(|r| r.1 == log::TOOL).map(|r| r.0)
}

/// 一条回报的原文说的：后台命令、子代理是怎么结束的。
#[lean]
fn ended(raw: &[u8]) -> Ended {
    Ended::of(core::str::from_utf8(raw).unwrap_or(""))
}

/// 日志的第 `l` 行整行，或者还没有写进日志的那条回报（见 [`LATE`]；没有了的是空的，全文要不要看 `full`）。
#[lean]
fn whole(src: &mut Src, l: u32, full: bool) -> Vec<u8> {
    if l >= LATE {
        return (0..).map_while(#[cold] |k| (src.late)(k, full)).find(#[cold] |late| late.0 | LATE == l).map_or(Vec::new(), #[cold] |late| late.1);
    }
    let mut raw = vec![0; (src.size)(l) as usize];
    (src.part)(l, 0, &mut raw, true);
    raw
}

/// 日志第 `l` 行的那条回报（后台命令结束了，子代理报告了）：`后台命令完成 · 编译 · 8s`。
#[lean]
fn read_report(src: &mut Src, l: u32) -> Step {
    let raw = whole(src, l, false);
    let e = ended(&raw);
    let (timed, how) = (e.ms != jobs::NONE, e.how());
    let ((icon, role), said) = (jobs::mark(how), (if e.agent { tx::AGENT_ENDED } else { tx::JOB_ENDED }).at(how));
    let (mut label, mut flat) = (String::from(said.get()), String::new());
    label.push_str(words::sep());
    label.push_str(text::one_line(&e.title, &mut flat));
    match how {
        0 if timed => {
            label.push_str(words::sep());
            meter::clock(e.ms / 1000, &mut label);
        }
        1 if !e.agent => e.code(&mut label),
        2 => because(&e.reason, &mut label),
        _ => {}
    }
    Step { line: l, part: 0, icon, tone: Sty::of(role), label, named: false, shell: false, rows: String::new(), more: 0, out: Default::default() }
}

/// 日志第 `l` 行的结果带着一张图：它的宽和高接在 `label` 后面。这两个数写在行尾（见 `log::tool`），只读最后一小块；读不到的（外面写的）不写。
#[cold]
#[inline(never)]
fn picture(src: &mut Src, l: u32, label: &mut String) {
    let (mut buf, size) = ([0; TAIL_READ], (src.size)(l));
    let n = src.read(l, size.saturating_sub(TAIL_READ as u32), &mut buf);
    // 字里的引号都转义过，对上的一定是那一格。
    let num = |key: &[u8]| {
        let from = buf[..n].windows(key.len()).position(|w| w == key)? + key.len();
        let len = buf[from..].iter().take_while(|b| b.is_ascii_digit()).count();
        fmt::parse_u64(core::str::from_utf8(&buf[from..from + len]).ok()?)
    };
    if let (Some(w), Some(h)) = (num(b",\"width\":"), num(b",\"height\":")) {
        label.push_str(words::sep());
        tx::IMAGE.put(&[fmt::Arg::N(w), fmt::Arg::N(h)], label);
    }
}

/// 不是人说的那一句（第 `l` 行：到点交进来的、没等到点就没了的、别处发来的）写成的一行，还没有截短：来处和那句话，读到够 `cw` 列为止。`open` 的只写来处，
/// 带上标题；AI 自己定的也只写来处，除非 `all`。`sub` 见 [`Core::sub`]。还有循环的节奏，和有没有全文可以点开看。
#[lean]
fn origin(src: &mut Src, l: u32, cw: usize, (open, all): (bool, bool), sub: u8, buf: &mut Vec<u8>) -> (String, u8, bool) {
    let bits = (src.bits)(l).0;
    // 循环的节奏（见 `core/tools/wakeup.rs`）在行尾，只读最后一块；字里的引号都转义过，对上的一定是那一格。
    buf.resize(CHUNK, 0);
    let (size, key) = ((src.size)(l), b",\"pace\":\"");
    let n = size.min(CHUNK as u32);
    let n = src.read(l, size - n, &mut buf[..n as usize]);
    let tail = &buf[..n];
    let pace = tail.windows(key.len()).rposition(|w| w == key).and_then(|at| tail.get(at + key.len())).map_or(0, |&b| b);
    // `once` 是旧版写的到点一次；`auto` 是光一个 `/loop`，`dynamic` 的那句话后面还有一句怎么定下一次。
    let looped = !matches!(pace, 0 | b'o');
    let mut said = String::from(if looped { tx::LOOP } else { tx::WAKEUP }.get());
    if bits & (log::GONE | log::PEER) == log::GONE {
        let mut why = String::new();
        said = if looped { tx::LOOP_STOPPED } else { tx::WAKEUP_STOPPED }.get().into();
        field(src, l, buf, "reason", &mut why);
        because(&why, &mut said);
        return (said, pace, false);
    }
    if pace == b'a' {
        said.push_str(words::sep());
        said.push_str(tx::LOOP_AUTO.get());
        return (said, pace, false);
    }
    let peer = bits & log::PEER != 0;
    if peer || !open && (all || looped) {
        let (from, mut head) = (if peer { sender(tail) } else { Default::default() }, String::new());
        let text = gist(src, l, (peer, pace), cw, &mut head, buf);
        if peer {
            said = said_by(&from, &head, if open { cw } else { 0 }, sub);
        } else {
            said.push_str(words::sep());
        }
        if !open {
            said.push_str(&text);
        }
    }
    (said, pace, true)
}

/// 日志第 `l` 行那句话的开头，够写一行为止：连着的空白并成一个空格，外面包着的（见 [`wrapped`]）不要，它的头一行写进 `head`。
#[lean]
fn gist(src: &mut Src, l: u32, (peer, pace): (bool, u8), cw: usize, head: &mut String, buf: &mut Vec<u8>) -> String {
    let (mut said, mut at) = (String::new(), (true, 0));
    pour(src, buf, Spot::Field(l, "text"), 0, &mut #[cold] |_, _, p| {
        squeeze(peer, p, &mut at, head, &mut said);
        said.len() <= cw * 4 + 64
    });
    let end = match pace {
        b'd' => said.rfind(" Call schedule_wakeup "),
        _ if head.starts_with('<') => Some(unwrapped(&said).len()),
        _ => None,
    };
    said.truncate(end.unwrap_or(said.len()));
    said
}

/// 接着的一段 `p` 照 [`gist`] 的样子写进 `head`、`said`；`first`、`left` 是还没有看过头一行、前面不是原话的还剩几行。
#[lean]
fn squeeze(peer: bool, p: &str, (first, left): &mut (bool, u32), head: &mut String, said: &mut String) {
    if core::mem::take(first) {
        *left = wrapped(peer, p);
        head.push_str(if *left > 0 { p } else { "" });
    }
    for c in p.chars() {
        match c {
            _ if *left > 0 => *left -= (c == '\n') as u32,
            ' ' | '\n' | '\t' | '\r' => {
                if !said.is_empty() && !said.ends_with(' ') {
                    said.push(' ');
                }
            }
            _ => said.push(c),
        }
    }
}

/// 排着的一封来信写成的一行，和它进了正文、收着的时候一样；`tail`、`text` 见 [`Core::letters`]，`sub` 见 [`Core::sub`]。
#[lean]
pub fn letter((tail, text): (&str, &str), sub: u8) -> String {
    let (mut head, mut said, mut at) = (String::new(), String::new(), (true, 0));
    text.split_inclusive('\n').for_each(#[cold] |p| squeeze(true, p, &mut at, &mut head, &mut said));
    let tail = [tail, "}"].concat();
    said_by(&sender(tail.as_bytes()), &head, 0, sub) + if head.starts_with('<') { unwrapped(&said) } else { &said }
}

/// 交给模型的一句，前面有几行不是原话；`first` 是它的头一行。到点交进来的、别的会话和自己的子代理发来的包着一层标签，头一行、末一行是它。派这个子代理的会话
/// 说的不包，只有派出来时的任务前面有一句说明和一个空行（见 [`peers::VENUE`]），带着对话的
/// 有三行（见 [`peers::FORK`]）。
#[lean]
fn wrapped(peer: bool, first: &str) -> u32 {
    if first.trim_end() == peers::VENUE.trim_end() {
        return 2;
    }
    if peer && first.trim_end() == "<fork>" {
        return 4;
    }
    (!peer || first.starts_with("<session-") || first.starts_with("<subagent-")) as u32
}

/// 停了的有原因就接在 `label` 后面：头三个的先后和 [`tx::WHY`] 一样，最后一个和第一个都是程序没了，写的一样。
#[lean]
pub fn because(reason: &str, label: &mut String) {
    if let Some(why) = crate::base::opt::index("aborted\ntimed_out\ntoo_large\nrestarted\n", b'\n', reason) {
        label.push_str(words::sep());
        label.push_str(tx::WHY.at(why % 3).get());
    }
}

/// 一行的最后几个字节是 `,"at":123}`：交回那个数。这几个引号没有转义，所以它们不在哪个字符串里面；
/// 紧跟着的 `}` 是整行的最后一个字节，所以这是最外层的那一格。
pub fn at_of(tail: &[u8]) -> Option<u64> {
    let body = tail.strip_suffix(b"}")?;
    let digits = body.iter().rev().take_while(|b| b.is_ascii_digit()).count();
    let (head, num) = body.split_at(body.len() - digits);
    if digits == 0 || !head.ends_with(b",\"at\":") {
        return None;
    }
    json::Raw(core::str::from_utf8(num).ok()?).as_u64()
}

/// 一行最外层（和 `usage` 里）的一个数、型号，记进 `b`。
fn bill(w: &json::Walk, ev: &json::Ev, b: &mut Bill) {
    let n = match *ev {
        json::Ev::Str(p) if w.depth() == 1 && w.key(1) == "model" => return json::unescape(p, &mut b.model),
        json::Ev::Str(p) if w.key(2) == "currency" => return unit(w, p, b),
        json::Ev::Scalar(t) => json::Raw(t).as_u64().unwrap_or(0),
        _ => return,
    };
    match (w.depth(), w.key(1), w.key(2)) {
        (1, "first", _) => b.first = n,
        (1, "ms", _) => b.ms = n,
        (1, "at", _) => b.at = n,
        (1, "before", _) => b.was = n,
        (1, "after", _) => b.now = n,
        (2, "usage", "input") => b.usage.input = n,
        (2, "usage", "output") => b.usage.output = n,
        (2, "usage", "cache_read") => b.usage.cache_read = n,
        (2, "usage", "broke") => b.usage.broke = n > 0,
        (2, "usage", "cost") => b.usage.cost.n = n,
        _ => {}
    }
}

/// 花费是哪一种币。写出来的时候不洗，所以只认字母。
#[lean]
fn unit(w: &json::Walk, p: &str, b: &mut Bill) {
    if w.key(1) == "usage" && p.bytes().all(|b| b.is_ascii_uppercase()) {
        b.usage.cost.unit = p.as_bytes().try_into().unwrap_or_default();
    }
}

/// 核心的索引里，子代理的报告有这几位。
const REPORT: u8 = log::AGENT | log::WOKE;

/// 换预设的一行、说给人听的一行（见 [`log::NOTE`]）写什么；添了、去掉了一件工具的，交回添了没有和文件在哪。
#[lean]
fn worn(src: &mut Src, line: u32, buf: &mut Vec<u8>, said: &mut String) -> Option<(bool, String)> {
    if (src.bits)(line).1 == log::NOTE {
        buf.resize((src.size)(line) as usize, 0);
        (src.part)(line, 0, buf, true);
        let row = core::str::from_utf8(buf).unwrap_or_default();
        let get = #[cold] #[inline(never)] |name: &str| json::root(row)?.child("said")?.child("fields")?.child(name);
        let text = #[cold] #[inline(never)] |name: &str| {
            let mut s = String::new();
            get(name).into_iter().for_each(#[cold] |v| _ = v.unescape_into(&mut s));
            s
        };
        if let Some(key) = row.strip_prefix("{\"k\":\"note\",\"said\":{\"key\":\"tools/") {
            let (added, mut flat) = (key.starts_with("added\""), String::new());
            let what = if added { tx::TOOL_ADDED } else { tx::TOOL_REMOVED };
            what.put(&[fmt::Arg::S(text::one_line(&text("name"), &mut flat))], said);
            return Some((added, text("path")));
        }
        let hops = get("hops").and_then(#[cold] |v| v.as_u64());
        tx::HOPS_PAUSED.put(&[fmt::Arg::N(hops.unwrap_or(0))], said);
        return None;
    }
    let (mut name, mut flat) = (String::new(), String::new());
    walk(src, line, (0, 0), buf, &mut #[cold] |w, _, ev| {
        if let (json::Ev::Str(p), 2, "preset", "name") = (ev, w.depth(), w.key(1), w.key(2)) {
            json::unescape(p, &mut name);
        }
        true
    });
    tx::WORN.put(&[fmt::Arg::S(words::preset(text::one_line(&name, &mut flat)))], said);
    None
}

/// 别处发来的一句是哪个会话发的，和那个会话的标题。`tail` 是这一行的末尾一块：要的几格都在行尾，前面的原文可以很长，不去读它；引号在原文里都转义了，
/// 找到的一定是那一格。
#[lean]
fn sender(tail: &[u8]) -> (String, String) {
    let at = tail.windows(9).rposition(#[cold] |w| w == b",\"from\":\"" || w == b",\"peer\":\"").unwrap_or(0);
    let row = String::from("{") + core::str::from_utf8(tail.get(at + 1..).unwrap_or_default()).unwrap_or("}");
    let get = #[cold] |key| {
        let mut s = String::new();
        json::get(&row, &[key]).map(#[cold] |v| v.unescape_into(&mut s));
        s
    };
    (get("from") + &get("peer"), get("title"))
}

/// 一行里写在那句话前面的来处，末尾是冒号；`head` 是那句话外面包着的头一行。点开的带上标题，一共不超过 `wide` 列，截的是标题；收着的（`wide` 是 0）不写，
/// 标题多半就是头一句话，很长，写了就看不到发来的是什么。
#[lean]
fn said_by((id, title): &(String, String), head: &str, wide: usize, sub: u8) -> String {
    // 编号只写末尾 8 位，同会话列表。
    let (short, mut said) = (id.get(id.len().saturating_sub(8)..).unwrap_or(id), String::new());
    // 自己派的子代理，头一行是 `<subagent-message job="j3" title="…">`。
    let job = crate::base::opt::split(head, '"').filter(#[cold] |h| h.0.starts_with("<subagent-")).and_then(#[cold] |h| crate::base::opt::split(h.1, '"'));
    let (plain, titled, who) = match job {
        _ if id == "outside" => return tx::FROM_OUTSIDE.get().into(),
        Some((job, _)) => (tx::FROM_AGENT, tx::FROM_AGENT_TITLED, job),
        // 子代理只收得到派它的和自己派的发来的。再往下一层的，派它的不是主会话。
        None if sub == 1 => return tx::FROM_MAIN.get().into(),
        None => (tx::FROM_SESSION, tx::FROM_TITLED, short),
    };
    if wide == 0 || title.is_empty() {
        plain.put(&[fmt::Arg::S(who)], &mut said);
        return said;
    }
    let (mut bare, mut flat, mut fits) = (String::new(), String::new(), String::new());
    titled.put(&[fmt::Arg::S(who), fmt::Arg::S("")], &mut bare);
    text::truncate(text::one_line(title, &mut flat), wide.saturating_sub(text::width(&bare)), &mut fits);
    titled.put(&[fmt::Arg::S(who), fmt::Arg::S(&fits)], &mut said);
    said
}

/// 别处来的一句 `said` 去掉末尾的收尾标签；读到够一行就停的没有。
#[lean]
fn unwrapped(said: &str) -> &str {
    for tag in " </scheduled-task> \n </session-message> \n </session-idle> \n </subagent-message> ".lines() {
        if let Some(said) = said.strip_suffix(tag) {
            return said;
        }
        // 什么都没有写的，只有标签。
        if said.trim() == tag.trim() {
            return "";
        }
    }
    said
}

/// 第 `l` 行的用量、型号、时刻：都在行尾，只读最后 `TAIL_READ` 个字节（短行是整行）；读不出来（外面写的）才整行扫。
/// 有没有思考、有没有字、几个调用不用读，核心的索引里有（[`Src::bits`]）。
fn bill_of(src: &mut Src, l: u32, buf: &mut Vec<u8>) -> Bill {
    let (size, mut b) = ((src.size)(l), Bill::default());
    buf.resize(CHUNK, 0);
    let n = size.min(TAIL_READ as u32);
    let n = src.read(l, size - n, &mut buf[..n as usize]);
    let tail = &buf[..n];
    let kind = (src.kind)(l);
    if !matches!(kind, log::ASSISTANT | log::OTHER | log::COMPACT) {
        // 用户的话、工具结果、结束行：只有时刻。
        if let Some(at) = at_of(tail) {
            return Bill { at, ..b };
        }
    } else if let Some(pos) = tail.windows(USAGE.len()).rposition(|w| w == USAGE) {
        // 从最后一个 `,"usage":{` 起照 JSON 读，读到行尾正好收口才算数。分两次喂：最后那个 `}` 以前不许收口（收了口就是
        // 套在里面的另一个 `usage`），喂了它正好收口。
        let (mut w, mut closed) = (json::Walk::default(), false);
        w.feed(b"{", false, &mut |_, _| {});
        let (body, last) = tail[pos + 1..].split_at(tail.len() - pos - 2);
        let mut see = |w: &json::Walk, ev: json::Ev, closed: &mut bool| {
            *closed |= matches!(ev, json::Ev::Close) && w.depth() == 1;
            bill(w, &ev, &mut b);
        };
        let used = w.feed(body, false, &mut |w, ev| see(w, ev, &mut closed));
        if !closed && used == body.len() {
            w.feed(last, true, &mut |w, ev| see(w, ev, &mut closed));
            if closed {
                b.from = size - tail.len() as u32 + pos as u32;
                return b;
            }
        }
    }
    let mut b = Bill { from: size, ..Bill::default() };
    // 不算数的行多半不是回答，不为它读一整行。
    if kind == log::OTHER {
        return b;
    }
    walk(src, l, (0, 0), buf, &mut #[inline(never)] |w, _, ev| {
        bill(w, &ev, &mut b);
        true
    });
    b
}

/// 日志第 `l` 行是什么时候写的，只看行尾。
#[cold]
fn at_of_line(src: &mut Src, l: u32, buf: &mut Vec<u8>) -> u64 {
    let size = (src.size)(l);
    buf.resize(size.min(TAIL_READ as u32) as usize, 0);
    let n = src.read(l, size - buf.len() as u32, buf);
    at_of(&buf[..n]).unwrap_or(0)
}

const USAGE: &[u8] = b",\"usage\":{";

/// 第 `l` 行里有不是走 chat 来的 `kept`：它里面的密文不是说出来的，分时间的时候只算到它前面。
#[cold]
fn before_kept(src: &mut Src, l: u32, buf: &mut Vec<u8>, mut from: u32) -> u32 {
    let noted = (src.mark)(l, 0);
    walk(src, l, noted, buf, &mut #[cold] |w, at, ev| {
        let kept = matches!((ev, w.depth(), w.key(1)), (json::Ev::Open, 2, "kept"));
        if kept {
            from = at - ",\"kept\":{".len() as u32;
        }
        !kept
    });
    from
}

/// 第 `l` 行那条回答里思考、字、参数各占的时间照原文的字数分：交回 (开口的时刻, 想完的时刻, 字写完的时刻, 思考在这一行的
/// 哪里为止)。读行尾，和思考的末尾、头一个调用附近的一块（核心记着的不用读）。
fn times(src: &mut Src, l: u32, buf: &mut Vec<u8>) -> (u64, u64, u64, u32) {
    src.hold(l);
    let mut b = bill_of(src, l, buf);
    let (bits, n) = (src.bits)(l);
    if bits & log::KEPT != 0 {
        b.from = before_kept(src, l, buf, b.from);
    }
    let (noted, call) = ((src.mark)(l, 0), (src.mark)(l, 1));
    let mut end = if bits & log::THOUGHT == 0 { log::THOUGHT_AT } else { noted.0 };
    let mut calls = if n == 0 { b.from } else if call.1 == 1 { call.0 } else { 0 };
    if end == 0 || calls == 0 {
        walk(src, l, noted, buf, &mut #[inline(never)] |w, at, ev| {
            match (ev, w.depth(), w.key(1)) {
                (json::Ev::End, 1, "reasoning") => end = at - 1,
                (json::Ev::Open, 2, "calls") if calls == 0 => calls = at,
                _ => {}
            }
            end == 0 || calls == 0
        });
    }
    let open = b.at.saturating_sub(b.ms) + b.first.min(b.ms);
    let (span, all) = (b.at.saturating_sub(open), b.from.saturating_sub(log::THOUGHT_AT).max(1) as u64);
    let at = |x: u32| open + span * (x.saturating_sub(log::THOUGHT_AT) as u64).min(all) / all;
    (open, at(end), at(calls.max(end)), end)
}

/// 日志里的一段字在哪：某一行最外层的一个字符串值、某一行第几个调用（从 1 数）的命令、正在收的那条回答的思考、字；
/// 断过的一条回答（从哪一行到哪一行，末一截是不是正在收），见 [`parts`]。
#[derive(Clone, Copy)]
enum Spot {
    Field(u32, &'static str),
    Command(u32, u16),
    Thinking,
    Saying,
    Parts(u32, u32, bool),
}

/// 要排的一段字：在日志里，或者就在手里；或者是正在收的回答（手里那一截、它从哪起、[`Live::map`]，更早的从哪里读）。
#[derive(Clone, Copy)]
enum Text<'a> {
    At(Spot),
    Mem(&'a str),
    Live(&'a str, u32, &'a core::cell::RefCell<Vec<(u32, u32)>>, Spot),
    /// 日志第几行里人说的话，里面的块收着；带不带图。
    Folded(u32, bool),
    /// 日志里的一段，到原文的这里为止（一行的开头）。
    Upto(Spot, u32),
}

/// 字符串原文的一截：在每个转义的换行后面切开，一段一段解了转义交出去（这一段在原文里从哪起、解好的字）。
/// `at` 是这一截从哪起；`exact` 是切出来的每一段都知道自己从哪起，不然只有头一段知道。交回 false 是对方不要了。
fn split(p: &str, at: u32, exact: bool, tmp: &mut String, f: &mut dyn FnMut(u32, &str) -> bool) -> bool {
    let b = p.as_bytes();
    let (mut a, mut i) = (0, 0);
    while i < b.len() {
        let nl = b[i] == b'\\' && b.get(i + 1) == Some(&b'n');
        i = (i + if b[i] == b'\\' { 2 } else { 1 }).min(b.len());
        if nl || i == b.len() {
            tmp.clear();
            json::unescape(&p[a..i], tmp);
            if !f(if at != NO_OFF && (a == 0 || exact) { at + a as u32 } else { NO_OFF }, tmp) {
                return false;
            }
            a = i;
        }
    }
    true
}

/// 断过的一条回答：几截的字连着交，和没有断过一样。起点从头一截那一行的开头数起，一行接着一行。
#[lean]
fn chain(src: &mut Src, buf: &mut Vec<u8>, (first, last, live): (u32, u32, bool), from: u32, f: &mut dyn FnMut(&mut Src, u32, &str) -> bool) -> bool {
    let mut base = 0;
    for l in first..=last {
        let (now, size) = (live && l == last, if l < last { (src.size)(l) } else { NO_OFF - base });
        if from < base + size && (now || inked(src, l)) {
            let spot = if now { Spot::Saying } else { Spot::Field(l, "text") };
            if !pour(src, buf, spot, from.saturating_sub(base), &mut #[cold] |src, off, p| f(src, if off == NO_OFF { off } else { base + off }, p)) {
                return false;
            }
        }
        base += size;
    }
    true
}

/// 日志第 `l` 行是说了话的回答。
#[cold]
fn inked(src: &mut Src, l: u32) -> bool {
    (src.kind)(l) == log::ASSISTANT && (src.bits)(l).0 & log::INKED != 0
}

/// 把日志里的一段字分块读出来、解了转义，一截一截交给 `f`（读日志的口子、这一截在原文里从哪起、解好的字）；
/// 一截至多到一个换行为止。`f` 交回 false 就不再读，这时交回 false。
/// `from` 是从原文的哪起（以前交出去的某个起点），0 是从头；能从那里接着读的一截才有起点，别的是 `NO_OFF`。
/// 起点对调用方只是一个号码：命令的头一截的起点带着 `HEAD`。
/// 一次只有一块 4 kB 的原文和它解出来的字在内存里。
fn pour(src: &mut Src, buf: &mut Vec<u8>, spot: Spot, from: u32, f: &mut dyn FnMut(&mut Src, u32, &str) -> bool) -> bool {
    if let Spot::Parts(a, b, live) = spot {
        return chain(src, buf, (a, b, live), from, f);
    }
    buf.resize(CHUNK, 0);
    let (from, head) = (from & !HEAD, from & HEAD != 0);
    // 接着读：`from` 在那个字符串值里面，给扫描器补一个引号就能照字符串往下读。
    let resumed = from > 0 || matches!(spot, Spot::Thinking | Spot::Saying);
    // 从头读的时候从记着的一处读起，不用先读过这一行里它前面的东西。
    let noted = match spot {
        _ if resumed => (0, 0),
        Spot::Field(l, "text") => (src.mark)(l, 0),
        Spot::Command(l, k) => (src.mark)(l, k),
        _ => (0, 0),
    };
    // 命令是套在参数那个字符串里的另一层 JSON：解出来的一截接在 `stage` 后面，再喂给里面那一层的扫描器。
    // 里面那一层也接着读，除非起点是参数的开头（`head`）：那就照 JSON 从头找命令。
    let (mut w, mut inner, mut stage) = (resume(noted), json::Walk::default(), String::new());
    let deep = resumed && !head;
    if resumed {
        w.feed(b"\"", false, &mut |_, _| {});
    }
    if deep {
        inner.feed(b"\"", false, &mut |_, _| {});
    }
    // 参数从原文的哪起。
    let mut args = NO_OFF;
    let (mut tmp, mut tmp2, mut no, mut off) = (String::new(), String::new(), noted.1.max(1), from.max(noted.0));
    // 正在收的思考照它在日志那一行里的位置数：记号落盘以后还作数。
    let base_at = if matches!(spot, Spot::Thinking) { log::THOUGHT_AT } else { 0 };
    off = off.max(base_at);
    // 0 是还没读到，1 是正在交，2 是交完了，3 是对方不要了。
    let mut state = 0;
    while state < 2 {
        let n = match spot {
            Spot::Thinking => (src.live)(off - base_at, buf),
            Spot::Saying => (src.said)(off, buf),
            Spot::Field(l, _) | Spot::Command(l, _) | Spot::Parts(l, ..) => src.read(l, off, buf),
        };
        let base = buf.as_ptr() as usize;
        let used = w.feed(&buf[..n], n < CHUNK, &mut |w, ev| {
            let d = w.depth();
            let ours = state < 2
                && match spot {
                    _ if resumed => d == 0,
                    Spot::Field(_, key) => d == 1 && w.key(1) == key,
                    Spot::Command(_, k) => d == 3 && w.key(1) == "calls" && w.key(3) == "args" && no == k,
                    Spot::Thinking | Spot::Saying | Spot::Parts(..) => false,
                };
            match ev {
                json::Ev::Close if d == 3 && w.key(1) == "calls" => no += 1,
                json::Ev::Scalar(_) | json::Ev::End if d == 2 && w.key(1) == "calls" => no += 1,
                json::Ev::Str(p) if ours => {
                    let at = off + (p.as_ptr() as usize - base) as u32;
                    if let Spot::Command(..) = spot {
                        tmp.clear();
                        json::unescape(p, &mut tmp);
                        if args == NO_OFF {
                            args = at;
                        }
                        // 这一截的开头正好是里面那一层命令里的一处（上一截没有剩下半个转义），才能从这里接着读；
                        // 命令的头一截从参数的开头接着读。
                        let at = match state {
                            0 => args | HEAD,
                            _ if stage.is_empty() => at,
                            _ => NO_OFF,
                        };
                        stage.push_str(&tmp);
                        let used = inner.feed(stage.as_bytes(), false, &mut |iw, ev| {
                            let ours = state < 2 && if deep { iw.depth() == 0 } else { iw.depth() == 1 && iw.key(1) == "command" };
                            match ev {
                                json::Ev::Str(q) if ours => state = if split(q, at, false, &mut tmp2, &mut |o, s| f(src, o, s)) { 1 } else { 3 },
                                json::Ev::End if ours => state = 2,
                                _ => {}
                            }
                        });
                        stage.drain(..used);
                    } else {
                        state = if split(p, at, true, &mut tmp, &mut |o, s| f(src, o, s)) { 1 } else { 3 };
                    }
                }
                json::Ev::End if ours => state = 2,
                _ => {}
            }
        });
        off += used as u32;
        if n < CHUNK || used == 0 {
            break;
        }
    }
    state != 3
}

/// 一段字从 `from` 起一行一行交给 `f`（读日志的口子、这一行在原文里从哪起、这一行，不带换行符）；
/// 最后一行没有换行符，空的也交。太长的一行切成几行交（见 [`long`]）。`f` 交回 false 就停，这时交回 false。
fn lines(src: &mut Src, buf: &mut Vec<u8>, text: Text, from: u32, f: &mut dyn FnMut(&mut Src, u32, &str) -> bool) -> bool {
    // 一行分几截到：攒在这里；`at` 是它从哪起。
    let (mut line, mut at) = (String::new(), from);
    let (go, mem) = match text {
        Text::Mem(s) => (true, &s[from as usize..]),
        Text::Folded(..) | Text::Upto(..) => return true,
        Text::Live(tail, t0, ..) if from >= t0 => (true, rest(tail, from - t0)),
        Text::Live(tail, t0, map, spot) => {
            // 手里那一截以前的向核心读：从 `from` 前面最近的一处读起，解了转义数着走到 `from`，
            // 走到手里那一截的头一个行首就换成手里的。偏移都是解了转义以后的。
            let (mut d, r0) = near(&map.borrow(), from);
            let mut mem = "";
            let go = pour(src, buf, spot, r0, &mut #[inline(never)] |src, raw, p| {
                if line.is_empty() && d >= t0 {
                    mem = rest(tail, d - t0);
                    return false;
                }
                // 走过的地方对照表里还空着（收字的时候没记：核心重放的、没画过的时候到的）就补一处，下回不用从头读。
                if raw != NO_OFF {
                    let mut map = map.borrow_mut();
                    let i = map.partition_point(|p| p.0 <= d);
                    if d >= map[..i].last().map_or(0, |p| p.0) + win::GAP && map.get(i).is_none_or(|p| p.0 >= d + win::GAP) {
                        map.insert(i, (d, raw));
                    }
                }
                let skip = from.saturating_sub(d);
                d += p.len() as u32;
                d <= from || gather(src, &mut line, &mut at, true, rest(p, skip), false, f)
            });
            (go || !mem.is_empty(), mem)
        }
        Text::At(spot) => {
            let go = pour(src, buf, spot, from, &mut #[inline(never)] |src, off, p| {
                if line.is_empty() {
                    at = off;
                }
                gather(src, &mut line, &mut at, false, p, false, f)
            });
            (go, "")
        }
    };
    let exact = !matches!(text, Text::At(_));
    go && mem.split('\n').all(|p| gather(src, &mut line, &mut at, exact, p, true, f))
}

/// 一行长过 [`LONG`] 时在哪切开：第 `from` 个字节以后头一个汉字、头一个词的前面，不会拆开一个表情、一个带音调的字，后半截也不会被
/// 认成列表、标题。不切在行内代码、`*`、`**`、`~~` 中间，那样后半截的格式全会配反；开了 4 kB 还没收的当成单着的，不等它。
/// 找到 1.5 份 [`LONG`] 还没有就见到字母便切，到两份都没有就不切，后面来的也不再从头找。
/// 后半截没有这一行的引子，所以缩进着的、引用、列表、标题的行不切，会从那一块里掉出来；表格的行不切，格子会错位；前半截里有转义序列的
/// 也不切。
fn long(s: &str, from: usize) -> Option<usize> {
    // 没收的行内代码用了几个反引号（要一样多的才收得了，里面的别的记号不算）；没收的 `*`、`**`、`~~` 各在哪个字节后面开的。
    let (b, from, mut code, mut open) = (s.as_bytes(), from.max(LONG), 0, [0; 3]);
    if b.len() <= from || from >= LONG * 2 || s.starts_with([' ', '\t', '|']) || block_start(s) {
        return None;
    }
    let at = (0..b.len().min(LONG * 2)).find(|&i| {
        let (c, was) = (b[i], if i > 0 { b[i - 1] } else { b' ' });
        if matches!(c, b'`' | b'*' | b'~') && was != c && was != b'\\' {
            let n = b[i..].iter().take_while(|&&x| x == c).count();
            if c == b'`' {
                code = if code == 0 { n } else if code == n { 0 } else { code };
            } else if code == 0 && (c == b'*' || n == 2) {
                // `***` 是 `*` 和 `**` 两样：各开各的，各收各的（`**粗 *斜***`、`**粗***斜*`）。
                let ((opens, shuts), its) = (flank(s, i, i + n), if c == b'~' { 4 } else { n & 3 });
                for (_, at) in open.iter_mut().enumerate().filter(|o| its & 1 << o.0 != 0) {
                    if *at > 0 && shuts {
                        *at = 0;
                    } else if *at == 0 && opens {
                        *at = i + 1;
                    }
                }
            }
        }
        let word = matches!(c, 0xe4..=0xe9) || c.is_ascii_alphabetic();
        let shut = || code == 0 && !was.is_ascii_graphic() && open.iter().all(|&o| o == 0 || i > o + LONG / 4);
        i >= from && word && (i >= LONG / 2 * 3 || shut())
    })?;
    (!s[..at].contains('|') && !text::dirty(&s[..at])).then_some(at)
}

/// 一行分几截到（`p` 是一截，行尾的那一截带着换行符，或者 `end`）：攒在 `line` 里，到了行尾、或者攒得太长，就把它（从 `at` 起）交给
/// `f`。`exact`：偏移是照解了转义以后数的，交走以后剩下的从哪起跟着数。
fn gather(src: &mut Src, line: &mut String, at: &mut u32, exact: bool, p: &str, end: bool, f: &mut dyn FnMut(&mut Src, u32, &str) -> bool) -> bool {
    let (body, mut had, mut held) = (p.strip_suffix('\n'), line.len(), core::mem::take(line));
    // 前面没有攒着的，就在这一截里切，不拷：太长的一行不多占一份。
    let mut s = body.unwrap_or(p);
    if had > 0 {
        held.push_str(s);
        s = &held;
    }
    loop {
        let k = long(s, had);
        if k.is_none() && body.is_none() && !end {
            break;
        }
        let (l, rest) = s.split_at(k.unwrap_or(s.len()));
        let from = core::mem::replace(at, if exact { *at + l.len() as u32 + k.is_none() as u32 } else { NO_OFF });
        let go = f(src, from, l);
        if !go || k.is_none() {
            return go;
        }
        (s, had) = (rest, 0);
    }
    *line = if s.len() == held.len() { held } else { s.to_owned() };
    true
}

/// 对照表（见 [`Live::map`]）里 `at` 前面最近的一处。
fn near(map: &[(u32, u32)], at: u32) -> (u32, u32) {
    map[..map.partition_point(|p| p.0 <= at)].last().copied().unwrap_or_default()
}

/// 出错结束的那一轮末尾写的原因，照 `cw` 列折行。
#[lean]
fn failed_rows(error: &str, cw: usize, out: &mut Vec<Line>) {
    let (mut s, mut buf) = (String::from(tx::FAILED.get()), String::new());
    s.push_str(text::one_line(&words::ended(error), &mut buf));
    let mut wrap = Vec::new();
    text::wrap(&s, cw, &mut wrap);
    out.extend(wrap.iter().map(|&(a, b)| {
        let mut l = row(&[(&s[a as usize..b as usize], theme::ERROR)]);
        l.joined = a > 0;
        l
    }));
}

/// 表格要先看一遍才知道列宽（见 [`Md::wants`]）：把它要的那些行从原文里读给它。
fn look(md: &mut Md, src: &mut Src, buf: &mut Vec<u8>, text: Text) {
    if let Some(at) = md.wants() {
        lines(src, buf, text, at, &mut |_, _, l| md.look(l));
        md.fit();
    }
}

fn has_text(s: &str) -> bool {
    !s.trim().is_empty()
}

/// 一段里数出来的东西，写概要行用。
#[derive(Default)]
struct Sum {
    cmds: u32,
    tools: u32,
    thoughts: u32,
    errs: u32,
    /// 后台命令的回报，子代理的报告。
    reports: [u32; 2],
    /// 只有一条命令时它的说明；它出没出错。
    desc: String,
    cmd_err: bool,
    think_ms: u64,
    t0: u64,
    t1: u64,
}

/// 概要行：`Ran 2 commands · 1 thought · 3s`。
fn summary(s: &Sum, cw: usize) -> Line {
    let dim = theme::DIM;
    let mut lead = String::new();
    if s.cmds + s.tools == 0 {
        tx::THOUGHT_FOR.brief(0, &mut lead);
        meter::clock(meter::whole_secs(s.think_ms), &mut lead);
        return row(&[(&lead, dim)]);
    }
    let described = s.cmds == 1 && !s.desc.is_empty();
    if !described {
        if s.cmds > 0 { tx::RAN.brief(s.cmds as u64, &mut lead) } else { tx::USED.brief(s.tools as u64, &mut lead) }
    }
    let (mut mid, mut errs, mut tail) = (String::new(), String::new(), String::new());
    if s.cmds > 0 && s.tools > 0 {
        mid.push_str(words::sep());
        tx::TOOLS.brief(s.tools as u64, &mut mid);
    }
    if s.thoughts > 0 {
        mid.push_str(words::sep());
        tx::THOUGHTS.brief(s.thoughts as u64, &mut mid);
    }
    if s.errs > 0 {
        mid.push_str(words::sep());
        tx::ERRORS.brief(s.errs as u64, &mut errs);
    }
    for (n, said) in s.reports.into_iter().zip([tx::REPORTS, tx::AGENT_REPORTS]) {
        if n > 0 {
            tail.push_str(words::sep());
            said.brief(n as u64, &mut tail);
        }
    }
    tail.push_str(words::sep());
    meter::clock(meter::whole_secs(s.t1.saturating_sub(s.t0)), &mut tail);
    let rest = text::width(&mid) + text::width(&errs) + text::width(&tail);
    let room = cw.saturating_sub(2);
    let all = if s.cmds == 1 && s.tools == 0 && s.cmd_err { theme::ERROR } else { dim };
    if described && room >= rest + 2 {
        text::truncate(&s.desc, room - rest, &mut lead);
    } else if described {
        lead.push_str(&s.desc);
    }
    let mut l = row(&[(&lead, all), (&mid, all), (&errs, theme::ERROR), (&tail, all)]);
    if text::width(&l.text) > room {
        let whole = core::mem::take(&mut l.text);
        l.spans.clear();
        let mut cut = String::new();
        text::truncate(&whole, room, &mut cut);
        l.push(&cut, all);
    }
    l
}

/// 结束行：几格用 ` · ` 连，放不下时只在格与格之间折行，下一行以 `· ` 开头。
fn done_rows(cells: &[&str], cw: usize, out: &mut Vec<Line>) {
    let (mut cur, sep) = (String::new(), words::sep());
    words::put(opt::ICON_DONE.char(), " ", &mut cur);
    let mut first = true;
    for c in cells {
        if !first && text::width(&cur) + text::width(sep) + text::width(c) > cw {
            out.push(row(&[(&cur, theme::DIM)]));
            cur.clear();
            words::put(opt::ICON_QUEUED.char(), " ", &mut cur);
            first = true;
        }
        if !first {
            cur.push_str(sep);
        }
        let room = cw.saturating_sub(text::width(&cur));
        text::truncate(c, room, &mut cur);
        first = false;
    }
    out.push(row(&[(&cur, theme::DIM)]));
}

/// 往一条里排：行交给 `win`（它只留要的那一截）。`cw` 以后的几格只有步骤段用。
struct Out<'a> {
    win: Win<'a>,
    subs: &'a mut Vec<Mark>,
    tab: &'a mut Table,
    cw: usize,
    /// 点开的是第几步（从 1 数）。
    open: u16,
    no: u16,
    /// 写进了日志的排到第几步。
    landed: u16,
    prev_err: bool,
    /// 要找的那一步和它的标题在第几行（见 [`View::seek`]）。
    seek: u16,
    found: Option<usize>,
    /// 见 [`Laid::solid`]。
    solid: Option<usize>,
    /// 步骤段只排到这一步前面为止（段的第几行日志、第几个部件；只重数中间的一小段，见 [`View::reopen`]）。
    until: (u32, u16),
    wrap: Vec<(u32, u32)>,
    tmp: String,
}

impl Out<'_> {
    fn push(&mut self, line: Line, hit: u16, shade: bool) {
        self.win.push(line, Meta { gut: 0, hit, shade });
    }

    /// 一步：标题行（前面先接一根连接线）和预览。`err` 是它出了错；`gut` 是标题的槽里画什么；`note` 接在标题后面；
    /// `out` 是输出的最后几行（见 [`cut`]）和它至多几行，空一行接在命令的预览下面。
    /// 交回这一步是不是点开的：点开的这里只排标题，全文由调用方接着排。
    fn step(&mut self, s: &Step, err: bool, gut: u8, note: &str, out: (&str, u32)) -> bool {
        self.no = (self.no + 1).min(UNK - 2);
        let opened = self.open == self.no;
        // 走完的段头一行是概要，第一步也接在它下面。
        if self.win.row > 0 && !self.win.skip() {
            let mut line = Line::new();
            words::put(opt::ICON_STEP_LINE.char(), "", &mut line.text);
            line.paint(if self.prev_err { theme::ERROR } else { theme::DIM });
            line.lead = DECOR;
            self.push(line, 0, false);
        }
        self.prev_err = err;
        if self.no == self.seek {
            self.found = Some(self.win.row);
        }
        let sty = if err { theme::ERROR } else { theme::DIM };
        // 点开着的一步，标题已经在手里的（见 [`Laid::solid`]）换成现在的：用时在走。
        let held = opened && self.win.held();
        if held || !self.win.skip() {
            let (mut cut, room) = (String::new(), self.cw.saturating_sub(2));
            // 标题太长时截它，`note` 留着；窄得放不下的不写。
            let note = if text::width(note) < room { note } else { "" };
            text::truncate(&s.label, room - text::width(note), &mut cut);
            cut.push_str(note);
            // 点开的一步连标题一起铺底色（照旧版）。
            let (icon, tone) = if err { (opt::ICON_ERROR.char(), sty) } else { (s.icon, s.tone) };
            let mut title = Line::new();
            title.mark(icon, tone);
            title.push(&cut, sty);
            let meta = Meta { gut, hit: self.no + 1, shade: opened };
            if held { self.win.swap(title, meta) } else { self.win.push(title, meta) }
        }
        if opened {
            return true;
        }
        let bar = (opt::ICON_STEP_LINE.char(), sty);
        let body = if s.part == 0 { Sty::of(Role::Thought) } else { sty };
        for r in s.rows.lines() {
            self.preview(r, bar, body);
        }
        if s.more > 0 {
            self.more(s.more, sty);
        }
        if !out.0.is_empty() {
            self.output(&s.rows, out, bar);
        }
        false
    }

    /// 命令后面还有 `n` 行没有预览。
    #[cold]
    #[inline(never)]
    fn more(&mut self, n: u32, sty: Sty) {
        if !self.win.skip() {
            self.push(omitted(n, false, sty), self.no + 1, false);
        }
    }

    /// 命令的预览 `above` 下面的输出，颜色和命令一样。命令长的，输出少画几行，至少画一半：两段合起来至多是输出那几行的一倍半。命令有几行不会变，
    /// 输出画几行也就不会一会儿多一会儿少。
    #[lean]
    fn output(&mut self, above: &str, (out, most): (&str, u32), bar: (char, Sty)) {
        let above = above.lines().count();
        if above > 0 {
            self.preview("", bar, bar.1);
        }
        let most = most as usize;
        let room = most - above.saturating_sub(most / 2).min(most / 2);
        out.lines().skip(out.lines().count().saturating_sub(room)).for_each(#[cold] |l| self.preview(l, bar, bar.1));
    }

    /// 预览的一行（已经截好了）。
    fn preview(&mut self, l: &str, bar: (char, Sty), sty: Sty) {
        if !self.win.skip() {
            let mut line = Line::new();
            line.mark(bar.0, bar.1);
            let rest = l.strip_prefix(FOLDED);
            line.joined = rest.is_some();
            line.push(rest.unwrap_or(l), sty);
            self.push(line, self.no + 1, false);
        }
    }
}

/// 一段不带格式的字排成什么样：折多宽、每行前面接什么、什么样式、行上的标记、回车是不是把一行里它前面的盖掉
///（照 [`washed`]；别的控制字符总是洗掉）。
/// `trim` 是首尾去掉什么：0 只去末尾的空白，1 去首尾的换行，2 去首尾的空白。
#[derive(Clone, Copy)]
struct Look {
    width: usize,
    lead: &'static str,
    sty: Sty,
    meta: Meta,
    cr: bool,
    trim: u8,
}

/// 点开的一步里的字是什么样子。
fn shaded(st: &Out, role: Role) -> Look {
    let (sty, thought) = (Sty { bg: Bg::Shade, ..Sty::of(role) }, role == Role::Thought);
    Look { width: st.cw.saturating_sub(2), lead: "  ", sty, meta: Meta { hit: st.no + 1, shade: true, ..Meta::default() }, cr: !thought, trim: if thought { 2 } else { 0 } }
}

/// 一段不带格式的字一截一截来，边来边折行排出去，和整段拿在手里先收拾（`clean`、去首尾空白）再折行排出来的行一样。
/// 手里只有现在这一行还没排出去的那一点。
struct Flow<'a> {
    look: Look,
    part: u8,
    /// 这一段的头一行是这一条的第几行。
    row0: usize,
    /// 现在这一行里还没排出去的字（收拾好的）。
    line: &'a mut String,
    wrap: &'a mut Vec<(u32, u32)>,
    /// 最近几截原文各自的起点，和它的头一个字在 `line` 里的位置（已经排出去的是负的，前面的行里一个换行算一个字节），和它前面来了多少字节。
    cuts: Vec<(u32, isize, usize)>,
    /// 一共来了多少字节，到最后一个记号（没有记过的，到开头）为止多少。
    got: usize,
    noted: usize,
    /// 从记号接着排：先去掉这么多字节。
    skip: usize,
    /// `line` 的开头接在上一行后面，不是新的一行。
    mid: bool,
    /// 开头要去掉的已经去完了。
    started: bool,
    /// 转义序列读到哪了（见 [`text::strip`]）；刚读到一个回车；这一行原文不是空的。
    esc: u8,
    cr: bool,
    raw: bool,
    /// 到这一行为止后面都还没有字（末尾的空白不要：排完了退回到这里）。
    solid: usize,
    /// 现在这一行开头时的行号、`solid`、记号有几个（回车把这一行盖掉时退回去）。
    line0: (usize, usize, usize),
    /// 沿路记记号（这一段头一次排到底以前，并且是从最后一个记号起的）；上一个记号以后来了多少字节。
    noting: bool,
    since: usize,
    /// 收着的话：正在走过第几段，这一段（贴的）有几行；还没有走到的图叫什么（见 [`names`]）；排出去的行里走过了几段贴的字，现在在块里的话它的样式（见 [`FOLD`]）。
    chips: Option<Box<Chips>>,
}

#[derive(Default)]
struct Chips {
    now: (usize, u64),
    /// 这一段的块上写什么，见 [`Cuts::name`]。
    name: String,
    /// 这一段末尾欠着的换行：后面还有字才算一行（见 `input::lines`）。
    owed: u64,
    names: String,
    folds: u8,
    block: Option<Sty>,
}

impl Chips {
    /// 排好的一行 `left`，里面块的两头换成样式，排进 `win`（`skip` 的不排）。跳过的行也要走一遍，记着走到了第几块。
    #[cold]
    #[inline(never)]
    fn row(&mut self, win: &mut Win, look: &Look, mut left: &str, joined: bool, skip: bool) {
        let mut l = row(&[(look.lead, look.sty)]);
        loop {
            let n = left.bytes().position(|b| b <= FILED as u8).unwrap_or(left.len());
            l.push(&left[..n], self.block.unwrap_or(look.sty));
            let Some(&c) = left.as_bytes().get(n) else { break };
            left = &left[n + 1..];
            let (paste, file) = ((c != PIC as u8) as u8, (c == FILED as u8) as u8 * FILE);
            self.block = if self.block.is_some() {
                None
            } else {
                self.folds = self.folds.saturating_add(paste);
                Some(Sty { bg: Bg::Chip, link: self.folds * paste, ..Sty::of(Role::Chip).with(BOLD | file) })
            };
        }
        if !skip {
            (l.lead, l.joined) = (look.lead.len() as u16, joined);
            win.push(l, look.meta);
        }
    }
}

impl<'a> Flow<'a> {
    /// 从头排起，不记记号。
    fn new(look: Look, line: &'a mut String, wrap: &'a mut Vec<(u32, u32)>) -> Flow<'a> {
        Flow { look, part: 0, row0: 0, line, wrap, cuts: Vec::new(), got: 0, noted: 0, skip: 0, mid: false, started: false, esc: 0, cr: false, raw: false, solid: 0, line0: (0, 0, 0), noting: false, since: 0, chips: None }
    }

    /// `cuts` 里的位置都往前挪 `d`；用不到的（下一处已经在 `line` 开头以前的）丢掉。
    fn shift(&mut self, d: usize) {
        self.cuts.iter_mut().for_each(|c| c.1 -= d as isize);
        let used = self.cuts.iter().rposition(|c| c.1 <= 0).unwrap_or(0);
        self.cuts.drain(..used);
    }

    /// `line` 的开头是一行的开头、前面的行不会再变：隔得够远就记一个记号。
    fn note(&mut self, win: &Win, subs: &mut Vec<Mark>) {
        let rows = win.row - self.row0;
        if !self.noting || self.solid != win.row || rows >= UNK as usize || self.since < win::GAP as usize {
            return;
        }
        if let Some(&(off, at, got)) = self.cuts.iter().rfind(|c| c.1 <= 0) {
            subs.push(Mark { off, rows: rows as u16, kind: self.part, aux: (-at) as u32 | (self.mid as u32) << 31 });
            (self.noted, self.since) = (got, 0);
        }
    }

    /// 把 `line` 折行排出去。`all`：这一行到头了，全排；不然最后两行留着（后面的字可能还落在这两行里）。
    fn rows(&mut self, win: &mut Win, all: bool) {
        if all && self.chips.as_ref().is_some_and(|c| !c.names.is_empty()) {
            self.picture();
        }
        text::wrap(self.line, self.look.width, self.wrap);
        let n = if all { self.wrap.len() } else { self.wrap.len().saturating_sub(2) };
        for &(a, b) in &self.wrap[..n] {
            let t = &self.line[a as usize..b as usize];
            let skip = win.skip();
            if let Some(c) = &mut self.chips {
                c.row(win, &self.look, t, a > 0 || self.mid, skip);
            } else if !skip {
                let mut l = row(&[(self.look.lead, self.look.sty), (t, self.look.sty)]);
                (l.lead, l.joined) = (self.look.lead.len() as u16, a > 0 || self.mid);
                win.push(l, self.look.meta);
            }
            if !t.trim_end().is_empty() {
                self.solid = win.row;
            }
        }
        self.mid = !all && (n > 0 || self.mid);
        let d = if all { self.line.len() + 1 } else { self.wrap[n].0 as usize };
        self.line.drain(..d.min(self.line.len()));
        self.shift(d);
    }

    /// 来了一截（`at` 是它在原文里从哪起，不知道是 `NO_OFF`）。一截里至多有一个换行，在末尾。
    fn piece(&mut self, win: &mut Win, subs: &mut Vec<Mark>, mut at: u32, s: &str) {
        let (mut body, nl) = s.strip_suffix('\n').map_or((s, false), |b| (b, true));
        let got = self.got;
        self.got += s.len();
        if !self.started {
            if self.look.trim == 2 {
                body = body.trim_start();
                at = NO_OFF;
            }
            if body.is_empty() && self.look.trim > 0 {
                return;
            }
            self.started = true;
        }
        self.raw |= !body.is_empty();
        if at != NO_OFF && self.esc == 0 && !self.cr {
            self.cuts.push((at, self.line.len() as isize, got));
            if self.line.is_empty() && self.skip == 0 {
                self.note(win, subs);
            }
        }
        self.since += s.len();
        let plain = !self.cr && self.esc == 0 && !body.contains(text::barred);
        if plain {
            self.line.push_str(body);
        }
        for c in body.chars().filter(|_| !plain) {
            // 回车后面还有字（或者又一个回车）：这一行前面的都被盖掉。行末单独一个回车不算。
            if self.look.cr && (self.cr || c == '\r') {
                if self.cr {
                    self.line.clear();
                    self.cuts.clear();
                    (self.esc, self.mid) = (0, false);
                    win.rewind(self.line0.0);
                    self.solid = self.line0.1;
                    if self.noting {
                        subs.truncate(self.line0.2);
                    }
                }
                self.cr = c == '\r';
                if self.cr {
                    continue;
                }
            }
            wash(&mut self.esc, c, self.line);
        }
        if self.skip > 0 {
            // 记号在这一行里：它前面的去掉。在后面的行里：这一行整个不要。
            let d = if self.line.len() >= self.skip { self.skip } else { self.line.len() + nl as usize };
            self.skip -= d;
            // 日志在外面被改过的，记的位置可能落在半个字上（见 [`rest`]）。
            self.line.drain(..keep(self.line, d));
            self.shift(d);
            if self.skip > 0 {
                (self.esc, self.cr) = (self.esc * !nl as u8, self.cr && !nl);
                return;
            }
        }
        if nl {
            self.rows(win, true);
            if self.look.trim == 1 && self.raw {
                self.solid = win.row;
            }
            (self.esc, self.cr, self.raw, self.line0) = (0, false, false, (win.row, self.solid, subs.len()));
        } else if self.line.len() > FLUSH {
            self.rows(win, false);
            self.note(win, subs);
        }
    }

    /// 整段都在手里的：只有点开着的步骤里有。
    #[lean]
    fn all(&mut self, win: &mut Win, subs: &mut Vec<Mark>, s: &str) -> bool {
        s.split_inclusive('\n').for_each(|p| self.piece(win, subs, NO_OFF, p));
        true
    }

    /// 收着的话来了第 `k` 段里的一截：贴的长的字只数行，走完了写一句 `[已粘贴 213 行]`。
    #[cold]
    #[inline(never)]
    fn fold(&mut self, win: &mut Win, subs: &mut Vec<Mark>, k: usize, name: &str, p: &str) -> bool {
        let Some(c) = &mut self.chips else { return false };
        if k != c.now.0 {
            if c.now.0 % 2 == 1 {
                let end = if c.name.is_empty() || c.now.1 > 1 { FOLD } else { FILED };
                self.line.push(end);
                chip(&c.name, c.now.1, self.line);
                self.line.push(end);
                (self.started, self.raw) = (true, true);
            }
            (c.now, c.owed, c.name) = ((k, 1), 0, name.into());
        }
        if k % 2 == 1 {
            let end = p.ends_with('\n') as usize;
            if p.len() > end {
                c.now.1 += core::mem::take(&mut c.owed);
            }
            c.owed += end as u64;
        } else {
            self.piece(win, subs, NO_OFF, p);
        }
        true
    }

    /// [`Text::Upto`] 的一段，从原文的 `from` 起，排到第 `stop` 行。
    #[lean]
    fn upto(&mut self, src: &mut Src, buf: &mut Vec<u8>, win: &mut Win, subs: &mut Vec<Mark>, (spot, from, upto): (Spot, u32, u32), stop: usize) -> bool {
        let mut over = false;
        let all = pour(src, buf, spot, from, &mut #[cold] |_, at, p| {
            over = at != NO_OFF && at >= upto;
            if over {
                return false;
            }
            self.piece(win, subs, at, p);
            win.row < stop
        });
        all || over
    }

    /// 第 `l` 行人说的话，里面的块收着；`pics` 是带不带图。
    #[cold]
    #[inline(never)]
    fn folded(&mut self, src: &mut Src, buf: &mut Vec<u8>, win: &mut Win, subs: &mut Vec<Mark>, l: u32, pics: bool) -> bool {
        let mut c = Box::<Chips>::default();
        if pics {
            names(src, l, buf, &mut c.names);
        }
        self.chips = Some(c);
        parts(src, l, buf, &mut #[cold] |k, name, p| self.fold(win, subs, k, name, p));
        self.fold(win, subs, usize::MAX - 1, "", "")
    }

    /// 这一行里写着名字的图也是块。
    #[cold]
    #[inline(never)]
    fn picture(&mut self) {
        let Some(c) = &mut self.chips else { return };
        let mut left = String::new();
        for name in c.names.split_terminator('\n') {
            // 同一句话里两张可以叫一样的名字：已经是块的跳过去。前面的记号不成对，就是在块里；挨着的两张，后一张不在。
            let mut at = 0;
            loop {
                let Some(n) = fmt::find(&self.line.as_bytes()[at..], name.as_bytes()) else {
                    fmt::put(&mut left, &[name, "\n"]);
                    break;
                };
                at += n;
                if self.line.bytes().take(at).filter(|&b| b == PIC as u8).count() % 2 == 0 {
                    self.line.insert(at + name.len(), PIC);
                    self.line.insert(at, PIC);
                    break;
                }
                at += name.len();
            }
        }
        c.names = left;
    }

    /// 原文到头了：最后一行排出去，末尾的空白退掉。
    fn end(&mut self, win: &mut Win) {
        self.rows(win, true);
        if self.look.trim == 1 && self.raw {
            self.solid = win.row;
        }
        win.rewind(self.solid);
    }
}

/// 标记是 `bits` 的一行是人这一边的，可不是照平常画的一句话：到点的、别处发来的、后台命令的回报、人自己运行的命令。
#[inline(always)]
fn other(bits: u8) -> bool {
    bits & (log::WOKE | log::PEER) != 0 || bits & log::SHELL == log::SHELL
}

/// 见 [`View::kept`]。
#[cold]
fn kept() -> u8 {
    (opt::FOLD.get() == 0) as u8 * EXPANDED
}

impl View {
    pub fn new(sid: SessionId) -> View {
        View {
            sid,
            sub: 0,
            items: Vec::new(),
            stats: Vec::new(),
            models: Vec::new(),
            seen: 0,
            rev: 0,
            billed: 0,
            seg: None,
            due: 0,
            kept: kept(),
            eyed: 0,
            stay: u32::MAX,
            turn_line: 0,
            top_line: 0,
            pending: 0,
            cut: false,
            acc: Acc::default(),
            live: Live::default(),
            run_no: 0,
            run: String::new(),
            run_at: 0,
            held: false,
            shut: Vec::new(),
            own: None,
            busy: false,
            folding: false,
            need_sync: true,
            reindex: false,
            cache: Vec::new(),
            top: None,
            tail: None,
            floor: 0,
            fresh: false,
            wrote: u32::MAX,
            width: 0,
            area: (0, 0),
            spin: Vec::new(),
            drawn: Vec::new(),
            sel: None,
            still: false,
            hand: false,
            over: None,
            mark: None,
            bar: None,
            pinned: (u32::MAX, Line::new()),
            spoken: u32::MAX,
            cold: false,
            seek: 0,
            found: 0,
            usage: Default::default(),
            usage0: Default::default(),
            cost: Default::default(),
            room: 0,
            buf: Vec::new(),
            near: Vec::new(),
            strip: None,
            jobs: Vec::new(),
        }
    }

    /// 空会话（还没说过话）。
    pub fn is_home(&self) -> bool {
        self.items.is_empty()
    }

    pub fn following(&self) -> bool {
        self.top.is_none() || self.still
    }

    /// 人要看最新的：回到底部，接着跟。
    #[inline(never)]
    pub fn bottom(&mut self) {
        self.follow();
        self.saw();
    }

    #[inline(never)]
    fn follow(&mut self) {
        (self.top, self.still, self.fresh, self.eyed) = (None, false, false, 0);
    }

    /// 最新的一条回答看到底了。
    #[inline(never)]
    fn saw(&mut self) {
        if let Some(it) = self.items.iter_mut().rfind(|it| it.kind == Kind::Reply) {
            it.flags |= SEEN;
        }
    }

    /// 不按着了：先前跟着最新的，接着跟。交回画面是不是停过。
    #[cold]
    pub fn let_go(&mut self) -> bool {
        let still = self.still;
        if still {
            self.follow();
        }
        still
    }

    /// 选中的不作数了。
    #[cold]
    pub fn drop_pick(&mut self) {
        self.sel = None;
        self.let_go();
    }

    /// 清屏：已有的内容都推到视口上面，以后的从视口顶上排起。
    pub fn clear(&mut self) {
        self.floor = self.seen;
        self.bottom();
    }

    /// 正在想（标题里的用时要跟着走）。
    pub fn thinking(&self) -> bool {
        self.live.on && self.live.t0 > 0 && self.live.t1 == 0
    }

    /// 一轮开头、AI 还什么都没有给出来（出错了等着重试的也算）。正在压缩的、步与步之间不算，那时只有进度文字在动；人自己的命令正在运行的也不算，它下面有「运行中」。
    fn waiting(&self) -> bool {
        let begun = || self.items.iter().rev().take_while(|it| it.line >= self.turn_line).any(|it| matches!(it.kind, Kind::Steps | Kind::Reply));
        self.busy && self.acc.on && !self.folding && !self.live.on && self.own.is_none() && !begun()
    }

    fn touch(&mut self, item: u32, stale: u8) {
        if let Some(l) = self.cache.iter_mut().find(|l| l.item == item) {
            l.stale = l.stale.max(stale);
        }
        if stale == 2 && self.sel.is_some() {
            self.unpick(item);
        }
        self.items[item as usize].h = UNK;
        self.fresh |= self.top.is_some();
    }

    /// 第 `item` 条的行挪了位置：选到它的不作数了。
    #[cold]
    fn unpick(&mut self, item: u32) {
        if self.ends().is_some_and(|(a, b)| (a >> 32..=b >> 32).contains(&(item as u64))) {
            self.drop_pick();
        }
    }

    pub fn picked(&self) -> bool {
        self.sel.is_some_and(|s| s.0 != s.1)
    }

    pub fn touch_seg(&mut self) {
        if let Some(i) = self.seg {
            self.touch(i, 1);
        }
    }

    fn model(&mut self, name: &str) -> u8 {
        let at = self.models.iter().position(|m| m == name).unwrap_or_else(|| {
            self.models.push(name.into());
            self.models.len() - 1
        });
        at.min(255) as u8
    }

    /// 记进整个会话的合计。
    fn pay(&mut self, u: &log::Usage) {
        self.usage.input += u.input;
        self.usage.output += u.output;
        self.usage.cache += u.cache_read;
        self.usage.breaks += u.broke as u32;
        self.cost.add(&u.cost);
    }

    /// 日志的第 `i` 行是子代理的报告：它用掉的写在 `spent` 里，一个模型一份，都记进会话的账。这一格在行尾，正文可以很长，先只读行尾；字里的引号都
    /// 转义了，找到的一定是那一格。没有这一格的（旧版写的，又告诉了模型一遍的）什么都不加。
    #[lean]
    fn reported(&mut self, src: &mut Src, i: u32) {
        let (mut buf, size) = (core::mem::take(&mut self.buf), (src.size)(i));
        let (n, key) = (size.min(TAIL_READ as u32), b",\"spent\":");
        buf.resize(CHUNK, 0);
        let n = src.read(i, size - n, &mut buf[..n as usize]);
        let all;
        let mut tail = &buf[..n];
        let mut at = fmt::find(tail, key);
        if at.is_none() && size as usize > n {
            all = whole(src, i, false);
            tail = &all;
            at = fmt::find(tail, key);
        }
        let spent = at.map_or(&[][..], #[cold] |at| &tail[at + key.len()..]);
        json::Raw(core::str::from_utf8(spent).unwrap_or_default()).each(&mut #[cold] |one| self.pay(&log::Near::of(one.0.as_bytes()).usage()));
        self.buf = buf;
    }

    /// 日志的第 `i` 行是一个回合的开头，从 `at` 起算用时。
    fn open_turn(&mut self, i: u32, at: u64) {
        self.acc = Acc { on: true, at, ..Acc::default() };
        self.usage0 = self.usage;
        self.cost.mark(false);
        self.turn_line = i;
    }

    /// 一次请求的用量记进这个回合的账。
    fn count(&mut self, model: &str, u: &log::Usage, ms: u64, first: u64) {
        self.acc.model = self.model(model);
        self.acc.input += u.input;
        self.acc.output += u.output;
        self.acc.cache += u.cache_read;
        // 首字到结束不到 100 毫秒、快得不像话、或者没有报用量的不算进速度。
        let gen_ms = ms.saturating_sub(first);
        if gen_ms >= 100 && u.output > 0 && u.output * 1000 / gen_ms <= 5000 {
            self.acc.gen_out += u.output;
            self.acc.gen_ms += gen_ms;
        }
        if u.input + u.output > 0 {
            self.usage.used = u.input + u.output;
        }
    }

    /// 索引里记一件事：日志的第 `line` 行有这样一块内容。正在收的那一行和读回来的行走同一条路。
    fn part(&mut self, line: u32, p: Part) {
        let extend = |v: &mut View| match v.seg {
            Some(i) => {
                let it = &mut v.items[i as usize];
                it.n = (line - it.line + 1) as u16;
                // 又多了一步，头上要不要概要重新看。
                it.flags &= !SINGLE;
                v.touch(i, 1);
                true
            }
            None => false,
        };
        let push = |v: &mut View, kind, n, flags| {
            let it = Item { line, n, h: UNK, kind, flags, open: 0 };
            if v.due > 0 { v.put(v.end(), it) } else { v.items.push(it) }
        };
        match p {
            Part::Text if self.cut && self.go_on(line) => {}
            Part::User | Part::Text | Part::End | Part::Compact | Part::Preset => {
                if let Some(i) = self.seg.take() {
                    self.leave(i, self.busy);
                }
                match p {
                    Part::User => push(self, Kind::User, 0, 0),
                    Part::Text => {
                        let after = core::mem::take(&mut self.cut);
                        push(self, Kind::Reply, 0, if after { AFTER_CUT } else { 0 })
                    }
                    Part::Compact => push(self, Kind::Compact, 0, 0),
                    Part::Preset => push(self, Kind::Preset, 0, 0),
                    _ => {
                        self.pending = 0;
                        push(self, Kind::Done, self.stats.len() as u16 - 1, 0)
                    }
                }
            }
            Part::Thought | Part::Calls(_) => {
                if !extend(self) {
                    self.seg = Some(self.end() as u32);
                    push(self, Kind::Steps, 1, matches!(p, Part::Calls(_)) as u8 * CALLS_ONLY | self.kept);
                }
                if let Part::Calls(n) = p {
                    self.pending += n;
                }
            }
            Part::Report => {
                extend(self);
            }
            Part::Tool => {
                if !extend(self) {
                    self.late();
                }
                self.pending = self.pending.saturating_sub(1);
            }
        }
        self.fresh |= self.top.is_some();
    }

    /// 第 `i` 条步骤段走完了。`out` 是到这时它的步骤都露着（撤到一轮中间，留着没收口的早就收着）：人往上翻着的、点开过里面一步的，可能
    /// 正在看，先不收成概要。
    fn leave(&mut self, i: u32, out: bool) {
        let it = &mut self.items[i as usize];
        let stay = (out && it.line >= self.turn_line || it.flags & STAY != 0) && (self.top.is_some() || it.open > 0);
        if stay {
            it.flags |= STAY;
            self.stay = self.stay.min(i);
        }
        self.touch(i, 2 - stay as u8);
    }

    /// 先不收的几段，画以前：跟着最新的（刚翻回底部的也是），没有点开着哪一步的当场收成概要。
    #[cold]
    fn shut(&mut self, src: &mut Src, h: u16) {
        self.settle(src);
        if !self.top.is_some_and(#[cold] |t| self.still || t < self.follow_start(src, h)) {
            self.follow();
            self.close(&#[cold] |_, open| open == 0);
        }
    }

    /// 画完以后：先不收的几段，一行都不在屏上了的，没有点开着哪一步的收成概要；点开着的由人自己收（照旧版），这时才在上面加
    /// 一行概要。屏上的字留在原处，所以不用再画。
    #[lean]
    fn left(&mut self, src: &mut Src) {
        let drawn = core::mem::take(&mut self.drawn);
        // 正文区被输入框挤得一行都不剩的，看不出来。
        if let Some(y) = drawn.iter().position(#[cold] |d| d.1 != UNK) {
            let (parked, fresh) = (self.top.is_some(), self.fresh);
            // 往上翻着的时候从里面开始拖选，一路拖到了下面：选中的还要它。只是点了一下的不算。
            let picked = self.ends().filter(#[cold] |e| parked && e.0 != e.1);
            let gone = #[cold] |i: u32, _: u16| !picked.is_some_and(#[cold] |(a, b)| (a >> 32..=b >> 32).contains(&(i as u64))) && drawn.iter().all(#[cold] |d| d.0 != i || d.1 == UNK);
            if self.close(&gone) && self.top.is_some() {
                // 照露着的头一行往上数原来那么多行。
                self.top = Some(self.above(src, (drawn[y].0, drawn[y].1 + (drawn[y].0 > 0) as u16), y));
            }
            self.fresh = fresh;
        }
        self.drawn = drawn;
    }

    /// 先不收的几段里，`gone`（第几条、点开的是第几步）说不用再留的，见 [`View::shut`]、[`View::left`]；交回有没有。
    #[lean]
    fn close(&mut self, gone: &dyn Fn(u32, u16) -> bool) -> bool {
        let mut any = false;
        for i in core::mem::replace(&mut self.stay, u32::MAX)..self.items.len() as u32 {
            let it = &mut self.items[i as usize];
            if it.flags & STAY == 0 {
                continue;
            }
            if gone(i, it.open) {
                it.flags = it.flags & !STAY | if it.open > 0 { EXPANDED } else { 0 };
                self.touch(i, 2);
                any = true;
            } else {
                self.stay = self.stay.min(i);
            }
        }
        any
    }

    /// 来了一个工具结果，它那一段已经被中间插的话收住了（见 [`result`]）：那一段重新排。
    #[cold]
    fn late(&mut self) {
        if let Some(i) = self.items.iter().rposition(|it| it.kind == Kind::Steps) {
            self.touch(i as u32, 2);
        }
    }

    /// 末一条回答断了，日志的第 `line` 行接着说：还是同一条，整条重排。
    #[cold]
    fn go_on(&mut self, line: u32) -> bool {
        let Some(i) = self.end().checked_sub(1) else { return false };
        // 画在 shell 里的，前一截写出去了，改不了。
        if self.items[i].kind != Kind::Reply || self.strip.as_ref().is_some_and(|s| i as u32 >= s.first) {
            return false;
        }
        self.cut = false;
        self.items[i].n = (line - self.items[i].line) as u16;
        self.touch(i as u32, 2);
        true
    }

    /// 接着说的开了口，头一次排：数一遍前面几截有多少字节。
    #[lean]
    fn join(&mut self, src: &mut Src, it: Item) {
        let (live, last) = (&mut self.live, end_of(&it));
        live.base = (it.line..last).map(|l| (src.size)(l)).sum();
        live.map.clear();
        pour(src, &mut self.buf, Spot::Parts(it.line, last - 1, false), 0, &mut #[cold] |_, _, p| {
            live.tail_at += p.len() as u32;
            true
        });
    }

    /// 第 `idx` 条回答从哪里起排：它接着的那一截断在代码块里、中间又隔着思考的，框从它的头一行重新画起。
    #[cold]
    fn carry(&mut self, src: &mut Src, idx: u32) -> Mark {
        let Some(p) = self.items[..idx as usize].iter().rposition(|it| it.kind == Kind::Reply) else { return Mark::default() };
        self.sofar(src, p as u32, end_of(&self.items[p])).0
    }

    /// 第 `p` 条回答只排到日志的第 `last` 行：停在什么样的框里，一共几行。
    #[lean]
    fn sofar(&mut self, src: &mut Src, p: u32, last: u32) -> (Mark, usize) {
        let it = self.items[p as usize];
        let from = if it.flags & AFTER_CUT != 0 { self.carry(src, p) } else { Mark::default() };
        let (mut rows, mut meta, mut marks, mut tab) = (Vec::new(), Vec::new(), Vec::new(), Table::default());
        let mut win = Win { rows: &mut rows, meta: &mut meta, at: 0, row: 0, lo: 0, hi: 0, keep: 0 };
        let mut md = Md::new(self.width, &mut win, &mut marks, &mut tab, from);
        lines(src, &mut self.buf, Text::At(Spot::Parts(it.line, last, false)), 0, &mut #[cold] |_, _, l| {
            md.line(l, NO_OFF);
            true
        });
        let mark = md.fence();
        md.finish();
        (mark, win.row)
    }

    /// 走完的步骤收不收换了：已经走完的也照新的来，点开着哪一步的不收。
    #[cold]
    fn refold(&mut self) {
        for it in self.items.iter_mut().filter(#[cold] |it| it.kind == Kind::Steps) {
            it.flags &= !SINGLE;
            if self.kept > 0 || it.open == 0 {
                it.flags = it.flags & !EXPANDED | self.kept;
            }
        }
    }

    /// 宽度或者配置变了：排好的行和行高都作废，视口从原来那一条的开头排起。最近排过的几步、思考的尾巴是照原来的宽度和
    /// 行数留的：那几步丢掉，正在收的思考向核心重读一遍。
    #[boot]
    fn relay(&mut self, src: &mut Src) {
        if core::mem::replace(&mut self.kept, kept()) != self.kept {
            self.refold();
        }
        self.near.clear();
        self.cache.clear();
        if self.sel.is_some() {
            self.drop_pick();
        }
        self.pinned.0 = u32::MAX;
        self.items.iter_mut().for_each(|it| it.h = UNK);
        // 点开着的留的是原文，和宽度无关。
        self.jobs.iter_mut().for_each(|j| j.fresh &= j.whole);
        self.own.iter_mut().for_each(|o| o.stale = true);
        if src.bang.is_some() {
            self.own(src);
        }
        if self.live.on && self.live.thought.len > 0 {
            let (mut t, width) = (Tail { summary: self.live.thought.summary, ..Tail::default() }, thought_w(self.width as usize));
            t.soak(src, &mut self.buf, Spot::Thinking, width);
            if t.len == self.live.thought.len {
                self.live.thought = t;
            }
        }
        // 停在视口顶上那一条的开头：上一帧的头一行被固定的那句话盖住了，照下面没盖住的认。这一帧以前又滚走了的不照它。
        // 太矮、不固定的（`lead` 是 0）就照头一行认，连它上面的空行一起。
        if let Some((t, _)) = self.top {
            let lead = self.lead();
            let i = self.drawn.get(lead as usize).map_or(t, |d| d.0);
            let i = if i.wrapping_sub(t) <= lead as u32 { i } else { t };
            self.park(src, (i, (i > 0 && lead > 0) as u16));
        }
    }

    /// 正在跑的第 `k` 条后台命令画在 `at`（第几条的第几行认得它）：标题后面接着写什么，左边画什么。它的输出在 `jobs` 里，排的时候借出去，排完放回来。
    #[lean]
    fn going(&mut self, src: &mut Src, k: usize, at: (u32, u16), open: bool, note: &mut String) -> u8 {
        let j = &mut self.jobs[k];
        (j.item, j.hit) = at;
        let over = j.over;
        if !over {
            note.push_str(words::sep());
            note.push_str(tx::JOB_RUNNING.get());
        }
        // 刚点开、刚合上。
        if j.whole != open {
            j.whole = open;
            self.job_text(src, k);
        }
        match self.strip.is_some() {
            // 接在提示符下面的，写出去就不再改：不转。结束了的和别的步骤一样，结果写在回报那一行。
            strip if strip || over => 0,
            _ => G_SPIN,
        }
    }

    /// 命令结束了（结果在日志第 `r` 行），它的输出的最后 `most` 行放进 `s`。以后不会再变，和 `s` 一起留着，不再读。你打断的没有记下输出。
    #[lean]
    fn ended(&mut self, src: &mut Src, r: u32, s: &mut Step, most: u32) {
        s.out = (r, String::new());
        let bits = (src.bits)(r).0;
        let said = match bits & log::JOB != 0 {
            _ if most == 0 || bits & log::CANCELLED != 0 => return,
            true => (src.job_out)(r, &mut self.buf).unwrap_or_default(),
            _ => output(src, r, &mut self.buf),
        };
        s.out.1 = cut(&said, most, (self.width as usize).saturating_sub(2));
        // 和 [`Step::rows`] 一样正好够大。
        s.out.1.shrink_to_fit();
    }

    /// 日志第 `l` 行的第 `part` 步：最近排过的几步里有就拿出来，没有才去读。用完经 [`View::keep`] 放回去。
    fn step(&mut self, src: &mut Src, l: u32, part: u16) -> Step {
        let cw = self.width as usize;
        match self.near.iter().position(|s| (s.line, s.part) == (l, part)) {
            Some(i) => self.near.remove(i),
            None if (src.kind)(l) == log::USER => read_report(src, l),
            None if part == 0 => read_thought(src, l, cw, false, &mut self.buf),
            None => read_call(src, l, part, cw, opt::PREVIEW_ROWS.get() as usize, &mut self.buf),
        }
    }

    /// 刚排过的一步留着；一共太重了就从最久没用的丢起。
    fn keep(&mut self, s: Step) {
        // 正好够放：短的步可以有一百多个，照倍数长的话空着的那一半比它们的字还大。
        self.near.reserve_exact(1);
        self.near.push(s);
        let mut all = 0;
        let from = self.near.iter().rposition(|s| {
            all += s.weight();
            all > NEAR_KEEP
        });
        self.near.drain(..from.map_or(0, |i| i + 1));
    }
}

impl Live {
    /// 和核心给写完的一行记的两样一样（见 [`Src::bits`]）：有没有思考、有没有字，几个调用。
    fn bits(&self) -> (u8, u16) {
        (log::THOUGHT * (self.t0 > 0) as u8 | log::INKED * self.texted as u8, self.calls)
    }

    /// 段里的一行是哪一种、带哪几位、几个调用（见 [`Src::bits`]）：正在收的那一行日志里还没有，照收到的说。让模型接着说的那一句
    /// 不是一步，当没有。
    fn facts(&self) -> impl Fn(&mut Src, u32) -> (u8, u8, u16) + Copy + use<> {
        let (at, (bits, n)) = (if self.on { self.line } else { u32::MAX }, self.bits());
        move |src, l| {
            if l == at {
                return (log::ASSISTANT, bits, n);
            }
            let (bits, n) = (src.bits)(l);
            match (src.kind)(l) {
                log::USER if bits & log::CUT != 0 => (log::OTHER, bits, n),
                kind => (kind, bits, n),
            }
        }
    }

    /// 正在收的（或者想完了、这一行还没有写进日志的）思考那一步。`len` 是原文到了多长。
    fn pondering(&self, len: u32, cw: usize) -> Step {
        let of = if self.thought.summary { Step::summary } else { Step::thought };
        of(&self.thought, self.line, if self.t1 == 0 { fmt::mono_ms() } else { self.t1 }.saturating_sub(self.t0), len, self.t1 == 0, cw)
    }

    /// 记下现在收到的字（两边各多少字节）对得上的一处，见 [`Live::map`]。
    fn note(&mut self, raw: u32) {
        let len = self.tail_at + self.tail.len() as u32;
        if self.on && raw > 0 && len >= self.map.last().map_or(0, |p| p.0) + win::GAP {
            self.map.push((len, self.base + raw));
        }
    }
}

impl View {
    /// 安静下来了：读日志用的那一块不留着，下一次读时再要。
    pub fn rest(&mut self) {
        self.buf = Vec::new();
    }

    fn begin_live(&mut self) {
        if !self.live.on {
            self.live = Live { on: true, line: self.seen, ..Live::default() };
            // 上一次没有写进日志的，收起过的那一段的行号现在是这一次的。
            self.shut.retain(#[cold] |&l| l < self.live.line);
        }
    }

    /// 正在收的思考是摘要（在它前面说一声）。
    #[cold]
    fn summary(&mut self) {
        self.begin_live();
        self.live.thought.summary = true;
    }

    /// 跑着的命令的输出现在画在屏上：预览着输出，或者它那一步点开着（哪一步在跑还没排到过的也算）。
    fn run_shown(&self) -> bool {
        let open = self.seg.map_or(0, |i| self.items[i as usize].open);
        opt::OUTPUT_ROWS.get() > 0 || self.own.is_some() || open != 0 && (self.run_no == 0 || self.run_no == open)
    }

    /// 核心发来的一条更新（只动自己的状态，读日志的事留给随后的 [`View::sync`]）。
    /// 交回两样：画面要不要重画；是不是「一件事」（新的一步、想完、工具结果、开始写回答），流光的词照它换。
    pub fn update(&mut self, u: &Update) -> (bool, bool) {
        // 跑着的命令新到的一段输出：屏上没有画它的输出就什么都不用做，这一帧也不用画。
        if matches!(*u, Update::ToolCallUpdate { status: ToolStatus::InProgress, title: None, delta: None, .. }) {
            if !self.run_shown() {
                return (false, false);
            }
            self.own.iter_mut().for_each(|o| o.stale = true);
            // 视口还停在点开时的地方，没有人翻过。
            self.top = if self.tail.take() == self.top { None } else { self.top };
            if self.held && self.top.is_some() {
                return (false, false);
            }
        }
        // 一条命令结束了：没有等到它的输出，就停在原处。人自己运行的，等着的下一条可能在再画以前就开始了：重排。
        if matches!(*u, Update::ToolCallUpdate { status: ToolStatus::Completed | ToolStatus::Failed, .. }) {
            self.tail = None;
            self.own.iter_mut().for_each(|o| o.stale = true);
        }
        if let Update::JobUpdate { job, over } = *u {
            // 结束了的，回报当场画在末尾（见 [`View::dues`]）。
            let told = over && self.strip.is_none();
            self.need_sync |= told;
            return (self.job_update(job, over) || told, false);
        }
        // 还在写的参数只看开头那么多（见 [`live_call`]），收满以后再来的，画出来不变。几个调用交错着来的，前面的几个照旧重画。
        if let Update::ToolCallUpdate { id, delta: Some(d), .. } = *u && fnv(id.as_bytes()) == self.live.last.0 {
            let had = self.live.last.1;
            self.live.last.1 += d.len();
            if had >= look_at(self.width as usize) {
                return (false, false);
            }
        }
        (true, self.apply(u))
    }

    /// 编号是 `no` 的后台命令有了新输出、或者结束了。交回要不要重画：那一步在屏上、画出来会变的才要。
    fn job_update(&mut self, no: u32, over: bool) -> bool {
        let Some(k) = self.jobs.iter().position(|j| j.no == no) else { return false };
        // 收着的段里看不出它：结束了就不用留着。
        if over && !self.steps_out(self.jobs[k].item) {
            self.jobs.swap_remove(k);
            return false;
        }
        let j = &mut self.jobs[k];
        // 已经记着、还没画的；输出不预览、也没点开的。
        if !over && (!j.fresh || !j.whole && opt::BACKGROUND_ROWS.get() == 0) {
            return false;
        }
        (j.fresh, j.over) = (false, over);
        if !j.read || self.top.is_none() {
            return self.on_screen(k);
        }
        if over {
            // 正在看着的输出不换，只去掉标题上的「后台运行中」。
            let i = j.item;
            self.touch(i, 2);
        }
        // 没有换成最新的：「跳转到底部」亮起来。
        !core::mem::replace(&mut self.fresh, true) || over
    }

    /// 第 `i` 条是正在走的那一段。
    fn running(&self, i: u32) -> bool {
        self.seg == Some(i) && self.busy
    }

    /// 第 `i` 条是一段一步一步排出来的步骤（没有收成概要那一行）。
    #[cold]
    fn steps_out(&self, i: u32) -> bool {
        self.items.get(i as usize).is_some_and(|it| it.kind == Kind::Steps && (it.flags & (EXPANDED | STAY) != 0 || self.running(i)))
    }

    /// 第 `k` 条后台命令的那一步画在上一帧里。
    #[cold]
    fn on_screen(&self, k: usize) -> bool {
        self.drawn.iter().any(|d| (d.0, d.2) == (self.jobs[k].item, self.jobs[k].hit))
    }

    /// 人往上翻着，第 `k` 条后台命令点开着，它的末一行字还在视口下面：看的是输出的中间。末一行字露出来了、滚出去了、回到底部了，
    /// 才换成最新的，不然看着的字会往前跑。
    #[lean]
    fn reading(&mut self, src: &mut Src, k: usize) -> bool {
        let (j, Some(&(i, y, hit))) = (&self.jobs[k], self.drawn.last()) else { return false };
        if !j.whole || (i, hit) != (j.item, j.hit) {
            return false;
        }
        // 末一行字下面还有一行空的：视口往下两行还是它，字才没有露完（跟着最新的时候总是露完的）。排好了的都留着。
        let from = self.cache.iter().find(#[cold] |l| l.item == i).map_or(0, |l| l.at);
        let at = self.lay(src, i, (from, y.saturating_add(3) - from));
        self.row_at(at, y as usize + 2).is_some_and(|r| r.1.hit == hit)
    }

    /// 第 `k` 条后台命令的那一步照现在的重排。它的标题在视口顶上以外的（固定的那句话盖住的也算），视口跟着挪，它下面的内容留在原处。
    fn renew(&mut self, src: &mut Src, k: usize) {
        let (idx, no) = (self.jobs[k].item, self.jobs[k].hit - 1);
        if self.jobs[k].over {
            self.jobs.swap_remove(k);
        } else {
            self.job_text(src, k);
        }
        let h = self.items[idx as usize].h as usize;
        (self.seek, self.found) = (no, 0);
        if self.redo(src, idx, [no, 0, 0]) {
            let (total, title, lead) = (self.items[idx as usize].h as usize, self.found as usize + (idx > 0) as usize, self.lead() as usize);
            if total != h && self.sel.is_some() {
                self.unpick(idx);
            }
            if let Some((_, off)) = self.top.filter(|t| t.0 == idx && t.1 as usize + lead > title) {
                // 离末尾还是那么多行：矮下去的比标题以下露着的还多时，上面多露出几行。
                self.top = Some(self.above(src, (idx, total as u16), h.saturating_sub(off as usize)));
            }
        } else {
            self.touch(idx, 2);
        }
        self.seek = 0;
    }

    /// 第 `k` 条后台命令要画的字照现在的输出重读：点开着的是最后一截，不然是预览的几行。
    #[lean]
    fn job_text(&mut self, src: &mut Src, k: usize) {
        let (width, j) = ((self.width as usize).saturating_sub(2), &mut self.jobs[k]);
        let read = j.whole || opt::BACKGROUND_ROWS.get() > 0;
        let said = read.then(|| (src.job_out)(j.line, &mut self.buf)).flatten().unwrap_or_default();
        j.text = if j.whole { said } else { cut(&said, opt::BACKGROUND_ROWS.get(), width) };
        j.fresh = !j.over;
    }

    fn apply(&mut self, u: &Update) -> bool {
        let now = fmt::mono_ms();
        match *u {
            Update::UserMessageChunk { .. } => self.need_sync = true,
            Update::Summary => self.summary(),
            Update::AgentThoughtChunk { text } => {
                // 字开始以后才到的思考日志里不记，这里也不要。头一次来的可以没有字：刚开始想，想完了才给字的模型要过很久才有。
                if self.live.texted || text.is_empty() && self.live.t0 > 0 {
                    return false;
                }
                self.begin_live();
                let first = self.live.t0 == 0;
                if first {
                    // 先发了调用才想（开了口的上面就回去了）：日志里思考记在调用前面，这一段的头一行不再只有调用；
                    // 从头一个调用起就算想完了。
                    self.live.t0 = if self.live.t1 == 0 { now } else { self.live.t1 };
                    if let Some(it) = self.seg.map(|i| &mut self.items[i as usize]).filter(|it| it.line == self.live.line) {
                        it.flags &= !CALLS_ONLY;
                    }
                    self.part(self.live.line, Part::Thought);
                }
                self.live.thought.feed(text, thought_w(self.width as usize));
                self.touch_seg();
                return first;
            }
            Update::AgentMessageChunk { text } => {
                self.begin_live();
                let line = self.live.line;
                let at = self.items.iter().rposition(|it| it.kind == Kind::Reply && end_of(it) == line);
                // 手里那一截这里只管往下攒：丢到哪由排的时候定（最后一个作数的记号，见 [`View::reply`]）。
                // 排不了的时候（还没画过，不知道多宽：切回这个会话时核心在重放、窗口一开始就太小；或者还没有不是空白的字）
                // 攒够了就丢：头一次排的时候向核心读，缺的那一截那时补回来。
                if (self.width == 0 || at.is_none()) && self.live.tail.len() > UNLAID {
                    self.live.tail_at += self.live.tail.len() as u32;
                    self.live.tail.clear();
                }
                self.live.tail.push_str(text);
                if !self.live.texted && has_text(text) {
                    self.live.texted = true;
                    self.wrote = line;
                    if self.live.t1 == 0 {
                        self.live.t1 = now;
                    }
                    // 先发了调用才开口：日志里字记在调用前面，这里也挪到前面。
                    let n = self.live.calls;
                    if let Some(i) = self.seg.filter(|_| n > 0 && self.live.t0 == 0) {
                        // 这一行归到段里的只有调用：段回到没有它的时候。
                        self.items[i as usize].n = self.live.was;
                        if self.live.was == 0 {
                            self.seg = None;
                            self.pull_out(i as usize);
                        }
                    }
                    self.part(line, Part::Text);
                    if n > 0 {
                        self.pending -= n;
                        self.part(line, Part::Calls(n));
                    }
                    return true;
                }
                if let Some(i) = at {
                    self.touch(i as u32, 1);
                }
            }
            Update::ToolCall { id, raw_input, .. } => {
                self.begin_live();
                self.live.last = (fnv(id.as_bytes()), raw_input.len());
                if self.live.t1 == 0 {
                    self.live.t1 = now;
                }
                if self.live.calls == 0 {
                    self.live.was = self.seg.map_or(0, |i| self.items[i as usize].n);
                }
                self.live.calls += 1;
                self.part(self.live.line, Part::Calls(1));
                return true;
            }
            Update::ToolCallUpdate { status, title, delta, .. } => {
                self.touch_seg();
                if delta.is_none() && title.is_some() {
                    // 一个调用开始跑了。
                    self.run_no = 0;
                    self.need_sync = true;
                } else if delta.is_none() && status != ToolStatus::InProgress {
                    self.need_sync = true;
                    return true;
                }
            }
            // 一个字都没有收到的，日志里那一行读到时才记。
            Update::TurnMeta { model, ms, ref usage, first_ms } if self.live.on => {
                self.count(model, usage, ms, first_ms);
                self.pay(usage);
            }
            Update::TurnEnd { stop, error } => {
                self.need_sync = true;
                // 断了的、被打断的回合，日志里留下的和一路收到的不一定一样：这个回合照日志重建。
                self.reindex = error.is_some() || stop == StopReason::Cancelled;
            }
            Update::Retry { .. } => {
                // 断了的那一次里没收全的调用、还没有字的思考日志里没有，这里也不留。
                (self.need_sync, self.reindex) = (true, self.live.calls > 0 || self.live.thought.len == 0 && self.live.t0 > 0);
            }
            // 用了多少在 `TurnMeta` 里已经数过了，窗口多大画的时候问核心。
            Update::TurnMeta { .. } | Update::UsageUpdate { .. } | Update::Compacted { .. } | Update::JobUpdate { .. } | Update::Unseen { .. } => {}
        }
        false
    }

    /// 核心那边有了新东西以后对一次账：日志里新写下的行记进索引；正在收的回答新到的字攒过了 [`UNLAID`] 还没有人排
    ///（不画帧的时候：配置器开着、窗口太小）就排它一次，和画帧时数它的行高是同一趟，手里那一截收到最后一个
    /// 记号（见 [`View::reply`]）。
    pub fn sync(&mut self, src: &mut Src) {
        self.index(src);
        let len = self.live.tail_at as usize + self.live.tail.len();
        if self.width > 0 && len.saturating_sub(self.live.laid as usize) > UNLAID {
            let line = self.live.line;
            if let Some(i) = self.items.iter().rposition(|it| it.kind == Kind::Reply && end_of(it) == line) {
                self.extent(src, i as u32);
            }
        }
    }

    /// 从 [`View::turn_line`] 那一行（一个回合的开头）起，记过的都不作数，接下来照日志重建；会话的用量退回到那时的。
    fn forget(&mut self) {
        let from = self.turn_line;
        self.items.truncate(self.items.partition_point(|it| it.line < from));
        self.due = 0;
        self.stats.truncate(self.items.iter().filter(|it| it.kind == Kind::Done).count());
        self.jobs.retain(|j| j.line < from);
        self.cache.retain(|l| (l.item as usize) < self.items.len());
        self.near.clear();
        self.drawn.clear();
        if self.sel.is_some() {
            self.drop_pick();
        }
        self.pinned.0 = u32::MAX;
        self.free();
        (self.seen, self.seg, self.pending) = (from, None, 0);
        (self.acc, self.live) = Default::default();
        self.usage = self.usage0;
        self.cost.mark(true);
    }

    /// 从日志 `log` 里它自己的头一句记起，前面的是别的会话的。日志还没有读完的时候，读到哪算到哪。
    #[cold]
    #[inline(never)]
    fn starts(&mut self, log: &log::Log) {
        let top = log.top() as u32;
        if self.top_line != top {
            (self.top_line, self.seen, self.billed, self.turn_line) = (top, top.max(self.seen), top.max(self.billed), top.max(self.turn_line));
        }
    }

    /// 这个回合照日志重建。人点开的、展开的、先不收的都照旧：在看的东西不能自己没了。
    #[lean]
    fn again(&mut self, src: &mut Src) {
        // 点开着的命令和回合一起停下的，换成它完整的输出。
        if let Some(l) = (self.seen..src.len).find(#[cold] |&l| !self.run.is_empty() && (src.kind)(l) == log::TOOL) {
            self.land(src, l);
        }
        if let Some(i) = self.seg {
            self.leave(i, self.busy);
        }
        let (turn, end) = (self.turn_line, self.end() as u32);
        let mut was = self.items.split_off(self.items.partition_point(#[cold] |it| it.line < turn));
        // 还没有写进日志的几条回报原样放回末尾：写进去了的，重建的时候照样换成日志里的（见 [`View::arrive`]）。
        let mut late = was.split_off(was.len() - self.due as usize);
        // 重建的时候当作没有人在看：早就收起来的不再放出来。
        let (jobs, top) = (core::mem::take(&mut self.jobs), self.top.take().filter(|_| !self.still));
        self.forget();
        self.due = late.len() as u16;
        self.items.append(&mut late);
        self.need_sync = true;
        // 视口的头一行是其中一条的，跟着它走。
        let held = top.and_then(#[cold] |t| Some((self.end() as u32 + t.0.checked_sub(end)?, t.1)));
        self.top = held;
        self.index(src);
        // 停着看的那一条这时写进了日志的，视口顶已经放好。
        self.top = self.top.or(top);
        self.fresh |= top.is_some();
        for o in was {
            // 一次请求里想了、说了、调了的，想的和调的是同一行起的两段。
            let same = #[cold] |it: &Item| (it.line, it.kind, it.flags & CALLS_ONLY) == (o.line, o.kind, o.flags & CALLS_ONLY);
            let Some(i) = self.items.iter().rposition(same) else { continue };
            let keep = if self.running(i as u32) { EXPANDED } else { EXPANDED | STAY };
            let it = &mut self.items[i];
            (it.open, it.flags) = (it.open.max(o.open), it.flags & !keep | o.flags & keep);
            if it.flags & STAY != 0 {
                self.stay = self.stay.min(i as u32);
            }
        }
        for o in jobs {
            match self.jobs.iter_mut().find(#[cold] |j| j.line == o.line) {
                Some(j) => *j = Job { item: j.item, ..o },
                None if o.line < turn => self.jobs.push(o),
                None => {}
            }
        }
    }

    /// 清过屏，撤掉的是清屏以前的，或者就是清屏以后头一行的清空、压缩，后面又没有别的：清屏的界线不留了，不然撤回以后剩一屏空白。清屏以后才说的
    /// 撤掉了，仍是清屏那时的样子。
    #[lean]
    fn bared(&self, src: &mut Src) -> bool {
        let (at, floor) = (src.kept, self.floor);
        let own = || self.items.iter().any(#[cold] |it| it.line == floor && it.kind == Kind::Compact);
        at > 0 && (at < floor || at == floor && own()) && (at..src.len).all(#[cold] |i| (src.kind)(i) == log::OTHER)
    }

    /// 核心的索引里从第 `src.kept` 行起变了样，从那一轮起重建：撤回的时候是撤掉的那一轮，前面的不用再读；照改过的文件重建了的，从头来。
    #[lean]
    fn rewind(&mut self, src: &mut Src) {
        let mut from = src.kept.max(self.top_line);
        while from > self.top_line && (src.kind)(from - 1) != log::END {
            from -= 1;
        }
        let (mut usage, mut i) = (super::footer::Usage { used: 0, ..self.usage }, from);
        self.billed = self.billed.max(self.seen);
        if from == self.top_line {
            (usage, self.billed, self.cost) = (Default::default(), from, Default::default());
        }
        // 占了多少上下文，照留着的最后一条回答。
        while i > self.top_line && usage.used == 0 {
            i -= 1;
            if matches!((src.kind)(i), log::ASSISTANT | log::COMPACT) {
                let b = bill_of(src, i, &mut self.buf);
                // 压缩那一行里的用量是写摘要用掉的。
                usage.used = if (src.kind)(i) == log::COMPACT { b.now } else { b.usage.input + b.usage.output };
                // 清空过、压缩过的，再往前的都不在上下文里了。
                if (src.kind)(i) == log::COMPACT {
                    break;
                }
            }
        }
        // 撤掉的那一轮不在了，它的开头也换掉：没有压成的 `/compact` 会再从这里重建一次。
        (self.turn_line, self.usage0) = (from, usage);
        self.cost.mark(false);
        // 清屏的界线留着（清掉的不回来），日志被截短了就跟着收：以后写下的行不能落在界线以前。
        self.floor = if self.floor > 0 && self.bared(src) { 0 } else { self.floor.min(src.len) };
        self.forget();
        self.shut.retain(#[cold] |&l| l < from);
        (self.need_sync, self.reindex, self.wrote) = (true, false, u32::MAX);
        self.follow();
    }

    /// 把日志里新写下的行记进索引。
    fn index(&mut self, src: &mut Src) {
        if self.rev != src.rev {
            if src.kept < self.seen {
                self.rewind(src);
            }
            self.rev = src.rev;
        }
        let was_busy = core::mem::replace(&mut self.busy, src.busy);
        if let Some(i) = self.seg.filter(|_| was_busy != self.busy) {
            // 段在不在进行中变了：只有还没收口的那一段的样子跟着变。
            self.leave(i, was_busy);
        }
        if !core::mem::take(&mut self.need_sync) && self.seen == src.len {
            return;
        }
        if core::mem::take(&mut self.reindex) {
            // 平常的打断走不到少用的那一段。配置写了不收的，照日志重建的段一来就是展开的，人收起了的要照旧收着。
            if self.kept > 0 || self.top.is_some() || self.items.iter().rev().take_while(|it| it.line >= self.turn_line).any(|it| it.open > 0 || it.flags & EXPANDED != 0) || !self.shut.is_empty() {
                return self.again(src);
            }
            self.forget();
        }
        for i in self.seen..src.len {
            let kind = (src.kind)(i);
            let landed = self.live.on && self.live.line == i;
            if landed {
                // 掐断了的回答，日志里留下的比一路收到的少（没收全的调用不留，只有调用的整条都不留，这一行是后面的话）：
                // 这个回合照日志重建。
                let (bits, n) = (src.bits)(i);
                if kind != log::ASSISTANT || (bits & (log::THOUGHT | log::INKED), n) != self.live.bits() {
                    (self.reindex, self.need_sync) = (true, true);
                    return self.index(src);
                }
            }
            // 工具结果、已经一路收下来的那一行不用读；别的行读行尾。
            let f = if !landed && (matches!(kind, log::USER | log::ASSISTANT | log::END | log::COMPACT) || kind == log::OTHER && i >= self.billed) { bill_of(src, i, &mut self.buf) } else { Bill::default() };
            // 撤掉的回答、写摘要花掉的照样算在会话的账里。
            if i >= self.billed {
                self.pay(&f.usage);
            }
            match kind {
                // 回合中间来的回报是这一段里的一步。
                log::USER if self.seg.is_some() && (src.bits)(i).0 & log::JOB != 0 => self.arrive(src, i),
                log::USER => {
                    if !self.acc.on {
                        let at = if (src.bits)(i).0 & log::SHELL == log::SHELL { bang::began(src, i, f.at, &mut self.buf) } else { f.at };
                        self.open_turn(i, at);
                    }
                    // 告诉模型接着说的那一句不画：断开的前后两截接着排。
                    let cut = (src.bits)(i).0 & log::CUT != 0;
                    self.cut = cut && self.goes_on(src, i);
                    if !cut {
                        if (src.bits)(i).0 & log::JOB != 0 { self.arrive(src, i) } else { self.part(i, Part::User) }
                    }
                }
                log::ASSISTANT if landed => {
                    // 正在收的那一行写进日志了：它的几块早就在索引里，行高也不变。步骤段的尾巴从日志重排；
                    // 回答的记号记的是手里那一份里的位置，照日志重记一遍。
                    self.live = Live::default();
                    for l in &mut self.cache {
                        let it = self.items[l.item as usize];
                        match it.kind {
                            Kind::Reply if end_of(&it) == i => l.stale = 2,
                            Kind::Steps if it.line <= i && i <= it.line + it.n as u32 => l.stale = l.stale.max(1),
                            _ => {}
                        }
                    }
                }
                log::ASSISTANT => {
                    // 没有人的话就开口的：旧版接着做上次没有做完的，日志里没有 `resume` 那一行。
                    if !self.acc.on && self.acc.at == 0 {
                        self.acc = Acc { on: true, at: f.at.saturating_sub(f.ms), ..Acc::default() };
                    }
                    let (bits, calls) = (src.bits)(i);
                    if bits & log::THOUGHT != 0 {
                        self.part(i, Part::Thought);
                    }
                    if bits & log::INKED != 0 {
                        self.part(i, Part::Text);
                    }
                    if calls > 0 {
                        self.part(i, Part::Calls(calls));
                    }
                    self.count(&f.model, &f.usage, f.ms, f.first);
                }
                log::TOOL => {
                    self.cut = false;
                    let no = if (src.bits)(i).0 & log::JOB != 0 { (src.job)(i) } else { None };
                    // 点开着的时候挪到后台：接着画手里那一截。
                    let text = if no.is_some() { self.free() } else { String::new() };
                    if !self.run.is_empty() {
                        self.land(src, i);
                    }
                    self.part(i, Part::Tool);
                    if let (Some(item), Some(no)) = (self.seg, no) {
                        let open = !text.is_empty();
                        self.jobs.push(Job { no, line: i, item, hit: NEVER, fresh: false, over: false, whole: open, read: open, text });
                    }
                }
                log::END => {
                    let at = f.at;
                    let local = (at / 1000) as i64 + fmt::utc_offset((at / 1000) as i64).unwrap_or(0);
                    let a = core::mem::take(&mut self.acc);
                    self.stats.push(Stat {
                        ms: at.saturating_sub(a.at).min(u32::MAX as u64) as u32,
                        tokens: (a.input + a.output).min(u32::MAX as u64) as u32,
                        input: a.input.min(u32::MAX as u64) as u32,
                        cache: a.cache.min(u32::MAX as u64) as u32,
                        rate: if a.gen_ms == 0 { 0 } else { (a.gen_out * 1000 / a.gen_ms).min(u16::MAX as u64) as u16 },
                        minute: (local.rem_euclid(86400) / 60) as u16,
                        model: a.model,
                    });
                    self.part(i, Part::End);
                }
                log::COMPACT => {
                    self.usage.used = f.now;
                    self.part(i, Part::Compact);
                }
                // 撤到一轮中间的，下一句的用时从它自己算起。
                log::OTHER => {
                    // 记在一轮的中间的，这一轮接着算：派出了子代理的、一张图写成的文字、添了工具的也是。
                    let (flags, n) = (src.bits)(i);
                    self.acc.on &= matches!(n, log::EARLY | log::DESCRIBED | log::NOTE) || flags == log::AGENT;
                    // 换了预设、说给人听的：撤回也不撤掉它，所以撤掉的几行里的照样写。
                    if matches!(n, log::PRESET | log::NOTE) {
                        self.part(i, Part::Preset);
                    }
                    // 上次退出时没有做完的，从这里接着做，没有人的话。
                    if n == log::RESUME {
                        let at = at_of_line(src, i, &mut self.buf);
                        self.open_turn(i, at);
                    }
                }
                _ => {}
            }
            // 它可以是一轮的头一行，所以等这一轮开了再记：重建时退回到这一轮以前。撤掉的只换了种类，这几位还在。
            if i >= self.billed && matches!(kind, log::USER | log::OTHER) && (src.bits)(i).0 & REPORT == REPORT {
                self.reported(src, i);
            }
        }
        self.seen = src.len;
        if (src.owes || self.due > 0) && self.strip.is_none() {
            self.dues(src);
        }
    }

    /// 日志第 `l` 行叫模型从断开的地方接着说。写到了上限、里面有调用的（`prompt::OUTPUT_LIMIT`）叫的是拆小了重来，随后的话另起一段；
    /// 说上一条是空的（`prompt::REPLY_EMPTY`），前面断过的才算。
    #[lean]
    fn goes_on(&mut self, src: &mut Src, l: u32) -> bool {
        let mut said = String::new();
        field(src, l, &mut self.buf, "text", &mut said);
        !said.starts_with("<output-limit>") && (self.cut || !said.starts_with("<reply-empty>"))
    }

    /// 点开着的命令正在跑，核心给了输出的最后一截 `out`：交回要画的那一截。人往上翻着、新的一截去掉了画着的开头的，照旧画原来的，
    /// 回到底部再换；这中间又来的恰好和画着的一样开头，也不换：来的时候没有为它重排。
    #[lean]
    fn hold(&mut self, out: &mut String) {
        self.held = self.top.is_some() && (self.held || !out.starts_with(&*self.run));
        if self.held {
            out.clone_from(&self.run);
        } else {
            self.run.clone_from(out);
        }
    }

    /// 画着的那一截不留了，交回它。
    fn free(&mut self) -> String {
        self.held = false;
        core::mem::take(&mut self.run)
    }

    /// 点开着的命令结束了，日志第 `l` 行里是它完整的输出：画着的那一截从开头以后的某一行起，人往上翻着的，视口往后挪这么多行，
    /// 屏上的字留在原处。它在中间省略了的那一段里的，挪到省略的地方。
    #[lean]
    fn land(&mut self, src: &mut Src, l: u32) {
        let (run, Some(i)) = (self.free(), self.seg) else { return };
        // 内容整个换掉了，选中的不作数。
        self.unpick(i);
        let Some((t, off)) = self.top else { return };
        // 这一条从视口顶上再往下几行起。输出露着不到半屏的，看的是它上面的：不挪。
        let mut down = 0;
        for k in t..i {
            down += self.extent(src, k) as usize;
        }
        if t > i || down + self.run_at as usize + 1 >= off as usize + self.area.1 as usize / 2 {
            return;
        }
        let mut all = String::new();
        field(src, l, &mut self.buf, "output", &mut all);
        // 写进日志的那一份，`\r\n` 换成了 `\n`。
        let run = fmt::unix(&run);
        let find = |s: &str| fmt::find(all.as_bytes(), s.as_bytes());
        let Some(at) = find(run.trim_end_matches('\r')).or_else(|| find("\n[... ").map(|n| n + 1)) else { return };
        all.truncate(at);
        all.push('.');
        let (mut rows, mut meta, mut subs, mut tab) = (Vec::new(), Vec::new(), Vec::new(), Table::default());
        let mut st = self.out(Win { rows: &mut rows, meta: &mut meta, at: 0, row: 0, lo: 0, hi: 0, keep: 0 }, &mut subs, &mut tab, 0, (0, 0));
        let look = shaded(&st, Role::Text);
        self.flow(src, &mut st, Text::Mem(&all), 0, look);
        let n = (st.win.row - 1 + off as usize).min(UNK as usize - 1) as u16;
        self.top = Some(self.above(src, (i, n), down));
    }

    /// 一段不带格式的字（点开的一步里的一段、用户的话）接着 `st` 现在的行号往下排，只排要的那一截。
    /// 日志里的一段头一次排到底的时候记下它一共几行和沿路的记号（记在 `st.subs`，`part` 是这一条里的第几段）；
    /// 以后从要的那一截前面最近的记号排起，排够了就跳到末尾：读的原文不超过记号的间距、要的那一截和一行。
    /// 正在收的思考没有「一共几行」：排够了以后跳到最后一个记号，接着数到头。最后这一截平常就在手里的尾巴里，不读盘；
    /// 它长到尾巴里放不下时读一次，沿路记下新的记号。
    fn flow(&mut self, src: &mut Src, st: &mut Out, text: Text, part: u8, look: Look) {
        let row0 = st.win.row;
        let end = st.subs.iter().find(|m| m.kind == part | END).map(|m| row0 + m.rows as usize);
        // 要的那几行都在手里了，或者都在这一段上面：只要数到头。
        let none = st.win.lo.max(row0) >= st.win.hi;
        if let Some(e) = end.filter(|&e| none || e <= st.win.lo) {
            return st.win.jump(e);
        }
        let (mut line, mut wrap) = (core::mem::take(&mut st.tmp), core::mem::take(&mut st.wrap));
        let (win, subs) = (&mut st.win, &mut *st.subs);
        // 只要最后几行的时候，这一段里离末尾（还不知道的话，离最后一个记号）更远的行用不到。
        let ahead = subs.iter().rfind(|m| m.kind == part).copied().unwrap_or_default();
        // 要的那一截从这一段的上面开始的，从这一段的头一个记号排起（它在命令的开头：不用先读过这一行日志里前面的思考）。
        let need = if none { usize::MAX } else { win.lo.max(row0) }.max(end.unwrap_or(row0 + ahead.rows as usize).saturating_sub(win.keep) * (win.keep > 0) as usize);
        let mut from = subs.iter().rfind(|m| m.kind == part && row0 + m.rows as usize <= need).copied().unwrap_or_default();
        loop {
            win.jump(row0 + from.rows as usize);
            line.clear();
            let ahead = subs.iter().rfind(|m| m.kind == part).copied().unwrap_or_default();
            let n = subs.len();
            let mut fl = Flow {
                part,
                row0,
                skip: (from.aux & !(1 << 31)) as usize,
                mid: from.aux >> 31 != 0,
                started: from.off > 0,
                solid: win.row,
                line0: (win.row, win.row, n),
                // 从前面的记号起的，到最后一个就停：它以前的都记过了，不重复记；它以后的留给下一趟，记的才和 [`Live::open`] 对得上。
                noting: end.is_none() && from.off == ahead.off,
                // 头一个能记的地方就记：从它排起不用先读过这一行日志里前面的东西。
                since: if from.off > 0 { 0 } else { win::GAP as usize },
                ..Flow::new(look, &mut line, &mut wrap)
            };
            // 还不知道一共几行的，排到最后一个记号为止，再从它起数到头。
            let top = row0 + ahead.rows as usize;
            let stop = if end.is_some() { win.hi } else if from.rows < ahead.rows { win.hi.min(top) } else { usize::MAX };
            let mem = match text {
                // 正在收的回答不走这里（它照 Markdown 排）。
                Text::Mem(s) | Text::Live(s, ..) => Some(s),
                Text::At(Spot::Thinking) => self.live.after(from.off),
                _ => None,
            };
            let done = match (mem, text) {
                (Some(s), _) => fl.all(win, subs, s),
                (_, Text::Folded(l, pics)) => fl.folded(src, &mut self.buf, win, subs, l, pics),
                (_, Text::Upto(spot, upto)) => fl.upto(src, &mut self.buf, win, subs, (spot, from.off, upto), stop),
                (_, Text::Mem(_) | Text::Live(..)) => true,
                (_, Text::At(spot)) => pour(src, &mut self.buf, spot, from.off, &mut #[inline(never)] |_, at, p| {
                    fl.piece(win, subs, at, p);
                    win.row < stop
                }),
            };
            if done {
                fl.end(win);
                if let Text::At(Spot::Thinking) = text {
                    st.solid = Some(row0 + self.live.mark(from.off, n, (fl.got, fl.noted), subs));
                }
                if let (Text::At(Spot::Field(..) | Spot::Command(..)) | Text::Upto(..), None) = (text, end) {
                    subs.push(Mark { rows: (win.row - row0).min(UNK as usize - 1) as u16, kind: part | END, ..Mark::default() });
                }
                break;
            }
            match end {
                Some(e) => break win.jump(e),
                None => from = ahead,
            }
        }
        (st.tmp, st.wrap) = (line, wrap);
    }

    /// 点开的一步：空行、几段全文、空行，铺底色。字是 `role` 的颜色：思考的、出错的那一步的（同它的标题，照旧版），别的是正文的。
    /// 交回末一段从第几行起。
    fn opened(&mut self, src: &mut Src, st: &mut Out, parts: &[Text], role: Role) -> usize {
        let (look, mut at) = (shaded(st, role), 0);
        for (i, p) in parts.iter().enumerate() {
            st.push(if i == 0 { Line::pad() } else { Line::new() }, st.no + 1, true);
            at = st.win.row;
            self.flow(src, st, *p, i as u8, look);
            // 空的一段也占一行；最后一段空着就不占。
            if st.win.row == at && i + 1 < parts.len() {
                st.push(row(&[("  ", look.sty)]), st.no + 1, true);
            }
        }
        st.push(Line::pad(), st.no + 1, true);
        at
    }

    /// 回答的一趟：从记号 `from` 起照原文一行一行排。写进日志的从那一行分块读；正在收的见 [`Live::tail`]。
    fn reply(&mut self, src: &mut Src, it: Item, st: &mut Out, marks: &mut Vec<Mark>, from: Mark, stop: bool) {
        let live = self.live.on && self.live.line == end_of(&it);
        let at = if it.n > 0 { Spot::Parts(it.line, end_of(&it), live) } else if live { Spot::Saying } else { Spot::Field(it.line, "text") };
        if live && it.n > 0 && self.live.base == 0 {
            self.join(src, it);
        }
        let (tail, map) = (core::mem::take(&mut self.live.tail), core::cell::RefCell::new(core::mem::take(&mut self.live.map)));
        let past = core::cell::RefCell::default();
        let text = match &self.strip {
            _ if live => Text::Live(&tail, self.live.tail_at, &map, at),
            // 起点是收的时候记的，照解了转义以后数：写进了日志也照样数。
            Some(_) => Text::Live("", u32::MAX, &past, at),
            None => Text::At(at),
        };
        // 只补一截的时候不记记号：都已经记过了，停在半路的话后面的也不作数。
        let mut unused = Vec::new();
        let mut md = Md::new(self.width, &mut st.win, if stop { &mut unused } else { &mut *marks }, st.tab, from);
        (md.hand, md.whole) = (self.hand, self.strip.is_some());
        if from.off == 0 && from.kind != 0 {
            md.frame();
        }
        let mut side = Vec::new();
        look(&mut md, src, &mut side, text);
        // 开头的空行不要；末尾的空行先扣着，后面再来了字才算数（和整段去掉首尾的换行再排一样）。
        // `blank` 是扣着几个空行，`None` 是还在开头；`last` 是最后一个不空的行从哪起。
        let (mut blank, mut last, mut table) = ((from.off > 0).then_some(0), 0, None);
        let done = lines(src, &mut self.buf, text, from.off, &mut #[inline(never)] |src, off, l| {
            if l.is_empty() {
                blank = blank.map(|n| n + 1);
                return true;
            }
            for _ in 0..blank.replace(0).unwrap_or(0) {
                md.line("", NO_OFF);
            }
            (last, table) = (off, md.loose());
            md.line(l, off);
            look(&mut md, src, &mut side, text);
            !(stop && md.win.row >= md.win.hi)
        });
        if done {
            // 正在收的：最后一行还没写完，没收尾的表格列宽还会变，那以后的记号不作数。收了尾的，要是最后一行收的，也一样：
            // 它只到了开头的空格、半个词，写完了多半还是这张表的一行。
            let table = md.finish().or(table);
            if live && !stop {
                let loose = table.map_or(last, |at| last.min(at + 1));
                marks.truncate(marks.partition_point(|m| m.off < loose).max(1));
            }
        }
        (self.live.tail, self.live.map) = (tail, map.into_inner());
        if !live || stop {
            return;
        }
        let (t0, cut) = (self.live.tail_at, marks.last().map_or(0, |m| m.off));
        self.live.laid = t0 + self.live.tail.len() as u32;
        if cut > t0 {
            // 最后一个作数的记号以前的字以后从核心读。
            let n = keep(&self.live.tail, (cut - t0) as usize);
            self.live.tail.drain(..n);
            self.live.tail_at = t0 + n as u32;
            // 一张长表格收了尾以后不留着它的容量。
            if self.live.tail.capacity() > 4 * self.live.tail.len().max(CHUNK) {
                self.live.tail.shrink_to(2 * self.live.tail.len());
            }
        } else if cut < t0 {
            // 手里那一截不是从那个记号起的（排不了的时候丢过，见 [`View::apply`]）：缺的向核心读一次补上，
            // 不然以后每一帧都要从那个记号读到手里这一截。
            let (d0, r0) = near(&self.live.map, cut);
            let (mut skip, mut room) = (cut - d0, (t0 - cut) as usize);
            let mut head = String::with_capacity(room + self.live.tail.len());
            pour(src, &mut self.buf, at, r0, &mut #[inline(never)] |_, _, p| {
                let part = rest(p, skip);
                skip = skip.saturating_sub(p.len() as u32);
                let n = keep(part, room);
                head.push_str(&part[..n]);
                room -= n;
                // 差的那几个字节不够一个字的，这一次补不上。
                room > 0 && n == part.len()
            });
            if room == 0 {
                head.push_str(&self.live.tail);
                (self.live.tail, self.live.tail_at) = (head, cut);
            }
        }
    }

    /// 步骤段的一趟：从记号 `from` 起照日志一步一步排。
    fn steps(&mut self, src: &mut Src, idx: u32, st: &mut Out, marks: &mut Vec<Mark>, from: Mark, stop: bool) {
        let it = self.items[idx as usize];
        let active = self.running(idx);
        let gap = if self.strip.is_some() { 1 } else { STEP_GAP };
        (st.no, st.landed) = ((from.aux & NO) as u16, (from.aux & NO) as u16);
        if from.rows == 0 && !active && it.flags & (STAY | SINGLE) == 0 && self.strip.is_none() {
            // 走完的段头一行是概要：先占着位置，字由 [`View::lay_item`] 填。
            st.push(Line::new(), 1, false);
        }
        let (mut l, mut part, end) = (it.line + from.off, (from.aux >> 16) as u16, it.line + it.n as u32);
        let facts = self.live.facts();
        let failed = |src: &mut Src, r: u32| matches!(facts(src, r), (log::TOOL, bits, _) if broke(bits));
        // 上一步出没出错跟着记号；已经有一步在转圈了。
        st.prev_err = from.kind != 0;
        let mut spun = false;
        while l < end {
            let (kind, bits, n) = facts(src, l);
            // 后台命令的回报：一行只有一步。
            let report = kind == log::USER;
            if kind != log::ASSISTANT && !report {
                (l, part) = (l + 1, 0);
                continue;
            }
            let live = self.live.on && self.live.line == l;
            // 段的头一行可能只算它的调用；后面有字的一行，它的调用属于后面的段。
            let only = l == it.line && it.flags & CALLS_ONLY != 0;
            let n = if report || bits & log::INKED != 0 && !only { 0 } else { n };
            // 结果照调用的先后排在后面：走到下一个调用就往后找下一条。
            let mut at = l + 1;
            let mut result = |src: &mut Src| {
                let r = result(src, facts, at);
                at = r.map_or(u32::MAX, |r| r + 1);
                r
            };
            for k in 1..part {
                let r = result(src);
                (st.prev_err, spun) = (r.is_some_and(|r| failed(src, r)), k == part - 1 && r.is_none());
            }
            for p in part..=n {
                if p == 0 && !report && (only || bits & log::THOUGHT == 0) {
                    continue;
                }
                if stop && st.win.row >= st.win.hi || (l - it.line, p) == st.until {
                    return;
                }
                if !live && marks.last().is_none_or(|m| st.win.row >= m.rows as usize + gap) {
                    let aux = st.no as u32 | (p as u32) << 16;
                    marks.push(Mark { off: l - it.line, rows: st.win.row.min(UNK as usize - 1) as u16, kind: st.prev_err as u8, aux });
                }
                if p == 0 && !report && opt::EXPAND.get() > 0 && self.unfold(src, st, l, active) {
                    continue;
                }
                if live {
                    // 前面的步都有了结果，不再变。
                    st.solid.get_or_insert(st.win.row);
                    // 正在收的这一行每一帧照现在到了的重看一遍。还在写的只有最后一步，它转圈。
                    let mut full = String::new();
                    let s = if p == 0 { self.live.pondering(src.thought, st.cw) } else { live_call(src, l, p, st.cw, &mut full) };
                    let gut = if !active || p == 0 && self.live.t1 > 0 { 0 } else if p == n { G_SPIN } else { G_QUEUED };
                    if st.step(&s, false, gut, "", ("", 0)) {
                        let parts = if p == 0 { [Text::At(Spot::Thinking), Text::Mem("")] } else { [Text::Mem(&full), Text::Mem("")] };
                        self.opened(src, st, if p == 0 || !s.shell { &parts[..1] } else { &parts }, if p == 0 { Role::Thought } else { Role::Text });
                    }
                    continue;
                }
                st.landed = st.no + 1;
                let mut s = self.step(src, l, p);
                if p == 0 {
                    if st.step(&s, false, 0, "", ("", 0)) {
                        self.opened(src, st, &[Text::At(Spot::Field(l, if report { "text" } else { "reasoning" }))], if report { Role::Text } else { Role::Thought });
                    }
                    self.keep(s);
                    continue;
                }
                let done = result(src);
                let err = done.is_some_and(|r| failed(src, r));
                let (mut out, mut has, mut gut, mut note) = (String::new(), false, 0, String::new());
                let open = st.open == st.no + 1;
                let job = done.filter(|&r| (src.bits)(r).0 & log::JOB != 0);
                let k = self.jobs.iter().position(|j| Some(j.line) == job);
                // 输出预览几行。
                let most = if s.shell { if job.is_some() { opt::BACKGROUND_ROWS } else { opt::OUTPUT_ROWS }.get() } else { 0 };
                if let Some(k) = k {
                    (gut, out, has) = (self.going(src, k, (idx, st.no + 2), open, &mut note), core::mem::take(&mut self.jobs[k].text), open);
                } else if let Some(r) = done {
                    // 前台跑着跑着挪到后台的，手里还有那时候的预览：不预览也要换掉。
                    if s.out.0 != r && (job.is_some() || most > 0 && !open) {
                        self.ended(src, r, &mut s, most);
                    }
                    // 点开的后台命令：输出文件不会再变；文件没了的写启动时的那一句。
                    if let Some(said) = job.filter(|_| open).and_then(|r| (src.job_out)(r, &mut self.buf)) {
                        (out, has) = (said, true);
                    }
                }
                if done.is_none() {
                    // 命令一条一条地跑：没有结果的头一个就是正在跑的，后面的在排队。
                    if active {
                        gut = if spun { G_QUEUED } else { G_SPIN };
                    }
                    if active && !spun {
                        // 它的输出只在要画的时候向核心读：预览着输出，或者这一步点开着（点开的显示到现在为止的输出，至多最后
                        // 4 kB，前面还有的从一行的开头起，除非只剩一个换行；有二进制的核心不交；跑完以后照日志显示完整的）。
                        spun = true;
                        if most > 0 || open {
                            let more = (src.run)(&mut self.buf, &mut out);
                            out = from_line(out, more);
                            if open {
                                has = true;
                                self.hold(&mut out);
                            } else {
                                s.out.1 = cut(&out, most, st.cw.saturating_sub(2));
                            }
                        }
                    }
                }
                // 看的是图：标题要画出来的才去读它的宽高。
                if let Some(r) = done.filter(|&r| (src.bits)(r).0 & log::PICTURE != 0 && (st.win.lo..st.win.hi).contains(&(st.win.row + (st.win.row > 0) as usize))) {
                    picture(src, r, &mut note);
                }
                if st.step(&s, err, gut, &note, (if k.is_some() { out.as_str() } else { s.out.1.as_str() }, most)) {
                    let said = match done {
                        Some(r) if !has => Text::At(Spot::Field(r, "output")),
                        _ => Text::Mem(&out),
                    };
                    let parts = [Text::At(Spot::Command(l, p)), said];
                    let at = self.opened(src, st, &parts[!s.shell as usize..], if err { Role::Error } else { Role::Text });
                    if done.is_none() {
                        self.run_at = at as u16;
                    }
                }
                if let Some(k) = k {
                    self.jobs[k].text = out;
                }
                self.keep(s);
            }
            (l, part) = (l + 1, 0);
        }
    }

    /// 日志第 `l` 行的思考要自动展开的话（`tui.timeline_expand_thought`），排它：和人点开了这一步是同一个样子。人收起了的交回 false。
    #[lean]
    fn unfold(&mut self, src: &mut Src, st: &mut Out, l: u32, active: bool) -> bool {
        if self.shut.contains(&l) {
            return false;
        }
        let live = self.live.on && self.live.line == l;
        // 还一个字都没有的（刚开始想、只有空白）只有标题。
        if if live { self.live.thought.cut == 0 && self.live.thought.s.trim().is_empty() } else { blank(src, l) } {
            return false;
        }
        let s = if live {
            st.solid.get_or_insert(st.win.row);
            self.live.pondering(src.thought, st.cw)
        } else {
            st.landed = st.no + 1;
            match self.near.iter().position(#[cold] |s| (s.line, s.part) == (l, 0)) {
                Some(i) => self.near.remove(i),
                None => read_thought(src, l, st.cw, true, &mut self.buf),
            }
        };
        let no = (st.no + 1).min(UNK - 2);
        let open = core::mem::replace(&mut st.open, no);
        st.step(&s, false, if live && active && self.live.t1 == 0 { G_SPIN } else { 0 }, "", ("", 0));
        st.open = open;
        // 一段里可以展开着好几步，记号都在 `subs` 里：排哪一步，先把它自己的挑出来。
        let mine = #[cold] |m: &mut Mark| m.kind & AUTO != 0 && (m.aux >> AUTO_AT) as u16 == no;
        let mut marks: Vec<Mark> = st.subs.extract_if(.., mine).map(#[cold] |m| Mark { kind: m.kind & !AUTO, aux: m.aux & !(0xffff << AUTO_AT), ..m }).collect();
        core::mem::swap(st.subs, &mut marks);
        self.opened(src, st, &[Text::At(if live { Spot::Thinking } else { Spot::Field(l, "reasoning") })], Role::Thought);
        core::mem::swap(st.subs, &mut marks);
        // 去掉的字节数放得进 15 位：原文一块至多 4 kB，最长的是两个字节的制表符换成 16 个空格。写完了的，开头那一处和从头排一样，不留。
        let done = marks.last().is_some_and(#[cold] |m| m.kind & END != 0);
        st.subs.extend(marks.into_iter().filter(#[cold] |m| !done || m.rows > 0 || m.kind & END != 0).map(#[cold] |m| Mark { kind: m.kind | AUTO, aux: m.aux | (no as u32) << AUTO_AT, ..m }));
        if !live {
            self.keep(s);
        }
        true
    }

    /// 段里一行回答的开口、想完、字写完的时刻（见 [`times`]）；正在收的那一行，段里只有它的思考，照收的时候记下的说。
    fn times(&mut self, src: &mut Src, l: u32) -> (u64, u64, u64) {
        if self.live.on && self.live.line == l {
            let wall = fmt::now_ms() - fmt::mono_ms();
            return (wall + self.live.t0, wall + self.live.t1, wall + self.live.t1);
        }
        let (open, thought, text, _) = times(src, l, &mut self.buf);
        (open, thought, text)
    }

    /// 第 `i` 条段的第 `no` 步在日志的第几行，是不是思考；没有这么多步的没有。只看核心的索引，不读盘。
    #[lean]
    fn nth(&self, src: &mut Src, i: u32, no: u32) -> Option<(u32, bool)> {
        let (it, facts, mut n) = (self.items[i as usize], self.live.facts(), 0);
        for l in it.line..it.line + it.n as u32 {
            let (kind, bits, calls) = facts(src, l);
            let only = l == it.line && it.flags & CALLS_ONLY != 0;
            let thought = kind == log::ASSISTANT && !only && bits & log::THOUGHT != 0;
            n += thought as u32;
            if thought && n == no {
                return Some((l, true));
            }
            n += match kind {
                log::USER => 1,
                log::ASSISTANT if only || bits & log::INKED == 0 => calls as u32,
                _ => 0,
            };
            if n >= no {
                return Some((l, false));
            }
        }
        None
    }

    /// 配置写了走完的步骤不收：走完的第 `i` 条段，头上是不是不要概要那一行。只有一步的不要（照旧版），人收起了的要。
    #[lean]
    fn single(&mut self, src: &mut Src, i: u32) -> bool {
        let single = self.nth(src, i, 2).is_none();
        self.items[i as usize].flags |= single as u8 * SINGLE;
        single
    }

    /// 走完的段的概要行。几步、几条命令、几个错误核心的索引里都有；读的只有头尾两行的时刻、唯一一条命令的说明，和没有结果的
    /// 调用（程序中途没了）的名字。
    fn sum(&mut self, src: &mut Src, idx: u32) -> Line {
        let it = self.items[idx as usize];
        let (mut s, end) = (Sum::default(), it.line + it.n as u32);
        // 现在这一行回答、它有几个调用、已经有了几个结果；头一条命令是哪一行的第几个调用。
        let (mut at, mut n, mut got, mut first) = (it.line, 0, 0, None);
        let (facts, mut last) = (self.live.facts(), end);
        // 段尾那条回答想完以后又写了字：它的调用归后面一段，那些结果不是这一段的。
        let told = end - 1 != it.line && matches!(facts(src, end - 1), (log::ASSISTANT, bits, _) if bits & log::INKED != 0);
        while let Some(r) = result(src, facts, last).filter(|_| !told) {
            last = r + 1;
        }
        for l in it.line..=last {
            let (kind, bits, calls) = if l == last { (log::ASSISTANT, 0, 0) } else { facts(src, l) };
            s.reports[(bits & log::AGENT == log::AGENT) as usize] += (kind == log::USER && l < end) as u32;
            if kind == log::TOOL && got < n {
                got += 1;
                let failed = broke(bits);
                s.errs += failed as u32;
                if bits & log::COMMAND == 0 {
                    s.tools += 1;
                } else {
                    s.cmds += 1;
                    if first.is_none() {
                        (first, s.cmd_err) = (Some((at, got)), failed);
                    }
                }
            }
            if kind != log::ASSISTANT {
                continue;
            }
            for k in got + 1..=n {
                let step = self.step(src, at, k);
                if step.shell {
                    s.cmds += 1;
                    first = first.or(Some((at, k)));
                } else {
                    s.tools += 1;
                }
                self.keep(step);
            }
            let only = l == it.line && it.flags & CALLS_ONLY != 0;
            s.thoughts += (!only && bits & log::THOUGHT != 0) as u32;
            (at, n, got) = (l, if bits & log::INKED != 0 && !only { 0 } else { calls }, 0);
        }
        if let Some((l, k)) = first.filter(|_| s.cmds == 1) {
            let step = self.step(src, l, k);
            if step.named {
                s.desc.clone_from(&step.label);
            }
            self.keep(step);
        }
        if s.cmds + s.tools == 0 {
            // 只有思考的段写想了多久：每一段都要看。
            for l in it.line..end {
                if facts(src, l).0 == log::ASSISTANT {
                    let (open, thought, ..) = self.times(src, l);
                    s.think_ms += thought - open;
                }
            }
            return summary(&s, self.width as usize);
        }
        let (open, _, text) = self.times(src, it.line);
        s.t0 = if it.flags & CALLS_ONLY == 0 && facts(src, it.line).1 & log::THOUGHT != 0 { open } else { text };
        // 最后一行：一条结果的时刻；或者后面跟着字的那一段思考想完的时刻。
        s.t1 = if told { self.times(src, end - 1).1 } else { bill_of(src, last - 1, &mut self.buf).at };
        summary(&s, self.width as usize)
    }

    /// [`other`] 的几种各怎么画。不是人说的那一句（见 [`origin`]）：竖线和字都暗，收着只有一行，来处和那句话；点开是来处、空一行、全文，整条都点得动（照旧版的
    /// `foreign_rows.rs`）。AI 自己定的，那句话是它写给自己的，收着时只写「定时触发」。
    #[lean]
    fn event(&mut self, src: &mut Src, it: Item, st: &mut Out) {
        let (l, open, bits) = (it.line, it.flags & EXPANDED != 0, (src.bits)(it.line).0);
        if bits & (log::WOKE | log::JOB) == log::WOKE | log::JOB {
            return self.report(src, l, st);
        }
        if bits & (log::WOKE | log::PEER) == 0 {
            return self.ran(src, l, st);
        }
        let (said, pace, whole) = origin(src, l, st.cw, (open, false), self.sub, &mut self.buf);
        let (bar, mut flat, mut label) = (Meta { gut: G_DIM_BAR, hit: whole as u16, ..Meta::default() }, String::new(), String::new());
        text::truncate(text::one_line(&said, &mut flat), st.cw, &mut label);
        st.win.push(Line::pad(), bar);
        st.win.push(row(&[(&label, theme::DIM)]), bar);
        if open && whole {
            st.win.push(Line::pad(), bar);
            // 外面那层标签（`dynamic` 的连同它前面那一句）不画：头一次排的时候找好全文在日志里从哪到哪。没有标签的到末尾，记成 0。
            let spot = Spot::Field(l, "text");
            if st.subs.is_empty() {
                let (mut n, mut skip, mut from, mut ends) = (0, 0, 0, [0; 2]);
                lines(src, &mut self.buf, Text::At(spot), 0, &mut #[cold] |_, at, s| {
                    skip = if n == 0 { wrapped(bits & log::PEER != 0, s) } else { skip };
                    from = if n == skip { at } else { from };
                    ends = if s.is_empty() { ends } else { [ends[1], at] };
                    n += 1;
                    // 没有标签的不用读到末尾。
                    skip == 1 || n <= skip
                });
                let end = if skip == 1 { ends[(pace != b'd') as usize] } else { 0 };
                st.subs.extend([Mark { off: from, ..Mark::default() }, Mark { off: end, kind: 1, ..Mark::default() }]);
            }
            let (at, look) = (st.win.row, Look { width: st.cw, lead: "", sty: theme::DIM, meta: bar, cr: true, trim: 1 });
            let end = st.subs[1].off;
            self.flow(src, st, if end > 0 { Text::Upto(spot, end) } else { Text::At(spot) }, 0, look);
            if st.win.row == at {
                st.win.push(Line::new(), bar);
            }
        }
        st.win.push(Line::pad(), bar);
    }

    /// 一趟：从记号 `from` 起往后排，行交给 `st`（它只留要的那一截）。
    /// `stop`：要的那一截排够了就停下，后面的不用数。
    fn scan(&mut self, src: &mut Src, idx: u32, st: &mut Out, marks: &mut Vec<Mark>, from: Mark, stop: bool) {
        let it = self.items[idx as usize];
        st.win.row = from.rows as usize;
        match it.kind {
            Kind::Steps => self.steps(src, idx, st, marks, from, stop),
            Kind::Reply => self.reply(src, it, st, marks, from, stop),
            Kind::User if other((src.bits)(it.line).0) => self.event(src, it, st),
            Kind::User => {
                // 有贴的长的字的，点哪一行都是展开、收起。
                let (bits, n) = (src.bits)(it.line);
                let n = log::pasted(bits, n);
                let bar = Meta { gut: G_BAR, hit: (n & log::PASTED != 0) as u16, ..Meta::default() };
                st.win.push(Line::pad(), bar);
                let at = st.win.row;
                let folded = n > 0 && it.flags & EXPANDED == 0;
                let text = if folded { Text::Folded(it.line, n & log::PICTURED != 0) } else { Text::At(Spot::Field(it.line, log::said_in(bits))) };
                let look = Look { width: st.cw, lead: "", sty: theme::TEXT, meta: bar, cr: true, trim: 1 };
                self.flow(src, st, text, 0, look);
                if st.win.row == at {
                    st.win.push(Line::new(), bar);
                }
                st.win.push(Line::pad(), bar);
            }
            Kind::Done => {
                let (mut reason, mut error, mut rows) = (String::new(), String::new(), Vec::new());
                // `reason` 最后读：这一行正读着就没了（它自己也没有写成）的，两格不会只剩 `reason` 一格。
                field(src, it.line, &mut self.buf, "error", &mut error);
                field(src, it.line, &mut self.buf, "reason", &mut reason);
                self.lay_done(&reason, &error, it.n as usize, &mut rows);
                rows.into_iter().for_each(|l| st.win.push(l, Meta::default()));
            }
            Kind::Compact | Kind::Preset => self.turned(src, it, st),
        }
    }

    /// 后台命令的回报自成一条的（它开的回合，和人的话一起送的，或者还没有交给模型的）：照旧版（`report_rows.rs`）只有一行，和步骤的标题一样画；
    /// 点开看交给模型的全文。
    #[lean]
    fn report(&mut self, src: &mut Src, l: u32, st: &mut Out) {
        // 前后各补一截的（见 [`View::cover`]）排两趟，每一趟都从头一步数起，不然第二趟里它看着没有点开。
        st.no = 0;
        if st.step(&read_report(src, l), false, 0, "", ("", 0)) {
            let mut said = String::new();
            if let Some(s) = (l >= LATE).then(#[cold] || whole(src, l, true)).as_deref().and_then(#[cold] |raw| json::get(core::str::from_utf8(raw).unwrap_or(""), &["text"])) {
                s.unescape_into(&mut said);
            }
            self.opened(src, st, &[if l < LATE { Text::At(Spot::Field(l, "text")) } else { Text::Mem(&said) }], Role::Text);
        }
    }

    /// 压缩了、换了预设：一行。添了、去掉了一件工具的和后台命令的回报一样画，点开看文件在哪。
    #[lean]
    fn turned(&mut self, src: &mut Src, it: Item, st: &mut Out) {
        let (b, mut dot, mut said, mut label) = (bill_of(src, it.line, &mut self.buf), String::new(), String::new(), String::new());
        words::put(opt::ICON_JOB.char(), " ", &mut dot);
        if it.kind == Kind::Preset {
            if let Some((added, path)) = worn(src, it.line, &mut self.buf, &mut said) {
                let (icon, role) = jobs::mark(if added { 0 } else { 2 });
                let step = Step { line: it.line, part: 0, icon, tone: Sty::of(role), label: said, named: false, shell: false, rows: String::new(), more: 0, out: Default::default() };
                st.no = 0;
                if st.step(&step, false, 0, "", ("", 0)) {
                    self.opened(src, st, &[Text::Mem(&path)], Role::Text);
                }
                return;
            }
        } else if b.now == 0 {
            said.push_str(tx::CLEARED.get());
        } else {
            let [was, now] = [b.was, b.now].map(|n| {
                let mut s = String::new();
                meter::short(n, &mut s);
                s
            });
            tx::COMPACTED.put(&[fmt::Arg::S(&was), fmt::Arg::S(&now)], &mut said);
            // 停下来等过摘要的写等了多久，别的一转眼就好。
            if b.ms > 0 {
                said.push_str(words::sep());
                meter::elapsed(b.ms, &mut said);
            }
        }
        text::truncate(&said, st.cw.saturating_sub(text::width(&dot)), &mut label);
        st.win.push(row(&[(&dot, Sty::of(Role::Good)), (&label, theme::DIM)]), Meta::default());
    }

    /// 让 `st` 留着的那一截正好是 `[lo, hi)`：和已有的重叠的留用，缺的从最近的记号排出来。
    /// 只用在记号表管得到的地方（行数已经知道，或者整截都在最后一个记号以前）。
    fn cover(&mut self, src: &mut Src, idx: u32, st: &mut Out, marks: &mut Vec<Mark>, lo: usize, hi: usize) {
        let near = |marks: &[Mark], row: usize| marks[marks.partition_point(|m| m.rows as usize <= row).max(1) - 1];
        // 接着半截排的（[`Strip::from`]），再前面的没有。
        let (lo, win) = (lo.max(marks[0].rows as usize), &mut st.win);
        win.keep = 0;
        if lo >= win.at + win.rows.len() || hi <= win.at {
            win.clear(lo);
        }
        if lo < win.at {
            // 往上滚：前面缺的排到另一处，再把留用的接在后面。
            let (mut rows, mut meta) = (core::mem::take(win.rows), core::mem::take(win.meta));
            (win.lo, win.hi, win.at) = (lo, win.at, lo);
            let from = near(marks, lo);
            self.scan(src, idx, st, marks, from, true);
            st.win.rows.append(&mut rows);
            st.win.meta.append(&mut meta);
        } else {
            win.drop_front(lo - win.at);
        }
        let win = &mut st.win;
        let end = win.at + win.rows.len();
        if hi > end {
            (win.lo, win.hi) = (end, hi);
            let from = near(marks, end);
            self.scan(src, idx, st, marks, from, true);
        } else {
            win.rows.truncate(hi - win.at);
            win.meta.truncate(hi - win.at);
        }
    }

    /// 这一条的 `want` 落到一共 `total` 行上是哪一截。`want` 是（从第几行，几行）；头一格是 `UNK` 就是最后一屏。
    fn span(&self, want: (u16, u16), total: usize) -> (usize, usize) {
        if want.0 == UNK {
            return (total.saturating_sub(self.area.1 as usize), total);
        }
        let lo = (want.0 as usize).min(total);
        (lo, (lo + want.1 as usize).min(total))
    }

    /// 往一条里排的起点（见 [`Out`]）。
    fn out<'a>(&self, win: Win<'a>, subs: &'a mut Vec<Mark>, tab: &'a mut Table, open: u16, until: (u32, u16)) -> Out<'a> {
        Out { win, subs, tab, cw: self.width as usize, open, no: 0, landed: 0, prev_err: false, seek: self.seek, found: None, solid: None, until, wrap: Vec::new(), tmp: String::new() }
    }

    /// 排第 `idx` 条里 `want` 那一截（见 [`View::span`]），交回这一条一共几行。
    /// 整条只在头一次（和宽度、点开的步变了以后）数一遍；还在长的（进行中的段、正在收的回答）以后每次只重排
    /// 最后一个记号以后的尾巴；视口挪了就只补挪进来的那几行。
    fn lay_item(&mut self, src: &mut Src, idx: u32, laid: &mut Laid, want: (u16, u16)) -> usize {
        let it = self.items[idx as usize];
        let steps = it.kind == Kind::Steps;
        let mut active = if steps { self.running(idx) || it.flags & (STAY | SINGLE) != 0 } else { it.kind == Kind::Reply && self.live.on && self.live.line == end_of(&it) };
        if steps && !active && self.strip.is_none() {
            if laid.stale > 0 {
                laid.sum = self.sum(src, idx);
            }
            if it.flags & EXPANDED == 0 {
                // 收着的段只有这一行。
                (laid.rows, laid.meta, laid.at) = (vec![laid.sum.clone()], vec![Meta { hit: 1, ..Meta::default() }], 0);
                (laid.marks, laid.subs, laid.more) = (vec![Mark::default()], Vec::new(), 0);
                return 1;
            }
            // 没有概要那一行的，和还在走的一样排。
            active = self.kept > 0 && self.single(src, idx);
        }
        if steps && active && laid.stale == 1 {
            // 上一次还没有结果的头一步起（连它前面那根线）画的样子变了；占的行数变了的只有点开着的、预览着输出的。
            // 手里这一截还没到它的，一行都没变：末尾要是一根线，去掉了每一帧都要从前面的记号补。
            let k = laid.meta.iter().rposition(|m| (1..=laid.loose).contains(&m.hit)).map_or(0, |k| k + 1);
            if k == 0 || laid.meta[k - 1].hit == laid.loose {
                let k = k.max(laid.solid.saturating_sub(laid.at) as usize);
                laid.rows.truncate(k);
                laid.meta.truncate(k);
            }
            self.recount(src, idx, laid, [if it.open < laid.loose { 0 } else { it.open }, 0, 0], None);
            if opt::OUTPUT_ROWS.get() > 0 {
                // 预览着输出的：从上一次正在跑的那一步到现在正在跑的那一步（一帧里可以到了好几个结果）。
                (laid.loose..=laid.loose + laid.wait.saturating_sub(self.pending)).for_each(#[cold] |k| _ = self.recount(src, idx, laid, [k, 0, 0], None));
            }
        }
        let win = Win { rows: &mut laid.rows, meta: &mut laid.meta, at: laid.at as usize, row: 0, lo: 0, hi: 0, keep: 0 };
        let mut st = self.out(win, &mut laid.subs, &mut laid.tab, it.open, (u32::MAX, 0));
        let marks = &mut laid.marks;
        let mut total = it.h as usize;
        if laid.stale > 0 {
            if laid.stale == 2 || !active {
                laid.solid = 0;
                marks.clear();
                let from = self.strip.as_ref().filter(|s| s.item == idx).map_or(Mark::default(), |s| s.from);
                marks.push(if from.rows == 0 && it.flags & AFTER_CUT != 0 { self.carry(src, idx) } else { from });
                st.subs.clear();
                st.win.clear(0);
            }
            // 最后一个记号以后的行作废；它以前要留的那一截先补齐，再从它接着排到头。
            let last = marks[marks.len() - 1];
            let fixed = laid.solid.max(last.rows) as usize;
            let (lo, hi, keep) = if want.0 != UNK {
                (want.0 as usize, want.0 as usize + want.1 as usize, 0)
            } else if st.win.at <= fixed && st.win.at + st.win.rows.len() >= fixed {
                // 跟着底部：手里接得上的先留着，尾巴排完了不够一屏再往前补（尾巴很少变矮）。
                (st.win.at, usize::MAX, self.area.1 as usize + TAIL_SLACK)
            } else {
                (fixed, usize::MAX, self.area.1 as usize + TAIL_SLACK)
            };
            self.cover(src, idx, &mut st, marks, lo.min(fixed), hi.min(fixed));
            if st.win.rows.is_empty() {
                st.win.at = lo.max(fixed);
            }
            // 行高是 16 位的：再往后的行数不进去，也不排。
            (st.win.lo, st.win.hi, st.win.keep) = (st.win.at + st.win.rows.len(), hi.min(UNK as usize - 1), keep);
            self.scan(src, idx, &mut st, marks, last, false);
            // 还在流的调用没有写进日志，不在 `landed` 里。
            let waiting = if self.live.on { 0 } else { self.pending };
            (laid.loose, laid.wait) = ((st.landed + 1).saturating_sub(waiting), waiting);
            if self.running(idx) {
                self.run_no = if waiting > 0 { laid.loose } else { 0 };
            }
            total = st.win.row.min(UNK as usize - 1);
            // 超出来的：连同被说明占掉的那一行。
            laid.more = (st.win.row - total) as u32 + (st.win.row > total) as u32;
            laid.plus = last.rows >= UNK - 1;
            laid.solid = st.solid.unwrap_or(0).min(UNK as usize - 1) as u16;
            if keep > 0 && st.win.rows.len() > keep {
                st.win.drop_front(st.win.rows.len() - keep);
            }
        }
        let (lo, hi) = self.span(want, total);
        if lo < st.win.at || hi > st.win.at + st.win.rows.len() {
            self.cover(src, idx, &mut st, marks, lo, hi);
        }
        // 数的时候攒下的容量（记号表随请求数、字数一个一个长出来）数完了不留着；走完了、还展开着的段也一样。
        if laid.stale > 0 && !(active && (!steps || self.running(idx))) {
            marks.shrink_to_fit();
            st.subs.shrink_to_fit();
            if st.win.rows.capacity() > 2 * st.win.rows.len() + 16 {
                st.win.rows.shrink_to_fit();
                st.win.meta.shrink_to_fit();
            }
        }
        if steps && !active && self.strip.is_none() && st.win.at == 0 && !st.win.rows.is_empty() {
            st.win.rows[0].clone_from(&laid.sum);
        }
        if let Some(k) = (UNK as usize - 2).checked_sub(st.win.at).filter(|&k| laid.more > 0 && k < st.win.rows.len()) {
            (st.win.rows[k], st.win.meta[k]) = (omitted(laid.more, laid.plus, theme::DIM), Meta::default());
        }
        if let Some(k) = st.found {
            self.found = k.min(UNK as usize - 1) as u16;
        }
        laid.at = st.win.at as u16;
        if self.hand {
            laid.tab.sweep(&laid.rows, &laid.sum, 0);
        }
        total
    }

    /// 确保第 `idx` 条的 `want` 那一截（见 [`View::span`]）排好了；交回它在缓存里的位置。
    fn lay(&mut self, src: &mut Src, idx: u32, want: (u16, u16)) -> usize {
        let at = match self.cache.iter().position(|l| l.item == idx) {
            Some(at) => {
                let (l, (lo, hi)) = (&self.cache[at], self.span(want, self.items[idx as usize].h as usize));
                if l.stale == 0 && l.at as usize <= lo && hi <= l.at as usize + l.rows.len() {
                    return at;
                }
                at
            }
            None => {
                self.cache.push(Laid { item: idx, rows: Vec::new(), meta: Vec::new(), at: 0, marks: Vec::new(), subs: Vec::new(), tab: Table::default(), sum: Line::new(), stale: 2, more: 0, plus: false, loose: 1, solid: 0, wait: 0 });
                self.cache.len() - 1
            }
        };
        let mut laid = self.cache.swap_remove(at);
        let total = self.lay_item(src, idx, &mut laid, want);
        laid.stale = 0;
        self.items[idx as usize].h = total as u16;
        self.cache.push(laid);
        self.cache.len() - 1
    }

    /// 结束行（或者出错的那一行）。`reason`、`error` 是日志里 `end` 记录的那两格；读不到原因的，是这一行自己也没有写成。
    fn lay_done(&self, reason: &str, error: &str, stat: usize, out: &mut Vec<Line>) {
        let cw = self.width as usize;
        let error = if reason.is_empty() { NO_LOG } else { error };
        if reason == "error" || !error.is_empty() {
            return failed_rows(error, cw, out);
        }
        let Some(st) = self.stats.get(stat).filter(|_| reason == "completed") else {
            return done_rows(&[if reason == "restarted" && self.sub == 0 { tx::HALTED } else { tx::INTERRUPTED }.get()], cw, out);
        };
        let mut cells: [String; 5] = Default::default();
        self.done_cells(st, &mut cells);
        let shown: Vec<&str> = cells.iter().map(String::as_str).filter(|c| !c.is_empty()).collect();
        done_rows(&shown, cw, out);
    }

    /// 说完了的一轮末尾那一行的几格：几点、模型、用时、token、每秒几个；没有的是空的。
    #[inline(always)]
    fn done_cells(&self, st: &Stat, cells: &mut [String; 5]) {
        fmt::two(st.minute as u64 / 60, &mut cells[0]);
        cells[0].push(':');
        fmt::two(st.minute as u64 % 60, &mut cells[0]);
        // 配置和日志里来的字，同页脚一样洗过。
        cells[1].push_str(text::one_line(self.models.get(st.model as usize).map_or("", String::as_str), &mut String::new()));
        meter::elapsed(st.ms as u64, &mut cells[2]);
        if st.input > 0 {
            meter::short(st.tokens as u64, &mut cells[3]);
            meter::cached(st.cache as u64, st.input as u64, &mut cells[3]);
        }
        if st.rate > 0 {
            fmt::num(st.rate as u64, &mut cells[4]);
            cells[4].push_str(tx::TOK_S);
        }
    }

    /// 日志里有的到第几条为止：它们后面是结束了、回报还没有交给模型的后台命令。
    fn end(&self) -> usize {
        self.items.len() - self.due as usize
    }

    /// 插进一条，成为第 `at` 条。
    #[lean]
    fn put(&mut self, at: usize, it: Item) {
        self.items.insert(at, it);
        self.shift(at, 1);
    }

    /// 拿掉第 `at` 条。
    #[lean]
    fn pull_out(&mut self, at: usize) -> Item {
        let it = self.items.remove(at);
        self.cache.retain(#[cold] |l| l.item as usize != at);
        self.shift(at + 1, -1);
        it
    }

    /// 从第 `at` 条起的，都挪了 `by` 位。上一帧画的对不上了，下一帧以前点什么都不认。
    #[lean]
    fn shift(&mut self, at: usize, by: i32) {
        let to = #[cold] |i: &mut u32| *i = if *i as usize >= at { i.saturating_add_signed(by) } else { *i };
        self.cache.iter_mut().for_each(#[cold] |l| to(&mut l.item));
        [&mut self.top, &mut self.tail].into_iter().flatten().for_each(#[cold] |t| to(&mut t.0));
        for p in self.sel.iter_mut().flat_map(#[cold] |s| [&mut s.0, &mut s.1]) {
            let mut i = (*p >> 32) as u32;
            to(&mut i);
            *p = (i as u64) << 32 | *p & u32::MAX as u64;
        }
        self.drawn.clear();
    }

    /// 后台命令一结束，回报就画在末尾，不等交给模型的时候：照核心里排着的那几条补齐。走着的段的下面、正在写的回答的下面都是末尾，来了新的一步、
    /// 新的回答，排在它们上面。写进日志的时候换成日志里的那一行，见 [`View::arrive`]。
    #[lean]
    fn dues(&mut self, src: &mut Src) {
        // 已经画着的对不上了（没有写成日志）：重来。
        if self.due > 0 && (src.late)(self.due as usize - 1, false).map(#[cold] |l| l.0 | LATE) != self.items.last().map(#[cold] |it| it.line) {
            self.undue();
        }
        while let Some((no, _)) = (src.late)(self.due as usize, false) {
            self.items.push(Item { line: LATE | no, n: 0, h: UNK, kind: Kind::User, flags: 0, open: 0 });
            self.due += 1;
            self.fresh |= self.top.is_some();
        }
    }

    /// 点开着的那一条。
    #[cold]
    fn ajar(&self) -> Option<u32> {
        (self.end()..self.items.len()).find(#[cold] |&i| self.items[i].open > 0).map(#[cold] |i| i as u32)
    }

    /// 停着看末尾一条点开着的回报：它上面还在写，写出来的往上走，它留在原来的那一行。这一帧写进了日志的，
    /// 视口顶已经放在它的标题上（见 [`View::arrive`]），退回那一行，以后它上面不再变。
    #[lean]
    fn eye(&mut self, src: &mut Src) {
        let at = self.ajar();
        let y = core::mem::take(&mut self.eyed);
        if let Some(t) = self.top.filter(#[cold] |_| y <= self.area.1) {
            self.top = Some(self.above(src, at.map_or(t, #[cold] |i| (i, (i > 0) as u16)), y as usize - 1));
            self.eyed = if at.is_some() { y } else { 0 };
        }
    }

    /// 跟着最新的时候点开正在跑的命令：接着跟（同旧版的后台面板）。标题留在原处的话，新到的输出都在屏幕下面。
    /// 还没有输出、一屏又放不下的，先看标题，来了输出再跟。不内联，同 [`View::lone`]。
    #[lean]
    fn trail(&mut self, src: &mut Src, i: u32) {
        let mut out = String::new();
        (src.run)(&mut self.buf, &mut out);
        self.tail = self.top.filter(#[cold] |_| out.is_empty() && (i, (i > 0) as u16 + self.found) < self.follow_start(src, self.area.1));
        self.top = self.tail;
    }

    /// 点开了第 `i` 条。末尾的几条就要并进走着的那一段：一次只点开一步，和段里一样，别的合上。不内联：点一下平常走不到这里。
    #[lean]
    fn lone(&mut self, i: u32) {
        if self.seg != Some(i) && (i as usize) < self.end() {
            return;
        }
        for j in (self.end() as u32..self.items.len() as u32).chain(self.seg).filter(#[cold] |&j| j != i) {
            if core::mem::take(&mut self.items[j as usize].open) > 0 {
                self.touch(j, 2);
            }
        }
        self.free();
    }

    /// 去掉它们。
    #[lean]
    fn undue(&mut self) {
        let end = self.end();
        self.items.truncate(end);
        self.cache.retain(#[cold] |l| (l.item as usize) < end);
        self.drawn.clear();
        self.due = 0;
    }

    /// 日志第 `i` 行是一条回报。早就画在末尾的换成它：还是那一行字，只多不少，点开着的照样点开，视口的头一行是它的也留在原处。
    /// 段在走的是那一段的一步，不然自成一条；和人的话一起送的，日志里跟在话后面，这里排在话上面，说话的时候它才不会往下跳。
    #[lean]
    fn arrive(&mut self, src: &mut Src, i: u32) {
        let (no, end) = (LATE | ((src.bits)(i).1 >> log::JOB_AT) as u32, self.end());
        // 它点开着没有，视口从它末尾往上数第几行起。
        let (mut open, mut rest) = (0, None);
        if let Some(p) = self.items[end..].iter().position(#[cold] |it| it.line == no).map(#[cold] |k| end + k) {
            self.unpick(p as u32);
            // 核心交出去了的，再要就没有了：行数还不知道的，照日志里的量。
            self.items[p].line = i;
            open = self.items[p].open;
            let off = if self.eyed > 0 && open > 0 { Some((p > 0) as u16) } else { self.top.filter(#[cold] |t| t.0 as usize == p).map(#[cold] |t| t.1) };
            rest = off.map(#[cold] |off| self.extent(src, p as u32).saturating_sub(off));
            self.pull_out(p);
            self.due -= 1;
        }
        let at = if let Some(s) = self.seg {
            self.part(i, Part::Report);
            if open > 0 && self.width > 0 {
                let k = self.lay(src, s, (UNK, 0));
                open = self.cache[k].meta.last().map_or(0, #[cold] |m| m.hit.saturating_sub(1));
            }
            s as usize
        } else {
            let (mut at, mut from) = (self.end(), i);
            while from > 0 && (src.kind)(from - 1) == log::USER {
                from -= 1;
            }
            let mut yours = #[cold] |it: Item| it.kind == Kind::User && it.line >= from && (src.bits)(it.line).0 & (log::WOKE | log::PEER) == 0;
            while self.strip.is_none() && at > 0 && yours(self.items[at - 1]) {
                at -= 1;
            }
            self.put(at, Item { line: i, n: 0, h: UNK, kind: Kind::User, flags: 0, open: 0 });
            self.fresh |= self.top.is_some();
            at
        };
        if open > 0 {
            self.items[at].open = open;
            self.touch(at as u32, 2);
        }
        if let Some(rest) = rest {
            self.top = Some((at as u32, self.extent(src, at as u32).saturating_sub(rest)));
        }
    }

    /// 一共多少条。末尾多一条不在日志里的：人自己正在运行的命令、等第一个字时的转圈字。
    fn total(&self) -> u32 {
        self.items.len() as u32 + (self.own.is_some() || self.waiting()) as u32
    }

    /// 第 `i` 条连它前面的空行占几行。
    fn extent(&mut self, src: &mut Src, i: u32) -> u16 {
        if i as usize >= self.items.len() {
            return self.own.as_ref().map_or(2, |o| o.rows.len() as u16 + (i > 0) as u16);
        }
        if self.items[i as usize].h == UNK {
            // 只是要行高；顺手排出视口多半用得到的那一截，画的时候不用再排一趟。
            let h = self.area.1;
            let want = match self.top {
                None => (UNK, 0),
                Some((t, off)) if t == i => (off.saturating_sub((i > 0) as u16), h),
                Some((t, _)) if t < i => (0, h),
                _ => (0, 0),
            };
            self.lay(src, i, want);
        }
        let h = self.items[i as usize].h;
        h + (h > 0 && i > 0) as u16
    }

    /// 跟着最新的时候视口从哪开始。
    fn follow_start(&mut self, src: &mut Src, h: u16) -> (u32, u16) {
        let floor = self.items.partition_point(|it| it.line < self.floor) as u32;
        let (mut need, mut i) = (h, self.total());
        while i > floor {
            i -= 1;
            let e = self.extent(src, i);
            if e >= need {
                return (i, e - need);
            }
            need -= e;
        }
        // 不满一屏：从头一条（清过屏的话是清屏以后的头一条）的第一行排起，它前面的空行不要。
        (floor, (floor > 0) as u16)
    }

    /// 固定的那句话盖住正文区顶上的几行。
    fn lead(&self) -> u16 {
        if self.area.1 < PIN_MIN { 0 } else { PIN_ROWS }
    }

    /// 从 `at` 往上 `k` 行是哪一行（到了头是头一行）。
    fn above(&mut self, src: &mut Src, (mut i, off): (u32, u16), mut k: usize) -> (u32, u16) {
        // 行数照宽的整数算：一次可以滚十几万行（一条就可以有六万多行）。
        let mut off = off as usize;
        while off < k && i > 0 {
            k -= off;
            i -= 1;
            off = self.extent(src, i) as usize;
        }
        (i, off.saturating_sub(k) as u16)
    }

    /// 停在 `at`，上面让出固定的那句话盖住的几行；它下面不满一屏的不让，照旧跟着最新的。
    fn park(&mut self, src: &mut Src, at: (u32, u16)) {
        let more = at < self.follow_start(src, self.area.1);
        self.top = Some(if more { self.above(src, at, self.lead() as usize) } else { at });
    }

    /// 往上翻过以后固定在正文第一行的那句话（照旧版的 `pinned.rs`）：视口第一行（第 `at` 条里的）往前最近的一句你说的话，
    /// 定时触发、后台命令的回报、别的会话发来的不算；它还露着就没有。交回它是第几条，排好的那一行在 `self.pinned`。
    /// 换了一句才读一次：在日志的哪里看索引，只读开头一块，不等硬盘；还不在内存里的，这一帧没有（见 [`View::cold`]）。
    fn pin(&mut self, src: &mut Src, at: u32, off: u16) -> Option<u32> {
        self.cold = false;
        if self.following() || self.lead() == 0 {
            self.spoken = u32::MAX;
            return None;
        }
        self.spoken = 0;
        let end = self.items.len().min(at as usize + 1);
        let k = self.items[..end].iter().rposition(|it| it.kind == Kind::User && (src.bits)(it.line).0 & (log::WOKE | log::PEER) == 0)?;
        let l = self.items[k].line;
        self.spoken = l;
        // 只剩它末尾那行空的竖线，不算露着（和旧版不一样）：问一句直接出的长回答停在开头，上面正好是这一行。
        if k as u32 == at && off + 1 < self.extent(src, at) {
            return None;
        }
        if self.pinned.0 != l {
            let Some(said) = self.opens(src, l, self.width as usize) else {
                self.cold = true;
                return None;
            };
            let mut line = Line::new();
            line.text = said;
            line.paint(theme::DIM);
            self.pinned = (l, line);
        }
        (!self.pinned.1.text.is_empty()).then_some(k as u32)
    }

    /// 日志第 `l` 行里人说的话的头一行，截到 `width` 列。只读开头一块，不等硬盘：还不在内存里的是 `None`，过一会儿再来。
    #[inline(never)]
    fn opens(&mut self, src: &mut Src, l: u32, width: usize) -> Option<String> {
        src.held = (u32::MAX, vec![0; ((src.size)(l) as usize).min(CHUNK)]);
        let mut got = 0;
        while got < src.held.1.len() {
            match (src.part)(l, got as u32, &mut src.held.1[got..], false)? {
                // 读不到了：有多少字写多少，不再试。
                0 => src.held.1.truncate(got),
                n => got += n,
            }
        }
        // 开头这一块当成一整行读，读完就不算数了。
        src.held.0 = l;
        let (mut said, key) = (String::new(), log::said_in((src.bits)(l).0));
        field(src, l, &mut self.buf, key, &mut said);
        if key != "text" {
            bang::typed(src, l, &mut self.buf, key == "shell", &mut said);
        }
        src.held.0 = u32::MAX;
        Some(first_line(&said, width, ""))
    }

    /// 滚动位置落回有效的范围：它那一条变矮了（段收成一行概要、点开的一步合上、照日志重建）就停在这一条的
    /// 最后一行（见 [`View::park`]）；那一条没了就跟着最新的。条目的行高会变的地方很多，所以用到位置之前（滚动、画帧）都先过这里。
    fn settle(&mut self, src: &mut Src) {
        let Some((first, off)) = self.top else { return };
        let mut i = first;
        while i < self.total() {
            let e = self.extent(src, i);
            if e > 0 {
                if i == first && off >= e {
                    return self.park(src, (i, e - 1));
                }
                self.top = Some((i, if i == first { off } else { 0 }));
                return;
            }
            i += 1;
        }
        self.top = None;
    }

    /// 滚 `by` 行（负的往上）。滚到底就重新跟着最新的。
    fn scroll_src(&mut self, src: &mut Src, by: isize) {
        self.settle(src);
        let h = self.area.1;
        let bottom = self.follow_start(src, h);
        let (at, mut k) = (self.top.unwrap_or(bottom), by.unsigned_abs());
        let at = if by < 0 {
            self.above(src, at, k)
        } else {
            let (mut i, mut off) = (at.0, at.1 as usize);
            while i < self.total() {
                let e = self.extent(src, i) as usize;
                if off + k < e {
                    off += k;
                    break;
                }
                k -= e.saturating_sub(off);
                i += 1;
                off = 0;
            }
            (i, off as u16)
        };
        let away = at < bottom;
        // 本来就在底部的、按着停住的，不算人回来了。
        if !away && by > 0 && !self.following() {
            self.saw();
        }
        self.top = Some(at).filter(|_| away);
        (self.still, self.eyed) = (false, 0);
        self.fresh &= self.top.is_some();
        if self.due > 0 {
            self.eyes_on(src, self.area.1 / 2);
        }
    }

    /// 停着的时候，末尾一条点开着的回报，标题在屏上的前 `most` 行里：人看的是它，记下它在第几行，上面再写多少都留在那里（见 [`View::eye`]）。
    /// 滚动以后只算上半截的；在下半截的，看的是它上面的，视口顶不动。
    #[lean]
    fn eyes_on(&mut self, src: &mut Src, most: u16) {
        // 已经翻过了它的不算。
        let Some((t, i)) = self.top.zip(self.ajar()).filter(#[cold] |(t, i)| t.0 <= *i) else { return };
        let first = 1 + (i > 0) as isize - t.1 as isize;
        let y = (t.0..i).try_fold(first, #[cold] |y, j| Some(y + self.extent(src, j) as isize).filter(#[cold] |&y| y <= most as isize));
        self.eyed = y.map_or(0, #[cold] |y| y.max(0) as u16);
    }

    /// 第 `idx` 条的这几步（0 是没有）占的行数变了：别的步一行都没变，只把它们各自所在的那一小段（相邻两个记号之间，几步）
    /// 重数一遍，后面的记号跟着挪。`total` 是原来一共几行，交回现在的；没有给就不管最后一个记号以后的。
    fn recount(&mut self, src: &mut Src, idx: u32, laid: &mut Laid, steps: [u16; 3], total: Option<usize>) -> usize {
        let (mut seen, mut sum) = (usize::MAX, total.unwrap_or(0) as isize);
        for step in steps {
            // 这一步在第 j 个记号后面。
            let j = laid.marks.partition_point(|m| m.aux & NO < step as u32).max(1) - 1;
            let next = laid.marks.get(j + 1).copied();
            if step == 0 || j == seen || next.is_none() && total.is_none() {
                continue;
            }
            seen = j;
            let (from, mut rows, mut meta) = (laid.marks[j], Vec::new(), Vec::new());
            let win = Win { rows: &mut rows, meta: &mut meta, at: 0, row: from.rows as usize, lo: 0, hi: 0, keep: 0 };
            let until = next.map_or((u32::MAX, 0), |m| (m.off, (m.aux >> 16) as u16));
            let mut st = self.out(win, &mut laid.subs, &mut laid.tab, self.items[idx as usize].open, until);
            self.steps(src, idx, &mut st, &mut Vec::new(), from, false);
            if let Some(k) = st.found {
                self.found = k as u16;
            }
            let moved = st.win.row as isize - next.map_or(sum, |m| m.rows as isize);
            laid.marks[j + 1..].iter_mut().for_each(|m| m.rows = (m.rows as isize + moved).clamp(0, UNK as isize - 1) as u16);
            sum += moved;
        }
        sum as usize
    }

    #[cold]
    #[inline(never)]
    fn pull_src(&mut self, src: &mut Src, g: &Geo, (x, y): (u16, i32), rows: u16, by: isize) {
        let Some((from, _)) = self.sel else { return };
        // 跟着最新的时候停在上一帧那里：手底下的字不能跑。
        if self.top.is_none() {
            self.top = self.at(0).map(|(i, k, _)| (i, if k == UNK { 0 } else { k + (i > 0) as u16 }));
            self.still = true;
        }
        let by = by + (y >= rows as i32) as isize - (y < self.covered() as i32) as isize;
        if by != 0 {
            self.scroll_src(src, by);
            self.paint(src, None, g, self.area, 0, &mut Line::new());
        }
        // 拖出去的，算到露着的头一行的开头、末一行的末尾。
        let (first, last) = (self.covered() as i32, rows as i32 - 1);
        let x = if y < first { 0 } else if y > last { UNK } else { x };
        if let Some(to) = self.pos(y.min(last).max(first) as u16, x) {
            self.sel = Some((from, to));
        }
    }

    /// 第 `idx` 条里的这几步（0 是没有）换了样子（点开、合上、后台命令的输出）：只重数它们，点开的那一步的全文读一遍（数它有几行）。
    /// 记号表不在手里、行数顶到了头的交回 false，调用方整段重数。
    fn redo(&mut self, src: &mut Src, idx: u32, steps: [u16; 3]) -> bool {
        let it = self.items[idx as usize];
        let Some(at) = self.cache.iter().position(|l| l.item == idx && l.stale == 0) else { return false };
        if it.h >= UNK / 2 || self.cache[at].marks.last().is_none_or(|m| m.rows >= UNK / 2) {
            return false;
        }
        let mut laid = self.cache.swap_remove(at);
        laid.rows.clear();
        laid.meta.clear();
        laid.solid = 0;
        // 点开着的不在这几步里：它里面的记号还作数。自动展开着的别的几步也一样，不然后台命令每来一截输出，都要把露着的长思考从头读一遍。
        if steps.contains(&it.open) {
            laid.subs.retain(#[cold] |m| m.kind & AUTO != 0 && !steps.contains(&((m.aux >> AUTO_AT) as u16)));
            laid.tab = Table::default();
        }
        laid.at = 0;
        let total = self.recount(src, idx, &mut laid, steps, Some(it.h as usize));
        // 顶到头了：末尾要写省略了几行，整段重排才数得出来。
        if total >= UNK as usize - 1 {
            return false;
        }
        self.items[idx as usize].h = total as u16;
        laid.subs.shrink_to_fit();
        self.cache.push(laid);
        true
    }

    #[cold]
    #[inline(never)]
    fn aim_src(&mut self, src: &mut Src, g: &Geo) {
        self.hand = true;
        self.cache.clear();
        // 屏幕上还是上一帧：点的照它认。
        let drawn = self.drawn.clone();
        self.paint(src, None, g, self.area, 0, &mut Line::new());
        self.drawn = drawn;
    }

    /// 正文区的第 `y` 行画的是什么（见 [`View::drawn`]）。
    pub fn at(&self, y: u16) -> Option<(u32, u16, u16)> {
        self.drawn.get(y as usize).copied()
    }

    /// 正文区的第 `y` 行画的是不是固定在顶上的那句话。
    pub fn pinned_at(&self, y: u16) -> bool {
        self.at(y).is_some_and(|d| (d.1, d.2) == (UNK, 1))
    }

    /// 点正文区的第 `y` 行、这一行内容的第 `x` 列（槽是负的，见 [`View::pinned_at`]）是点了哪一条里的什么（[`Meta::hit`]，固定的那句话是 1）；点了
    /// 没有用的没有。画着字的那几格才算，行首的记号、字中间的空格也是；展开以后，它里面字右边的空白、空行也算。
    #[cold]
    #[inline(never)]
    pub fn target(&self, y: u16, x: u16) -> Option<(u32, u16)> {
        let ((i, k, mut hit), x) = (self.at(y)?, x as i16 as i32);
        // 一行的字从第几列到第几列；槽里有记号的从记号起。
        let ink = |l: &Line, gut: u8| {
            let (lead, end) = (l.text.len() - l.text.trim_start_matches(' ').len(), text::width(l.text.trim_end_matches(' ')) as i32);
            if gut > 0 { (-2, if end > 0 { end } else { -1 }) } else { (lead as i32, end) }
        };
        if (k, hit) == (UNK, 1) {
            let (from, to) = ink(&self.pinned.1, G_DIM_BAR);
            return (from..to).contains(&x).then_some((i, 1));
        }
        // 不是步骤的里面，点得动的只有后台命令的回报、贴着长的字的话、别处来的话、添了和去掉了一件工具。
        let it = self.items.get(i as usize).filter(|it| (it.kind == Kind::Steps || matches!(it.kind, Kind::User | Kind::Preset) && hit > 0) && k != UNK)?;
        // 展开着、走完了的段：没铺底色的行，字右边的空白（没有字的行整行）收起整段（照旧版）。点开的一步铺着底色，整块是它。
        // 字有多宽看手里排好的这一行（画完这一帧以后走完的段不再变）。
        let steps = it.kind == Kind::Steps;
        let (done, open) = (steps && !self.running(i) && it.flags & (STAY | SINGLE) == 0, it.flags & EXPANDED != 0);
        let at = self.cache.iter().position(|l| l.item == i);
        if let Some((l, m)) = at.and_then(|at| self.row_at(at, k as usize)) {
            let (from, to) = if m.shade { (-2, self.width as i32 + 2) } else { ink(l, m.gut) };
            let blank = x >= to && !m.shade && open && (done || !steps);
            if !blank && !(from..to).contains(&x) {
                return None;
            }
            if blank {
                hit = 1;
            }
        }
        // 段刚收成一行、下一帧还没画：屏上还有它的步，点了不认。
        (hit == 1 || hit > 1 && (!done || open)).then_some((i, hit))
    }

    /// 正文区的第 `y` 行、这一行内容的第 `x` 列像不像能点的：点得开的一行、链接、带着 `/` 或者 `.` 的一截。只粗看，是的才值得细认
    ///（[`View::target`]、[`View::link`]、[`View::word`]，它们认得的这里都认得）：鼠标停在平常的字上时，那些代码不用载入。
    pub fn maybe(&self, y: u16, x: u16) -> bool {
        let Some((i, k, hit)) = self.at(y) else { return false };
        // 展开着的段点它空着的地方也有用，那是点过以后才有的，不再粗看。
        if hit > 0 {
            return true;
        }
        let Some(l) = self.cache.iter().find(|l| l.item == i) else { return false };
        let n = (k as usize).wrapping_sub(l.at as usize);
        let Some(row) = l.rows.get(n) else { return false };
        let b = text::fit(&row.text, x as usize).0;
        // 人说的话里的方括号，可能是一张图的名字。
        if self.items.get(i as usize).is_some_and(|it| it.kind == Kind::User) && row.text.bytes().any(|b| matches!(b, b'[' | b']')) {
            return true;
        }
        // 一级标题也有下划线。
        if row.spans.iter().find(|s| s.0 as usize > b).is_some_and(|s| s.1.attr & UNDER != 0 && s.1.role != Role::Heading) {
            return true;
        }
        // 从折开以前的那一行的开头数起，看到它所在的那一截完了为止。
        let top = l.rows[..=n].iter().rposition(|r| !r.joined).unwrap_or(0);
        let (mut on, mut like, mut was) = (false, false, ' ');
        for (m, r) in l.rows.iter().enumerate().skip(top) {
            if m > top && !r.joined {
                break;
            }
            for (at, c) in r.text.char_indices().filter(|c| c.0 >= r.lead as usize) {
                let end = path::cut(c);
                on |= m == n && at == b;
                like = !end && (like || c == '/' || was == '.');
                if on && (like || end) {
                    return like;
                }
                was = c;
            }
        }
        false
    }

    /// 正文区的第 `y` 行、这一行内容的第 `x` 列是链接的话，它的地址；不是的是空的。
    #[cold]
    #[inline(never)]
    pub fn link(&self, y: u16, x: u16) -> &str {
        let find = || {
            let (i, k, _) = self.at(y)?;
            let at = self.cache.iter().position(|l| l.item == i)?;
            let l = self.row_at(at, k as usize)?.0;
            let b = text::fit(&l.text, x as usize).0;
            let link = l.spans.iter().find(|s| s.0 as usize > b)?.1.link;
            self.cache[at].tab.links.get((link as usize).wrapping_sub(1))
        };
        find().map_or("", |l| l)
    }

    /// 点了正文区的第 `y` 行（从正文区顶上数）、这一行内容的第 `x` 列：概要行展开或收起整段，一步（后台命令的回报算一步）的哪一行
    /// 点开或合上这一步。
    /// 点的是上一帧画在这一行的东西（见 [`View::drawn`]）；被点的那一块的头一行留在原来的屏幕位置，除了正在跑的命令，和点开以后露不全的。
    #[cold]
    #[inline(never)]
    fn click_src(&mut self, src: &mut Src, y: u16, x: u16) {
        let Some((i, hit)) = self.target(y, x) else { return };
        let k = self.drawn[y as usize].1;
        // 固定在顶上的那句话：跳回它。
        if k == UNK {
            (self.top, self.eyed) = (Some((i, (i > 0) as u16)), 0);
            return;
        }
        let (Item { open: was, h, .. }, follow, fresh) = (self.items[i as usize], self.top.is_none(), self.fresh);
        if self.seg == Some(i) {
            self.free();
        }
        let it = &mut self.items[i as usize];
        match hit {
            1 => it.flags ^= EXPANDED,
            _ if opt::EXPAND.get() > 0 => self.flip(src, i, hit - 1),
            n => it.open = if it.open == n - 1 { 0 } else { n - 1 },
        }
        if self.due > 0 && hit > 1 && self.items[i as usize].open > 0 {
            self.lone(i);
        }
        // 被点的那一行在新的版面里是第几行：概要行总是头一行；一步的标题照步号找（它上面点开着的一步合上了，
        // 它的行号就变了），重数的时候顺路找。
        (self.seek, self.found) = (hit - 1, if hit == 1 { 0 } else { k });
        let Item { open, kind, .. } = self.items[i as usize];
        if hit == 1 || kind != Kind::Steps || !self.redo(src, i, [was.min(open), was.max(open), if was == open { hit - 1 } else { 0 }]) {
            self.touch(i, 2);
            self.lay(src, i, (k, self.area.1));
        }
        self.seek = 0;
        // 这一块在屏幕上的头一行（点的是预览、点开的内容时是标题那一行）留在原处：从它往上数这么多行，就是新的视口顶。
        // 点开的一整块露不全的，往上推到露出来（照旧版的 `body.rs`）；固定的那句话会盖住的，往下让。
        let mut y = self.drawn.iter().position(#[cold] |d| (d.0, d.2) == (i, hit)).unwrap_or(y as usize);
        self.area.1 = self.area.1.max(1);
        if hit > 1 && open == hit - 1 {
            let (at, h) = (self.lay(src, i, (self.found, self.area.1)), self.area.1 as usize);
            let l = &self.cache[at];
            y = y.min(h - l.meta.iter().skip((self.found - l.at) as usize).take(h).take_while(#[cold] |m| m.hit == hit).count());
        }
        self.top = Some((i, (i > 0) as u16 + self.found));
        self.scroll_src(src, -(y.max(self.lead() as usize) as isize));
        if follow && self.seg == Some(i) && open != 0 && open == hit - 1 && open == self.run_no {
            self.trail(src, i);
        }
        // 刚点开的，在哪一行都是在看它。
        if self.ajar() == Some(i) {
            self.eyes_on(src, self.area.1);
        }
        // 底下多出来的还没看过，和来了新的回答一样提示（照旧版）；合上的不算。
        self.fresh = (fresh || self.items[i as usize].h > h) && self.top.is_some();
        // 版面变了：下一帧画出来以前再点，点的是还没画的东西，不认（那一帧会重新记）。
        self.drawn.clear();
    }

    /// 设了自动展开思考的时候，点第 `i` 条的第 `no` 步：铺开着的收起，收着的铺开。收起的思考记在 `shut` 里；人点着铺开的，关掉这一项以后还开着。
    #[lean]
    fn flip(&mut self, src: &mut Src, i: u32, no: u16) {
        let auto = if self.items[i as usize].kind == Kind::Steps { self.nth(src, i, no as u32) } else { None };
        let auto = auto.filter(#[cold] |a| a.1).map(#[cold] |a| a.0);
        let it = &mut self.items[i as usize];
        let shown = it.open == no || auto.is_some_and(#[cold] |l| !self.shut.contains(&l));
        if !shown {
            it.open = no;
        } else if it.open == no {
            it.open = 0;
        }
        if let Some(l) = auto {
            // 展开着的手里没有它的预览。
            self.near.retain(#[cold] |s| (s.line, s.part) != (l, 0));
            self.shut.retain(#[cold] |&x| x != l);
            if shown {
                self.shut.push(l);
            }
        }
    }

    /// 把一行排好的内容接上缩进和槽，成屏幕上的一整行。
    fn compose(&self, g: &Geo, content: Option<(&Line, Meta)>, frame: usize, line: &mut Line) {
        geo::clear(line);
        let Some((l, m)) = content else { return };
        // 固定的那句话（竖线是暗的又铺着底色的只有它）从输入框的左边铺到右边；窄的窗口里，点开的一块也不铺出这个右边。照旧版。
        let (indent, cw) = if m.shade && m.gut == G_DIM_BAR { (0, g.box_w) } else { (g.indent, g.cw) };
        geo::pad(line, (g.box_x + indent) as usize, theme::TEXT);
        let bg = if m.shade { Bg::Shade } else { Bg::None };
        let gut = match m.gut {
            G_BAR => (opt::ICON_USER_BAR.char(), Sty::of(Role::UserBar)),
            G_SPIN => (words::nth_char(opt::ICON_SPINNER.text(tx::SPINNER), frame), theme::DIM),
            G_QUEUED => (opt::ICON_QUEUED.char(), theme::DIM),
            G_DIM_BAR => (opt::ICON_USER_BAR.char(), theme::DIM),
            _ => (' ', theme::TEXT),
        };
        line.mark(gut.0, Sty { bg, ..gut.1 });
        // 折在空白上的行，空白留在行末、会比宽度多出来：画的时候裁掉。铺底色的行字底下也铺（标题的字本身不带底色）。
        let (mut from, keep) = (0, l.text.trim_end_matches(' ').len());
        for &(end, sty) in &l.spans {
            let end = (end as usize).min(keep);
            line.push(&l.text[from.min(end)..end], if m.shade { Sty { bg, ..sty } } else { sty });
            from = end;
        }
        if m.shade {
            geo::pad(line, (cw + 2).min(g.box_w.saturating_sub(indent + 2)).saturating_sub(text::width(&l.text[..keep]) as u16) as usize, Sty { bg, ..theme::TEXT });
        }
    }

    /// 缓存里第 `at` 条的第 `k` 行（留着的那一截里有才有）。
    fn row_at(&self, at: usize, k: usize) -> Option<(&Line, Meta)> {
        let l = &self.cache[at];
        let k = k.checked_sub(l.at as usize)?;
        Some((l.rows.get(k)?, l.meta[k]))
    }

    /// 正文区的第 `y` 行画好了，再改样子：选中的字反色，鼠标底下能打开的路径加下划线，鼠标停在它那一块上的，暗的字亮一档。
    #[cold]
    #[inline(never)]
    fn tint(&self, g: &Geo, y: u16, line: &mut Line) {
        let Some((item, k, _)) = self.at(y) else { return };
        let Some((l, m)) = self.cache.iter().position(|l| l.item == item).and_then(|at| self.row_at(at, k as usize)) else { return };
        let (ends, attr) = if self.picked() { (self.ends(), REVERSE) } else { (self.mark, UNDER) };
        let ((x, y), all) = (chosen(ends, pos(item, k, 0), l), LIT * (self.over == Some((item, m.hit))) as u8);
        if x == y && all == 0 {
            return;
        }
        // 内容从槽后面开始，行末的空白没有画。
        let lead = text::fit(&line.text, (g.box_x + g.indent) as usize + 2).0;
        let keep = l.text.trim_end_matches(' ').len();
        // 预览左边的竖线、省略号和步骤之间的连接线是一根，不跟着亮，不然看着断成两截（照旧版）。
        let c = l.text.chars().next().unwrap_or(' ');
        let rail = if c == opt::ICON_STEP_LINE.char() || c == opt::ICON_OMITTED.char() { c.len_utf8() } else { 0 };
        line.over(lead + rail, lead + keep, all, 0);
        line.over(lead + x.min(keep), lead + y.min(keep), attr, 0);
    }

    /// 选中的两头，前面的在前。
    fn ends(&self) -> Option<(Pos, Pos)> {
        self.sel.map(|(a, b)| (a.min(b), a.max(b)))
    }

    /// 选中的字一截一截交给 `clip`。折下来的行接回去，不多出换行；行首的装饰、框线、行末的空格不带。手里没有的行一次排 [`PICK`] 行，
    /// 不在屏上的条目排完就放掉（排过的总在 `cache` 的末尾）。
    #[cold]
    #[inline(never)]
    fn copy_src(&mut self, src: &mut Src, clip: &mut Clip) {
        let Some((a, b)) = self.ends() else { return };
        let (mut i, mut k, held) = ((a >> 32) as u32, (a >> 16) as u16, self.cache.len());
        // 前面欠着的换行、折行处的空格：后面真有字了才写。
        let (mut any, mut owed) = (false, String::new());
        let mut give = #[cold] |all: &str, owed: &mut String| {
            let said = all.trim_end_matches(' ');
            if !said.is_empty() {
                if !any {
                    owed.clear();
                }
                any = true;
                owed.push_str(said);
                if !clip.put(owed) {
                    return false;
                }
                owed.clear();
            }
            owed.push_str(&all[said.len()..]);
            true
        };
        // 刚抄过的是这一条里第几段贴的字。
        let mut last = 0;
        while pos(i, k, 0) <= b && (i as usize) < self.items.len() {
            let h = self.extent(src, i);
            if k.saturating_add((i > 0) as u16) >= h {
                // 两条之间空一行。
                if h > 0 {
                    owed.push('\n');
                }
                self.cache.truncate(held);
                (i, k, last) = (i + 1, 0, 0);
                continue;
            }
            let at = self.cache.iter().position(|l| l.item == i).filter(|&at| self.row_at(at, k as usize).is_some());
            let at = at.unwrap_or_else(|| self.lay(src, i, (k, PICK)));
            let Some((l, _)) = self.row_at(at, k as usize) else { return };
            let (x, y) = chosen(self.ends(), pos(i, k, 0), l);
            k += 1;
            if l.lead == DECOR {
                continue;
            }
            if !l.joined {
                owed.truncate(owed.trim_end_matches(' ').len());
                owed.push('\n');
            }
            let it = self.items[i as usize];
            if it.kind != Kind::User {
                if !give(&l.text[x..y], &mut owed) {
                    return;
                }
                continue;
            }
            // 收着的贴的字，抄的是原文；它的名字折成了两行的只抄一次。
            let (mut from, mut runs, text) = (x, Vec::new(), l.text.clone());
            for &(end, sty) in &l.spans {
                let end = (end as usize).clamp(from, y);
                runs.push((from, end, sty.link as usize));
                from = end;
            }
            for (a, b, link) in runs {
                let s = &text[a..b];
                let mut go = true;
                if link == 0 {
                    go = give(s, &mut owed);
                } else if !s.is_empty() && link != last {
                    last = link;
                    parts(src, it.line, &mut self.buf, &mut #[cold] |k, _, p| {
                        go = k != 2 * link - 1 || give(p, &mut owed);
                        go && k < 2 * link
                    });
                }
                if !go {
                    return;
                }
            }
        }
    }

    /// 正文区的第 `y` 行、这一行内容的第 `x` 列；固定在顶上的那句话不是正文。没有字的行算上面一行字的末尾，末一条里字的右边也算到末尾，都照
    /// 上一帧画着的：AI 还在说的时候，以后再来的不算。
    #[cold]
    #[inline(never)]
    pub fn pos(&self, y: u16, x: u16) -> Option<Pos> {
        let top = self.covered();
        let (i, k, _) = self.at(y).filter(|_| y >= top)?;
        for up in (top..=y).rev() {
            let (i, k, _) = self.at(up)?;
            let l = self.cache.iter().position(|l| l.item == i).and_then(|at| self.row_at(at, k as usize));
            if let Some((l, _)) = l.filter(|(l, _)| l.lead != DECOR && !l.text.is_empty()) {
                let end = text::width(&l.text) as u16;
                let still = up == y && (x < end || i as usize + 1 < self.items.len());
                return Some(if still { pos(i, k, x) } else { pos(i, k, end) - 1 });
            }
        }
        // 上面没有画着字的：上一条的末尾。
        Some(if k != UNK { pos(i, k, x) } else { pos(i, 0, 0).saturating_sub(1) })
    }

    /// 正文区的第 `y` 行、这一行内容的第 `x` 列底下像路径的一截（折下来的行接着认），和它的头一格、末一格。人说的话里写着的一张图
    /// （`[图片 1]`）也算，交回的是它存在哪；文件收成的块也是。`place` 说在哪：日志第几行、占着哪几格，叫这个名字的图；名字空着的，贴的第几段。
    #[cold]
    #[inline(never)]
    pub fn word(&self, y: u16, x: u16, place: &dyn Fn((u32, Pos, Pos), &str, usize) -> Option<String>) -> Option<(String, Pos, Pos)> {
        let (i, k, _) = self.at(y)?;
        let laid = self.cache.iter().find(|l| l.item == i)?;
        let mut n = k.checked_sub(laid.at)? as usize;
        let row = laid.rows.get(n)?;
        // 折行空出来的右边没有字，不是下一行的那一截。
        let mut x = text::fit(&row.text, x as usize).0;
        let on = x;
        x = (x < row.text.len()).then(|| x.checked_sub(row.lead as usize)).flatten()?;
        // 贴的第几段收成的块上。数不下的（见 [`Chips::row`]）不认。
        let sty = row.spans.iter().find(|s| s.0 as usize > on)?.1;
        let fold = sty.link % u8::MAX;
        // 折开以前的一整行（手里有的），去掉装饰；`at` 是每一行从它的哪里起。
        while n > 0 && laid.rows[n].joined {
            n -= 1;
            x += laid.rows[n].text.len().saturating_sub(laid.rows[n].lead as usize);
        }
        let (top, mut all, mut at) = (n, String::new(), Vec::new());
        // 这一块从 `all` 的哪里到哪里：它可能折成了几行。
        let mut held = (usize::MAX, 0);
        while let Some(l) = laid.rows.get(n).filter(|l| n == top || l.joined) {
            let mut from = l.lead as usize;
            for &(end, sty) in &l.spans {
                let end = (end as usize).min(l.text.len());
                if fold > 0 && sty.link == fold && end > from {
                    held = (held.0.min(all.len() + from - l.lead as usize), all.len() + end - l.lead as usize);
                }
                from = from.max(end);
            }
            at.push(all.len());
            all.push_str(l.text.get(l.lead as usize..)?);
            n += 1;
        }
        let (mut a, mut z) = (0, all.len());
        for (i, c) in all.char_indices().filter(|c| path::cut(c.1)) {
            if i >= x {
                z = i;
                break;
            }
            a = i + c.len_utf8();
        }
        // 末尾的标点不算。
        while z > a && b",.;!?".contains(&all.as_bytes()[z - 1]) {
            z -= 1;
        }
        let ends = #[cold] |a: usize, z: usize| {
            let [first, end] = [a, z].map(#[cold] |b: usize| {
                let n = at.iter().rposition(|&s| s <= b).unwrap_or(0);
                let l = &laid.rows[top + n];
                pos(i, (top + n) as u16 + laid.at, text::width(&l.text[..l.lead as usize + b - at[n]]) as u16)
            });
            (first, end.saturating_sub(1))
        };
        let mut found = None;
        // 贴的长的字没有可以打开的，不去问：要找到它得把那句话从头读一遍。
        if let Some(it) = self.items.get(i as usize).filter(|it| it.kind == Kind::User && (sty.link == 0 || sty.attr & FILE > 0)) {
            let (from, to) = if fold > 0 { held } else { bracket(&all, x).unwrap_or_default() };
            if from < to {
                let name = if fold > 0 { "" } else { &all[from + 1..to - 1] };
                let (first, end) = ends(from, to);
                found = place((it.line, first, end), name, fold as usize);
            }
            if found.is_some() {
                (a, z) = (from, to);
            }
        }
        let (first, end) = ends(a, z);
        all.truncate(z);
        all.drain(..a);
        let is = found.is_some() || x < z && path::like(&all);
        is.then(|| (found.unwrap_or(all), first, end))
    }

    /// 上一帧里固定的那句话盖着顶上的几行。
    fn covered(&self) -> u16 {
        if self.at(0).is_some_and(|d| (d.1, d.2) == (UNK, 1)) { PIN_ROWS } else { 0 }
    }

    /// 画正文区：屏幕的第 `y0` 行起 `h` 行。`frame` 是转圈字走到第几格。
    fn draw_src(&mut self, src: &mut Src, scr: &mut Screen, g: &Geo, (y0, h): (u16, u16), frame: usize, line: &mut Line) {
        self.area = (y0, h);
        if self.width != g.cw {
            self.width = g.cw;
            self.relay(src);
        }
        // 正在写的、上一帧以后才写完的回答比视口高：停在它的开头（上面让出固定的那句话盖住的几行），不跟到底。画出来以前就清掉了的不算。
        if let Some(i) = self.items.iter().rposition(|it| it.kind == Kind::Reply).filter(|&i| opt::STOP_AT_TOP.get() != 0 && self.top.is_none() && end_of(&self.items[i]) == self.wrote && self.items[i].flags & SEEN == 0 && self.wrote >= self.floor) {
            let (i, gap, lead) = (i as u32, (i > 0) as u16, self.lead());
            if self.due > 0 && self.ajar().is_some() {
                // 点开了它下面的回报，正在看：不拉去开头，也算看过了。
                self.saw();
            } else if self.extent(src, i) > h + gap - lead {
                self.wrote = u32::MAX;
                // 接着说的，前半截自己就比视口高：早停过了，不再拉回开头。
                let it = self.items[i as usize];
                if it.n == 0 || self.sofar(src, i, end_of(&it) - 1).1 <= (h - lead) as usize {
                    self.top = Some(self.above(src, (i, gap), lead as usize));
                }
            }
        }
        if !self.live.texted {
            self.wrote = u32::MAX;
        }
        // 在 `shut` 前面：视口顶放好了，才看得出人在不在底部。
        if self.eyed > 0 {
            self.eye(src);
        }
        if self.stay != u32::MAX {
            self.shut(src, h);
        }
        // 收着的段里不画后台命令：字不留着，展开时再读。
        let mut stale = false;
        for k in 0..self.jobs.len() {
            let out = self.steps_out(self.jobs[k].item);
            let j = &mut self.jobs[k];
            if !out {
                (j.text, j.fresh) = (String::new(), false);
            }
            stale |= out && !j.fresh;
        }
        if stale {
            self.catch_up(src, g, (y0, h), frame, line);
        }
        self.paint(src, Some(scr), g, (y0, h), frame, line);
        for k in 0..self.jobs.len() {
            self.jobs[k].read = self.reading(src, k);
        }
    }

    /// 画出来的后台命令都要是现在的样子（人正在看着中间的除外）：一行一帧只能写一次（见 `Screen::changed`），所以先排一遍看哪几条
    /// 在屏上，旧的重排，没有旧的了才写。
    #[lean]
    fn catch_up(&mut self, src: &mut Src, g: &Geo, area: (u16, u16), frame: usize, line: &mut Line) {
        let mut stale = true;
        while stale {
            self.paint(src, None, g, area, frame, line);
            stale = false;
            // 重排了别的，`drawn` 就对不上了：先认出正在看着中间的那一条。
            let mid = (0..self.jobs.len()).find(|&k| self.jobs[k].read && self.reading(src, k));
            for k in (0..self.jobs.len()).rev() {
                if !self.jobs[k].fresh && self.on_screen(k) && mid != Some(k) {
                    self.renew(src, k);
                    stale = true;
                }
            }
            if self.eyed > 0 {
                self.eye(src);
            }
        }
    }

    /// [`View::draw_src`] 里排好、写到屏上的那一半；没有 `scr` 就只排，记下每一行画什么（`drawn`）。
    fn paint(&mut self, src: &mut Src, mut scr: Option<&mut Screen>, g: &Geo, (y0, h): (u16, u16), frame: usize, line: &mut Line) {
        self.settle(src);
        let mut bottom = self.follow_start(src, h);
        let (mut i, mut off) = match self.top {
            Some(t) if t < bottom || self.still => t,
            _ => {
                self.follow();
                // 回到了底部：换成最新的输出。
                if core::mem::take(&mut self.held) {
                    self.touch_seg();
                    bottom = self.follow_start(src, h);
                }
                bottom
            }
        };
        // 跟着底部时，输入框变矮露出来的是上面的几行（见 `room`）：从视口顶上往上数这么几行，各条把那一截先排好。
        let mut first = i;
        if self.top.is_none() {
            let (mut j, mut o, mut need) = (i, off, self.room);
            while need > 0 {
                let gap = (j > 0) as u16;
                let take = o.saturating_sub(gap).min(need);
                // 正文区是 0 行时，视口顶上的可能是末尾那行转圈字：它不在 `items` 里，没有要排的。
                if take > 0 && (j as usize) < self.items.len() {
                    // 视口顶上那一条连同视口里要的一起要（一条手里只留连着的一截）。
                    let more = if j == i { h + self.room } else { 0 };
                    self.lay(src, j, (o - gap - take, take + more));
                    first = j;
                }
                // 两条之间的空行也算一行。
                need -= take + (need > take && gap > 0) as u16;
                if need == 0 || j == 0 {
                    break;
                }
                j -= 1;
                o = self.extent(src, j);
            }
        }
        let pin = self.pin(src, i, off);
        self.spin.clear();
        self.drawn.clear();
        self.drawn.reserve_exact(h as usize);
        for y in 0..h {
            while i < self.total() && off >= self.extent(src, i) {
                i += 1;
                off = 0;
            }
            self.drawn.push((i, UNK, 0));
            if let Some(k) = pin.filter(|_| y < PIN_ROWS) {
                self.drawn[y as usize] = (k, UNK, 1 - y);
                // 固定的那句话、它下面空的一行：底下盖住的不排。
                let bar = Meta { gut: G_DIM_BAR, shade: true, ..Meta::default() };
                self.compose(g, (y == 0).then_some((&self.pinned.1, bar)), frame, line);
            } else if (i as usize) < self.items.len() {
                let gap = (i > 0) as u16;
                if off < gap {
                    self.compose(g, None, frame, line);
                    if self.due > 0 && i as usize >= self.end() {
                        self.joint(g, line);
                    }
                } else {
                    let at = self.lay(src, i, (off - gap, h + self.room - y));
                    let k = (off - gap) as usize;
                    let meta = self.row_at(at, k).map_or(Meta::default(), |c| c.1);
                    if meta.gut == G_SPIN {
                        self.spin.push((i, off - gap, y0 + y));
                    }
                    self.drawn[y as usize] = (i, off - gap, meta.hit);
                    self.compose(g, self.row_at(at, k), frame, line);
                }
            } else if self.own.is_some() && self.paint_own(g, (i, off, y0 + y), frame, line) {
            } else if i < self.total() && off == 1 {
                self.spin.push((i, 0, y0 + y));
                self.compose(g, Some((&Line::new(), Meta { gut: G_SPIN, ..Meta::default() })), frame, line);
            } else {
                self.compose(g, None, frame, line);
            }
            if let Some(scr) = &mut scr {
                if self.hand {
                    self.tint(g, y, line);
                }
                if self.bar.is_some() {
                    self.dress(src, g, y, line);
                }
                scr.line(y0 + y, line);
            }
            off += 1;
        }
        if scr.is_none() {
            return;
        }
        // 输入框变矮时正文区下面会露出来的几行（见 `room`）也排好：那一帧不用先读盘再画。
        let mut last = i;
        for y in h..h + self.room {
            while i < self.total() && off >= self.extent(src, i) {
                i += 1;
                off = 0;
            }
            if i as usize >= self.items.len() {
                break;
            }
            let gap = (i > 0) as u16;
            if off >= gap {
                self.lay(src, i, (off - gap, h + self.room - y));
            }
            (last, off) = (i, off + 1);
        }
        let seg = self.seg;
        let line = self.live.line;
        let said = self.items.iter().rposition(|it| self.live.texted && it.kind == Kind::Reply && end_of(it) == line).map(|i| i as u32);
        let shown = |item: u32| (first..=last).contains(&item) || Some(item) == seg || Some(item) == said;
        // 滚出视口的条目排好的行丢掉。进行中的段留着它的记号表（和至多一屏的行）：不然每一帧都得从头数一遍。
        // 正在收的回答也一样：每一帧都要数它现在有多高，手里那一截（[`Live::tail`]）跟着它的记号表走。
        // 别的条目，数它费事的（走完的段：概要要读几行日志；有不止一个记号的）留一个壳，挪到最后面（最近看的）。
        let mut k = 0;
        for _ in 0..self.cache.len() {
            let l = &mut self.cache[k];
            if shown(l.item) || l.rows.capacity() == 0 {
                k += 1;
                continue;
            }
            let mut l = self.cache.remove(k);
            if l.stale == 0 && (!l.sum.text.is_empty() || l.marks.len() + l.subs.len() > 1) {
                (l.rows, l.meta, l.at, l.tab) = (Vec::new(), Vec::new(), 0, Table::default());
                l.marks.shrink_to_fit();
                l.subs.shrink_to_fit();
                self.cache.push(l);
            }
        }
        // 壳只留最近的几个、记号一共不超过定数。
        let (mut n, mut marks) = (0, 0);
        for k in (0..self.cache.len()).rev() {
            let l = &self.cache[k];
            if shown(l.item) {
                continue;
            }
            n += 1;
            marks += l.marks.len() + l.subs.len();
            if n > SHELLS || marks > SHELL_MARKS || l.stale > 0 {
                self.cache.remove(k);
            }
        }
        if self.stay != u32::MAX {
            self.left(src);
        }
        // 最近排过的几步：回合在跑，或者手里有一个展开着的段（在视口里，或者留着壳：滚回来还要它）才留着。
        if !self.busy && !self.cache.iter().any(|l| self.items[l.item as usize].flags & (EXPANDED | STAY) != 0) {
            self.near = Vec::new();
        }
    }

    /// 段在走，回报还没有写进日志：先画成那一段的下一步，前面接一根线。
    #[lean]
    fn joint(&self, g: &Geo, line: &mut Line) {
        if self.end().checked_sub(1).is_some_and(#[cold] |i| self.running(i as u32)) {
            let (mut bar, mut buf) = (Line::new(), String::new());
            words::put(opt::ICON_STEP_LINE.char(), "", &mut buf);
            bar.push(&buf, theme::DIM);
            self.compose(g, Some((&bar, Meta::default())), 0, line);
        }
    }

    /// 屏上有转圈的。
    pub fn spinning(&self) -> bool {
        !self.spin.is_empty()
    }

    /// 快路径：只重画转圈的那几格，从屏幕第 `low` 行起被浮层盖着，不画。
    pub fn draw_spin(&self, scr: &mut Screen, g: &Geo, low: u16, frame: usize, line: &mut Line) {
        for &(item, k, y) in self.spin.iter().filter(|s| s.2 < low) {
            if self.own.is_some() && self.spin_own(scr, g, (item, k, y), frame, line) {
                continue;
            }
            match self.cache.iter().position(|l| l.item == item).map(|at| self.row_at(at, k as usize)) {
                Some(None) => continue,
                Some(content) => self.compose(g, content, frame, line),
                None => self.compose(g, Some((&Line::new(), Meta { gut: G_SPIN, ..Meta::default() })), frame, line),
            }
            scr.upto(y, line, Some(g.box_x + g.indent));
            // 停在上面的、选中的样子从图标起，碰不到这一格，这里没有算（见 [`View::tint`]），滚动条也是：下一次整帧画的时候重写这一行。
            if self.hand || self.bar.is_some() {
                scr.forget(y);
            }
        }
    }

    /// 上一轮里所有回答的原文（隔一个空行，首尾的空白不要），`/copy` 用。断在半路又接着说的两截直接相连。
    /// 长过 `max` 字节的不往下读，这时交回的也比它长。
    #[lean]
    fn answer_src(&mut self, src: &mut Src, max: usize) -> String {
        let mut out = String::new();
        let Some(last) = self.items.iter().rposition(|it| it.kind == Kind::Reply) else { return out };
        let from = self.items[..last].iter().rposition(|it| it.kind == Kind::Done).map_or(0, |i| i + 1);
        let live = if self.live.on { self.live.line } else { u32::MAX };
        // 直接相连的几截先攒在 `s` 里，到头了才去掉首尾的空白、接到 `out` 后面。
        let mut s = String::new();
        for k in from..=last {
            let it = self.items[k];
            if it.kind != Kind::Reply {
                continue;
            }
            if it.flags & AFTER_CUT == 0 {
                apart(&mut out, &mut s);
            }
            for l in it.line..=end_of(&it) {
                if l != live && !inked(src, l) {
                    continue;
                }
                let spot = if live == l { Spot::Saying } else { Spot::Field(l, "text") };
                // 首尾的空白不算长度，所以多读一块再说太长。
                let all = pour(src, &mut self.buf, spot, 0, &mut #[cold] |_, _, p| {
                    s.push_str(p);
                    out.len() + s.len() <= max + CHUNK
                });
                if !all {
                    return out + &s;
                }
            }
        }
        apart(&mut out, &mut s);
        out
    }
}

/// 说完的一段 `s` 接到 `out` 后面，隔一个空行。
#[cold]
fn apart(out: &mut String, s: &mut String) {
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(s.trim());
    s.clear();
}

/// 下面几个是给应用层用的薄转接：读日志经核心公开的接口。
fn with(v: &mut View, core: &Core, f: &mut dyn FnMut(&mut View, &mut Src)) {
    let log = core.log(v.sid);
    let mut kind = |i: u32| log.entries()[i as usize].kind;
    let mut part = #[inline(never)] |i: u32, off: u32, buf: &mut [u8], wait: bool| match wait {
        true => Some(log.read_part(i as usize, off as usize, buf)),
        false => log.read_now(log.entries()[i as usize].off + off as u64, buf, false),
    };
    let sid = v.sid;
    let mut live = |off: u32, buf: &mut [u8]| core.pending(sid, false, off as usize, buf);
    let mut said = |off: u32, buf: &mut [u8]| core.pending(sid, true, off as usize, buf);
    let (mut size, mut mark) = (|i: u32| log.line_len(i as usize) as u32, |i: u32, part: u16| log.part(i as usize, part));
    let mut call = #[inline(never)] |k: u16, f: &mut dyn FnMut(&str, &[u8])| core.pending_call(sid, k as usize - 1, f);
    // 还没有写进日志的（见 [`LATE`]）是回报。
    let mut bits = |i: u32| log.entries().get(i as usize).map_or((log::WOKE | log::JOB, 0), |e| (e.flags, e.n));
    let mut run = #[inline(never)] |buf: &mut Vec<u8>, out: &mut String| core.running_output(sid, buf, out);
    let mut job = #[inline(never)] |i: u32| core.job_running(sid, i);
    let mut job_out = |i: u32, buf: &mut Vec<u8>| job_tail(core, sid, i, buf);
    let mut late = #[inline(never)] |k: usize, full: bool| core.late(sid, k, full);
    let mut src = Src { len: log.len() as u32, rev: log.rev(), kept: log.kept(v.rev), busy: core.busy(sid), kind: &mut kind, size: &mut size, mark: &mut mark, bits: &mut bits, part: &mut part, held: (u32::MAX, Vec::new()), live: &mut live, said: &mut said, thought: core.pending_len(sid, false), call: &mut call, run: &mut run, bang: core.banging(sid), job: &mut job, job_out: &mut job_out, owes: core.owes(sid), late: &mut late };
    v.live.note(core.pending_len(sid, true));
    v.folding = core.folding(sid);
    if log.forked() {
        v.starts(log);
    }
    if v.rev != src.rev {
        v.sync(&mut src);
    }
    if v.own.is_some() || src.bang.is_some() {
        v.own(&mut src);
    }
    f(v, &mut src)
}

impl View {
    /// 用量。占了多少上下文是核心说的：换了模型以后，日志里最近的那个数是别的模型报的（见 [`Core::shown`]）。
    #[inline(always)] // 侧边栏每一轮都用：单独放着的话，多载入少用的一片
    pub fn used(&self, core: &Core) -> super::footer::Usage {
        let mut u = self.usage;
        core.shown(self.sid, &mut u.used);
        u
    }

    /// 说完的几个回合平均每秒输出多少 token；算不出来的是 0。
    #[cold]
    pub fn mean(&self) -> u64 {
        let (mut out, mut ms) = (0, 0);
        for s in self.stats.iter().filter(#[cold] |s| s.rate > 0) {
            let n = (s.tokens - s.input) as u64;
            (out, ms) = (out + n, ms + n * 1000 / s.rate as u64);
        }
        (out * 1000).checked_div(ms).unwrap_or(0)
    }

    /// 日志收下到第几行。
    pub fn lines(&self) -> u32 {
        self.seen
    }

    pub fn sync_core(&mut self, core: &Core) {
        with(self, core, &mut |v, s| v.sync(s));
    }

    pub fn draw(&mut self, core: &Core, scr: &mut Screen, g: &Geo, area: (u16, u16), frame: usize, line: &mut Line) {
        with(self, core, &mut |v, s| v.draw_src(s, scr, g, area, frame, line));
    }

    pub fn scroll(&mut self, core: &Core, by: isize) {
        with(self, core, &mut |v, s| v.scroll_src(s, by));
    }

    /// 人说的几句在日志文件里从哪起、是第几行、多长；撤回了的没有，定时触发、后台命令的回报、别的会话发来的不算，同 [`View::pin`]。从哪起往上挪了三位，
    /// 最低的两位是它的 `flags` 里 [`log::SHELL`] 那两位：说的话在哪一格看它（见 [`log::said_in`]）；第三位是 1 的，里面有贴的长的字。
    #[lean]
    pub fn said(&self, core: &Core) -> Vec<(u64, u32, u32)> {
        let (log, mut out) = (core.log(self.sid), Vec::new());
        for it in &self.items {
            if it.kind == Kind::User && let Some(e) = log.entries().get(it.line as usize).filter(#[cold] |e| e.flags & (log::WOKE | log::PEER) == 0) {
                let marks = (log::pasted(e.flags, e.n) & log::PASTED != 0) as u64 * 4 | (e.flags & log::SHELL) as u64 >> 3;
                out.push((e.off << 3 | marks, it.line, log.line_len(it.line as usize) as u32));
            }
        }
        out
    }

    /// 最近的 `n` 句人说的话在日志的第几行，老的在前；哪些算见 [`View::said`]。
    #[cold]
    #[inline(never)]
    pub fn lately(&self, core: &Core, n: usize) -> Vec<u32> {
        let log = core.log(self.sid).entries();
        let mine = #[cold] |it: &&Item| it.kind == Kind::User && log.get(it.line as usize).is_some_and(#[cold] |e| e.flags & (log::WOKE | log::PEER) == 0);
        let mut all: Vec<u32> = self.items.iter().rev().filter(mine).take(n).map(#[cold] |it| it.line).collect();
        all.reverse();
        all
    }

    /// 日志第 `line` 行里人说的话的头一行，见 [`View::opens`]。
    #[cold]
    pub fn opening(&mut self, core: &Core, line: u32, width: usize) -> Option<String> {
        let mut said = None;
        with(self, core, &mut #[cold] |v, s| said = v.opens(s, line, width));
        said
    }

    /// 跳到日志第 `line` 行的那句话：它到正文的顶上，从它起不满一屏的停在底部。没有这一句的交回 false。
    #[cold]
    pub fn jump(&mut self, core: &Core, line: u32) -> bool {
        let Some(i) = self.items.iter().position(#[cold] |it| it.kind == Kind::User && it.line == line) else { return false };
        self.top = Some((i as u32, (i > 0) as u16));
        self.scroll(core, 0);
        true
    }

    /// 视口停在哪里：顶上那一条从日志的第几行起、是哪一种，露着的头一行是它的第几行；跟着最新的是 `None`。点开着的重读以后是收着的，只记到它的开头。
    #[cold]
    pub fn place(&self) -> Option<Place> {
        let (i, k) = self.top.filter(|_| !self.still)?;
        let it = self.items.get(i as usize)?;
        let open = it.open > 0 || !self.shut.is_empty() || it.flags & EXPANDED != 0 && (it.kind != Kind::Steps || self.kept == 0);
        Some((it.line, it.kind as u8, if open { k.min((i > 0) as u16) } else { k }))
    }

    /// 刚重读的会话停回 [`View::place`] 说的地方，那一条没有了的跟着最新的。先照窗口现在的宽排：第一次画的时候才知道宽的话，只会停在那一条的开头。
    #[cold]
    pub fn park_at(&mut self, core: &Core, g: &Geo, (line, kind, k): Place) {
        let Some(i) = self.items.iter().position(|it| (it.line, it.kind as u8) == (line, kind)) else { return };
        self.width = g.cw;
        with(self, core, &mut |v, s| v.relay(s));
        self.top = Some((i as u32, k));
    }

    /// 头一次动鼠标：手里排好的行没有记链接的地址，放掉重排，和改了窗口大小一样。
    #[cold]
    pub fn aim(&mut self, core: &Core, g: &Geo) {
        with(self, core, &mut |v, s| v.aim_src(s, g));
    }

    /// 点的是画着 `at` 的那一行（见 [`View::at`]）；它不在屏上了的，点它那一步的另一行，再没有就不算。
    #[cold]
    #[inline(never)]
    pub fn click(&mut self, core: &Core, at: (u32, u16, u16), x: u16) {
        let same = |d: &(u32, u16, u16)| (d.0, d.2) == (at.0, at.2) && at.2 > 1;
        if let Some(y) = self.drawn.iter().position(|&d| d == at).or_else(|| self.drawn.iter().position(same)) {
            with(self, core, &mut |v, s| v.click_src(s, y as u16, x));
        }
    }

    /// 按着拖：选到正文区的第 `y` 行、内容的第 `x` 列，画面先滚 `by` 行；拖出了正文区露着的 `rows` 行，就往那边再滚一行。
    #[cold]
    pub fn pull(&mut self, core: &Core, g: &Geo, at: (u16, i32), rows: u16, by: isize) {
        with(self, core, &mut |v, s| v.pull_src(s, g, at, rows, by));
    }

    /// 选中的字，见 [`View::copy_src`]。
    pub fn copy(&mut self, core: &Core, clip: &mut Clip) {
        with(self, core, &mut |v, s| v.copy_src(s, clip));
    }

    /// 日志第 `row` 行那句话里贴的第 `n` 段（从 1 数）是一个文件，它的路径。
    #[cold]
    #[inline(never)]
    pub fn filed(&mut self, core: &Core, row: u32, n: usize) -> String {
        let mut path = String::new();
        with(self, core, &mut #[cold] |_, s| {
            parts(s, row, &mut Vec::new(), &mut #[cold] |k, _, p| {
                path.push_str(if k == 2 * n - 1 { p } else { "" });
                k < 2 * n
            });
        });
        fmt::unquoted(&path).into()
    }

    #[cold]
    pub fn answer(&mut self, core: &Core, max: usize) -> String {
        let mut out = String::new();
        with(self, core, &mut |v, s| out = v.answer_src(s, max));
        out
    }

    /// 最后做的是压缩（`/undo` 先撤它）。
    pub fn folded(&self) -> bool {
        self.items.iter().rfind(|it| it.kind != Kind::Preset).is_some_and(|it| it.kind == Kind::Compact)
    }

    /// PgUp、PgDn 滚几行。
    pub fn page(&self) -> isize {
        let h = self.area.1 as isize;
        // 固定的那句话盖住的几行翻过去还看得到。
        (h * opt::PAGE_PERCENT.get() as isize / 100).min(h - self.lead() as isize).max(1)
    }

    /// 配置变了：预览几行、制表符多宽都可能不一样了。
    pub fn stale(&mut self, core: &Core) {
        with(self, core, &mut |v, s| v.relay(s));
    }
}

mod bang;
pub mod bar;
pub mod phone;
mod strip;
use strip::Strip;

#[cfg(test)]
#[path = "timeline_tests.rs"]
mod tests;
