//! 手机应用自己画时间线，每一轮末尾那一行、回报的那一行、一步的时刻要和这里画出来的一样：照日志的那几行现算，用的是画它们的那几个函数。
//! 界面自己不用。属于 head 层。

use super::*;

/// 一轮的末尾那一行，和它的几个数；没有说完的只有一格，出了错的一格都没有。
#[derive(Default)]
pub struct Turn {
    pub parts: Vec<String>,
    /// 哪一刻开始，多少毫秒。
    pub at: u64,
    pub ms: u64,
    pub model: String,
    pub input: u64,
    pub output: u64,
    pub cache: u64,
    pub rate: u16,
    /// 出了什么错，日志里的原文。
    pub error: String,
}

/// 照会话 `sid` 日志的第 `from` 行到第 `to` 行（不含）看，这几行是一轮。
#[lean]
pub fn turn(core: &Core, sid: SessionId, from: usize, to: usize) -> Turn {
    let (log, mut out, mut v) = (core.log(sid), Turn::default(), View::new(sid));
    (v.rev, v.seen, v.billed) = (log.rev(), from as u32, from as u32);
    with(&mut v, core, &mut #[cold] |v, src| {
        (src.len, src.owes) = (to as u32, false);
        v.index(src);
        let mut buf = core::mem::take(&mut v.buf);
        let Some(end) = (from as u32..src.len).rfind(|&l| (src.kind)(l) == log::END) else {
            // 没有结束的那一行：程序没了，算到它最后写下的那一刻。
            (out.at, out.model) = (v.acc.at, v.models.last().cloned().unwrap_or_default());
            out.ms = at_of_line(src, src.len - 1, &mut buf).saturating_sub(out.at);
            (out.input, out.output, out.cache) = (v.acc.input, v.acc.output, v.acc.cache);
            return out.parts.push(tx::INTERRUPTED.get().into());
        };
        let Some(st) = v.stats.last() else { return };
        (out.ms, out.rate) = (st.ms as u64, st.rate);
        (out.input, out.output, out.cache) = (st.input as u64, (st.tokens - st.input) as u64, st.cache as u64);
        out.model = v.models.get(st.model as usize).cloned().unwrap_or_default();
        out.at = at_of_line(src, end, &mut buf).saturating_sub(out.ms);
        let mut reason = String::new();
        field(src, end, &mut buf, "reason", &mut reason);
        field(src, end, &mut buf, "error", &mut out.error);
        if reason == "completed" {
            let mut cells: [String; 5] = Default::default();
            v.done_cells(st, &mut cells);
            out.parts = cells.into_iter().filter(#[cold] |c| !c.is_empty()).collect();
        } else if reason != "error" && out.error.is_empty() {
            out.parts.push(tx::INTERRUPTED.get().into());
        }
    });
    out
}

/// 不是人说的一行：是什么（`command`、`agent`、`message`、`session`、`idle`、`timer`），编号，标题，正文里画的那一行，哪个会话发来的。
#[derive(Default)]
pub struct Cause {
    pub kind: &'static str,
    pub job: String,
    pub title: String,
    pub line: String,
    pub session: String,
}

/// 原话太长的，那一行写到大约这么多列。
const WIDE: usize = 1000;

/// 日志第 `l` 行（不是人说的）写成什么。
#[lean]
pub fn cause(core: &Core, sid: SessionId, l: usize) -> Cause {
    let (log, l, mut out, mut v) = (core.log(sid), l as u32, Cause::default(), View::new(sid));
    v.rev = log.rev();
    with(&mut v, core, &mut #[cold] |v, src| {
        let (bits, _) = (src.bits)(l);
        if bits & (log::WOKE | log::JOB) == log::WOKE | log::JOB {
            let e = ended(&whole(src, l, false));
            (out.kind, out.title, out.line) = (if e.agent { "agent" } else { "command" }, e.title, read_report(src, l).label);
            return field(src, l, &mut v.buf, "job", &mut out.job);
        }
        let (line, pace, _) = origin(src, l, WIDE, (false, true), core.sub(sid), &mut v.buf);
        let mut head = String::new();
        let said = gist(src, l, (bits & log::PEER != 0, pace), WIDE, &mut head, &mut v.buf);
        out.line = line;
        if bits & log::PEER == 0 {
            (out.kind, out.title) = ("timer", if bits & log::GONE == 0 { said } else { String::new() });
            return field(src, l, &mut v.buf, crate::base::split::apart!("cold", "woke"), &mut out.job);
        }
        let n = ((src.size)(l) as usize).min(CHUNK);
        let (mut tail, off) = (vec![0; n], (src.size)(l) - n as u32);
        let n = src.read(l, off, &mut tail);
        let from = sender(&tail[..n]);
        out.title = from.1;
        // 自己派的子代理发来的，头一行写着它的编号。
        match head.strip_prefix("<subagent-message job=\"").and_then(#[cold] |h| crate::base::opt::split(h, '"')) {
            Some((job, _)) => (out.kind, out.job) = ("message", job.into()),
            None => (out.kind, out.session) = (if head.starts_with("<session-idle ") { "idle" } else { "session" }, from.0),
        }
    });
    out
}

/// 日志第 `l` 行那条回答：什么时候开的口，什么时候想完，什么时候写完字（见 [`times`]）。
#[lean]
pub fn moments(core: &Core, sid: SessionId, l: usize) -> [u64; 3] {
    let (mut out, mut v) = ([0; 3], View::new(sid));
    v.rev = core.log(sid).rev();
    with(&mut v, core, &mut #[cold] |v, src| {
        let (open, thought, said, _) = times(src, l as u32, &mut v.buf);
        out = [open, thought, said];
    });
    out
}
