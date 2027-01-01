//! 后台命令和子代理：整份列表、变化的通知、输出、停下。子代理派的也在它这一份里，编号接在上一级后面（`j2.1`），还开着的才有。属于 head 层。

use super::*;
use crate::core::{Doing, Mate};
use words::phone::{Ended, bare, ended, running, say};

/// 结束了的，每一层至多列最近这么多个。
const RECENT: usize = 50;
/// 主会话里结束了的几项写好的留着，一共至多这么多字节（[`Kept`]）。
const KEPT: usize = 16 << 10;
/// 输出一次给多少字节：没有说的，和最多的。
const OUTPUT: u64 = 16 << 10;
const MOST: u64 = 64 << 10;

/// 一个会话派过的一项。
struct Job {
    n: u32,
    /// 启动它的那一行，它最后一次回报的那一行（没有的是 0，后台命令的见 `JobAt::report`）。
    line: usize,
    report: usize,
    agent: bool,
    /// 在跑的后台命令是什么时候起的。
    since: Option<u64>,
}

/// 主会话里结束了的几项写好的样子：它们不会再变，在跑的每变一次却要列一遍。
#[derive(Default)]
pub struct Kept {
    /// 日志的 [`Log::rev`]：撤回过、重建过的都重写。
    rev: u32,
    /// 回报在日志的第几行，写好的那一项（不带开头的括号）。
    all: Vec<(usize, Box<[u8]>)>,
}

/// 哪几个子代理可以和它说话：这一次打开以后派的、叫起来的，没有停下、打得开。
#[derive(Default)]
pub struct Talk {
    /// 主会话什么时候打开的；这一次新建的是 0。
    pub since: u64,
    /// 说着话停下的、打不开的，会话的编号。
    pub mute: Vec<String>,
}

