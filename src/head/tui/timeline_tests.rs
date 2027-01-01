use super::*;
use super::super::md_table::LOOK;
use crate::base::disk;
use crate::base::fsx::test_dir;
use crate::core::ASKED;
use crate::core::acp::ToolKind;
use crate::core::log::Measure;
use crate::testkit::Enc;
use std::collections::HashMap;

/// [`opt::previews`] 里思考、命令各预览几行。
const THOUGHT: usize = 15;
const PREVIEW: usize = 10;

/// [`opt::config`]，预览的行数照 [`opt::previews`]。
fn previewed(lines: &[(&str, &str)]) -> Vec<crate::base::opt::Bad> {
    let bad = opt::config(lines);
    core::mem::forget(opt::previews());
    bad
}

/// 一次请求的用量：输入、输出、缓存命中。
fn spent(input: u64, output: u64, cache_read: u64) -> log::Usage {
    log::Usage { input, output, cache_read, ..Default::default() }
}

/// 同 [`spent`]，输入一个 token 一分钱。
fn paid(input: u64, output: u64, cache_read: u64, unit: &str) -> log::Usage {
    let mut u = spent(input, output, cache_read);
    u.cost.n = input * 10_000_000_000;
    u.cost.unit[..unit.len()].copy_from_slice(unit.as_bytes());
    u
}

/// 界面上写的花费。
fn owed(v: &View) -> String {
    let mut out = String::new();
    v.cost.put("", &mut out);
    out
}

/// 假的日志：几行 JSON。
struct Log(Vec<String>, bool, u32);

thread_local! {
    /// 界面一次向日志要过的最大的一块。
    static BIGGEST: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// 索引重建以后，日志的前多少行还作数（见 [`Src::kept`]）：平常当作一行都不作数，从头建。
    static KEPT: core::cell::Cell<u32> = const { core::cell::Cell::new(0) };
    /// 核心那边正在收的思考（转义着的原文，[`think`] 往里加）：点开正在想的那一步时界面向核心读它。
    static PENDING: core::cell::RefCell<String> = const { core::cell::RefCell::new(String::new()) };
    /// 核心那边正在收的几个调用：名字、参数（转义着的原文）。[`call`]、[`args`] 往里加。
    static CALLS: core::cell::RefCell<Vec<(String, Vec<u8>)>> = const { core::cell::RefCell::new(Vec::new()) };
    /// 每一行核心数出来的（[`meta`]），数过的不再数：测试里一行有几百 kB。
    static METAS: core::cell::RefCell<HashMap<(usize, usize, Vec<u8>), log::Meta>> = core::cell::RefCell::new(HashMap::new());
    /// 核心那边正在收的回答（转义着的原文，[`say`] 往里加）。
    static SAID: core::cell::RefCell<String> = const { core::cell::RefCell::new(String::new()) };
    /// 这个线程里界面向核心读正在收的回答读了多少字节。
    static SAID_BYTES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// 这个线程里一共读过几行日志。
    static READS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// 这个线程里一共从日志读了多少字节。
    static BYTES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// 每一行日志各读了几次、多少字节（[`tally`] 清零、取数）。
    static PER_LINE: core::cell::RefCell<Vec<(usize, usize)>> = const { core::cell::RefCell::new(Vec::new()) };
    /// 向核心读正在收的思考、回答读了几次、多少字节（核心那边是读盘上的日志文件，[`tally`] 记在 [`LIVE`] 这一「行」）。
    static LIVE_READS: core::cell::Cell<(usize, usize)> = const { core::cell::Cell::new((0, 0)) };
    /// 核心那边正在跑的命令到现在的输出（[`tool_up`] 往里加），和界面向核心读过它几次。
    static RUN: core::cell::RefCell<String> = const { core::cell::RefCell::new(String::new()) };
    static RUN_READS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// 向核心读过几次正在收的调用。
    static CALL_READS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// 后台命令：启动的结果在日志的哪一行，和它的输出文件。
    static JOBS: core::cell::RefCell<Vec<(u32, File)>> = const { core::cell::RefCell::new(Vec::new()) };
    /// 结束了、回报还没有交给模型的后台命令：编号，回报的原文。
    static OWED: core::cell::RefCell<Vec<(u32, String)>> = const { core::cell::RefCell::new(Vec::new()) };
    /// 界面读过几次后台命令的输出文件，其中几次是结束了的。
    static JOB_READS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    static ENDED_READS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// 固定的那句话读过几次、一次最多读多少字节；`COLD` 是日志都不在内存里，不等硬盘就读不到。
    static HEADS: core::cell::Cell<(usize, usize)> = const { core::cell::Cell::new((0, 0)) };
    static COLD: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    /// 不等硬盘读的时候，一行只剩开头这么多字节（日志在外面被截短了）。
    static TORN: core::cell::Cell<usize> = const { core::cell::Cell::new(usize::MAX) };
    /// 再读这么多次，后面的就都读不到了（还排着的一行没有写成，队列里不再有它）。
    static LEFT: core::cell::Cell<usize> = const { core::cell::Cell::new(usize::MAX) };
}

/// 一条后台命令的输出文件：写了什么、命令还在不在跑、文件还在不在。
#[derive(Clone)]
struct File {
    out: String,
    runs: bool,
    here: bool,
}

/// 核心 `shell::show`、`Shell::recent` 那样：最后 4096 字节，从一个字的开头起，有二进制的不交；交回前面是不是还有。
fn recent(p: &str, out: &mut String) -> bool {
    let from = (p.len().saturating_sub(4096)..).find(|&i| p.is_char_boundary(i)).unwrap_or(0);
    if !p[from..].contains('\0') {
        out.push_str(&p[from..]);
    }
    p.len() > 4096
}

/// 一条调用的更新。照真的核心：开始跑的时候（带 `title`）输出从空的起，跑着时的一截输出（只带 `text`）核心留着，
/// 界面要画的时候来读它的最后 4 kB。交回界面说要不要重画。
fn tool_up(v: &mut View, id: &str, status: ToolStatus, title: Option<&str>, delta: Option<&str>, text: Option<&str>) -> bool {
    match (status, title, delta, text) {
        (ToolStatus::InProgress, Some(_), ..) => RUN.set(String::new()),
        (ToolStatus::InProgress, None, None, Some(t)) => RUN.with_borrow_mut(|p| p.push_str(t)),
        (ToolStatus::InProgress, None, Some(d), _) => CALLS.with_borrow_mut(|c| c.last_mut().unwrap().1.extend(esc(d).bytes())),
        _ => {}
    }
    v.update(&Update::ToolCallUpdate { id, status, title, raw_input: None, delta, text }).0
}

/// 模型想了一截：核心那边记下原文，再发更新。
fn think(v: &mut View, text: &str) {
    if v.live.thought.len == 0 {
        PENDING.set(String::new());
    }
    PENDING.with_borrow_mut(|p| p.push_str(&esc(text)));
    v.update(&Update::AgentThoughtChunk { text });
}

/// 同上，用时停在 0.0s：机器忙的时候，画出来以前就可能过了一百毫秒，所以把开始的时刻挪到一小时以后。
fn think_held(v: &mut View, text: &str) {
    think(v, text);
    v.live.t0 += 3_600_000;
}

/// 模型开始写一个调用，`raw` 是它的参数已经到了的那一截。
fn call(v: &mut View, id: &str, name: &str, raw: &str) {
    CALLS.with_borrow_mut(|c| {
        if v.live.calls == 0 {
            c.clear();
        }
        c.push((name.into(), esc(raw).into()));
    });
    v.update(&Update::ToolCall { id, name, title: "", kind: ToolKind::Other, raw_input: raw });
}

/// [`tally`] 里正在收的思考、回答那一项的行号。
const LIVE: usize = usize::MAX;

/// 做一件事，交回这期间每一行日志各读了（几次，多少字节）；没读过的行不在里面。
fn tally<R>(f: impl FnOnce() -> R) -> (R, Vec<(usize, usize, usize)>) {
    PER_LINE.with_borrow_mut(|p| p.clear());
    LIVE_READS.set((0, 0));
    let r = f();
    let mut t: Vec<_> = PER_LINE.with_borrow(|p| p.iter().enumerate().filter(|(_, c)| c.0 > 0).map(|(i, c)| (i, c.0, c.1)).collect());
    let (n, bytes) = LIVE_READS.get();
    if n > 0 {
        t.push((LIVE, n, bytes));
    }
    (r, t)
}

fn bytes_of(t: &[(usize, usize, usize)]) -> usize {
    t.iter().map(|l| l.2).sum()
}

/// 核心数这一行数出来的（界面用的是里面的 `flags`、`n`、`parts`）：用的就是真的那一份代码。
fn meta<R>(line: &str, f: impl FnOnce(&log::Meta) -> R) -> R {
    let b = line.as_bytes();
    let ends = [&b[..b.len().min(64)], &b[b.len().saturating_sub(64)..]].concat();
    METAS.with_borrow_mut(|m| {
        f(m.entry((b.as_ptr() as usize, b.len(), ends)).or_insert_with(|| {
            let mut e = Enc::meter(false);
            e.start(log::kind_of(b));
            e.feed(b);
            e.end().unwrap_or_default()
        }))
    })
}

/// 核心的索引给这一行记的几位和调用的个数；换预设的一行是 [`log::PRESET`]，合好的最早几轮是 [`log::EARLY`]，说给人听的是 [`log::NOTE`]，接着做的
/// 是 [`log::RESUME`]，图写成的文字是 [`log::DESCRIBED`]，派出了子代理的是 [`log::AGENT`]。
fn bits_of(line: &str) -> (u8, u16) {
    match () {
        _ if line.starts_with(r#"{"k":"preset""#) => (0, log::PRESET),
        _ if line.starts_with(r#"{"k":"early""#) || line.starts_with(r#"{"k":"spent""#) => (0, log::EARLY),
        _ if line.starts_with(r#"{"k":"note""#) => (0, log::NOTE),
        _ if line.starts_with(r#"{"k":"resume""#) => (0, log::RESUME),
        _ if line.starts_with(r#"{"k":"described""#) => (0, log::DESCRIBED),
        _ if line.starts_with(log::SENT) => (log::AGENT, 1),
        _ => meta(line, |m| (m.flags, m.n)),
    }
}

impl Log {
    fn with<R>(&self, f: impl FnOnce(&mut Src) -> R) -> R {
        // 没有收口的是坏行，照核心的索引另记一种。
        let mut kind = |i: u32| match self.0[i as usize].as_bytes() {
            l @ ([] | [.., b'}']) => log::kind_of(l),
            _ => log::BAD,
        };
        let mut part = |i: u32, off: u32, buf: &mut [u8], wait: bool| {
            if !wait {
                HEADS.set((HEADS.get().0 + 1, HEADS.get().1.max(buf.len())));
                let n = TORN.get().saturating_sub(off as usize).min(buf.len());
                buf[..n].copy_from_slice(&self.0[i as usize].as_bytes()[off as usize..][..n]);
                return (!COLD.get()).then_some(n);
            }
            let left = LEFT.get();
            if left == 0 {
                return Some(0);
            }
            LEFT.set(left - (left < usize::MAX) as usize);
            // 一行从头读起算读了一次；读了多少字节也记着。
            READS.set(READS.get() + (off == 0) as usize);
            BIGGEST.set(BIGGEST.get().max(buf.len()));
            let line = &self.0[i as usize].as_bytes()[off as usize..];
            let n = line.len().min(buf.len());
            buf[..n].copy_from_slice(&line[..n]);
            BYTES.set(BYTES.get() + n);
            PER_LINE.with_borrow_mut(|p| {
                p.resize(p.len().max(i as usize + 1), (0, 0));
                p[i as usize] = (p[i as usize].0 + 1, p[i as usize].1 + n);
            });
            Some(n)
        };
        let mut size = |i: u32| self.0[i as usize].len() as u32;
        // 照核心的 `Log::part`。
        let mut mark = |i: u32, part: u16| meta(&self.0[i as usize], |m| m.parts.iter().rfind(|p| p.1 <= part).copied().unwrap_or((0, 0)));
        let mut call = |k: u16, f: &mut dyn FnMut(&str, &[u8])| {
            CALL_READS.set(CALL_READS.get() + 1);
            CALLS.with_borrow(|c| c.get(k as usize - 1).into_iter().for_each(|c| f(&c.0, &c.1)))
        };
        let mut bits = |i: u32| self.0.get(i as usize).map_or((log::WOKE | log::JOB, 0), |l| bits_of(l));
        fn read(p: &str, off: u32, buf: &mut [u8]) -> usize {
            let rest = &p.as_bytes()[(off as usize).min(p.len())..];
            let n = rest.len().min(buf.len());
            buf[..n].copy_from_slice(&rest[..n]);
            n
        }
        let mut live = |off: u32, buf: &mut [u8]| {
            let n = PENDING.with_borrow(|p| read(p, off, buf));
            let (k, b) = LIVE_READS.get();
            LIVE_READS.set((k + 1, b + n));
            n
        };
        let mut said = |off: u32, buf: &mut [u8]| {
            let n = SAID.with_borrow(|p| read(p, off, buf));
            SAID_BYTES.set(SAID_BYTES.get() + n);
            let (k, b) = LIVE_READS.get();
            LIVE_READS.set((k + 1, b + n));
            n
        };
        let mut run = |_: &mut Vec<u8>, out: &mut String| {
            RUN_READS.set(RUN_READS.get() + 1);
            RUN.with_borrow(|p| recent(p, out))
        };
        let file = |i: u32| JOBS.with_borrow(|j| j.iter().find(|j| j.0 == i).map(|j| j.1.clone()));
        // 编号是启动的先后，从 1 数。
        let mut job = |i: u32| JOBS.with_borrow(|j| j.iter().position(|j| j.0 == i && j.1.runs).map(|n| n as u32 + 1));
        let mut job_out = |i: u32, _: &mut Vec<u8>| {
            let mut out = String::new();
            JOB_READS.set(JOB_READS.get() + 1);
            let f = file(i)?;
            ENDED_READS.set(ENDED_READS.get() + !f.runs as usize);
            let more = (f.here || f.runs).then(|| recent(&f.out, &mut out))?;
            Some(from_line(out, more))
        };
        // 没有要全文的，全文是空的：子代理的报告就是这样。
        let bare = |raw: &str| raw.find("\"text\":\"").map(|at| at + 8).and_then(|at| raw[at..].find("\",\"").map(|n| [&raw[..at], &raw[at + n..]].concat()));
        let mut late = |k: usize, full: bool| OWED.with_borrow(|l| l.get(k).map(|(n, raw)| (*n, if full { raw.clone() } else { bare(raw).unwrap() }.into_bytes())));
        f(&mut Src { len: self.0.len() as u32, rev: self.2, kept: KEPT.get(), busy: self.1, kind: &mut kind, size: &mut size, mark: &mut mark, bits: &mut bits, part: &mut part, held: (u32::MAX, Vec::new()), live: &mut live, said: &mut said, thought: PENDING.with_borrow(|p| p.len()) as u32, call: &mut call, run: &mut run, bang: None, job: &mut job, job_out: &mut job_out, owes: OWED.with_borrow(|l| !l.is_empty()), late: &mut late })
    }
}

/// 模型说了一截：核心那边记下原文（照真的核心，画帧前记一处对得上的偏移，见 [`Live::note`]），再发更新。
fn say(v: &mut View, text: &str) {
    SAID.with_borrow_mut(|p| p.push_str(&esc(text)));
    v.update(&Update::AgentMessageChunk { text });
    v.live.note(SAID.with_borrow(|p| p.len()) as u32);
}

/// 画一帧，交回屏幕上每一行的文字。
fn screen(v: &mut View, log: &Log, w: u16, h: u16) -> Vec<String> {
    log.with(|s| painted(v, s, &Geo::flush(w, h + 5), h))
}

impl View {
    /// 同 [`screen`]，画的是真的核心里的会话，版面也照真的：宽度和画面上的不一样，视口会重排。紧凑版缩进的不要。
    pub fn rows(&mut self, core: &Core, w: u16, h: u16) -> Vec<String> {
        let mut rows = Vec::new();
        let g = Geo::of(w, h + 5);
        with(self, core, &mut |v, s| rows = painted(v, s, &g, h));
        if w < opt::COMPACT_BELOW.get() as u16 {
            let lead = " ".repeat(g.indent as usize);
            rows.iter_mut().for_each(|r| *r = r.strip_prefix(&*lead).unwrap_or(r).to_owned());
        }
        rows
    }

    /// 末尾有没有正在画的自己运行的命令。
    pub fn has_own(&self) -> bool {
        self.own.is_some()
    }

    /// 清过屏：以前的不画，重开以后又画出来。
    pub fn cleared(&self) -> bool {
        self.floor > 0
    }

    /// 清屏的界线照 `was` 的。
    pub fn floored(&mut self, was: &View) {
        self.floor = was.floor;
    }

    /// 索引里的每一条，不看点没点开、有多高。
    pub fn outline(&self) -> Vec<String> {
        self.items.iter().map(|i| format!("{}+{} {}", if i.line >= LATE { format!("迟{}", i.line - LATE) } else { i.line.to_string() }, if i.kind == Kind::Done { 0 } else { i.n }, i.kind as u8)).collect()
    }
}

fn painted(v: &mut View, s: &mut Src, g: &Geo, h: u16) -> Vec<String> {
    let mut scr = Screen::default();
    scr.reset(g.w, h);
    v.sync(s);
    // 同 [`with`]。
    if v.own.is_some() || s.bang.is_some() {
        v.own(s);
    }
    v.draw_src(s, &mut scr, g, (0, h), 0, &mut Line::new());
    rows_of(&scr, h)
}

/// 屏幕上每一行的文字。
fn rows_of(scr: &Screen, h: u16) -> Vec<String> {
    let mut rows = vec![String::new(); h as usize];
    let bytes = String::from_utf8(scr.pending().to_vec()).unwrap();
    let (mut y, mut it) = (0, bytes.chars().peekable());
    while let Some(c) = it.next() {
        if c != '\x1b' {
            rows[y].push(c);
            continue;
        }
        it.next();
        let mut params = String::new();
        let last = loop {
            let c = it.next().unwrap();
            if ('\x40'..='\x7e').contains(&c) {
                break c;
            }
            params.push(c);
        };
        if last == 'H' {
            y = params.split(';').next().unwrap().parse::<usize>().unwrap() - 1;
        }
    }
    // 60 列是紧凑版：正文从第 1 列起。
    rows.iter().map(|r| r.strip_prefix(' ').unwrap_or(r).trim_end().to_string()).collect()
}

fn shown(v: &mut View, log: &Log) -> String {
    screen(v, log, 60, 30).join("\n").trim_end().to_string()
}

const USER: &str = r#"{"k":"user","text":"你好\n第二行😀","at":1000}"#;
const ASK: &str = r#"{"k":"assistant","reasoning":"先想\n再想","calls":[{"id":"c1","name":"shell","args":"{\"description\":\"列目录\",\"command\":\"ls -la\\necho 完\"}"},{"id":"c2","name":"view","args":"{\"path\":\"/w/图.png\"}"}],"usage":{"input":1000,"output":200,"cache_read":680,"cache_write":0},"model":"供应/模型","first":500,"ms":2500,"at":4000}"#;
const TOOL1: &str = r#"{"k":"tool","id":"c1","name":"shell","ok":true,"output":"a.txt\n\u001b[31mb.txt\u001b[0m\n","at":5000}"#;
const TOOL2: &str = r#"{"k":"tool","id":"c2","name":"view","ok":false,"output":"No such file.","at":5100}"#;
const ANSWER: &str = r#"{"k":"assistant","text":"\n好了。\n","usage":{"input":1300,"output":100,"cache_read":1000,"cache_write":0},"model":"供应/模型","first":100,"ms":1100,"at":6400}"#;
const END: &str = r#"{"k":"end","reason":"completed","at":6500}"#;

fn whole() -> Log {
    Log([USER, ASK, TOOL1, TOOL2, ANSWER, END].iter().map(|s| s.to_string()).collect(), false, 0)
}

fn done_line() -> String {
    // 结束时刻照本地时区写，这里只对后半截。
    " · 供应/模型 · 5.5s · 2.6k(C73%) · 100 tok/s".to_string()
}

/// 命令运行时插的话落在调用和结果中间（旧版写的）：每一步还是有它自己的结果，话画在这一段后面。
#[test]
fn a_message_between_a_call_and_its_results_leaves_the_steps_whole() {
    let between = r#"{"k":"user","text":"先停一下😀","at":4500}"#;
    let log = |lines: &[&str]| Log(lines.iter().map(|s| s.to_string()).collect(), false, 0);
    let (plain, first, second) = (whole(), log(&[USER, ASK, between, TOOL1, TOOL2, ANSWER, END]), log(&[USER, ASK, TOOL1, between, TOOL2, ANSWER, END]));
    for open in [false, true] {
        let draw = |log: &Log| {
            let doc = whole_doc(log, &|v: &mut View| v.items[1].flags |= if open { EXPANDED } else { 0 });
            doc.into_iter().filter(|l| !l.is_empty()).collect::<Vec<_>>()
        };
        let (want, got) = (draw(&plain), [draw(&first), draw(&second)]);
        for got in got {
            let at = got.iter().position(|l| l.contains("先停一下😀")).unwrap();
            assert!(got[at + 2].contains("好了。"), "{got:#?}");
            // 这句话上下各有一行只有竖线的。
            assert_eq!([&got[..at - 1], &got[at + 2..]].concat(), want);
        }
    }
}

/// 段尾那条回答想完以后又写了字、调了命令：命令归后面一段，跑了多久都不算在这一段里。
#[test]
fn a_segment_ends_when_the_thinking_does() {
    let said = r#"{"k":"assistant","reasoning":"再想想","text":"先说一句😀","calls":[{"id":"c3","name":"shell","args":"{\"command\":\"sleep 60\"}"}],"first":100,"ms":1100,"at":6400}"#;
    let row = |at: u32| {
        let slow = format!(r#"{{"k":"tool","id":"c3","name":"shell","ok":true,"output":"完了😀","at":{at}}}"#);
        let log = Log([USER, ASK, TOOL1, TOOL2, said, &slow, ANSWER, END].iter().map(|s| s.to_string()).collect(), false, 0);
        whole_doc(&log, &|_| {}).into_iter().find(|l| l.contains("2 thoughts")).unwrap()
    };
    assert_eq!([row(6500), row(66_500)], ["  列目录 · 1 tool · 2 thoughts · 1 err · 3s"; 2]);
}

/// 平均速度照每个回合出了多少字来算，不是几个速度的平均；没有量到速度的回合不算。
#[test]
fn the_mean_speed_weighs_every_turn_by_what_it_wrote() {
    let mut v = View::new(SessionId(0));
    assert_eq!(v.mean(), 0);
    let mut turn = |out: u32, rate: u16| {
        v.stats.push(Stat { tokens: 5000 + out, input: 5000, rate, ..Stat::default() });
        v.mean()
    };
    assert_eq!([turn(900, 0), turn(1000, 100), turn(3000, 50), turn(0, 9)], [0, 100, 57, 57]);
}

#[test]
fn a_finished_turn_from_the_log() {
    let _shown = opt::previews();
    let log = whole();
    let mut v = View::new(SessionId(0));
    let text = shown(&mut v, &log);
    let want = "┃\n┃ 你好\n┃ 第二行😀\n┃\n\n  列目录 · 1 tool · 1 thought · 1 err · 3s\n\n  好了。\n\n  ▣ ";
    assert!(text.starts_with(want), "{text}");
    assert!(text.ends_with(&done_line()), "{text}");
    assert_eq!(v.items.len(), 4);
    assert_eq!((v.usage.input, v.usage.output, v.usage.cache, v.usage.used), (2300, 300, 1680, 1400));
    // 点概要行展开：一步一步列出来，概要下面、步与步之间一根线；出错的一步是 ✗
    log.with(|s| v.click_src(s, 5, 0));
    let text = shown(&mut v, &log);
    let steps = "  列目录 · 1 tool · 1 thought · 1 err · 3s\n  │\n  ✳ 已思考 · 0.1s · 4\n  │ 先想\n  │ 再想\n  │\n  $ 列目录\n  │ ls -la\n  │ echo 完\n  │\n  ✗ 查看 · /w/图.png\n\n  好了。";
    assert!(text.contains(steps), "{text}");
    // 点开命令那一步：命令、空行、输出（颜色转义去掉），铺底色的块
    let y = screen(&mut v, &log, 60, 30).iter().position(|r| r.contains("$ 列目录")).unwrap();
    log.with(|s| v.click_src(s, y as u16, 0));
    let text = shown(&mut v, &log);
    assert!(text.contains("  $ 列目录\n\n    ls -la\n    echo 完\n\n    a.txt\n    b.txt\n\n  │\n  ✗ 查看"), "{text}");
    // 再点概要行收起
    log.with(|s| v.click_src(s, 5, 0));
    assert!(shown(&mut v, &log).starts_with(want));
}

/// 点开的一步：标题行和铺开的内容同在一块底色里（照旧版），每一行的底色都从槽铺到内容宽再往右两格；转着圈的标题也一样。
#[test]
fn an_opened_step_shades_its_title_row_with_the_block() {
    shaded_block_spans_the_content(&whole(), "列目录");
}

/// 说明以空格结尾（模型写的）：标题行的底色照样铺到和下面的块一样宽。
#[test]
fn a_title_ending_in_spaces_is_shaded_as_wide_as_its_block() {
    let mut log = whole();
    assert!(log.0[1].contains(r#"\"description\":\"列目录\""#));
    log.0[1] = log.0[1].replace(r#"\"description\":\"列目录\""#, r#"\"description\":\"列目录，结尾是空格   \""#);
    shaded_block_spans_the_content(&log, "列目录，结尾是空格");
}

fn shaded_block_spans_the_content(log: &Log, name: &str) {
    for (w, think) in [(60u16, false), (60, true), (120, true), (14, true)] {
        let mut v = View::new(SessionId(0));
        screen(&mut v, log, w, 30);
        // 概要行、那一步的标题在正文区的第几行：照上一帧画的认（思考是第 1 步，命令是第 2 步）。
        let y = |v: &mut View, hit: u16| v.drawn.iter().position(|d| d.0 == 1 && d.2 == hit).unwrap() as u16;
        let sum = y(&mut v, 1);
        log.with(|s| v.click_src(s, sum, 0));
        screen(&mut v, log, w, 30);
        let title = y(&mut v, if think { 2 } else { 3 });
        log.with(|s| v.click_src(s, title, 0));
        screen(&mut v, log, w, 30);
        let g = Geo::flush(w, 35);
        let l = &v.cache[v.cache.iter().position(|l| l.item == 1).unwrap()];
        let shaded: Vec<usize> = (0..l.rows.len()).filter(|&k| l.meta[k].shade).collect();
        assert!(shaded.len() >= 4 && l.rows[shaded[0]].text.contains(if think { "已思考" } else { name }), "{w} {think} {sum} {title} {:?}", l.rows.iter().map(|r| &r.text).collect::<Vec<_>>());
        // 连着的一块：标题、空行、内容、空行
        assert_eq!(shaded.last().unwrap() - shaded[0] + 1, shaded.len());
        for &k in &shaded {
            for gut in [0, G_SPIN] {
                let mut line = Line::new();
                v.compose(&g, Some((&l.rows[k], Meta { gut, ..l.meta[k] })), 0, &mut line);
                let lead = (g.box_x + g.indent) as usize;
                assert!(line.spans.iter().all(|&(end, sty)| (end as usize <= lead) == (sty.bg == Bg::None)), "第 {k} 行 {:?}", line);
                // 比字宽出两格，窄的窗口里到输入框的右边为止（和固定的那句话一样）。
                let right = (lead + g.cw as usize + 4).min((g.box_x + g.box_w) as usize);
                assert_eq!(text::width(&line.text), right, "{w} 第 {k} 行 {:?}", line.text);
            }
        }
    }
}

/// 一次请求照一件一件的更新收下来，每来一件画一帧；写进日志以后的画面和从日志重新打开的一样（用时除外：一个是收的时候
/// 记的，一个是照原文长度分的）。
#[test]
fn every_frame_of_a_streamed_request_is_drawn_and_lands_as_the_log_reads() {
    let _shown = opt::previews();
    let untimed = |s: String| {
        let mut out = String::new();
        s.lines().for_each(|l| out.push_str(&if l.contains("思考") || l.contains("Thought") || l.contains(" thought") { l.chars().filter(|c| !c.is_ascii_digit()).collect::<String>() } else { l.to_string() }.replace("s\n", "\n")));
        out
    };
    let usage = r#""usage":{"input":1,"output":1,"cache_read":0,"cache_write":0},"model":"m","first":1,"ms":2,"at":6400}"#;
    let one = r#"{"id":"d1","name":"shell","args":"{\"description\":\"再列一次，结尾是中文\",\"command\":\"ls 目录😀\"}"}"#;
    // 前面有没有跑过命令 × 有没有思考 × 说不说话 × 有没有调用、调用在话的前面、后面，还是在思考前面。
    for (before, thought, said, called) in (0..32).map(|k| (k % 2 == 1, k / 2 % 2 == 1, k / 4 % 2 == 1, k / 8)) {
        let name = format!("前面有命令 {before}、思考 {thought}、说话 {said}、调用 {called}");
        if !thought && !said && called == 0 {
            continue;
        }
        let mut log = Log(vec![USER.to_string()], true, 0);
        if before {
            log.0.extend([ASK, TOOL1, TOOL2].map(String::from));
        }
        let mut v = View::new(SessionId(0));
        SAID.with_borrow_mut(|p| p.clear());
        shown(&mut v, &log);
        let (mut line, mut fields) = (String::from(r#"{"k":"assistant","#), String::new());
        let ask = |v: &mut View, log: &Log| {
            call(v, "2/d1", "shell", "{\"description\":\"再列一次，结尾是中文\",\"command\":\"ls 目录😀\"}");
            shown(v, log);
        };
        if called == 3 {
            ask(&mut v, &log);
        }
        if thought {
            for t in ["想一想，", "\n结尾是表情😀"] {
                think(&mut v, t);
                shown(&mut v, &log);
            }
            fields.push_str(r#""reasoning":"想一想，\n结尾是表情😀","#);
        }
        if called == 1 {
            ask(&mut v, &log);
        }
        if said {
            for t in ["\n", "好", "了，结尾是中文"] {
                say(&mut v, t);
                let text = shown(&mut v, &log);
                assert!(t == "\n" || text.contains("\n  好"), "{name}：{text}");
            }
            fields.push_str(r#""text":"\n好了，结尾是中文","#);
        }
        if called == 2 {
            ask(&mut v, &log);
        }
        if called > 0 {
            fields.push_str(&format!(r#""calls":[{one}],"#));
        }
        line.push_str(&fields);
        line.push_str(usage);
        let before = shown(&mut v, &log);
        log.0.push(line);
        v.update(&Update::TurnMeta { model: "m", ms: 2, usage: spent(1, 1, 0), first_ms: 1 });
        if called > 0 {
            assert!(before.contains("⠋ $ 再列一次，结尾是中文\n"), "{name}：{before}");
            tool_up(&mut v, "2/d1", ToolStatus::InProgress, Some("再列一次，结尾是中文"), None, None);
        }
        for step in 0..3 {
            let live = shown(&mut v, &log);
            let mut fresh = View::new(SessionId(0));
            assert_eq!(untimed(live), untimed(shown(&mut fresh, &log)), "{name}，第 {step} 步");
            match step {
                0 if called > 0 => {
                    log.0.push(r#"{"k":"tool","id":"d1","name":"shell","ok":true,"output":"好","at":7000}"#.into());
                    tool_up(&mut v, "2/d1", ToolStatus::Completed, None, None, Some("好"));
                }
                1 => {
                    log.0.push(END.to_string());
                    log.1 = false;
                    v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
                }
                _ => {}
            }
        }
    }
}

/// 参数还在写的一步：标题写工具的显示名称，不露内部的名字；命令的说明一写出来就用它，和跑着时一样。认不得的工具写原名。
#[test]
fn a_call_being_written_is_titled_by_what_it_does() {
    let _back = super::super::opt::Back;
    let title = |name: &str, args: &str| {
        let (log, mut v) = (Log(vec![USER.to_string()], true, 0), View::new(SessionId(0)));
        shown(&mut v, &log);
        call(&mut v, "1/c1", name, args);
        let text = shown(&mut v, &log);
        text.lines().find(|l| l.starts_with('⠋')).unwrap().chars().skip(4).collect::<String>()
    };
    let half = r#"{"command":"ls","timeout_ms":1"#;
    for (lang, want) in [("zh", ["准备执行命令", "准备查看", "准备定时触发", "准备 100%_@新工具"]), ("en", ["Preparing to run", "Preparing to view", "Preparing to schedule", "Preparing 100%_@新工具"])] {
        assert_eq!(super::super::opt::config(&[("ui.language", lang)]), []);
        for (name, want) in ["shell", "view", "schedule_wakeup", "100%_@新工具"].into_iter().zip(want) {
            assert_eq!([title(name, ""), title(name, half)], [want; 2], "{name}");
        }
        assert_eq!(title("shell", r#"{"description":"列出文"#), "列出文");
        assert_eq!(title("shell", r#"{"description":"列出文件 100%😀","command":"ls"#), "列出文件 100%😀");
        assert_eq!(title("shell", r#"{"command":"ls","description":"列出\n文件"#), "列出 文件");
        assert_eq!([title("shell", r#"{"description":""#), title("shell", r#"{"description":"","command":"ls"#)], [want[0]; 2]);
        // 别的工具的说明、路径写出来了也还是「准备」：写完以前不知道它是不是全了。
        assert_eq!([title("view", r#"{"path":"/w/a"#), title("schedule_wakeup", r#"{"reason":"等 CI"#)], [want[1], want[2]]);
    }
}

/// 末尾只有转圈字的那一行，只在一轮开头、AI 还什么都没有给出来时才有；头一步、头一个字正好落在它那一行上。日志
/// 一行行变长的，和照这时的日志从头建的（切走再切回）一样。
/// 上次退出时没有做完、自己接着做的一轮。
const HALT: &str = r#"{"k":"end","reason":"restarted","at":6450}"#;
const GO_ON: &str = r#"{"k":"resume","at":600000}"#;

/// 接着做的一轮没有人的话，用时从接着做的时候算起；旧版写的没有 `resume` 那一行，从那一次请求算起。下一轮照旧从人的话算起。
#[test]
fn a_turn_that_goes_on_by_itself_is_timed_from_where_it_goes_on() {
    let after = [r#"{"k":"assistant","text":"接着说完了，结尾是中文","usage":{"input":1300,"output":100,"cache_read":1000,"cache_write":0},"model":"m","first":100,"ms":1100,"at":604000}"#, r#"{"k":"end","reason":"completed","at":604200}"#];
    let next = [r#"{"k":"user","text":"再问😀","at":700000}"#, r#"{"k":"assistant","text":"再答","usage":{"input":10,"output":1,"cache_read":0,"cache_write":0},"model":"m","first":1,"ms":2,"at":702000}"#, r#"{"k":"end","reason":"completed","at":703000}"#];
    for (go_on, took) in [(Some(GO_ON), "4.2s"), (None, "1.3s")] {
        let half = asst("说到一半");
        let rows = [USER, &half, HALT].into_iter().chain(go_on).chain(after).chain(next);
        let log = Log(rows.map(str::to_string).collect(), false, 0);
        // 一行一行来的和一次读完的一样。
        let (mut v, mut whole) = (View::new(SessionId(0)), View::new(SessionId(0)));
        for n in 1..=log.0.len() {
            shown(&mut v, &Log(log.0[..n].to_vec(), false, 0));
        }
        let text = shown(&mut v, &log);
        assert_eq!(text, shown(&mut whole, &log));
        let ends: Vec<_> = text.lines().filter(|l| l.contains("▣ ")).map(|l| l.split(" · ").nth(2).unwrap_or("停下")).collect();
        assert_eq!(ends, ["停下", took, "3.0s"], "{text}");
    }
}

#[test]
fn only_the_beginning_of_a_turn_has_a_row_that_just_turns() {
    let said = |more: &str| format!(r#"{{"k":"user","text":"插一句，结尾是中文😀"{more},"at":7000}}"#);
    let (stopped, preset) = (r#"{"k":"end","reason":"interrupted","at":7100}"#, r#"{"k":"preset","preset":"bare"}"#);
    let (compact, half) = (r#"{"k":"compact","upto":1,"trigger":"auto","list":1,"summary":"摘要😀","before":9000,"after":300,"at":7000}"#, asst("说到一半，结尾是中文"));
    let thought = r#"{"k":"assistant","reasoning":"只想了一半😀","usage":{"input":1,"output":1,"cache_read":0,"cache_write":0},"model":"m","first":1,"ms":2,"at":6400}"#;
    let (job, woke, cut) = (said(r#","job":"j1""#), said(r#","woke":"t1","pace":"fixed""#), said(r#","cut":true"#));
    for (name, rows) in [
        ("平常的一轮", vec![(USER, true), (ASK, false), (TOOL1, false), (TOOL2, false), (ANSWER, false), (END, false), (USER, true)]),
        ("开口以前插话、压缩", vec![(USER, true), (&*said(""), true), (compact, true), (ASK, false)]),
        ("中途插话、压缩、后台命令的回报", vec![(USER, true), (ASK, false), (TOOL1, false), (TOOL2, false), (&job, false), (&said(""), false), (compact, false), (&job, false)]),
        ("断了接着说", vec![(USER, true), (&half, false), (&cut, false)]),
        ("只想了一半", vec![(USER, true), (thought, false), (&said(""), false)]),
        ("回报、循环开的一轮", vec![(USER, true), (ANSWER, false), (END, false), (&job, true), (ANSWER, false), (END, false), (&woke, true), (ANSWER, false)]),
        ("上次没有做完的接着做", vec![(USER, true), (&half, false), (HALT, false), (GO_ON, true), (ANSWER, false), (END, false), (USER, true)]),
        ("什么都没给就停了，压缩、换预设", vec![(USER, true), (stopped, false), (compact, false), (preset, false), (USER, true)]),
    ] {
        let (mut log, mut v) = (Log(Vec::new(), true, 0), View::new(SessionId(0)));
        for (k, (row, want)) in rows.into_iter().enumerate() {
            log.0.push(row.to_string());
            let mut again = View::new(SessionId(0));
            let text = shown(&mut v, &log);
            assert_eq!((text.ends_with("\n\n⠋"), v.waiting()), (want, want), "{name} 第 {k} 行：{text}");
            assert_eq!(text, shown(&mut again, &log), "{name} 第 {k} 行");
            // 停下来等压缩的时候没有；压完了、不压了，还没有出过字的又有。
            v.folding = true;
            assert_eq!(shown(&mut v, &log), text.trim_end_matches("\n\n⠋"), "{name} 第 {k} 行，正在压缩");
            v.folding = false;
            if want {
                let (at, rows) = (text.lines().count(), [(true, "⠋ ✳ 思考中"), (false, "  开口")]);
                for (thinks, first) in rows {
                    let mut v = View::new(SessionId(0));
                    shown(&mut v, &log);
                    if thinks { think(&mut v, "想😀") } else { say(&mut v, "开口，结尾是中文") }
                    let text = shown(&mut v, &log);
                    assert!(text.lines().nth(at - 1).unwrap().starts_with(first), "{name} 第 {k} 行：{text}");
                    SAID.with_borrow_mut(|p| p.clear());
                    PENDING.with_borrow_mut(|p| p.clear());
                }
            }
        }
        // 没有在跑的，哪里都没有。
        log.1 = false;
        assert!(!shown(&mut v, &log).ends_with('⠋'), "{name}");
    }
}

#[test]
fn live_updates_draw_the_same_as_the_log_afterwards() {
    let _shown = opt::previews();
    let mut log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    assert!(shown(&mut v, &log).ends_with("┃\n\n⠋"), "等第一个字：空一行、一行只有转圈字");
    let up = tool_up;
    think_held(&mut v, "先想\n");
    think(&mut v, "再想");
    let text = shown(&mut v, &log);
    assert!(text.contains("\n\n⠋ ✳ 思考中 · 0.0s · 4\n  │ 先想\n  │ 再想"), "{text}");
    call(&mut v, "1/c1", "shell", "");
    up(&mut v, "1/c1", ToolStatus::InProgress, None, Some("{\"description\":\"列目录\",\"command\":\"ls -la\\nec"), None);
    let text = shown(&mut v, &log);
    assert!(text.contains("  ✳ 已思考 · 0.0s · 4\n  │ 先想\n  │ 再想\n  │\n⠋ $ 列目录\n  │ ls -la\n  │ ec"), "{text}");
    up(&mut v, "1/c1", ToolStatus::InProgress, None, Some("ho 完\"}"), None);
    call(&mut v, "1/c2", "view", "{\"path\":\"/w/图.png\"}");
    // 回答写进日志了，头一个调用开始跑
    log.0.push(ASK.to_string());
    v.update(&Update::TurnMeta { model: "供应/模型", ms: 2500, usage: spent(1000, 200, 680), first_ms: 500 });
    up(&mut v, "1/c1", ToolStatus::InProgress, Some("列目录"), None, None);
    let text = shown(&mut v, &log);
    assert!(text.contains("⠋ $ 列目录\n  │ ls -la\n  │ echo 完\n  │\n· ⚙ 查看 · /w/图.png"), "{text}");
    // 跑着时出了输出：前台命令不预览输出，照旧是命令的预览，这两截更新也不用重画
    let out: String = (1..=12).map(|i| format!("第{i}行\n")).collect();
    assert!(!up(&mut v, "1/c1", ToolStatus::InProgress, None, None, Some(&out[..40])));
    assert!(!up(&mut v, "1/c1", ToolStatus::InProgress, None, None, Some(&out[40..])));
    let text = shown(&mut v, &log);
    assert!(text.contains("⠋ $ 列目录\n  │ ls -la\n  │ echo 完\n  │\n· ⚙ 查看 · /w/图.png") && !text.contains("第12行"), "{text}");
    log.0.push(TOOL1.to_string());
    up(&mut v, "1/c1", ToolStatus::Completed, None, None, Some("a.txt"));
    log.0.push(TOOL2.to_string());
    up(&mut v, "1/c2", ToolStatus::InProgress, Some("view"), None, None);
    up(&mut v, "1/c2", ToolStatus::Failed, None, None, Some("No such file."));
    let text = shown(&mut v, &log);
    assert!(text.contains("  $ 列目录\n  │ ls -la\n  │ echo 完\n  │\n  ✗ 查看 · /w/图.png") && text.ends_with("图.png"), "步与步之间末尾没有单独的转圈字：{text}");
    // 第二次回答：开口说话，段收成一行概要
    say(&mut v, "\n好");
    let text = shown(&mut v, &log);
    assert!(text.ends_with("  列目录 · 1 tool · 1 thought · 1 err · 3s\n\n  好"), "{text}");
    say(&mut v, "了。\n");
    log.0.push(ANSWER.to_string());
    v.update(&Update::TurnMeta { model: "供应/模型", ms: 1100, usage: spent(1300, 100, 1000), first_ms: 100 });
    log.0.push(END.to_string());
    log.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
    let live = shown(&mut v, &log);
    let mut fresh = View::new(SessionId(0));
    assert_eq!(live, shown(&mut fresh, &log));
    assert!(live.ends_with(&done_line()), "{live}");
    assert_eq!((v.usage.input, v.usage.cache), (fresh.usage.input, fresh.usage.cache));
}

/// 密文夹在字和用量中间，比字长得多：思考用了多久还是照字分，和没有密文的一样。
#[test]
fn a_sealed_thought_does_not_change_how_long_each_part_took() {
    let seal = "密文😀".repeat(3000);
    for line in [ASK.to_string(), ASK.replace(r#""calls":["#, r#""text":"先看看😀","calls":["#), ANSWER.replace(r#""text""#, r#""reasoning":"想了\n一会儿😀","text""#)] {
        let kept = line.replace(r#","usage""#, &format!(r#","kept":{{"family":"openai-responses","items":[{{"encrypted_content":"{seal}","id":"rs_1","reasoning":7}}]}},"usage""#));
        let [plain, sealed] = [line, kept].map(|line| {
            // 还在跑的画着每一步，跑完的收成一行概要。
            let (going, over) = (Log(vec![USER.to_string(), line.clone()], true, 0), Log(vec![USER.to_string(), line, END.to_string()], false, 0));
            [going, over].map(|log| shown(&mut View::new(SessionId(0)), &log))
        });
        assert!(["已思考 · 0.1s", "Thought for 1s"].iter().any(|t| plain[0].contains(t)), "{}", plain[0]);
        assert_eq!(sealed, plain);
    }
}

/// 思考是摘要的一条回答，用量前面写着的。
const SUMMED: &str = r#","kept":{"family":"openai-responses","items":[]},"summarized":true,"usage""#;

/// 摘要里的标题写在「思考中」「已思考」的位置，换成最近的一个；几行预览里没有它，点开的全文里有。原样的思考里那样写的只是加粗。
#[test]
fn a_title_in_a_summary_names_the_step() {
    let said = "**先看目录😀**\n\n要看几个文件。\n\n**再数行数**\n\n现在数";
    let landed = |said: &str, summary: bool| {
        let line = ASK.replace("先想\\n再想", &esc(said)).replace(r#","usage""#, if summary { SUMMED } else { r#","usage""# });
        Log(vec![USER.to_string(), line], true, 0)
    };
    let mut log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    shown(&mut v, &log);
    let (a, b) = said.split_at(said.find("再数").unwrap());
    v.update(&Update::Summary);
    think_held(&mut v, a);
    let text = shown(&mut v, &log);
    assert!(text.ends_with("⠋ ✳ 先看目录😀 · 0.0s · 17\n  │ 要看几个文件。"), "{text}");
    think(&mut v, b);
    let text = shown(&mut v, &log);
    let rows = "\n  │ 要看几个文件。\n  │\n  │ 现在数";
    assert!(text.ends_with(&format!("⠋ ✳ 再数行数 · 0.0s · 26{rows}")), "{text}");
    // 宽度变了、写进日志以后、重开以后都一样；窄的截标题，用时留着。
    let narrow = screen(&mut v, &log, 24, 20).join("\n");
    assert!(narrow.contains("⠋ ✳ 再数… · 0.0s · 26"), "{narrow}");
    call(&mut v, "1/c1", "shell", "");
    log.0 = landed(said, true).0;
    v.update(&Update::TurnMeta { model: "供应/模型", ms: 2500, usage: spent(1000, 200, 680), first_ms: 500 });
    let past = format!("  ✳ 再数行数 · 0.6s · 26{rows}\n");
    assert!(shown(&mut v, &log).contains(&past), "{}", shown(&mut v, &log));
    let mut fresh = View::new(SessionId(0));
    let text = shown(&mut fresh, &log);
    assert!(text.contains("  ✳ 再数行数 · ") && text.contains(rows) && !text.contains("**"), "{text}");
    let y = screen(&mut fresh, &log, 60, 30).iter().position(|r| r.contains("再数行数")).unwrap();
    log.with(|s| fresh.click_src(s, y as u16, 0));
    let text = shown(&mut fresh, &log);
    assert!(text.contains("先看目录😀") && text.matches("再数行数").count() == 2, "{text}");
    // 标题在很长的一段最前面；标题自己很长。
    let long = format!("**{}**\n\n{}", "很长的标题".repeat(20), "一行正文，结尾是表情😀\n".repeat(2000));
    let (log, mut v) = (landed(&long, true), View::new(SessionId(0)));
    let text = shown(&mut v, &log);
    assert!(text.lines().any(|l| l.starts_with("  ✳ 很长的标题很长的标题") && l.ends_with("… · 2.0s · 24.1k")), "{text}");
    // 标题里只有控制字符的，和没有一样。
    let (log, mut v) = (landed("**\x1b[31m**\n\n字", true), View::new(SessionId(0)));
    assert!(shown(&mut v, &log).contains("  ✳ 已思考 · "), "{}", shown(&mut v, &log));
    // 不是摘要的。
    let (log, mut v) = (landed(said, false), View::new(SessionId(0)));
    let text = shown(&mut v, &log);
    assert!(text.contains("  ✳ 已思考 · ") && text.contains("│ **再数行数**"), "{text}");
}

/// 对方不报用量的，结束行当场就写着是哪个模型，不画出 0 来，和重开以后的一样。
#[test]
fn a_turn_without_usage_still_says_which_model() {
    let mut log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    say(&mut v, "好了😀");
    log.0.push(r#"{"k":"assistant","text":"好了😀","usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"供应/模型","first":100,"ms":1100,"at":6400}"#.into());
    v.update(&Update::TurnMeta { model: "供应/模型", ms: 1100, usage: spent(0, 0, 0), first_ms: 100 });
    log.0.push(END.to_string());
    log.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
    let live = shown(&mut v, &log);
    assert_eq!(live, shown(&mut View::new(SessionId(0)), &log));
    assert!(live.ends_with(" · 供应/模型 · 5.5s"), "{live}");
}

/// 同一回合里有的请求报用量、有的不报：不报的那几秒不算进速度，当场和重开以后都一样。
#[test]
fn a_request_without_usage_does_not_slow_the_turn_down() {
    let mut log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    for (text, output) in [("先说一半😀", 200), ("再说完了", 0)] {
        say(&mut v, text);
        log.0.push(format!(
            r#"{{"k":"assistant","text":"{text}","usage":{{"input":{output},"output":{output},"cache_read":0,"cache_write":0}},"model":"供应/模型","first":100,"ms":2100,"at":6400}}"#
        ));
        v.update(&Update::TurnMeta { model: "供应/模型", ms: 2100, usage: spent(output, output, 0), first_ms: 100 });
    }
    log.0.push(END.to_string());
    log.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
    let live = shown(&mut v, &log);
    assert_eq!(live, shown(&mut View::new(SessionId(0)), &log));
    assert!(live.ends_with(" · 100 tok/s"), "{live}");
}

#[test]
fn an_interrupted_turn_is_rebuilt_from_the_log() {
    let mut log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    shown(&mut v, &log);
    say(&mut v, "写到一半");
    call(&mut v, "1/c1", "shell", "{");
    assert!(shown(&mut v, &log).ends_with("  写到一半\n\n⠋ $ 准备执行命令"));
    // 被打断：日志里只留下字，没收全的调用不留
    log.0.push(r#"{"k":"assistant","text":"写到一半","usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"m","ms":300,"at":1300}"#.into());
    log.0.push(r#"{"k":"end","reason":"interrupted","at":1400}"#.into());
    log.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::Cancelled, error: None });
    let text = shown(&mut v, &log);
    assert!(text.ends_with("┃\n\n  写到一半\n\n  ▣ 已中断"), "{text}");
    // 出错的回合
    log.0.push(USER.to_string());
    log.0.push(r#"{"k":"end","reason":"error","error":"HTTP 500: 坏了😀","at":9000}"#.into());
    v.need_sync = true;
    assert!(shown(&mut v, &log).ends_with("┃\n\n  出错：HTTP 500: 坏了😀"));
    // 对话太长的，说一句怎么办
    log.0.push(USER.to_string());
    log.0.push(format!(r#"{{"k":"end","reason":"error","error":"the conversation no longer fits in the model's context window: HTTP 413","at":9000}}"#));
    v.need_sync = true;
    let text = shown(&mut v, &log);
    assert!(text.split_whitespace().collect::<String>().ends_with("出错：对话超出模型的上下文窗口，请输入/compact压缩上下文，或输入/new新建会话、/undo撤回最近的消息。模型服务返回：HTTP413"), "{text}");
    // 写不进日志的，打断了也说原因，不写「已中断」
    log.0.push(USER.to_string());
    log.0.push(r#"{"k":"end","reason":"interrupted","error":"cannot write the session log; check disk space and directory permissions","at":9000}"#.into());
    v.need_sync = true;
    assert!(shown(&mut v, &log).ends_with("┃\n\n  出错：无法写入会话日志，请检查磁盘空间和目录权限"));
    // 要等很久的，说一声多久以后再来
    for (asked, want) in [("3 min)", "（约 3 分钟后可重试）"), ("17 h)", "（约 17 小时后可重试）")] {
        log.0.push(USER.to_string());
        log.0.push(format!(r#"{{"k":"end","reason":"error","error":"HTTP 429: 慢一点😀{ASKED}{asked}","at":9000}}"#));
        v.need_sync = true;
        let said = shown(&mut v, &log).replace("\n  ", "");
        assert!(said.ends_with(&format!("出错：请求受限或额度不足：HTTP 429: 慢一点😀{want}")), "{said}");
    }
}

/// 结束行自己也没有写成，正读着就没了：写的仍是日志写不进去，不是后面没有字的「出错：」，也不是「已中断」。
#[test]
fn an_end_that_is_lost_while_it_is_read_still_says_why() {
    for reason in ["error", "interrupted"] {
        let log = Log(vec![USER.into(), format!(r#"{{"k":"end","reason":"{reason}","error":"cannot write the session log; check disk space and directory permissions","at":9000}}"#)], false, 0);
        for n in 0.. {
            LEFT.set(n);
            let text = shown(&mut View::new(SessionId(0)), &log);
            let left = LEFT.replace(usize::MAX);
            assert!(text.ends_with("  出错：无法写入会话日志，请检查磁盘空间和目录权限"), "{reason}，读了 {n} 次以后没了：{text}");
            if left > 0 {
                break;
            }
        }
    }
}

#[test]
fn scrolling_keeps_an_item_and_offset_and_follows_again_at_the_bottom() {
    let mut lines = Vec::new();
    for i in 0..30 {
        lines.push(format!(r#"{{"k":"user","text":"第{i}句","at":1}}"#));
        lines.push(r#"{"k":"end","reason":"interrupted","at":2}"#.to_string());
    }
    let log = Log(lines, false, 0);
    let mut v = View::new(SessionId(0));
    let rows = screen(&mut v, &log, 60, 10);
    assert_eq!(rows[9], "  ▣ 已中断");
    assert_eq!(rows[6], "┃ 第29句");
    assert!(v.following());
    // 只排了看得见的几条，别的行高都还不知道
    assert!(v.cache.len() <= 4 && v.items[..50].iter().all(|it| it.h == UNK));
    log.with(|s| v.scroll_src(s, -3));
    let rows = screen(&mut v, &log, 60, 10);
    assert_eq!((rows[9].as_str(), v.following()), ("┃ 第29句", false));
    // 窗口变窄：从原来那一条（没被固定的那句话盖住的头一行是它的）排起，排在第三行
    let seen = v.drawn[2].0;
    for w in [30, 60, 25] {
        screen(&mut v, &log, w, 10);
        assert_eq!(v.drawn[2], (seen, 0, 0), "{w}");
    }
    log.with(|s| v.scroll_src(s, 1000));
    assert!(v.following());
    log.with(|s| v.scroll_src(s, -100_000));
    let rows = screen(&mut v, &log, 60, 10);
    assert_eq!((rows[0].as_str(), rows[1].as_str()), ("┃", "┃ 第0句"));
    // 排好的行只为视口里的条目留着；滚出去的至多留几个壳。
    assert!(v.cache.iter().filter(|l| !l.rows.is_empty()).count() <= 5 && v.cache.len() <= 5 + SHELLS);
}

#[test]
fn summary_and_done_rows_read_like_the_old_one() {
    let plain = |s: &Sum, w| summary(s, w).text;
    let mut s = Sum { cmds: 2, thoughts: 1, t0: 1000, t1: 4000, ..Sum::default() };
    assert_eq!(plain(&s, 80), "Ran 2 commands · 1 thought · 3s");
    s = Sum { cmds: 1, thoughts: 1, desc: "列目录".into(), t1: 2000, ..Sum::default() };
    assert_eq!(plain(&s, 80), "列目录 · 1 thought · 2s");
    // 放不下时只截 description，后面的计数和用时留着
    s.desc = "Re-run tests and try the command line once more".into();
    assert_eq!(plain(&s, 40), "Re-run tests and try… · 1 thought · 2s");
    s = Sum { tools: 1, errs: 1, t1: 2000, ..Sum::default() };
    assert_eq!(plain(&s, 80), "Used 1 tool · 1 err · 2s");
    s = Sum { thoughts: 2, think_ms: 2400, ..Sum::default() };
    assert_eq!(plain(&s, 80), "Thought for 2s");
    // 只有一条命令且它出错：整行红
    s = Sum { cmds: 1, errs: 1, cmd_err: true, t1: 70_000, ..Sum::default() };
    let l = summary(&s, 80);
    assert_eq!(l.text, "Ran 1 command · 1 err · 1m 10s");
    assert!(l.spans.iter().all(|sp| sp.1 == theme::ERROR));
    let mut rows = Vec::new();
    done_rows(&["20:39", "dev/deepseek-v4.1-flash", "2.8s", "3.8k(C83%)"], 25, &mut rows);
    assert_eq!(rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["▣ 20:39", "· dev/deepseek-v4.1-flash", "· 2.8s · 3.8k(C83%)"]);
    rows.clear();
    done_rows(&["20:39", "一个比一行还宽的格子abcdefg"], 12, &mut rows);
    assert_eq!(rows[1].text, "· 一个比一…");
}

#[test]
fn partial_arguments_and_dirty_output() {
    let get = |args: &str, key: &str| {
        let (mut out, mut tmp) = (String::new(), String::new());
        args_feed(&mut json::Walk::default(), args, true, &mut tmp, &mut |k, p| {
            if k == key {
                out.push_str(p)
            }
        });
        out
    };
    let full = r#"{"description":"command","command":"echo \"好\"\nls","timeout_ms":5}"#;
    assert_eq!(get(full, "command"), "echo \"好\"\nls");
    assert_eq!(get(full, "description"), "command");
    assert_eq!(get(full, "path"), "");
    // 写到一半：截在转义中间的不要那半个
    assert_eq!(get(r#"{"command":"a\nb\"#, "command"), "a\nb");
    assert_eq!(get(r#"{"command":"a\u4e"#, "command"), "a");
    assert_eq!(get(r#"{"command" : "结尾😀"#, "command"), "结尾😀");
    let mut buf = String::new();
    assert_eq!(washed("a\tb\r\n进度 10%\r进度 100%\n\x1b[1;32m绿\x1b[0m\x1b]0;标题\x07尾😀", true, &mut buf), "a    b\n进度 100%\n绿尾😀");
}

#[test]
fn rows_wrapped_on_a_blank_never_reach_past_the_width() {
    let text = "word ".repeat(40);
    let log = Log(vec![USER.to_string(), format!(r#"{{"k":"assistant","text":"{text}","usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","ms":1,"at":2}}"#), END.to_string()], false, 0);
    let mut v = View::new(SessionId(0));
    let mut scr = Screen::default();
    scr.reset(u16::MAX, 30);
    let g = Geo::flush(40, 35);
    log.with(|s| {
        v.sync(s);
        v.draw_src(s, &mut scr, &g, (0, 30), 0, &mut Line::new())
    });
    let bytes = String::from_utf8(scr.pending().to_vec()).unwrap();
    assert!(bytes.contains("word word") && !bytes.contains("word \x1b[0m"), "{bytes:?}");
}

#[test]
fn running_output_of_wide_characters_is_cut_between_characters() {
    let log = Log(vec![USER.to_string(), ASK.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    // 输出的预览开着（前台命令平常是 0 行）。
    let _back = opt::Back;
    opt::OUTPUT_ROWS.set(10);
    shown(&mut v, &log);
    let up = |v: &mut View, title, text| tool_up(v, "1/c1", ToolStatus::InProgress, title, None, text);
    up(&mut v, Some("列目录"), None);
    // 每块 7 个字节，核心交回的那一截的开头轮流落在字的中间；有的块带换行、有的整段没有
    for i in 0..3000 {
        up(&mut v, None, Some(if i % 500 == 0 { "▀▄\n" } else { "x▀▄" }));
    }
    assert!(shown(&mut v, &log).contains("▀▄x▀▄"));
    for _ in 0..3000 {
        up(&mut v, None, Some("😀▀"));
    }
    assert!(shown(&mut v, &log).contains("😀▀😀▀"));
}

#[test]
fn the_index_is_rebuilt_when_the_log_was_rescanned() {
    let mut log = whole();
    let mut v = View::new(SessionId(0));
    // 段展开着、一步点开着、视口不在底部：这些状态记的都是旧日志的行号。
    shown(&mut v, &log);
    log.with(|s| v.click_src(s, 5, 0));
    let y = screen(&mut v, &log, 60, 30).iter().position(|r| r.contains("$ 列目录")).unwrap();
    log.with(|s| v.click_src(s, y as u16, 0));
    screen(&mut v, &log, 60, 6);
    log.with(|s| v.scroll_src(s, -3));
    assert!(!v.following());
    // 外面把日志截短到两行、头一句也换了：核心重扫以后界面照新日志显示。
    log = Log(vec![r#"{"k":"user","text":"换过的头一句，结尾是中文","at":1000}"#.to_string(), END.to_string()], false, 1);
    let text = shown(&mut v, &log);
    assert!(text.starts_with("┃\n┃ 换过的头一句，结尾是中文\n┃\n\n  ▣ "), "{text}");
    assert_eq!((v.items.len(), v.stats.len(), v.cache.len()), (2, 1, 2));
    assert!(v.following());
    // 用量照新日志重数。
    assert_eq!((v.usage.input, v.usage.used), (0, 0));
    // 外面改了中间一行（行数没变）：显示的是新内容。
    log = whole();
    log.2 = 2;
    shown(&mut v, &log);
    log.0[4] = ANSWER.replace("好了。", "改过的回答，结尾是中文");
    log.2 = 3;
    let text = shown(&mut v, &log);
    assert!(text.contains("\n  改过的回答，结尾是中文\n") && !text.contains("好了。"), "{text}");
    // 没重扫过的不重建：点开的状态留着。
    log.with(|s| v.click_src(s, 5, 0));
    assert!(shown(&mut v, &log).contains("已思考"));
    assert!(shown(&mut v, &log).contains("已思考"));
}

#[test]
fn a_second_turn_lays_out_only_its_own_steps() {
    // 前面已经有一个走完的回合；新回合的第一段思考分几次到，中间画过帧。
    let mut log = whole();
    let mut v = View::new(SessionId(0));
    shown(&mut v, &log);
    log.0.push(r#"{"k":"user","text":"再来","at":7000}"#.to_string());
    log.1 = true;
    log.with(|s| v.sync(s));
    think_held(&mut v, "这一轮想的");
    shown(&mut v, &log);
    think(&mut v, "，结尾是中文");
    let text = shown(&mut v, &log);
    assert!(text.ends_with("┃ 再来\n┃\n\n⠋ ✳ 思考中 · 0.0s · 11\n  │ 这一轮想的，结尾是中文"), "{text}");
    assert!(!text.contains("已思考") && !text.contains("$ 列目录"), "上一个回合的步骤不该排进这一段：{text}");
}

/// 一个长回合的日志：`n` 次请求，思考有长有短（多过预览的十五行的、一行折成很多行的），命令有十几行的、出错的，
/// 有的请求带两个调用。字都以中文结尾。
fn long_turn(n: usize) -> Vec<String> {
    let mut lines = vec![USER.to_string()];
    for k in 0..n {
        let thought = match k % 7 {
            0 => (0..20).map(|i| format!("第{k}步想的第{i}行，结尾是中文")).collect::<Vec<_>>().join("\\n"),
            3 => format!("头一行\\n{}第{k}步的长行到这里完", "一行很长的思考，折成很多行；".repeat(40)),
            _ => format!("想第{k}步\\n第二行，结尾是中文"),
        };
        let cmd = if k % 6 == 2 { (0..14).map(|i| format!("echo 第{k}步的第{i}条")).collect::<Vec<_>>().join("\\\\n") } else { format!("echo 第{k}步") };
        let view = if k % 4 == 1 { format!(r#",{{"id":"v{k}","name":"view","args":"{{\"path\":\"/w/第{k}张图.png\"}}"}}"#) } else { String::new() };
        lines.push(format!(
            r#"{{"k":"assistant","reasoning":"{thought}","calls":[{{"id":"c{k}","name":"shell","args":"{{\"description\":\"第{k}步\",\"command\":\"{cmd}\"}}"}}{view}],"usage":{{"input":10,"output":5,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2,"at":{}}}"#,
            2000 + k
        ));
        lines.push(format!(r#"{{"k":"tool","id":"c{k}","name":"shell","ok":{},"output":"第{k}步的输出\n第二行，结尾是中文\n","at":{}}}"#, k % 9 != 4, 2001 + k));
        if k % 4 == 1 {
            lines.push(format!(r#"{{"k":"tool","id":"v{k}","name":"view","ok":false,"output":"No such file.","at":{}}}"#, 2001 + k));
        }
    }
    lines
}

/// 用一块很高的屏把全部内容排出来（另起一个界面，和被测的那个互不相干）。
fn whole_doc(log: &Log, prepare: &dyn Fn(&mut View)) -> Vec<String> {
    let mut v = View::new(SessionId(0));
    log.with(|s| v.sync(s));
    prepare(&mut v);
    let mut rows = screen(&mut v, log, 60, 4000);
    rows.truncate(rows.iter().rposition(|r| !r.is_empty()).map_or(0, |i| i + 1));
    rows
}

fn steps_laid(v: &View) -> &Laid {
    v.cache.iter().find(|l| v.items[l.item as usize].kind == Kind::Steps).unwrap()
}

/// 在 `h` 行高的视口里上上下下地滚，每一帧都要和整篇里对应的那一截一字不差；步骤段手里的行不超过一屏多一点。
fn scroll_all_over(v: &mut View, log: &Log, doc: &[String], h: usize) {
    let bottom = doc.len() - h;
    let mut at = bottom;
    let mut seed = 12345u32;
    let check = |v: &mut View, at: usize, what: &str| {
        let rows = screen(v, log, 60, h as u16);
        // 往上翻过、开头的那句话（四行）滚得只剩末尾那行空的竖线、都滚出去了的，头两行盖着它。
        let over = !v.following() && at >= 3;
        assert!(!over || rows[..2] == ["┃ 你好", ""], "{what}：{:?}", &rows[..3]);
        for y in if over { 2 } else { 0 }..h {
            assert_eq!(rows[y], doc[at + y], "{what}：视口从整篇的第 {at} 行起，第 {y} 行不一样");
        }
        let l = steps_laid(v);
        assert!(l.rows.len() <= h + TAIL_SLACK && l.rows.capacity() <= 4 * (h + TAIL_SLACK), "{what}：留着 {} 行（容量 {}）", l.rows.len(), l.rows.capacity());
    };
    check(v, at, "跟着底部");
    // 一行一行、几行几行、半屏半屏、一下好几屏地往上滚到顶，再滚回底。
    for up in [true, false] {
        while at != if up { 0 } else { bottom } {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            let by = [1, 2, 3, 3, h / 2, h / 2, h - 1, h, 3 * h + 1][(seed >> 16) as usize % 9];
            let reads = READS.get();
            log.with(|s| v.scroll_src(s, if up { -(by as isize) } else { by as isize }));
            at = if up { at.saturating_sub(by) } else { (at + by).min(bottom) };
            assert_eq!(v.following(), at == bottom);
            check(v, at, if up { "往上滚" } else { "往下滚" });
            // 滚一下只读挪进视口的那几行用得到的日志（每次请求至少排八行、占两三行日志），不重读整段。
            let reads = READS.get() - reads;
            assert!(reads <= by.min(h) / 2 + 12, "滚 {by} 行读了 {reads} 行日志");
            let reads = READS.get();
            check(v, at, "原地再画一帧");
            assert_eq!(READS.get(), reads, "没有变化的一帧不读日志");
        }
    }
    // 来回抖：往上三行、往下两行。
    for k in 0..40 {
        let by = if k % 2 == 0 { -3 } else { 2 };
        log.with(|s| v.scroll_src(s, by));
        at = (at as isize + by) as usize;
        check(v, at, "来回滚");
    }
    log.with(|s| v.scroll_src(s, 100_000));
    check(v, bottom, "回到底部");
    assert!(v.following());
}

#[test]
fn a_running_turn_keeps_one_screen_of_its_steps_however_many_there_are() {
    let _shown = opt::previews();
    for n in [40, 300] {
        let mut lines = long_turn(n);
        // 最后一次请求两个调用，头一个有了结果、第二个还在等：尾巴里有转圈的一步。
        lines.push(r#"{"k":"assistant","reasoning":"最后想的，结尾是中文","calls":[{"id":"z1","name":"shell","args":"{\"description\":\"倒数第二步\",\"command\":\"true\"}"},{"id":"z2","name":"view","args":"{\"path\":\"/w/末.png\"}"}],"usage":{"input":10,"output":5,"cache_read":0,"cache_write":0},"model":"m","first":1,"ms":2,"at":9000}"#.to_string());
        lines.push(r#"{"k":"tool","id":"z1","name":"shell","ok":true,"output":"好\n","at":9001}"#.to_string());
        let mut log = Log(lines, true, 0);
        let doc = whole_doc(&log, &|_| {});
        assert!(doc.len() > 8 * n && doc[doc.len() - 1] == "⠋ ⚙ 查看 · /w/末.png", "{} {:?}", doc.len(), doc.last());
        let mut v = View::new(SessionId(0));
        scroll_all_over(&mut v, &log, &doc, 30);
        // 记号表每个 6 字节，至多每行日志一个；行只留一屏多一点，和步数无关。
        let l = steps_laid(&v);
        assert!(l.marks.len() <= log.0.len() && l.rows.len() <= 30 + TAIL_SLACK, "{} {}", l.marks.len(), l.rows.len());
        // 往上滚到中间停着，下面来了新的思考和调用：视口里的不动；回到底部看得到新的。
        log.with(|s| v.scroll_src(s, -(doc.len() as isize) / 2));
        let before = screen(&mut v, &log, 60, 30);
        let more = |v: &mut View| {
            v.update(&Update::ToolCallUpdate { id: "z2", status: ToolStatus::Failed, title: None, raw_input: None, delta: None, text: Some("No such file.") });
            think_held(v, "新来的思考，结尾是中文");
            call(v, "n1", "shell", "{\"description\":\"新的一步\",\"command\":\"echo 新");
        };
        log.0.push(r#"{"k":"tool","id":"z2","name":"view","ok":false,"output":"No such file.","at":9002}"#.to_string());
        log.with(|s| v.sync(s));
        more(&mut v);
        let reads = READS.get();
        assert_eq!(screen(&mut v, &log, 60, 30), before);
        assert!(READS.get() - reads <= 4, "下面来了新内容，只重排尾巴：读了 {} 行日志", READS.get() - reads);
        assert!(v.fresh && steps_laid(&v).rows.len() <= 30 + TAIL_SLACK);
        let doc = whole_doc(&log, &more);
        assert!(doc.join("\n").ends_with("  ✗ 查看 · /w/末.png\n  │\n  ✳ 已思考 · 0.0s · 11\n  │ 新来的思考，结尾是中文\n  │\n⠋ $ 新的一步\n  │ echo 新"), "{:?}", &doc[doc.len() - 8..]);
        log.with(|s| v.scroll_src(s, 100_000));
        scroll_all_over(&mut v, &log, &doc, 30);
        // 点开最后一个命令（第 256 步以后的也点得开）：内容和另起一个界面点开同一步的一样。
        v.bottom();
        let rows = screen(&mut v, &log, 60, 30);
        let y = rows.iter().rposition(|r| r.contains("$ 第") && r.ends_with("步")).unwrap();
        log.with(|s| v.click_src(s, y as u16, 0));
        let open = v.items[1].open;
        assert!(open as usize > n, "{open}");
        let doc = whole_doc(&log, &|f: &mut View| {
            more(f);
            f.items[1].open = open;
        });
        let rows = screen(&mut v, &log, 60, 30);
        assert!(rows[y].starts_with("  $ 第") && rows[y + 2].starts_with("    echo 第") && rows[y + 4] == format!("    第{}步的输出", n - 1), "{rows:?}");
        log.with(|s| v.scroll_src(s, 100_000));
        scroll_all_over(&mut v, &log, &doc, 30);
    }
}

#[test]
fn a_finished_long_turn_opens_to_the_same_rows_and_gives_the_room_back() {
    let mut lines = long_turn(120);
    lines.push(ANSWER.to_string());
    lines.push(END.to_string());
    let log = Log(lines, false, 0);
    let mut v = View::new(SessionId(0));
    let rows = screen(&mut v, &log, 60, 30);
    let y = rows.iter().position(|r| r.starts_with("  Ran 120 commands · 30 tools · 120 thoughts · ")).unwrap();
    // 收着：一行概要，没有记号表以外的东西留着。
    let l = steps_laid(&v);
    assert!(l.rows.len() == 1 && l.rows.capacity() <= 4 && l.marks.len() == 1, "{} {} {}", l.rows.len(), l.rows.capacity(), l.marks.len());
    // 点开：概要行留在原处，下面是头几步；整篇和另起一个界面展开的一样，滚到哪都对得上。
    log.with(|s| v.click_src(s, y as u16, 0));
    let doc = whole_doc(&log, &|f: &mut View| f.items[1].flags |= EXPANDED);
    let rows = screen(&mut v, &log, 60, 30);
    assert!(rows[y + 1] == "  │" && rows[y + 2].starts_with("  ✳ 已思考 · 0.0s · "), "{rows:?}");
    let top = doc.iter().position(|r| r.starts_with("  Ran 120 commands")).unwrap() - y;
    assert_eq!(rows, doc[top..top + 30]);
    log.with(|s| v.scroll_src(s, 100_000));
    scroll_all_over(&mut v, &log, &doc, 30);
    // 窗口变窄：从原来那一条的开头排起，内容照新宽度折；再变回来，滚动照旧对得上。
    log.with(|s| v.scroll_src(s, -200));
    let narrow = screen(&mut v, &log, 30, 30);
    assert!(narrow[2].starts_with("  Ran 120 commands") && narrow[4].starts_with("  ✳ 已思考 · "), "{narrow:?}");
    screen(&mut v, &log, 60, 30);
    log.with(|s| v.scroll_src(s, 100_000));
    scroll_all_over(&mut v, &log, &doc, 30);
    // 再点概要行收起。
    log.with(|s| v.scroll_src(s, -100_000));
    screen(&mut v, &log, 60, 30);
    log.with(|s| v.click_src(s, y as u16, 0));
    assert!(screen(&mut v, &log, 60, 30).contains(&"  好了。".to_string()));
    let l = steps_laid(&v);
    assert!(l.rows.len() == 1 && l.marks.len() == 1);
}

#[test]
fn a_finished_turn_does_not_keep_the_room_its_running_steps_took() {
    let _shown = opt::previews();
    let mut log = Log(long_turn(40), true, 0);
    let mut v = View::new(SessionId(0));
    let text = shown(&mut v, &log);
    assert!(text.contains("$ 第39步\n  │ echo 第39步"), "{text}");
    assert!(steps_laid(&v).marks.len() > 20, "{}", steps_laid(&v).marks.len());
    // 回合走完：这一段收成一行概要，排过的行和记号表都不留着。
    log.0.push(ANSWER.to_string());
    log.0.push(END.to_string());
    log.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
    let text = shown(&mut v, &log);
    assert!(text.contains("  Ran 40 commands · 10 tools · 40 thoughts · "), "{text}");
    let l = steps_laid(&v);
    assert!(l.rows.len() == 1 && l.rows.capacity() <= 18 && l.meta.capacity() <= 18 && l.marks.capacity() <= 4, "{} {} {}", l.rows.capacity(), l.meta.capacity(), l.marks.capacity());
}

#[test]
fn a_running_turn_out_of_view_is_not_counted_again_every_frame() {
    let log = Log(long_turn(100), true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 3);
    // 滚到最上面：三行高的视口里只有用户的话，进行中的段整个在视口下面。
    log.with(|s| v.scroll_src(s, -100_000));
    assert_eq!(screen(&mut v, &log, 60, 3), ["┃", "┃ 你好", "┃ 第二行😀"]);
    let reads = READS.get();
    for chunk in ["下面在想，", "结尾是中文"] {
        think_held(&mut v, chunk);
        assert_eq!(screen(&mut v, &log, 60, 3), ["┃", "┃ 你好", "┃ 第二行😀"]);
    }
    assert!(READS.get() - reads <= 4, "段的行高每帧要重算，但只重排记号以后的尾巴：读了 {} 行日志", READS.get() - reads);
    assert!(steps_laid(&v).rows.len() <= 3 + TAIL_SLACK && v.fresh);
    v.bottom();
    assert_eq!(screen(&mut v, &log, 60, 3)[1..], ["⠋ ✳ 思考中 · 0.0s · 10", "  │ 下面在想，结尾是中文"]);
}

/// 转义成日志里的样子。
fn esc(s: &str) -> String {
    let mut v = Vec::new();
    json::esc_inner(s, &mut v);
    String::from_utf8(v).unwrap()
}

#[test]
fn the_tail_of_a_thought_and_the_head_of_a_command_are_the_same_however_they_arrive() {
    let _shown = opt::previews();
    // 三个字节一个的字，丢掉前面一截的地方（2048 的倍数）落在字的中间；一整段没有换行，和每行都短的，都试。
    for text in ["　开头有空白\n".to_string() + &"结尾是中文".repeat(2000), (0..3000).map(|i| format!("第{i}行，结尾是中文\n")).collect::<String>(), "短的，结尾是中文\n\n".to_string()] {
        let mut whole = Tail::default();
        whole.feed(&text, 40);
        assert!(whole.s.len() <= TAIL_KEEP + TAIL_STEP + 3 && whole.len == text.len() as u64 && text.trim_start().ends_with(&whole.s), "{}", whole.s.len());
        assert!(whole.cut > 0 || whole.s == text.trim_start());
        // 四个字一块到的（正在收）、一块 4 kB 到的（从日志读）：留下的是同一截。
        for size in [1, 4, 1365] {
            let mut t = Tail::default();
            let chars: Vec<char> = text.chars().collect();
            chars.chunks(size).for_each(|c| t.feed(&c.iter().collect::<String>(), 40));
            assert!(t.s == whole.s && t.cut == whole.cut && t.len == whole.len, "一块 {size} 个字");
        }
    }
    // 摘要里最近的标题在丢掉的那一截里的，怎么到的都留着；标题后面紧跟着正文的、丢在标题中间的都试。
    for (text, title) in [("**先看目录😀**\n\n", "先看目录😀"), ("**甲**\n紧跟着的\n\n**再数行数**\n", "再数行数")] {
        let text = format!("{text}{}", "一行正文，**加粗**的，结尾是表情😀\n".repeat(900));
        for size in [1, 4, 1365, 1 << 20] {
            let mut t = Tail { summary: true, ..Tail::default() };
            let chars: Vec<char> = text.chars().collect();
            chars.chunks(size).for_each(|c| t.feed(&c.iter().collect::<String>(), 40));
            let (last, rest) = titles::split(&t.s);
            assert_eq!((last, t.cut as usize + t.s.len(), t.len), (title, text.len(), text.len() as u64), "一块 {size} 个字");
            assert!(t.cut > 0 && rest.len() > TAIL_KEEP - 100 && text.ends_with(&rest) && t.s.len() < TAIL_KEEP + TAIL_STEP + 200, "{size} {}", rest.len());
        }
    }
    // 预览（最后十五个逻辑行折出来的最后十五行）从尾巴排和从整段排是同样的行：一段几万字不换行的也是，
    // 每到一截都是（正在收的时候）。
    let rows = |s: &str, width: usize| {
        let s = s.trim().to_string();
        let s = &s[s.rmatch_indices('\n').nth(THOUGHT - 1).map_or(0, |m| m.0 + 1)..];
        let (mut out, mut wrap) = (Vec::new(), Vec::new());
        for l in s.split('\n') {
            text::wrap(l, width, &mut wrap);
            out.extend(wrap.iter().map(|r| l[r.0 as usize..r.1 as usize].trim_end().to_string()));
        }
        out.split_off(out.len().saturating_sub(THOUGHT))
    };
    let para: String = (0..2500).map(|i| ["结尾是中文，", "some latin words here, ", "表情😀👨‍👩‍👧和（全角）标点。", "averyveryverylongwordthatneedsahardsplit "][i * 7 % 4]).collect();
    for text in [para.clone(), format!("头一行\n{para}\n\n最后一行"), format!("{para}\n{}", "短行，结尾是中文\n".repeat(9))] {
        for width in [7, 40, 91, 248] {
            let mut t = Tail::default();
            let mut fed = 0;
            for n in text.char_indices().step_by(613).map(|c| c.0).chain([text.len()]).skip(1) {
                t.feed(&text[fed..n], width);
                fed = n;
                assert!(t.s.len() <= TAIL_KEEP + TAIL_STEP + 4 * width + 64, "{}", t.s.len());
                assert_eq!(rows(&t.s, width), rows(&text[..n], width), "宽 {width}，到第 {n} 个字节");
            }
        }
    }
    // 命令：折好的头十行、一共几行（末尾的空白行不算）。怎么到的都一样，和整段收拾好再折的一样：回车盖掉它前面的（一行长得早就折出去
    // 几行了也是），颜色去掉，全是空白的长行照折。
    let long = "ab".to_string() + &"结尾是中文😀".repeat(100);
    for cmd in [
        format!("echo 一\t二\r\n{long}\n\x1b[31m红\x1b[0m\n{}\n最后一行，结尾是中文  \n \n\n", "x\n".repeat(20)),
        format!("进度 1%\r进度 100%\r\n{}\r盖掉了\x1b[0m\nabc\r\n{}\x1b[0m \t\r\n\r\r", "x ".repeat(3000), " ".repeat(3000)),
        format!("\n\n{}", para),
        "\n \t\n".to_string(),
        String::new(),
    ] {
        for width in [7, 40, 5000] {
            let (mut buf, mut wrap, mut want) = (String::new(), Vec::new(), Vec::new());
            for l in washed(&cmd, true, &mut buf).split('\n') {
                text::wrap(l, width, &mut wrap);
                want.extend(wrap.iter().map(|&(a, b)| [if a > 0 { "\t" } else { "" }, &l[a as usize..b as usize], "\n"].concat()));
            }
            want.truncate(want.iter().rposition(|r| !r.trim().is_empty()).map_or(0, |i| i + 1));
            for size in [1, 7, 613, 1 << 20] {
                let mut room = Room::default();
                let mut a = Args::new(width + 2, opt::PREVIEW_ROWS.get() as usize, &mut room);
                a.name.push_str("shell");
                let chars: Vec<char> = cmd.chars().collect();
                chars.chunks(size).for_each(|c| a.take("command", &c.iter().collect::<String>()));
                a.cmd.end(&mut a.win);
                let step = Step::call(a, 0, 1, false);
                assert_eq!((step.rows.as_str(), step.more as usize), (want[..want.len().min(PREVIEW)].concat().as_str(), want.len().saturating_sub(PREVIEW)), "宽 {width}，一块 {size} 个字，{:?}", &cmd[..keep(&cmd, 20)]);
                assert_eq!(step.rows.capacity(), step.rows.len(), "正好够大");
                assert!(step.weight() <= size_of::<Step>() + 64 + PREVIEW * (4 * width.min(1500) + 40), "{}", step.weight());
            }
        }
    }
}

#[test]
fn a_huge_line_takes_no_more_room_here_than_a_small_one() {
    let _shown = opt::previews();
    // 一条回答：300 kB 的思考、60 kB 的命令；它的结果 90 kB。
    let thought: String = (0..6000).map(|i| format!("第{i}行的思考，这一行有几十个字节，结尾是中文\n")).collect();
    let cmd: String = (0..2000).map(|i| format!("echo 命令的第{i}行，结尾是中文\n")).collect();
    let output = "输出的一行，结尾是中文\n".repeat(3000);
    let args = esc(&format!(r#"{{"description":"很长的命令","command":"{}"}}"#, esc(&cmd)));
    let ask = format!(r#"{{"k":"assistant","reasoning":"{}","calls":[{{"id":"c1","name":"shell","args":"{args}"}}],"usage":{{"input":10,"output":5,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2,"at":3000}}"#, esc(&thought));
    let tool = format!(r#"{{"k":"tool","id":"c1","name":"shell","ok":true,"output":"{}","at":4000}}"#, esc(&output));
    assert!(thought.len() > 300_000 && ask.len() > 380_000 && tool.len() > 90_000);
    let mut log = Log(vec![USER.to_string(), ask.clone()], true, 0);
    let mut v = View::new(SessionId(0));
    BIGGEST.set(0);
    let rows = screen(&mut v, &log, 60, 40);
    // 预览：思考的最后十五行、命令的头十行和省略了几行，一字不差。
    let want: Vec<String> = (5985..6000).map(|i| format!("  │ 第{i}行的思考，这一行有几十个字节，结尾是中文")).collect();
    let y = rows.iter().position(|r| r.starts_with("  ✳ 已思考 · 0.0s · ")).unwrap();
    assert_eq!(rows[y].rsplit(' ').next(), Some(meter_short(esc(&thought).len() as u64 / 3).as_str()));
    assert_eq!(rows[y + 1..y + 16], want[..]);
    assert_eq!(rows[y + 16..y + 20], ["  │", "⠋ $ 很长的命令", "  │ echo 命令的第0行，结尾是中文", "  │ echo 命令的第1行，结尾是中文"]);
    assert_eq!(rows[y + 28], "  ⋮ 已省略 1990 行");
    // 读日志只用一块 4 kB 的缓冲；留着的几步只有画得出来的那几行。
    let bound = |v: &View| {
        assert!(BIGGEST.get() <= CHUNK && v.buf.capacity() <= CHUNK, "{} {}", BIGGEST.get(), v.buf.capacity());
        assert!(held_by(v) <= 8 * 1024 && v.live.thought.s.capacity() <= 16 * 1024, "{}", held_by(v));
    };
    bound(&v);
    // 安静下来以后连这一块也不留，再画还是一样。
    v.rest();
    assert_eq!((v.buf.capacity(), screen(&mut v, &log, 60, 40)), (0, rows.clone()));
    // 同一条回答正在收的时候（四个字一块地到）画出来的和它写进日志以后一样。
    let mut live = View::new(SessionId(0));
    log.0.pop();
    screen(&mut live, &log, 60, 40);
    let chars: Vec<char> = thought.chars().collect();
    chars.chunks(4).for_each(|c| {
        think(&mut live, &c.iter().collect::<String>());
    });
    bound(&live);
    let rows = screen(&mut live, &log, 60, 40);
    let y = rows.iter().position(|r| r.starts_with("⠋ ✳ 思考中 · ")).unwrap();
    assert_eq!(rows[y + 1..y + 16], want[..]);
    // 点开正在想的这一步：全文向核心读已经到了的那些，从头排起。一屏放不下，标题推到第三行。
    PENDING.set(esc(&thought));
    log.with(|s| live.click_src(s, y as u16, 0));
    let rows = screen(&mut live, &log, 60, 40);
    assert_eq!(rows[3..6], ["", "    第0行的思考，这一行有几十个字节，结尾是中文", "    第1行的思考，这一行有几十个字节，结尾是中文"]);
    PENDING.set(String::new());
    // 走完以后点开命令那一步：命令和输出的全文。
    log.0.extend([ask, tool, ANSWER.to_string(), END.to_string()]);
    log.1 = false;
    let mut v = View::new(SessionId(0));
    let rows = screen(&mut v, &log, 60, 40);
    let y = rows.iter().position(|r| r.starts_with("  很长的命令 · 1 thought")).unwrap();
    log.with(|s| v.click_src(s, y as u16, 0));
    let rows = screen(&mut v, &log, 60, 40);
    let y = rows.iter().position(|r| r == "  $ 很长的命令").unwrap();
    log.with(|s| v.click_src(s, y as u16, 0));
    let rows = screen(&mut v, &log, 60, 40);
    assert_eq!(rows[3..5], ["", "    echo 命令的第0行，结尾是中文"]);
    log.with(|s| v.scroll_src(s, 100_000));
    let rows = screen(&mut v, &log, 60, 40);
    let y = rows.iter().rposition(|r| r == "    输出的一行，结尾是中文").unwrap();
    assert_eq!(rows[y + 1..y + 4], ["", "", "  好了。"]);
    bound(&v);
}

fn meter_short(n: u64) -> String {
    let mut s = String::new();
    meter::short(n, &mut s);
    s
}

/// 长内容的会话：一句很长的话；一条回答带很长的思考、一条很长的命令（和一个 view）；命令的输出；一条长回答。
/// 每种长内容里都有很长的一行、只有空白的行、首尾的空白、回车覆盖、颜色转义，中文、表情、组合字符在各处的边界上。
fn long_log() -> Log {
    let wide = "一行很长的字，混着 words、表情👨‍👩‍👧🇨🇳、组合字符 e\u{301}、全角（括号），结尾是中文。".repeat(90);
    let mut user = String::from("\n\n开头的一行😀\n");
    let mut thought = String::from(" \u{3000}\n\n头一行想法，前面有空白\n");
    let mut cmd = String::from("set -e\n");
    let mut output = String::new();
    for i in 0..300 {
        user += &match i % 23 {
            3 => format!("\t第{i}行，开头是制表符\x1b[31m，中间有颜色\x1b[0m，结尾是中文\n"),
            7 => format!("旧的字要被盖掉\r第{i}行是回车以后的，结尾是中文\n"),
            11 => wide.clone() + "\n",
            13 => " ".repeat(150) + "\n\n",
            _ => format!("第{i}行用户的话，结尾是中文\n"),
        };
    }
    for i in 0..800 {
        thought += &match i % 41 {
            5 => wide.clone() + "\n",
            9 => "\n \n".to_string(),
            17 => " ".repeat(130) + "空白后面有字😀\n",
            _ => format!("第{i}行想法，想到哪写到哪 thinking aloud，结尾是中文\n"),
        };
    }
    for i in 0..400 {
        cmd += &match i % 31 {
            2 => format!("echo 第{i}条\t制表符后面\r\n"),
            8 => format!("printf '进度 10%%\r进度 第{i}条 100%%'\n"),
            12 => format!("python3 -c \"{}\"\n", wide.replace('。', ";")),
            20 => "\n   \n".to_string(),
            _ => format!("echo 第{i}条命令，结尾是中文\n"),
        };
    }
    for i in 0..500 {
        output += &match i % 37 {
            1 => format!("\x1b[1;32m第{i}行是绿的\x1b[0m，后面照常，结尾是中文\n"),
            4 => (0..120).map(|p| format!("下载中 {p}%\r")).collect::<String>() + &format!("第{i}行下载完了😀\n"),
            9 => format!("第{i}行有标题\x1b]0;窗口标题\x07转义，还有没写完的\x1b[3\n"),
            15 => wide.clone() + "\r\n",
            22 => "\r\r\n\t\n".to_string(),
            _ => format!("第{i}行输出 output line，结尾是中文\n"),
        };
    }
    user += "最后一行，后面有空白  \n\n\n";
    thought += "最后一行想法，结尾是表情🎉 \n\u{3000}\n\n";
    cmd += "echo 最后一条，结尾是中文  \n \n\n";
    output += "最后一行输出，结尾是中文\n\n  \n";
    let args = esc(&format!(r#"{{"description":"很长的命令😀","command":"{}"}}"#, esc(&cmd)));
    let tail = r#""usage":{"input":10,"output":5,"cache_read":0,"cache_write":0},"model":"m","first":1,"ms":2"#;
    Log(
        vec![
            format!(r#"{{"k":"user","text":"{}","at":1000}}"#, esc(&user)),
            format!(r#"{{"k":"assistant","reasoning":"{}","calls":[{{"id":"c1","name":"shell","args":"{args}"}},{{"id":"c2","name":"view","args":"{{\"path\":\"/w/图.png\"}}"}}],{tail},"at":3000}}"#, esc(&thought)),
            format!(r#"{{"k":"tool","id":"c1","name":"shell","ok":true,"output":"{}","at":4000}}"#, esc(&output)),
            format!(r#"{{"k":"tool","id":"c2","name":"view","ok":false,"output":"{}","at":4100}}"#, esc(&output.split_inclusive('\n').take(150).collect::<String>())),
            format!(r#"{{"k":"assistant","text":"{}",{tail},"at":5000}}"#, esc(&super::super::md_tests::big_answer())),
            END.to_string(),
        ],
        false,
        0,
    )
}

/// 第 `idx` 条整条排出来的每一行连同行上的标记的指纹。你说的话、步骤里折下来的行留着行末的空白、标着是接着上一行的（复制要用），
/// 画出来的和没有它们的时候一样：指纹照没有它们的算。展开的段里概要行下面的那根竖线也是后来加的，同样不算。
fn print_item(v: &mut View, log: &Log, idx: u32) -> u64 {
    use super::super::md_tests::{PRINT_SEED, print_of};
    log.with(|s| {
        let at = v.lay(s, idx, (0, UNK - 1));
        let l = &v.cache[at];
        assert_eq!((l.at, l.rows.len()), (0, v.items[idx as usize].h as usize));
        assert!(l.rows.len() < UNK as usize - 1);
        let bare = |l: &Line| {
            let lead = if l.lead == DECOR { l.text.len() } else { l.lead as usize };
            let mut out = Line { text: l.text[..lead + l.text[lead..].trim_end().len()].into(), ..l.clone() };
            let (len, mut last) = (out.text.len() as u32, 0);
            out.spans.iter_mut().for_each(|s| s.0 = s.0.min(len));
            out.spans.retain(|s| core::mem::replace(&mut last, s.0) < s.0);
            Line { joined: false, ..out }
        };
        let kind = v.items[idx as usize].kind;
        assert!(kind != Kind::Steps || l.rows[1].text == "│" && (l.rows[1].lead, l.meta[1].hit) == (DECOR, 0));
        let shown: Vec<usize> = (0..l.rows.len()).filter(|&k| kind != Kind::Steps || k != 1).collect();
        let rows: Vec<Line> = shown.iter().map(|&k| if kind == Kind::Reply { l.rows[k].clone() } else { bare(&l.rows[k]) }).collect();
        let mut rows = rows;
        super::super::md_tests::bright(&mut rows);
        let mut h = print_of(rows.iter(), PRINT_SEED);
        for k in shown {
            let m = l.meta[k];
            h = (h ^ (m.hit as u64 | (m.gut as u64) << 16 | (m.shade as u64) << 24)).wrapping_mul(0x100_0000_01b3);
        }
        h
    })
}

/// 改成只排视口那一截以前，每一条整条排出来的指纹：长的一句话、展开的步骤段（各步都点开一遍）、长回答。
#[test]
fn whole_items_are_what_they_were_before_windowing() {
    let _shown = opt::previews();
    let mut log = long_log();
    log.0.iter_mut().for_each(|l| *l = super::super::md_tests::dull(l));
    assert!(log.0[1].len() > 150_000 && log.0[2].len() > 40_000);
    let want = [
        (120u16, [0x0cf4_737e_a344_7db9u64, 0x60ee_58cc_702f_c1c6, 0x0ea0_76ae_b0ee_9418, 0x23e1_097c_9efe_b633, 0xb34f_3291_be2b_2daa, 0xae12_6ba2_d418_f08c]),
        (47, [0x4b9e_4283_a2a3_2310, 0x9d62_d8b3_526f_b59a, 0x1501_6810_bbb9_df15, 0x0970_59d6_78e2_a213, 0x1618_2bcc_ab0e_7e0a, 0xf61a_6b6a_57ef_b1fc]),
        (14, [0x626a_114d_04b0_baea, 0x3d68_9679_607e_00b0, 0xead7_1c89_e098_3f93, 0x9ba6_2858_b38a_698d, 0xd73e_d13c_6717_3e40, 0xbb6d_2259_b672_a203]),
    ];
    let mut all = Vec::new();
    for (width, _) in want {
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, width, 40);
        let mut got = [print_item(&mut v, &log, 0), 0, 0, 0, 0, print_item(&mut v, &log, 2)];
        v.items[1].flags |= EXPANDED;
        for open in 0..4 {
            v.items[1].open = open;
            v.touch(1, 2);
            got[1 + open as usize] = print_item(&mut v, &log, 1);
        }
        all.push((width, got));
    }
    assert_eq!(all, want, "{all:#018x?}");
}

/// 滚到哪排到哪：视口落在一条里的任何地方，画出来的行和整条排出来的那一截逐行相等（行上的标记也是）；
/// 手里只留视口那一截；画这一帧从日志读的字节有上限，和这一条有多长无关。
/// 量的是真实的一帧（[`screen`]：对账、定位、画），不是单独排一截。
#[test]
fn any_frame_inside_an_item_shows_that_span_of_the_whole_and_reads_a_bounded_part_of_the_log() {
    let _shown = opt::previews();
    let log = long_log();
    let marks = |l: &Laid| l.meta.iter().map(|m| (m.hit, m.gut, m.shade)).collect::<Vec<_>>();
    for width in [120u16, 47, 14] {
        for (idx, open) in [(0, 0), (1, 0), (1, 1), (1, 2), (1, 3), (2, 0)] {
            let mut v = View::new(SessionId(0));
            screen(&mut v, &log, width, 40);
            v.items[1].flags |= EXPANDED;
            v.items[1].open = open;
            v.touch(1, 2);
            let (rows, meta) = log.with(|s| {
                let at = v.lay(s, idx, (0, UNK - 1));
                (v.cache[at].rows.clone(), marks(&v.cache[at]))
            });
            let total = rows.len();
            let gap = (idx > 0) as u16;
            // 每一条都先进过一次视口（头一次要整条数一遍有几行，那是另一回事，见上面几条读盘的测试）。
            for i in 0..4 {
                v.top = Some((i, 0));
                screen(&mut v, &log, width, 70);
            }
            let (mut seed, mut most, mut most_reads) = (width as u32, 0usize, 0usize);
            for k in 0..400 {
                seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
                let r = (seed >> 8) as usize;
                let n = [1u16, 40, 70][k % 3];
                // 每隔一阵把这一条排好的丢掉（记号也没了）：头一帧要把它整条数一遍，不算进上限。
                let fresh = k % 97 == 0;
                if fresh {
                    v.cache.retain(|l| l.item != idx);
                }
                let (_, t) = tally(|| {
                    // 跳到任意一处、往上往下滚几行、翻半页（和按键、滚轮走的是同一条路）。
                    match k % 5 {
                        0 => v.top = Some((idx, (r % total) as u16 + gap)),
                        1 => log.with(|s| v.scroll_src(s, -((r % 7) as isize))),
                        2 => log.with(|s| v.scroll_src(s, (r % 7) as isize)),
                        3 => log.with(|s| v.scroll_src(s, -20)),
                        _ => log.with(|s| v.scroll_src(s, 20)),
                    }
                    screen(&mut v, &log, width, n)
                });
                // 这一帧画了这一条的哪几行：逐行和整条里的对。
                let mine: Vec<(u32, u16, u16)> = v.drawn.iter().copied().filter(|d| d.0 == idx && d.1 != UNK).collect();
                let l = v.cache.iter().find(|l| l.item == idx);
                assert_eq!(v.items[idx as usize].h as usize, total);
                let mut seen = 0;
                for &(_, row, hit) in &mine {
                    let (l, row) = (l.unwrap(), row as usize);
                    let at = row.checked_sub(l.at as usize).filter(|&at| at < l.rows.len()).unwrap_or_else(|| panic!("第 {k} 帧画了第 {row} 行，手里没有"));
                    assert_eq!(l.rows[at], rows[row], "宽 {width}，第 {idx} 条点开第 {open} 步，第 {k} 帧的第 {row} 行");
                    assert_eq!((marks(l)[at], hit), (meta[row], meta[row].0));
                    seen += 1;
                }
                // 手里留着的不超过最高的那个视口（视口变矮了不急着丢）。
                if let Some(l) = l {
                    assert!(l.rows.len() <= 70 + TAIL_SLACK && l.meta.len() == l.rows.len(), "第 {k} 帧视口 {n} 行，手里留着 {} 行", l.rows.len());
                }
                // 每五帧跳一次，跳到的那一行就在视口顶上（固定的那句话盖着两行，跳到末尾两行的画不到）。
                assert!(k % 5 != 0 || seen > 0 || v.drawn[0].2 == 1 && r % total + 2 >= total, "第 {k} 帧没有画到这一条");
                if !fresh {
                    let own = |l: usize| [0, 1, 1, 1, 2, 3][l] == idx as usize;
                    most = most.max(t.iter().filter(|l| own(l.0)).map(|l| l.2).sum());
                    most_reads = most_reads.max(t.iter().filter(|l| own(l.0)).map(|l| l.1).sum());
                    // 视口跨着几条的时候各读各的那一截，加起来也有数。
                    assert!(bytes_of(&t) <= 156 * 1024, "宽 {width}，第 {idx} 条点开第 {open} 步，第 {k} 帧读了 {t:?}");
                }
            }
            // 不带格式的字（一条 150 到 300 kB）：两趟（往前补、往后补），每趟是记号的间距（4 kB）、记号所在的那一块、
            // 视口的那几十行、最后一行所在的那一块。回答（284 kB）：记号只在顶层的块边界上，一趟要读过一整块
            //（这里最大的一块是四十几 kB 的嵌套列表），进一张表格还要把整张表看一遍。
            // 步骤段里没点开的步只画预览：它那一行日志扫过一遍以后留着记录，滚动不再读。
            // 上限是三种宽度里量到的最大的数的 1.5 倍以内（各是 32、0、28、44、32、104 kB；一帧合计最多 104 kB）。
            let limit = match (idx, open) {
                (0, _) => 48,
                (1, 0) => 0,
                (1, 1) => 42,
                (1, 2) => 64,
                (1, 3) => 48,
                _ => 128,
            } * 1024;
            assert!(most <= limit && most_reads <= limit / CHUNK, "宽 {width}，第 {idx} 条点开第 {open} 步：{total} 行，一帧里它自己的那几行日志最多读了 {most} 字节、{most_reads} 次");
        }
    }
}

#[test]
fn the_preview_of_a_long_paragraph_still_arriving_is_wrapped_from_its_start_at_any_width() {
    let _shown = opt::previews();
    // 一段三万字节不换行的思考正在收：预览的十五行是整段从头折出来的最后十五行；窗口变宽变窄以后也是（向核心重读一遍）。
    let para: String = (0..1500).map(|i| ["结尾是中文，", "some latin words here, ", "表情😀和（全角）标点。"][i * 5 % 3]).collect();
    let log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 80, 40);
    let chars: Vec<char> = para.chars().collect();
    chars.chunks(50).for_each(|c| {
        think(&mut v, &c.iter().collect::<String>());
    });
    PENDING.set(esc(&para));
    for w in [80, 47, 120, 80] {
        let rows = screen(&mut v, &log, w, 40);
        let y = rows.iter().position(|r| r.contains("✳ 思考中 · ")).unwrap();
        let mut wrap = Vec::new();
        text::wrap(&para, thought_w(Geo::flush(w, 45).cw as usize), &mut wrap);
        let want: Vec<String> = wrap[wrap.len() - THOUGHT..].iter().map(|r| format!("│ {}", para[r.0 as usize..r.1 as usize].trim_end())).collect();
        assert_eq!(rows[y + 1..y + 1 + THOUGHT].iter().map(|r| r.trim_start()).collect::<Vec<_>>(), want, "宽 {w}");
    }
    PENDING.set(String::new());
}

fn asst(text: &str) -> String {
    format!(r#"{{"k":"assistant","text":"{}","usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2,"at":6400}}"#, esc(text))
}

/// 滚动位置落在它那一条里面（没有超出这一条现在的行数）。
fn top_is_valid(v: &mut View, log: &Log) {
    if let Some((i, off)) = v.top {
        let e = log.with(|s| v.extent(s, i));
        assert!(off < e, "视口顶记在第 {i} 条的第 {off} 行，这一条现在只有 {e} 行");
    }
}

#[test]
fn the_scroll_position_stays_valid_when_the_item_under_it_gets_shorter() {
    // 回合进行中往上滚到步骤段里面；回合走完，这一段收成一行概要，后面是一条长回答。
    let mut log = Log(long_turn(40), true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 30);
    log.with(|s| v.scroll_src(s, -120));
    screen(&mut v, &log, 60, 30);
    assert!(v.top.is_some_and(|t| t.0 == 1 && t.1 > 100), "{:?}", v.top);
    let answer: String = (0..200).map(|i| format!("第{i}段回答，结尾是中文\n\n")).collect();
    log.0.push(asst(&answer));
    log.0.push(END.to_string());
    log.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
    // 人正看着，先不收（见 `timeline_stay_tests.rs`）；位置照样有效。这里从外面收起它。
    assert!(screen(&mut v, &log, 60, 30).iter().all(|r| !r.contains("Ran 40 commands")));
    top_is_valid(&mut v, &log);
    assert!(v.close(&|_, _| true));
    let rows = screen(&mut v, &log, 60, 30);
    top_is_valid(&mut v, &log);
    // 人原来看着的那一段收成了概要：停在这一行概要上，上面让出两行（写着那句话），下面接着回答。
    assert!(rows[0] == "┃ 你好" && rows[2].starts_with("  Ran 40 commands") && rows[4] == "  第0段回答，结尾是中文", "{:?}", &rows[..6]);
    // 点画出来的回答（不是可点的行；第一行是那句话，概要在第三行）：什么都不变，也不崩。
    let before: Vec<(u16, u8)> = v.items.iter().map(|i| (i.open, i.flags)).collect();
    for y in (1..30).filter(|&y| y != 2) {
        log.with(|s| v.click_src(s, y, 0));
    }
    assert_eq!(before, v.items.iter().map(|i| (i.open, i.flags)).collect::<Vec<_>>());
    assert_eq!(screen(&mut v, &log, 60, 30), rows);
    // 按一次 PgUp 画面就动一次，一直到顶。
    let mut last = rows;
    for k in 0..3 {
        log.with(|s| v.scroll_src(s, -15));
        let rows = screen(&mut v, &log, 60, 30);
        top_is_valid(&mut v, &log);
        assert!(rows != last || rows[1] == "┃ 你好", "第 {k} 次 PgUp 画面没有动：{:?}", &rows[..3]);
        last = rows;
    }
    assert_eq!(last[..2], ["┃", "┃ 你好"]);
    // 往下滚回概要行，点它：展开的就是这一段，概要行留在原处。
    log.with(|s| v.scroll_src(s, 3));
    let rows = screen(&mut v, &log, 60, 30);
    let y = rows.iter().position(|r| r.starts_with("  Ran 40 commands")).unwrap();
    log.with(|s| v.click_src(s, y as u16, 0));
    let rows = screen(&mut v, &log, 60, 30);
    assert!(rows[y].starts_with("  Ran 40 commands") && rows[y + 2].starts_with("  ✳ 已思考"), "{:?}", &rows[y..y + 3]);
    // 滚到展开的段里面再收起它（点不到概要行，照回合被打断、日志重建那样从外面收）：位置照样有效。
    log.with(|s| v.scroll_src(s, 200));
    screen(&mut v, &log, 60, 30);
    assert!(v.top.is_some_and(|t| t.0 == 1 && t.1 > 100), "{:?}", v.top);
    v.items[1].flags &= !EXPANDED;
    v.touch(1, 2);
    let rows = screen(&mut v, &log, 60, 30);
    top_is_valid(&mut v, &log);
    assert!(rows[2].starts_with("  Ran 40 commands"), "{:?}", &rows[..3]);
    log.with(|s| v.scroll_src(s, -1));
    assert_ne!(screen(&mut v, &log, 60, 30), rows);
    // 视口变矮、变高：位置照样有效，顶上那一行不变。
    log.with(|s| v.scroll_src(s, 40));
    let rows = screen(&mut v, &log, 60, 30);
    for h in [7, 50, 30] {
        let now = screen(&mut v, &log, 60, h);
        top_is_valid(&mut v, &log);
        assert_eq!(now[..7], rows[..7], "高 {h}");
    }
}

#[test]
fn a_click_lands_on_the_row_that_was_drawn() {
    // 一步点开着（它在被点的那一步上面），点下面另一步的标题：上面那一步合上，被点的那一行留在原来的屏幕位置。
    let mut lines = long_turn(12);
    lines.push(ANSWER.to_string());
    lines.push(END.to_string());
    let mut log = Log(lines, false, 0);
    let mut v = View::new(SessionId(0));
    let rows = screen(&mut v, &log, 60, 50);
    let y = rows.iter().position(|r| r.starts_with("  Ran 12 commands")).unwrap();
    log.with(|s| v.click_src(s, y as u16, 0));
    // 视口顶上面留着几行：上面那一步合上以后内容少了五行，被点的那一行要留在原处就得往上挪视口。
    log.with(|s| v.scroll_src(s, -100_000));
    log.with(|s| v.scroll_src(s, 8));
    let rows = screen(&mut v, &log, 60, 50);
    let first = rows.iter().position(|r| r == "  $ 第0步").unwrap();
    log.with(|s| v.click_src(s, first as u16, 0));
    let rows = screen(&mut v, &log, 60, 50);
    assert_eq!(rows[first + 2], "    echo 第0步", "{rows:?}");
    let below = rows.iter().position(|r| r == "  $ 第1步").unwrap();
    log.with(|s| v.click_src(s, below as u16, 0));
    let rows = screen(&mut v, &log, 60, 50);
    assert_eq!((rows[below].as_str(), rows[below + 2].as_str()), ("  $ 第1步", "    echo 第1步"), "{rows:?}");
    assert!(!rows.contains(&"    echo 第0步".to_string()));
    // 画完一帧以后、点之前来了更新，被点的那一行上面的内容变矮了（跑着时十行的输出，结果里只有一行）：点中的还是上一帧
    // 画在那一行的那一步，不是现在排在那个位置的东西。
    log.0.truncate(log.0.len() - 2);
    log.0.push(r#"{"k":"assistant","calls":[{"id":"z1","name":"shell","args":"{\"description\":\"跑着的\",\"command\":\"make\"}"},{"id":"z2","name":"view","args":"{\"path\":\"/w/末.png\"}"}],"usage":{"input":10,"output":5,"cache_read":0,"cache_write":0},"model":"m","first":1,"ms":2,"at":9000}"#.to_string());
    log.1 = true;
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 30);
    let up = |v: &mut View, status, title, text| tool_up(v, "28/z1", status, title, None, text);
    // 输出的预览开着（前台命令平常是 0 行）：这里要的是「跑完那一刻上面矮了九行」。
    let _back = opt::Back;
    opt::OUTPUT_ROWS.set(10);
    up(&mut v, ToolStatus::InProgress, Some("跑着的"), None);
    let out: String = (1..=10).map(|i| format!("输出第{i}行\n")).collect();
    up(&mut v, ToolStatus::InProgress, None, Some(&out));
    let rows = screen(&mut v, &log, 60, 30);
    let y = rows.iter().position(|r| r == "· ⚙ 查看 · /w/末.png").unwrap();
    assert_eq!(rows[y - 2], "  │ 输出第10行", "{rows:?}");
    log.0.push(r#"{"k":"tool","id":"z1","name":"shell","ok":true,"output":"好\n","at":9001}"#.to_string());
    up(&mut v, ToolStatus::Completed, None, Some("好"));
    log.with(|s| v.sync(s));
    log.with(|s| v.click_src(s, y as u16, 0));
    assert_eq!(v.items[1].open, 29, "点开的是画在第 {y} 行的那一步（第 29 步）");
    let rows = screen(&mut v, &log, 60, 30);
    assert!(rows.contains(&"⠋ ⚙ 查看 · /w/末.png".to_string()) && !rows.contains(&"  │ 输出第10行".to_string()), "{rows:?}");
}

#[test]
fn what_ctrl_l_cleared_stays_cleared_when_the_log_is_rebuilt() {
    let mut log = whole();
    let mut v = View::new(SessionId(0));
    shown(&mut v, &log);
    v.clear();
    assert_eq!(shown(&mut v, &log), "", "清屏以后正文区是空的");
    // 再说一句、马上打断：新的回合从屏幕顶上排起。
    log.0.push(r#"{"k":"user","text":"清屏以后说的，结尾是中文","at":7000}"#.to_string());
    log.0.push(r#"{"k":"end","reason":"interrupted","at":7100}"#.to_string());
    v.need_sync = true;
    let said = shown(&mut v, &log);
    assert_eq!(said, "┃\n┃ 清屏以后说的，结尾是中文\n┃\n\n  ▣ 已中断");
    // 撤回这一句：核心把那两行藏起来、追加一条 withdraw，日志的重建次数加一。清掉的内容不回来。
    log.0[6] = log.0[6].replace(r#"{"k":"user""#, r#"{"k":"gone""#);
    log.0[7] = log.0[7].replace(r#"{"k":"end""#, r#"{"k":"gone""#);
    log.0.push(r#"{"k":"withdraw","skip":[[6,8]]}"#.to_string());
    log.2 = 1;
    assert_eq!(shown(&mut v, &log), "", "撤回以后清掉的内容又回来了");
    // 往上滚仍然看得到以前的内容；以后说的话照旧从屏幕顶上排起。
    log.with(|s| v.scroll_src(s, -6));
    assert!(shown(&mut v, &log).contains("好了。"));
    v.bottom();
    log.0.push(r#"{"k":"user","text":"又说一句","at":8000}"#.to_string());
    v.need_sync = true;
    assert!(shown(&mut v, &log).starts_with("┃\n┃ 又说一句\n┃"));
    // 外面把日志截短了（重建次数再加一）：清屏时已有的那几行照样算清掉的。
    log.0.truncate(3);
    log.2 = 2;
    assert_eq!(shown(&mut v, &log), "");
    // 截短以后再说的话落在清屏时的行号以前，照样要显示出来。
    log.0.push(r#"{"k":"user","text":"截短以后说的，结尾是中文😀","at":9000}"#.to_string());
    v.need_sync = true;
    assert!(shown(&mut v, &log).starts_with("┃\n┃ 截短以后说的，结尾是中文😀\n┃"), "{}", shown(&mut v, &log));
}

/// 子代理报告里写着它用掉的，一个模型一份：记进派它的会话的账，报告撤掉了也还在，重建那一轮不再记一遍；上下文占用、这一轮的速度不受影响。
#[test]
fn what_a_subagent_used_is_in_the_bill_of_the_session_that_started_it() {
    let report = |tail: &str| format!(r#"{{"k":"user","text":"<subagent-report job=\"j1\">数完了😀","job":"j1","title":"数文件😀","report":"done","agent":true,"session":"子","ms":81234{tail},"at":9000}}"#);
    let full = report(r#","spent":[{"model":"p/m😀","usage":{"input":100,"output":20,"cache_read":40,"cache_write":3,"cost":420000000000}},{"model":"p/n","usage":{"input":7,"output":1,"cache_read":0,"cache_write":0,"cost":1300000000000,"currency":"CNY"}},{"model":"p/没有价格","usage":{"input":5,"output":2,"cache_read":1,"cache_write":0}}]"#);
    let bill = |v: &View| (v.usage.used, v.usage.input, v.usage.output, v.usage.cache, owed(v));
    let (mut log, mut v) = (whole(), View::new(SessionId(0)));
    shown(&mut v, &log);
    let (used, input, output, cache, _) = bill(&v);
    let all = (used, input + 112, output + 23, cache + 41, "$0.42 + ¥1.30".to_string());
    log.0.push(full);
    shown(&mut v, &log);
    assert_eq!(bill(&v), all);
    v.update(&Update::TurnEnd { stop: StopReason::Cancelled, error: None });
    shown(&mut v, &log);
    assert_eq!(bill(&v), all, "照日志重建这一轮，不再记一遍");
    // 没有报用量的、别的格里叫同样名字的，什么都不加。
    log.0.push(report(r#","quiet":true"#).replace(r#""session":"子""#, r#""session":{"spent":[{"usage":{"input":9}}]}"#));
    shown(&mut v, &log);
    let mut again = View::new(SessionId(0));
    shown(&mut again, &log);
    assert_eq!((bill(&v), bill(&again)), (all.clone(), all.clone()));
    // 正文很长的，这一格离行首很远；模型多得一块装不下的，也一份不少。
    let one = |n: usize| (0..n).map(|k| format!(r#"{{"model":"p/{k}😀","usage":{{"input":1,"output":2,"cache_read":1,"cache_write":0}}}}"#)).collect::<Vec<_>>().join(",");
    for (n, text) in [(1, "很长的正文，\\\",\\\"spent\\\":[ ".repeat(3000)), (200, String::new())] {
        let far = Log(vec![USER.into(), report(&format!(r#","spent":[{}]"#, one(n))).replace("数完了", &text), END.into()], false, 0);
        let mut v = View::new(SessionId(0));
        shown(&mut v, &far);
        assert_eq!((v.usage.input, v.usage.output, v.usage.cache), (n as u64, 2 * n as u64, n as u64));
    }
    // 撤回报告开的那一轮：花掉的不退，也不多记一遍；再告诉模型一遍的那一份没有这一格。只重建这一轮的、重开的一样。这里只看账，撤掉的几行没有去掉。
    log.0.push(END.into());
    let at = log.0.len();
    log.0.extend([report(r#","spent":[{"model":"p/m😀","usage":{"input":1000,"output":0,"cache_read":0,"cache_write":0,"cost":420000000000}}]"#), ANSWER.into(), END.into()]);
    shown(&mut v, &log);
    let want = (all.1 + 1000 + 1300, "$0.84 + ¥1.30");
    let owes = |v: &View| (v.usage.input, owed(v));
    assert_eq!(owes(&v), (want.0, want.1.to_string()));
    KEPT.set(at as u32);
    log.0.push(format!(r#"{{"k":"withdraw","skip":[[{at},{}]]}}"#, at + 3));
    log.2 += 1;
    shown(&mut v, &log);
    let mut again = View::new(SessionId(0));
    shown(&mut again, &log);
    assert_eq!((owes(&v).0, owes(&v), owes(&again)), (want.0, owes(&again), owes(&v)));
    log.0.extend([report(""), ANSWER.into(), END.into()]);
    shown(&mut v, &log);
    assert_eq!(owes(&v), (want.0 + 1300, want.1.to_string()));
}

/// 撤掉的几行不画了，花掉的照样算在会话的账里（重开以后也是）；上下文占用照剩下的最后一次回答。撤到一轮中间的，前面的步骤留着、
/// 没有收尾行，接着说的一句用时从它自己算起。压缩是一行，占用照它估的；撤回压缩、撤到它为止，占用跟着回去。
#[test]
fn what_was_taken_back_leaves_the_screen_but_stays_in_the_bill() {
    /// 一个字都没有收到的一次请求。
    const SPENT: &str = r#"{"k":"spent","usage":{"input":70,"output":7,"cache_read":0,"cache_write":0,"cost":700000000000},"model":"m","at":10100}"#;
    fn undo(log: &mut Log, from: usize) {
        let to = log.0.len();
        // `spent` 本来就不画，核心撤掉它也不改它在索引里的样子。
        log.0[from..].iter_mut().filter(|l| *l != SPENT).for_each(|l| *l = l.replacen(r#"{"k":""#, r#"{"k":"没有了-"#, 1));
        log.0.push(format!(r#"{{"k":"withdraw","skip":[[{from},{to}]]}}"#));
        log.2 += 1;
        KEPT.set(from as u32);
    }
    fn both(v: &mut View, log: &Log) -> String {
        let (a, mut again) = (shown(v, log), View::new(SessionId(0)));
        assert_eq!(a, shown(&mut again, log), "重开的和一直开着的一样");
        let bill = |v: &View| (v.usage.used, v.usage.input, v.usage.output, v.usage.cache, v.usage.breaks, owed(v));
        assert_eq!(bill(v), bill(&again));
        // 没有压成的 `/compact` 也报一个打断的回合：最后一轮照日志重建，什么都不变，撤掉的那一轮花掉的也还在账里。
        v.update(&Update::TurnEnd { stop: StopReason::Cancelled, error: None });
        assert_eq!((shown(v, log), bill(v)), (a.clone(), bill(&again)));
        a
    }
    let turn = |text: &str, at: u32, input: u32| {
        [
            format!(r#"{{"k":"user","text":"{text}","at":{at}}}"#),
            format!(r#"{{"k":"assistant","text":"回答{text}","usage":{{"input":{input},"output":10,"cache_read":5,"cache_write":0,"cost":{},"currency":"CNY"}},"model":"m","first":1,"ms":2,"at":{}}}"#, input as u64 * 10_000_000_000, at + 1000),
            format!(r#"{{"k":"end","reason":"completed","at":{}}}"#, at + 1000),
        ]
    };
    // 撤掉的是最后的一整轮，以前没有撤过别的。
    let (mut log, mut v) = (whole(), View::new(SessionId(0)));
    let first = both(&mut v, &log);
    let (before, used) = (v.usage.input, v.usage.used);
    let [user, answer, end] = turn("撤掉的一轮😀", 10_000, 7000);
    let answer = answer.replace(r#""cache_write":0"#, r#""cache_write":0,"broke":1"#);
    // 头一次请求报了用量，一个字都没有就断了；第二次断在一个调用的中间；第三次才答上来。流着的和重开的始终一样。
    log.0.push(user);
    log.1 = true;
    v.update(&Update::UserMessageChunk { text: "" });
    both(&mut v, &log);
    for called in [false, true] {
        if called {
            call(&mut v, "7/c1", "shell", r#"{"command":"半"#);
            tool_up(&mut v, "7/c1", ToolStatus::Failed, None, None, None);
        }
        v.update(&Update::TurnMeta { model: "m", ms: 2, usage: paid(70, 7, 0, ""), first_ms: 1 });
        log.0.push(SPENT.into());
        v.update(&Update::Retry { attempt: 1, limit: 8, wait_ms: 1000, message: "断了" });
        shown(&mut v, &log);
        assert_eq!((v.usage.input, v.usage.used), (before + 70 * (1 + called as u64), used), "上下文占多少照上一条回答");
    }
    say(&mut v, "回答撤掉的一轮😀");
    log.0.push(answer);
    v.update(&Update::TurnMeta { model: "m", ms: 2, usage: log::Usage { broke: true, ..paid(7000, 10, 5, "CNY") }, first_ms: 1 });
    log.0.push(end);
    log.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
    both(&mut v, &log);
    let all = (before + 140 + 7000, "$1.40 + ¥70.00".to_string());
    assert_eq!((v.usage.input, owed(&v)), all);
    undo(&mut log, 6);
    assert_eq!((both(&mut v, &log), (v.usage.input, owed(&v)), v.usage.breaks), (first, all, 1), "撤掉了，缓存断过的次数也还在");

    // 只有空白的回答核心不发给界面，日志里仍然是一条回答：只照日志记一次。
    KEPT.set(0);
    let (mut log, mut v) = (whole(), View::new(SessionId(0)));
    both(&mut v, &log);
    let before = v.usage.input;
    let [user, answer, end] = turn("只答了空白😀", 10_000, 7000);
    log.0.push(user);
    log.1 = true;
    v.update(&Update::UserMessageChunk { text: "" });
    shown(&mut v, &log);
    v.update(&Update::TurnMeta { model: "m", ms: 2, usage: paid(7000, 10, 5, "CNY"), first_ms: 1 });
    log.0.extend([answer.replace("回答只答了空白😀", "  \\n"), end]);
    log.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
    both(&mut v, &log);
    assert_eq!((v.usage.input, owed(&v)), (before + 7000, "¥70.00".into()));

    // 清空以后头一句没有得到回答，撤回再后面的一句：清空以前占的不算，和重新打开一样。
    KEPT.set(0);
    let (mut log, mut v) = (whole(), View::new(SessionId(0)));
    log.0.push(format!(r#"{{"k":"compact","upto":{},"trigger":"clear","summary":"","before":0,"after":0,"at":9000}}"#, log.0.len()));
    let [user, _, end] = turn("没有回答的😀", 10_000, 0);
    log.0.extend([user, end]);
    let from = log.0.len();
    log.0.extend(turn("撤回的，结尾是中文", 20_000, 7000));
    both(&mut v, &log);
    assert_eq!(v.usage.used, 7010);
    undo(&mut log, from);
    both(&mut v, &log);
    assert_eq!(v.usage.used, 0);

    KEPT.set(0);
    let mut log = whole();
    let mut v = View::new(SessionId(0));
    let first = shown(&mut v, &log);
    // 第二轮里插过一句话。
    log.0.push(r#"{"k":"user","text":"第二轮😀","at":10000}"#.into());
    log.0.push(ASK.into());
    log.0.extend((1..=2).map(|n| format!(r#"{{"k":"tool","id":"c{n}","name":"shell","ok":true,"output":"好\n","at":11000}}"#)));
    log.0.extend(turn("插的一句，结尾是中文", 12_000, 7000));
    v.need_sync = true;
    both(&mut v, &log);
    assert_eq!((v.usage.used, v.usage.input, v.usage.output, v.usage.cache), (7010, 2300 + 1000 + 7000, 300 + 200 + 10, 1680 + 680 + 5));
    let all = v.usage.input;
    undo(&mut log, 10);
    let rows = both(&mut v, &log);
    assert!(rows.ends_with("┃\n\n  Ran 2 commands · 1 thought · 9s"), "停在中间的那一段收成一行，没有收尾行：{rows}");
    assert!(!rows.contains("插的一句") && rows.starts_with(&first), "{rows}");
    assert_eq!((v.usage.input, v.usage.used), (all, 1200));
    log.0.push(format!(r#"{{"k":"compact","upto":6,"trigger":"manual","list":1,"early":0,"context":"{}","summary":"","before":399542,"after":29105,"at":13000}}"#, "事实😀".repeat(300)));
    v.need_sync = true;
    assert_eq!(both(&mut v, &log), rows.clone() + "\n\n  ● 上下文已压缩：399.5k → 29.1k token");
    assert_eq!((v.usage.input, v.usage.used, v.folded()), (all, 29105, true));
    let narrow = screen(&mut v, &log, 24, 60).join("\n");
    // 在旧版里清空的。
    log.0.push(r#"{"k":"compact","upto":7,"trigger":"clear","summary":"","before":0,"after":0,"at":14000}"#.into());
    assert!(both(&mut v, &log).ends_with("\n\n  ● 上下文已清空"), "{}", both(&mut v, &log));
    assert!(narrow.contains("● 上下文已压缩：39") && !narrow.contains("29.1k"), "放不下的截掉，不折行：{narrow}");
    let _back = super::super::opt::Back;
    super::super::opt::config(&[("ui.language", "en")]);
    let en = shown(&mut View::new(SessionId(0)), &log);
    assert!(en.ends_with("\n\n  ● Context compacted: 399.5k → 29.1k tokens\n\n  ● Context cleared"), "{en}");
    super::super::opt::config(&[]);
    log.0.extend(turn("压完说的", 14_000, 0));
    v.need_sync = true;
    both(&mut v, &log);
    assert!(!v.folded() && v.usage.used == 10);
    undo(&mut log, 15);
    both(&mut v, &log);
    assert!(v.folded() && v.usage.used == 29105, "{}", v.usage.used);
    undo(&mut log, 14);
    assert_eq!((both(&mut v, &log), v.usage.used), (rows, 1200));
    // 一个小时以后接着说：用时是这一句的一秒。
    log.0.extend(turn("接着说😀", 3_600_000, 1));
    v.need_sync = true;
    let rows = both(&mut v, &log);
    assert_eq!(v.stats.last().unwrap().ms, 1000, "{rows}");
    undo(&mut log, 20);
    both(&mut v, &log);
    undo(&mut log, 6);
    assert_eq!(both(&mut v, &log), first);
    undo(&mut log, 0);
    assert_eq!(both(&mut v, &log), "");
    assert!(v.is_home());
    assert_eq!((v.usage.used, v.usage.input, owed(&v)), (0, all + 1, "¥70.01".into()));
}

/// 换预设的一行：压缩并切换的跟在压缩后面，最后做的仍然算压缩；撤回不撤掉它，所以还写着。名字洗过，放不下的截掉。
#[test]
fn a_switched_preset_is_one_line_that_taking_back_does_not_touch() {
    let mut log = whole();
    log.0.push(r#"{"k":"compact","upto":6,"trigger":"manual","list":1,"summary":"","before":399542,"after":29105,"at":13000}"#.into());
    let mut v = View::new(SessionId(0));
    let check = |v: &mut View, log: &Log| {
        v.need_sync = true;
        let (rows, mut anew) = (shown(v, log), View::new(SessionId(0)));
        assert_eq!(rows, shown(&mut anew, log), "重开的和一直开着的一样");
        assert_eq!((v.folded(), v.usage.used, v.usage.input), (anew.folded(), anew.usage.used, anew.usage.input));
        rows
    };
    let mut want = check(&mut v, &log);
    let (used, input) = (v.usage.used, v.usage.input);
    for (name, shows) in [("bare", "无功能"), ("full", "全部功能"), (r#"审查\u001b[31m脚\n本😀"#, "审查脚 本😀")] {
        log.0.push(format!(r#"{{"k":"preset","preset":{{"unlisted":false,"features":{{"name":true}},"name":"{name}"}},"at":15000}}"#));
        want += &format!("\n\n  ● 已切换预设：{shows}");
        assert_eq!(check(&mut v, &log), want);
        assert_eq!((v.folded(), v.usage.used, v.usage.input), (true, used, input));
    }
    assert!(screen(&mut v, &log, 20, 60).iter().any(|r| r.contains("● 已切换预") && !r.contains("本😀")));
    // 换完说的、说完又换的，说的几行撤掉：两次换的都还在。
    let from = log.0.len();
    log.0.push(r#"{"k":"user","text":"换完说的","at":16000}"#.into());
    log.0.push(r#"{"k":"assistant","text":"好","usage":{"input":1,"output":1},"at":16001}"#.into());
    log.0.push(r#"{"k":"end","reason":"completed","at":16002}"#.into());
    let to = log.0.len();
    log.0.push(r#"{"k":"preset","preset":{"name":"bare"},"at":17000}"#.into());
    assert!(check(&mut v, &log).contains("换完说的") && !v.folded());
    log.0[from..to].iter_mut().for_each(|l| *l = l.replacen(r#"{"k":""#, r#"{"k":"没有了-"#, 1));
    log.0.push(format!(r#"{{"k":"withdraw","skip":[[{from},{}]]}}"#, to + 1));
    log.2 += 1;
    assert_eq!(check(&mut v, &log), want + "\n\n  ● 已切换预设：无功能");
}

/// 读盘的上限，量的都是真实的一帧（[`screen`]：和程序一样先对账再画）。
/// 日志：前面一个短回合；后面一个回合有很长的一句话、一次带 150 kB 思考和长命令的请求、两条几十 kB 的工具结果、
/// 一条 284 kB 的回答。
fn heavy_log() -> Log {
    let mut lines: Vec<String> = whole().0;
    lines.extend(long_log().0);
    Log(lines, false, 0)
}

#[test]
fn opening_a_session_reads_a_bounded_part_of_each_line() {
    let log = heavy_log();
    let size: Vec<usize> = log.0.iter().map(String::len).collect();
    assert!(size[7] > 150_000 && size[8] > 40_000 && size[9] > 10_000 && size[10] > 250_000, "{size:?}");
    let mut v = View::new(SessionId(0));
    let (_, t) = tally(|| log.with(|s| v.sync(s)));
    for (l, line) in log.0.iter().enumerate() {
        // 工具结果一个字节也不读；别的行只读一次尾巴（短行是整行）：有没有思考、有没有字、几个调用核心的索引里有。
        let want = if log::kind_of(line.as_bytes()) == log::TOOL { (0, 0) } else { (1, size[l].min(TAIL_READ)) };
        let got = t.iter().find(|r| r.0 == l).map_or((0, 0), |r| (r.1, r.2));
        assert_eq!(got, want, "对账时第 {l} 行（{} 字节）读的次数、字节", size[l]);
    }
    // 第一帧：跟着底部，视口里是那条长回答的最后一屏和结束行。回答要数一遍有几行（连表格先看的一遍）；
    // 别的条目（那句长话、步骤段、前一个回合）不在视口里，不读。
    let (rows, t) = tally(|| screen(&mut v, &log, 100, 40));
    assert!(rows.iter().any(|r| r.contains("▣")), "{rows:?}");
    assert!(t.iter().all(|l| l.0 >= 10), "第一帧读了视口外面的行：{t:?}");
    // 画面和整行读出来的索引一样：步骤段的概要、结束行的用量都对。
    v.top = Some((4, 0));
    let rows = screen(&mut v, &log, 100, 40);
    assert!(rows[1].trim_start().starts_with("┃") && v.items.len() == 8 && v.items[5].kind == Kind::Steps && v.items[6].kind == Kind::Reply, "{rows:?}");
    assert_eq!((v.usage.input, v.usage.output, v.stats[1].tokens, v.models[1].as_str()), (2320, 310, 30, "m"));
}

#[test]
fn scrolling_inside_an_opened_step_reads_only_what_comes_into_view() {
    let log = heavy_log();
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 100, 40);
    // 展开那个段、点开 150 kB 的思考，滚到它中间。
    v.items[5].flags |= EXPANDED;
    v.items[5].open = 1;
    v.touch(5, 2);
    v.top = Some((5, 900));
    let rows = screen(&mut v, &log, 100, 40);
    assert!(rows.iter().all(|r| r.starts_with("    第") || r.starts_with("    一行很长") || r.trim().is_empty() || !r.starts_with("  $")), "{rows:?}");
    // 上限是量到的数的 1.5 倍以内（往下滚读 8 kB，往上滚、滚 20 行读 12 kB）。
    for (by, limit) in [(1, 12 << 10), (-1, 16 << 10), (3, 12 << 10), (-3, 16 << 10), (20, 16 << 10), (-20, 16 << 10), (1, 12 << 10)] {
        let (_, t) = tally(|| {
            log.with(|s| v.scroll_src(s, by));
            screen(&mut v, &log, 100, 40)
        });
        assert!(bytes_of(&t) <= limit && t.iter().all(|l| l.0 == 7), "在点开的思考里滚 {by} 行：{t:?}");
        let (_, t) = tally(|| screen(&mut v, &log, 100, 40));
        assert!(t.is_empty(), "没有变化的一帧读了日志：{t:?}");
    }
    // 点开的是命令和它的输出（一步两段全文）：滚动只读这两行里挪进视口的那一截。
    v.items[5].open = 2;
    v.touch(5, 2);
    v.top = Some((5, 500));
    screen(&mut v, &log, 100, 40);
    // 上限同上（量到的是 8、12、12、12、12、8 kB）。
    for (by, limit) in [(1, 12 << 10), (-1, 16 << 10), (20, 16 << 10), (-20, 16 << 10), (2000, 16 << 10), (-3, 12 << 10)] {
        let (_, t) = tally(|| {
            log.with(|s| v.scroll_src(s, by));
            screen(&mut v, &log, 100, 40)
        });
        assert!(bytes_of(&t) <= limit && t.iter().all(|l| l.0 == 7 || l.0 == 8), "在点开的命令里滚 {by} 行：{t:?}");
    }
}

#[test]
fn an_item_that_left_the_viewport_is_not_counted_again_when_it_comes_back() {
    let log = heavy_log();
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 100, 40);
    // 从底部（长回答的末尾）跳到那句长话的开头：视口里是前一个回合的尾巴和这句话。再回到底部。
    v.top = Some((4, 0));
    let (rows, _) = tally(|| screen(&mut v, &log, 100, 40));
    assert!(rows[1].trim_start().starts_with("┃") && v.cache.iter().all(|l| l.item != 6 || l.rows.is_empty()), "回答不在视口里，它排好的行不留着");
    v.bottom();
    let (rows, t) = tally(|| screen(&mut v, &log, 100, 40));
    assert!(rows.iter().any(|r| r.contains("▣")));
    assert!(bytes_of(&t) <= 128 << 10, "回到 284 kB 的回答的末尾：{t:?}");
    // 收着的段：头一次进视口要把它的请求读一遍（数出概要），工具结果只读头尾；出去再回来不读。固定的那句话会盖着这一行，这里不要它。
    COLD.set(true);
    v.top = Some((5, 0));
    let (rows, t) = tally(|| screen(&mut v, &log, 100, 40));
    assert!(rows[1].contains("很长的命令") && rows[1].contains("1 tool"), "{rows:?}");
    assert!(t.iter().filter(|l| l.0 == 8 || l.0 == 9).all(|l| l.2 <= 1024), "工具结果只读头尾：{t:?}");
    v.bottom();
    screen(&mut v, &log, 100, 40);
    v.top = Some((5, 0));
    let (again, t) = tally(|| screen(&mut v, &log, 100, 40));
    assert_eq!(again, rows);
    assert!(t.iter().all(|l| l.0 >= 10), "收着的段出去再回来：{t:?}");
    // 留着的壳有数：行都放掉了，记号的总数有上限。
    let shells: Vec<&Laid> = v.cache.iter().filter(|l| l.rows.is_empty()).collect();
    assert!(shells.len() <= SHELLS && shells.iter().map(|l| l.marks.len() + l.subs.len()).sum::<usize>() <= SHELL_MARKS, "{}", shells.len());
}

#[test]
fn a_click_on_a_step_reads_that_step_and_not_the_whole_turn() {
    let _shown = opt::previews();
    // 一个 300 次请求的回合，展开着。点开中间的一步、换点另一步、合上：只读这几步所在的那几行日志。
    let mut lines = long_turn(300);
    lines.push(ANSWER.to_string());
    lines.push(END.to_string());
    let log = Log(lines, false, 0);
    let fresh = |open: u16| {
        // 先画一帧：头一帧定下宽度，视口会回到那一条的开头。
        let mut f = View::new(SessionId(0));
        screen(&mut f, &log, 60, 30);
        f.items[1].flags |= EXPANDED;
        f.items[1].open = open;
        f.touch(1, 2);
        f
    };
    let mut v = fresh(0);
    v.top = Some((1, 1500));
    let rows = screen(&mut v, &log, 60, 30);
    let total = v.items[1].h;
    let mut clicks = 0;
    for pick in [10, 20, 10, 10, 3, 3] {
        let rows_now = if clicks == 0 { rows.clone() } else { screen(&mut v, &log, 60, 30) };
        let y = rows_now.iter().enumerate().filter(|(_, r)| r.starts_with("  $ 第") || r.starts_with("  ✳ ")).map(|(y, _)| y).find(|&y| y >= pick).unwrap();
        let (_, t) = tally(|| {
            log.with(|s| v.click_src(s, y as u16, 0));
            screen(&mut v, &log, 60, 30)
        });
        clicks += 1;
        let lines_read = t.len();
        assert!(lines_read <= 40 && bytes_of(&t) <= 64 << 10, "第 {clicks} 次点击读了 {lines_read} 行日志：{t:?}");
        // 和另起一个界面、点开同一步、整段数出来的一模一样：行高、视口里的每一行。
        let mut f = fresh(v.items[1].open);
        f.top = v.top;
        assert_eq!(screen(&mut v, &log, 60, 30), screen(&mut f, &log, 60, 30), "第 {clicks} 次点击以后");
        assert_eq!(v.items[1].h, f.items[1].h);
    }
    assert_eq!(v.items[1].h, total, "都合上以后和原来一样高");
    // 上下滚过整段，每一帧都和整段数出来的一样。
    v.items[1].open = 0;
    let doc = whole_doc(&log, &|f| f.items[1].flags |= EXPANDED);
    v.bottom();
    scroll_all_over(&mut v, &log, &doc, 30);
    // 收起整段：几步、几条命令、几个错误索引里都有，只读它头尾两行。
    v.top = Some((0, 3));
    let rows = screen(&mut v, &log, 60, 30);
    let (after, t) = tally(|| {
        log.with(|s| v.click_src(s, 2, 0));
        screen(&mut v, &log, 60, 30)
    });
    assert!(rows[2].starts_with("  Ran 300 commands") && after[5] == rows[2] && after[7] == "  好了。", "{after:?}");
    assert!(t.iter().all(|l| l.0 <= 1 || l.0 >= 675) && bytes_of(&t) < 2 * CHUNK, "收起一个段读了中间的日志：{t:?}");
}

/// 排一步要看它那一行的时刻、思考、调用：放得进一块的一行只读一次。展开一段、改了宽度重排都一样。
#[test]
fn opening_a_run_of_steps_reads_a_line_once() {
    let mut lines = long_turn(500);
    let n = lines.len();
    // 正好一块大的，和差一个字节的。
    for size in [CHUNK - 1, CHUNK, CHUNK + 1] {
        let line = |fill: &str| format!(r#"{{"k":"assistant","reasoning":"{fill}\n{size}的思考，结尾是表情😀","calls":[{{"id":"d","name":"shell","args":"{{\"command\":\"echo {size}\",\"description\":\"{size}的命令，结尾是中文\"}}"}}],"usage":{{"input":10,"output":5}},"model":"m","first":1,"ms":2,"at":9000}}"#);
        lines.push(line(&"x".repeat(size - line("").len())));
        assert_eq!(lines.last().unwrap().len(), size);
        lines.push(r#"{"k":"tool","id":"d","name":"shell","ok":true,"output":"好\n","at":9001}"#.to_string());
    }
    // 没有思考、带两个调用的：先看的就是调用。
    let call = |n: u32| format!(r#"{{"id":"e{n}","name":"shell","args":"{{\"command\":\"echo {n}\",\"description\":\"一行里的第{n}个，结尾是中文\"}}"}}"#);
    lines.push(format!(r#"{{"k":"assistant","calls":[{},{}],"usage":{{"input":10,"output":5}},"model":"m","first":1,"ms":2,"at":9002}}"#, call(1), call(2)));
    lines.extend([1, 2].map(|n| format!(r#"{{"k":"tool","id":"e{n}","name":"shell","ok":true,"output":"好\n","at":9003}}"#)));
    lines.extend([ANSWER, END].map(String::from));
    let log = Log(lines, false, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 30);
    v.items[1].flags |= EXPANDED;
    v.touch(1, 2);
    for w in [60, 80] {
        let (rows, t) = tally(|| screen(&mut v, &log, w, 60));
        let sized = [CHUNK - 1, CHUNK, CHUNK + 1].map(|size| [format!("{size}的思考，结尾是表情😀"), format!("$ {size}的命令，结尾是中文")]);
        for want in sized.into_iter().flatten().chain([1, 2].map(|n| format!("$ 一行里的第{n}个，结尾是中文"))) {
            assert!(rows.iter().any(|r| r.contains(&want)), "没有「{want}」：{rows:#?}");
        }
        let steps: Vec<_> = t.iter().filter(|l| l.0 != n + 4 && l.0 < n + 9 && log::kind_of(log.0[l.0].as_bytes()) == log::ASSISTANT).collect();
        assert_eq!(steps.len(), 503);
        assert!(steps.iter().all(|l| l.1 == 1 && l.2 == log.0[l.0].len()), "宽 {w}：{:?}", steps.iter().find(|l| l.1 != 1));
    }
}

#[test]
fn the_frame_a_turn_ends_on_does_not_count_the_finished_turns_again() {
    // 前面有回合（视口里看得到它的概要），后面一个回合正跑着；它结束的那一帧只读新写下的几行。
    let mut log = whole();
    log.0.extend(whole().0);
    log.1 = true;
    log.0.truncate(11);
    let mut v = View::new(SessionId(0));
    let rows = screen(&mut v, &log, 60, 40);
    assert!(rows.iter().any(|r| r.contains("列目录 · 1 tool")), "{rows:?}");
    log.0.push(END.to_string());
    log.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
    let (rows, t) = tally(|| screen(&mut v, &log, 60, 40));
    assert!(rows.iter().filter(|r| r.contains("▣")).count() == 2);
    assert!(t.iter().all(|l| l.0 == 11), "回合结束的那一帧：{t:?}");
}

/// 思考后面的回答排版时从回答的值读起：思考一个字节也不读。
#[test]
fn a_reply_after_a_long_thought_is_read_from_where_the_reply_starts() {
    let thought = "很长的思考，结尾是中文😀\\n".repeat(8000);
    let lines = vec![
        r#"{"k":"user","text":"问，结尾是中文😀","at":1}"#.to_string(),
        format!(r#"{{"k":"assistant","reasoning":"{thought}","text":"{}回答的最后一段，结尾是中文😀","usage":{{"input":1,"output":2}},"model":"m","ms":3,"at":4}}"#, "回答的一行\\n".repeat(200)),
        r#"{"k":"end","reason":"completed","at":5}"#.to_string(),
    ];
    let log = Log(lines, false, 0);
    let size = log.0[1].len();
    assert!(size > 150_000);
    let mut v = View::new(SessionId(0));
    log.with(|s| v.sync(s));
    let (rows, t) = tally(|| screen(&mut v, &log, 80, 30));
    // 回答比一屏长，视口里只有它的末尾和结束行：步骤段不在视口里，不读。
    assert!(rows.iter().any(|r| r.contains("回答的最后一段，结尾是中文😀")) && !rows.iter().any(|r| r.contains("思考")), "{rows:?}");
    assert!(t.iter().filter(|r| r.0 == 1).all(|r| r.2 < 2 * CHUNK), "排回答读了 {t:?}（这一行 {size} 字节）");
}

/// 日志可能是别的程序写的：币种不是三个大写字母的不认，终端的控制字符（`\u{9b}`）也就到不了屏幕上。
#[test]
fn a_currency_that_is_not_three_capitals_is_left_out() {
    for (unit, want) in [("CNY", *b"CNY"), ("\u{9b}2", [0; 3]), ("元", [0; 3]), ("cny", [0; 3]), ("CN", [0; 3]), ("USDT", [0; 3])] {
        let line = format!(r#"{{"k":"assistant","text":"答😀","usage":{{"input":1,"output":1,"cost":420000000000,"currency":"{unit}"}},"model":"m","at":5}}"#);
        let cost = Log(vec![line], false, 0).with(|s| bill_of(s, 0, &mut Vec::new())).usage.cost;
        assert_eq!((cost.n, cost.unit), (420_000_000_000, want), "{unit:?}");
    }
}

/// 只读行尾看出来的用量、时刻，和整行解开来看的一样；看不出来的排法老老实实整行扫，结果也一样。
#[test]
fn the_tail_of_a_line_says_what_a_whole_scan_says() {
    let long = "很长的一段，结尾是中文。\\n".repeat(900);
    let tail = r#""usage":{"input":1234,"output":56,"cache_read":1000,"cache_write":0,"cost":4051190000,"currency":"CNY"},"model":"供应/模型\",\"usage\":{","first":120,"ms":900,"at":1700000000123}"#;
    let call = r#"{"id":"c1","name":"shell","args":"{\"description\":\"说明\",\"command\":\"ls\"}"}"#;
    let blank = "\\n \\t\\u3000".repeat(700);
    // （一行，只读尾巴看得出来吗）
    let lines: Vec<(String, bool)> = vec![
        (format!(r#"{{"k":"assistant","reasoning":"{long}",{tail}"#), true),
        (format!(r#"{{"k":"assistant","reasoning":"{long}","text":"好了。",{tail}"#), true),
        (format!(r#"{{"k":"assistant","reasoning":"{long}","text":" \n ",{tail}"#), true),
        (format!(r#"{{"k":"assistant","reasoning":"{long}","text":"{long}",{tail}"#), true),
        (format!(r#"{{"k":"assistant","reasoning":"想","text":"{long}",{tail}"#), true),
        (format!(r#"{{"k":"assistant","reasoning":"{long}","text":"{blank}字",{tail}"#), true),
        (format!(r#"{{"k":"assistant","reasoning":"{long}","text":"{blank}",{tail}"#), true),
        (format!(r#"{{"k":"assistant","reasoning":"{long}","text":"好了。","calls":[{call},{call}],{tail}"#), true),
        (format!(r#"{{"k":"assistant","reasoning":"{long}","calls":[{call}],{tail}"#), true),
        (format!(r#"{{"k":"assistant","reasoning":"{long}","calls":[],{tail}"#), true),
        (format!(r#"{{"k":"assistant","reasoning":"","text":"{long}",{tail}"#), true),
        (format!(r#"{{"k":"assistant","text":"{long}",{tail}"#), true),
        (format!(r#"{{"k":"assistant","text":"{long}","reasoning":"后想的",{tail}"#), true),
        (format!(r#"{{"k":"assistant","calls":[{call}],"reasoning":"{long}","text":"答",{tail}"#), true),
        (format!(r#"{{"k":"assistant", "reasoning":"{long}",{tail}"#), true),
        (format!(r#"{{"k":"assistant","text":"短的回答，结尾是中文😀",{tail}"#), true),
        (format!(r#"{{"k":"assistant","reasoning":"{long}","text":"答","at":5}}"#), false),
        (format!(r#"{{"k":"assistant","reasoning":"{long}","text":"答","calls":[{{"id":"c","usage":{{"input":7}}}}],"at":5}}"#), false),
        (r#"{"k":"assistant","text":"短的，没有用量😀","at":5}"#.to_string(), false),
        (format!(r#"{{"k":"user","text":"{long}","at":1700000000456}}"#), true),
        (r#"{"k":"user","text":"短的一句😀","at":1700000000457}"#.to_string(), true),
        (format!(r#"{{"k":"user","text":"{long}","at":17,"more":{{"at":5}}}}"#), false),
        (format!(r#"{{"k":"end","reason":"error","error":"{long}","at":1700000000789}}"#), true),
        (format!(r#"{{"k":"end","reason":"error","at":3,"error":"{long},\"at\":99}}"}}"#), false),
    ];
    let log = Log(lines.iter().map(|l| l.0.clone()).collect(), false, 0);
    for (i, (line, want)) in lines.iter().enumerate() {
        let (b, t) = tally(|| log.with(|s| bill_of(s, i as u32, &mut Vec::new())));
        assert_eq!(t.iter().map(|l| l.1).sum::<usize>() == 1 && bytes_of(&t) <= TAIL_READ, *want, "第 {i} 行读了 {t:?}");
        let n = |path: &[&str]| json::get(line, path).and_then(|v| v.as_u64()).unwrap_or(0);
        let mut model = String::new();
        json::get(line, &["model"]).map(|v| v.unescape_into(&mut model));
        assert_eq!((b.at, b.model.as_str(), b.first, b.ms), (n(&["at"]), model.as_str(), n(&["first"]), n(&["ms"])), "第 {i} 行");
        assert_eq!((b.usage.input, b.usage.output, b.usage.cache_read), (n(&["usage", "input"]), n(&["usage", "output"]), n(&["usage", "cache_read"])), "第 {i} 行");
        assert_eq!((b.usage.cost.n, b.usage.cost.unit), (n(&["usage", "cost"]), if line.contains("CNY") { *b"CNY" } else { [0; 3] }), "第 {i} 行");
        if *want && log::kind_of(line.as_bytes()) == log::ASSISTANT {
            assert!(line[b.from as usize..].starts_with(r#","usage":{"input":1234"#), "第 {i} 行");
        }
    }
    // 工具结果：成不成、是不是命令核心的索引里有，时刻在行尾；排法不一样的整行扫，结果一样。
    let tools = [
        (format!(r#"{{"k":"tool","id":"c1","name":"shell","ok":true,"output":"{long}","at":1700000000001}}"#), true),
        (format!(r#"{{"k":"tool","id":"c1","name":"view","ok":false,"output":"{long}","images":[{{"path":"/a.png","type":"image/png","size":3}}],"at":42}}"#), true),
        (format!(r#"{{"k":"tool","id":"c1","name":"shell","output":"{long}\"ok\":true,","ok":true,"at":42}}"#), true),
        (format!(r#"{{"k":"tool","id":"c1","name":"shell","ok":true,"at":42,"output":"{long},\"at\":7}}"}}"#), false),
        (r#"{"k":"tool","id":"c1","name":"shell","ok":true,"output":"短的","at":43}"#.to_string(), true),
    ];
    let log = Log(tools.iter().map(|l| l.0.clone()).collect(), false, 0);
    for (i, (line, bounded)) in tools.iter().enumerate() {
        let (b, t) = tally(|| log.with(|s| bill_of(s, i as u32, &mut Vec::new())));
        assert_eq!(b.at, json::get(line, &["at"]).unwrap().as_u64().unwrap(), "第 {i} 条工具结果");
        assert_eq!(bytes_of(&t) <= TAIL_READ, *bounded, "第 {i} 条工具结果（{} 字节）读了 {t:?}", line.len());
        let (bits, shell) = (bits_of(line).0, line.contains(r#""name":"shell""#));
        assert_eq!((bits & log::FAILED == 0, bits & log::COMMAND != 0), (line.contains(r#","ok":true,"#), shell), "第 {i} 条工具结果");
    }
}

#[test]
fn what_stays_after_an_item_is_counted_is_no_larger_than_what_it_holds() {
    // 点开 450 kB 那一行里的命令再画一帧：记号表数的时候是一个一个长出来的，数完了容量要还回去。
    let log = heavy_log();
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 100, 40);
    v.items[5].flags |= EXPANDED;
    v.items[5].open = 2;
    v.touch(5, 2);
    v.top = Some((5, 300));
    screen(&mut v, &log, 100, 40);
    for l in &v.cache {
        assert!(l.marks.capacity() <= l.marks.len() + 1 && l.subs.capacity() <= l.subs.len() + 1, "第 {} 条：记号 {} 个、容量 {}；里面的记号 {} 个、容量 {}", l.item, l.marks.len(), l.marks.capacity(), l.subs.len(), l.subs.capacity());
    }
    assert!(steps_laid(&v).subs.len() > 40);
    // 回答（72 个记号）也一样。
    v.bottom();
    screen(&mut v, &log, 100, 40);
    let l = v.cache.iter().find(|l| l.item == 6).unwrap();
    assert!(l.marks.len() > 60 && l.marks.capacity() == l.marks.len(), "{} {}", l.marks.len(), l.marks.capacity());
}

#[test]
fn a_thought_preview_is_fifteen_rows_on_a_very_wide_terminal_too() {
    let _shown = opt::previews();
    // 400 列的终端、一段不换行的中文思考：十五行要九千多字节，留的尾巴得跟着宽度走。
    let thought = "很宽的终端上的一段思考，一直不换行，结尾是中文。".repeat(600);
    let line = format!(r#"{{"k":"assistant","reasoning":"{thought}","calls":[{{"id":"c1","name":"shell","args":"{{\"command\":\"ls\"}}"}}],"usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2,"at":3000}}"#);
    for (live, width) in [(false, 400), (true, 400), (false, 250), (false, 60)] {
        let mut log = Log(vec![USER.to_string()], true, 0);
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, width, 40);
        if live {
            thought.as_bytes().chunks(999).for_each(|c| think(&mut v, std::str::from_utf8(c).unwrap()));
            call(&mut v, "c1", "shell", "{\"command\":\"ls\"}");
        } else {
            log.0.push(line.clone());
        }
        let rows = screen(&mut v, &log, width, 40);
        let n = rows.iter().filter(|r| r.trim_start().starts_with("│ ") && !r.contains("ls")).count();
        assert_eq!(n, THOUGHT, "宽 {width}（正在收：{live}）：预览 {n} 行");
        assert!(rows.iter().any(|r| r.trim_end().ends_with("结尾是中文。")));
    }
}

/// 一条内容超过 65534 行（行高是 16 位的）：前面的照常看、照常滚；最后一行写明后面省略了多少行，不是悄悄没了。
#[test]
fn an_item_longer_than_the_row_limit_says_how_much_is_left_out() {
    let text: String = (0..70_000).map(|i| format!("第{i}行，结尾是中文\\n")).collect();
    let answer: String = (0..36_000).map(|i| format!("第{i}段，结尾是中文\\n\\n")).collect();
    let log = Log(
        vec![
            format!(r#"{{"k":"user","text":"{text}","at":1000}}"#),
            format!(r#"{{"k":"assistant","text":"{answer}","usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2,"at":3000}}"#),
            END.to_string(),
        ],
        false,
        0,
    );
    let mut v = View::new(SessionId(0));
    let rows = screen(&mut v, &log, 60, 30);
    // 回答：36000 段、段间一个空行，一共 71999 行。显示 65533 行，最后一行写省略了 6466 行。
    assert_eq!(v.items[1].h, UNK - 1);
    assert_eq!(rows[26..29], ["  第32766段，结尾是中文", "  ⋮ 已省略 6466 行", ""], "{rows:?}");
    // 用户的话：上下各一个空行、70000 行字，一共 70002 行。
    v.top = Some((0, 65_500));
    let rows = screen(&mut v, &log, 60, 30);
    assert_eq!(v.items[0].h, UNK - 1);
    assert_eq!(rows[..2], ["┃ 第65499行，结尾是中文", "┃ 第65500行，结尾是中文"]);

    assert_eq!(rows[28..30], ["┃ 第65527行，结尾是中文", "┃ 第65528行，结尾是中文"]);
    // 中间任意一处：画的是那一行（记号里的行号不许绕回去）。
    for at in [1u16, 500, 20_000, 65_000] {
        v.top = Some((0, at));
        let (rows, t) = tally(|| screen(&mut v, &log, 60, 30));
        assert_eq!(rows[0], format!("┃ 第{}行，结尾是中文", at - 1));
        assert!(bytes_of(&t) <= 48 << 10, "{t:?}");
    }
    // 滚到这一条的末尾：最后一行是说明，下面接着是回答。往上、往下滚多少都不出错。
    v.top = Some((0, 65_520));
    let rows = screen(&mut v, &log, 60, 30);
    assert_eq!(rows[12..17], ["┃ 第65531行，结尾是中文", "  ⋮ 已省略 4469 行", "", "  第0段，结尾是中文", ""], "{rows:?}");
    for by in [70_000isize, -70_000, 65_535, -65_535, 200_000, -200_000, 1, -1] {
        log.with(|s| v.scroll_src(s, by));
        screen(&mut v, &log, 60, 30);
        top_is_valid(&mut v, &log);
    }
    log.with(|s| v.scroll_src(s, -200_000));
    assert_eq!(v.top, Some((0, 0)));
    log.with(|s| v.scroll_src(s, 70_000));
    assert_eq!(v.top, Some((1, 4466)));
    log.with(|s| v.scroll_src(s, 200_000));
    assert!(v.following());
    // 正在收的回答也超了：尾巴是从行号已经顶到头的记号接着数的，数出来的只少不多，写成「N+」；
    // 写进日志以后整条重数，是准数。
    let mut live = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &live, 60, 30);
    let said = answer.replace("\\n", "\n");
    let cut = said.char_indices().map(|c| c.0).find(|&i| i > said.len() / 2).unwrap();
    for part in [&said[..cut], &said[cut..]] {
        say(&mut v, part);
        screen(&mut v, &live, 60, 30);
    }
    say(&mut v, "最后一段，结尾是中文");
    v.top = Some((1, UNK - 10));
    let rows = screen(&mut v, &live, 60, 30);
    let note = rows.iter().find(|r| r.starts_with("  ⋮ 已省略 ")).unwrap_or_else(|| panic!("{rows:?}"));
    assert!(note.ends_with("+ 行") && v.items[1].h == UNK - 1, "{note}");
    live.0.push(log.0[1].replace("\\n\\n\"", "\\n\\n最后一段，结尾是中文\""));
    live.0.push(END.to_string());
    live.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
    let rows = screen(&mut v, &live, 60, 30);
    assert!(rows.contains(&"  ⋮ 已省略 6468 行".to_string()), "{rows:?}");
}

#[test]
fn a_segment_left_open_when_the_session_goes_idle_is_counted_again_even_out_of_view() {
    // 回合没有写下结束行就不忙了（出了岔子）：还没收口的那一段从展开的样子变成一行概要，它的行高要重数，
    // 哪怕这时它不在视口里、手里没有它排好的行。
    let mut lines = long_turn(40);
    lines.truncate(lines.len() - 1);
    let mut log = Log(lines, true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 30);
    let tall = v.items[1].h;
    v.top = Some((0, 0));
    screen(&mut v, &log, 60, 3);
    v.cache.retain(|l| l.item != 1);
    log.1 = false;
    v.bottom();
    let rows = screen(&mut v, &log, 60, 30);
    assert!(tall > 100 && v.items[1].h == 1, "{} {}", tall, v.items[1].h);
    assert_eq!(rows[..6], ["┃", "┃ 你好", "┃ 第二行😀", "┃", "", rows[5].as_str()]);
    assert!(rows[5].starts_with("  Ran 40 commands") && rows[6..].iter().all(String::is_empty), "{rows:?}");
}

#[test]
fn the_steps_kept_while_a_turn_runs_are_bounded_and_dropped_afterwards() {
    let mut lines = long_turn(40);
    lines.truncate(lines.len() - 1);
    let mut log = Log(lines, true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 30);
    assert!(!v.near.is_empty() && held_by(&v) <= NEAR_KEEP + NEAR_KEEP / 4, "{}", held_by(&v));
    // 再画几帧，照样不读日志。
    let before = BYTES.get();
    for _ in 0..3 {
        screen(&mut v, &log, 60, 30);
    }
    assert_eq!(BYTES.get(), before);
    // 回合走完、手里没有展开着的段：一步都不留。
    log.0.extend([ANSWER.to_string(), END.to_string()]);
    log.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
    screen(&mut v, &log, 60, 30);
    assert_eq!(v.near.capacity(), 0);
}

/// 正在收的回答界面只留最后一个作数的记号以后的那一截：随回答涨的那一份没有了。流式的每一帧不读日志、
/// 不向核心读；往上翻进正在收的回答时向核心读的有上限。排出来的行和写进日志以后从日志排的逐行相等。
#[test]
fn a_streaming_answer_keeps_only_its_open_tail() {
    let answer = format!("{}\n\n{}\n\n最后一段，结尾是表情😀", super::super::md_tests::big_answer(), super::super::md_tests::big_answer());
    assert!(answer.len() > 300_000);
    let mut log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 100, 40);
    let (mut kept, mut at, mut k) = (0, 0, 0);
    while at < answer.len() {
        let mut end = (at + 37).min(answer.len());
        while !answer.is_char_boundary(end) {
            end += 1;
        }
        say(&mut v, &answer[at..end]);
        at = end;
        k += 1;
        if k % 16 == 0 || at == answer.len() {
            let (bytes, said) = (BYTES.get(), SAID_BYTES.get());
            screen(&mut v, &log, 100, 40);
            assert_eq!((BYTES.get() - bytes, SAID_BYTES.get() - said), (0, 0), "流式的一帧什么都不读（第 {at} 字节）");
            kept = kept.max(v.live.tail.capacity() + v.live.map.capacity() * 8);
        }
    }
    // 没收尾的表格要从表头重排（列宽看整张表），手里那一截从它起：这里最大的一张表约 42 kB。
    assert!(kept <= 96 << 10, "手里留了 {kept} 字节");
    // 往上翻：每一帧向核心读的有上限。
    let idx = v.items.iter().rposition(|it| it.kind == Kind::Reply).unwrap() as u32;
    let h = v.items[idx as usize].h as usize;
    let (mut most, mut seen) = (0, Vec::new());
    for top in (0..h.saturating_sub(40)).rev().step_by(499) {
        v.top = Some((idx, top as u16));
        let said = SAID_BYTES.get();
        let got: Vec<Line> = log.with(|s| {
            v.sync(s);
            let at = v.lay(s, idx, (top as u16, 40));
            let l = &v.cache[at];
            l.rows[top - l.at as usize..top + 40 - l.at as usize].to_vec()
        });
        most = most.max(SAID_BYTES.get() - said);
        seen.push((top, got));
    }
    assert!(seen.len() > 20);
    // 写进日志：从日志排的和流式时排的逐行相等。
    log.0.push(format!(r#"{{"k":"assistant","text":"{}","usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","ms":9,"at":2000}}"#, esc(&answer)));
    let (mut fresh, mut all) = (View::new(SessionId(0)), View::new(SessionId(0)));
    screen(&mut fresh, &log, 100, 40);
    screen(&mut all, &log, 100, 40);
    let whole: Vec<Line> = log.with(|s| {
        let at = all.lay(s, idx, (0, UNK - 1));
        all.cache[at].rows.clone()
    });
    assert_eq!(whole.len(), h);
    for (top, got) in &seen {
        assert!(got[..] == whole[*top..top + 40], "第 {top} 行起");
    }
    // 同样往上翻写进日志的那一条：读的多出来的不超过从最近一处对得上的地方走到记号的那一段（`GAP` 加几截）。
    let mut from_log = 0;
    for (top, _) in &seen {
        fresh.top = Some((idx, *top as u16));
        let bytes = BYTES.get();
        log.with(|s| fresh.lay(s, idx, (*top as u16, 40)));
        from_log = from_log.max(BYTES.get() - bytes);
    }
    assert!(most <= from_log + 8192, "翻一次向核心读了 {most} 字节，日志里的读 {from_log} 字节");
}

/// 模型、命令、日志里来的字画出来以前都洗过：思考（正在收的和日志里的、预览和点开的全文）、工具名、说明、路径、
/// 命令预览、命令输出（跑着时的尾巴和点开的全文）、出错的那一行里，转义序列、C0、C1、DEL 一个都不进画出来的行，
/// 制表符换成空格。让后面的字反着排的那几个也一样，一行里只有它们、没有控制字符时也不漏。
#[test]
fn text_from_outside_never_reaches_a_row_with_control_characters() {
    rows_are_clean("头\x1b[31m红\x1b[0m\x01\u{9b}2J\u{85}\x7f\t\x1b]0;标题\x07尾😀");
    rows_are_clean("头\u{202e}反着\u{2069}尾\u{200f}😀");
}

fn rows_are_clean(bad: &str) {
    let e = |s: &str| esc(s);
    let args = e(&format!(r#"{{"description":"说明{bad}","command":"ls {bad}\necho {bad}"}}"#));
    let lines = vec![
        USER.to_string(),
        format!(r#"{{"k":"assistant","reasoning":"想{}\n第二行{}","calls":[{{"id":"c1","name":"shell","args":"{args}"}},{{"id":"c2","name":"view","args":"{}"}},{{"id":"c3","name":"工具{}","args":"{{}}"}}],"usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","ms":9,"at":2000}}"#, e(bad), e(bad), e(&format!(r#"{{"path":"/w/图{bad}.png"}}"#)), e(bad)),
        format!(r#"{{"k":"tool","id":"c1","name":"shell","ok":true,"output":"{}","at":3000}}"#, e(&format!("出{bad}\n第二行{bad}\n"))),
        format!(r#"{{"k":"tool","id":"c2","name":"view","ok":false,"output":"{}","at":3100}}"#, e(bad)),
        format!(r#"{{"k":"tool","id":"c3","name":"工具{}","ok":false,"output":"{}","at":3200}}"#, e(bad), e(bad)),
        format!(r#"{{"k":"end","reason":"error","error":"{}","at":4000}}"#, e(&format!("坏了{bad}\n第二行{bad}"))),
        USER.to_string(),
        format!(r#"{{"k":"assistant","text":"好","usage":{{"input":1,"output":1}},"model":"型{}","ms":9,"at":5000}}"#, e(bad)),
        r#"{"k":"end","reason":"completed","at":6000}"#.to_string(),
    ];
    let clean = |rows: &[Line], what: &str| {
        for r in rows {
            assert!(!r.text.contains(|c: char| c.is_control() || "\u{202e}\u{2069}\u{200f}".contains(c)), "{what}：{:?}", r.text);
        }
        rows.len()
    };
    for width in [100u16, 33, 12] {
        let log = Log(lines.clone(), false, 0);
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, width, 40);
        v.items[1].flags |= EXPANDED;
        for open in 0..5 {
            v.items[1].open = open;
            v.touch(1, 2);
            for idx in 0..v.items.len() as u32 {
                let n = log.with(|s| {
                    let at = v.lay(s, idx, (0, UNK - 1));
                    clean(&v.cache[at].rows, &format!("宽 {width} 第 {idx} 条 点开 {open}"))
                });
                assert!(n > 0);
            }
        }
    }
    // 正在收的：思考、调用名、正在流的参数、跑着时的输出尾巴。
    let log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    let _back = opt::Back;
    opt::OUTPUT_ROWS.set(10);
    screen(&mut v, &log, 60, 40);
    PENDING.set(esc(&format!("想{bad}\n第二行{bad}")));
    think(&mut v, &format!("想{bad}\n第二行{bad}"));
    call(&mut v, "1/c1", &format!("工具{bad}"), "{");
    call(&mut v, "1/c2", "shell", &format!(r#"{{"description":"说明{}","command":"ls"}}"#, e(bad)));
    tool_up(&mut v, "1/c2", ToolStatus::InProgress, Some("shell"), None, None);
    tool_up(&mut v, "1/c2", ToolStatus::InProgress, None, None, Some(&format!("出{bad}\n第二行{bad}\n")));
    for open in 0..2 {
        screen(&mut v, &log, 60, 40);
        let at = v.cache.iter().position(|l| v.items[l.item as usize].kind == Kind::Steps).unwrap();
        assert!(clean(&v.cache[at].rows.clone(), &format!("正在收，点开 {open}")) > 2);
        let idx = v.cache[at].item;
        v.items[idx as usize].open = 1;
        v.touch(idx, 2);
    }
    PENDING.set(String::new());
}

/// 回合在跑、最近那一次请求的记录比 `REC_KEEP` 重（长思考加十几行很长的命令）：命令每出一截输出重排一次那一步，
/// 不重读日志；留着的那一条只留画面要用的，不超过 `REC_KEEP`。
#[test]
fn a_heavy_step_of_a_running_turn_is_kept_small_and_not_read_again() {
    let thought = "想了很久的一段，结尾是中文。".repeat(800);
    let cmd: String = (0..12).map(|i| format!("echo {}{i} 中文😀\n", "x".repeat(1100))).collect();
    let args = esc(&format!(r#"{{"description":"长命令","command":"{}"}}"#, esc(&cmd)));
    let line = format!(r#"{{"k":"assistant","reasoning":"{}","calls":[{{"id":"c1","name":"shell","args":"{args}"}}],"usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2,"at":3000}}"#, esc(&thought));
    let log = Log(vec![USER.to_string(), line], true, 0);
    let mut v = View::new(SessionId(0));
    // 输出的预览开着（前台命令平常是 0 行，出输出根本不重排）：每一截输出都要重排这一步。
    let _back = opt::Back;
    opt::OUTPUT_ROWS.set(10);
    screen(&mut v, &log, 60, 30);
    let up = |v: &mut View, title, text| tool_up(v, "1/c1", ToolStatus::InProgress, title, None, text);
    up(&mut v, Some("长命令"), None);
    screen(&mut v, &log, 60, 30);
    for k in 0..5 {
        up(&mut v, None, Some("输出一行，结尾是中文😀\n"));
        let (rows, t) = tally(|| screen(&mut v, &log, 60, 30));
        assert!(rows.iter().any(|r| r.contains("输出一行，结尾是中文😀")), "{rows:?}");
        assert_eq!(t, [], "命令出第 {k} 截输出的那一帧");
    }
    assert!(!v.near.is_empty() && held_by(&v) <= 8 << 10, "留着的几步 {} 字节", held_by(&v));
}

/// 点开正在想的那一步，思考一截一截到，人停在哪都一样（最新的、标题、中间、滚开了）：每一帧和从头排的一样，手里留着的不随帧数、长度涨，
/// 新到的一截从手里的尾巴排，写满一段（[`win::GAP`]）才读一次盘。想完了、写进日志以后同样。
#[test]
fn an_opened_thought_still_arriving_reads_and_keeps_next_to_nothing_wherever_you_look() {
    let digits = |s: &[String]| s.iter().map(|l| if l.contains("思考") { l.chars().filter(|c| !c.is_ascii_digit() && !"ms.hk".contains(*c)).collect() } else { l.clone() }).collect::<Vec<String>>();
    // 短的几行、空行、长过几屏的一行、制表符、组合出来的表情。
    let piece = |i: usize| match i % 23 {
        3 => "\n\n".to_string(),
        5 => format!("\t- 缩进的第{i}条\\n\"引号\"👨‍👩‍👧é\n"),
        n @ 8..=19 => format!("第{i}截，这一行一直写到第 {n} 截还没有换行，word word"),
        _ => format!("第{i}截，正在想，结尾是中文😀\n"),
    };
    let _back = opt::Back;
    // 自动展开着的和人点开的一样。
    for (place, up, auto) in [("最新的", 0, 0), ("标题", 1, 0), ("中间", 2, 0), ("滚开了", 3, 0), ("自动展开，最新的", 0, 1), ("自动展开，中间", 2, 1)] {
        opt::EXPAND.set(auto);
        let mut log = Log(vec![USER.to_string()], true, 0);
        for k in 0..30 {
            log.0.push(asst(&format!("第{k}句")));
            log.0.push(USER.to_string());
        }
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 80, 40);
        let mut sent = String::from("  \n 开头\n");
        think(&mut v, &sent.clone());
        for i in 0..200 {
            sent.push_str(&piece(i));
            think(&mut v, &piece(i));
        }
        screen(&mut v, &log, 80, 40);
        let seg = v.seg.unwrap();
        v.items[seg as usize].open = 1 - auto as u16;
        v.touch(seg, 2);
        screen(&mut v, &log, 80, 40);
        match up {
            1 => v.top = Some((seg, 0)),
            2 => v.top = Some((seg, v.items[seg as usize].h / 2)),
            3 => v.top = Some((seg - 30, 0)),
            _ => {}
        }
        screen(&mut v, &log, 80, 40);
        let (mut read, mut most) = (0, 0);
        for i in 200..1500 {
            sent.push_str(&piece(i));
            think(&mut v, &piece(i));
            let (rows, t) = tally(|| screen(&mut v, &log, 80, 40));
            assert!(t.iter().all(|l| l.0 == LIVE), "{place} {t:?}");
            (read, most) = (read + bytes_of(&t), most.max(bytes_of(&t)));
            if i % 37 == 0 {
                let (top, laid) = (v.top, v.cache.iter().position(|l| l.item == seg).unwrap());
                let subs = &v.cache[laid].subs;
                assert!(subs.is_sorted_by(|a, b| a.off < b.off && a.rows < b.rows) && subs.len() <= sent.len() / 4096 + 1, "{place}：{} 字节的思考记了 {} 个记号", sent.len(), subs.len());
                assert!(v.cache[laid].rows.len() <= 2 * (40 + TAIL_SLACK), "{place}：留着 {} 行", v.cache[laid].rows.len());
                v.touch(seg, 2);
                v.live.open = Default::default();
                assert_eq!(digits(&screen(&mut v, &log, 80, 40)), digits(&rows), "{place}，第 {i} 截");
                assert_eq!(v.top, top);
            }
        }
        // 从头排的那几次不在里面。每写满一段读一次那一段。
        let wrote = esc(&sent).len();
        assert!(read <= 3 * wrote && most <= 16 << 10, "{place}：写了 {wrote} 字节，1300 帧读了 {read}，一帧最多 {most}");
        // 想完了、写进日志：接着原来的地方排，读一次末尾那一截。
        call(&mut v, "1/c0", "shell", r#"{"description":"列目录","command":"ls 目录😀"}"#);
        let (_, t) = tally(|| (0..20).for_each(|_| { v.touch_seg(); screen(&mut v, &log, 80, 40); }));
        assert_eq!(t, [], "{place}");
        let before = screen(&mut v, &log, 80, 40);
        let line = many_calls(1, "ls 目录😀", "列目录");
        log.0.push(line.replace(r#""reasoning":"想一想，结尾是中文""#, &format!(r#""reasoning":"{}""#, esc(&sent))));
        tool_up(&mut v, "1/c0", ToolStatus::InProgress, Some("列目录"), None, None);
        let (landed, t) = tally(|| screen(&mut v, &log, 80, 40));
        assert!(bytes_of(&t) < 40 << 10, "{place} {t:?}");
        if up > 0 {
            assert_eq!(digits(&landed), digits(&before), "{place}");
        }
        v.touch(seg, 2);
        assert_eq!(digits(&screen(&mut v, &log, 80, 40)), digits(&landed), "{place}");
        // 走完了、还点开着的：一路攒下的容量不留着。
        log.0.extend([result_of(0, true), END.to_string()]);
        log.1 = false;
        v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
        screen(&mut v, &log, 80, 40);
        for l in v.cache.iter().filter(|l| l.item == seg) {
            assert!(l.rows.capacity() <= 2 * l.rows.len() + 16 && l.subs.capacity() <= l.subs.len() + 1, "{place}：{} 行，容量 {}；记号 {} 个，容量 {}", l.rows.len(), l.rows.capacity(), l.subs.len(), l.subs.capacity());
        }
        (PENDING.set(String::new()), CALLS.set(Vec::new()));
    }
}

/// 输入框变矮、正文区高出几行（输入框最多 8 行，至多高 7 行）的那一帧不读盘：新露出来的行排视口的时候就多排好了，
/// 打字的回显不用等读盘。视口停在哪都一样（跳到每一条的各处，再变高）。
#[test]
fn the_body_growing_when_the_input_box_shrinks_reads_nothing() {
    let log = long_log();
    for width in [100u16, 47] {
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, width, 33);
        let total: Vec<u16> = (0..v.items.len()).map(|i| v.items[i].h).collect();
        for idx in 0..v.items.len() {
            for at in (0..total[idx].max(1)).step_by(37) {
                v.top = Some((idx as u32, at + (idx > 0) as u16));
                v.room = 7;
                screen(&mut v, &log, width, 33);
                v.room = 0;
                let (rows, t) = tally(|| screen(&mut v, &log, width, 40));
                assert!(t.is_empty(), "宽 {width}，停在第 {idx} 条第 {at} 行，变高的那一帧读了 {t:?}：{rows:?}");
            }
        }
    }
}


/// `text` 切成一截一截（每截 `n` 字节上下，不切开字）。
fn pieces(text: &str, n: usize) -> impl Iterator<Item = &str> {
    let mut at = 0;
    core::iter::from_fn(move || {
        let from = at;
        at = (from + n).min(text.len());
        while !text.is_char_boundary(at) {
            at += 1;
        }
        (from < at).then(|| &text[from..at])
    })
}

/// 一截一截地说 `text`（每截 37 字节，不切开字），每 16 截交给 `each`（说到第几个字节）。
fn say_in_pieces(v: &mut View, text: &str, each: &mut dyn FnMut(&mut View, usize)) {
    let mut at = 0;
    for (k, p) in pieces(text, 37).enumerate() {
        say(v, p);
        at += p.len();
        if k % 16 == 15 || at == text.len() {
            each(v, at);
        }
    }
}

/// 上一条长回答后面正在流一张长表格（或者一个长代码块），人往上翻走再回到底部：翻走的时候、回来以后，
/// 每一帧都不向核心读（核心那边是读盘上的日志文件），也不读日志。回来以后画的和一直跟着底部的一样。
#[test]
fn a_streaming_table_reads_nothing_after_scrolling_away_and_back() {
    let mut table = String::from("开头一段话，结尾是表情😀\n\n| 序号 | 名字 | 说明 |\n|---|---|---|\n");
    let mut code = String::from("开头一段话，结尾是宽字符，\n\n```rust\n");
    for i in 0..3000 {
        table.push_str(&format!("| {i} | 名字{i} | 一段说明文字，第 {i} 行，带中文😀 |\n"));
        code.push_str(&format!("let x{i} = \"一段说明文字，第 {i} 行，结尾是中文\";// 😀\n"));
    }
    let prev = asst(&"上一条回答的一行字，结尾是中文\n".repeat(400));
    for answer in [&table, &code] {
        let log = Log(vec![USER.to_string(), prev.clone(), USER.to_string()], true, 0);
        let (mut v, mut stay) = (View::new(SessionId(0)), View::new(SessionId(0)));
        screen(&mut v, &log, 100, 40);
        let (mut frames, mut back) = (0, Vec::new());
        SAID.with_borrow_mut(|p| p.clear());
        say_in_pieces(&mut v, answer, &mut |v, at| {
            // 说到 20 kB 时往上翻到上一条回答里，60 kB 时回到底部。
            let was = v.top;
            if (20_000..60_000).contains(&at) {
                v.top = Some((1, 0));
            } else if v.top == Some((1, 0)) {
                v.bottom();
            }
            let (said, wrote) = (SAID_BYTES.get(), v.wrote);
            let (rows, t) = tally(|| screen(v, &log, 100, 40));
            // 翻到上一条回答的那一帧读它那一行日志（翻页读盘另有测试卡着）。
            let bytes: usize = if was != v.top && v.top.is_some() { 0 } else { t.iter().filter(|l| l.0 != LIVE).map(|l| l.2).sum() };
            // 两种帧向核心读一次（核心那边是读盘）：回答头一次比视口高、停到它开头的那一帧（见 `View::wrote`），开头那几行
            // 在手里那一截以前；回到底部的那一帧，最后一个记号以后不够一屏，往前补的那几行也是（量到 11,076 字节）。
            let once = wrote != v.wrote || was.is_some() && v.top.is_none();
            let got = SAID_BYTES.get() - said;
            assert!(got <= 16 << 10 && (once || got == 0) && bytes == 0, "说到第 {at} 字节的那一帧读日志 {bytes} 字节、向核心读 {got} 字节");
            frames += 1;
            if at >= 60_000 {
                back.push(rows);
            }
        });
        assert!(frames > 300 && back.len() > 200);
        // 一直跟着底部的另一份：60 kB 以后每一帧画的一样（两份都停在回答的开头，见 `wrote`；这里比的是翻回来的那一份）。
        SAID.with_borrow_mut(|p| p.clear());
        screen(&mut stay, &log, 100, 40);
        let mut k = 0;
        say_in_pieces(&mut stay, answer, &mut |v, at| {
            v.bottom();
            v.wrote = u32::MAX;
            let rows = screen(v, &log, 100, 40);
            if at >= 60_000 {
                assert_eq!(rows, back[k], "说到第 {at} 字节");
                k += 1;
            }
        });
        assert_eq!(k, back.len());
    }
}

/// 正在收的回答头一次排以前已经到了两大截（中间没有画帧）：手里那一截不在收字的时候丢，头一帧以后的每一帧
/// 都不向核心读。
#[test]
fn a_streaming_table_first_laid_late_reads_nothing() {
    let mut table = String::from("开头，结尾是表情😀\n\n| 序号 | 说明 |\n|---|---|\n");
    for i in 0..400 {
        table.push_str(&format!("| {i} | 一段说明文字，第 {i} 行，带中文😀 |\n"));
    }
    let log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 100, 40);
    SAID.with_borrow_mut(|p| p.clear());
    let half = table.as_bytes()[..table.len() / 2].iter().rposition(|&b| b == b'\n').unwrap() + 1;
    say(&mut v, &table[..half]);
    say(&mut v, "| 甲 ");
    // 头一帧回答已经比视口高，停到它的开头：开头那几行在手里那一截（从表头起）以前，向核心读一次。
    let (first, t) = tally(|| screen(&mut v, &log, 100, 40));
    assert!(t.iter().all(|l| l.0 == LIVE) && bytes_of(&t) <= 2 * CHUNK, "{t:?}");
    assert!(first[2].contains("开头，结尾是表情😀"), "{first:?}");
    say_in_pieces(&mut v, &table[half..], &mut |v, at| {
        let (bytes, said) = (BYTES.get(), SAID_BYTES.get());
        screen(v, &log, 100, 40);
        assert_eq!((BYTES.get() - bytes, SAID_BYTES.get() - said), (0, 0), "又说了 {at} 字节的那一帧");
    });
}

/// 正在收的回答界面手里留着多少字节：那一截的容量加对照表。
fn tail_held(v: &View) -> usize {
    v.live.tail.capacity() + v.live.map.capacity() * 8
}

/// 一条长回答：一段一段的话（每段折成七八行；3 MB 也不到一条的行数上限），`n` 字节上下。
fn prose(n: usize) -> String {
    let mut s = String::from("开头一段话，结尾是表情😀\n\n");
    for i in 0.. {
        if s.len() >= n {
            break;
        }
        s.push_str(&format!("第 {i} 段，{}结尾是中文。\n\n", "这是一段说明文字，写得长一点，".repeat(18)));
    }
    s
}

/// 不画帧的时候（配置器开着、窗口太小）核心照样一截一截报、界面照样对账，只是没有人排正在收的回答：手里那一截
/// 不随回答涨（新到的攒过 `UNLAID` 就在对账时排一次），这期间不读日志、不向核心读。再画帧时画的和一直画着的那一份
/// 一样，以后的每一帧照旧什么都不读。`shown`：停止画帧以前这条回答排没排过。
#[test]
fn an_answer_arriving_while_no_frame_is_drawn_keeps_a_bounded_tail() {
    let text = prose(3_000_000);
    let (head, rest) = text.split_at(text[..3000].rfind('\n').unwrap() + 1);
    let log = Log(vec![USER.to_string()], true, 0);
    // 一直画着的那一份（每 512 截一帧）。
    let mut stay = View::new(SessionId(0));
    screen(&mut stay, &log, 100, 40);
    SAID.with_borrow_mut(|p| p.clear());
    for (k, p) in pieces(&text, 37).enumerate() {
        say(&mut stay, p);
        log.with(|s| stay.sync(s));
        if k % 512 == 0 {
            screen(&mut stay, &log, 100, 40);
        }
    }
    stay.bottom();
    stay.wrote = u32::MAX;
    let want = screen(&mut stay, &log, 100, 40);
    assert!(want.iter().any(|r| r.contains("这是一段说明文字")), "{want:?}");
    for shown in [true, false] {
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 100, 40);
        SAID.with_borrow_mut(|p| p.clear());
        if shown {
            say(&mut v, head);
            screen(&mut v, &log, 100, 40);
        }
        let mut most = 0;
        let (_, t) = tally(|| {
            for p in pieces(if shown { rest } else { &text }, 37) {
                say(&mut v, p);
                log.with(|s| v.sync(s));
                most = most.max(tail_held(&v));
            }
        });
        assert!(most <= 4 * UNLAID, "排过：{shown}；不画帧收 3 MB，手里最多留了 {most} 字节");
        assert!(t.is_empty(), "排过：{shown}；不画帧的时候读了 {t:?}");
        // 再画帧：头一帧停到回答的开头（见 `View::wrote`），开头那几行向核心读一次；回到底部和一直画着的一样。
        let (_, t) = tally(|| screen(&mut v, &log, 100, 40));
        assert!(t.iter().all(|l| l.0 == LIVE) && bytes_of(&t) <= 2 * CHUNK, "排过：{shown}；{t:?}");
        v.bottom();
        assert_eq!(screen(&mut v, &log, 100, 40), want, "排过：{shown}");
        say_in_pieces(&mut v, "\n\n后面接着说的一段，结尾是表情😀\n\n", &mut |v, at| {
            let (_, t) = tally(|| screen(v, &log, 100, 40));
            assert!(t.is_empty(), "排过：{shown}；又说了 {at} 字节的那一帧读了 {t:?}");
        });
        assert!(tail_held(&v) <= 4 * UNLAID);
    }
    // 回答开头先来了一大片空白（还没有条目可排）：照样不攒；有了字以后画得出来，以后的帧不读。
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 100, 40);
    SAID.with_borrow_mut(|p| p.clear());
    for _ in 0..3000 {
        say(&mut v, "  \n\n \n");
        log.with(|s| v.sync(s));
        assert!(tail_held(&v) <= 4 * UNLAID && v.items.len() == 1);
    }
    say(&mut v, "总算有字了，结尾是表情😀\n\n");
    let rows = screen(&mut v, &log, 100, 40);
    assert!(rows.iter().any(|r| r.trim() == "总算有字了，结尾是表情😀"), "{rows:?}");
    say(&mut v, "第二段，结尾是中文");
    screen(&mut v, &log, 100, 40);
    say(&mut v, "。");
    let (rows, t) = tally(|| screen(&mut v, &log, 100, 40));
    assert!(t.is_empty() && rows.iter().any(|r| r.trim() == "第二段，结尾是中文。"), "{t:?} {rows:?}");
}

/// 切回一个后台正在说长回答的会话（新的界面，核心把已经到了的字一块一块重放，中间不对账、不画帧），或者窗口从一开始
/// 就太小（从没画过）：手里那一截不随回答涨。头一帧把回答从头数一遍（向核心读，只这一次），画的和一直显示着这个会话的
/// 那一份一样；以后的每一帧什么都不读，正在流的表格也一样（列宽还没定的，它从表头起的那一截头一帧以后补在手里）；
/// 往上翻到回答中间读的有上限（对照表是头一帧顺路补的）。
#[test]
fn an_answer_that_arrived_before_the_first_frame_keeps_a_bounded_tail_and_is_read_once() {
    let table = |n: usize| {
        let mut table = String::from("开头一段话，结尾是表情😀\n\n| 序号 | 名字 | 说明 |\n|---|---|---|\n");
        (0..n).for_each(|i| table.push_str(&format!("| {i} | 名字{i} | 一段说明文字，第 {i} 行，带中文😀 |\n")));
        table
    };
    let more = "| 后来 | 名字 | 接着到的一行，结尾是中文 |\n".repeat(40);
    for (text, is_table) in [(prose(400_000), false), (table(600), true), (table(3000), true)] {
        let log = Log(vec![USER.to_string()], true, 0);
        // 一直显示着这个会话的那一份。
        let mut stay = View::new(SessionId(0));
        screen(&mut stay, &log, 100, 40);
        SAID.with_borrow_mut(|p| p.clear());
        say_in_pieces(&mut stay, &text, &mut |v, at| {
            if at % 64 == 0 {
                screen(v, &log, 100, 40);
            }
        });
        stay.bottom();
        stay.wrote = u32::MAX;
        let want = screen(&mut stay, &log, 100, 40);
        let raw = SAID.with_borrow(|p| p.len());
        for replayed in [true, false] {
            let mut v = View::new(SessionId(0));
            log.with(|s| v.sync(s));
            let mut most = 0;
            if replayed {
                for p in pieces(&text, 6000) {
                    v.update(&Update::AgentMessageChunk { text: p });
                    most = most.max(tail_held(&v));
                }
                v.live.note(raw as u32);
                log.with(|s| v.sync(s));
            } else {
                SAID.with_borrow_mut(|p| p.clear());
                for p in pieces(&text, 37) {
                    say(&mut v, p);
                    log.with(|s| v.sync(s));
                    most = most.max(tail_held(&v));
                }
            }
            let name = format!("表格：{is_table}、重放：{replayed}");
            assert!(most <= 4 * UNLAID, "{name}；没画过的时候收 {} 字节，手里最多留了 {most} 字节", text.len());
            v.wrote = u32::MAX;
            let (rows, t) = tally(|| screen(&mut v, &log, 100, 40));
            assert_eq!(rows, want, "{name}");
            assert!(t.iter().all(|l| l.0 == LIVE) && bytes_of(&t) <= 3 * raw + 8 * CHUNK, "{name}；头一帧读了 {t:?}（回答的原文 {raw} 字节）");
            // 列宽还没定的表格手里那一截从表头起，别的至多是最后一个记号以后的。
            let kept = tail_held(&v);
            assert!(if is_table && text.len() < LOOK { kept >= text.len() - 100 } else { kept <= 4 * UNLAID }, "{name}；头一帧以后手里留着 {kept} 字节");
            say_in_pieces(&mut v, if is_table { &more } else { "\n\n后面接着说的一段，结尾是表情😀\n\n" }, &mut |v, at| {
                let (_, t) = tally(|| screen(v, &log, 100, 40));
                assert!(t.is_empty(), "{name}；又说了 {at} 字节的那一帧读了 {t:?}");
            });
            if !is_table {
                let idx = v.items.iter().rposition(|it| it.kind == Kind::Reply).unwrap() as u32;
                for top in [v.items[idx as usize].h / 2, v.items[idx as usize].h / 5] {
                    v.top = Some((idx, top));
                    let (_, t) = tally(|| screen(&mut v, &log, 100, 40));
                    assert!(bytes_of(&t) <= 8 * CHUNK, "{name}；翻到第 {top} 行的那一帧读了 {t:?}");
                }
            }
            // 接着到的字也在核心那边：下一种情况从原来的那一截重来。
            SAID.with_borrow_mut(|p| p.truncate(raw));
        }
    }
}

/// 正在收的几种长得出奇的东西：几百 kB 的表格（后面的格子比前面的宽、比列宽长）、一行没有换行的话、中间没有空行的话、
/// 代码块里的一行。手里那一截都有上限，每一帧什么都不读；排出来的行（一共几行、中途翻到的几处、末尾）和写进日志以后从日志
/// 排的一样；一个字都不丢。
#[test]
fn a_huge_table_line_or_paragraph_still_arriving_is_not_kept_whole() {
    let mut table = String::from("开头，结尾是表情😀\n\n| 序号 | 说明 |\n|---|:-:|\n");
    for i in 0..5000 {
        table.push_str(&format!("| {i} | {}第 {i} 行，带中文😀 |\n", "一段说明，".repeat(i % 7 + i / 400)));
    }
    let line = "一整行没有换行的话，word 2. 和 # 中文混着 **粗的**、`- 代码`，".repeat(4000);
    let lines = "一行话，结尾是中文\n接着的 *一行*，`代码`😀\n".repeat(4000);
    let code = format!("```js\n{}\n```\n后面的话", "let 变量=[1,2,\"中文😀\"];".repeat(9000));
    let log = Log(vec![USER.to_string()], true, 0);
    // 表格的头一截收全以前列宽还会变，那时排的不拿来比。
    for (name, text, most, from) in [("表格", &table, 2 * LOOK, 2 * LOOK), ("一行", &line, 6 * LONG, 0), ("没有空行", &lines, 6 * LONG, 0), ("代码", &code, 6 * LONG, 0)] {
        assert!(text.len() > 200_000, "{name}");
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 100, 40);
        SAID.with_borrow_mut(|p| p.clear());
        let (mut held, mut read, mut at, mut seen) = (0, 0, 0, Vec::new());
        for (k, p) in pieces(text, 700).enumerate() {
            say(&mut v, p);
            at += p.len();
            let (_, t) = tally(|| screen(&mut v, &log, 100, 40));
            read += (bytes_of(&t) > 0) as usize;
            held = held.max(tail_held(&v));
            v.bottom();
            if k % 97 == 96 && at > from {
                let top = (k * 131) % (v.items[1].h as usize - 40);
                let i = log.with(|s| v.lay(s, 1, (top as u16, 40)));
                let l = &v.cache[i];
                seen.push((top, l.rows[top - l.at as usize..][..40].to_vec()));
            }
        }
        assert!(held <= most, "{name}：{} 字节的回答，手里最多留了 {held} 字节", text.len());
        // 头一次比视口高的那一帧停到开头、每一次翻到中间以后回来的那一帧，各向核心读一次。
        assert!(read <= 1 + seen.len() && seen.len() > 2, "{name}：{read} 帧里读了东西");
        let mut done = Log(log.0.clone(), true, 0);
        done.0.push(asst(text));
        let (h, mut all) = (v.items[1].h as usize, View::new(SessionId(0)));
        screen(&mut all, &done, 100, 40);
        let i = done.with(|s| all.lay(s, 1, (0, UNK - 1)));
        let whole = &all.cache[i].rows;
        assert_eq!(whole.len(), h, "{name}");
        let i = log.with(|s| v.lay(s, 1, (h as u16 - 40, 40)));
        let l = &v.cache[i];
        seen.push((h - 40, l.rows[h - 40 - l.at as usize..].to_vec()));
        for (top, got) in &seen {
            assert!(got[..] == whole[*top..top + 40], "{name}：第 {top} 行起");
        }
        let flat = |s: &str| s.chars().filter(|c| !c.is_whitespace() && !"*`|│┌┬┐├┼┤└┴┘─╭:-".contains(*c)).collect::<String>();
        let got: String = whole.iter().map(|r| flat(&r.text)).collect();
        // 表格里折成几行的格子和旁边的格子交错着，只数字数。
        let same = if name == "表格" { got.chars().count() == flat(text).chars().count() } else { got == flat(text).replacen("js", "codejs", 1) };
        assert!(same, "{name}：丢了字");
    }
}

/// 一帧送到终端的原样字节：字和样式都在里面。
fn frame(v: &mut View, log: &Log, w: u16, h: u16) -> Vec<u8> {
    let mut scr = Screen::default();
    scr.reset(w, h);
    log.with(|s| {
        v.sync(s);
        v.draw_src(s, &mut scr, &Geo::flush(w, h + 5), (0, h), 0, &mut Line::new())
    });
    scr.pending().to_vec()
}

/// 随便拼的一篇，里面有长过 `n` 字节的一行：放在话里、代码块、标题、表格的一格，外面随便套着列表、引用。`tame`：只用前 21 个词，长的那一行顶格。
/// 表格后面总空一行：紧跟着的一行没有竖线也算表格的一格，切开就多一格。
fn long_lined(rnd: &mut dyn FnMut(usize) -> usize, n: usize, tame: bool) -> String {
    const WORDS: [&str; 34] = [
        "中文的话，", "word ", "👨‍👩‍👧‍👦", "e\u{301}e\u{301}", "\x1b[38;5;200m红\x1b[0m", "🇨🇳🇯🇵", "**粗 的**，", "`a b`、", "2. ", " - x", " # 号", "**看** `的 代码`，",
        "放在 ~/.cache 里，", "3 * 4 等于 12，", "`SELECT * FROM t`，", "``有 ` 的``，", "所有 *.rs ",
        "***粗 斜***，", "**粗的 *斜 的***，", "***斜 的* 粗的**，", "**粗 的***斜 的*，", "2**10，",
        "[看 *这里*](http://x.y/z)", "1️⃣", "\\*", "<br>", "～～ ", "snake_case ", "> ", "👍🏽", "。）", "http://a.b/c?d=e，", "&amp;", "{\"键\":[1,2]},",
    ];
    let words = |rnd: &mut dyn FnMut(usize) -> usize, n: usize, code: bool| {
        let mut s = String::from("头");
        // 有的行没有转义序列、制表符：那样的才在行的中间记记号。
        let (plain, few) = (rnd(2) == 0, rnd(3) == 0);
        // `*.rs` 单着的星号会和后面 `***` 里的一个配成一对，切开就配不上了：要比样式的，一行里只有其中一样。
        let not = if n % 2 == 0 { "***" } else { "*.rs" };
        while s.len() < n {
            let w = WORDS[rnd(if few { 4 } else if tame { 21 } else { WORDS.len() })];
            s += if plain && w.contains('\x1b') || tame && w.contains(not) { "字" } else { w };
            if code && !plain && rnd(40) == 0 {
                s.push('\t');
            }
        }
        s
    };
    let (mut out, big) = (String::from("开头一段，**粗**\n\n"), rnd(3));
    for k in 0..3 {
        let len = if k == big { n + rnd(n) } else { rnd(200) };
        let (head, rest) = [("", ""), ("", ""), ("- ", "  "), ("> ", "> "), ("1. ", "   "), ("> - ", ">   "), ("- 1. ", "     ")][if tame && k == big { 0 } else { rnd(7) }];
        match rnd(5) {
            0 | 1 => out += &format!("{head}{}\n{rest}跟着的一行，`代码`\n", words(rnd, len, false)),
            2 => out += &format!("{head}看这个：\n{rest}```js\n{rest}{}\n{rest}第二行\n{rest}```\n", words(rnd, len, true)),
            3 => out += &format!("{head}# {}\n", words(rnd, len, false)),
            _ => {
                let (a, b) = (words(rnd, 30, false), words(rnd, len, false));
                let (a, b) = if rnd(2) == 0 { (a, b) } else { (b, a) };
                out += &format!("{head}| 名字 | 说明 | 备注 |\n{rest}|---|:-:|---|\n{rest}| {a} | {b} | 备注一 |\n{rest}| 乙 | 短 | 😀 |\n\n");
            }
        }
        out += &["\n", "\n后面一段，**粗**、`代码`\n\n", ""][rnd(3)];
    }
    out + "\n1. 第一步\n2. 第二步，注意**备份**\n"
}

/// 每个字和它的样式，不管在哪换行。
fn flat(rows: &[Line]) -> Vec<(char, Sty)> {
    let sty = |l: &Line, i: usize| l.spans[l.spans.partition_point(|s| s.0 as usize <= i)].1;
    rows.iter().flat_map(|l| l.text.char_indices().filter(|c| !c.1.is_whitespace() && c.1 != '│').map(|(i, c)| (c, sty(l, i)))).collect()
}

/// 粗体和斜体开在一起、收在一起、收了一样又开另一样的（`***`）：太长的一行切开以后，字和样式都和整行一起排的一样，不管切口落在哪。
#[test]
fn a_long_line_is_not_cut_inside_stars_that_open_or_close_together() {
    let laid = |text: &str| {
        let mut rows = Vec::new();
        super::super::md::layout(text, 90, &mut rows);
        flat(&rows)
    };
    for one in ["***粗 斜***后面，", "**粗的 *斜 的***后面，", "*斜的 **粗 的***后面，", "***斜 的* 粗的**后面，", "**粗 的***斜 的*后面，", "*斜 的***粗 的**后面，"] {
        for pad in 0..20 {
            let text = "垫".repeat(pad) + &one.repeat(LONG * 3 / 2 / one.len());
            let (a, b) = text.split_at(long(&text, 0).unwrap());
            assert!([laid(a), laid(b)].concat() == laid(&text), "{one} 前面垫 {pad} 个字，切在 {}✂{}", &a[a.ceil_char_boundary(a.len() - 30)..], &b[..b.floor_char_boundary(30)]);
        }
    }
}

/// 正在收的回答里有超过 16 kB 的一行：一次全到、一个字节一个字节、随便切碎，流着的每一帧和同样的字头一次画的一样，流完和从日志排的一样。
/// 切不开的（列表、引用、缩进着的、表格、标题、带转义序列的）和整行一起排的逐字、逐样式一样，后面的几段也没有跑到别的块里去；
/// 切得开的多几次换行，字和样式照旧（正好切在一个链接、一个转义中间的除外）。
#[test]
fn a_line_too_long_to_keep_looks_the_same_however_it_arrives() {
    let given = std::env::var(own!("TEST_SEED")).ok();
    let mut seed = given.as_ref().map_or(20261222, |s| s.parse::<u64>().unwrap());
    let mut rnd = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let mut same = 0;
    for round in 0..24 {
        let tame = rnd(2) == 0;
        let text = long_lined(&mut rnd, LONG + 2000, tame);
        let w = [100u16, 60, 34][rnd(3)];
        let laid = |text: &str, one: &mut Vec<Line>| {
            let done = Log(vec![USER.to_string(), asst(text)], true, 0);
            let mut all = View::new(SessionId(0));
            frame(&mut all, &done, w, 40);
            let i = done.with(|s| all.lay(s, 1, (0, UNK - 1)));
            super::super::md::layout(text, all.width, one);
            all.cache[i].rows.clone()
        };
        // 代码的颜色也不跨过切口：和整行一起排的，照不着色的比。
        let mut one = Vec::new();
        let (whole, dim) = (laid(&text, &mut Vec::new()), laid(&super::super::md_tests::dull(&text), &mut one));
        // 顶格的普通的字、代码才切。
        let cut = text.split('\n').any(|l| l.len() > LONG && l.starts_with('头') && !l.contains(['|', '\x1b']));
        same += !cut as usize;
        let good = if !cut { dim == one } else { !tame || flat(&dim) == flat(&one) };
        assert!(good && dim.last() == one.last(), "第 {round} 篇，宽 {w}：和整行一起排的不一样");
        for way in 0..3 {
            let log = Log(vec![USER.to_string()], true, 0);
            SAID.with_borrow_mut(|p| p.clear());
            let mut v = View::new(SessionId(0));
            frame(&mut v, &log, w, 40);
            let (mut at, mut k, every) = (0, 0, [1, 4999, 19][way]);
            while at < text.len() {
                let to = text.ceil_char_boundary((at + [text.len(), 1, rnd(900) + 1][way]).min(text.len()));
                say(&mut v, &text[at..to]);
                (at, k) = (to, k + 1);
                if way != 1 || k % 61 == 0 || at == text.len() {
                    frame(&mut v, &log, w, 40);
                    v.bottom();
                }
                if k % every == 0 || at == text.len() {
                    let got = frame(&mut v, &log, w, 40);
                    let mut fresh = View::new(SessionId(0));
                    log.with(|s| fresh.sync(s));
                    fresh.update(&Update::AgentMessageChunk { text: &text[..at] });
                    frame(&mut fresh, &log, w, 40);
                    fresh.bottom();
                    assert!(got == frame(&mut fresh, &log, w, 40), "第 {round} 篇，宽 {w}，第 {way} 种流法：到第 {at} 字节的一帧和头一次画的不一样");
                }
            }
            let i = log.with(|s| v.lay(s, 1, (0, UNK - 1)));
            assert!(v.cache[i].rows == whole, "第 {round} 篇，宽 {w}，第 {way} 种流法：流完和从日志排的不一样");
        }
    }
    assert!(given.is_some() || (6..=18).contains(&same), "{same} 篇切不开");
}

/// 正在收回答的时候，日志在外面被截短、改过：从那里读回来的不是收到的字，位置会落在半个字上。边收边翻、改窗口大小、隔一阵才画，都不崩；
/// 收完以后照日志重建，和重新打开的一样。
#[test]
fn an_answer_whose_log_is_changed_outside_meanwhile_still_ends_whole() {
    const WORDS: &[&str] = &["正在收，", "😀", "a", "é", " ", "\n", "\n\n", "**粗**", "`代码`", "\"引号\"", "\n- 一项", "\n\n| 表 | b |\n|---|---|\n| 一 | 二😀 |\n\n"];
    let given = std::env::var(own!("TEST_SEED")).ok();
    let mut seed = given.as_ref().map_or(20261224, |s| s.parse::<u64>().unwrap());
    let mut rnd = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    for round in 0..20 {
        let mut log = Log(vec![USER.to_string()], true, 0);
        let (mut v, mut text, mut raw) = (View::new(SessionId(0)), String::new(), 0);
        SAID.with_borrow_mut(|p| p.clear());
        // 有的先收一阵才画头一帧：手里那一截的前面已经丢了，要读回来补上。
        let blind = [0, 0, 20][rnd(3)];
        for step in 0..40 {
            let piece: String = (0..rnd(200)).map(|_| WORDS[rnd(WORDS.len())]).collect();
            text += &piece;
            raw += esc(&piece).len() as u32;
            SAID.with_borrow_mut(|p| {
                p.push_str(&esc(&piece));
                if rnd(5) == 0 {
                    let cut = p.floor_char_boundary(rnd(p.len() + 1));
                    match rnd(3) {
                        0 => p.truncate(cut),
                        1 => drop(p.drain(..p.floor_char_boundary(3))),
                        _ => p.insert_str(cut, ["x", "挪", "\\n"][rnd(3)]),
                    }
                }
            });
            v.update(&Update::AgentMessageChunk { text: &piece });
            // 位置照写出去的字节数，不看文件。
            v.live.note(raw);
            if step >= blind && rnd(3) > 0 {
                if rnd(2) == 0 {
                    v.bottom();
                } else if let Some(i) = v.items.iter().rposition(|it| it.kind == Kind::Reply) {
                    v.top = Some((i as u32, rnd(v.items[i].h.max(1) as usize) as u16));
                }
                frame(&mut v, &log, [100, 60, 34][rnd(3)], 30);
            }
        }
        // 收完以后核心看出文件变了，重建过索引（见 [`Log::sync`](log::Log::sync)）。
        log.0.extend([asst(&text), END.to_string()]);
        (log.1, log.2) = (false, 1);
        v.update(&Update::TurnMeta { model: "m", ms: 2, usage: spent(1, 1, 0), first_ms: 1 });
        v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
        v.bottom();
        assert!(frame(&mut v, &log, 60, 30) == frame(&mut View::new(SessionId(0)), &log, 60, 30), "第 {round} 篇");
    }
}

/// 点开的一步里有很长的一行，它的日志在外面被改过：滚到中间是从记着的一处接着排，那里现在是别的字，位置会落在半个字上。上下滚都不崩；
/// 核心重建索引以后和重新打开的一样。
#[test]
fn an_opened_step_whose_log_is_changed_outside_can_still_be_scrolled() {
    let long = "很长的一行 a one 😀，".repeat(900) + "结尾是表情😀";
    let args = esc(&format!(r#"{{"description":"长命令","command":"{}"}}"#, esc(&long)));
    let lines = [
        USER.to_string(),
        format!(r#"{{"k":"assistant","reasoning":"{long}","calls":[{{"id":"c1","name":"shell","args":"{args}"}}],"usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2,"at":3000}}"#),
        format!(r#"{{"k":"tool","id":"c1","name":"shell","ok":true,"output":"{long}","at":4000}}"#),
        END.to_string(),
    ];
    // 思考、命令、输出各改一次：`by` 个字节挪到这一段的末尾，行还是那么长。
    for (open, line, nth) in [(1, 1, 0), (2, 1, 1), (2, 2, 0)] {
        for by in ["很", "很长的一行 a", "很长的一行 a one 😀"] {
            let mut log = Log(lines.to_vec(), false, 0);
            let mut v = View::new(SessionId(0));
            frame(&mut v, &log, 60, 30);
            v.items[1].flags |= EXPANDED;
            (v.items[1].open, v.top) = (open, Some((1, 0)));
            v.touch(1, 2);
            // 头一帧把整条数一遍，记下能接着排的几处。
            frame(&mut v, &log, 60, 30);
            let total = v.items[1].h as usize;
            let from = log.0[line].match_indices(&long).nth(nth).unwrap().0;
            log.0[line].replace_range(from..from + long.len(), &(long[by.len()..].to_string() + &"x".repeat(by.len())));
            for k in (0..total).step_by(20).chain((0..total).rev().step_by(20)) {
                v.top = Some((1, k as u16));
                frame(&mut v, &log, 60, 30);
            }
            log.2 = 1;
            v.bottom();
            assert!(frame(&mut v, &log, 60, 30) == frame(&mut View::new(SessionId(0)), &log, 60, 30), "点开第 {open} 步，挪了「{by}」");
        }
    }
}

/// 留着的几步在堆上占多少字节：照容量算。
fn held_by(v: &View) -> usize {
    v.near.capacity() * size_of::<Step>() + v.near.iter().map(|s| s.weight() - size_of::<Step>()).sum::<usize>()
}

/// 一次请求发了 `n` 个 shell 调用的那一行日志（说明是 `desc` 加序号，编号是 `c` 加序号），和其中一个的结果。
fn many_calls(n: usize, cmd: &str, desc: &str) -> String {
    let call = |k: usize| {
        let args = esc(&format!(r#"{{"description":"{desc}{k}","command":"{}"}}"#, esc(cmd)));
        format!(r#"{{"id":"c{k}","name":"shell","args":"{args}"}}"#)
    };
    let calls: Vec<String> = (0..n).map(call).collect();
    format!(r#"{{"k":"assistant","reasoning":"想一想，结尾是中文","calls":[{}],"usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2000,"at":3000}}"#, calls.join(","))
}

fn result_of(k: usize, ok: bool) -> String {
    format!(r#"{{"k":"tool","id":"c{k}","name":"shell","ok":{ok},"output":"输出，结尾是中文","at":4000}}"#)
}

/// 十二行、每行三百个宽字的命令。
fn long_command() -> String {
    (0..12).map(|i| format!("echo {}{i} 结尾是表情😀\n", "宽".repeat(300))).collect()
}

/// 一次请求发了几百上千个调用、回合在跑：每一步都看得到（没有省略的），留着的几步不超过 `NEAR_KEEP`，命令出字的那几帧
/// 不读日志；结果一个个到，转圈字一步步往下走；翻到哪都只读附近的几步。画出来的和走完以后展开这一段看到的一样。
#[test]
fn a_request_with_hundreds_of_calls_shows_every_step_and_keeps_a_bounded_few() {
    let _shown = opt::previews();
    let long = long_command();
    for (n, cmd, desc, w) in [(200, long.as_str(), "说明".repeat(200), 100u16), (200, long.as_str(), "说明".repeat(200), 300), (1000, "ls 目录😀", "列目录，结尾是宽字符".to_string(), 100)] {
        let mut log = Log(vec![USER.to_string(), many_calls(n, cmd, &desc)], true, 0);
        let mut v = View::new(SessionId(0));
        let up = |v: &mut View, id: &str, title, text| tool_up(v, id, ToolStatus::InProgress, title, None, text);
        up(&mut v, "1/c0", Some("说明"), None);
        let rows = screen(&mut v, &log, w, 40);
        // 最后一个调用的标题是第 n 步（前面还有一步思考）。
        assert_eq!(v.drawn.iter().map(|d| d.2).max(), Some(n as u16 + 2), "{rows:?}");
        let mut most = 0;
        let mut bounded = |v: &View| {
            most = most.max(held_by(v));
            assert!(held_by(v) <= NEAR_KEEP + NEAR_KEEP / 4, "{n} 个调用、宽 {w}：留着的几步 {} 字节", held_by(v));
        };
        bounded(&v);
        for _ in 0..5 {
            assert!(!up(&mut v, "1/c0", None, Some("输出一行，结尾是中文😀\n")));
            let (_, t) = tally(|| screen(&mut v, &log, w, 40));
            assert!(t.is_empty(), "命令出字的那一帧读了 {t:?}");
        }
        // 结果一个个到（第 3 个、第 7 个出错）：转圈字在没有结果的头一个上，出错的标题是红的。
        let at = |v: &View, gut: u8| v.cache.iter().flat_map(|l| l.rows.iter().zip(&l.meta)).find(|p| p.1.gut == gut).map(|p| p.1.hit);
        let ok = |k: usize| k != 3 && k != 7;
        for k in 0..12 {
            v.top = Some((1, 0));
            screen(&mut v, &log, w, 200);
            assert_eq!(at(&v, G_SPIN), Some(k as u16 + 3), "第 {k} 个调用在跑");
            log.0.push(result_of(k, ok(k)));
            v.update(&Update::ToolCallUpdate { id: "1/c", status: ToolStatus::Completed, title: None, raw_input: None, delta: None, text: None });
            // 跟着底部的那一帧：一步跑完了，别的步的行高都没变，只重读看得见的那几步（没变的不读）。
            v.bottom();
            let (_, t) = tally(|| screen(&mut v, &log, w, 40));
            assert!(bytes_of(&t) <= 160 << 10, "第 {k} 个跑完的那一帧读了 {t:?}");
        }
        v.top = Some((1, 0));
        screen(&mut v, &log, w, 200);
        let steps = |v: &View| {
            let l = steps_laid(v);
            l.rows.iter().zip(&l.meta).filter(|p| p.0.text.starts_with(['$', '✗'])).map(|p| (p.1.hit, p.0.text.chars().next().unwrap())).collect::<Vec<_>>()
        };
        let seen = steps(&v);
        assert!(seen.len() >= 12 && seen.iter().enumerate().all(|(k, s)| *s == (k as u16 + 3, if ok(k) { '$' } else { '✗' })), "{seen:?}");
        // 翻到哪都只读附近的几步（一步至多两块，再加记号到视口的那几步），留着的照样有数。
        let total = v.items[1].h;
        for k in 0..40u16 {
            v.top = Some((1, (k as u32 * 7919 % total as u32) as u16));
            let (_, t) = tally(|| screen(&mut v, &log, w, 40));
            assert!(bytes_of(&t) <= 160 << 10, "第 {k} 处读了 {t:?}");
            bounded(&v);
        }
        for k in 12..n {
            log.0.push(result_of(k, true));
        }
        v.update(&Update::ToolCallUpdate { id: "1/c", status: ToolStatus::Completed, title: None, raw_input: None, delta: None, text: None });
        screen(&mut v, &log, w, 40);
        assert_eq!((v.pending, at(&v, G_SPIN)), (0, None));
        let running = whole_doc(&log, &|_| {});
        // 模型接着说话（回合还在跑）：这一段走完了，概要行数的是全部调用。回合结束以后也一样。
        v.bottom();
        screen(&mut v, &log, w, 40);
        SAID.with_borrow_mut(|p| p.clear());
        say(&mut v, "都跑完了，结尾是表情😀");
        let sum = format!("Ran {n} commands · 1 thought · 2 err");
        let rows = screen(&mut v, &log, w, 40);
        assert!(rows.iter().any(|r| r.contains(&sum)) && rows.iter().any(|r| r.contains("都跑完了，结尾是表情😀")), "{rows:?}");
        log.0.push(asst("都跑完了，结尾是表情😀"));
        log.0.push(END.to_string());
        log.1 = false;
        let rows = screen(&mut v, &log, w, 40);
        assert!(rows.iter().any(|r| r.contains(&sum)), "{rows:?}");
        // 展开走完的这一段：概要行下面和跑着的时候一行不差。
        let open = whole_doc(&log, &|f: &mut View| f.items[1].flags |= EXPANDED);
        let from = |doc: &[String]| doc.iter().position(|r| r.contains("已思考")).unwrap();
        let (a, b) = (&running[from(&running)..], &open[from(&open)..]);
        let steps = a.iter().rposition(|r| r.contains("  $ ")).unwrap();
        assert_eq!(a[..steps], b[..steps]);
    }
}

/// 外面改写过的回答行，`calls` 里混着不是对象的项（数、字符串、`null`、数组），或者 `calls` 根本不是数组：界面画出来的
/// 步数、等结果的个数和核心索引里记的调用个数（它照这个数拼请求、补缺的结果）一样；结果到齐以后不再等。
#[test]
fn calls_rewritten_from_outside_are_counted_as_the_core_counts_them() {
    let obj = |id: &str| format!(r#"{{"id":"{id}","name":"shell","args":"{{\"description\":\"列目录，结尾是表情😀\",\"command\":\"ls\"}}"}}"#);
    let tool = |id: &str| format!(r#"{{"k":"tool","id":"{id}","name":"shell","ok":true,"output":"好","at":5000}}"#);
    for (calls, want, shells) in [
        (format!("[7,[],{}]", obj("甲")), 3, 1),
        (format!(r#"[{},"字符串，结尾是宽字符，",null,{},true]"#, obj("甲"), obj("乙")), 5, 2),
        (format!(r#"[[{}],{{}}]"#, obj("甲")), 2, 0),
        (format!(r#"{{"甲":{}}}"#, obj("甲")), 0, 0),
        ("7".to_string(), 0, 0),
    ] {
        let line = format!(r#"{{"k":"assistant","text":"说一句，结尾是中文","calls":{calls},"usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2,"at":3000}}"#);
        assert_eq!(bits_of(&line).1, want, "{line}");
        let mut log = Log(vec![USER.to_string(), line.clone()], true, 0);
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 80, 40);
        assert_eq!(v.pending, want, "{line}");
        // 每一步的标题各占一行：没有结果的画着点或者转圈字。
        let waiting = |v: &View| v.cache.iter().flat_map(|l| &l.meta).filter(|m| m.gut == G_SPIN || m.gut == G_QUEUED).count();
        assert_eq!(waiting(&v), want as usize, "{line}");
        // 第 k 个调用点开，读到的是它自己的命令（不是对象的项没有命令）。
        let mut named = 0;
        for k in 1..=want {
            let step = log.with(|s| read_call(s, 1, k, 78, opt::PREVIEW_ROWS.get() as usize, &mut Vec::new()));
            let mut got = String::new();
            log.with(|s| pour(s, &mut Vec::new(), Spot::Command(1, k), 0, &mut |_, _, p| {
                got.push_str(p);
                true
            }));
            assert_eq!(got, if step.shell { "ls" } else { "" }, "{line} 第 {k} 个");
            named += step.shell as usize;
        }
        assert_eq!(named, shells, "{line}");
        for k in 0..want {
            log.0.push(tool(&format!("c{k}")));
        }
        screen(&mut v, &log, 80, 40);
        // 都有结果了：没有还在等的步。
        assert_eq!((v.pending, waiting(&v)), (0, 0), "{line}");
    }
}

/// 同一批输入里连点两下、中间没有画帧：第二下点的是还没画出来的版面，什么都不做（以前照上一帧的行号去新版面里
/// 取字宽，会认错行）。画过一帧以后照常能点。
#[test]
fn a_second_click_before_the_next_frame_does_nothing() {
    let log = Log(long_turn(12), false, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 40);
    let row = |v: &View, hit: u16| v.drawn.iter().position(|d| d.2 == hit).unwrap() as u16;
    let state = |v: &View| (v.items[1].flags & EXPANDED != 0, v.items[1].open);
    let sum = row(&v, 1);
    // 展开以后概要行下面隔一行是第 1 步的标题（一步想了 20 行的思考，结尾是中文）。
    log.with(|s| v.click_src(s, sum, 0));
    log.with(|s| v.click_src(s, sum, 0));
    log.with(|s| v.click_src(s, sum + 2, 0));
    assert_eq!(state(&v), (true, 0));
    let rows = screen(&mut v, &log, 60, 40);
    assert!(rows[sum as usize + 2].contains("已思考"), "{rows:#?}");
    let (title, next) = (row(&v, 2), row(&v, 3));
    log.with(|s| v.click_src(s, title, 0));
    // 点开以后原来第 2 步标题的那一行成了第 1 步的内容：照旧的行号点下去不算数。
    log.with(|s| v.click_src(s, next, 0));
    log.with(|s| v.click_src(s, title, 0));
    assert_eq!(state(&v), (true, 1));
    let rows = screen(&mut v, &log, 60, 40);
    assert!(rows[title as usize + 2].contains("第0步想的第0行，结尾是中文"), "{rows:#?}");
    log.with(|s| v.click_src(s, title, 0));
    assert_eq!(state(&v), (true, 0));
}

/// 前台命令跑着时只有标题和命令的预览：出了输出不用重画、不重排、不读日志、不向核心读输出。把输出预览的行数改成 10，
/// 命令的预览还在原处，输出的最后几行接在它下面。
#[test]
fn a_foreground_command_previews_its_command_and_not_its_output() {
    let _shown = opt::previews();
    let mut log = Log(vec![USER.to_string(), ASK.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    let up = |v: &mut View, status, title, text| tool_up(v, "1/c1", status, title, None, text);
    up(&mut v, ToolStatus::InProgress, Some("列目录"), None);
    let before = shown(&mut v, &log);
    assert!(before.contains("⠋ $ 列目录\n  │ ls -la\n  │ echo 完\n  │\n· ⚙ 查看 · /w/图.png"), "{before}");
    let out: String = (1..=12).map(|i| format!("输出第{i}行，结尾是表情😀\n")).collect();
    RUN_READS.set(0);
    for piece in out.split_inclusive('\n') {
        assert!(!up(&mut v, ToolStatus::InProgress, None, Some(piece)), "这一截输出不用重画");
        assert!(v.cache.iter().all(|l| l.stale == 0), "也不重排");
        let (text, t) = tally(|| shown(&mut v, &log));
        assert!(text == before && t.is_empty(), "{text} {t:?}");
    }
    assert_eq!(RUN_READS.get(), 0, "没有向核心读输出");
    let _back = opt::Back;
    opt::OUTPUT_ROWS.set(10);
    assert!(up(&mut v, ToolStatus::InProgress, None, Some("最后一行，结尾是中文\n")));
    let text = shown(&mut v, &log);
    let want: String = (4..=12).map(|i| format!("  │ 输出第{i}行，结尾是表情😀\n")).collect();
    assert!(text.contains(&format!("⠋ $ 列目录\n  │ ls -la\n  │ echo 完\n  │\n{want}  │ 最后一行，结尾是中文\n  │\n· ⚙ 查看")) && !text.contains("输出第3行"), "{text}");
    opt::OUTPUT_ROWS.set(0);
    log.with(|s| v.relay(s));
    assert_eq!(shown(&mut v, &log), before);
    log.0.push(TOOL1.to_string());
    assert!(up(&mut v, ToolStatus::Completed, None, Some("a.txt\nb.txt\n")));
    let text = shown(&mut v, &log);
    assert!(text.contains("  $ 列目录\n  │ ls -la\n  │ echo 完\n  │\n") && !text.contains("a.txt"), "{text}");
}

/// 点开正在跑的一步：命令全文和到现在为止的输出（点开以前出的也在），新的输出到了跟着刷新；没有新输出的帧
/// 什么都不读。输出长过核心交回的那一截（4 kB）时从一行的开头显示。点开的是别的步时出输出不用重画。
/// 跑完以后是日志里完整的输出。
#[test]
fn an_opened_running_step_follows_the_output_so_far() {
    let _shown = opt::previews();
    let mut log = Log(vec![USER.to_string(), ASK.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    let up = |v: &mut View, status, title, text| tool_up(v, "1/c1", status, title, None, text);
    up(&mut v, ToolStatus::InProgress, Some("列目录"), None);
    assert!(!up(&mut v, ToolStatus::InProgress, None, Some("点开以前的一行，结尾是中文\n")));
    let rows = screen(&mut v, &log, 60, 30);
    let y = rows.iter().position(|r| r.contains("$ 列目录")).unwrap();
    // 点的是预览的字。
    log.with(|s| v.click_src(s, y as u16 + 1, 4));
    let text = shown(&mut v, &log);
    assert!(text.contains("⠋ $ 列目录\n\n    ls -la\n    echo 完\n\n    点开以前的一行，结尾是中文\n\n  │\n· ⚙ 查看"), "{text}");
    RUN_READS.set(0);
    let (again, t) = tally(|| shown(&mut v, &log));
    assert!(again == text && t.is_empty() && RUN_READS.get() == 0, "没有新输出的帧读了 {t:?}，向核心读 {} 次", RUN_READS.get());
    assert!(up(&mut v, ToolStatus::InProgress, None, Some("又一行，结尾是表情😀\n")));
    let (text, t) = tally(|| shown(&mut v, &log));
    assert!(text.contains("    点开以前的一行，结尾是中文\n    又一行，结尾是表情😀\n\n  │\n· ⚙ 查看"), "{text}");
    // 这一帧重排这一步：命令全文从日志读一次（从命令的开头读到行尾，不到一块），输出向核心读一次。
    assert!(matches!(t[..], [(1, 1, n)] if n < ASK.len()) && RUN_READS.get() == 1, "{t:?} {}", RUN_READS.get());
    let long: String = (0..400).map(|i| format!("第{i}行输出，结尾是中文\n")).collect();
    assert!(up(&mut v, ToolStatus::InProgress, None, Some(&long)));
    // 屏够高，整块都在：输出的头一行是完整的一行，不是第 0 行。
    let rows = screen(&mut v, &log, 60, 200);
    let y = rows.iter().position(|r| r == "    echo 完").unwrap();
    assert!(rows[y + 2].starts_with("    第") && rows[y + 2].ends_with("行输出，结尾是中文") && !rows[y + 2].contains("第0行"), "{rows:?}");
    // 最近的一行长过那一截、又正好收了尾：显示它的后半截，不是一片空白。
    let wide = "很长的一行，结尾是表情😀".repeat(200) + "\n";
    assert!(up(&mut v, ToolStatus::InProgress, None, Some(&wide)));
    let rows = screen(&mut v, &log, 60, 200);
    assert!(rows[y + 2].contains("很长的一行"), "{rows:?}");
    // 最近的一截里有二进制：核心不交字，但是说前面还有。照没有输出画。
    let binary = "\0".repeat(5000);
    assert!(up(&mut v, ToolStatus::InProgress, None, Some(&binary)));
    let rows = screen(&mut v, &log, 60, 200);
    assert!(rows[y + 1].is_empty() && !rows[y + 2].contains("很长的一行"), "{rows:?}");
    // 换成点开思考那一步：命令的输出不在屏上了。
    let y = rows.iter().position(|r| r.contains("已思考")).unwrap();
    log.with(|s| v.click_src(s, y as u16, 4));
    screen(&mut v, &log, 60, 200);
    assert!(!up(&mut v, ToolStatus::InProgress, None, Some("没人看的一行\n")));
    let y = screen(&mut v, &log, 60, 200).iter().position(|r| r.contains("$ 列目录")).unwrap();
    log.with(|s| v.click_src(s, y as u16, 4));
    log.0.push(TOOL1.to_string());
    assert!(up(&mut v, ToolStatus::Completed, None, Some("a.txt\nb.txt\n")));
    let text = shown(&mut v, &log);
    assert!(text.contains("  $ 列目录\n\n    ls -la\n    echo 完\n\n    a.txt\n    b.txt\n\n  │\n") && !text.contains("行输出"), "{text}");
}

/// 跟着最新的时候点开正在跑的命令：接着跟，看到的是最近的输出；命令结束换成完整的输出，屏上还是末尾那几行。往上翻过的不跟：一屏放不下，标题推到固定的那句话下面。
#[test]
fn opening_the_running_command_keeps_the_latest_output_in_view() {
    let line = |i: usize| format!("第{i}行输出，结尾是表情😀");
    let some = |r: std::ops::Range<usize>| r.map(|i| line(i) + "\n").collect::<String>();
    let (first, next, whole) = (some(0..400), some(400..401), some(0..401));
    for scrolled in [false, true] {
        let mut log = Log(vec![USER.to_string(), ASK.to_string()], true, 0);
        let mut v = View::new(SessionId(0));
        let up = |v: &mut View, status, title, text| tool_up(v, "1/c1", status, title, None, text);
        up(&mut v, ToolStatus::InProgress, Some("列目录"), None);
        up(&mut v, ToolStatus::InProgress, None, Some(&first));
        // 屏只有几行：点开以前就不够放。
        let h = 8;
        screen(&mut v, &log, 60, h);
        if scrolled {
            log.with(|s| v.scroll_src(s, -1));
        }
        let rows = screen(&mut v, &log, 60, h);
        let y = rows.iter().position(|r| r.contains("$ 列目录")).unwrap();
        log.with(|s| v.click_src(s, y as u16, 4));
        let rows = screen(&mut v, &log, 60, h);
        if scrolled {
            assert!(rows[2].contains("$ 列目录") && !v.following(), "{rows:?}");
            continue;
        }
        let has = |rows: &[String], n: usize| rows.iter().any(|r| r.contains(&line(n)));
        assert!(has(&rows, 399) && v.following(), "{rows:?}");
        up(&mut v, ToolStatus::InProgress, None, Some(&next));
        assert!(has(&screen(&mut v, &log, 60, h), 400));
        log.0.push(format!(r#"{{"k":"tool","id":"c1","name":"shell","ok":true,"output":"{}","at":5000}}"#, whole.replace('\n', "\\n")));
        up(&mut v, ToolStatus::Completed, None, Some(&whole));
        let rows = screen(&mut v, &log, 60, h);
        assert!(has(&rows, 400) && has(&rows, 399) && !has(&rows, 0) && v.following(), "{rows:?}");
        // 合上：标题回到屏上。
        log.with(|s| v.click_src(s, 0, 4));
        let rows = screen(&mut v, &log, 60, h);
        assert!(rows.iter().any(|r| r.contains("$ 列目录")) && !has(&rows, 400), "{rows:?}");
    }
}

/// 点开正在跑、还没有输出的命令，一屏放得下就跟着最新的，整条都看得见。上面点开着的一步同时合上，露出来的上一轮收成一行的步骤还没排过
///（窗口刚改过宽、会话刚打开）时也一样。
#[test]
fn opening_a_command_that_fits_follows_even_if_what_shows_up_above_was_never_laid_out() {
    let out: String = (0..60).map(|i| format!("第{i}行输出，结尾是表情😀\\n")).collect();
    let cmd: String = (0..25).map(|i| format!("echo 第{i}条，结尾是表情😀\n")).collect();
    let args = esc(&format!(r#"{{"description":"慢慢跑","command":"{}"}}"#, esc(&cmd)));
    let ask = format!(r#"{{"k":"assistant","calls":[{{"id":"d1","name":"shell","args":"{{\"description\":\"先跑\",\"command\":\"seq 60\"}}"}},{{"id":"d2","name":"shell","args":"{args}"}}],"usage":{{"input":1,"output":1}},"model":"m","first":1,"ms":2,"at":8000}}"#);
    let mut log = whole();
    log.0.extend([USER.into(), ask, format!(r#"{{"k":"tool","id":"d1","name":"shell","ok":true,"output":"{out}","at":8100}}"#)]);
    log.1 = true;
    let at = |rows: &[String], what: &str| rows.iter().position(|r| r.contains(what)).unwrap_or_else(|| panic!("没有 {what}：{rows:?}")) as u16;
    for w in [60, 70] {
        let mut v = View::new(SessionId(0));
        let rows = screen(&mut v, &log, 60, 30);
        log.with(|s| v.click_src(s, at(&rows, "$ 先跑"), 4));
        tool_up(&mut v, "7/d2", ToolStatus::InProgress, Some("慢慢跑"), None, None);
        v.bottom();
        let rows = screen(&mut v, &log, w, 30);
        assert!(!rows.iter().any(|r| r.contains("$ 先跑")), "{rows:?}");
        log.with(|s| v.click_src(s, at(&rows, "$ 慢慢跑"), 4));
        let rows = screen(&mut v, &log, w, 30);
        assert!(v.following() && at(&rows, "$ 慢慢跑") < at(&rows, "echo 第0条") && at(&rows, "echo 第24条") < 30, "宽 {w}：{rows:?}");
    }
}

/// 命令自己比一屏长、还没有输出的时候点开：先看到标题，来了输出才跟着最新的；这之间翻过的不拉回去，没有输出就结束的停在原处。
/// 一屏放得下的，点开就看到整条命令。
#[test]
fn opening_a_long_command_without_output_shows_its_title_until_the_output_comes() {
    let ask = |n: usize, more: &str| {
        let cmd: String = (0..n).map(|i| format!("echo 第{i}条，结尾是表情😀\n")).collect();
        let args = esc(&format!(r#"{{"description":"列目录","command":"{}"}}"#, esc(&cmd)));
        format!(r#"{{"k":"assistant","calls":[{{"id":"c1","name":"shell","args":"{args}"}}{more}],"usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2000,"at":3000}}"#)
    };
    let h = 20;
    for (n, then) in [(12, ""), (60, "来了输出"), (60, "翻过"), (60, "没有输出就结束")] {
        let more = if then == "没有输出就结束" { r#",{"id":"c2","name":"shell","args":"{\"description\":\"下一条\",\"command\":\"make\"}"}"# } else { "" };
        let mut log = Log(vec![USER.to_string(), ask(n, more)], true, 0);
        let mut v = View::new(SessionId(0));
        let up = |v: &mut View, status, title, text| tool_up(v, "1/c1", status, title, None, text);
        up(&mut v, ToolStatus::InProgress, Some("列目录"), None);
        let title = |rows: &[String]| rows.iter().position(|r| r.contains("$ 列目录"));
        let y = title(&screen(&mut v, &log, 60, h)).unwrap();
        log.with(|s| v.click_src(s, y as u16, 4));
        let rows = screen(&mut v, &log, 60, h);
        if n < h as usize {
            assert!(title(&rows).is_some() && rows.iter().any(|r| r.contains("第11条")) && v.following(), "{rows:?}");
            continue;
        }
        // 放不下：标题推到固定的那句话下面。
        let y = 2;
        assert!(title(&rows) == Some(y) && rows[y + 2].contains("第0条") && !v.following(), "{rows:?}");
        if then == "没有输出就结束" {
            log.0.push(r#"{"k":"tool","id":"c1","name":"shell","ok":true,"output":"","at":5000}"#.into());
            up(&mut v, ToolStatus::Completed, None, Some(""));
            assert_eq!((title(&screen(&mut v, &log, 60, h)), v.following()), (Some(y), false));
            // 同一批的下一条有了输出（预览开着，画面要重画）：看的不是它，不跟过去。
            let _back = opt::Back;
            opt::OUTPUT_ROWS.set(3);
            let next = |v: &mut View, title, text| tool_up(v, "1/c2", ToolStatus::InProgress, title, None, text);
            next(&mut v, Some("下一条"), None);
            assert!(next(&mut v, None, Some("下一条的输出，结尾是表情😀\n")));
            assert_eq!((title(&screen(&mut v, &log, 60, h)), v.following()), (Some(y), false));
            continue;
        }
        if then == "翻过" {
            log.with(|s| v.scroll_src(s, 3));
        }
        up(&mut v, ToolStatus::InProgress, None, Some("头一段输出，结尾是表情😀\n"));
        let rows = screen(&mut v, &log, 60, h);
        assert_eq!((rows.iter().any(|r| r.contains("头一段输出")), v.following()), (then != "翻过", then != "翻过"), "{rows:?}");
    }
}

/// 日志中间有坏行、空行（外面改坏的、断电留下的）：画出来的和没有那一行的一样，收着、展开、点开一步都是。一行好的变成了坏的，和少了
/// 这一行一样。
#[test]
fn a_bad_line_anywhere_in_the_log_draws_as_if_it_was_not_there() {
    let draw = |lines: &[&str]| {
        let log = Log(lines.iter().map(|l| l.to_string()).collect(), false, 0);
        let mut v = View::new(SessionId(0));
        let mut all = vec![screen(&mut v, &log, 60, 90)];
        // 后一段、前一段都展开，再点开最后一条命令。
        for (what, last) in [("1 tool · 1 thought", true), ("1 tool · 1 thought", false), ("$ 列目录", true)] {
            let (mut rows, has) = (all.last().unwrap().iter(), |r: &String| r.contains(what));
            if let Some(y) = if last { rows.rposition(has) } else { rows.position(has) } {
                log.with(|s| v.click_src(s, y as u16, 4));
            }
            all.push(screen(&mut v, &log, 60, 90));
        }
        all
    };
    let whole = [USER, ASK, TOOL1, TOOL2, ANSWER, END, USER, ASK, TOOL1, TOOL2, ANSWER, END];
    let bad = ["", "这一行不是 JSON，结尾是中文", r#"{"k":"user","text":"少了收尾，中文"#, r#"{"k":"tool","id":"c1","name":"shell","ok":true,"output":"半"#, r#"{"k":"assistant","reasoning":"半截","calls":[{"id":"c9""#, r#"{"k":"end","reason":"comp"#, "\0\0\0"];
    let want = draw(&whole);
    assert!(want[0].iter().any(|r| r.contains("1 tool · 1 thought")) && want[3].iter().any(|r| r == "    b.txt"), "{want:#?}");
    for at in 0..=whole.len() {
        for bad in bad {
            let mut lines = whole.to_vec();
            lines.insert(at, bad);
            assert!(draw(&lines) == want, "第 {at} 行前面插进 {bad:?}：{:#?}", draw(&lines));
        }
        if at < whole.len() {
            let mut lines = whole.to_vec();
            lines.remove(at);
            let want = draw(&lines);
            lines.insert(at, bad[2 + at % 4]);
            assert!(draw(&lines) == want, "第 {at} 行变成了坏的：{:#?} 应该是 {want:#?}", draw(&lines));
        }
    }
}

/// 只收到一个调用的时候人又说了一句：这一份掐断了，一个字都不进日志，日志的那一行成了人的话。收着的整份扔掉，后面的回答
/// 照常画，画一遍。
#[test]
fn a_reply_cut_before_anything_was_kept_leaves_nothing_behind() {
    let mut log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    shown(&mut v, &log);
    call(&mut v, "1/c1", "shell", "{\"description\":\"没收全");
    assert!(shown(&mut v, &log).ends_with("⠋ $ 没收全"));
    log.0.push(r#"{"k":"user","text":"等等，换一个😀","at":6500}"#.into());
    v.update(&Update::UserMessageChunk { text: "等等，换一个😀" });
    let text = shown(&mut v, &log);
    assert!(text.contains("等等，换一个😀") && !text.contains("没收全") && !text.contains("准备") && !text.contains("Used"), "{text}");
    think(&mut v, "新的思考，结尾是中文");
    SAID.with_borrow_mut(|p| p.clear());
    say(&mut v, "新的回答😀");
    let text = shown(&mut v, &log);
    assert_eq!((text.matches("新的回答😀").count(), text.contains("没收全") || text.contains("准备")), (1, false), "{text}");
    log.0.push(r#"{"k":"assistant","reasoning":"新的思考，结尾是中文","text":"新的回答😀","usage":{"input":1,"output":1,"cache_read":0,"cache_write":0},"model":"m","first":1,"ms":2,"at":6400}"#.into());
    log.0.push(END.to_string());
    log.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
    let text = shown(&mut v, &log);
    assert_eq!((text.matches("新的回答😀").count(), text.matches("Thought").count()), (1, 1), "{text}");
}

/// `/copy`：断在半路又接着说的两截直接相连，断开处的空白、换行一个不差；中间又断过一次、那次只有思考的也是。别的几段隔一个空行，
/// 首尾的空白不要。正在收的那一截和写进日志以后一样。
#[test]
fn copying_joins_a_continued_reply_where_it_broke_and_stops_reading_when_it_is_too_long() {
    const NOTE: &str = r#"{"k":"user","text":"<reply-cut>接着说。</reply-cut>","cut":true,"at":6500}"#;
    const CALL: &str = r#"{"k":"assistant","calls":[{"id":"c1","name":"shell","args":"{}"}],"at":6500}"#;
    const TOOL: &str = r#"{"k":"tool","id":"c1","name":"shell","ok":true,"output":"好","at":6500}"#;
    const THINK: &str = r#"{"k":"assistant","reasoning":"想了一半😀","at":6500}"#;
    let said = |t: &str| format!(r#"{{"k":"assistant","text":"{}","at":6500}}"#, esc(t));
    let cases: [(&[&str], &str, &str); 6] = [
        (&[&said("\n断在 half "), NOTE], "of a word😀\n", "断在 half of a word😀"),
        (&[&said("第一段，结尾是中文\n"), NOTE], "\n第二段😀", "第一段，结尾是中文\n\n第二段😀"),
        (&[&said("前半句，"), NOTE, THINK, THINK], "后半句😀", "前半句，后半句😀"),
        (&[&said("前半句，"), NOTE, &said("又半句，"), NOTE], "结尾是表情😀", "前半句，又半句，结尾是表情😀"),
        (&[&said("看一下。\n\n"), CALL, TOOL], "\n看完了，结尾是中文", "看一下。\n\n看完了，结尾是中文"),
        (&[&said("前半句，"), NOTE, CALL, TOOL], "看完了😀", "前半句，\n\n看完了😀"),
    ];
    for (rows, last, want) in cases {
        let mut log = Log(vec![USER.to_string()], true, 0);
        log.0.extend(rows.iter().map(|r| r.to_string()));
        SAID.with_borrow_mut(|p| p.clear());
        let mut v = View::new(SessionId(0));
        shown(&mut v, &log);
        say(&mut v, last);
        assert_eq!(log.with(|s| v.answer_src(s, 1 << 20)), want, "正在收：{rows:?}");
        log.0.push(said(last));
        log.0.push(END.to_string());
        log.1 = false;
        let mut v = View::new(SessionId(0));
        shown(&mut v, &log);
        assert_eq!(log.with(|s| v.answer_src(s, 1 << 20)), want, "{rows:?}");
        assert_eq!(log.with(|s| v.answer_src(s, want.len())), want, "正好放得下：{rows:?}");
    }

    // 太长的不读完：读到放不下为止，交回的比上限长。
    let log = Log(vec![USER.to_string(), said(&prose(400_000)), END.to_string()], false, 0);
    let mut v = View::new(SessionId(0));
    shown(&mut v, &log);
    let (got, t) = tally(|| log.with(|s| v.answer_src(s, 20_000)));
    assert!(got.len() > 20_000 && got.len() < 30_000 && bytes_of(&t) <= 40_000, "交回 {} 字节，读了 {} 字节", got.len(), bytes_of(&t));
}

/// 回答断在半路、重试以后接着说：没收全的调用不留下影子；让模型接着说的那一句不画；前后两截连成一段，复制得到的也是。
/// 从头重建的和一直开着的画的一样。
#[test]
fn a_reply_that_is_cut_off_and_continued_shows_both_parts_and_nothing_else() {
    let half = |body: &str| format!(r#"{{"k":"assistant",{body},"usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2,"at":6400}}"#);
    const NOTE: &str = r#"{"k":"user","text":"<reply-cut>接着说。</reply-cut>","cut":true,"at":6500}"#;
    let meta = Update::TurnMeta { model: "m", ms: 2, usage: spent(1, 1, 0), first_ms: 1 };
    let retry = Update::Retry { attempt: 1, limit: 8, wait_ms: 1000, message: "断了" };
    let again = |v: &mut View, log: &mut Log, row: Option<String>| {
        if row.is_some() {
            v.update(&meta);
        }
        log.0.extend(row);
        v.update(&retry);
        log.with(|s| v.sync(s));
        SAID.with_borrow_mut(|p| p.clear());
        PENDING.with_borrow_mut(|p| p.clear());
    };
    let mut log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    shown(&mut v, &log);
    // 只收到一个调用的开头就断了：什么都没留下，标题也没有。
    call(&mut v, "1/c1", "shell", "{\"description\":\"没收全");
    assert!(shown(&mut v, &log).ends_with("⠋ $ 没收全"));
    again(&mut v, &mut log, None);
    let text = shown(&mut v, &log);
    assert!(!text.contains("没收全") && !text.contains("准备") && v.waiting(), "{text}");
    // 想了一半断了，接着想完开口，又断在半句。
    think(&mut v, "想到一半，结尾是中文");
    again(&mut v, &mut log, Some(half(r#""reasoning":"想到一半，结尾是中文""#)));
    log.0.push(NOTE.into());
    log.with(|s| v.sync(s));
    think(&mut v, "接着想😀");
    say(&mut v, "前半句，");
    again(&mut v, &mut log, Some(half(r#""reasoning":"接着想😀","text":"前半句，""#)));
    log.0.push(NOTE.into());
    log.with(|s| v.sync(s));
    say(&mut v, "后半句，结尾是表情😀");
    let live = shown(&mut v, &log);
    assert!(live.ends_with("前半句，后半句，结尾是表情😀"), "{live}");
    v.update(&meta);
    log.0.push(half(r#""text":"后半句，结尾是表情😀""#));
    log.0.push(END.to_string());
    log.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
    let text = shown(&mut v, &log);
    assert_eq!((text.matches('┃').count(), text.matches("2 thoughts").count(), text.matches("Thought").count()), (4, 0, 1), "{text}");
    assert!(!text.contains("reply-cut") && !text.contains("接着说。") && !text.contains("定时触发"), "{text}");
    assert_eq!(log.with(|s| v.answer_src(s, 1 << 20)), "前半句，后半句，结尾是表情😀");
    assert_eq!(shown(&mut View::new(SessionId(0)), &log), text);
}

/// 断在只有思考的半截，接着想完、跑了命令：落在这一段中间的那一句「接着说」不是一步，概要里不数，展开了也没有。
#[test]
fn the_note_to_continue_inside_a_run_of_steps_is_not_a_step() {
    let half = r#"{"k":"assistant","reasoning":"想到一半，结尾是中文","usage":{"input":1,"output":1,"cache_read":0,"cache_write":0},"model":"m","first":1,"ms":2,"at":2000}"#;
    let note = r#"{"k":"user","text":"<reply-cut>接着说</reply-cut>","cut":true,"at":2100}"#;
    let log = Log([USER, half, note, ASK, TOOL1, TOOL2, ANSWER, END].map(String::from).to_vec(), false, 0);
    let mut v = View::new(SessionId(0));
    let text = shown(&mut v, &log);
    assert!(text.contains(" · 2 thoughts · ") && !text.contains("background"), "{text}");
    v.items[1].flags |= EXPANDED;
    v.cache.clear();
    v.items[1].h = UNK;
    let text = shown(&mut v, &log);
    assert!(text.contains("想到一半，结尾是中文") && text.contains("再想") && !text.contains("后台命令") && !text.contains("接着说"), "{text}");
}

/// 断的时候只有思考，再来的那一次先来调用、后开口：字挪到调用前面以后，前面的段回到只有那半截思考，和照日志重建的一样。
#[test]
fn a_call_that_comes_before_the_words_after_a_cut_off_thought_leaves_the_thought_alone() {
    let mut log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    think(&mut v, "想到一半，结尾是中文");
    log.0.push(r#"{"k":"assistant","reasoning":"想到一半，结尾是中文","usage":{"input":1,"output":1,"cache_read":0,"cache_write":0},"model":"m","first":1,"ms":2,"at":6400}"#.into());
    v.update(&Update::Retry { attempt: 1, limit: 8, wait_ms: 1000, message: "断了" });
    log.with(|s| v.sync(s));
    log.0.push(r#"{"k":"user","text":"<reply-cut>接着说</reply-cut>","cut":true,"at":6500}"#.into());
    log.with(|s| v.sync(s));
    let index = |v: &View| v.items.iter().map(|i| (i.line, i.n)).collect::<Vec<_>>();
    let before = index(&v);
    SAID.with_borrow_mut(|p| p.clear());
    call(&mut v, "1/c1", "shell", "{");
    call(&mut v, "1/c2", "shell", "{");
    say(&mut v, "说了😀");
    let after = index(&v);
    assert_eq!((&after[..before.len()], after.len()), (&before[..], before.len() + 2));
}

/// 命令平常只有标题一行：写着说明；没有说明的（它不会运行）写命令的头一行，不管它多长、开头空着几行。正在写的、等着的、正在跑的、出错的都是。
#[test]
fn a_command_is_one_line_that_says_which_it_is() {
    let run = |args: &str, done: &str| {
        let ask = format!(r#"{{"k":"assistant","calls":[{{"id":"c1","name":"shell","args":"{}"}},{{"id":"c2","name":"shell","args":"{}"}}],"usage":{{"input":1,"output":1}},"model":"m","first":1,"ms":2,"at":4000}}"#, esc(args), esc(args));
        let mut lines = vec![USER.to_string(), ask];
        lines.extend((!done.is_empty()).then(|| format!(r#"{{"k":"tool","id":"c1","name":"shell","ok":false,"output":"{done}","at":5000}}"#)));
        screen(&mut View::new(SessionId(0)), &Log(lines, true, 0), 40, 12)[5..].iter().filter(|r| !r.is_empty()).cloned().collect::<Vec<_>>()
    };
    let long = format!("echo {}", "很长😀".repeat(3000));
    for (args, want) in [
        (r#"{"command":"ls\n第二行","description":"列目录😀"}"#.to_string(), "列目录😀".to_string()),
        (r#"{"command":"\n\n  make 测试😀\n第二行"}"#.into(), "make 测试😀".into()),
        (r#"{"command":"make\t测试\u001b[31m😀\r\n第二行"}"#.into(), "make 测试😀".into()),
        (r#"{"command":"make 😀","description":""}"#.into(), "make 😀".into()),
        (format!(r#"{{"command":"{long}"}}"#), "echo 很长😀很长😀很长😀很长😀很长…".into()),
        (r#"{"command":" \n "}"#.into(), "执行命令".into()),
        (r#"{"command":["ls"]}"#.into(), "执行命令".into()),
        ("{}".into(), "执行命令".into()),
    ] {
        assert_eq!(run(&args, ""), [format!("⠋ $ {want}"), "  │".into(), format!("· $ {want}")], "{args}");
        assert_eq!(run(&args, "坏了"), [format!("  ✗ {want}"), "  │".into(), format!("⠋ $ {want}")], "{args}");
    }
    // 还在写的：说明写出来以前是「准备」，写出来就是它。
    let log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    shown(&mut v, &log);
    call(&mut v, "1/c1", "shell", r#"{"command":"make 测试😀\n第二行""#);
    let look = |v: &mut View| screen(v, &log, 40, 12)[5..].iter().filter(|r| !r.is_empty()).cloned().collect::<Vec<_>>();
    assert_eq!(look(&mut v), ["⠋ $ 准备执行命令"]);
    tool_up(&mut v, "1/c1", ToolStatus::InProgress, None, Some(r#","description":"跑测试😀"}"#), None);
    assert_eq!(look(&mut v), ["⠋ $ 跑测试😀"]);
}

/// 预览行数是 0 的那一块整个不排：思考、命令各只剩标题。
#[test]
fn a_preview_of_no_rows_is_not_laid_out() {
    let log = Log(vec![USER.to_string(), ASK.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    let _back = opt::Back;
    opt::THOUGHT_ROWS.set(0);
    opt::PREVIEW_ROWS.set(0);
    tool_up(&mut v, "1/c1", ToolStatus::InProgress, Some("列目录"), None, None);
    let text = shown(&mut v, &log);
    assert!(text.contains("已思考") && text.contains("  │\n⠋ $ 列目录\n  │\n· ⚙ 查看 · /w/图.png") && !text.contains("│ "), "{text}");
}

/// 循环：开它的那一句和你说的话一样画，写的是敲的那一行；后面每一次一行，标签和怎么定下一次的那句不画。旧版写的两种也认。
#[test]
fn a_loop_shows_what_was_typed_and_then_one_line_for_each_round() {
    let next = "Call schedule_wakeup to set the next round, or with stop to end the loop. Without it, the next round runs in 25 minutes.";
    let fixed = |p: &str| esc(&format!("<scheduled-task id=\"t1\">\n{p}\n</scheduled-task>\n"));
    let own = |p: &str| esc(&format!("<loop-wakeup id=\"t1\">\n{p}\n{next}\n</loop-wakeup>\n"));
    let draw = |text: &str, more: &str| {
        let log = Log([USER.to_string(), asst("好"), END.into(), format!(r#"{{"k":"user","text":"{text}"{more},"at":9000}}"#), asst("看过了"), END.into()].into(), false, 0);
        let text = shown(&mut View::new(SessionId(0)), &log);
        assert!(!text.contains("t1") && !text.contains("Call schedule"), "{text}");
        text
    };
    for (text, more, want) in [
        (fixed("看看 CI"), r#","typed":"/loop 5m 看看 CI\n第二行😀","woke":"t1","pace":"fixed""#, "┃\n┃ /loop 5m 看看 CI\n┃ 第二行😀\n┃\n"),
        (own("看看"), r#","woke":"t1","pace":"dynamic","shown":"看看","typed":"/loop 看看""#, "┃\n┃ /loop 看看\n┃\n"),
        (fixed("看看 CI\n  两行，结尾是表情😀"), r#","woke":"t1","pace":"fixed""#, "┃\n┃ 循环 · 看看 CI 两行，结尾是表情😀\n┃\n"),
        (own("看看 CI\n  两行，结尾是中文"), r#","woke":"t1","pace":"dynamic""#, "┃\n┃ 循环 · 看看 CI 两行，结尾是中文\n┃\n"),
        (own("看看"), r#","woke":"t1","pace":"dynamic","shown":"看看""#, "┃\n┃ 循环 · 看看\n┃\n"),
        (own("No new instructions."), r#","woke":"t1","pace":"auto""#, "┃\n┃ 循环 · 由 AI 决定\n┃\n"),
        (fixed("看看"), r#","woke":"t1","pace":"once","shown":"看看""#, "┃\n┃ 定时触发\n┃\n"),
        // 话里写着像那一格的字，不算。
        (fixed(r#"看看 ,"pace":"auto""#), r#","woke":"t1""#, "┃\n┃ 定时触发\n┃\n"),
        (fixed(r#"看看 ,"pace":"auto""#), r#","woke":"t1","pace":"fixed""#, "┃\n┃ 循环 · 看看 ,\"pace\":\"auto\"\n┃\n"),
        (fixed("The user stopped this."), r#","woke":"t1","reason":"stopped","pace":"loop""#, "┃\n┃ 循环已停止\n┃\n"),
        (fixed(""), r#","woke":"t1","reason":"aborted","pace":"loop""#, "┃\n┃ 循环已停止 · mi 已退出\n┃\n"),
    ] {
        let got = draw(&text, more);
        assert!(got.contains(want), "{more}\n{got}");
    }
    // 很长的那句话截在一行以内；提示刚好落在读到的末尾，也不露出来。
    for n in 0..200 {
        let got = draw(&own(&"长".repeat(n + 1)), r#","woke":"t1","pace":"dynamic""#);
        assert!(got.contains(&format!("循环 · {}", "长".repeat((n + 1).min(20)))), "{n} {got}");
    }
}

/// `schedule_wakeup` 那一步（照旧版：`◷ 定时触发 · 理由`）和到点交进来的那一句：那句话是 AI 写给自己的，收着时只写 `定时触发`。
#[test]
fn a_wakeup_step_and_the_turn_it_opens() {
    let ask = r#"{"k":"assistant","calls":[{"id":"w1","name":"schedule_wakeup","args":"{\"delay_seconds\":60,\"prompt\":\"看看 CI\",\"reason\":\"等 CI 跑完，结尾是中文\"}"}],"usage":{"input":10,"output":2,"cache_read":0,"cache_write":0},"model":"供应/模型","first":10,"ms":100,"at":2000}"#;
    let res = r#"{"k":"tool","id":"w1","name":"schedule_wakeup","ok":true,"output":"Next iteration at 2026-12-22 10:05.","at":2100}"#;
    let ok = r#"{"k":"assistant","text":"定好了","usage":{"input":10,"output":2,"cache_read":0,"cache_write":0},"model":"供应/模型","first":10,"ms":100,"at":2200}"#;
    let woke = |prompt: &str| format!(r#"{{"k":"user","text":"{}","woke":"t1","at":9000}}"#, esc(&format!("<scheduled-task id=\"t1\">\n{prompt}\n</scheduled-task>\n")));
    let answer = r#"{"k":"assistant","text":"醒来看过了","usage":{"input":10,"output":2,"cache_read":0,"cache_write":0},"model":"供应/模型","first":10,"ms":100,"at":9100}"#;
    let lines = |prompt: &str| Log([USER.to_string(), ask.into(), res.into(), ok.into(), END.into(), woke(prompt), answer.into(), END.into()].into(), false, 0);
    let log = lines("看看 CI\n  两行，结尾是表情😀");
    let mut v = View::new(SessionId(0));
    let text = shown(&mut v, &log);
    assert!(text.contains("┃\n┃ 定时触发\n┃\n\n  醒来看过了"), "{text}");
    assert!(!text.contains("scheduled-task"), "{text}");
    // 没等到点就没了的：只写停了，和为什么。
    for (reason, want) in [("stopped", "定时触发已停止"), ("aborted", "定时触发已停止 · mi 已退出")] {
        let mut log = lines("The user stopped this.");
        log.0[5] = log.0[5].replace(r#""woke":"t1""#, &format!(r#""woke":"t1","reason":"{reason}""#));
        let text = shown(&mut View::new(SessionId(0)), &log);
        assert!(text.contains(&format!("┃\n┃ {want}\n┃\n")) && !text.contains("The user"), "{text}");
    }
    // 展开那一段：这一步的图标和标题。
    let y = screen(&mut v, &log, 60, 30).iter().position(|r| r.contains("Used 1 tool")).unwrap();
    log.with(|s| v.click_src(s, y as u16, 0));
    assert!(shown(&mut v, &log).contains("\n  ◷ 定时触发 · 等 CI 跑完，结尾是中文\n"), "{}", shown(&mut v, &log));
    // 理由只算 `schedule_wakeup` 的：别的工具参数里有 `reason` 不进标题。
    let mut room = Room::default();
    let mut a = Args { name: "shell".into(), ..Args::new(80, opt::PREVIEW_ROWS.get() as usize, &mut room) };
    a.take("reason", "不该进标题");
    assert!(a.desc.is_empty());

    // 分两块读到的（块的交界落在这一行里的随便哪里）画出来一样。
    for pad in CHUNK - 160..CHUNK - 30 {
        let mut log = lines("看看 CI\n  两行，结尾是表情😀");
        log.0[5] = log.0[5].replace(r#""woke":"t1""#, r#""woke":"t1","pace":"fixed""#);
        log.0[5].insert_str(12, &format!(r#""context":"{}","#, "x".repeat(pad)));
        let mut v = View::new(SessionId(0));
        let text = shown(&mut v, &log);
        assert!(text.contains("┃ 循环 · 看看 CI 两行，结尾是表情😀\n"), "{pad} {text}");
        let y = text.lines().position(|r| r.contains("循环")).unwrap();
        log.with(|s| v.click_src(s, y as u16, 4));
        assert!(shown(&mut v, &log).contains("┃ 循环\n┃\n┃ 看看 CI\n┃   两行，结尾是表情😀\n┃\n\n  醒来"), "{pad} {}", shown(&mut v, &log));
    }

    // 那句话很长（这里 300 kB）：收着只读末尾的一块（索引另读几百字节）；循环的截在一行以内，再读开头的几块。
    let long = "很长的一句话，".repeat(15_000);
    let mut log = lines(&long);
    for (pace, want, most) in [(r#""woke":"t1""#, "┃ 定时触发", 2 * CHUNK), (r#""woke":"t1","pace":"fixed""#, "┃ 循环 · 很长的一句话", 3 * CHUNK)] {
        log.0[5] = log.0[5].replace(r#""woke":"t1""#, pace);
        let (rows, t) = tally(|| screen(&mut View::new(SessionId(0)), &log, 60, 30));
        let row = rows.iter().find(|r| r.contains(want)).unwrap();
        assert!((row.ends_with('…') || row.ends_with("定时触发")) && text::width(row) <= 60, "{row}");
        let read = t.iter().find(|l| l.0 == 5).map_or(0, |l| l.2);
        assert!(read > 0 && read <= most, "读了 {read} 字节");
    }
}

/// 别处来的一句点开看全文（照旧版的 `foreign_rows.rs`）：来处一行、空一行、原话，再点收起（收着的只有字和竖线点得动，展开的整条都点得动）；外面那层标签、怎么定下一次的
/// 那一句都不露。鼠标停在上面，字亮起来，竖线不变。由 AI 自己定的循环、已经停了的没有可看的，点了没有反应。
#[test]
fn what_came_from_elsewhere_opens_to_its_words() {
    let next = "Call schedule_wakeup to set the next round, or with stop to end the loop. Without it, the next round runs in 25 minutes.";
    let prompt = "看看 CI\n\n  缩进的一行，<b>不是标签</b>\n</b>\n结尾是表情😀";
    let words = "┃ 看看 CI\n┃\n┃   缩进的一行，<b>不是标签</b>\n┃ </b>\n┃ 结尾是表情😀\n┃\n";
    let fixed = format!("<scheduled-task id=\"t1\">\n{prompt}\n</scheduled-task>\n");
    let own = format!("<loop-wakeup id=\"t1\">\n{prompt}\n{next}\n</loop-wakeup>\n");
    let sent = format!("<session-message from=\"bbccddee\">\n{prompt}\n</session-message>\n");
    let from = r#","from":"0198c9a0-0000-7000-8000-00aabbccddee","title":"改接口😀""#;
    let asked = format!("<subagent-message job=\"j12\" title=\"数文件😀\">\n{prompt}\n</subagent-message>\n");
    let kid = r#","from":"0198c9a0-0000-7000-8000-001122334455","title":"数文件😀""#;
    let task = format!("{}{prompt}", peers::VENUE);
    let forked = format!("{} The compacted part of the conversation is in /x/log.jsonl.{}{prompt}", peers::FORK, peers::FORK_END);
    assert_eq!((peers::task(&task), peers::task(&forked), peers::task(prompt)), (prompt, prompt, prompt));
    let line = |text: &str, more: &str| Log([USER.to_string(), asst("好"), END.into(), format!(r#"{{"k":"user","text":"{}"{more},"at":9000}}"#, esc(text)), asst("看过了"), END.into()].into(), false, 0);
    let find = |v: &mut View, log: &Log, what: &str| screen(v, log, 60, 30).iter().position(|r| r.contains(what)).unwrap() as u16;
    for (text, more, shut, open) in [
        (&*fixed, r#","woke":"t1""#, "定时触发", "定时触发"),
        (&fixed, r#","woke":"t1","pace":"once","shown":"看看 CI""#, "定时触发", "定时触发"),
        (&fixed, r#","woke":"t1","pace":"fixed""#, "循环 · 看看 CI 缩进的一行，<b>不是标签</b> </b> 结尾是…", "循环"),
        (&own, r#","woke":"t1","pace":"dynamic""#, "循环 · 看看 CI 缩进的一行，<b>不是标签</b> </b> 结尾是…", "循环"),
        (&sent, from, "会话 bbccddee 发来：看看 CI 缩进的一行，<b>不是标签</b>…", "会话 bbccddee「改接口😀」发来："),
        (&asked, kid, "子代理 j12 发来：看看 CI 缩进的一行，<b>不是标签</b> </…", "子代理 j12「数文件😀」发来："),
        // 派它的会话说的，外面没有包标签：头一行、末一行都是原话。
        (prompt, from, "主会话发来：看看 CI 缩进的一行，<b>不是标签</b> </b> 结…", "主会话发来："),
        (&task, from, "主会话发来：看看 CI 缩进的一行，<b>不是标签</b> </b> 结…", "主会话发来："),
        (&forked, from, "主会话发来：看看 CI 缩进的一行，<b>不是标签</b> </b> 结…", "主会话发来："),
    ] {
        let log = line(text, more);
        let mut v = View::new(SessionId(0));
        v.sub = open.starts_with('主') as u8;
        let was = shown(&mut v, &log);
        assert!(was.contains(&format!("┃\n┃ {shut}\n┃\n\n  看过了")), "{more}\n{was}");
        let y = find(&mut v, &log, shut);
        // 停在那一行的字上、它上下空行的竖线上，都是这一条；字的右边、竖线的左边不是。
        let (bar, wide) = (-2i16 as u16, text::width(shut) as u16);
        for (dy, x, on) in [(y - 1, bar, true), (y - 1, 3, false), (y, bar - 1, false), (y, bar, true), (y, bar + 1, true), (y, wide - 1, true), (y, wide, false), (y + 1, bar, true), (y + 1, bar + 1, false)] {
            assert_eq!(v.target(dy, x), v.target(y, 3).filter(|_| on), "{more} {dy} {x}");
        }
        v.over = v.target(y, 3);
        assert!(v.over.is_some() && v.maybe(y, 3), "{more}");
        let lit = lit_row(&mut v, &log, y);
        assert!(lit.0 && !lit.1, "{more} {lit:?}");
        v.over = None;
        assert!(!lit_row(&mut v, &log, y).0);
        // 点开，在里面随便哪一行再点一下就收起。
        for at in 0..7 {
            log.with(|s| v.click_src(s, y, 3));
            let full = shown(&mut v, &log);
            assert!(full.contains(&format!("┃\n┃ {open}\n┃\n{words}\n  看过了")) && !full.contains("schedule_wakeup") && !full.contains("t1"), "{more}\n{full}");
            log.with(|s| v.click_src(s, y + at, 3));
            assert_eq!(shown(&mut v, &log), was, "{more} {at}");
        }
        // 窄窗口里折行，一行都不超出去；改了宽度还点开着，和从头排的一样。
        log.with(|s| v.click_src(s, y, 3));
        for w in [24, 9, 60] {
            let rows = screen(&mut v, &log, w, 60);
            assert!(rows.iter().all(|r| text::width(r) <= w as usize), "{more} {rows:#?}");
            assert!(rows.concat().replace(['┃', ' '], "").contains("结尾是表情😀"), "{more} {w} {rows:#?}");
        }
        assert!(shown(&mut v, &log).contains(words), "{more}");
    }
    for (text, more, want) in [
        (&*format!("<loop-wakeup id=\"t1\">\nNo new instructions.\n{next}\n</loop-wakeup>\n"), r#","woke":"t1","pace":"auto""#, "循环 · 由 AI 决定"),
        ("<scheduled-task id=\"t1\" reason=\"stopped\">\nThe user stopped this.\n</scheduled-task>\n", r#","woke":"t1","reason":"stopped""#, "定时触发已停止"),
    ] {
        let log = line(text, more);
        let mut v = View::new(SessionId(0));
        let y = find(&mut v, &log, want);
        assert_eq!(v.target(y, 3), None, "{more}");
        let was = shown(&mut v, &log);
        log.with(|s| v.click_src(s, y, 3));
        assert_eq!(shown(&mut v, &log), was, "{more}");
    }
    // 一万行的一封：画露着的那一屏，停在中间、末尾，和从头排的一样；不整份留着。
    let long: String = (0..10_000).map(|n| format!("第 {n} 行，结尾是中文\n")).collect();
    let log = line(&format!("<session-message from=\"bbccddee\">\n{long}</session-message>\n"), from);
    let mut v = View::new(SessionId(0));
    let y = find(&mut v, &log, "发来：");
    log.with(|s| v.click_src(s, y, 3));
    let rows = screen(&mut v, &log, 60, 30);
    assert!(rows.join("\n").contains("┃\n┃ 第 0 行，结尾是中文\n┃ 第 1 行"), "{rows:#?}");
    log.with(|s| v.scroll_src(s, 5000));
    let mid = screen(&mut v, &log, 60, 30);
    let mut fresh = View::new(SessionId(0));
    screen(&mut fresh, &log, 60, 30);
    log.with(|s| fresh.click_src(s, y, 3));
    log.with(|s| fresh.scroll_src(s, 5000));
    assert_eq!(screen(&mut fresh, &log, 60, 30), mid);
    assert!(mid.iter().filter(|r| r.contains("行，结尾是中文")).count() >= 28, "{mid:#?}");
    log.with(|s| v.scroll_src(s, 20_000));
    let end = shown(&mut v, &log);
    assert!(end.contains("┃ 第 9999 行，结尾是中文\n┃\n\n  看过了") && !end.contains("session-message"), "{end}");
    // 走到过末尾，一共几行就知道了：回到中间，不再从那里读到末尾。
    let (_, t) = tally(|| {
        log.with(|s| v.scroll_src(s, -5000));
        screen(&mut v, &log, 60, 30)
    });
    assert!(bytes_of(&t) <= 3 * CHUNK, "{t:?}");
}

/// 谁发来的：派这个子代理的是主会话还是上一层的子代理，自己派的子代理；只有一行的也看得见。点开以后标题太长的截短，后面的「发来」留着；标题在两种语言里都写。
#[test]
fn who_sent_it_is_said_in_a_few_words() {
    let _back = opt::Back;
    let long = "派一个子代理去数一数有几个文件，再派一个看看测试，".repeat(9);
    let from = format!(r#","from":"0198c9a0-0000-7000-8000-00aabbccddee","title":"{long}""#);
    let line = |text: &str| Log([USER.to_string(), asst("好"), END.into(), format!(r#"{{"k":"user","text":"{}"{from},"at":9000}}"#, esc(text)), asst("看过了"), END.into()].into(), false, 0);
    let session = "<session-message from=\"bbccddee\">\n接着看😀\n</session-message>\n";
    let agent = "<subagent-message job=\"j3\" title=\"x\">\n接着看😀\n</subagent-message>\n";
    for (lang, sub, text, shut, head, tail) in [
        ("zh", 0, session, "会话 bbccddee 发来：", "会话 bbccddee「派一个子代理", "…」发来："),
        ("zh", 1, "接着看😀", "主会话发来：", "主会话发来：", "主会话发来："),
        ("zh", 1, agent, "子代理 j3 发来：", "子代理 j3「派一个子代理", "…」发来："),
        ("zh", 2, "接着看😀", "会话 bbccddee 发来：", "会话 bbccddee「派一个子代理", "…」发来："),
        ("en", 0, session, "From session bbccddee: ", "From session bbccddee \"派一个子代理", "…\":"),
        ("en", 1, "接着看😀", "From the main session: ", "From the main session:", "From the main session:"),
        ("en", 2, agent, "From subagent j3: ", "From subagent j3 \"派一个子代理", "…\":"),
    ] {
        assert_eq!(opt::config(&[("ui.language", lang)]), []);
        let log = line(text);
        for w in [60, 90] {
            let mut v = View::new(SessionId(0));
            v.sub = sub;
            let was = screen(&mut v, &log, w, 30);
            let y = was.iter().position(|r| *r == format!("┃ {shut}接着看😀")).unwrap_or_else(|| panic!("{was:#?}")) as u16;
            log.with(|s| v.click_src(s, y, 3));
            let rows = screen(&mut v, &log, w, 30);
            let row = rows.iter().find(|r| r.contains(head)).unwrap_or_else(|| panic!("{rows:#?}"));
            assert!(row.ends_with(tail) && text::width(row) <= w as usize && (head == tail || text::width(row) + 6 > w as usize), "{row}");
            assert!(rows.join("\n").contains(&format!("{row}\n┃\n┃ 接着看😀\n┃\n\n  看过了")), "{rows:#?}");
        }
    }
}

/// 正文第 `y` 行的字亮着没有，左边的竖线亮着没有。
fn lit_row(v: &mut View, log: &Log, y: u16) -> (bool, bool) {
    let row = screen(v, log, 60, 30).swap_remove(y as usize);
    let mut line = Line::new();
    line.push(&row, theme::DIM);
    v.tint(&Geo::flush(60, 35), y, &mut line);
    let bar = row.find('┃').unwrap() as u32;
    let on = |at: u32| line.spans.iter().find(|s| s.0 > at).unwrap().1.role == Role::Hover;
    (on(bar + 4), on(bar))
}

/// 别的会话发来的一句：一行暗色的「会话 编号 发来：那句话」，不是你说的话的样子。编号在行尾，很长的一封也不整份读。
/// 来回太多停下来时有一行说明，撤回了也还在。
#[test]
fn a_message_from_another_session_is_one_line_and_not_yours() {
    let _back = opt::Back;
    let shown = |log: &Log| screen(&mut View::new(SessionId(0)), log, 90, 30).join("\n").trim_end().to_string();
    let sent = |text: &str, tail: &str| format!(r#"{{"k":"user","text":"{}",{tail},"at":9000}}"#, esc(&format!("<session-message from=\"bbccddee\">\n{text}\n</session-message>\n")));
    let from = r#""from":"0198c9a0-0000-7000-8000-00aabbccddee""#;
    let titled = format!(r#"{from},"title":"改接口「二」😀""#);
    let lines = |row: String| Log([USER.to_string(), asst("好"), END.into(), row, asst("看过了"), END.into()].into(), false, 0);
    for (lang, said) in [("zh", ["会话 bbccddee 发来：", "会话 bbccddee 发来：", "外部发来："]), ("en", ["From session bbccddee: ", "From session bbccddee: ", "From outside: "])] {
        assert_eq!(opt::config(&[("ui.language", lang)]), []);
        for (tail, want) in [&*titled, from, r#""from":"outside""#].iter().zip(said) {
            let text = shown(&lines(sent("看看接口\n  两行，结尾是表情😀", tail)));
            assert!(text.contains(&format!("┃\n┃ {want}看看接口 两行，结尾是表情😀\n┃\n\n  看过了")) && !text.contains("session-message"), "{text}");
        }
    }
    assert_eq!(opt::config(&[("ui.language", "zh")]), []);
    // 早先收下的，里面什么都没有写：不露出标签。
    for text in ["", " ", "\n"] {
        let text = shown(&lines(sent(text, &titled)));
        assert!(text.contains("┃ 会话 bbccddee 发来：") && !text.contains("session-message"), "{text}");
    }
    // 原文里写着一样的一格，不会当成是它发来的；旧版记下的「那个会话空闲了」也是这样一行。
    let text = shown(&lines(sent(r#"a","from":"x","title":"假的"#, &titled)));
    assert!(text.contains("┃ 会话 bbccddee 发来：a\",\"from\""), "{text}");
    let idle = format!(r#"{{"k":"user","text":"{}","peer":"0198c9a0-0000-7000-8000-00aabbccddee","reason":"completed","at":9000}}"#, esc("<session-idle session=\"bbccddee\" reason=\"completed\">\n改好了\n</session-idle>\n"));
    let text = shown(&lines(idle));
    assert!(text.contains("┃\n┃ 会话 bbccddee 发来：改好了\n┃\n"), "{text}");

    // 300 kB 的一封：开头几块、末尾一块。
    let log = lines(sent(&"很长的一句话，".repeat(15_000), &titled));
    let (rows, t) = tally(|| screen(&mut View::new(SessionId(0)), &log, 80, 30));
    let row = rows.iter().find(|r| r.contains("发来：很长")).unwrap();
    assert!(row.ends_with('…') && text::width(row) <= 80, "{row}");
    let read = t.iter().find(|l| l.0 == 3).map_or(0, |l| l.2);
    assert!(read > 0 && read <= 5 * CHUNK, "读了 {read} 字节");

    // 画好以后这一行读不到了（日志在外面被截短，硬盘读出错），窗口变窄、变宽要重新排：少几个字，不能崩。
    let log = lines(sent("在吗，结尾是表情😀", &titled));
    for n in 0.. {
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 60, 30);
        LEFT.set(n);
        let texts = [40, 90].map(|w| screen(&mut v, &log, w, 30).join("\n"));
        if LEFT.replace(usize::MAX) > 0 {
            assert!(texts[1].contains("发来：在吗，结尾是表情😀\n"), "{}", texts[1]);
            break;
        }
    }

    let mut log = lines(sent("在吗", &titled));
    log.0.push(r#"{"k":"note","said":{"key":"message/paused","fields":{"hops":100}},"at":9500}"#.into());
    assert!(shown(&log).ends_with("\n\n  ● 会话间消息已暂停：已连续往来 100 次，发送任意消息后继续"), "{}", shown(&log));
    log.0[3..6].iter_mut().for_each(|l| *l = l.replacen(r#"{"k":""#, r#"{"k":"没有了-"#, 1));
    log.0.push(r#"{"k":"withdraw","skip":[[3,7]]}"#.into());
    log.2 += 1;
    let text = shown(&log);
    assert!(text.contains("会话间消息已暂停") && !text.contains("在吗"), "{text}");
}

/// 想完了才给字的模型：开始想的时候来的是空的。标题马上有、时间在走，不写长短；字来了照平常；一直没有字的，写进日志以后没有这一步。
#[test]
fn a_thought_shows_before_its_first_word() {
    let mut log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    think(&mut v, "");
    assert!(v.thinking());
    let title = |v: &mut View, log: &Log| screen(v, log, 60, 20).into_iter().find(|r| r.contains("思考中") || r.contains("已思考"));
    let row = title(&mut v, &log).unwrap();
    assert_eq!(row.matches(" · ").count(), 1, "{row}");
    think(&mut v, "");
    think(&mut v, "想一想，结尾是中文");
    let rows = screen(&mut v, &log, 60, 20);
    assert!(rows.iter().any(|r| r.contains("思考中") && r.matches(" · ").count() == 2) && rows.iter().any(|r| r.contains("│ 想一想，结尾是中文")), "{rows:?}");

    // 还没有字就断了，等着重试：不再说在想。
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    think(&mut v, "");
    v.update(&Update::Retry { attempt: 1, limit: 8, wait_ms: 1000, message: "断了" });
    assert_eq!((title(&mut v, &log), v.thinking()), (None, false));

    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    think(&mut v, "");
    say(&mut v, "好了😀");
    assert!(!v.thinking());
    log.0.push(r#"{"k":"assistant","text":"好了😀","usage":{"input":1,"output":1},"model":"m","at":5000,"ms":1}"#.into());
    v.update(&Update::TurnMeta { model: "m", ms: 2, usage: spent(1, 1, 0), first_ms: 1 });
    let rows = screen(&mut v, &log, 60, 20);
    assert_eq!(rows.iter().filter(|r| !r.is_empty()).cloned().collect::<Vec<_>>(), whole_doc(&log, &|_| {}).into_iter().filter(|r| !r.is_empty()).collect::<Vec<_>>());
}

/// 点开着正在收的思考，它写进日志以后还从原来的地方接着排：记号里的位置两边是同一种数法。
#[test]
fn an_opened_thought_keeps_its_rows_when_it_lands() {
    let mut log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    let thought: String = (0..40).map(|i| format!("第{i}行，结尾是中文\n")).collect();
    screen(&mut v, &log, 60, 20);
    think(&mut v, &thought);
    v.items[1].open = 1;
    screen(&mut v, &log, 60, 20);
    let line = many_calls(3, "ls 目录😀", "列目录");
    log.0.push(line.replace(r#""reasoning":"想一想，结尾是中文""#, &format!(r#""reasoning":"{}""#, esc(&thought))));
    v.top = Some((1, 40));
    v.live.calls = 3;
    tool_up(&mut v, "1/c0", ToolStatus::InProgress, Some("列目录"), None, None);
    let rows = screen(&mut v, &log, 60, 20);
    assert!(rows.iter().any(|r| r.contains("第39行，结尾是中文")) && rows.iter().any(|r| r.contains("列目录2")), "{rows:?}");
    let fresh = whole_doc(&log, &|v| v.items[1].open = 1);
    let at = fresh.iter().position(|r| r == &rows[0]).unwrap();
    assert_eq!(rows[..10], fresh[at..at + 10]);
}

/// 正在收的长回答：收到的一截正好停在行首（对照表里记的一处就是一个记号），滚回上面再往下滚，一行也不少。
#[test]
fn scrolling_through_a_reply_still_arriving_line_by_line_misses_no_line() {
    let log = Log(vec![USER.into()], true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    SAID.with_borrow_mut(|p| p.clear());
    for i in 0..400 {
        say(&mut v, &format!("- 第{i}条，结尾是宽字符😀\n"));
        screen(&mut v, &log, 60, 20);
    }
    log.with(|s| v.scroll_src(s, -10_000));
    let mut seen = Vec::new();
    for _ in 0..60 {
        for r in screen(&mut v, &log, 60, 20) {
            if let Some(n) = r.split_once("▪ 第").and_then(|r| r.1.split_once('条')).map(|r| r.0.parse::<usize>().unwrap()) {
                if seen.last().is_none_or(|&l| n > l) {
                    seen.push(n);
                }
            }
        }
        log.with(|s| v.scroll_src(s, 7));
    }
    assert_eq!(seen, (0..400).collect::<Vec<_>>());
}

/// 点开的一步让这一段顶到了行数的上限：末尾写明省略了几行，和从头排的一样。
#[test]
fn opening_a_step_past_the_row_limit_says_how_many_rows_are_left_out() {
    let cmd = esc(&format!(r#"{{"description":"七万行","command":"{}"}}"#, esc(&"x\n".repeat(70_000))));
    let log = Log(
        vec![
            USER.to_string(),
            format!(r#"{{"k":"assistant","calls":[{{"id":"c","name":"shell","args":"{cmd}"}}],"usage":{{"input":1,"output":1}},"model":"m","first":1,"ms":2,"at":4000}}"#),
            r#"{"k":"tool","id":"c","name":"shell","ok":true,"output":"好","at":5000}"#.into(),
        ],
        true,
        0,
    );
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 30);
    let y = v.drawn.iter().position(|d| d.2 == 2).unwrap();
    log.with(|s| v.click_src(s, y as u16, 4));
    let i = v.items.iter().position(|it| it.kind == Kind::Steps).unwrap();
    v.top = Some((i as u32, 65_520));
    let opened = screen(&mut v, &log, 60, 30);
    assert!(opened.iter().any(|r| r.contains("已省略")), "{opened:?}");
    v.cache.clear();
    v.items[i].h = UNK;
    assert_eq!(opened, screen(&mut v, &log, 60, 30));
}

/// 段刚收成一行、屏上还是展开着的上一帧：这时滚一下再点它的一步，不认。
#[test]
fn a_click_on_a_step_that_just_folded_does_nothing() {
    let log = Log(long_turn(6), true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    SAID.with_borrow_mut(|p| p.clear());
    say(&mut v, "好了，结尾是中文");
    log.with(|s| v.sync(s));
    log.with(|s| v.scroll_src(s, -3));
    let y = v.drawn.iter().position(|d| d.2 > 1).unwrap();
    log.with(|s| v.click_src(s, y as u16, 6));
    let rows = screen(&mut v, &log, 60, 20);
    v.cache.clear();
    v.items.iter_mut().for_each(|it| it.h = UNK);
    assert_eq!(rows, screen(&mut v, &log, 60, 20));
}

/// 时间线的几项改了都看得见：各预览几行、制表符画成几格、翻一页滚几行、长回答停不停在开头。改完重新读配置
/// （[`View::relay`]）以后，已经画着的这一份和重新打开的一样。
#[test]
fn every_setting_of_the_timeline_takes_effect() {
    let _shown = opt::previews();
    let _back = opt::Back;
    let lines = |what: &str| (1..=70).map(|i| format!("{what}{i}行\t末😀")).collect::<Vec<_>>().join("\n");
    let args = format!(r#"{{"description":"列","command":"{}"}}"#, esc(&lines("令")));
    let ask = format!(r#"{{"k":"assistant","reasoning":"{}","calls":[{{"id":"c1","name":"shell","args":"{}"}}],"usage":{{"input":1,"output":1}},"model":"m","first":1,"ms":2,"at":4000}}"#, esc(&lines("想")), esc(&args));
    let log = Log(vec![USER.to_string(), ask], true, 0);
    let mut v = View::new(SessionId(0));
    let mut look = || {
        log.with(|s| v.relay(s));
        let rows = screen(&mut v, &log, 60, 150);
        assert_eq!(rows, screen(&mut View::new(SessionId(0)), &log, 60, 150));
        let of = |what: &str| rows.iter().filter(|r| r.trim_start().strip_prefix("│ ").is_some_and(|r| r.starts_with(what))).cloned().collect::<Vec<_>>();
        (of("想"), of("令"))
    };
    let (thought, cmd) = look();
    assert_eq!((thought.len(), cmd.len()), (15, 10));
    assert!(thought[14].ends_with("│ 想70行    末😀") && cmd[0].ends_with("│ 令1行    末😀"), "{thought:?} {cmd:?}");
    opt::THOUGHT_ROWS.set(3);
    opt::PREVIEW_ROWS.set(2);
    opt::TAB.set(1);
    let (thought, cmd) = look();
    assert_eq!((thought.len(), cmd.len()), (3, 2));
    assert!(thought[0].ends_with("│ 想68行 末😀") && cmd[1].ends_with("│ 令2行 末😀"), "{thought:?} {cmd:?}");
    opt::THOUGHT_ROWS.set(60);
    opt::PREVIEW_ROWS.set(60);
    let (thought, cmd) = look();
    assert_eq!((thought.len(), cmd.len()), (60, 60));

    assert_eq!(v.page(), 75);
    opt::PAGE_PERCENT.set(100);
    // 固定的那句话盖住的两行翻过去还看得到。
    assert_eq!(v.page(), 148);
    opt::PAGE_PERCENT.set(10);
    assert_eq!(v.page(), 15);

    let log = Log(vec![USER.to_string()], true, 0);
    for stop in [1, 0] {
        opt::STOP_AT_TOP.set(stop);
        let mut v = View::new(SessionId(0));
        SAID.set(String::new());
        shown(&mut v, &log);
        say(&mut v, &format!("回答的开头。\n\n{}结尾是中文😀", "一段。\n\n".repeat(40)));
        let rows = screen(&mut v, &log, 60, 20);
        assert_eq!((v.following(), rows[2].contains("回答的开头"), rows[19].contains("结尾是中文😀")), (stop == 0, stop == 1, stop == 0), "{rows:?}");
    }
}

/// 比一屏长的回答在两帧之间整条到齐（网关攒齐了一次发回来的、机器忙的时候）：照样停在它的开头。先画过几帧再写完的也停一次，不停第二次；
/// 一屏放得下的、关了这一项的跟到底；写完画过以后，回到了底部的不再拉回去，窗口变矮了也不。
#[test]
fn a_long_answer_that_comes_whole_between_two_frames_is_shown_from_its_start() {
    let _back = opt::Back;
    let long = format!("回答的开头。\n\n{}结尾是中文😀", "一段。\n\n".repeat(40));
    for (text, stop, drawn, at_top) in [(&*long, 1, 0, true), (&long, 1, 12, true), (&long, 1, long.len() / 2, true), (&long, 0, 0, false), ("回答的开头。\n\n结尾是中文😀", 1, 0, false)] {
        opt::STOP_AT_TOP.set(stop);
        let mut log = Log(vec![USER.to_string()], true, 0);
        let mut v = View::new(SessionId(0));
        SAID.set(String::new());
        screen(&mut v, &log, 60, 20);
        let (head, rest) = text.split_at(text.ceil_char_boundary(drawn));
        if drawn > 0 {
            say(&mut v, head);
            screen(&mut v, &log, 60, 20);
        }
        say(&mut v, rest);
        log.0.push(format!(r#"{{"k":"assistant","text":"{}","usage":{{"input":10,"output":2}},"model":"m","first":1,"ms":2,"at":6400}}"#, esc(text)));
        log.0.push(END.into());
        log.1 = false;
        v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
        let rows = screen(&mut v, &log, 60, 20);
        assert_eq!((rows[2].contains("回答的开头"), v.following()), (at_top, !at_top), "先画过 {drawn} 字节：{rows:?}");
        v.bottom();
        for h in [20, 3] {
            let rows = screen(&mut v, &log, 60, h);
            assert!(v.following() && rows.iter().any(|r| r.contains("▣")), "{h} 行：{rows:?}");
        }
    }
}

/// 长回答整条到齐以后、下一帧还没画就清了屏：正文区是空的，不停回清掉的回答的开头。以后的长回答照样停在开头。
#[test]
fn a_long_answer_cleared_before_the_next_frame_does_not_come_back() {
    let mut log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    for first in [true, false] {
        SAID.set(String::new());
        let text = format!("回答的开头。\n\n{}结尾是中文😀", "一段。\n\n".repeat(40));
        say(&mut v, &text);
        log.0.push(format!(r#"{{"k":"assistant","text":"{}","usage":{{"input":10,"output":2}},"model":"m","first":1,"ms":2,"at":6400}}"#, esc(&text)));
        log.0.push(END.into());
        log.1 = false;
        v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
        log.with(|s| v.sync(s));
        if first {
            v.clear();
            let rows = screen(&mut v, &log, 60, 20);
            assert!(v.following() && rows.iter().all(|r| r.is_empty()), "{rows:?}");
            log.0.push(USER.replace("你好", "清屏以后说的"));
            log.1 = true;
            log.with(|s| v.sync(s));
        }
    }
    let rows = screen(&mut v, &log, 60, 20);
    assert!(rows[2].contains("回答的开头") && !v.following(), "{rows:?}");
}

/// 时间线里的每一个图标换掉以后，画面上只有它变了，别的字一个也不动；已经画着的和重新打开的一样。
#[test]
fn every_icon_is_drawn_where_it_belongs() {
    let _shown = opt::previews();
    let config = previewed;
    let _back = opt::Back;
    let step = |id: &str, name: &str, args: &str| format!(r#"{{"id":"{id}","name":"{name}","args":"{}"}}"#, esc(args));
    let cmd: String = (1..=13).map(|i| format!("令{i}\\n")).collect();
    let calls = [
        step("c1", "shell", &format!(r#"{{"description":"跑命令","command":"{cmd}"}}"#)),
        step("c2", "view", r#"{"path":"/w/图.png"}"#),
        step("c3", "view", r#"{"path":"/w/没有.png"}"#),
        step("c4", "schedule_wakeup", r#"{"delay_seconds":60,"prompt":"看看","reason":"等一等"}"#),
        step("c5", "画图", r#"{"x":1}"#),
    ];
    let ask = format!(r#"{{"k":"assistant","reasoning":"先想","calls":[{}],"usage":{{"input":1000,"output":200}},"model":"供应/模型","first":500,"ms":2500,"at":4000}}"#, calls.join(","));
    let done = |id: &str, name: &str, ok: bool| format!(r#"{{"k":"tool","id":"{id}","name":"{name}","ok":{ok},"output":"好","at":5000}}"#);
    let answer = r#"{"k":"assistant","text":"- 甲\n  - 乙\n    - 丙\n- [x] 丁\n- [ ] 戊","usage":{"input":10,"output":2},"model":"供应/模型","first":1,"ms":2,"at":6400}"#;
    let woke = format!(r#"{{"k":"user","text":"{}","woke":"t1","at":9000}}"#, esc("<scheduled-task id=\"t1\">\n看看\n</scheduled-task>\n"));
    let whole = Log([USER.to_string(), ask.clone(), done("c1", "shell", true), done("c2", "view", true), done("c3", "view", false), done("c4", "schedule_wakeup", true), done("c5", "画图", true), answer.into(), END.into(), woke].into(), false, 0);
    let running = Log(vec![USER.to_string(), ask], true, 0);
    // 28 列放不下整个结束行，折出来的几行以排队的那个点开头。
    let open = |log: &Log, w| {
        let mut v = View::new(SessionId(0));
        let y = screen(&mut v, log, w, 60).iter().position(|r| r.starts_with("  跑命令 "));
        if let Some(y) = y {
            log.with(|s| v.click_src(s, y as u16, 0));
        }
        v
    };
    let mut views = [(&whole, 60, open(&whole, 60)), (&whole, 28, open(&whole, 28)), (&running, 60, open(&running, 60))];
    let mut look = || {
        let mut all = String::new();
        for (log, w, v) in &mut views {
            log.with(|s| v.relay(s));
            let rows = screen(v, log, *w, 60);
            let mut again = open(log, *w);
            assert_eq!(rows, screen(&mut again, log, *w, 60));
            assert!(rows.iter().all(|r| text::width(r) < *w as usize), "{rows:?}");
            all.push_str(&rows.join("\n"));
            all.push_str("\n");
        }
        all
    };
    let was = look();
    // 排队的点在行首；分隔符里也是这个点，两边有空格。
    for (key, from, to) in [
        ("icon.shell", "$ 跑命令", "Q 跑命令"),
        ("icon.view", "⚙ 查看", "Q 查看"),
        ("icon.tool", "⚙ 画图", "Q 画图"),
        ("icon.think", "✳", "Q"),
        ("icon.error", "✗", "Q"),
        ("icon.wakeup", "◷", "Q"),
        ("icon.spinner", "⠋", "Q"),
        ("icon.queued", "\n· ", "\nQ "),
        ("icon.queued", "\n  · ", "\n  Q "),
        ("icon.step_line", "│", "Q"),
        ("icon.omitted", "⋮", "Q"),
        ("icon.user_bar", "┃", "Q"),
        ("icon.done", "▣", "Q"),
        ("icon.separator", " · ", " Q "),
        ("icon.checked", "☑", "Q"),
        ("icon.unchecked", "☐", "Q"),
    ] {
        assert!(was.contains(from), "{key} {was}");
        let val = if key == "icon.separator" { to } else { "Q" };
        assert_eq!(config(&[(key, val)]), []);
        let want = match key {
            "icon.queued" => was.replace("\n· ", "\nQ ").replace("\n  · ", "\n  Q "),
            "icon.separator" => was.replace("\n  · ", "\n  * ").replace(from, to).replace("\n  * ", "\n  · "),
            _ => was.replace(from, to),
        };
        assert_eq!(look(), want, "{key}");
    }
    assert_eq!(config(&[("icon.bullets", "一二三")]).len(), 1);
    assert_eq!(look(), was);
    assert_eq!(config(&[("icon.bullets", "123")]), []);
    assert_eq!(look(), was.replace('▪', "1").replace('•', "2").replace('◦', "3"));
    // 转圈的几格照写的轮着来，数到头了从头再来。
    assert_eq!(config(&[("icon.spinner", "abc")]), []);
    let (g, v, mut line) = (Geo::flush(60, 65), View::new(SessionId(0)), Line::new());
    let spin: String = (0..7).map(|frame| {
        v.compose(&g, Some((&Line::new(), Meta { gut: G_SPIN, ..Meta::default() })), frame, &mut line);
        line.text.trim().to_string()
    }).collect();
    assert_eq!(spin, "abcabca");
    // 分隔符宽了：概要行、结束行放不下的照样截、照样折，不超出去；每一格还在。
    assert_eq!(config(&[("icon.separator", " ｜中｜ ")]), []);
    let text = look();
    assert!(text.contains("跑命令 ｜中｜ 4 tools ｜中｜ ") && text.contains("\n  · 5.5s ｜中｜ ") && !text.contains("s · "), "{text}");
    assert_eq!((config(&[]), look()), (vec![], was));
}

/// 命令还在写的时候，改多了的预览行数也看得到（平常只看参数开头的 4 kB）。
#[test]
fn a_longer_preview_shows_a_command_still_arriving() {
    let _back = opt::Back;
    opt::PREVIEW_ROWS.set(60);
    let log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    shown(&mut v, &log);
    let cmd: String = (1..=80).map(|i| format!("{i} {}\n", "宽".repeat(25))).collect();
    call(&mut v, "1/c1", "shell", &format!(r#"{{"description":"长","command":"{}"#, esc(&cmd)));
    let rows = screen(&mut v, &log, 60, 100);
    assert_eq!(rows.iter().filter(|r| r.trim_start().starts_with("│ ") && r.contains("宽宽")).count(), 60, "{rows:?}");
}

fn fresh(log: &Log, v: &View, w: u16, h: u16) -> (View, Vec<String>) {
    let mut f = View::new(SessionId(0));
    screen(&mut f, log, w, h);
    f.top = v.top;
    let rows = screen(&mut f, log, w, h);
    (f, rows)
}

/// 预览着输出、一帧里到了两个结果，现在跑的那一步已经有输出：后面的步都不错行。
#[test]
fn two_results_in_one_frame_move_the_steps_after_them() {
    let _back = opt::Back;
    opt::OUTPUT_ROWS.set(3);
    let calls: Vec<String> = (0..40).map(|k| format!(r#"{{"id":"c{k}","name":"shell","args":"{{\"description\":\"第{k}步\",\"command\":\"ls 目录😀\"}}"}}"#)).collect();
    let mut log = Log(vec![USER.to_string(), format!(r#"{{"k":"assistant","calls":[{}],"usage":{{"input":1,"output":1}},"model":"m","first":1,"ms":2,"at":4000}}"#, calls.join(","))], true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 40);
    for k in 0..36 {
        log.0.push(format!(r#"{{"k":"tool","id":"c{k}","name":"shell","ok":true,"output":"好","at":5000}}"#));
        tool_up(&mut v, "c", ToolStatus::Completed, None, None, None);
        tool_up(&mut v, "d", ToolStatus::InProgress, Some("下一个"), None, None);
        RUN.set(String::new());
        tool_up(&mut v, "d", ToolStatus::InProgress, None, None, Some("一\n二\n三\n四，结尾是中文\n"));
        if k % 2 == 1 {
            let rows = screen(&mut v, &log, 60, 40);
            let (f, want) = fresh(&log, &v, 60, 40);
            assert_eq!((v.items[1].h, rows), (f.items[1].h, want), "第 {k} 个结果");
        }
    }
    // 留着的几步，结束了的命令的输出和命令的预览一样是一段字，正好够大。
    let kept: Vec<&String> = v.near.iter().filter(|s| s.out.0 > 0).map(|s| &s.out.1).collect();
    assert!(!kept.is_empty() && kept.iter().all(|o| *o == "好\n" && o.capacity() == o.len()), "{kept:?}");
}

/// 只有一行高的窗口里正好是一步后面的那根线：那一步出错了，线跟着变红。
#[test]
fn the_line_after_a_step_that_failed_turns_red_when_it_is_all_that_shows() {
    let _shown = opt::previews();
    let calls: Vec<String> = (0..12).map(|k| format!(r#"{{"id":"c{k}","name":"shell","args":"{{\"description\":\"第{k}步\",\"command\":\"ls 目录😀\"}}"}}"#)).collect();
    let mut log = Log(vec![USER.to_string(), format!(r#"{{"k":"assistant","calls":[{}],"usage":{{"input":1,"output":1}},"model":"m","first":1,"ms":2,"at":4000}}"#, calls.join(","))], true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 1);
    // 头一步是标题、预览两行，第三行是线；后面的步够多，这一行在一个记号的前面，会留用。
    v.top = Some((1, 1 + 2));
    assert_eq!(screen(&mut v, &log, 60, 1)[0].trim(), "│");
    let color = |v: &View| v.row_at(v.cache.iter().position(|l| l.item == 1).unwrap(), 2).unwrap().0.spans[0].1;
    log.0.push(r#"{"k":"tool","id":"c0","name":"shell","ok":false,"output":"坏了","at":5000}"#.into());
    tool_up(&mut v, "c", ToolStatus::Completed, None, None, None);
    screen(&mut v, &log, 60, 1);
    assert!(color(&v) == theme::ERROR);
}

/// 从中间读起的思考，末段的缩进照留：折出来的和整段从头折的一样。
#[test]
fn a_thought_read_from_the_middle_keeps_the_indent_of_its_last_paragraph() {
    let t = format!("{}\n    {}", "前面一段没有换行，折成很多行；".repeat(300), "一段缩进的长思考，折成很多行；".repeat(120));
    let log = Log(vec![format!(r#"{{"k":"assistant","reasoning":"{}","usage":{{"input":1,"output":1}},"model":"m","first":1,"ms":2000,"at":6400}}"#, esc(&t))], false, 0);
    let mut whole = Tail::default();
    whole.feed(&t, thought_w(58));
    let (got, reads) = tally(|| log.with(|s| read_thought(s, 0, 58, false, &mut Vec::new())));
    assert!(bytes_of(&reads) < t.len(), "没有从中间读起");
    assert_eq!(got.rows, last_rows(&whole.s, 58));
}

/// 先发了调用、过了一会儿才想、再开口：想的用时不是负的。
#[test]
fn a_thought_that_starts_after_a_call_never_takes_negative_time() {
    let log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    call(&mut v, "1/c1", "shell", "{\"description\":\"列目录\",\"command\":\"ls\"}");
    std::thread::sleep(std::time::Duration::from_millis(5));
    think(&mut v, "后来才想，结尾是中文");
    SAID.with_borrow_mut(|p| p.clear());
    say(&mut v, "说一句😀");
    let rows = screen(&mut v, &log, 60, 20);
    assert!(rows.iter().any(|r| r.trim() == "Thought for 1s"), "{rows:?}");
}

/// 往上滚着、停在哪一行都一样：底下在想的时候每一帧一个字节都不从日志读。
#[test]
fn a_frame_while_scrolled_up_in_a_running_turn_reads_nothing_wherever_it_stops() {
    let idea = "这一步要想得长一点，写满整整一行，看看一步有多重，结尾是中文；".repeat(6);
    let cmd = format!("echo {}\n", "很长的一条命令写满一行，结尾是中文；".repeat(16)).repeat(12);
    let mut lines = vec![USER.to_string()];
    for k in 0..12 {
        lines.push(format!(r#"{{"k":"assistant","reasoning":"{}","calls":[{{"id":"c{k}","name":"shell","args":"{}"}}],"usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2,"at":{}}}"#, esc(&format!("{idea}\n").repeat(14)), esc(&format!(r#"{{"description":"第{k}步","command":"{}"}}"#, esc(&cmd))), 2000 + k));
        lines.push(format!(r#"{{"k":"tool","id":"c{k}","name":"shell","ok":true,"output":"好","at":{}}}"#, 2001 + k));
    }
    let log = Log(lines, true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 240, 50);
    think(&mut v, "正在想");
    screen(&mut v, &log, 240, 50);
    let mut bad = Vec::new();
    for up in 1..=120 {
        log.with(|s| v.scroll_src(s, -1));
        screen(&mut v, &log, 240, 50);
        let mut last = 0;
        for _ in 0..3 {
            let (_, t) = tally(|| {
                think(&mut v, "，又想了一点");
                screen(&mut v, &log, 240, 50)
            });
            last = t.iter().filter(|l| l.0 != LIVE).map(|l| l.2).sum::<usize>();
        }
        if last > 0 {
            bad.push((up, last));
        }
    }
    assert!(bad.is_empty(), "往上滚几行、每帧读几个字节：{bad:?}");
}

/// 点开正在想的那一步，随便滚到哪、改大小、攒几截才画一帧、有一帧没有读全：画的和从头排的一样，最后一个记号在原文的位置和字数一直对得上，
/// 读全了以后又是写满一段才读一次。
#[test]
fn an_opened_thought_still_arriving_stays_in_step_with_its_marks() {
    let _back = opt::Back;
    let digits = |s: &[String]| s.iter().map(|l| if l.contains("思考") { String::new() } else { l.clone() }).collect::<Vec<_>>();
    for seed in 1..=30u64 {
        let mut x = seed.wrapping_mul(0x9e3779b97f4a7c15);
        let mut rnd = |n: usize| {
            (x ^= x << 13, x ^= x >> 7, x ^= x << 17);
            (x >> 20) as usize % n
        };
        opt::EXPAND.set((seed % 2) as u32);
        let log = Log(vec![USER.to_string()], true, 0);
        let (mut v, mut sent, mut size) = (View::new(SessionId(0)), String::new(), (80, 40));
        screen(&mut v, &log, 80, 40);
        let more = |v: &mut View, sent: &mut String, rnd: &mut dyn FnMut(usize) -> usize| {
            let k = rnd(1000);
            let one = match rnd(3) {
                0 => format!("第{k}句，\"引号\"，结尾是中文😀\n").repeat(1 + rnd(12)),
                1 => (0..1 + rnd(300)).map(|i| format!("长{k}.{i}，")).collect(),
                _ => format!("\n\n\t- 第{k}条，还没有换行"),
            };
            think(v, &one);
            sent.push_str(&one);
            PENDING.set(esc(sent));
        };
        more(&mut v, &mut sent, &mut rnd);
        screen(&mut v, &log, 80, 40);
        let seg = v.seg.unwrap();
        v.items[seg as usize].open = 1 - opt::EXPAND.get() as u16;
        v.touch(seg, 2);
        for step in 0..60 {
            (0..rnd(6)).for_each(|_| more(&mut v, &mut sent, &mut rnd));
            match rnd(6) {
                0 => size = [(80, 40), (100, 45), (40, 12)][rnd(3)],
                1 => v.top = Some((seg, rnd(v.items[seg as usize].h as usize) as u16)),
                2 => v.top = None,
                // 这一帧没有读全，末尾少一截。
                3 => PENDING.with_borrow_mut(|p| p.truncate(p.char_indices().nth_back(rnd(3000)).map_or(0, |c| c.0))),
                _ => {}
            }
            screen(&mut v, &log, size.0, size.1);
            PENDING.set(esc(&sent));
            v.touch_seg();
            let rows = screen(&mut v, &log, size.0, size.1);
            v.touch_seg();
            let (_, t) = tally(|| screen(&mut v, &log, size.0, size.1));
            let (off, at) = v.live.open;
            assert_eq!(esc(&sent[..at as usize]).len() as u32, off.saturating_sub(log::THOUGHT_AT), "种子 {seed} 第 {step} 步");
            let laid = v.cache.iter().find(|l| l.item == seg).unwrap();
            assert_eq!(laid.subs.last().map_or(0, |m| m.off), off, "种子 {seed} 第 {step} 步");
            assert!(bytes_of(&t) <= 20 << 10, "种子 {seed} 第 {step} 步读了 {t:?}");
            if rnd(8) == 0 {
                let top = v.top;
                v.touch(seg, 2);
                v.live.open = Default::default();
                let (fresh, t) = tally(|| screen(&mut v, &log, size.0, size.1));
                assert!(bytes_of(&t) <= esc(&sent).len() + (20 << 10), "种子 {seed} 第 {step} 步，从头排读了 {t:?}");
                assert!(v.top != top || digits(&rows) == digits(&fresh), "种子 {seed} 第 {step} 步\n{rows:#?}\n{fresh:#?}");
            }
        }
    }
    PENDING.set(String::new());
}

/// 前面的一步点开着（思考、命令和它的输出、后台命令的回报），下面接着在想：停在它里面的哪里都一样，每一帧不从日志读，和从头排的一样。
#[test]
fn an_opened_step_above_a_thought_still_arriving_is_read_once() {
    let _shown = opt::previews();
    let digits = |s: &[String]| s.iter().map(|l| if l.contains("思考") { String::new() } else { l.clone() }).collect::<Vec<_>>();
    let long: String = (0..900).map(|i| format!("第{i}行，word 结尾是中文😀\n")).collect();
    let cmd = many_calls(1, &long, "长命令").replace("想一想，结尾是中文", &esc(&long));
    let done = format!(r#"{{"k":"tool","id":"c0","name":"shell","ok":true,"output":"{}","at":4000}}"#, esc(&long));
    let report = format!(r#"{{"k":"user","text":"{}","at":4100,"wake":true,"job":1}}"#, esc(&long));
    let log = Log(vec![USER.to_string(), cmd, done, report], true, 0);
    for (open, what) in [(1, "思考"), (2, "命令"), (3, "回报")] {
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 80, 40);
        think(&mut v, "正在想");
        let seg = v.seg.unwrap();
        v.items[seg as usize].open = open;
        v.touch(seg, 2);
        screen(&mut v, &log, 80, 40);
        let h = v.items[seg as usize].h;
        assert!(h > 850, "{what} 没有点开：{h} 行");
        for at in [0, 30, h / 3, h / 2, h - 60, h - 20] {
            v.top = Some((seg, at));
            screen(&mut v, &log, 80, 40);
            // 刚停下来的一帧，还可以补一两行。
            think(&mut v, "，");
            screen(&mut v, &log, 80, 40);
            for i in 0..3 {
                think(&mut v, &format!("，又想了一点\n第{i}行😀"));
                let (rows, t) = tally(|| screen(&mut v, &log, 80, 40));
                assert_eq!(t, [], "{what}，停在第 {at} 行");
                v.touch(seg, 2);
                assert_eq!(digits(&rows), digits(&screen(&mut v, &log, 80, 40)), "{what}，停在第 {at} 行");
            }
        }
        // 合上它（只重数这一步）：下面在想的一步往上挪了几百行，接着到的字照样画出来。
        v.top = None;
        screen(&mut v, &log, 80, 40);
        v.items[seg as usize].open = 0;
        assert!(log.with(|s| v.redo(s, seg, [open, 0, 0])));
        // 停在离底部几行的地方，正在想的那一步露着开头。
        let bottom = log.with(|s| v.follow_start(s, 40));
        v.top = Some((seg, bottom.1 - 5));
        for i in 0..3 {
            screen(&mut v, &log, 80, 40);
            think(&mut v, &format!("，合上以后又想了一点\n第{i}行😀"));
            let rows = screen(&mut v, &log, 80, 40);
            v.touch(seg, 2);
            assert_eq!(digits(&rows), digits(&screen(&mut v, &log, 80, 40)), "合上{what}");
        }
    }
    PENDING.set(String::new());
}

#[path = "timeline_order_tests.rs"]
mod order;

#[path = "timeline_bang_tests.rs"]
mod bang;
#[path = "timeline_strip_tests.rs"]
mod strip;
#[path = "timeline_look_tests.rs"]
mod look;

#[path = "timeline_jobs_tests.rs"]
mod jobs;

#[path = "timeline_pin_tests.rs"]
mod pin;

#[path = "timeline_pick_tests.rs"]
mod pick;

#[path = "timeline_link_tests.rs"]
mod link;

#[path = "timeline_fold_tests.rs"]
mod fold;

#[path = "timeline_bar_tests.rs"]
mod bar;

/// 界面建的索引里和日志有关的全部：每一条、每个回合的用量、整个会话的用量、还没收口的一段。
fn indexed(v: &View) -> String {
    let mut out = String::new();
    for it in &v.items {
        out += &format!("{} {} {} {}\n", it.line, it.n, it.kind as u8, it.flags);
    }
    for s in &v.stats {
        let model = if s.tokens > 0 { &v.models[s.model as usize] } else { "" };
        out += &format!("{} {} {} {} {} {} {model}\n", s.ms, s.tokens, s.input, s.cache, s.rate, s.minute);
    }
    let jobs: Vec<_> = v.jobs.iter().map(|j| (j.no, j.line, j.item)).collect();
    out + &format!("{} {} {} {} {} {:?} {} {} {} {jobs:?}", v.usage.used, v.usage.input, v.usage.output, v.usage.cache, owed(v), v.seg, v.pending, v.acc.on, v.acc.input)
}

/// 照真的核心的日志建索引、画一帧，交回屏幕上的字、读了几次日志。
fn index(v: &mut View, log: &log::Log) -> (Vec<String>, usize) {
    let reads = core::cell::Cell::new(0);
    let mut kind = |i: u32| log.entries()[i as usize].kind;
    let mut part = |i: u32, off: u32, buf: &mut [u8], _: bool| {
        reads.set(reads.get() + 1);
        Some(log.read_part(i as usize, off as usize, buf))
    };
    let (mut size, mut mark) = (|i: u32| log.line_len(i as usize) as u32, |i: u32, part: u16| log.part(i as usize, part));
    let mut bits = |i: u32| (log.entries()[i as usize].flags, log.entries()[i as usize].n);
    let (mut live, mut said) = (|_: u32, _: &mut [u8]| 0, |_: u32, _: &mut [u8]| 0);
    let (mut call, mut run) = (|_: u16, _: &mut dyn FnMut(&str, &[u8])| {}, |_: &mut Vec<u8>, _: &mut String| false);
    let (mut job, mut job_out, mut late) = (|i: u32| Some(i), |_: u32, _: &mut Vec<u8>| None, |_: usize, _: bool| None);
    let rows = painted(v, &mut Src { len: log.len() as u32, rev: log.rev(), kept: log.kept(v.rev), busy: false, kind: &mut kind, size: &mut size, mark: &mut mark, bits: &mut bits, part: &mut part, held: (u32::MAX, Vec::new()), live: &mut live, said: &mut said, thought: 0, call: &mut call, run: &mut run, bang: None, job: &mut job, job_out: &mut job_out, owes: false, late: &mut late }, &Geo::flush(60, 30 + 5), 30);
    // 没有回答的回合没有型号，结束那一行写着哪个都行。
    let rows = rows.into_iter().map(|r| if r.contains('▣') && !r.contains("(C") { r.split(" · ").filter(|p| p.contains('▣') || p.starts_with(|c: char| c.is_ascii_digit())).collect() } else { r });
    (rows.collect(), reads.get())
}

/// 随便什么日志，中间随便撤几次：接着建的索引、画出来的，和从头来的一样。
#[test]
fn an_index_kept_through_taking_lines_back_is_the_one_built_anew() {
    let mut rnd = log::tests::dice(7);
    let path = test_dir("tl-kept").join("log.jsonl");
    let mut kept = 0;
    for round in 0..25 {
        let _ = std::fs::remove_file(&path);
        let mut log = log::Log::open(&path, &mut Enc::meter(false)).unwrap();
        let mut v = View::new(SessionId(0));
        for step in 0..30 {
            // 前面的行里可能带着 `withdraw`，行号不对的也有。
            let most = rnd(6000);
            for line in log::tests::any_log(&mut rnd, most).split(|&b| b == b'\n').filter(|l| core::str::from_utf8(l).is_ok_and(|l| crate::base::json::valid(l))) {
                let line = String::from_utf8_lossy(line).replace("供应商/模型", ["甲", "供应商/乙", "丙😀"][rnd(3)]);
                log.put_raw(line.as_bytes(), &mut Enc::meter(false)).unwrap();
            }
            for _ in 0..rnd(3) {
                if log.len() > 0 {
                    log.withdraw(log.len() - 1 - rnd(log.len().min(1 + step * 4)), &mut log::Pen::default(), &mut Enc::meter(false)).unwrap();
                }
            }
            if rnd(9) == 0 {
                // 外面添了一行：核心整份重建。
                disk::wait();
                std::io::Write::write_all(&mut std::fs::OpenOptions::new().append(true).open(&path).unwrap(), b"\n").unwrap();
                assert!(log.sync(&mut Enc::meter(false)).unwrap());
            }
            if rnd(3) > 0 {
                let had = v.items.len();
                let (rows, _) = index(&mut v, &log);
                kept += had.min(v.items.len());
                let mut anew = View::new(SessionId(0));
                assert_eq!(rows, index(&mut anew, &log).0, "{round} {step}");
                assert_eq!(indexed(&v), indexed(&anew), "{round} {step}");
            }
        }
    }
    assert!(kept > 500);
}

/// 撤回一轮，前面几百轮不重读，屏幕上本来就有的也不重读。读的只有留着的最后一条回答的尾巴（占了多少上下文照它）、刚写的那条撤回记录，
/// 和往下挪以后新露出来的那一轮（两行，一行读两次）。
#[test]
fn taking_a_turn_back_reads_nothing_of_the_turns_before_it() {
    let path = test_dir("tl-undo").join("log.jsonl");
    let mut log = log::Log::open(&path, &mut Enc::meter(false)).unwrap();
    for n in 0..500 {
        for line in [format!(r#"{{"k":"user","text":"第 {n} 句😀","at":1}}"#), format!(r#"{{"k":"assistant","text":"答","usage":{{"input":{n},"output":1}},"model":"甲","at":2}}"#), r#"{"k":"end","reason":"completed","at":3}"#.into()] {
            log.put_raw(line.as_bytes(), &mut Enc::meter(false)).unwrap();
        }
    }
    let mut v = View::new(SessionId(0));
    assert!(index(&mut v, &log).1 >= 1500);
    let total = v.usage.input;
    for n in [499, 498] {
        log.withdraw(n * 3, &mut log::Pen::default(), &mut Enc::meter(false)).unwrap();
        assert_eq!(index(&mut v, &log).1, 6);
        // 撤掉的照样算在会话的账里。
        assert_eq!((v.stats.len(), v.usage.input, v.usage.used), (n, total, n as u64));
    }
    // 压完说的一句没有答就停了，后面的撤掉：占用照压缩那一行；压缩也撤了，照最后一条回答。
    let n = log.len();
    // 写摘要用掉的（71 + 7）算进合计，不当成占用。
    for line in [r#"{"k":"compact","upto":9,"list":1,"summary":"","usage":{"input":71,"output":7,"cache_read":5,"cost":420000000000},"before":900,"after":777,"at":4}"#, r#"{"k":"user","text":"压完说的😀","at":5}"#, r#"{"k":"end","reason":"cancelled","at":5}"#, r#"{"k":"user","text":"再说","at":6}"#, r#"{"k":"assistant","text":"答","usage":{"input":800,"output":1},"at":6}"#] {
        log.put_raw(line.as_bytes(), &mut Enc::meter(false)).unwrap();
    }
    index(&mut v, &log);
    let spent = |v: &View| (v.usage.input - total, v.usage.output - 500, v.usage.cache);
    assert_eq!((v.usage.used, spent(&v), owed(&v)), (801, (871, 8, 5), "$0.42".into()));
    for (from, used) in [(n + 3, 777), (n + 1, 777), (n, 498)] {
        log.withdraw(from, &mut log::Pen::default(), &mut Enc::meter(false)).unwrap();
        index(&mut v, &log);
        assert_eq!((v.usage.used, spent(&v), owed(&v)), (used, (871, 8, 5), "$0.42".into()));
    }
}

/// 合好的最早几轮、图写成的文字记在一轮的中间，后来又插了一句话：结束行算的还是整个回合。撤到一轮中间的，从接着说的那一句算起。
#[test]
fn a_merge_written_in_the_middle_of_a_turn_does_not_split_its_bill() {
    let path = test_dir("tl-early").join("log.jsonl");
    let mut log = log::Log::open(&path, &mut Enc::meter(false)).unwrap();
    let answer = |n: u64, at: u64| format!(r#"{{"k":"assistant","text":"答😀","usage":{{"input":{n},"output":1}},"model":"甲","at":{at}}}"#);
    let user = |at: u64| format!(r#"{{"k":"user","text":"说😀","at":{at}}}"#);
    let mut put = |rows: &[String]| rows.iter().for_each(|l| log.put_raw(l.as_bytes(), &mut Enc::meter(false)).unwrap());
    put(&[user(1000), r#"{"k":"described","blob":"ab","name":"图片 1","model":"乙","text":"猫😀","usage":{"input":200,"output":20,"cache_read":0,"cache_write":0},"at":1500}"#.into()]);
    put(&[answer(1000, 2000), r#"{"k":"early","upto":3,"summary":"合的😀","usage":{"input":70,"output":7,"cache_read":0,"cache_write":0},"at":3000}"#.into()]);
    put(&[user(60_000), answer(2000, 61_000), r#"{"k":"end","reason":"completed","at":61000}"#.into()]);
    put(&[user(70_000), answer(3000, 71_000), user(72_000), answer(3000, 73_000)]);
    let mut v = View::new(SessionId(0));
    index(&mut v, &log);
    let last = |v: &View| { let s = v.stats.last().unwrap(); (s.ms, s.tokens) };
    assert_eq!((last(&v), v.usage.input, v.usage.used), ((60_000, 3002), 9270, 3001));
    log.withdraw(9, &mut log::Pen::default(), &mut Enc::meter(false)).unwrap();
    for l in [user(80_000), answer(4000, 81_000), r#"{"k":"end","reason":"completed","at":81000}"#.into()] {
        log.put_raw(l.as_bytes(), &mut Enc::meter(false)).unwrap();
    }
    index(&mut v, &log);
    assert_eq!(last(&v), (1000, 4001));
}

#[path = "timeline_cut_tests.rs"]
mod cut;

#[path = "timeline_stay_tests.rs"]
mod stay;

#[path = "timeline_kept_tests.rs"]
mod kept;

#[path = "timeline_unfold_tests.rs"]
mod unfold;

/// 前台命令的输出接在命令下面，结束以后留着（照日志里的结果），重开、展开、换宽窄都一样：命令长的，输出少画几行；没有输出、行数是 0 的只有
/// 命令；出错的是红的，别的和命令一个颜色。
#[test]
fn the_output_of_a_command_stays_below_it_after_it_ends() {
    let _shown = opt::previews();
    let _back = opt::Back;
    opt::OUTPUT_ROWS.set(10);
    let ask = |lines: usize| {
        let cmd: String = (1..=lines).map(|i| format!("echo 第{i}行😀\n")).collect();
        let args = esc(&format!(r#"{{"description":"跑一下，结尾是中文","command":"{}"}}"#, esc(cmd.trim_end())));
        format!(r#"{{"k":"assistant","calls":[{{"id":"c1","name":"shell","args":"{args}"}}],"usage":{{"input":1,"output":1}},"model":"m","first":1,"ms":2,"at":4000}}"#)
    };
    let done = |ok: bool, out: &str| format!(r#"{{"k":"tool","id":"c1","name":"shell","ok":{ok},"output":"{}","at":5000}}"#, esc(out));
    let said = |r: core::ops::RangeInclusive<usize>, bar: &str| -> String { r.map(|i| format!("{bar}输出{i}，结尾是表情😀\n")).collect() };
    for w in [100, 60, 24] {
        // 命令几行、画出来的输出几行。
        for (lines, rows) in [(1, 10), (5, 10), (6, 9), (9, 6), (10, 5), (12, 5)] {
            let mut log = Log(vec![USER.to_string(), ask(lines)], true, 0);
            let mut v = View::new(SessionId(0));
            RUN.set(String::new());
            let shown = |v: &mut View, log: &Log| screen(v, log, w, 40).iter().map(|r| r.trim_start()).collect::<Vec<_>>().join("\n").trim_end().to_string();
            let bare = shown(&mut v, &log);
            tool_up(&mut v, "1/c1", ToolStatus::InProgress, Some("跑一下"), None, None);
            // 一行一行来，高度只涨不落。
            let mut high = 0;
            for i in 1..=12 {
                tool_up(&mut v, "1/c1", ToolStatus::InProgress, None, None, Some(&said(i..=i, "")));
                let text = shown(&mut v, &log);
                let n = text.lines().count();
                assert!(n >= high && text.starts_with(&bare), "{text}");
                high = n;
            }
            let running = shown(&mut v, &log);
            if w > 24 {
                assert_eq!(running, format!("{bare}\n│\n{}", said(13 - rows..=12, "│ ").trim_end()), "{lines}");
            }
            let at = v.cache.iter().position(|l| l.item == 1).unwrap();
            let tone = |v: &View, at: usize, s: &str| v.cache[at].rows.iter().find(|l| l.text.contains(s)).unwrap().spans.last().unwrap().1;
            assert!(tone(&v, at, "输出12") == theme::DIM && tone(&v, at, "echo 第1") == theme::DIM);
            // 结束了：转圈的没了，别的一个字都不变；再画不再读日志。
            log.0.push(done(true, &said(1..=12, "")));
            tool_up(&mut v, "1/c1", ToolStatus::Completed, None, None, None);
            assert_eq!(shown(&mut v, &log), running.replace("⠋ ", ""), "{lines}");
            let (_, t) = tally(|| (0..3).for_each(|_| { v.touch_seg(); shown(&mut v, &log); }));
            assert_eq!(t, []);
            assert_eq!(shown(&mut View::new(SessionId(0)), &log), shown(&mut v, &log));
            // 出错的整个是红的，退出码那一行也在。
            log.0[2] = done(false, &(said(1..=3, "") + "Exit status 2\n"));
            let mut v = View::new(SessionId(0));
            let text = shown(&mut v, &log);
            assert!(text.ends_with("│ Exit status 2") && text.contains("│ 输出1"), "{text}");
            let at = v.cache.iter().position(|l| l.item == 1).unwrap();
            assert!(tone(&v, at, "输出3") == theme::ERROR && tone(&v, at, "echo 第1") == theme::ERROR);
            // 什么都没有输出的；你打断的，日志里没有它的输出。
            for (out, how) in [("", ""), ("\n\n", ""), ("No output\n", ""), ("The user interrupted the turn.\n", ",\"cancelled\":true")] {
                log.0[2] = done(how.is_empty(), out).replace(",\"at\"", &format!("{how},\"at\""));
                assert_eq!(shown(&mut View::new(SessionId(0)), &log), bare.replace("⠋ ", ""), "{out}");
            }
        }
    }
    // 很长的输出只读末尾的一块，一行很长的截到一行宽。
    let out: String = (1..=5000).map(|i| format!("第{i}行{}\n", "长😀".repeat(i % 60))).collect();
    let log = Log(vec![USER.to_string(), ask(1), done(true, &out)], true, 0);
    let (text, t) = tally(|| shown(&mut View::new(SessionId(0)), &log));
    assert!(text.lines().last().unwrap().starts_with("  │ 第5000行") && text.lines().count() == 8 + 10, "{text}");
    assert!(t.iter().find(|l| l.0 == 2).unwrap().2 < 3 * CHUNK, "{t:?}");
    // 一行就有几千字节：末尾那一块从一行的中间开始，那半截不画。
    let out: String = (1..=3).map(|i| format!("第{i}行{}\n", "长".repeat(1000))).collect();
    let text = shown(&mut View::new(SessionId(0)), &Log(vec![USER.to_string(), ask(1), done(true, &out)], true, 0));
    assert!(text.lines().last().unwrap().starts_with("  │ 第3行长"), "{text}");
    assert_eq!(text.lines().filter(|l| l.contains("长长")).count(), 1, "{text}");
    // 是 0 的不读、不画。
    opt::OUTPUT_ROWS.set(0);
    let (text, t) = tally(|| shown(&mut View::new(SessionId(0)), &log));
    assert!(text.ends_with("  │ echo 第1行😀") && t.iter().all(|l| l.0 != 2), "{text} {t:?}");
}

/// AI 往工具目录里添了、从里面去掉了一件：正文里单独一行，把步骤切成两段，收起步骤以后照样看得到；点开看文件在哪，再点收起。这一轮的用时、用量
/// 连着算；撤回以后这一行还在，文件也还在。
#[test]
fn tools_added_and_removed_have_their_own_rows() {
    let row = |key: &str, name: &str| format!(r#"{{"k":"note","said":{{"key":"tools/{key}","fields":{{"name":"{name}","path":"/w/项目/.mi-agent/tools/{name}"}}}},"at":5200}}"#);
    let mut log = whole();
    let plain = shown(&mut View::new(SessionId(0)), &log);
    log.0.splice(4..4, [row("removed", "旧的"), row("added", "count-lines😀"), ASK.replace("列目录", "再列一遍"), TOOL1.into(), TOOL2.replace("false", "true")]);
    // 夹在这两行后面插进来的一句，还是这一轮的。
    let mut more = Log(log.0.clone(), log.1, log.2);
    more.0.insert(6, USER.replace("1000", "5300"));
    let mut v = View::new(SessionId(0));
    let text = shown(&mut v, &log);
    let want = "  列目录 · 1 tool · 1 thought · 1 err · 3s\n\n  ● 工具 旧的 已移除\n\n  ● 新增了工具 count-lines😀\n\n  再列一遍 · 1 tool · 1 thought · 3s\n\n  好了。\n\n  ▣ ";
    assert!(text.contains(want), "{text}");
    // 一轮多久、用了多少照旧从头算到尾。
    let ms = |v: &View| v.stats.last().map(|s| (s.ms, s.input)).unwrap();
    assert_eq!(ms(&v), (5500, 3300), "{plain}\n{text}");
    let mut steered = View::new(SessionId(0));
    shown(&mut steered, &more);
    assert_eq!((ms(&steered), steered.stats.len()), ((5500, 3300), 1));
    let click = |v: &mut View, what: &str| {
        let y = screen(v, &log, 60, 40).iter().position(|r| r.contains(what)).unwrap();
        log.with(|s| v.click_src(s, y as u16, 4));
        screen(v, &log, 60, 40).join("\n")
    };
    let open = click(&mut v, "● 新增了工具");
    assert!(open.contains("  ● 新增了工具 count-lines😀\n\n    /w/项目/.mi-agent/tools/count-lines😀\n\n"), "{open}");
    assert_eq!(click(&mut v, "● 新增了工具").trim_end(), text);
    // 窄的时候截短；读不到这一行的不崩。
    for w in [8, 14, 20] {
        screen(&mut View::new(SessionId(0)), &log, w, 40);
    }
    log.0.iter_mut().filter(|l| !l.starts_with(r#"{"k":"note"#)).for_each(|l| *l = l.replacen(r#"{"k":""#, r#"{"k":"没有了-"#, 1));
    log.0.push(r#"{"k":"withdraw","skip":[[0,11]]}"#.into());
    log.2 += 1;
    let text = shown(&mut v, &log);
    assert!(text.contains("新增了工具 count-lines😀") && !text.contains("好了"), "{text}");
    assert_eq!(text, shown(&mut View::new(SessionId(0)), &log));
}
