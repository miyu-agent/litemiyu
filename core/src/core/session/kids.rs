//! 子代理：一个会话派出去的另一个会话，替它做一件事，做完自己报回来。
//!
//! 它和别的会话没有两样，有自己的目录、日志、模型，做到一半一样能换着看、能说话。多出来的只有这里记的一份（[`Kid`]）：谁派的、还欠不欠
//! 报告。不在每一处都插一句「它是不是子代理」：一件事办完，看一遍 [`Core::kids`]（[`Core::mind`]），空的时候什么都不用看。
//!
//! 报告不留在内存里：它做完了，派它的会话里只排一句「第几个的哪一行」，真要写进那边的日志时才从它的日志里读。写进去了，它就放开。
//!
//! 同时在跑的至多 `agents.running` 个，别的排着；等命令、等定时、等自己派的，都不占名额，所以不会互相等死。它给自己定了时间的，和自己起的命令
//! 还没有完一样，不报：没有做完，派它的会话收到了也没有事可做。

use crate::base::split::lean;
use std::io::ErrorKind;
use std::rc::Rc;

use super::crew::Doing;
use super::{Core, NO_LOG, Note, Session, SessionId, Sink, St, Words, cell, kick, meter, pick, recall_facts, refresh};
use crate::base::ev::Loop;
use crate::base::opt::split;
use crate::base::split::settled;
use crate::base::{disk, fmt, json, sys};
use crate::core::api::Enc;
use crate::core::acp::Update;
use crate::core::jobs::{Why, escape, number};
use crate::core::log::{self, Log};
use crate::core::meta;
use crate::core::opt;
use crate::core::preset::{self, SESSIONS, SUBAGENT};
use crate::core::{prompt, tier};
use crate::core::route::Route;
use crate::core::tools::{Arg::{N, S}, defuse, fill, join, soften};

/// 停下它：人停的、派它的模型停的，都报一份；不要了（派它的那一轮撤掉了、派它的也停了）的不报。
#[derive(Clone, Copy, PartialEq, PartialOrd)]
pub(super) enum Halt {
    No,
    User,
    Model,
    Gone,
}

/// 开着的一个子代理。报告写进派它的会话的日志以后才拿掉。
pub(super) struct Kid {
    /// 派它的会话、它自己。
    pub(super) parent: u32,
    pub(super) at: u32,
    /// 编号，和派它的会话的后台命令排在一起。
    pub(super) n: u32,
    pub(super) title: Box<str>,
    /// 什么时候派的，或者又叫起来的（`fmt::mono_ms`）；不欠报告的是上一次做了多少毫秒。
    pub(super) t0: u64,
    /// 从那时起用了多少 token，每次请求的输入加输出。
    pub(super) tokens: u64,
    /// 它的日志里前面这么多行报过了；还没有扫完的是最大的数。
    pub(super) told: u32,
    /// 欠着一份报告。
    pub(super) owed: bool,
    /// 派出它的那一行还没有写进派它的会话的日志。
    pub(super) due: bool,
    /// 占着一个名额。
    pub(super) go: bool,
    /// 报过一次了，还没有做完：在等派它的回话。
    pub(super) rests: bool,
    /// 上一次报告以后给派它的会话发过几封信。
    pub(super) asked: u32,
    /// 交代的这件事，它做着做着给自己定过时间；那以后派它的又发了话，等着它的回答。
    pub(super) slept: bool,
    pub(super) called: bool,
    /// 派它的会话说有一封信给它了：第几次看收件目录看得到（见 [`Session::look`]），看过以前不放开它。0 是没有。
    pub(super) hail: u32,
    /// 停下的报告不叫醒派它的会话。
    pub(super) quiet: bool,
    pub(super) halt: Halt,
    /// 做完了，人正在列着的几行里选，先不拿掉，见 [`Core::picking`]。
    pub(super) kept: bool,
}

/// 排着的一份报告（见 [`Words::Report`]）：在哪个会话的第几行，没有说过话的是 `None`；出了错停下的，结束的那一行是第几行；为什么报；人停的；
/// 人在里面说过话。
pub(super) struct Report {
    at: u32,
    line: Option<u32>,
    end: Option<u32>,
    why: &'static str,
    user: bool,
    person: bool,
}

/// 报告给模型看的那一整块。`said` 是它最后的回答，头尾就接在它上面，不另拷一份；`notes` 是正文前面说明的几句。
#[lean]
pub(super) fn block(n: &str, title: &str, why: &str, notes: &str, mut said: String) -> String {
    soften(&mut said, 0, "</subagent-report");
    if said.is_empty() {
        said.push_str("The subagent ended without saying anything.");
    }
    said.push_str(&"\n</subagent-report>\n"[said.ends_with('\n') as usize..]);
    said.insert_str(0, &fill("<subagent-report job=% title=% reason=\"%\">\n%", &[S(n), S(&escape(title)), S(why), S(notes)]));
    said
}

/// 派出第 `n` 个的那一行（日志第 `i` 行）还没有等到报告，程序就没了：重开以后补的那一份。
#[lean]
pub(super) fn lost(log: &Log, i: usize, n: u32, io: &mut [u8]) -> Note {
    let mut raw = Vec::new();
    log.value(i, "said", io, &mut raw);
    let raw = String::from_utf8(raw).unwrap_or_default();
    let get = |key| json::get(&raw, &["fields", key]).map_or("\"\"", |v| v.0);
    let (job, title) = (fill("\"j%\"", &[N(n as u64)]), get("title"));
    let tail = fill(",\"job\":%,\"title\":%,\"report\":\"aborted\",\"agent\":true,\"session\":%,\"quiet\":true", &[S(&job), S(title), S(get("session"))]);
    Note { words: Words::Here(block(&job, title, "aborted", "", String::new())), tail, quiet: true, kept: true }
}

/// 分出来的从哪里分，见 [`Core::fork`]。
pub(super) struct Branch {
    rows: usize,
    line: Option<usize>,
}

/// 编号写成 `n` 的那份报告，说的是这几行里派出去的、叫起来的那一次：它们一起撤掉，不再给一遍。
#[cold]
pub(super) fn sent_in(log: &Log, rows: core::ops::Range<usize>, n: u16) -> bool {
    log.entries()[rows].iter().any(|e| e.agent() == Some((n >> prompt::FACTS) as u32))
}

/// 是一份报告；`tail` 是那一行多记的几格。
#[cold]
pub(super) fn told(tail: &str) -> bool {
    tail.contains(",\"agent\":true")
}

