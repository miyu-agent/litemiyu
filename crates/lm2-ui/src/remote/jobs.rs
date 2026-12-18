//! 后台命令和子代理给手机应用（2026-12-04 帮手五十二，手机应用的约定「核心经 ACP 补的几样（三续）」第十一节）：列表、列表的
//! 通知、输出。终端的后台面板、子代理状态行照任务表（`lm2_core::jobs::Jobs`）和自己记下的推送画；任务表里不记命令本身、退出码、
//! 墙上的时刻，这几样终端从时间线上取，ACP 这一头照会话日志读（[`Scan`]：放到后台的那一步的调用参数、结果，写进日志的回报），
//! 在不在跑、跑了多久照任务表（[`Live`]）。字照终端那一份（`texts.jobs`）。
//!
//! 只有 Android 的程序（和本机的单元测试）用它；ACP 那一层（`lm2` 的 `cli/acp/jobs.rs`）是薄壳：读日志交给 [`Scan`]，拼好的发出去。

use lm2_core::jobs::Listed;
use lm2_core::record::read::{Kind, Record};

use super::usage::Words;
use super::wire::obj;
use crate::json::Value;

mod output;
pub use output::{OUTPUT_DEFAULT, OUTPUT_MAX, agent_output, command_output, max_bytes};

mod tree;
pub use tree::tree;

/// 「全部停下」（约定第十一节 `stop_all`）里停后台命令、子代理的那一段：和终端 `/stop` 是同一段（ST-1，`core::stop_running`），
/// 交回停了的后台命令、子代理各几条。
pub fn stop_running(jobs: &lm2_core::jobs::Jobs) -> (u64, u64) {
    let mut agents = 0u64;
    let stopped = crate::core::stop_running(
        jobs,
        |job| jobs.agent_link(job).is_some(),
        |agent| agents += u64::from(agent),
    );
    (stopped as u64 - agents, agents)
}

/// 结束了的最多列几个（在跑的全列）：再早的只报个数。
pub const ENDED: usize = 50;

/// 一个任务是怎么结束的（日志里的回报那一条）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ending {
    pub reason: String,
    pub exit: Option<i64>,
    pub signal: Option<i64>,
    /// 后台命令跑了多久（回报里记的）。
    pub ms: Option<u64>,
    /// 回报写进日志的时刻（毫秒）。
    pub at: Option<u64>,
}

/// 日志里派过的一个任务。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub job: String,
    pub agent: bool,
    /// 派它时的 `description`（子代理是它的名字）。
    pub title: String,
    /// 后台命令的命令本身。
    pub command: Option<String>,
    /// 子代理的会话、是不是 fork 出来的。
    pub session: Option<String>,
    pub fork: bool,
    /// 派出去的时刻（毫秒）。
    pub at: Option<u64>,
    pub end: Option<Ending>,
}

/// 照会话日志一行行记下的：读到第几行（下一次从这一行接着读，日志只往后加），派过的任务，还没出结果的 `shell` 调用（调用编号、
/// 命令、`description`；出了结果就放掉，前台命令不越攒越多）。
#[derive(Clone, Debug, Default)]
pub struct Scan {
    pub lines: usize,
    seen: Vec<Seen>,
    open: Vec<(String, String, String)>,
}

impl Scan {
    /// 轻读（`Record::parse` 的 `light`）的这一行要不要整条再读一遍：回答里有 `shell` 调用的（命令在调用的参数里）。
    #[must_use]
    pub fn wants_args(rec: &Record) -> bool {
        rec.kind == Kind::Assistant && rec.calls.iter().any(|c| c.name == "shell")
    }

