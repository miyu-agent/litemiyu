//! 以前的运行里派的任务（2026-11-27 帮手四十三，照 litemiyu `lm-engine/src/session/jobs/roster.rs`、内核
//! `kernel/session/jobs.rs` 的 `abort_commands`）：开会话造表时照日志扫一遍，记下派过的后台命令、子代理（编号、标题、什么时候
//! 派的、怎么结束的），`jobs list` 照旧程序列得出以前派的，`jobs output` 读得到以前那一条的输出文件（只记在哪，不读进内存）。
//!
//! 上一次运行没跑完就没了的后台命令、子代理（日志里派了、没有回报：程序被信号杀掉、断电），各补一条 `aborted` 的回报（不叫醒她；
//! 后台命令不写用时、输出，子代理写「没说话就结束了」），同旧程序载入时补的那一份。界面重开会话时照它画「上次退出时已停止」。
//!
//! 扫的时候一行一行读进同一块缓冲，只留每个任务的几格；输出文件不打开。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use lm2_json::raw::fields;

use super::{Entry, Jobs, render};
use crate::store::Log;

/// 日志里派过的一个任务。
pub(super) struct Past {
    pub id: String,
    pub title: String,
    /// 子代理（`agent/started`）；别的是后台命令。
    pub agent: bool,
    /// 子代理的会话（`agent/started` 记着的）；后台命令是空的。
    pub session: String,
    /// 派它的那条工具结果是第几行、记下的时刻（毫秒）。
    pub line: usize,
    pub started_ms: u64,
    /// 最后那条回报：原因、到的时刻、后台命令的用时。还没报的没有。
    pub end: Option<(String, u64, Option<u64>)>,
}

/// 扫的结果：用过的最大编号（同 [`super::Jobs::scan_used`] 的数法）、派过的任务（照派的先后）。
pub(super) struct Scanned {
    pub used: u64,
    pub jobs: Vec<Past>,
}

fn text_of(v: &[u8]) -> Option<String> {
    if !v.starts_with(b"\"") {
        return None;
    }
    let mut src = v;
    lm2_json::Reader::new(&mut src).string().ok()
}

fn number(v: &[u8]) -> Option<u64> {
    std::str::from_utf8(v).ok()?.parse().ok()
}

/// 扫 `log`：`want` 是编号的前缀（`j`，子会话的 `j2.`）。
pub(super) fn scan(log: &Log, want: &str) -> Scanned {
    let mut used = 0;
    let mut jobs: Vec<Past> = Vec::new();
    // 调用编号 → `shell` 调用写的 `description`（派它的那条结果照它起标题）。
    let mut titles: HashMap<String, String> = HashMap::new();
    let mut buf = Vec::new();
    for i in 0..log.len() {
        if log.read(i, &mut buf).is_err() {
            continue;
        }
        for n in render::job_numbers(&buf, want) {
            used = used.max(n);
        }
        let mut line = Line::default();
        if fields(&buf, &mut |k, v| {
            line.set(k, v);
            Ok(())
        })
        .is_err()
        {
            continue;
        }
        match line.k {
            Some(br#""assistant""#) => {
                if let Some(calls) = line.calls {
                    shell_titles(calls, &mut titles);
                }
            }
            // 内层调用（CT-3）：`litemiyu tool agent` 派的子代理记在内层调用那一条上。
            Some(br#""tool""# | br#""inner""#) => {
                if let Some(past) = started(&line, i, &titles) {
                    jobs.push(past);
                }
            }
            Some(br#""user""# | br#""job""#) => {
                let (Some(job), Some(report)) =
                    (line.job.and_then(text_of), line.report.and_then(text_of))
                else {
                    continue;
                };
                if report == "lines" {
                    continue;
                }
                if let Some(past) = jobs.iter_mut().rev().find(|p| p.id == job) {
                    let at = line.at.and_then(number).unwrap_or(0);
                    past.end = Some((report, at, line.ms.and_then(number)));
                }
            }
            _ => {}
        }
    }
    Scanned { used, jobs }
}

/// 一行里扫要用的几格（原文）。
#[derive(Default)]
struct Line<'a> {
    k: Option<&'a [u8]>,
    calls: Option<&'a [u8]>,
    id: Option<&'a [u8]>,
    said: Option<&'a [u8]>,
    job: Option<&'a [u8]>,
    report: Option<&'a [u8]>,
    ms: Option<&'a [u8]>,
    at: Option<&'a [u8]>,
}

impl<'a> Line<'a> {
    fn set(&mut self, k: &str, v: &'a [u8]) {
        let slot = match k {
            "k" => &mut self.k,
            "calls" => &mut self.calls,
            "id" => &mut self.id,
            "said" => &mut self.said,
            "job" => &mut self.job,
            "report" => &mut self.report,
            "ms" => &mut self.ms,
            "at" => &mut self.at,
            _ => return,
        };
        *slot = Some(v);
    }
}