/// 日志里的一份报告说的是还没有做完（[`Kid::rests`]）：以后还有一份。`tail` 是那一行多记的几格。
#[cold]
pub(super) fn unfinished(tail: &str) -> bool {
    tail.contains("\"report\":\"waiting\",\"agent\"") || tail.contains("\"report\":\"scheduled\",\"agent\"")
}

/// 人在子代理的会话里说的话 `text`：交给模型的包一层，说明不是派它的会话说的；人敲的另记一格，界面、撤回都用它。
#[lean]
pub(super) fn personal(text: &str, tail: &str) -> (String, String) {
    let mut all = String::from("<user-message>\n");
    defuse(text, "</user-message", &mut all);
    all += &"\n</user-message>\n"[text.ends_with('\n') as usize..];
    (all, fill(",\"typed\":\"@\"%", &[S(text), S(tail)]))
}

/// 太长的只留头尾各一半，中间写省了多少个字。交回省了没有。
#[lean]
fn trim(said: &mut String, most: usize) -> bool {
    let (all, half) = (said.chars().count(), most / 2);
    if all <= most {
        return false;
    }
    let at = |k: usize| said.char_indices().nth(k).map_or(said.len(), |c| c.0);
    let (from, to) = (at(half), at(all - half));
    said.replace_range(from..to, &fill("\n[... % characters omitted ...]\n", &[N((all - 2 * half) as u64)]));
    true
}

/// 从第 `from` 行起用掉了多少，一个模型、一种币一份；它派的几个已经报上来的、撤掉了的也在内。写成报告那一行的 `spent`，没有用量的是空的。
#[lean]
pub(super) fn spent(s: &Session, from: usize, own: &str, io: &mut [u8]) -> String {
    let mut all: Vec<(String, log::Usage)> = Vec::new();
    // 一条回答的末尾、报上来的一份，写着的几格一样。
    let mut add = #[cold] |row: &log::Near| {
        let used = row.usage();
        if used.input + used.output == 0 {
            return;
        }
        let model = row.after("\"model\":\"").and_then(#[cold] |b| core::str::from_utf8(&b[..b.iter().position(|&c| c == b'"')?]).ok()).unwrap_or(own);
        let log::Cost { n, unit } = used.cost;
        // 不知道花了多少的，跟同一个模型的哪一份都行。
        let same = #[cold] |x: &(String, log::Usage)| x.0 == model && (n == 0 || x.1.cost.n == 0 || x.1.cost.unit == unit);
        let k = all.iter().position(same).unwrap_or_else(#[cold] || {
            all.push((model.into(), log::Usage::default()));
            all.len() - 1
        });
        let u = &mut all[k].1;
        (u.input, u.output, u.cache_read, u.cache_write) = (u.input + used.input, u.output + used.output, u.cache_read + used.cache_read, u.cache_write + used.cache_write);
        if n > 0 {
            u.cost = log::Cost { n: u.cost.n.saturating_add(n), unit };
        }
    };
    s.log.bills(from, io, &mut #[cold] |_, row, _| add(row));
    let mut out = Vec::new();
    for (model, u) in &all {
        out.extend_from_slice(if out.is_empty() { b",\"spent\":[{\"model\":\"" } else { b",{\"model\":\"" });
        out.extend_from_slice(model.as_bytes());
        out.push(b'"');
        log::usage(u, &mut out);
        out.push(b'}');
    }
    if !out.is_empty() {
        out.push(b']');
    }
    String::from_utf8(out).unwrap_or_default()
}

/// 是子代理的会话：派它的是哪个会话、它在那边的编号、第几层（主会话是 0）。
pub(super) struct Origin {
    pub parent: String,
    pub job: String,
    pub depth: u64,
}

impl Kid {
    /// 会话 `parent` 派的第 `n` 个，会话是 `at`。以前说过的都报过了。
    #[cold]
    pub fn new(parent: u32, at: u32, n: u32, title: &str) -> Kid {
        let (title, told) = (title.into(), u32::MAX);
        Kid { parent, at, n, title, t0: 0, tokens: 0, told, owed: false, due: false, go: false, rests: false, asked: 0, slept: false, called: false, hail: 0, quiet: false, halt: Halt::No, kept: false }
    }

    /// 派它的又发了话：再欠一份报告，从头算起。
    #[cold]
    fn hire(&mut self) {
        (self.owed, self.due, self.t0, self.tokens, self.slept, self.called, self.kept) = (true, true, fmt::mono_ms(), 0, false, false, false);
    }

    /// 停下。又叫起来的，信还在路上，这一次也算叫过它：照停下了的报。
    #[cold]
    fn end(&mut self, how: Halt) {
        if self.hail > 0 && !self.owed {
            self.hire();
        }
        self.halt = how;
    }

    /// 会话 `i` 派的，还没有做完，或者有一封信在路上。
    pub fn works_for(&self, i: usize) -> bool {
        self.parent as usize == i && (self.owed || self.hail > 0)
    }
}

impl Session {
    /// 不是子代理的是 `None`。
    #[lean]
    pub(super) fn origin(&self) -> Option<Origin> {
        let raw = join(&["{\"k\":0", self.rest.get(self.cut..)?, "}"]);
        let get = |key| json::get(&raw, &[key]);
        let text = |key| get(key).and_then(|v| v.as_str_raw()).filter(|v| !v.is_empty()).map(String::from);
        Some(Origin { parent: text("parent")?, job: text("job").unwrap_or_default(), depth: get("depth").and_then(|d| d.as_u64()).unwrap_or(1) })
    }

