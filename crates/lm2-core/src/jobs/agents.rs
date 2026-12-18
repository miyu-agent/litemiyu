//! 子代理在后台任务表里（阶段 3 P1，照 litemiyu `02f0b081` 的 `lm-engine/src/session/jobs/query.rs`、`stop.rs`、`peek.rs`，内核
//! `assemble/jobs.rs` 的 `subagent`）：派出去的子代理和后台命令同一串编号、同一张表；`jobs list` 写 `agent`，`output` 读它最近的
//! 回答（还在跑的另写它这一步在调哪几件工具），`stop` 停下子会话、交一份 `stopped` 的回报（正文是它这一轮最后的回答）。
//!
//! 子会话自己的回报（[`Jobs::agent_reported`]）由会话那一头照 [`crate::agents::Duty`] 算好交进来：照旧程序的字拼成一块、当一句
//! 别处来的话写进父会话的日志，再告诉父会话那一头（[`super::What::Agent`]）。

use std::sync::Arc;
use std::time::Instant;

use lm2_json::Writer;

use super::render::fill;
use super::{Entry, JobError, Jobs, Notice, What};
use crate::store::Log;

macro_rules! job_text {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/core/jobs/",
            $path
        ))
    };
}

/// 表里的一个子代理：子会话的编号、它的日志（停它时照它取这一轮最后的回答、`jobs output` 读它），停它的口子。
pub struct AgentLink {
    pub session: String,
    /// 它的日志：醒着的是开着的那一份，报完了歇下的照盘上现读一份、用完就放（2026-11-28 帮手七十五）。读不了的没有。
    pub log: Box<dyn Fn() -> Option<Arc<Log>> + Send + Sync>,
    /// 停下子会话（打断这一轮，连它派的一起停，以后不再报）：会话那一头给的。
    pub stop: Box<dyn Fn() + Send + Sync>,
    /// 父会话给它留言（`send_message` 写它的编号）：写进它的日志、叫醒它；它已经停下的交回假。
    pub tell: Box<dyn Fn(&str) -> bool + Send + Sync>,
    /// 它这一刻在做什么（XM-1）：跑它的那一头照回合交出的事记，`jobs`、`send_message` 照它写。
    pub pulse: Arc<super::Pulse>,
}

/// 一份回报（同旧程序 `child.reported` 的几格）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// `done`、`waiting`（CT-3：这一轮给父会话留了言、等它回复，还欠着回报）、`scheduled`（CT-4c：定了下一次醒来，还欠着回报）、
    /// `stopped`、`undone`、`aborted`。
    pub reason: &'static str,
    /// 那一轮最后的回答（截过头尾的）；一个字都没说的是空的。
    pub text: String,
    pub truncated: bool,
    /// 欠着的这几轮里人插过话。
    pub person: bool,
    /// 她自己用 `jobs` 停的（不叫醒她）。
    pub by_model: bool,
}

impl Jobs {
    /// 领一个编号给要派的子代理（子会话的 `meta.json`、它自己的编号前缀照它）：会话停下了的领不到。
    pub fn reserve(&self) -> Option<String> {
        let mut state = self.state();
        (!state.closed).then(|| self.next_id(&mut state))
    }

    /// 派出去的子代理登记进表（编号是 [`Jobs::reserve`] 领的）：派它的那次调用的结果落盘以前它报回来的先扣下。
    pub fn add_agent(&self, id: &str, title: &str, call: &str, link: AgentLink) {
        let mut state = self.state();
        state.entries.push(Entry {
            id: id.to_owned(),
            title: title.to_owned(),
            call: call.to_owned(),
            started: Instant::now(),
            ended: None,
            control: None,
            batches: Vec::new(),
            chatty: false,
            line: None,
            hidden: false,
            agent: Some(Arc::new(link)),
            was_agent: None,
        });
        state.unlanded.push(call.to_owned());
        drop(state);
        self.recount();
    }

