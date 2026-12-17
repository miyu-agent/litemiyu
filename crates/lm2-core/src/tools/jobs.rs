//! `jobs`（阶段 3 P2，照 litemiyu `02f0b081` 的 `basesystem/jobs.rs`、`jobs/page.rs`）：列出这个会话的后台命令和子代理、读一条的
//! 输出（一页最多 3 万个字，`offset` 从第几行起）、停掉一条（她自己停的不叫醒她）。CT-9f2 起没有 `wait`：后台任务、子代理结束时
//! 本来就叫醒会话交结果，固定时间再看用 `schedule_wakeup`。字从 `resources/software/basesystem/jobs/`
//! 原样取，每一句占一行。子代理那一半是阶段 3 P1 接上的。

use std::io::{BufRead, BufReader, Read};
use std::sync::Arc;

use super::common::{Kind, Want, arg_missing, serde_error, want};
use super::{Args, Done, bad_args, failed, ok, said, said_n};
use crate::jobs::render::fill;
use crate::jobs::{JobError, Jobs};
use crate::tools::shell::binary::{self, Emit, Fold};

macro_rules! jobs_text {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/software/basesystem/jobs/",
            $path
        ))
    };
}

/// `action` 也认的写法和它同哪一个（CT-18）：说明写的是「List, read or stop」，动作名是 `output`（[`super::ALSO`]）。
pub(super) const READ: (&str, &str) = ("read", "output");

/// 一页最多几个字（同旧程序 `page.rs` 的 `LIMIT`）。
const LIMIT: usize = 30_000;

pub(super) fn run(args: &Args, jobs: Option<&Arc<Jobs>>) -> Result<Done, Done> {
    // 照旧程序 `basesystem/jobs.rs` 的 `Args` 读（`action` 是几个里的一个，`id` 是字，`offset` 是不是负数的整数，2026-11-28 帮手
    // 四十九，同 `shell`、文件工具的 `common::Typed`）。说明写的是「List, read or stop」，`read` 同 `output`（CT-18，[`READ`]）。
    const ACTIONS: &[&str] = &["list", "output", READ.0, "stop"];
    const WANTS: [Want; 3] = [
        want("action", Kind::Variant(ACTIONS), false),
        want("id", Kind::Str, false),
        want("offset", Kind::U64, false),
    ];
    if let Some(why) = serde_error("jobs", &args.raw, &WANTS) {
        return Err(bad_args(&why));
    }
    // 没写 `action` 的照 `list`（CT-13：`tool jobs` 不带参数，说明里写着「Default: list.」）。
    let action = match args.str("action").unwrap_or("list") {
        a if a == READ.0 => READ.1,
        a => a,
    };
    if action == "list" {
        return Ok(list(jobs));
    }
    // 读的时候核对过了：只会是 `output`、`stop`。
    let id = args
        .str("id")
        .filter(|v| !matches!(*v, "" | "undefined" | "null"))
        .ok_or_else(|| bad_args(&arg_missing("id")))?;
    let Some(jobs) = jobs.filter(|j| j.known(id).is_some()) else {
        return Err(unknown(id));
    };
    if action == "output" {
        return Ok(output(jobs, id, args.num("offset")));
    }
    match jobs.stop(id, true) {
        Ok(()) => Ok(ok(
            fill(jobs_text!("stopped.txt"), &[("job", id)]),
            said("jobs/stopped", &[("job", id.to_owned())]),
        )),
        Err(JobError::Unknown) => Err(unknown(id)),
        Err(JobError::Ended) => Err(failed(
            fill(jobs_text!("ended.txt"), &[("job", id)]),
            said("jobs/ended", &[("job", id.to_owned())]),
        )),
    }
}

fn unknown(id: &str) -> Done {
    failed(
        fill(jobs_text!("unknown.txt"), &[("id", id)]),
        said("jobs/unknown", &[("id", id.to_owned())]),
    )
}