    /// 读一行：回答里的 `shell` 调用记下命令；放到后台、派子代理的那一步的结果记一个任务；回报记它怎么结束的。
    pub fn feed(&mut self, rec: &Record) {
        match rec.kind {
            Kind::Assistant => {
                for call in rec.calls.iter().filter(|c| c.name == "shell") {
                    self.open.retain(|o| o.0 != call.id);
                    let command = command_of(&call.args);
                    let title = lm2_core::tools::description(&call.args);
                    self.open.push((call.id.clone(), command, title));
                }
            }
            Kind::Tool => {
                let shell = self.open.iter().position(|o| o.0 == rec.id);
                let shell = shell.map(|at| self.open.remove(at));
                let Some(said) = &rec.said else {
                    return;
                };
                let field = |name: &str| {
                    (said.fields.iter())
                        .find(|(k, _)| k == name)
                        .map(|(_, v)| v.clone())
                };
                self.started(&said.key, &field, shell, rec.at);
            }
            // 经命令派的子代理（`tool agent`，CT-5 的内层调用，AD-104）：同原生那一步的结果认。
            Kind::Inner => {
                let Some(said) = &rec.said else {
                    return;
                };
                let field = |name: &str| {
                    (said.fields.iter())
                        .find(|(k, _)| k == name)
                        .map(|(_, v)| v.clone())
                };
                self.started(&said.key, &field, None, rec.at);
            }
            Kind::User => {
                if let Some(note) = rec.job.as_ref().filter(|n| n.report != "lines") {
                    let end = Ending {
                        reason: note.report.clone(),
                        exit: note.exit,
                        signal: note.signal,
                        ms: note.ms,
                        at: rec.at,
                    };
                    match self.seen.iter_mut().find(|s| s.job == note.job) {
                        Some(seen) => seen.end = Some(end),
                        None => self.seen.push(Seen {
                            job: note.job.clone(),
                            agent: note.agent,
                            session: note.agent.then(|| note.session.clone()),
                            end: Some(end),
                            ..Seen::default()
                        }),
                    }
                }
            }
            _ => {}
        }
    }

    /// 派出去的那一步刚跑完、结果还没写进日志（ACP 那一层在 `StepDone` 时交来：调用编号、给人看的那一句的代号和几格、这一刻）。
    /// 命令照已经读到的那次调用的参数。
    pub fn dispatched(
        &mut self,
        call: &str,
        key: &str,
        field: &dyn Fn(&str) -> Option<String>,
        at: u64,
    ) {
        let shell = self.open.iter().find(|o| o.0 == call).cloned();
        self.started(key, field, shell, Some(at));
    }

    fn started(
        &mut self,
        key: &str,
        field: &dyn Fn(&str) -> Option<String>,
        shell: Option<(String, String, String)>,
        at: Option<u64>,
    ) {
        let Some(job) = field("job") else {
            return;
        };
        let seen = match key {
            "agent/started" => Seen {
                agent: true,
                title: field("title").unwrap_or_default(),
                session: field("session"),
                fork: field("fork").is_some(),
                ..Seen::default()
            },
            "shell/background" | "shell/moved" => {
                let (command, title) = shell.map(|s| (Some(s.1), s.2)).unwrap_or_default();
                Seen {
                    title,
                    command: command.filter(|c| !c.is_empty()),
                    ..Seen::default()
                }
            }
            _ => return,
        };
        match self.seen.iter_mut().find(|s| s.job == job) {
            // 先交来过（结果还没写进日志时）：日志里读到的只补没有的几格。
            Some(old) => {
                old.at = old.at.or(at);
                old.command = old.command.take().or(seen.command);
                old.session = old.session.take().or(seen.session);
                if old.title.is_empty() {
                    old.title = seen.title;
                }
            }
            None => self.seen.push(Seen { job, at, ..seen }),
        }
    }

    /// 记下的任务。
    #[must_use]
    pub fn seen(&self) -> &[Seen] {
        &self.seen
    }
}

/// `shell` 调用参数里的命令；读不懂的是空字。
fn command_of(args: &str) -> String {
    let parsed = crate::json::from_str::<Value>(args).unwrap_or(Value::Null);
    parsed["command"].as_str().unwrap_or_default().to_owned()
}

/// 在跑的子代理这会儿的样子，照它的日志读：最近的回答、是不是这一轮说的、这一轮完没完（`lm2_core::jobs::peek`），这一步在调的
/// 几件工具（`doing`，`lm2_core::jobs::doing`；主线 XM-1 起核心的 `Peek` 不再读这一样，改由内存里的 `Pulse` 记）。另照内存里的
/// `Pulse`（主线 XM-1，同父会话的 `jobs` 工具写的那两句）记在等模型回答等了多久、父会话的留言几条没读（[`Peek::pulsed`]）。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Peek {
    pub reply: Option<String>,
    pub this_turn: bool,
    pub working: bool,
    pub doing: Vec<String>,
    /// 这一刻在等模型回答：从发出这一次请求（出错再来的照头一次）到现在多少毫秒。没在等的是 `None`。
    pub asking: Option<u64>,
    /// 父会话给它的留言（连派它时的交代）还有几条没被哪一次请求带上；人往子代理说的话不算。不知道的（没有它的现场）是 `None`。
    pub unread: Option<u64>,
}

impl Peek {
    /// 核心读的 `peek`，加上 `doing`（ACP 那头照同一份日志读）。
    #[must_use]
    pub fn of(peek: lm2_core::jobs::Peek, doing: Vec<String>) -> Peek {
        Peek {
            reply: peek.reply,
            this_turn: peek.this_turn,
            working: peek.working,
            doing,
            asking: None,
            unread: None,
        }
    }