impl Talk {
    /// 会话 `session` 是日志里 `from` 那时候派的；`stopped` 是停下了。
    #[cold]
    fn able(&self, session: &str, from: u64, stopped: bool) -> bool {
        from >= self.since && !stopped && !self.mute.iter().any(#[cold] |m| m == session)
    }
}

/// 会话 `sid` 自己派过的，照编号的先后。一个子代理叫起来过几次的，照最后一次。
#[lean]
fn level(core: &Core, sid: SessionId) -> Vec<Job> {
    let mut all: Vec<Job> = core.jobs(sid).iter().map(#[cold] |j| Job { n: j.n, line: j.line as usize, report: j.report, agent: false, since: j.since }).collect();
    for (i, e) in core.log(sid).entries().iter().enumerate().skip(core.log(sid).own()) {
        if let Some(n) = e.agent() {
            // 命令的那些照编号排着。
            let at = all.partition_point(#[cold] |j| j.n < n);
            // 叫起来一次写一行。
            if all.get(at).is_none_or(#[cold] |j| j.n != n) {
                all.insert(at, Job { n, line: i, report: 0, agent: true, since: None });
            }
            (all[at].line, all[at].report) = (i, 0);
        } else if e.kind == log::USER && e.flags & log::AGENT == log::AGENT {
            let n = (e.n >> log::JOB_AT) as u32;
            all.iter_mut().filter(#[cold] |j| j.agent && j.n == n).for_each(#[cold] |j| j.report = i);
        }
    }
    all
}

/// 会话 `sid` 派的 `j` 的回报，一个 JSON 对象；没有回报过的是空的。`full` 是连正文也要。
#[lean]
fn report(core: &Core, sid: SessionId, j: &Job, full: bool) -> String {
    // 还没有写进日志的在后面。
    let late = (0..).map_while(#[cold] |k| core.late(sid, k, full)).filter(#[cold] |x| x.0 == j.n).last();
    match late {
        Some((_, raw)) if j.agent => String::from_utf8(raw).unwrap_or_default(),
        _ if j.report > 0 && !full && j.report < core.log(sid).len() => core.job_ending(sid, j.report),
        _ if j.report > 0 => core.job_report(sid, j.report),
        _ => String::new(),
    }
}

/// 派出子代理的那一行（日志第 `line` 行）里写的 `key`。
#[lean]
fn launched(log: &Log, line: usize, key: &str) -> String {
    let (raw, mut out) = (cell(log, line, "said"), String::new());
    crate::base::json::get(core::str::from_utf8(&raw).unwrap_or_default(), &["fields", key]).map(#[cold] |v| v.unescape_into(&mut out));
    out
}

/// 一格，值照原文写。
#[lean]
fn raw(out: &mut Vec<u8>, key: &str, val: &str) {
    out.extend_from_slice(fmt::fill(",\"%\":%", &[S(key), S(val)]).as_bytes());
}

/// 一格数，没有的是 `null`。
#[lean]
fn maybe(out: &mut Vec<u8>, key: &str, val: Option<u64>) {
    match val {
        Some(n) => kn(out, key, n),
        None => raw(out, key, "null"),
    }
}

/// 结束了的：`state`、`reason`。
#[lean]
fn over(e: &Ended) -> (&'static str, &str) {
    let state = if e.how() == 0 { "done" } else if e.how() == 1 { "failed" } else { "stopped" };
    let reason = match &*e.reason {
        // 上次退出时停下的。
        "" => "aborted",
        // 退出码问不到的，后面另有几个字。
        r => r.split(',').next().unwrap_or(r),
    };
    (state, reason)
}

/// 日志第 `line` 行是什么时候写的：它自己没有写，照前一行。
#[cold]
fn began(log: &Log, line: usize) -> u64 {
    (0..line).rfind(#[cold] |&k| log.entries()[k].kind != log::OTHER).map_or(0, #[cold] |k| when(log, k))
}

/// 会话 `sid` 派的 `j`；在跑的子代理是 `mate`。`up` 是派它的那个子代理的编号，后面带着点；主会话的是空的。
#[lean]
fn item(core: &Core, sid: SessionId, j: &Job, mate: Option<&Mate>, up: &str, talk: &Talk, out: &mut Vec<u8>) {
    let log = core.log(sid);
    let live = mate.is_some() || j.since.is_some();
    let e = Ended::of(&if live { String::new() } else { report(core, sid, j, false) });
    let e = Ended { agent: j.agent, ..e };
    let took = match j.since {
        Some(at) => Some(fmt::mono_ms().saturating_sub(at)),
        None if live => mate.and_then(#[cold] |m| m.ms),
        None => Some(e.ms).filter(#[cold] |&ms| ms != u64::MAX),
    };
    let from = match took.filter(#[cold] |_| live) {
        Some(ms) => fmt::now_ms() - ms,
        None => began(log, j.line),
    };
    let took = took.or(live.then(#[cold] || fmt::now_ms().saturating_sub(from)));
    let [title, command] = if j.agent { [launched(log, j.line, "title"), String::new()] } else { core.job_call(sid, j.line as u32) };
    let label = if live { running(took.unwrap_or(0)) } else { ended(&e) };
    rpc::item(out);
    kv(out, "job", below(up, j.n).trim_end_matches('.'));
    kv(out, apart!("cold", "kind"), if j.agent { "agent" } else { "command" });
    kv(out, "title", if e.title.is_empty() { &title } else { &e.title });
    if command.is_empty() { raw(out, "command", "null") } else { kv(out, "command", &command) }
    if live {
        kv(out, "state", "running");
        raw(out, "reason", "null");
    } else {
        let (state, reason) = over(&e);
        kv(out, "state", state);
        kv(out, "reason", reason);
    }
    let some = #[cold] |n: u64| Some(n).filter(#[cold] |&n| n != u64::MAX);
    maybe(out, apart!("cold", "exitCode"), some(e.exit));
    maybe(out, "signal", some(e.signal));
    maybe(out, "startedAt", Some(from).filter(#[cold] |&t| t > 0));
    maybe(out, "endedAt", took.filter(#[cold] |_| !live && from > 0).map(#[cold] |ms| from + ms));
    maybe(out, "tookMs", took);
    kv(out, "label", &label);
    if up.is_empty() { raw(out, "parent", "null") } else { kv(out, "parent", &up[..up.len() - 1]) }
    if j.agent {
        let session = launched(log, j.line, "session");
        kv(out, "session", &session);
        raw(out, apart!("cold", "fork"), if fmt::find(&cell(log, j.line, "said"), b"\"fork\":true").is_some() { "true" } else { "false" });
        // 在跑的一定是这一次叫起来的。
        let able = match mate {
            Some(m) => talk.able(&session, u64::MAX, m.doing == Doing::Stopped),
            None => talk.able(&session, from, e.reason == "stopped"),
        };
        raw(out, apart!("cold", "talkable"), if able { "true" } else { "false" });
        match mate {
            None => kv(out, "status", if e.how() == 0 { tx::DONE.get() } else { bare(&label) }),
            Some(m) => {
                kv(out, "status", &words::phone::doing(core, m));
                activity(m, out);
            }
        }
    }
    out.push(b'}');
}

/// 在跑的子代理 `m` 正在做什么。
#[lean]
fn activity(m: &Mate, out: &mut Vec<u8>) {
    out.extend_from_slice(b",\"activity\":{");
    out.extend_from_slice(if m.busy { b"\"working\":true,\"tools\":[" } else { b"\"working\":false,\"tools\":[" });
    if !m.tool.is_empty() {
        out.extend_from_slice(fmt::fill("\"@\"", &[S(m.tool)]).as_bytes());
    }
    out.push(b']');
    let doing = match m.doing {
        Doing::Thinking => apart!("cold", "thinking"),
        Doing::Replying => apart!("cold", "replying"),
        Doing::Calling => "tool",
        _ => "",
    };
    if doing.is_empty() { raw(out, "doing", "null") } else { kv(out, "doing", doing) }
    if m.tool.is_empty() {
        raw(out, "tool", "null");
    } else {
        raw(out, "tool", &fmt::fill("{\"name\":\"@\"", &[S(m.tool)]));
        if m.said.is_empty() { raw(out, "subject", "null") } else { kv(out, "subject", m.said) }
        out.push(b'}');
    }
    kn(out, "tokens", m.tokens);
    out.push(b'}');
}

/// 会话 `sid` 派的，和它们派的。交回没有列的有几个。
#[lean]
fn branch(core: &Core, sid: SessionId, up: &str, (kept, talk): (&mut Kept, &Talk), out: &mut Vec<u8>) -> usize {
    let (all, (_, mates)) = (level(core, sid), core.at_work(sid));
    let mate = #[cold] |j: &Job| mates.iter().find(#[cold] |m| j.agent && m.0 == j.n).map(#[cold] |m| &m.1);
    let old = all.iter().filter(#[cold] |j| j.since.is_none() && mate(j).is_none()).count().saturating_sub(RECENT);
    let (mut skip, mut omitted) = (old, old);
    let (log, mut size) = (core.log(sid), 0);
    if up.is_empty() && kept.rev != log.rev() {
        *kept = Kept { rev: log.rev(), all: Vec::new() };
    }
    let mut was = if up.is_empty() { core::mem::take(&mut kept.all) } else { Vec::new() };
    for j in &all {
        let m = mate(j);
        if j.since.is_none() && m.is_none() && skip > 0 {
            skip -= 1;
            continue;
        }
        let over = j.since.is_none() && m.is_none();
        if over && let Some(i) = was.iter().position(#[cold] |x| x.0 == j.report) {
            let x = was.swap_remove(i);
            rpc::item(out);
            out.extend_from_slice(&x.1);
            // 后面的先结束、先留下了，这一回前面的又占了地方：超了的不留。
            if size + x.1.len() <= KEPT {
                size += x.1.len();
                kept.all.push(x);
            }
            continue;
        }
        let from = out.len();
        item(core, sid, j, m, up, talk, out);
        if let Some(m) = m {
            omitted += branch(core, m.sid, &below(up, j.n), (&mut *kept, talk), out);
        } else if over && up.is_empty() && (1..log.len()).contains(&j.report) && size + out.len() - from <= KEPT {
            // 开头的括号和前面的逗号由 [`rpc::item`] 写。
            let x = &out[from + 1 + (out[from] == b',') as usize..];
            size += x.len();
            kept.all.push((j.report, x.into()));
        }
    }
    debug_assert!(kept.all.iter().map(#[cold] |x| x.1.len()).sum::<usize>() <= KEPT);
    omitted
}

/// 编号 `up`（后面带着点，主会话的是空的）下面第 `n` 个的编号，后面带着点。
#[lean]
fn below(up: &str, n: u32) -> String {
    fmt::fill(apart!("cold", "%%%."), &[S(up), S(if up.is_empty() { "j" } else { "" }), N(n as u64)])
}

/// 整份列表，接在前面几格后面。
#[lean]
pub fn list(core: &Core, sid: SessionId, more: &mut Extra, out: &mut Vec<u8>) {
    let (jobs, mates) = core.at_work(sid);
    out.extend_from_slice(fmt::fill(",\"running\":{\"commands\":%,\"agents\":%},\"jobs\":[", &[N(jobs.len() as u64), N(mates.len() as u64)]).as_bytes());
    let omitted = branch(core, sid, "", (&mut more.kept, &more.talk), out);
    out.push(b']');
    kn(out, "omitted", omitted as u64);
}

/// 会话 `sid` 在跑的几项和它们正在做什么，编号后面带着点。每一次事件都要看一遍，不读日志。
#[lean]
pub fn signs(core: &Core, sid: SessionId, up: &str, all: &mut Vec<(String, String)>) {
    let (jobs, mates) = core.at_work(sid);
    all.extend(jobs.iter().map(#[cold] |&n| (below(up, n), String::new())));
    for (n, m) in &mates {
        let id = below(up, *n);
        all.push((id.clone(), words::phone::doing(core, m)));
        signs(core, m.sid, &id, all);
    }
}

/// 会话 `sid` 自己派的 `id`（后面带着点）是正在跑的这一步以前就派了的（包括同一次一起叫的、已经报完的那一步）：派它的那一行后面还有结果、模型的话。
#[cold]
pub fn again(core: &Core, sid: SessionId, id: &str) -> bool {
    let n = id.trim_matches(['j', '.']).parse().ok();
    let mut rows = core.log(sid).entries()[core.log(sid).own()..].iter();
    rows.any(#[cold] |e| n.is_some() && e.agent() == n) && rows.any(#[cold] |e| matches!(e.kind, log::ASSISTANT | log::TOOL))
}

/// 编号是 `id` 的是哪个会话派的第几个，还在不在跑。
#[lean]
fn find(core: &Core, mut sid: SessionId, id: &str) -> Option<(SessionId, u32, bool)> {
    let mut rest = id.strip_prefix('j')?.split('.');
    loop {
        let n = u32::try_from(fmt::parse_u64(rest.next()?)?).ok()?;
        let (jobs, mates) = core.at_work(sid);
        let mate = mates.iter().find(#[cold] |m| m.0 == n);
        match rest.clone().next() {
            Some(_) => sid = mate?.1.sid,
            None => return Some((sid, n, mate.is_some() || jobs.contains(&n))),
        }
    }
}

/// 会话 `sid` 在跑的，有几个是日志第 `from` 行起派出去的。
#[lean]
pub fn since(core: &Core, sid: SessionId, from: usize) -> u64 {
    let (jobs, mates) = core.at_work(sid);
    let live = #[cold] |j: &Job| if j.agent { mates.iter().any(#[cold] |m| m.0 == j.n) } else { jobs.contains(&j.n) };
    level(core, sid).iter().filter(#[cold] |j| j.line >= from && live(j)).count() as u64
}

/// 编号是 `id` 的子代理。
pub struct Agent {
    /// 哪个会话派的第几个。
    pub up: SessionId,
    pub n: u32,
    pub session: String,
    pub title: String,
    /// 在跑的，它的会话。
    pub live: Option<SessionId>,
    pub able: bool,
}

/// 编号是 `id` 的子代理；没有它、不是子代理的交回代号。
#[lean]
pub fn agent(core: &Core, sid: SessionId, id: &str, talk: &Talk) -> Result<Agent, &'static str> {
    let (up, n, _) = find(core, sid, id).ok_or("unknown_job")?;
    let all = level(core, up);
    let j = all.iter().find(#[cold] |j| j.n == n).ok_or("unknown_job")?;
    if !j.agent {
        return Err("not_agent");
    }
    let (log, mates) = (core.log(up), core.at_work(up).1);
    let live = mates.iter().find(#[cold] |m| m.0 == n).map(#[cold] |m| &m.1);
    let [session, title] = ["session", "title"].map(#[cold] |key| launched(log, j.line, key));
    let able = match live {
        Some(m) => talk.able(&session, u64::MAX, m.doing == Doing::Stopped),
        None => talk.able(&session, began(log, j.line), Ended::of(&report(core, up, j, false)).reason == "stopped"),
    };
    Ok(Agent { up, n, session, title, live: live.map(#[cold] |m| m.sid), able })
}

/// 停下编号是 `id` 的；早就结束了的、没有它的交回代号。
#[lean]
pub fn stop(core: &mut Core, lp: &mut Loop, sid: SessionId, id: &str, more: &mut Extra) -> Result<(), &'static str> {
    let (sid, n, live) = find(core, sid, id).ok_or("unknown_job")?;
    if !live {
        return Err(if level(core, sid).iter().any(#[cold] |j| j.n == n) { "job_ended" } else { "unknown_job" });
    }
    let mate = core.at_work(sid).1.iter().find(#[cold] |m| m.0 == n).map(#[cold] |m| m.1.sid);
    match mate {
        Some(mate) => more.halt(core, mate, lp),
        None => core.stop_jobs(sid, (n, n), Some(false), lp),
    }
    Ok(())
}

impl Extra {
    /// 停下子代理 `mate`，以后不能再和它说话。做完了、正和人说话的不另报告，日志里看不出来，所以记着。
    #[lean]
    pub fn halt(&mut self, core: &mut Core, mate: SessionId, lp: &mut Loop) {
        let id = core.id(mate).to_owned();
        core.halt_any(mate, lp);
        self.quiet(id);
    }

    /// 不能再和会话 `id` 说话。
    #[cold]
    pub fn quiet(&mut self, id: String) {
        self.talk.mute.push(id);
        self.kept = Kept::default();
    }
}

/// 停下编号是 `id` 的，停完了没有：`state`、`reason` 两格。和派它的那一轮一起撤回了的、派它的已经放开了的，没有回报可以看。
#[lean]
pub fn stopped(core: &Core, sid: SessionId, id: &str) -> Option<String> {
    let found = find(core, sid, id);
    if found.is_some_and(#[cold] |f| f.2) {
        return None;
    }
    let raw = found.and_then(#[cold] |(sid, n, _)| Some(report(core, sid, level(core, sid).iter().find(#[cold] |j| j.n == n)?, false)));
    let e = raw.filter(#[cold] |r| !r.is_empty()).map(#[cold] |r| Ended::of(&r));
    let (state, reason) = e.as_ref().map_or(("stopped", "undone"), over);
    Some(fmt::fill("\"state\":\"%\",\"reason\":\"%\"", &[S(state), S(reason)]))
}

/// 编号是 `id` 的输出，写成回答；没有这一个的交回假。
#[lean]
pub fn output(core: &Core, sid: SessionId, id: &str, most: Option<u64>, out: &mut Vec<u8>) -> bool {
    let most = most.unwrap_or(OUTPUT).min(MOST);
    let Some((sid, n, live)) = find(core, sid, id) else { return false };
    let all = level(core, sid);
    let Some(j) = all.iter().find(#[cold] |j| j.n == n) else { return false };
    out.extend_from_slice(b"{");
    kv(out, "job", id);
    kv(out, apart!("cold", "kind"), if j.agent { "agent" } else { "command" });
    raw(out, "running", if live { "true" } else { "false" });
    if !j.agent {
        let read = core.job_tail(sid, j.line as u32, most);
        let gone = read.is_none();
        let (size, bytes) = read.unwrap_or_default();
        // 两头没有收全的半个字不要。
        let start = if size > bytes.len() as u64 { bytes.iter().take(3).take_while(#[cold] |&&b| b & 0xC0 == 0x80).count() } else { 0 };
        let end = bytes.len() - if live { fmt::torn(&bytes) } else { 0 };
        let text = String::from_utf8_lossy(&bytes[start..end.max(start)]);
        kv(out, "text", &text);
        kn(out, "size", size);
        raw(out, "truncated", if size > bytes.len() as u64 { "true" } else { "false" });
        raw(out, "cleared", "false");
        match (if gone { tx::OUTPUT_GONE } else { tx::NO_OUTPUT }).get() {
            why if size == 0 => kv(out, apart!("cold", "note"), why),
            _ => raw(out, apart!("cold", "note"), "null"),
        }
    } else {
        let mates = core.at_work(sid).1;
        let mate = mates.iter().find(#[cold] |m| m.0 == n).map(#[cold] |m| &m.1);
        let (text, fresh) = mate.map_or_else(#[cold] || (told(&report(core, sid, j, true)), true), #[cold] |m| spoken(core, m.sid));
        let end = text.floor_char_boundary(most as usize);
        kv(out, "text", &text[..end]);
        raw(out, "truncated", if end < text.len() { "true" } else { "false" });
        raw(out, apart!("cold", "thisTurn"), if fresh { "true" } else { "false" });
        raw(out, "tools", &mate.filter(#[cold] |m| !m.tool.is_empty()).map_or("[]".into(), #[cold] |m| fmt::fill("[\"@\"]", &[S(m.tool)])));
        kv(out, "session", &launched(core.log(sid), j.line, "session"));
    }
    out.push(b'}');
    true
}

/// 子代理的报告 `raw` 的正文，去掉包着它的标签。
#[lean]
fn told(raw: &str) -> String {
    let said = text(Raw(raw), "text");
    let inside = said.split_once('\n').map_or("", #[cold] |s| s.1);
    inside.strip_suffix("\n</subagent-report>\n").unwrap_or(inside).into()
}

/// 会话 `sid` 里模型最近说的一段，是不是这一轮说的。
#[lean]
fn spoken(core: &Core, sid: SessionId) -> (String, bool) {
    let n = core.pending_len(sid, true) as usize;
    if n > 0 {
        let (mut buf, mut out) = (vec![0; n], String::new());
        let got = core.pending(sid, true, 0, &mut buf);
        crate::base::json::unescape(core::str::from_utf8(&buf[..got]).unwrap_or_default(), &mut out);
        return (out, true);
    }
    let log = core.log(sid);
    let last = log.turns().last().copied().unwrap_or(0);
    let mut said = (log.own()..log.len()).rev().filter(#[cold] |&i| log.entries()[i].kind == log::ASSISTANT).map(#[cold] |i| (replay::words(log, i, "text"), i >= last));
    said.find(#[cold] |s| !s.0.is_empty()).unwrap_or_default()
}

/// 停不了的、没有的怎么答。
#[lean]
pub fn refuse(id: &str, why: &str, out: &mut Vec<u8>) {
    let (code, data) = match why {
        "job_ended" => (rpc::INVALID, ""),
        _ => (rpc::PARAMS, "\"field\":\"job\","),
    };
    rpc::fault(id, code, say::NO_JOB.get(), &fmt::fill("{%\"reason\":\"%\"}", &[S(data), S(why)]), out);
}