fn list(jobs: Option<&Arc<Jobs>>) -> Done {
    let listed = jobs.map(|j| j.list()).unwrap_or_default();
    if listed.is_empty() {
        return ok(jobs_text!("none.txt").to_owned(), said("jobs/none", &[]));
    }
    let text: String = listed
        .iter()
        .map(|l| {
            // 输出因为总量删掉了的照实写（2026-11-28 帮手八十五）。
            let cleared = l.ended.is_some() && jobs.is_some_and(|j| j.cleared(&l.job));
            // 子代理另写它这一刻在做什么（XM-1）：`jobs output` 末尾的那几句接在那一行后面，用空格隔开。报过一次、又在办父会话
            // 后来的留言的照在跑写。
            let agent = jobs.and_then(|j| agent_state(j, &l.job));
            let status = match &agent {
                Some((_, true)) => "running",
                _ => l.ended.unwrap_or("running"),
            };
            let row = fill(
                match cleared {
                    true => jobs_text!("listed-cleared.txt"),
                    false => jobs_text!("listed.txt"),
                },
                &[
                    ("job", &l.job),
                    ("what", l.what),
                    ("title", &l.title),
                    ("status", status),
                    ("ms", &l.took_ms.to_string()),
                ],
            );
            match agent {
                Some((lines, _)) => {
                    let lines: Vec<&str> = lines.iter().map(|l| l.trim_end()).collect();
                    format!("{} {}\n", row.trim_end_matches('\n'), lines.join(" "))
                }
                None => row,
            }
        })
        .collect();
    ok(text, said_n("jobs/listed", "count", listed.len()))
}

/// 读一条的输出。
fn output(jobs: &Arc<Jobs>, id: &str, offset: Option<u64>) -> Done {
    // 输出因为一个会话的总量过了上限删掉了：照实说，不当成没有输出（2026-11-28 帮手八十五）。
    if jobs.cleared(id) {
        let total = (crate::jobs::OUTPUT_TOTAL >> 20).to_string();
        return ok(
            fill(jobs_text!("cleared.txt"), &[("job", id), ("total", &total)]),
            said("jobs/cleared", &[("job", id.to_owned())]),
        );
    }
    let offset = offset.filter(|o| *o > 0).unwrap_or(1);
    let running = jobs.known(id) == Some(true);
    // 子代理（阶段 3 P1）：照它的日志读它最近的回答（从后往前、读的字节有上限，XM-1），末尾写它这一刻在做什么。
    let agent = jobs.agent_link(id);
    let page = match &agent {
        Some(link) => (link.log)()
            .and_then(|log| crate::jobs::latest(&log))
            .map(|reply| Page::read(reply.as_bytes(), offset))
            .unwrap_or_default(),
        None => match jobs.output_place(id).open() {
            Ok(file) => Page::read(file, offset),
            Err(_) => Page::default(),
        },
    };
    let mut shown = match page.lines {
        _ if page.total == 0 => jobs_text!("empty.txt").to_owned(),
        None => fill(
            jobs_text!("past-end.txt"),
            &[
                ("total", &page.total.to_string()),
                ("offset", &offset.to_string()),
            ],
        ),
        Some((from, to)) => {
            let mut shown = page.text;
            if to < page.total {
                let [from, to, total, next] = [from, to, page.total, to + 1].map(|n| n.to_string());
                shown.push_str(&fill(
                    jobs_text!("more.txt"),
                    &[
                        ("from", &from),
                        ("to", &to),
                        ("total", &total),
                        ("next", &next),
                    ],
                ));
            }
            shown
        }
    };
    match agent_state(jobs, id) {
        Some((lines, _)) => lines.iter().for_each(|l| shown.push_str(l)),
        None if running => shown.push_str(&fill(jobs_text!("running.txt"), &[("job", id)])),
        None => {}
    }
    ok(shown, said("jobs/output", &[("job", id.to_owned())]))
}