    /// 接上它这一刻的 `Pulse`（2026-12-10 帮手一百三十八）。
    #[must_use]
    pub fn pulsed(mut self, now: &lm2_core::jobs::Now) -> Peek {
        let ms = |d: std::time::Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
        self.asking = now.asking.map(ms);
        self.unread = Some(now.unread as u64);
        self
    }
}

/// 这一刻任务表里的：列出来的（在跑的全部和最近结束的几个）、一个编号在不在跑（`Jobs::known`）、在跑的子代理这会儿的样子。
pub struct Live<'a> {
    pub listed: &'a [Listed],
    pub known: &'a dyn Fn(&str) -> Option<bool>,
    pub peek: &'a dyn Fn(&str) -> Option<Peek>,
    /// 在跑的子代理在做什么（第十五节，`agents.rs` 的 `Track::shown`）：`activity` 多的几格、状态行那一列的字；这一次运行里没有
    /// 现场的事的是 `None`。
    pub doing: &'a dyn Fn(&str) -> Option<(Value, String)>,
    /// 子会话编号是这个的子代理现在能不能往里说话（`agents/say`，2026-12-07 帮手一百二十）。
    pub talkable: &'a dyn Fn(&str) -> bool,
    /// 这一刻（毫秒）。
    pub now: u64,
}

/// 整份列表（约定第十一节「整份列表」，不带 `sessionId`，由调的一方补）。
#[must_use]
pub fn snapshot(words: &Words, scan: &Scan, live: &Live<'_>) -> Value {
    let mut rows: Vec<Seen> = scan.seen.clone();
    for listed in live.listed {
        if !rows.iter().any(|s| s.job == listed.job) {
            rows.push(Seen {
                job: listed.job.clone(),
                agent: listed.what == "agent",
                title: listed.title.clone(),
                at: Some(live.now.saturating_sub(listed.took_ms)),
                ..Seen::default()
            });
        }
    }
    rows.sort_by(|a, b| order(&a.job, &b.job));
    let running = |s: &Seen| (live.known)(&s.job) == Some(true);
    let ended = rows.iter().filter(|s| !running(s)).count();
    let omitted = ended.saturating_sub(ENDED);
    let mut skip = omitted;
    let (mut commands, mut agents) = (0u64, 0u64);
    let mut items = Vec::new();
    for seen in &rows {
        let on = running(seen);
        if !on && skip > 0 {
            skip -= 1;
            continue;
        }
        if on {
            *(if seen.agent {
                &mut agents
            } else {
                &mut commands
            }) += 1;
        }
        let listed = live.listed.iter().find(|l| l.job == seen.job);
        items.push(item(words, seen, on, listed, live));
    }
    obj([
        (
            "running",
            obj([("commands", commands.into()), ("agents", agents.into())]),
        ),
        ("jobs", Value::Array(items)),
        ("omitted", (omitted as u64).into()),
    ])
}

/// 一项（约定第十一节「列表里的一项」）。
fn item(words: &Words, seen: &Seen, on: bool, listed: Option<&Listed>, live: &Live<'_>) -> Value {
    let end = match (on, &seen.end, listed.and_then(|l| l.ended)) {
        (true, ..) => None,
        (false, Some(end), _) => Some(end.clone()),
        (false, None, Some(reason)) => Some(Ending {
            reason: reason.to_owned(),
            ..Ending::default()
        }),
        // 表里、日志里都没有结束的样子（极少：回报正在写）：照上次退出时停的写。
        (false, None, None) => Some(Ending {
            reason: "aborted".to_owned(),
            ..Ending::default()
        }),
    };
    let started = seen.at.unwrap_or(live.now);
    let took = match (&end, listed) {
        (None, Some(l)) => l.took_ms,
        (None, None) => live.now.saturating_sub(started),
        (Some(_), Some(l)) if l.ended.is_some() => l.took_ms,
        (Some(e), _) => {
            e.ms.or(e.at.map(|at| at.saturating_sub(started)))
                .unwrap_or(0)
        }
    };
    let ended_at = end.as_ref().map(|e| e.at.unwrap_or(started + took));
    let state = state(seen.agent, end.as_ref());
    let mut out = obj([
        ("job", seen.job.as_str().into()),
        ("kind", if seen.agent { "agent" } else { "command" }.into()),
        ("title", seen.title.as_str().into()),
        (
            "command",
            seen.command.as_deref().map_or(Value::Null, Into::into),
        ),
        ("state", state.into()),
        (
            "reason",
            end.as_ref()
                .map_or(Value::Null, |e| e.reason.as_str().into()),
        ),
        (
            "exitCode",
            end.as_ref()
                .and_then(|e| e.exit)
                .map_or(Value::Null, Into::into),
        ),
        (
            "signal",
            end.as_ref()
                .and_then(|e| e.signal)
                .map_or(Value::Null, Into::into),
        ),
        ("startedAt", started.into()),
        ("endedAt", ended_at.map_or(Value::Null, Into::into)),
        ("tookMs", took.into()),
        ("label", label(words, end.as_ref(), took).into()),
    ]);
    if seen.agent
        && let Some(map) = out.as_object_mut()
    {
        let session = seen.session.as_deref().map_or(Value::Null, Into::into);
        map.insert("session".into(), session);
        map.insert("fork".into(), seen.fork.into());
        let talkable = seen.session.as_deref().is_some_and(|s| (live.talkable)(s));
        map.insert("talkable".into(), talkable.into());
        let doing = if on { (live.doing)(&seen.job) } else { None };
        let status = match (on, &doing) {
            (true, Some((_, text))) => text.clone(),
            (true, None) => String::new(),
            (false, _) => {
                let done = state == "done";
                super::agents::ended_text(words, done, &label(words, end.as_ref(), took))
            }
        };
        map.insert("status".into(), status.into());
        if on {
            let peek = (live.peek)(&seen.job).unwrap_or_default();
            let mut shown = activity(&peek);
            if let (Some((Value::Object(more), _)), Some(into)) = (doing, shown.as_object_mut()) {
                into.extend(more);
            }
            map.insert("activity".into(), shown);
        }
    }
    out
}

