//! 手机应用和别的图形界面另外要的：一轮的明细，准备着的步骤，核心自己开的一轮，重试的进度，载入旧会话时的标记和时刻，和另外的那些会话方法。约定在
//! 手机应用的文档里，格子名、种类、代号照它。标准的更新仍旧由 [`super`] 写，另加的都放在 `_meta.litemiyu` 里。电脑上要客户端在握手时说了要才给，
//! 见 [`on`]。属于 head 层。

use super::*;
use std::sync::atomic::AtomicBool;
use crate::core::log::{self, Log};
use crate::core::peers;

mod agents;
mod jobs;
mod looping;
pub mod past;
pub mod session;
mod usage;
mod waits;

pub(in crate::head::acp) use agents::{flow, mail};
use past::when;
pub(in crate::head::acp) use looping::{commands, typed};
use replay::cell;
use usage::bill;

/// 客户端在 `initialize` 里要了这些没有。只用标准协议的没有要，收到的一个字节都不多。
static ASKED: AtomicBool = AtomicBool::new(false);

/// 这些要不要给。手机的程序就是给应用用的，一直给；测试里起的是哪一种，照环境变量。
#[inline(always)]
pub fn on() -> bool {
    app() || ASKED.load(Relaxed)
}

/// 是不是手机的那一份程序：没有终端，旁边也没有配置程序。
#[inline(always)]
pub fn app() -> bool {
    #[cfg(test)]
    return std::env::var_os("YUJIAN_TEST_PHONE").is_some();
    #[cfg(not(test))]
    cfg!(any(target_os = "android", phone))
}

/// 客户端说了要，或者没有说。要了的有自己的设置页，少了模型、密钥时只说少什么，不说去运行哪个程序。
#[lean]
pub fn ask(yes: bool) {
    ASKED.store(yes, Relaxed);
    words::SETTINGS.store(if on() { 3 } else { 1 }, Relaxed);
}

/// 握手时报的能力，接在 `history` 后面。`sets` 是改得了配置。
#[lean]
pub fn able(sets: bool, out: &mut Vec<u8>) {
    if !on() {
        return;
    }
    for (yes, said) in [
        (sets, ",\"settings\":1,\"ignored\":1,\"models\":3"),
        (true, ",\"cleared\":1,\"usage\":1,\"preparing\":1,\"woke\":1,\"retry\":1,\"replayMarks\":1,\"undo\":1,\"rename\":1,\"jobs\":2,\"presets\":"),
        (true, if sets { "3" } else { "2" }),
        (true, ",\"loop\":3,\"agents\":2,\"peers\":1,\"context\":1,\"window\":1,\"say\":1"),
        (sets, ",\"skills\":1,\"tools\":1"),
        (app(), ",\"linux\":1"),
    ] {
        out.extend_from_slice(if yes { said.as_bytes() } else { b"" });
    }
}

/// 每个会话另外记的。
#[derive(Default)]
pub struct Extra {
    /// 一轮正在进行，它从日志的第几行起；是核心自己开的，它的轮号，不是的是 0。
    on: bool,
    from: usize,
    woke: usize,
    /// 这一轮是为等着回答的那一句话开的。
    asked: bool,
    /// 有话写进了日志：可能是核心自己开了一轮。
    fresh: bool,
    /// 结束了的几轮，照先后，等着照日志写上轮号回答：停下的一轮和接着开的、当场失败的一轮在同一次里来。
    ends: Vec<(StopReason, Option<String>)>,
    /// 上一次看的时候日志有几行：这几轮的结束都在它后面。
    rows: usize,
    /// 报过要重试，还没有报后来怎么样。
    retry: bool,
    /// 正停下来压缩，报过了。
    folding: bool,
    /// 在跑的几次调用，从什么时候跑起。
    ran: Vec<(String, u64)>,
    /// 累计的输入、输出、缓存命中、缓存写入；看着断过几次缓存。
    sum: [u64; 4],
    breaks: u64,
    /// 报过的在跑的几项：编号、正在做什么，见 [`Server::news`]。
    jobs: Vec<(String, String)>,
    /// 结束了的几项写好的样子。
    kept: jobs::Kept,
    /// 报过的预设，见 [`Server::pinned`]。
    worn: String,
    owed: session::Owed,
    /// 报过的循环，见 [`Chat::looping`]。
    pub looped: looping::Told,
    /// 切进去看着的几个子代理，和哪几个可以和它说话。
    seen: Vec<agents::Seen>,
    pub talk: jobs::Talk,
    /// 正忙的时候说的，还没有写进对话的几句。
    waits: waits::Waits,
}