    /// 子代理照它自己的那一轮报回来（`done`、`waiting`、`scheduled`、`aborted`）：这一份记下、交出去。已经停了的不再报。父会话又
    /// 发话叫醒了它（阶段 3 P3）、到点它自己醒来（CT-4c），它再报的照样收。`waiting`、`scheduled` 的表里同 `done` 照报完了算（不在跑：`ask`、父会话不干等它），父会话回了话照样叫得醒
    /// （[`Jobs::agent_resumed`]）。
    pub fn agent_reported(&self, job: &str, report: &Report) {
        let found = {
            let mut state = self.state();
            let Some(entry) = state.entries.iter_mut().find(|e| e.id == job) else {
                return;
            };
            if matches!(entry.ended, Some((r, _)) if !reported(r)) {
                return;
            }
            entry.ended = Some((report.reason, entry.started.elapsed()));
            let found = (
                entry.title.clone(),
                entry.call.clone(),
                entry.hidden,
                agent_session(entry),
            );
            state.reporting += 1;
            found
        };
        let (title, call, hidden, session) = found;
        self.hand_agent(job, (&title, &call, hidden, &session), report);
        self.handed();
        self.recount();
    }

    /// 停一个子代理（人停的、她用 `jobs` 停的、撤销停的、会话停下停的）：停下子会话，交一份回报（正文是它这一轮最后的回答）。
    pub(super) fn stop_agent(
        &self,
        job: &str,
        reason: &'static str,
        by_model: bool,
    ) -> Result<(), JobError> {
        let (link, title, call, hidden) = {
            let mut state = self.state();
            let entry = state
                .entries
                .iter_mut()
                .find(|e| e.id == job)
                .ok_or(JobError::Unknown)?;
            let link = entry.agent.clone().ok_or(JobError::Unknown)?;
            // 报了 `scheduled` 的（CT-4c）还定着下一次醒来，照在跑的停：停下子会话、定时一起取消。
            if entry.ended.is_some() && !scheduled(entry) {
                return Err(JobError::Ended);
            }
            entry.ended = Some((reason, entry.started.elapsed()));
            if reason == "undone" {
                entry.hidden = true;
            }
            let found = (link, entry.title.clone(), entry.call.clone(), entry.hidden);
            state.reporting += 1;
            found
        };
        (link.stop)();
        let peek = (link.log)().map(|log| peek(&log)).unwrap_or_default();
        let (text, truncated) = match peek.this_turn {
            true => crate::agents::cut(&peek.reply.unwrap_or_default()),
            false => (String::new(), false),
        };
        let report = Report {
            reason,
            text,
            truncated,
            person: false,
            by_model,
        };
        self.hand_agent(job, (&title, &call, hidden, &link.session), &report);
        self.handed();
        self.recount();
        Ok(())
    }

    /// 拼好回报的那一块、写进日志（派它的那次调用的结果还没落盘的先扣下）、告诉会话那一头。
    fn hand_agent(
        &self,
        job: &str,
        (title, call, hidden, session): (&str, &str, bool, &str),
        report: &Report,
    ) {
        let wakes = match report.reason {
            "stopped" => !report.by_model,
            "undone" | "aborted" => false,
            _ => true,
        };
        let block = block(job, title, report);
        let record = record(job, (&block, session), report, (hidden, wakes));
        let notice = Notice {
            seq: 0,
            job: job.to_owned(),
            wakes: wakes && !hidden,
            what: What::Agent {
                reason: report.reason,
                text: report.text.clone(),
                session: session.to_owned(),
            },
        };
        self.hand(call, record, notice);
    }

    /// 子代理 `job` 停下了（人停、她停、撤销停的）：不再收留言。
    pub fn agent_stopped(&self, job: &str) -> bool {
        self.state()
            .entries
            .iter()
            .find(|e| e.id == job)
            .is_some_and(|e| matches!(e.ended, Some((r, _)) if !reported(r)))
    }

    /// 子代理 `job` 给这个会话留言（`send_message` 写 `parent`，同旧程序 `assemble/jobs.rs` 的 `message`）：包一层
    /// `<subagent-message>` 写进日志，叫醒她（派它的那一轮撤掉了的不进请求）。
    pub fn agent_message(&self, job: &str, text: &str) {
        let (title, call, hidden, session) = {
            let state = self.state();
            let Some(entry) = state.entries.iter().find(|e| e.id == job) else {
                return;
            };
            (
                entry.title.clone(),
                entry.call.clone(),
                entry.hidden,
                agent_session(entry),
            )
        };
        let close = job_text!("subagent-message-close.txt");
        let mut block = fill(
            job_text!("subagent-message-open.txt"),
            &[("job", job), ("title", &title)],
        );
        block.push_str(&crate::bang::defuse(text, close));
        if !block.ends_with('\n') {
            block.push('\n');
        }
        block.push_str(close);
        let mut out = Vec::new();
        let mut w = Writer::new(&mut out);
        let written: std::io::Result<()> = (|| {
            w.begin_object()?;
            w.key("k")?;
            w.string(if hidden { "job" } else { "user" })?;
            w.key("text")?;
            w.string(&block)?;
            w.key("shown")?;
            w.string(text)?;
            w.key("from")?;
            w.string(&session)?;
            w.key("at")?;
            w.u64(crate::store::now_ms())?;
            w.end_object()
        })();
        let _ = written;
        let notice = Notice {
            seq: 0,
            job: job.to_owned(),
            wakes: !hidden,
            what: What::Message {
                text: text.to_owned(),
                session,
            },
        };
        self.hand(&call, out, notice);
        let mut state = self.state();
        if !state.asked.iter().any(|j| j == job) {
            state.asked.push(job.to_owned());
        }
    }