/// `{"working", "tools"}`：子代理这一轮还没完、这一步在调的几件工具；另有 `askingMs`（这一刻在等模型回答，等了多少毫秒；没在等的
/// 不带）、`unread`（父会话的留言几条没读，0 是都读了；不知道的不带）。
fn activity(peek: &Peek) -> Value {
    let tools = peek.doing.iter().map(|t| t.as_str().into()).collect();
    let mut out = obj([
        ("working", peek.working.into()),
        ("tools", Value::Array(tools)),
    ]);
    if let Some(map) = out.as_object_mut() {
        if let Some(ms) = peek.asking {
            map.insert("askingMs".into(), ms.into());
        }
        if let Some(unread) = peek.unread {
            map.insert("unread".into(), unread.into());
        }
    }
    out
}

/// `running`、`done`、`failed`、`stopped`（约定第十一节）。
fn state(agent: bool, end: Option<&Ending>) -> &'static str {
    let Some(end) = end else {
        return "running";
    };
    match (end.reason.as_str(), end.exit, end.signal) {
        ("done", ..) if agent => "done",
        ("exited", Some(0), None) => "done",
        ("exited", ..) => "failed",
        _ => "stopped",
    }
}

/// 终端后台面板那一行后面写的状态（同 `ui/jobs_panel.rs` 的 `state`，照同一份字）。
fn label(words: &Words, end: Option<&Ending>, took: u64) -> String {
    let texts = &words.texts().jobs;
    let elapsed = crate::meter::clock(took / 1000);
    let Some(end) = end else {
        return texts.running.replace("{elapsed}", &elapsed);
    };
    match (end.reason.as_str(), end.exit, end.signal) {
        ("exited", Some(0), _) | ("done", ..) => texts.done.replace("{elapsed}", &elapsed),
        ("exited", _, Some(signal)) => texts.killed.replace("{signal}", &signal.to_string()),
        ("exited", code, None) => texts
            .failed
            .replace("{code}", &code.map_or_else(String::new, |c| c.to_string())),
        ("undone", ..) => texts.undone.clone(),
        ("restarted" | "aborted", ..) => texts.restarted.clone(),
        ("timed_out", ..) => texts.timed_out.clone(),
        ("too_large", ..) => texts.too_large.clone(),
        ("too_chatty", ..) => texts.too_chatty.clone(),
        _ => texts.stopped.clone(),
    }
}

/// 停一个、取输出时没有这一条、已经结束了：终端停一个找不到时说的那一句（「任务已结束」）。
#[must_use]
pub fn already_ended(words: &Words) -> &str {
    &words.texts().jobs.already_ended
}

/// 编号的先后：`j2` 在 `j10` 前面（照每一段的数比，同任务表 `render::job_order`）。
fn order(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |s: &str| -> Vec<u64> {
        s.trim_start_matches('j')
            .split('.')
            .map(|p| p.parse().unwrap_or(u64::MAX))
            .collect()
    };
    parts(a).cmp(&parts(b)).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests;