/// 一条回答里 `shell` 调用的标题（`description`）记下。
fn shell_titles(calls: &[u8], titles: &mut HashMap<String, String>) {
    let _ = lm2_json::raw::elements(calls, &mut |call| {
        let (mut id, mut name, mut args) = (None, None, None);
        fields(call, &mut |k, v| {
            match k {
                "id" => id = text_of(v),
                "name" => name = text_of(v),
                "args" => args = text_of(v),
                _ => {}
            }
            Ok(())
        })?;
        if let (Some(id), Some("shell"), Some(args)) = (id, name.as_deref(), args) {
            titles.insert(id, crate::tools::description(&args));
        }
        Ok(())
    });
}

/// 一条工具结果派出去了一个任务（给人看的那一句是放到后台、到时挪到后台、派了子代理）：那个任务。
fn started(line: &Line<'_>, at: usize, titles: &HashMap<String, String>) -> Option<Past> {
    let said = line.said?;
    let (mut key, mut job, mut title, mut session) = (None, None, None, None);
    fields(said, &mut |k, v| {
        match k {
            "key" => key = text_of(v),
            "fields" => fields(v, &mut |k, v| {
                match k {
                    "job" => job = text_of(v),
                    "title" => title = text_of(v),
                    "session" => session = text_of(v),
                    _ => {}
                }
                Ok(())
            })?,
            _ => {}
        }
        Ok(())
    })
    .ok()?;
    let agent = match key.as_deref()? {
        "shell/background" | "shell/moved" => false,
        "agent/started" => true,
        _ => return None,
    };
    let title = match agent {
        true => title.unwrap_or_default(),
        false => line
            .id
            .and_then(text_of)
            .and_then(|id| titles.get(&id).cloned())
            .unwrap_or_default(),
    };
    Some(Past {
        id: job?,
        title,
        agent,
        session: session.unwrap_or_default(),
        line: at,
        started_ms: line.at.and_then(number).unwrap_or(0),
        end: None,
    })
}

/// 记着的原因换成表里的写法（照旧程序的几种原因；认不出的照 `exited` 列）。
pub(super) fn reason(text: &str) -> &'static str {
    const KNOWN: [&str; 12] = [
        "exited",
        "stopped",
        "undone",
        "timed_out",
        "too_large",
        "too_chatty",
        "restarted",
        "aborted",
        "done",
        "waiting",
        "scheduled",
        "failed",
    ];
    KNOWN
        .iter()
        .find(|r| **r == text)
        .copied()
        .unwrap_or("exited")
}

/// 毫秒时刻 `ms` 在这一次运行的单调钟上是哪一刻（以前的，照现在往回推；推不动的照现在）。
pub(super) fn instant_of(ms: u64) -> Instant {
    let now = Instant::now();
    let ago = crate::store::now_ms().saturating_sub(ms);
    now.checked_sub(Duration::from_millis(ago)).unwrap_or(now)
}

impl Jobs {
    /// 照日志记下以前的运行里派的任务（本模块）：编号接着往下数；结束了的照记着的列；没有回报的后台命令、子代理各补一条 `aborted`
    /// （不叫醒她；后台命令不写用时、输出，子代理写「没说话就结束了」，同旧程序）。
    pub(super) fn recall(&self) {
        let want = match &self.prefix {
            Some(p) => format!("{p}."),
            None => "j".to_owned(),
        };
        let scanned = scan(&self.log, &want);
        let mut aborted = Vec::new();
        {
            let mut state = self.state();
            state.used = Some(scanned.used);
            for p in scanned.jobs {
                let started = instant_of(p.started_ms);
                let ended = match &p.end {
                    Some((why, at, ms)) => {
                        let took = ms.unwrap_or_else(|| at.saturating_sub(p.started_ms));
                        (reason(why), Duration::from_millis(took))
                    }
                    None => {
                        aborted.push((
                            p.id.clone(),
                            p.title.clone(),
                            p.agent.then(|| p.session.clone()),
                        ));
                        ("aborted", started.elapsed())
                    }
                };
                state.entries.push(Entry {
                    id: p.id,
                    title: p.title,
                    call: String::new(),
                    started,
                    ended: Some(ended),
                    control: None,
                    batches: Vec::new(),
                    chatty: false,
                    line: Some(p.line),
                    hidden: false,
                    agent: None,
                    was_agent: p.agent.then(|| p.session.clone()),
                });
            }
        }
        // 后台命令的在前、子代理的在后（同旧程序：载入时先补后台命令的，再补子代理的）。
        aborted.sort_by_key(|(_, _, agent)| agent.is_some());
        for (job, title, agent) in aborted {
            let record = match agent {
                None => render::aborted(&job, &title),
                Some(session) => {
                    let report = super::Report {
                        reason: "aborted",
                        text: String::new(),
                        truncated: false,
                        person: false,
                        by_model: false,
                    };
                    super::agents::report_line(&job, &title, &session, &report, false)
                }
            };
            // 写不进去的不管：下一次开会话再补。
            let _ = self.log.append(&record);
        }
    }
}