/// 子代理这一刻的样子写成的几句（XM-1，2026-12-09 项目主人定的字：一句一行，用不上的不写）和它在不在跑。在跑的依次写「还在跑」、
/// 在等模型回答、在用哪几件工具、父会话的留言还有几条没读；报完了歇下的、停了的各一句。报过一次、又在办父会话后来的留言的（表里
/// 记着报过）照它这一刻的样子算在跑。不是这一轮派的子代理（后台命令、以前的运行里派的）的没有。
fn agent_state(jobs: &Jobs, id: &str) -> Option<(Vec<String>, bool)> {
    let link = jobs.agent_link(id)?;
    let job = [("job", id)];
    let now = link.pulse.now();
    let stopped = jobs.agent_stopped(id);
    if stopped || (jobs.known(id) != Some(true) && !now.working && now.unread == 0) {
        let line = match stopped {
            true => jobs_text!("agent-stopped.txt"),
            // 定着下一次自己醒来的（CT-4c）：不说「闲着」，说到点它自己接着做。
            false if jobs.agent_scheduled(id) => jobs_text!("agent-scheduled.txt"),
            false => jobs_text!("agent-idle.txt"),
        };
        return Some((vec![fill(line, &job)], false));
    }
    let mut lines = vec![fill(jobs_text!("running.txt"), &job)];
    if let Some(asking) = now.asking {
        let seconds = asking.as_secs().to_string();
        lines.push(fill(
            jobs_text!("agent-asking.txt"),
            &[("job", id), ("seconds", &seconds)],
        ));
    }
    if !now.tools.is_empty() {
        lines.push(fill(
            jobs_text!("using.txt"),
            &[("job", id), ("tools", &now.tools.join(", "))],
        ));
    }
    if now.unread > 0 {
        let count = now.unread.to_string();
        lines.push(fill(
            jobs_text!("agent-unread.txt"),
            &[("job", id), ("count", &count)],
        ));
    }
    Some((lines, true))
}

/// 读到的一页（同旧程序 `page.rs`）：字、第几行到第几行、一共几行。
#[derive(Debug, Default, PartialEq, Eq)]
struct Page {
    text: String,
    lines: Option<(u64, u64)>,
    total: u64,
}

impl Page {
    /// 从第 `offset` 行起读，到 [`LIMIT`] 个字为止（头一行再长也读，超过上限的截到上限、接一个省略号），接着数完一共几行。二进制
    /// 行照给模型看的命令输出并成一行（CT-17，[`crate::tools::shell::binary`]）；行号照原文数。
    fn read(source: impl Read, offset: u64) -> Page {
        let mut page = Page::default();
        let mut chars = 0;
        let mut full = false;
        let mut fold = Fold::default();
        let mut reader = BufReader::new(source);
        let mut line = Vec::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            page.total += 1;
            if page.total < offset || full {
                continue;
            }
            let n = page.total;
            fold.line(n, &line, &mut |e| page.take(e, &mut chars, &mut full));
        }
        if !full {
            fold.flush(&mut |e| page.take(e, &mut chars, &mut full));
        }
        page
    }

    /// 接上一行（或者换上去的那一行）；接不下的记满。
    fn take(&mut self, emit: Emit<'_>, chars: &mut usize, full: &mut bool) {
        if *full {
            return;
        }
        // 换上去的那一行占着原文的第 `first`～`last` 行：一页从它起的，from 是它的第一行（`start`）。
        let (start, n, text) = match emit {
            Emit::Line(n, line) => (n, n, String::from_utf8_lossy(line)),
            Emit::Binary {
                bytes, first, last, ..
            } => (first, last, binary::marker(bytes).into()),
        };
        let text = text.strip_suffix('\n').unwrap_or(&text);
        let count = text.chars().count();
        let first = self.lines.is_none();
        if !first && *chars + count > LIMIT {
            *full = true;
            return;
        }
        if count > LIMIT {
            self.text.extend(text.chars().take(LIMIT));
            self.text.push('…');
        } else {
            self.text.push_str(text);
        }
        self.text.push('\n');
        *chars += count.min(LIMIT);
        let from = self.lines.map_or(start, |(from, _)| from);
        self.lines = Some((from, n));
    }
}

#[cfg(test)]
mod tests {
    use super::Page;

    #[test]
    fn a_page_counts_every_line_and_reads_from_the_offset() {
        let page = Page::read(&b"a\nb\nc\n"[..], 2);
        assert_eq!(page.text, "b\nc\n");
        assert_eq!(page.lines, Some((2, 3)));
        assert_eq!(page.total, 3);
        let past = Page::read(&b"a\n"[..], 5);
        assert_eq!((past.lines, past.total), (None, 1));
    }
}