    /// 子代理是第几层的，见 [`Core::sub`]。
    #[lean]
    pub(super) fn layer(&self) -> u8 {
        self.origin().map_or(1, #[cold] |o| o.depth.clamp(1, 255) as u8)
    }

    /// 请求里写的会话编号，照它认缓存：分出来的写那边的，前面的对话是在那边缓存的。
    #[inline(always)] // 每次请求都用：单独放着的话进了少用的那一段
    pub(super) fn seed(&self) -> &str {
        if self.log.forked() { self.stem() } else { &self.id }
    }

    #[cold]
    #[inline(never)]
    fn stem(&self) -> &str {
        let from = self.rest.split_once(",\"parent\":\"").and_then(#[cold] |x| x.1.split('"').next());
        from.unwrap_or(&self.id)
    }

    /// 眼下不能用哪几件：预设关了的；最深的一层不再派，说完一轮就退出的等不到报告；子代理只和派它的、它派的说话，分出来的不限：它的对话、工具
    /// 和那边一样。
    #[lean]
    pub(super) fn barred(&self) -> u32 {
        let own = self.origin();
        let deep = own.as_ref().map_or(0, |o| o.depth) >= opt::AGENT_DEPTH.get() as u64;
        self.shut() | if deep || self.single.is_some() { SUBAGENT } else { 0 } | if own.is_some() && !self.log.forked() { SESSIONS } else { 0 }
    }
}

/// `r` 这个模型有没有 `effort` 这一档强度。写得一样的才算：它照原样发出去。
#[lean]
fn has(r: &Route, effort: &str) -> bool {
    r.levels().split_ascii_whitespace().any(#[cold] |l| l == effort)
}

/// 几档强度给模型看的写法：用逗号隔开。
#[lean]
fn list(levels: &str) -> String {
    let mut out = String::new();
    for l in levels.split_ascii_whitespace() {
        let gap = if out.is_empty() { "" } else { ", " };
        fmt::put(&mut out, &[gap, l]);
    }
    out
}

/// 这一轮请求的次数用完了，后面是多少次。
pub(super) const TIRED: &str = "the turn reached its request limit: %";

impl Core {
    /// 会话 `i` 派子代理时能点名用哪几档模型（只有填了的），它自己用的是哪个：都只写模型的名字，不带供应商。它的模型有思考强度的，接着写有哪几档、
    /// 现在是哪一档；点名的那几个里有不一样的，再多一句。
    #[lean]
    pub(super) fn offers(&self, i: usize) -> String {
        let own = self.sessions[i].route(&self.conf);
        let (mut out, mut more) = (fill("{\"own\":\"@\"", &[S(own.name())]), "");
        tier::filled(&self.conf, &mut #[cold] |name, model| {
            out += &fill(",\"%\":\"@\"", &[S(name), S(split(model, '/').map_or(model, #[cold] |m| m.1))]);
            if own.thinks() && model != own.model {
                let r = self.conf.open(model, "");
                if r.levels() != own.levels() || r.effort != own.effort {
                    more = " With --model, the levels and the default are those of that model.";
                }
            }
        });
        if own.thinks() {
            out += &fill(",\"levels\":\"@\",\"effort\":\"@\",\"more\":\"@\"", &[S(&list(own.levels())), S(prompt::effort_name(&own.effort)), S(more)]);
        }
        out + "}"
    }

    /// 会话 `i` 照 `tier`、`effort` 没有派成，答那条命令为什么：要用的那个模型没有这一档强度的说出它有哪几档，别的不说。
    #[lean]
    pub(super) fn refusal(&self, i: usize, tier: &str, effort: &str) -> String {
        let Some(r) = self.assign(i, tier, "").filter(#[cold] |r| !effort.is_empty() && !has(r, effort)) else { return "{}".into() };
        let form = if r.thinks() { "{\"why\":\"The model @ has no effort level \\\"@\\\". Its effort levels: @.\\n\"}" } else { "{\"why\":\"No effort levels are known for the model @.\\n\"}" };
        fill(form, &[S(r.name()), S(effort), S(&list(r.levels()))])
    }

    /// 会话 `i` 派出去的用哪个模型：点了名的（`name`，像 `lite`）是那一档这时填的，思考强度用它自己的默认；没有点名的同 `i`。以后那一档换了填的，派出
    /// 去的不跟着变。写了强度（`effort`）的用它。用不了的、那个模型没有这一档的是 `None`。
    #[lean]
    fn assign(&self, i: usize, name: &str, effort: &str) -> Option<Rc<Route>> {
        let own = self.sessions[i].route(&self.conf);
        let r = if name.is_empty() { own.clone() } else { self.conf.open(&join(&["@", name]), "") };
        // 点的那一档填的就是 `i` 正用着的：思考强度也跟着它。
        let r = if r.model == own.model { own } else { &r };
        if !name.is_empty() && !r.unready().is_empty() || !effort.is_empty() && !has(r, effort) {
            return None;
        }
        let level = if effort.is_empty() { &r.effort[..] } else { effort };
        Some(if r.tier > 0 || level != r.effort { self.conf.settle(r, level) } else { r.clone() })
    }

    /// 会话 `i` 的命令（进程 `pid`）要派的带不带这里的对话（`want`）：带的话交回带到第几行为止，和发起这条命令的回答在第几行；人自己运行的命令没有，带
    /// 全部。命令在后台、对话已经往下走了的，照样到那条回答为止。不能带的交回怎么答；还没有写进文件的请那一头等一等。
    #[lean]
    pub(super) fn fork(&self, i: usize, pid: i32, want: bool) -> Result<Option<Branch>, &'static str> {
        if !want {
            return Ok(None);
        }
        // 答给命令的，不是给人看的错。
        let [again, gone, wait] = ["{\"why\":\"A fork cannot fork again.\\n\"}", "{}", "{\"busy\":1}"];
        let (s, sid) = (&self.sessions[i], sys::sid(pid) as u32);
        if s.log.forked() {
            return Err(again);
        }
        let e = s.log.entries();
        let asked = match (&s.st, self.jobs.iter().find(#[cold] |j| j.session as usize == i && j.pid() == sid)) {
            (_, Some(j)) => {
                let at = e.iter().rposition(#[cold] |e| e.kind == log::TOOL && e.flags & log::JOB != 0 && e.n as u32 == j.n).unwrap_or(0);
                e[..at].iter().rposition(#[cold] |e| e.kind == log::ASSISTANT).or(Some(usize::MAX))
            }
            (St::Tool(run), _) if run.bang.is_none() => Some(run.line as usize),
            _ => None,
        };
        let line = asked.filter(#[cold] |&k| e.get(k).is_some_and(#[cold] |e| e.kind == log::ASSISTANT));
        let rows = line.map_or(e.len(), #[cold] |k| k + 1);
        if rows == 0 || line != asked {
            return Err(gone);
        }
        if s.log.filed(rows) { Ok(Some(Branch { rows, line })) } else { Err(wait) }
    }

    /// 要带的对话里有没有压缩过的一段。
    #[cold]
    #[inline(never)]
    pub(super) fn folded(&self, i: usize, f: &Branch) -> bool {
        self.sessions[i].log.entries()[..f.rows].iter().any(#[cold] |e| e.kind == log::COMPACT)
    }

    /// 分出来的 `kid` 自己的头几行：发起它的那条回答（第 `line` 行）里的每一次调用，各说一句由那边办。不留给请求去补：补的那一句说的是可能做了一半，它会去
    /// 重做。
    #[lean]
    fn unhand(&mut self, kid: &mut Session, line: usize) {
        let mut raw = Vec::new();
        kid.log.value(line, "calls", &mut self.io, &mut raw);
        json::Raw(core::str::from_utf8(&raw).unwrap_or_default()).each(&mut #[cold] |c| {
            let [id, name] = ["id", "name"].map(#[cold] |key| S(c.child(key).map_or("\"\"", #[cold] |v| v.0)));
            let row = fill("{\"k\":\"tool\",\"id\":%,\"name\":%,\"ok\":true,\"output\":\"%\"", &[id, name, S(prompt::FORKED)]);
            let _ = kid.log.append(&mut self.pen, &mut Enc::by(&kid.how), &mut #[cold] |o| log::whole(o, &row));
        });
    }

    /// 会话 `i` 派一个子代理，会话编号是 `id`：命令已经建好了它的目录，任务是收件目录里的头一封信（见 [`crate::core::peers`]）。`tier` 是点了名的
    /// 那一档模型，`effort` 是思考强度，空的是没有写；`fork` 是带着这里的对话。交回第几个；派不了的是 `None`。
    #[lean]
    pub(super) fn spawn(&mut self, i: usize, id: &str, title: &str, tier: &str, effort: &str, fork: Option<Branch>) -> Option<u32> {
        if self.sessions[i].barred() & SUBAGENT != 0 || !fmt::is_uuid(id) || self.sessions.iter().any(|s| s.id == id) {
            return None;
        }
        let r = self.assign(i, tier, effort)?;
        // 换行是名字和第一句话的分界（见 [`meta::Meta::title`]）。
        let title = &title.replace('\n', " ");
        let dir = self.session_dir(id);
        let path = dir.join("log.jsonl");
        let log = match &fork {
            Some(f) => self.sessions[i].log.branch(f.rows, &path),
            None => Log::unborn(&path),
        };
        let log = log.ok()?;
        // 目录已经有了，门由下面的 [`Session::look`] 开：建日志的时候不用再开一个。
        log.out().ear.store(0, core::sync::atomic::Ordering::Relaxed);
        let s = &mut self.sessions[i];
        s.jobs += 1;
        let (n, depth) = (s.jobs, s.origin().map_or(0, |o| o.depth) + 1);
        let mut kid = Session::new(id, dir, s.cwd.clone(), title.into(), log, St::Idle);
        kid.rest = join(&[&s.rest[..s.cut], &fill(",\"parent\":\"@\",\"job\":\"j%\",\"depth\":%", &[S(&s.id), N(n as u64), N(depth)])]);
        let rows = kid.log.own();
        if rows > 0 {
            kid.rest += &fill(",\"fork\":{\"bytes\":%}", &[N(kid.log.size())]);
            // 编号接着往下用：对话里还说着那边的几个。
            (kid.jobs, kid.how, kid.cap, kid.paid.rows) = (n, s.how.clone(), s.cap, rows as u32);
        }
        (kid.cut, kid.off, kid.sub) = (s.cut, s.off, true);
        if rows == 0 {
            kid.how = r.how();
        }
        // 用的是派它的那一刻的模型、思考强度，以后那边改了、默认改了都不跟着变。
        kid.effort.clone_from(&r.effort);
        disk::replace(kid.dir.join("meta.json"), meta::text(id, &kid.cwd, &r.model, title, kid.moved, &kid.log, &kid.rest), false);
        (kid.own, kid.due) = (Some(r), if s.cut > 0 { 7 } else { 3 });
        if rows > 0 {
            fork.and_then(#[cold] |f| f.line).into_iter().for_each(#[cold] |line| self.unhand(&mut kid, line));
            recall_facts(&mut kid, 0, rows, prompt::ALL_FACTS, &mut self.io);
        }
        pick::note(&mut kid, &mut self.pen);
        let at = self.seat(kid).0;
        // 任务也是一封在路上的信。
        let hail = self.sessions[at as usize].look(true, None);
        self.kids.push(Kid { t0: fmt::mono_ms(), told: rows as u32, owed: true, due: true, hail, ..Kid::new(i as u32, at, n, title) });
        settled();
        Some(n)
    }

    /// 会话 `i` 空闲、有话排着：能不能为它开一个回合。子代理要先占一个名额，没有空着的等着，空出来了由 [`Core::mind`] 叫它。
    #[cold]
    pub(super) fn pass(&mut self, i: usize) -> bool {
        let room = self.room() > 0;
        let Some(kid) = self.kids.iter_mut().find(|k| k.at as usize == i) else { return true };
        kid.go |= room;
        kid.go
    }

    /// 会话 `i` 要是派出来的，记下它这一次请求用了 `n` 个 token。
    #[lean]
    pub(super) fn spend(kids: &mut [Kid], i: usize, n: u64) {
        kids.iter_mut().filter(#[cold] |k| k.at as usize == i).for_each(#[cold] |k| k.tokens += n);
    }

    /// 空着几个名额。
    #[cold]
    pub(super) fn room(&self) -> usize {
        let on = self.kids.iter().filter(|k| k.go).count();
        match opt::AGENTS.get() as usize {
            0 => usize::MAX,
            most => most.saturating_sub(on),
        }
    }

    /// 会话 `i` 空闲，也没有话等着它办。
    pub(super) fn still(&self, i: usize) -> bool {
        let s = &self.sessions[i];
        matches!(s.st, St::Idle) && !s.roused() && s.pending.is_empty()
    }

    /// `x` 停着：在等回话、等定时，或者等它派的，它们也都停着。
    pub(super) fn dozes(&self, x: &Kid) -> bool {
        let at = x.at as usize;
        let mut waits = x.rests || self.sessions[at].wake.is_some();
        for y in self.kids.iter().filter(|y| y.works_for(at)) {
            if !self.dozes(y) {
                return false;
            }
            waits = true;
        }
        waits && x.hail == 0 && self.still(at) && !self.jobs.iter().any(|j| j.session == x.at)
    }

    /// `x` 停着，只有派它的回了话才接着做：没有定着时间，它派的也都是这样。
    fn stuck(&self, x: &Kid) -> bool {
        let at = x.at as usize;
        x.rests && x.hail == 0 && self.sessions[at].wake.is_none() && self.still(at) && !self.kids.iter().any(|y| y.works_for(at) && !self.stuck(y))
    }

    /// 会话 `i` 派的有没有还在做的，停着的不算；人打断了、要人接着说的，`shown`（给人看的）时也不算。
    #[cold]
    pub(super) fn toils(&self, i: usize, shown: bool) -> bool {
        self.kids.iter().any(|k| k.works_for(i) && !self.dozes(k) && !(shown && self.doing(k).0 == Doing::Interrupted))
    }

    /// 办完了一件事：有没有哪个子代理该登记、该报告、该放开，空出来的名额给排着的。从后往前看：它派的都排在它后面，先报上来。
    #[lean]
    pub(super) fn mind(&mut self, lp: &mut Loop, sink: Sink) {
        for k in (0..self.kids.len()).rev() {
            // 前面放开一个，它派的几个跟着没了。
            let Some(kid) = self.kids.get(k) else { continue };
            let at = kid.at as usize;
            let still = self.still(at);
            let s = &self.sessions[at];
            let (idle, loading, len, timed) = (matches!(s.st, St::Idle), matches!(s.st, St::Load(_)), s.log.len() as u32, s.wake.is_some());
            let kid = &mut self.kids[k];
            kid.go &= !still;
            kid.rests &= still;
            kid.slept |= still && timed;
            if !loading {
                // 日志在外面改短了的，从现在的末尾算起。
                kid.told = kid.told.min(len);
            }
            if kid.halt == Halt::Gone {
                // 以前那一次的报告可能还排着。
                if idle && !self.unread(k) {
                    self.let_go(k, lp);
                }
                continue;
            }
            if kid.due && !self.enter(k) {
                continue;
            }
            if let Some(why) = self.verdict(k) {
                let (to, job) = (SessionId(self.kids[k].parent), self.kids[k].n);
                self.report(k, why, lp);
                // 界面当场画出来，同后台命令。
                sink(to, &Update::JobUpdate { job, over: true });
            }
            // 报告写进派它的会话的日志以前，还要从它的日志里读。
            if !self.kids[k].owed && self.kids[k].hail == 0 && !self.kids[k].kept && self.still(at) && !self.unread(k) {
                self.let_go(k, lp);
            }
        }
        // 没有空着的名额就不叫：叫了也不能开始，只会一直叫下去。
        let waits = |k: &&Kid| !k.go && matches!(self.sessions[k.at as usize].st, St::Idle) && self.sessions[k.at as usize].roused();
        self.kids.iter().filter(waits).take(self.room()).for_each(|k| kick(lp, k.at as usize, 0));
    }

    /// 派出第 `k` 个的那一行该写进派它的会话的日志了。那边正在收回答、正在写压缩那一行的（那一行占着末尾）交回假的，写完了再来；它上一次的报告还没有
    /// 写进去的也是，由 [`Core::recite`] 接着写：派一次、报一次，日志里总是一次接着一次，撤回、重开才知道哪一份说的是哪一次。
    #[cold]
    pub(super) fn enter(&mut self, k: usize) -> bool {
        let s = &self.sessions[self.kids[k].parent as usize];
        let free = matches!(s.st, St::Idle | St::Start | St::Tool(_)) && !self.unread(k);
        if free {
            self.sign(k);
        }
        free
    }

    /// 第 `k` 个有报告排着，还没有写进派它的会话的日志。
    #[cold]
    fn unread(&self, k: usize) -> bool {
        let Kid { parent, at, .. } = self.kids[k];
        self.sessions[parent as usize].notes.iter().any(|n| matches!(&n.words, Words::Report(r) if r.at == at))
    }

    /// 会话 `i` 要停下了：报告还排着的时候又叫起来过的，那一行还没有写，现在写下。第二件没有做完，下次打开时才说得出来。
    #[cold]
    #[inline(never)]
    pub(super) fn sign_due(&mut self, i: usize) {
        for k in 0..self.kids.len() {
            let kid = &self.kids[k];
            if kid.parent as usize == i && kid.due && kid.halt != Halt::Gone {
                self.sign(k);
            }
        }
    }

    /// 见 [`Core::enter`]：写下那一行。
    #[lean]
    fn sign(&mut self, k: usize) {
        let Kid { parent, at, n, title, due, .. } = &mut self.kids[k];
        let kid = &self.sessions[*at as usize];
        let row = join(&[log::SENT, &fill("%\",\"title\":\"@\",\"session\":\"@\"%}}", &[N(*n as u64), S(title), S(&kid.id), S(if kid.log.forked() { ",\"fork\":true" } else { "" })])]);
        let s = &mut self.sessions[*parent as usize];
        *due = false;
        let _ = refresh(s, &mut self.io);
        // 写不下的，那边的回合自己会报出来。
        if s.log.append(&mut self.pen, &mut meter(), &mut |o| log::whole(o, &row)).is_ok() {
            s.log.sent(*n);
        }
    }

    /// 第 `k` 个这时该不该报告，报什么。
    #[lean]
    fn verdict(&self, k: usize) -> Option<&'static str> {
        let kid = &self.kids[k];
        let s = &self.sessions[kid.at as usize];
        if !kid.owed || !matches!(s.st, St::Idle) {
            return None;
        }
        if kid.halt != Halt::No {
            return Some("stopped");
        }
        // 自己起的命令、自己派的还没有完：等它们完了，它再说一轮。只等它回话的不算：它说完了，不会回了。
        let busy = self.jobs.iter().any(|j| j.session == kid.at) || self.kids.iter().any(|x| x.works_for(kid.at as usize) && !self.stuck(x));
        if busy || !self.still(kid.at as usize) {
            return None;
        }
        // 人打断的不算说完：人要接着说。出错的、说到了上限的算。
        let e = s.log.entries();
        let end = e.iter().rposition(|e| e.kind == log::END).filter(|&i| i >= kid.told as usize && e[i].n != 1);
        // 写不进日志的，路上的那封信也算在这一次里：先报了，信到了又要报一次。
        let lost = s.log.out().lost() && kid.hail == 0;
        if end.is_none() && !lost {
            return None;
        }
        Some(match () {
            _ if kid.asked > 0 => "waiting",
            // 给自己定了时间：和自己起的命令还没有完一样，到点接着做，做完再报。定着的时候派它的发过话的，回答这就交回去。
            _ if s.wake.is_some() && !kid.called => return None,
            _ if s.wake.is_some() => "scheduled",
            // 出错停下的，没有做完。旧版也认得这个词，还能给它发消息。
            _ if lost || end.is_some_and(|i| e[i].n > 1) => "aborted",
            _ => "done",
        })
    }

    /// 第 `k` 个报告一次：派它的会话里排一句，空闲的开一个回合，正忙的跟着下一次请求走。
    #[lean]
    fn report(&mut self, k: usize, why: &'static str, lp: &mut Loop) {
        let seen = self.over(self.kids[k].parent, self.picking);
        let kid = &mut self.kids[k];
        let s = &self.sessions[kid.at as usize];
        let e = s.log.entries().get(kid.told as usize..).unwrap_or_default();
        let line = log::spoken(e).map(|i| kid.told + i as u32);
        let end = e.iter().rposition(|e| e.kind == log::END).filter(|&i| e[i].n > 1).map(|i| kid.told + i as u32);
        let person = e.iter().any(|e| e.kind == log::USER && e.flags & (log::WOKE | log::CUT | log::PEER) == 0);
        let mut tail = fill(
            ",\"job\":\"j%\",\"title\":\"@\",\"report\":\"%\",\"agent\":true,\"session\":\"%\",\"ms\":%",
            &[N(kid.n as u64), S(&kid.title), S(why), S(&s.id), N(fmt::mono_ms() - kid.t0)],
        );
        tail += &spent(s, kid.told as usize, &s.route(&self.conf).model, &mut self.io);
        if kid.quiet {
            tail += ",\"quiet\":true";
        }
        let words = Words::Report(Box::new(Report { at: kid.at, line, end, why, user: kid.halt == Halt::User, person }));
        let again = matches!(why, "waiting" | "scheduled");
        (kid.told, kid.owed, kid.rests, kid.asked, kid.called) = (s.log.len() as u32, again, why == "waiting", 0, false);
        if !again {
            (kid.t0, kid.kept) = (fmt::mono_ms() - kid.t0, seen);
        }
        let (to, quiet) = (kid.parent as usize, kid.quiet);
        self.sessions[to].notes.push(Note { words, tail, quiet, kept: false });
        kick(lp, to, 0);
    }

    /// 排着的报告给模型看的全文：这时才从它自己的日志里读出来，一次一份。平常几 kB；它最后的回答有多长就临时占多少，写完就放。
    #[lean]
    pub(super) fn recital(&self, r: &Report, io: &mut [u8]) -> String {
        let s = &self.sessions[r.at as usize];
        // 它的日志在外面被截短了的，那一行没有了。
        let there = |k: &u32| (*k as usize) < s.log.len();
        let mut said = r.line.filter(there).map(|k| cell(&s.log, k as usize, "text", io)).unwrap_or_default();
        let mut notes = String::new();
        if r.user {
            notes += "The user stopped this.\n";
        }
        // 写不进日志的，结束的那一行也没有。
        if s.log.out().lost() || r.end.is_some() {
            let why = r.end.filter(there).map(|k| cell(&s.log, k as usize, "error", io)).filter(|w| !w.is_empty()).unwrap_or(NO_LOG.into());
            notes += &fill("The subagent stopped on an error: %\n", &[S(&why)]);
            soften(&mut notes, 0, "</subagent-report");
        }
        if r.person {
            notes += "The user also talked to this subagent during the task.\n";
        }
        if trim(&mut said, opt::AGENT_CHARS.get() as usize) {
            notes += &fill("The middle of this report was cut. % has all of it.\n", &[S(&s.dir.join("log.jsonl").to_string_lossy())]);
        }
        let (n, title) = self.kids.iter().find(|k| k.at == r.at).map_or((0, ""), |k| (k.n, &k.title));
        block(&fill("\"j%\"", &[N(n as u64)]), &fill("\"@\"", &[S(title)]), r.why, &notes, said)
    }

    /// 会话 `at` 要放开了：它的报告还排着、没有写进派它的会话的日志的，现在就读出来，放开以后没有地方读。
    #[cold]
    #[inline(never)]
    pub(super) fn read_out(&mut self, at: u32) {
        (0..self.sessions.len()).for_each(|i| self.read_in(i, Some(at)));
    }

    /// 会话 `i` 里排着的报告现在就读成字：`at` 是只读这一个子代理的。
    #[cold]
    #[inline(never)]
    pub(super) fn read_in(&mut self, i: usize, at: Option<u32>) {
        for k in 0..self.sessions[i].notes.len() {
            if let Words::Report(r) = &self.sessions[i].notes[k].words
                && at.is_none_or(|at| at == r.at)
            {
                self.sessions[i].notes[k].words = Words::Here(self.recital(r, &mut [0; log::NEAR]));
            }
        }
    }

    /// 排着的报告写进派它的会话 `i` 的日志。
    #[lean]
    pub(super) fn recite(&mut self, i: usize, r: &Report, tail: &str, sink: Sink) {
        let mut io = core::mem::take(&mut self.io);
        let text = self.recital(r, &mut io);
        self.io = io;
        self.push_user(i, &text, tail);
        sink(SessionId(i as u32), &Update::UserMessageChunk { text: &text });
        // 报告还排着的时候又叫起来过。
        if let Some(k) = self.kids.iter().position(|k| k.at == r.at && k.due) {
            self.sign(k);
        }
    }

    /// 第 `k` 个放开：它派的几个先停下、放开，再连它的会话一起关掉。人打开过的那种还开着，和别的会话一样。命令还没有收完、它派的还没有放开的
    /// 先不放，交回假的：收完了那一下再来（见 [`Core::mind`]），不然它的锁和套接字要拿到程序退出。人正看着它、看着它派的，也不放，见 [`Core::hold`]。
    #[lean]
    fn let_go(&mut self, k: usize, lp: &mut Loop) -> bool {
        let at = self.kids[k].at;
        if self.held.iter().any(|&low| self.over(at, low)) {
            return false;
        }
        // 单独打开过的，放开只是不再算谁派的，它自己不关，看着也不碍事：在这里等，关主会话的那一边就一直等下去。
        if self.kids[k].halt != Halt::Gone && !self.sessions[at as usize].opened && self.viewed.iter().any(#[cold] |&low| self.over(at, low)) {
            return false;
        }
        self.orphan(at, lp);
        let s = &self.sessions[at as usize];
        if s.opened {
            self.dismiss(at);
            return true;
        }
        let id = s.id.clone();
        let gone = self.release(&id, lp).is_ok();
        // 那一格换上了空的：建会话的代码是起来时才走的那一段，走过就放掉，别处也是。
        settled();
        gone
    }

    /// 会话 `at` 要关了：它派的几个都停下、放开。交回都放开了没有。
    #[lean]
    pub(super) fn orphan(&mut self, at: u32, lp: &mut Loop) -> bool {
        for k in 0..self.kids.len() {
            let Kid { parent, at: own, halt, .. } = self.kids[k];
            if parent == at && halt != Halt::Gone && !self.sessions[own as usize].opened {
                self.halt_kid(k, Halt::Gone, lp);
            }
        }
        while let Some(k) = self.kids.iter().position(|x| x.parent == at) {
            if !self.let_go(k, lp) {
                return false;
            }
        }
        true
    }

    /// 会话 `at` 不再是谁派出去的。
    #[lean]
    pub(super) fn dismiss(&mut self, at: u32) {
        if let Some(k) = self.kids.iter().position(|x| x.at == at) {
            self.kids.remove(k);
            self.kids.shrink_to_fit();
        }
    }

    /// 会话 `i` 早先派的第 `n` 个（会话是 `at`）又要做事了。日志改得让它是 `i` 自己、派 `i` 的那几层里的哪一个的，不算：谁派谁不能绕成一圈。
    #[lean]
    pub(super) fn enroll(&mut self, i: usize, at: u32, n: u32, title: &str) -> bool {
        let free = !self.over(at, i as u32);
        if free {
            self.kids.push(Kid::new(i as u32, at, n, title));
        }
        free
    }

    /// 会话 `s` 派出去的都停下，交回有没有在做的。它自己也是一个子代理的，也算停下了：照人停的报告。
    #[lean]
    pub(super) fn part(&mut self, s: SessionId, lp: &mut Loop) -> bool {
        let me = self.kids.iter_mut().find(|k| k.at == s.0);
        let sub = me.is_some();
        // 它自己歇着的（人打断了、在等回话）也算停下了一个，已经做完的不算。歇着的不会再有别的事，自己叫一声，马上报告。
        let me = me.filter(|k| k.halt == Halt::No && k.works_for(k.parent as usize));
        let mut any = me.is_some();
        if let Some(kid) = me {
            kid.end(Halt::User);
            lp.timer(0, super::K_KICK | s.0);
        }
        for k in 0..self.kids.len() {
            let kid = &mut self.kids[k];
            if kid.works_for(s.0 as usize) && kid.halt == Halt::No {
                any = true;
                kid.quiet = true;
                self.halt_kid(k, if sub { Halt::Gone } else { Halt::User }, lp);
            }
        }
        any
    }

    /// 停下第 `k` 个，连它派的、它的后台命令、它的定时。
    #[cold]
    pub(super) fn halt_kid(&mut self, k: usize, how: Halt, lp: &mut Loop) {
        let kid = &mut self.kids[k];
        kid.end(how);
        let at = kid.at;
        // 只有人停的才记：别的是跟着派它的一起没了的，或者派它的自己停的。
        if how == Halt::User {
            self.sessions[at as usize].stilled();
        }
        self.wind_down(SessionId(at), lp);
        self.unwake(at as usize, false);
        // 停好了要看一遍。
        lp.timer(0, super::K_KICK | at);
    }

    /// 会话 `i` 的模型自己停下第 `n` 号，子代理、后台命令都行：报告不叫醒它。交回有没有这么一个还没有做完的。
    #[lean]
    pub(super) fn call_off(&mut self, i: usize, n: u32, lp: &mut Loop) -> bool {
        if let Some(j) = self.jobs.iter_mut().find(|j| j.session as usize == i && j.n == n) {
            j.quiet = true;
            j.stop(Why::Stopped);
            // 同 [`Core::stop_jobs`]：收尾留到下一次事件。
            lp.timer(0, super::K_LIMIT | j.pid());
            return true;
        }
        let k = self.kids.iter().position(|k| k.works_for(i) && k.n == n && k.halt == Halt::No);
        if let Some(k) = k {
            self.kids[k].quiet = true;
            self.halt_kid(k, Halt::Model, lp);
        }
        k.is_some()
    }

    /// 会话 `i` 的一段撤掉了，里面派出去的几个（`gone`）停下，不报。那一行还没来得及写的，也是这一段里叫起来的。
    #[lean]
    pub(super) fn recant(&mut self, i: usize, gone: &[u32], lp: &mut Loop) {
        for k in 0..self.kids.len() {
            if self.kids[k].parent as usize == i && (self.kids[k].due || self.kids[k].hail > 0 || gone.contains(&self.kids[k].n)) {
                self.halt_kid(k, Halt::Gone, lp);
            }
        }
    }

    /// 会话 `i` 派过的第 `n` 个：会话编号、标题、停下了没有。
    #[lean]
    pub(super) fn sent(&mut self, i: usize, n: u32) -> Option<(String, String, bool)> {
        let log = &self.sessions[i].log;
        let own = log.own();
        let at = own + log.entries()[own..].iter().rposition(|e| e.agent() == Some(n))?;
        let mut raw = Vec::new();
        log.value(at, "said", &mut self.io, &mut raw);
        let raw = String::from_utf8(raw).ok()?;
        let [mut id, mut title] = [const { String::new() }; 2];
        let get = #[cold] |key| json::get(&raw, &["fields", key]);
        get("session")?.unescape_into(&mut id);
        get("title")?.unescape_into(&mut title);
        // 停下的那一份可能还没有写进日志。
        let halted = self.kids.iter().any(|k| k.parent as usize == i && k.n == n && k.halt != Halt::No);
        let its = |e: &log::Entry| e.kind == log::USER && e.flags & log::AGENT == log::AGENT && (e.n >> prompt::FACTS) as u32 == n;
        let last = log.entries()[own..].iter().rposition(its).map(|at| cell(log, own + at, "report", &mut self.io));
        Some((id, title, halted || last.is_some_and(|w| w == "stopped")))
    }

    /// 会话 `i` 给它派的第 `n` 个发了话，信已经放好：已经放开的重新打开，看到这封信以前不再放开。欠不欠报告等它收到信再说（见 [`Core::owe`]）。
    #[lean]
    pub(super) fn rouse(&mut self, i: usize, n: u32, lp: &mut Loop) -> bool {
        let k = match self.kids.iter().position(|k| k.parent as usize == i && k.n == n) {
            Some(k) => k,
            None => {
                let Some((id, title, false)) = self.sent(i, n) else { return false };
                // 只问一句的派不出新的，以前派的还叫得起来：和从前一样，照这一条命令给的。
                self.mine = self.sessions[i].mine;
                let Ok(at) = self.revive(&id, lp) else { return false };
                settled();
                if !self.enroll(i, at.0, n, &title) {
                    return false;
                }
                self.kids.len() - 1
            }
        };
        self.kids[k].hail = self.sessions[self.kids[k].at as usize].look(false, None);
        true
    }

    /// 子代理的会话 `i` 看完了第 `looked` 次收件目录（没有看全的是 `None`，过一会儿还要看），`told` 是里面有派它的会话说的话：做完了的又欠一份
    /// 报告。收到信才算，不看那边的命令说没说过：信一放好它就能开始做，做得快的，那边还没来得及说，它已经报完了。
    #[lean]
    pub(super) fn owe(&mut self, i: usize, told: bool, looked: Option<u32>) {
        let mut k = self.kids.iter().position(|k| k.at as usize == i);
        // 报完放开了的，人还开着它。
        if k.is_none() && told {
            let boss = self.sessions[i].origin().and_then(|o| {
                Some((self.sessions.iter().position(|s| s.id == o.parent)?, number(&o.job)?))
            });
            if let Some((to, n)) = boss
                && let Some((_, title, false)) = self.sent(to, n)
                && self.enroll(to, i as u32, n, &title)
            {
                k = Some(self.kids.len() - 1);
            }
        }
        let (Some(kid), s) = (k.map(|k| &mut self.kids[k]), &mut self.sessions[i]) else { return };
        if looked.is_some_and(|n| n >= kid.hail) {
            kid.hail = 0;
        }
        if told {
            kid.asked = 0;
            if kid.owed {
                kid.called |= kid.slept || s.wake.is_some();
            } else {
                kid.hire();
            }
        } else if looked.is_some() && kid.owed && matches!(s.st, St::Idle) && s.notes.is_empty() && !s.log.entries()[s.log.own()..].iter().any(|e| matches!(e.kind, log::USER | log::END)) {
            // 看全了，任务不在里面（读不了、被删了）：它没有事可做，照出错停下的报。
            let _ = s.log.append(&mut self.pen, &mut meter(), &mut |o| log::end(o, "error", Some("cannot read the task")));
        }
    }

    /// 会话 `i` 要给 `to` 发话，`to` 是派它的（`parent`）、它派的（`j3`）：是哪个会话，或者为什么发不成，写成回答里的几格；是别的会话的是空的。
    #[lean]
    pub(super) fn kin(&mut self, i: usize, to: &str) -> String {
        if to == "parent" {
            let Some(o) = self.sessions[i].origin() else { return ",\"why\":\"no-parent\"".into() };
            // 这一轮说完，报的是在等回话。先记上：信一放好，那边就能回。没有发成的再减掉，见 [`Core::unsent`]。
            self.kids.iter_mut().filter(|k| k.at as usize == i).for_each(|k| k.asked += 1);
            return fill(",\"id\":\"@\",\"job\":\"@\"", &[S(&o.parent), S(&o.job)]);
        }
        let Some(n) = number(to) else { return String::new() };
        match self.sent(i, n) {
            None => ",\"why\":\"not-yours\"".into(),
            Some((_, _, true)) => ",\"why\":\"stopped\"".into(),
            Some((id, ..)) => {
                // 没有开着的，先看打不打得开：开在另一个窗口里的，信在那边读了、做了，这边等不到报告，所以不送。
                if !self.sessions.iter().any(|s| s.id == id)
                    && let Err(e) = Log::begin(&self.session_dir(&id).join("log.jsonl"))
                {
                    return fill(",\"why\":\"%\"", &[S(if e.kind() == ErrorKind::WouldBlock { "open" } else { "shut" })]);
                }
                let busy = self.kids.iter().any(|k| k.works_for(i) && k.n == n && !self.dozes(k));
                fill(",\"id\":\"@\",\"busy\":%", &[S(&id), S(if busy { "true" } else { "false" })])
            }
        }
    }

    /// 会话 `i` 给派它的会话的信没有发成：不算发过。
    #[cold]
    pub(super) fn unsent(&mut self, i: usize) {
        self.kids.iter_mut().filter(|k| k.at as usize == i).for_each(|k| k.asked = k.asked.saturating_sub(1));
    }

    /// 会话 `i` 派的里还没有做完的几个，派出它的那一行在要换掉的前 `upto` 行里：压缩以后再告诉模型一遍（见 `session/fold.rs` 的 `active`）。
    /// `off` 见 [`Session::off`]：叫不了 `jobs` 的，不说怎么停。
    #[lean]
    pub(super) fn going(&self, i: usize, upto: u32, off: u32, out: &mut String) {
        let e = &self.sessions[i].log.entries()[..upto as usize];
        let mute = preset::denied(off, "jobs") || preset::denied(off, "shell");
        for k in self.kids.iter().filter(|k| k.works_for(i) && k.halt == Halt::No && e.iter().any(|e| e.agent() == Some(k.n))) {
            let form = "<active-subagent job=\"j%\" title=%>\nWhen it finishes, its report arrives as a message. Its log is %.%\n</active-subagent>\n";
            let log = self.sessions[k.at as usize].dir.join("log.jsonl");
            let stop = if mute { String::new() } else { fill(prompt::word(prompt::word::STOP), &[N(k.n as u64)]) };
            *out += &fill(form, &[N(k.n as u64), S(&escape(&fill("\"@\"", &[S(&k.title)]))), S(&log.to_string_lossy()), S(&stop)]);
        }
    }

    /// 会话 `i` 起的、派的里，照日志看不出现在怎样的几个：`j5=queued j1=done `，同一个的照前面的。已经完了、回报还等着跟下一次请求走的（命令里问的时候，那一次还没有
    /// 来），排着还没有轮到的，人打断了的，在做的，给自己定了时间的。几点接着做、做什么写进 `more`：`,"j3":", continues at …"`。
    #[lean]
    pub(super) fn now(&self, i: usize, more: &mut String) -> String {
        let mut out = String::new();
        let mut add = |n: u32, how: &str| out += &fill("j%=% ", &[N(n as u64), S(how)]);
        // 又叫起来的，照它现在的：写在排着的回报前面。
        for k in self.kids.iter().filter(|k| k.works_for(i)) {
            let s = &self.sessions[k.at as usize];
            if !k.go && s.roused() {
                add(k.n, "queued");
            } else if !self.dozes(k) {
                add(k.n, if self.doing(k).0 == Doing::Interrupted { "interrupted" } else { "running" });
            } else if let Some(w) = &s.wake {
                add(k.n, "scheduled");
                *more += &fill(",\"j%\":\"@\"", &[N(k.n as u64), S(&w.next())]);
            }
        }
        for note in &self.sessions[i].notes {
            let Some(n) = note.job() else { continue };
            let raw = join(&["{\"k\":0", &note.tail, "}"]);
            let get = #[cold] |key| json::get(&raw, &[key]).and_then(#[cold] |v| v.as_str_raw());
            add(n, get("report").or(get("reason")).unwrap_or_default());
        }
        out
    }

    /// 会话 `i` 是子代理（或者说了至多几次），这一轮已经请求了 `agents.steps` 次（或者说好的那几次）：说出来，这一轮到此为止。
    #[lean]
    pub(super) fn tired(&self, i: usize) -> Option<String> {
        let s = &self.sessions[i];
        let most = s.single.unwrap_or_else(|| opt::AGENT_STEPS.get()) as usize;
        let turn = s.log.entries()[s.log.own()..].iter().rev().take_while(|e| e.kind != log::END);
        // 说到一半断了、又接着要的不算一次：只数后面有结果的。
        let (mut n, mut after) = (0, log::END);
        for e in turn {
            n += (e.kind == log::ASSISTANT && after == log::TOOL) as usize;
            after = e.kind;
        }
        ((s.sub || s.single.is_some()) && most > 0 && n >= most).then(|| fill(TIRED, &[N(most as u64)]))
    }
}