    /// 一个子代理的编号对应的子会话（`jobs output` 读它、`send_message` 照编号找它）：没有这个子代理的是 `None`。
    pub fn agent_link(&self, job: &str) -> Option<Arc<AgentLink>> {
        self.state()
            .entries
            .iter()
            .find(|e| e.id == job)
            .and_then(|e| e.agent.clone())
    }

    /// 子会话 `session` 是这张表派的哪一个：编号、标题、停没停（`stopped`、`undone` 的不再收话）。
    pub fn agent_of(&self, session: &str) -> Option<(String, String, bool)> {
        self.state().entries.iter().find_map(|e| {
            let link = e.agent.as_ref()?;
            let over = matches!(e.ended, Some((r, _)) if !reported(r));
            (link.session == session).then(|| (e.id.clone(), e.title.clone(), over))
        })
    }

    /// 还在跑的子代理有几个（子会话等它们都报完了才向上报，`ask` 照它写「等待几个子代理」）。
    pub fn agents_running(&self) -> usize {
        self.state()
            .entries
            .iter()
            .filter(|e| e.agent.is_some() && e.ended.is_none())
            .count()
    }
}

/// 子代理报回来过（`done`、`waiting`、`scheduled`、`aborted`）：不是停掉的，还收留言、还能再报。
pub(super) fn reported(reason: &str) -> bool {
    matches!(reason, "done" | "waiting" | "scheduled" | "aborted")
}

fn agent_session(entry: &Entry) -> String {
    entry
        .agent
        .as_ref()
        .map(|a| a.session.clone())
        .unwrap_or_default()
}

/// 子代理的回报那一块（同旧程序 `assemble/jobs.rs` 的 `subagent`）：人停的、人插过话的、截过的各注明一句，接着是正文；一个字
/// 都没说的写它没说话就结束了。
pub(crate) fn block(job: &str, title: &str, report: &Report) -> String {
    let close = job_text!("subagent-close.txt");
    let mut block = fill(
        job_text!("subagent-open.txt"),
        &[("job", job), ("title", title), ("reason", report.reason)],
    );
    if report.reason == "stopped" && !report.by_model {
        block.push_str(job_text!("stopped-by-user.txt"));
    }
    if report.person {
        block.push_str(job_text!("subagent-person.txt"));
    }
    if report.truncated {
        block.push_str(job_text!("subagent-truncated.txt"));
    }
    match report.text.is_empty() {
        true => block.push_str(job_text!("subagent-silent.txt")),
        false => {
            block.push_str(&crate::bang::defuse(&report.text, close));
            if !report.text.ends_with('\n') {
                block.push('\n');
            }
        }
    }
    block.push_str(close);
    block
}

/// 写进日志的那一条：同后台命令的回报（`k` 是 `user`，派它的那一轮撤掉了的是 `job`），另记 `agent`、子会话、原样的回答。
fn record(
    job: &str,
    (block, session): (&str, &str),
    report: &Report,
    (hidden, wakes): (bool, bool),
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut w = Writer::new(&mut out);
    let written: std::io::Result<()> = (|| {
        w.begin_object()?;
        w.key("k")?;
        w.string(if hidden { "job" } else { "user" })?;
        w.key("text")?;
        w.string(block)?;
        w.key("job")?;
        w.string(job)?;
        w.key("report")?;
        w.string(report.reason)?;
        w.key("agent")?;
        w.bool(true)?;
        w.key("session")?;
        w.string(session)?;
        w.key("out")?;
        w.string(&report.text)?;
        if !wakes {
            w.key("quiet")?;
            w.bool(true)?;
        }
        w.key("at")?;
        w.u64(crate::store::now_ms())?;
        w.end_object()
    })();
    // 写进 Vec 不会出错。
    let _ = written;
    out
}