/// 刚写在 `out` 末尾的一条更新多带几格，`more` 是 `_meta.litemiyu` 里面的原文。
#[lean]
fn meta(out: &mut Vec<u8>, more: &str) {
    out.truncate(out.len() - wire::SHUT.len());
    out.extend_from_slice(fmt::fill(",\"_meta\":{\"litemiyu\":{%}}%", &[S(more), S(wire::SHUT)]).as_bytes());
}

/// 打开了会话 `sid` 的回答里，和历史（`more`，可以是空的）写在一格的预设。
#[lean]
pub fn wearing(core: &Core, sid: SessionId, more: &mut String) {
    if on() {
        let own = more.strip_suffix("}}").map_or_else(#[cold] || String::from(",\"_meta\":{\"litemiyu\":{"), #[cold] |m| [m, ","].concat());
        *more = fmt::fill("%\"preset\":%}}", &[S(&own), S(&session::worn(core, sid))]);
    }
}

/// 会话 `session` 的一条扩展通知，写到参数的头一格。
#[lean]
fn note(method: &str, session: &str, out: &mut Vec<u8>) {
    rpc::note(method, out);
    out.extend_from_slice(b"{");
    kv(out, "sessionId", session);
}

/// 更新 `body`（到收尾的括号以前）写上轮号，接在 `out` 后面。已经带着别的几格的并进去；用量的那一条不写，它的 `turn` 是另一个意思。
#[lean]
pub fn label(body: &[u8], turn: usize, out: &mut Vec<u8>) {
    out.extend_from_slice(body);
    let own = core::str::from_utf8(body).ok().filter(#[cold] |b| b.ends_with("}}")).map(#[cold] |b| [b, "}"].concat());
    let own = own.as_deref().and_then(#[cold] |b| crate::base::json::get(b, &[])?.child("_meta")?.child("litemiyu"));
    let turn = [N(turn as u64)];
    let more = match own {
        Some(own) if own.child(apart!("cold", "turn")).is_some() => return,
        Some(_) => {
            out.truncate(out.len() - 2);
            fmt::fill(",\"turn\":%}}", &turn)
        }
        None => fmt::fill(apart!("cold", ",\"_meta\":{\"litemiyu\":{\"turn\":%}}"), &turn),
    };
    out.extend_from_slice(more.as_bytes());
}

/// 核心有一句要给人看，没有写进对话；`key` 是哪一种。
#[lean]
pub fn remark(session: &str, key: &str, text: &str, out: &mut Vec<u8>) {
    note("_litemiyu/session/notice", session, out);
    kv(out, "key", key);
    kv(out, "text", text);
    out.extend_from_slice(b"}}\n");
}

/// 重试的进度：`state` 是 `waiting` 的后面接别的几格。
#[lean]
fn retrying(session: &str, state: &str, out: &mut Vec<u8>) {
    note("_litemiyu/session/retry", session, out);
    kv(out, "state", state);
}

/// 报过准备、没有变成正式一步的。
#[lean]
fn discard(session: &str, id: &str, out: &mut Vec<u8>) {
    wire::finished(session, id, ToolStatus::Failed, "", out);
    meta(out, "\"preparing\":false,\"discarded\":true");
}

/// 日志里不是人说的一行：后台的回报、到了点的、别的会话发来的。叫模型接着说的那一句不算。
#[cold]
fn sent(kind: u8, flags: u8) -> bool {
    kind == log::USER && flags & log::CUT == 0 && !pages::said(kind, flags)
}

/// 人用 `/loop` 开循环的那一句。
#[cold]
fn looped(kind: u8, flags: u8) -> bool {
    kind == log::USER && flags & (log::WOKE | log::TYPED | log::LOOP) == log::TYPED | log::LOOP
}

/// 日志第 `i` 行是派这个子代理的会话对它说的话：原话。不是子代理的、别处来的是 `None`。
#[lean]
fn charge(core: &Core, sid: SessionId, i: usize) -> Option<String> {
    let log = core.log(sid);
    if core.sub(sid) == 0 || log.entries()[i].flags & log::PEER == 0 {
        return None;
    }
    let said = replay::words(log, i, "text");
    // 只有派它的说的不包着。
    let wrapped = said.starts_with("<session-") || said.starts_with("<subagent-");
    (!wrapped).then(#[cold] || peers::task(&said).into())
}

/// 日志第 `i` 行起连着的几行不是人说的：`causes` 那一格，和它们在正文里写成的几行；还有接着的是第几行。`live` 是正在开的一轮：人的话开的也写一项，
/// 其中开循环的那一句跳过去，应用已经画了。
#[lean]
fn causes(core: &Core, sid: SessionId, mut i: usize, live: bool) -> (String, String, usize) {
    let (mut all, mut lines) = (Vec::from(*b"\"causes\":["), String::new());
    while let Some(e) = core.log(sid).entries().get(i).filter(#[cold] |e| e.kind == log::OTHER || sent(e.kind, e.flags) && charge(core, sid, i).is_none() || live && pages::said(e.kind, e.flags)) {
        if e.kind != log::OTHER && !looped(e.kind, e.flags) {
            let c = if sent(e.kind, e.flags) { words::phone::cause(core, sid, i) } else { words::phone::Cause { kind: "user", ..Default::default() } };
            rpc::item(&mut all);
            for (key, val) in [(apart!("cold", "kind"), c.kind), ("job", &c.job), ("title", &c.title), ("line", &c.line)] {
                kv(&mut all, key, val);
            }
            if !c.session.is_empty() {
                kv(&mut all, "session", &c.session);
            }
            all.push(b'}');
            let sep = if lines.is_empty() { "" } else { "\n" };
            fmt::put(&mut lines, &[sep, &c.line]);
        }
        i += 1;
    }
    all.push(b']');
    (String::from_utf8(all).unwrap_or_default(), lines, i)
}

/// 日志的第 `row` 行在哪一轮里：这一轮从哪一行到哪一行（不含）。
#[lean]
fn span(log: &Log, row: usize) -> Option<(usize, usize)> {
    let turns = log.turns();
    let next = turns.partition_point(#[cold] |&t| t <= row);
    Some((*turns.get(next.checked_sub(1)?)?, turns.get(next).copied().unwrap_or(log.len())))
}

/// 压缩的进度多带的几格：是人要的，还是自己压的；压完的另有几个数。
#[lean]
fn folded(manual: bool, done: Option<(u64, u64, bool)>) -> String {
    let mut out = fmt::fill("\"trigger\":\"%\"", &[S(if manual { "manual" } else { "auto" })]);
    if let Some((before, after, prepared)) = done {
        out += &fmt::fill(",\"before\":%,\"after\":%,\"prepared\":%", &[N(before), N(after), S(if prepared { "true" } else { "false" })]);
    }
    out
}

/// 一条命令的结果：给人看的一句，标着是哪一条命令、怎么样了。
#[lean]
fn result(session: &str, said: &str, command: &str, how: &str, sizes: Option<(u64, u64)>, out: &mut Vec<u8>) {
    wire::write_json(session, &Update::AgentMessageChunk { text: said }, out);
    let sizes = sizes.map_or_else(String::new, #[cold] |(a, b)| fmt::fill(",\"before\":%,\"after\":%", &[N(a), N(b)]));
    meta(out, &fmt::fill("\"notice\":{\"command\":\"%\",\"result\":\"%\"%}", &[S(command), S(how), S(&sizes)]));
}

/// 压缩好了、清空了说的那一句。
#[lean]
fn compacted(before: u64, after: u64) -> String {
    let mut said = String::new();
    tx::COMPACTED.put(&[S(&words::short(before)), S(&words::short(after))], &mut said);
    said
}

impl Chat {
    /// 命令办完了，说了一句，这一句就答完了。
    #[lean]
    fn close(&mut self, said: &str, command: &str, how: &str, sizes: Option<(u64, u64)>, out: &mut Vec<u8>) {
        result(&self.id, said, command, how, sizes, out);
        self.ask.take().iter().for_each(#[cold] |a| ended(&a.id, "end_turn", out));
        self.due = true;
    }
}

/// 重试以后怎么样了，没有写完的调用不要了；看着的子代理也一样。交回这一条是不是在回答。
#[lean]
fn before(c: &mut Chat, u: &Update, out: &mut Vec<u8>) -> bool {
    let begins = matches!(u, Update::AgentMessageChunk { .. } | Update::AgentThoughtChunk { .. } | Update::ToolCall { .. });
    if (begins || matches!(u, Update::TurnEnd { .. })) && core::mem::take(&mut c.more.retry) {
        retrying(&c.id, if begins { "resumed" } else { "gave_up" }, out);
        out.extend_from_slice(b"}}\n");
    }
    if matches!(u, Update::TurnEnd { .. } | Update::Retry { .. }) {
        core::mem::take(&mut c.calls).into_iter().for_each(#[cold] |x| discard(&c.id, &x.0, out));
    }
    begins
}

/// 核心的一条更新，同 [`Desk::update`]：准备着的步骤、重试也报；一轮的结束先记下，见 [`Server::tend`]。
#[lean]
pub fn update(desk: &mut Desk, k: usize, u: &Update) {
    let (c, out) = (&mut desk.chats[k], &mut desk.out);
    let begins = before(c, u, out);
    if begins || matches!(u, Update::Compacted { .. } | Update::TurnEnd { .. }) {
        c.due |= core::mem::take(&mut c.more.folding) || matches!(u, Update::Compacted { .. });
    }
    // 压缩报过开始的，一定报一个结束，同 [`Desk::update`]。没有停下来等过就换好了的，用的是提前写好的那一份。
    let manual = matches!(&c.ask, Some(Ask { of: Of::Fold, .. }));
    if let Update::Compacted { before, after, .. } = *u {
        if desk.folds {
            let prepared = c.fold == 0;
            desk.count += prepared as u32;
            let n = if prepared { desk.count } else { core::mem::take(&mut c.fold) };
            folding(&c.id, n, "completed", "", out);
            meta(out, &folded(manual, Some((before, after, prepared))));
        }
        if manual {
            c.close(&compacted(before, after), "compact", "compacted", Some((before, after)), out);
        }
    } else if c.fold > 0 && (begins || matches!(u, Update::TurnEnd { .. })) {
        let (how, why) = match u {
            Update::TurnEnd { stop: StopReason::Cancelled, .. } => ("cancelled", ""),
            Update::TurnEnd { error, .. } => ("failed", error.unwrap_or("")),
            _ => ("failed", ""),
        };
        folding(&c.id, core::mem::take(&mut c.fold), how, &words::told(why), out);
        meta(out, &folded(manual, None));
    }
    match u {
        Update::UserMessageChunk { .. } => c.more.fresh = true,
        Update::Unseen { message } => {
            let mut said = String::new();
            words::unseen(message, &mut said);
            desk.notice(k, "warning", &said);
        }
        Update::TurnMeta { usage, .. } => c.more.breaks += usage.broke as u64,
        Update::TurnEnd { stop, error } => {
            c.more.ran.clear();
            c.more.ends.push((*stop, error.map(String::from)));
        }
        _ => stream(c, u, out),
    }
}

/// 回答、思考、调用、重试，流到哪报到哪。
#[lean]
fn stream(c: &mut Chat, u: &Update, out: &mut Vec<u8>) {
    match u {
        Update::AgentMessageChunk { text } | Update::AgentThoughtChunk { text } if !text.is_empty() => wire::write_json(&c.id, u, out),
        Update::ToolCall { id, name, .. } => {
            wire::open(&c.id, out);
            wire::call(id, name, &words::phone::preparing(name), out);
            out.truncate(out.len() - "\"in_progress\"".len());
            out.extend_from_slice(b"\"pending\"");
            out.extend_from_slice(wire::SHUT.as_bytes());
            meta(out, apart!("cold", "\"preparing\":true"));
            c.calls.push(((*id).into(), (*name).into()));
        }
        Update::ToolCallUpdate { id, raw_input: Some(args), .. } => {
            if let Some(i) = c.pending(id) {
                let (from, kind) = (out.len(), "\"tool_call");
                wire::started(&c.id, &c.cwd, (id, &c.calls.swap_remove(i).1, args), out);
                // 编辑器收到的是头一次报这一步，这里是接着刚才准备的那一条。
                let at = from + fmt::find(&out[from..], kind.as_bytes()).unwrap_or(0) + kind.len();
                out.splice(at..at, *b"_update");
                meta(out, "\"preparing\":false");
                c.more.ran.push(((*id).into(), fmt::now_ms()));
            } else if let Some(x) = c.more.ran.iter_mut().find(#[cold] |x| x.0 == *id) {
                // 切进来看的时候已经报过的，这时才跑。
                x.1 = fmt::now_ms();
            }
        }
        Update::ToolCallUpdate { id, status, text, .. } if *status != ToolStatus::InProgress => {
            if let Some(i) = c.pending(id) {
                c.calls.swap_remove(i);
                return discard(&c.id, id, out);
            }
            wire::finished(&c.id, id, *status, text.unwrap_or_default(), out);
            if let Some(i) = c.more.ran.iter().position(#[cold] |r| r.0 == *id) {
                meta(out, &took("ran", c.more.ran.swap_remove(i).1, fmt::now_ms()));
            }
        }
        Update::Retry { attempt, limit, wait_ms, message } => {
            retrying(&c.id, "waiting", out);
            kn(out, "attempt", *attempt as u64);
            kn(out, "limit", *limit as u64);
            kn(out, "waitMs", *wait_ms);
            kv(out, "class", class(message));
            if let Some(status) = crate::core::acp::status(message) {
                kn(out, "status", status);
            }
            kv(out, "line", &words::retry(*attempt, *limit, message));
            out.extend_from_slice(b"}}\n");
            c.more.retry = true;
        }
        _ => {}
    }
}

/// 从哪一刻起、多久，写成 `<name>At`、`<name>Ms` 两格。
#[lean]
fn took(name: &str, from: u64, to: u64) -> String {
    fmt::fill("\"%At\":%,\"%Ms\":%", &[S(name), N(from), S(name), N(to.saturating_sub(from))])
}

impl Chat {
    /// 刚打开的会话可能正在回答：那一轮的开始要报，见 [`Server::woken`]。
    #[cold]
    pub fn joined(&mut self) {
        self.more.fresh = true;
    }
}

impl Server {
    /// 办完一件事以后，同 [`Server::settle`] 里逐个会话看的那一段：
    /// - 正忙的时候说的几句写进了对话，或者没有送出去；
    /// - 结束了的一轮，照日志写上轮号回答，或者报核心自己开的那一轮结束了，接着是它的明细；
    /// - 后台的几项变了的报整份列表，等着办完的几句回答；
    /// - 核心自己开了一轮的，报它为什么开；
    /// - 会话空了，等着的命令、等着说的一句就办；停下来等着压缩的报一声；该报用量的报。
    #[lean]
    pub fn tend(&mut self) {
        self.saved();
        for k in 0..self.desk.chats.len() {
            let c = &mut self.desk.chats[k];
            // 还给人的每次都取空，不和下一次的混在一起。
            let back = self.core.take_back(c.sid);
            let log = self.core.log(c.sid);
            if !back.is_empty() {
                c.more.waits.lost(&c.id, &back, &mut self.desk.out);
            }
            // 等着的几句一起走：退回来了，或者写进了日志。
            let gone = !c.more.waits.all.is_empty() && self.core.held(c.sid) == 0;
            let row = if gone { c.more.waits.at(&c.id, log, &back, &mut self.desk.out) } else { None };
            let row = row.and_then(#[cold] |r| Some((r, span(log, r)?.0 + 1)));
            // 撤回过的，日志比那时短。
            let was = Some(core::mem::replace(&mut c.more.rows, log.len())).filter(#[cold] |&n| n <= log.len()).unwrap_or(0);
            let ends = waits::closed(log, was, core::mem::take(&mut c.more.ends));
            // 由它们开了一轮的，先报上一轮结束、这一轮开始；别的先报它们。开了又当场失败的也是。
            let after = row.is_some_and(#[cold] |r| ends.iter().any(#[cold] |e| e.2.is_some_and(#[cold] |at| if c.more.on { at < r.0 } else { at > r.0 })));
            let mut opens = row.is_some() && (self.core.busy(c.sid) || after);
            c.more.fresh |= opens;
            if gone && !opens {
                c.more.waits.over(&c.id, row, &mut self.desk.out);
            }
            let n = ends.len();
            for (i, (stop, error, end)) in ends.into_iter().enumerate() {
                // 开始还没有报过的，补上。
                if let Some(end) = end
                    && !self.desk.chats[k].more.on
                    && span(self.core.log(self.desk.chats[k].sid), end).is_some_and(#[cold] |s| s.0 >= was)
                {
                    self.began(k, end);
                    let c = &mut self.desk.chats[k];
                    if opens && row.is_some_and(#[cold] |r| c.more.on && r.0 >= c.more.from && r.0 < end) {
                        c.more.waits.over(&c.id, row, &mut self.desk.out);
                        opens = false;
                    }
                }
                self.finish(k, &back, (stop, error.as_deref(), end), i + 1 < n);
            }
            self.follow(k);
            self.desk.chats[k].looping(&self.core, &mut self.desk.out);
            self.news(k);
            self.owed(k);
            self.woken(k);
            if opens {
                let c = &mut self.desk.chats[k];
                c.more.waits.over(&c.id, row, &mut self.desk.out);
            }
            self.loops(k);
            let Desk { out, chats, folds, count, .. } = &mut self.desk;
            let c = &mut chats[k];
            if !self.core.busy(c.sid)
                && let Some(a) = &mut c.ask
            {
                match core::mem::replace(&mut a.of, Of::Fold) {
                    Of::Later(None) => {
                        a.sent = true;
                        let (said, how) = match self.core.clear(c.sid, &mut self.lp) {
                            Ok(()) => (tx::CLEARED.get().into(), "cleared"),
                            Err(e) => (words::told(e), if e == crate::core::acp::NO_CONTEXT { apart!("cold", "nothing_to_clear") } else { "failed" }),
                        };
                        c.close(&said, "clear", how, None, out);
                    }
                    Of::Later(Some(asked)) => {
                        a.sent = true;
                        if !self.core.compact(c.sid, &asked, &mut self.lp) {
                            c.close(tx::NO_COMPACT.get(), "compact", "nothing_to_compact", None, out);
                        }
                    }
                    Of::Hold(said) => {
                        (a.sent, a.of) = (true, Of::Say);
                        (c.more.on, c.more.from, c.more.asked) = (true, self.core.log(c.sid).len(), true);
                        self.core.say(c.sid, *said, &mut self.lp);
                    }
                    of => a.of = of,
                }
            }
            let now = self.core.folding(c.sid);
            if now && c.fold == 0 && *folds {
                *count += 1;
                c.fold = *count;
                folding(&c.id, c.fold, "in_progress", "", out);
                meta(out, &folded(matches!(&c.ask, Some(Ask { of: Of::Fold, .. })), None));
            }
            if now && !core::mem::replace(&mut c.more.folding, true) {
                c.due = true;
            }
            if core::mem::take(&mut c.due) && !c.opening() {
                bill(&self.core, c, None, out);
            }
        }
    }

    /// 第 `k` 个会话的一轮结束了，写在日志的第 `end` 行（见 [`waits::closed`]）；`back` 是核心这时还给人的几句，`more` 是后面还有结束了的。
    #[lean]
    fn finish(&mut self, k: usize, back: &[Said], (stop, error, end): (StopReason, Option<&str>, Option<usize>), more: bool) {
        let Desk { out, chats, tagged, .. } = &mut self.desk;
        let c = &mut chats[k];
        // 这一轮的结束没有写进日志的，说的那一句也没有：不带轮号。
        let log = self.core.log(c.sid);
        let mut end = end.filter(#[cold] |&e| c.more.on && e >= c.more.from);
        // 等着回答的那一句不在停下的这一轮里：记忆还没有读完就不等了的，它正要发，或者已经由它另开了一轮，那才是它的一轮；没有发出去的不带轮号。
        if c.more.on && c.more.asked {
            let at = waits::person(log, c.more.from, back);
            if at.is_none_or(#[cold] |at| end.is_none_or(#[cold] |e| at > e)) {
                let still = at.is_some() || self.core.held(c.sid) > c.more.waits.all.len();
                if still && matches!(stop, StopReason::Cancelled) && (more || self.core.busy(c.sid)) {
                    return;
                }
                end = None;
            }
        }
        (c.more.on, c.more.asked) = (false, false);
        let woke = core::mem::take(&mut c.more.woke);
        c.more.waits.gave.retain(#[cold] |g| g.1 >= c.more.from);
        let at = end.and_then(#[cold] |e| span(log, e));
        // 分段载入的：等着的话可能已经开了下一轮，这一轮剩下的更新先写上它的轮号，不等 [`Server::mark`]。
        if let Some(at) = at.filter(#[cold] |_| c.paged.is_some()) {
            pages::tag(out, *tagged, &c.id, at.0 + 1, false);
        }
        let turn = at.map_or_else(String::new, #[cold] |at| fmt::fill("\"_meta\":{\"litemiyu\":{\"turn\":%}}", &[N(at.0 as u64 + 1)]));
        let and = if turn.is_empty() { "" } else { "," };
        c.due = !c.opening();
        match c.ask.take_if(#[cold] |a| a.sent) {
            Some(a) if matches!(a.of, Of::Fold) && error.is_some() => {
                let why = error.unwrap_or_default();
                let how = if why.starts_with(crate::core::acp::NO_FOLD) || why.starts_with(crate::core::acp::POOR_FOLD) { "nothing_to_compact" } else { "failed" };
                c.ask = Some(a);
                return c.close(&words::told(why), "compact", how, None, out);
            }
            Some(Ask { id, of, .. }) => match error {
                Some(e) if matches!(of, Of::Open) => return failed(&id, e, true, out),
                Some(e) => rpc::fault(&id, rpc::INTERNAL, &words::told(e), &fmt::fill("{\"class\":\"%\"%%}", &[S(class(e)), S(and), S(&turn)]), out),
                None => {
                    rpc::reply(&id, out);
                    out.extend_from_slice(fmt::fill("{\"stopReason\":\"%\"%%}}\n", &[S(wire::stopped(stop)), S(and), S(&turn)]).as_bytes());
                    if matches!(of, Of::Fold) {
                        return;
                    }
                }
            },
            None if woke > 0 => {
                note("_litemiyu/session/woke", &c.id, out);
                kv(out, "state", "ended");
                kn(out, apart!("cold", "turn"), woke as u64);
                kv(out, "stopReason", if error.is_some() { "error" } else { wire::stopped(stop) });
                if let Some(e) = error {
                    out.extend_from_slice(b",");
                    out.extend_from_slice(fault(e).as_bytes());
                }
                out.extend_from_slice(b"}}\n");
            }
            None => {
                if let Some(e) = error {
                    self.desk.notice(k, "error", &words::told(e));
                }
                return;
            }
        }
        if let Some(at) = at {
            c.due = false;
            bill(&self.core, c, Some(at), out);
        }
    }

    /// 核心自己开了一轮：在它的任何更新以前说一声，是哪几条回报、到了点的叫起来的。正忙的时候开的循环、说的话，没有赶上那一轮的，也是这样开的。
    #[lean]
    fn woken(&mut self, k: usize) {
        let c = &mut self.desk.chats[k];
        if !core::mem::take(&mut c.more.fresh) || c.more.on || !self.core.busy(c.sid) {
            return;
        }
        let log = self.core.log(c.sid);
        if log.turns().last().is_some_and(#[cold] |&t| !log.entries()[t..].iter().any(#[cold] |e| e.kind == log::END)) {
            self.began(k, log.len());
        }
    }

    /// 日志的第 `row` 行所在的一轮是核心自己开的，见 [`Server::woken`]。
    #[lean]
    fn began(&mut self, k: usize, row: usize) {
        let Desk { out, chats, .. } = &mut self.desk;
        let c = &mut chats[k];
        let log = self.core.log(c.sid);
        let Some((from, _)) = span(log, row) else { return };
        (c.more.on, c.more.from) = (true, from);
        let e = &log.entries()[from];
        if !sent(e.kind, e.flags) && !pages::said(e.kind, e.flags) {
            return;
        }
        c.more.woke = from + 1;
        note("_litemiyu/session/woke", &c.id, out);
        kv(out, "state", "started");
        kn(out, apart!("cold", "turn"), from as u64 + 1);
        out.extend_from_slice(fmt::fill(",%}}\n", &[S(&causes(&self.core, c.sid, from, true).0)]).as_bytes());
    }

    /// 打开了，或者配置改过了：写错了的在第 `k` 个会话里说；它的预设变了的也说。
    #[lean]
    pub fn odd_config(&mut self, k: usize) {
        self.pinned(k);
        // 换了语言的，写好的那些字也要换。
        self.desk.chats[k].more.kept = Default::default();
        for said in line::ignored(self.core.bad_config(), self.core.odd_config()) {
            remark(&self.desk.chats[k].id, "core/config/ignored", &said, &mut self.desk.out);
        }
    }
}

/// 出的错写成 `error` 那一格。
#[lean]
fn fault(why: &str) -> String {
    fmt::fill("\"error\":{\"message\":\"@\",\"data\":{\"class\":\"%\"}}", &[S(&words::told(why)), S(class(why))])
}