mod asked;
mod brief;
#[cfg(any(target_os = "android", test))]
mod doing;
mod running;
pub(super) use asked::scheduled;
pub use brief::{latest, used};
#[cfg(any(target_os = "android", test))]
pub use doing::doing;

/// 子代理这会儿的样子（同旧程序 `peek.rs`）：最近的回答、是不是这一轮说的、这一轮完没完。它这一步在调哪几件工具改由
/// [`super::Pulse`] 记（XM-1）。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Peek {
    pub reply: Option<String>,
    pub this_turn: bool,
    pub working: bool,
}

/// 照子会话的日志（自己的那一段）算它这会儿的样子。读不了的行跳过。
///
/// 每一轮结束（主会话闲下来时回「空了」的那一封）、`jobs` 查子代理时都要从头过一遍整份日志。工具结果、回答这两种行（几乎占了
/// 日志的全部字节）不整条解码：照原文拆（[`lm2_json::raw`]，成块地找字符串的结尾），只解出要用的编号、工具名；回答有没有字照
/// 原文看，最后只把用得上的那一条回答的字解出来。别的行照轻的读法读（[`Record::parse`] 的 `light`）。原来每一行都整条解码、
/// 每条回答的字都拷一份，一个会话长到几 MB，一轮结束就多解几 MB（2026-11-26 帮手三十三）。
pub fn peek(log: &Log) -> Peek {
    use crate::record::read::{Kind, Record};
    let mut peek = Peek::default();
    let mut buf = Vec::new();
    // 最近一条有字的回答在第几行。
    let mut reply_at = None;
    for i in log.base()..log.len() {
        if log.read(i, &mut buf).is_err() {
            continue;
        }
        if crate::record::is_tool(&buf) {
            continue;
        }
        if buf.starts_with(br#"{"k":"assistant""#) {
            if brief::assistant(&buf).is_some_and(|(said, _)| said) {
                reply_at = Some(i);
                peek.this_turn = true;
            }
            continue;
        }
        let Ok(rec) = Record::parse(&buf, true) else {
            continue;
        };
        match rec.kind {
            // 开一轮的：人说的话、别处来的话（回报这些是 `job` 的不算）。
            Kind::User if !peek.working && rec.job.is_none() => {
                peek.working = true;
                peek.this_turn = false;
            }
            Kind::End => peek.working = false,
            _ => {}
        }
    }
    peek.reply = reply_at.and_then(|i| {
        log.read(i, &mut buf).ok()?;
        Record::parse(&buf, false).ok().map(|rec| rec.text)
    });
    peek
}

/// 迁移工具用（`crate::migrate`）、重开时补 `aborted`（`past.rs`）：一份子代理的回报写进日志的那一条，同 `hand_agent` 写的（叫不叫醒照同一张表）。
pub(crate) fn report_line(
    job: &str,
    title: &str,
    session: &str,
    report: &Report,
    hidden: bool,
) -> Vec<u8> {
    let wakes = match report.reason {
        "stopped" => !report.by_model,
        "undone" | "aborted" => false,
        _ => true,
    };
    record(
        job,
        (&block(job, title, report), session),
        report,
        (hidden, wakes),
    )
}

#[cfg(feature = "migrate")]
/// 迁移工具用（`crate::migrate`）：子代理给父会话的一句留言写进日志的那一条，同 [`Jobs::agent_message`] 写的。
pub(crate) fn message_line(
    job: &str,
    title: &str,
    text: &str,
    session: &str,
    hidden: bool,
) -> Vec<u8> {
    let close = job_text!("subagent-message-close.txt");
    let mut block = fill(
        job_text!("subagent-message-open.txt"),
        &[("job", job), ("title", title)],
    );
    block.push_str(&crate::bang::defuse(text, close));
    if !block.ends_with('\n') {
        block.push('\n');
    }
    block.push_str(close);
    let mut out = Vec::new();
    let mut w = Writer::new(&mut out);
    let written: std::io::Result<()> = (|| {
        w.begin_object()?;
        w.key("k")?;
        w.string(if hidden { "job" } else { "user" })?;
        w.key("text")?;
        w.string(&block)?;
        w.key("shown")?;
        w.string(text)?;
        w.key("from")?;
        w.string(session)?;
        w.key("at")?;
        w.u64(crate::store::now_ms())?;
        w.end_object()
    })();
    // 写进 Vec 不会出错。
    let _ = written;
    out
}
