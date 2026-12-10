//! `jobs`（阶段 3 P2，照 litemiyu `02f0b081` 的 `basesystem/jobs.rs`、`jobs/page.rs`）：列出这个会话的后台命令和子代理、读一条的
//! 输出（一页最多 3 万个字，`offset` 从第几行起；`wait` 先等它结束、最多 [`WAIT_MAX`] 秒，2026-11-28 帮手六十九）、停掉一条
//! （她自己停的不叫醒她）。字从 `resources/software/basesystem/jobs/`
//! 原样取，每一句占一行。子代理那一半是阶段 3 P1 接上的。

use std::io::{BufRead, BufReader, Read};
use std::sync::Arc;

use super::common::{Kind, Want, serde_error, want};
use super::{Args, Done, bad_args, failed, ok, said, said_n};
use crate::jobs::render::fill;
use crate::jobs::{JobError, Jobs};

macro_rules! jobs_text {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/software/basesystem/jobs/",
            $path
        ))
    };
}

/// 一页最多几个字（同旧程序 `page.rs` 的 `LIMIT`）。
const LIMIT: usize = 30_000;

/// `output` 的 `wait` 最多等几秒（2026-11-28 帮手六十九，项目主人定 120 秒）：写得更大的照它，不报错。两分钟够等起服务、跑一段
/// 测试；更久的照旧交给「结束了会叫醒她」，不让一次调用把这一轮占着太久（人看到的是一步一直在转）。
pub(super) const WAIT_MAX: u64 = 120;

pub(super) fn run(
    args: &Args,
    jobs: Option<&Arc<Jobs>>,
    stop: &dyn Fn() -> bool,
) -> Result<Done, Done> {
    // 照旧程序 `basesystem/jobs.rs` 的 `Args` 读（serde：`action` 是三个里的一个，`id` 是字，`offset` 是不是负数的整数）：读不过的
    // 那一句带位置（2026-11-28 帮手四十九，同 `shell`、文件工具的 `common::Typed`）。
    const ACTIONS: &[&str] = &["list", "output", "stop"];
    const WANTS: [Want; 4] = [
        want("action", Kind::Variant(ACTIONS), true),
        want("id", Kind::Str, false),
        want("offset", Kind::U64, false),
        want("wait", Kind::U64, false),
    ];
    if let Some(why) = serde_error("jobs", &args.raw, &WANTS) {
        return Err(bad_args(&why));
    }
    let action = args.need("action")?;
    if action == "list" {
        return Ok(list(jobs));
    }
    if !matches!(action, "output" | "stop") {
        return Err(bad_args(&format!(
            "unknown variant `{action}`, expected one of `list`, `output`, `stop`"
        )));
    }
    let id = args
        .str("id")
        .filter(|v| !matches!(*v, "" | "undefined" | "null"))
        .ok_or_else(|| bad_args("missing field `id`"))?;
    let Some(jobs) = jobs.filter(|j| j.known(id).is_some()) else {
        return Err(unknown(id));
    };
    if action == "output" {
        // 带 `wait` 的先等它结束、最多等这么多秒（2026-11-28 帮手六十九）：结束了当场读；人打断了照前台命令跑着时打断的说。
        let wait = args.num("wait").unwrap_or(0).min(WAIT_MAX);
        if wait > 0 {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(wait);
            if !wait_for(jobs, id, until, stop) && stop() {
                return Ok(super::guard::cancelled_running());
            }
        }
        return Ok(output(jobs, id, args.num("offset"), wait));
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

/// 等 `id` 结束，最多等到 `until`；结束了交回真。子代理报了一份、手上又有父会话后来的留言（在办、还没读到）的不算结束，接着等
/// 它办完（XM-1：原来它报了头一份就当场回，留言还没读，却写成「等满了还在跑」）。
fn wait_for(jobs: &Jobs, id: &str, until: std::time::Instant, stop: &dyn Fn() -> bool) -> bool {
    loop {
        if !jobs.wait_end(id, until, stop) {
            return false;
        }
        let busy = jobs.agent_link(id).is_some_and(|link| {
            let now = link.pulse.now();
            now.working || now.unread > 0
        });
        let now = std::time::Instant::now();
        if !busy || jobs.agent_stopped(id) {
            return true;
        }
        if now >= until || stop() {
            return false;
        }
        std::thread::sleep((until - now).min(std::time::Duration::from_millis(20)));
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
            let agent = jobs.and_then(|j| agent_state(j, &l.job, 0));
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

/// 读一条的输出；`waited` 是这一次先等了几秒（没等的是 0）：等满了还在跑的另说等了多久。
fn output(jobs: &Arc<Jobs>, id: &str, offset: Option<u64>, waited: u64) -> Done {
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
    match agent_state(jobs, id, waited) {
        Some((lines, _)) => lines.iter().for_each(|l| shown.push_str(l)),
        None if running && waited > 0 => shown.push_str(&fill(
            jobs_text!("running-waited.txt"),
            &[("job", id), ("seconds", &waited.to_string())],
        )),
        None if running => shown.push_str(&fill(jobs_text!("running.txt"), &[("job", id)])),
        None => {}
    }
    ok(shown, said("jobs/output", &[("job", id.to_owned())]))
}

/// 子代理这一刻的样子写成的几句（XM-1，2026-12-09 项目主人定的字：一句一行，用不上的不写）和它在不在跑。在跑的依次写「还在跑」
/// （等满了的写等了几秒那一句）、在等模型回答、在用哪几件工具、父会话的留言还有几条没读；报完了歇下的、停了的各一句。报过一次、
/// 又在办父会话后来的留言的（表里记着报过）照它这一刻的样子算在跑。不是这一轮派的子代理（后台命令、以前的运行里派的）的没有。
/// `waited` 是这一次先等了几秒。
fn agent_state(jobs: &Jobs, id: &str, waited: u64) -> Option<(Vec<String>, bool)> {
    let link = jobs.agent_link(id)?;
    let job = [("job", id)];
    let now = link.pulse.now();
    let stopped = jobs.agent_stopped(id);
    if stopped || (jobs.known(id) != Some(true) && !now.working && now.unread == 0) {
        let line = match stopped {
            true => jobs_text!("agent-stopped.txt"),
            false => jobs_text!("agent-idle.txt"),
        };
        return Some((vec![fill(line, &job)], false));
    }
    let mut lines = vec![match waited {
        0 => fill(jobs_text!("running.txt"), &job),
        _ => fill(
            jobs_text!("running-waited.txt"),
            &[("job", id), ("seconds", &waited.to_string())],
        ),
    }];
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
    /// 从第 `offset` 行起读，到 [`LIMIT`] 个字为止（头一行再长也读，超过上限的截到上限、接一个省略号），接着数完一共几行。
    fn read(source: impl Read, offset: u64) -> Page {
        let mut page = Page::default();
        let mut chars = 0;
        let mut full = false;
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
            let text = String::from_utf8_lossy(&line);
            let text = text.strip_suffix('\n').unwrap_or(&text);
            let count = text.chars().count();
            let first = page.lines.is_none();
            if !first && chars + count > LIMIT {
                full = true;
                continue;
            }
            if count > LIMIT {
                page.text.extend(text.chars().take(LIMIT));
                page.text.push('…');
            } else {
                page.text.push_str(text);
            }
            page.text.push('\n');
            chars += count.min(LIMIT);
            let from = page.lines.map_or(page.total, |(from, _)| from);
            page.lines = Some((from, page.total));
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::Page;
    use std::time::{Duration, Instant};

    /// 一个会话、它的任务表、一次调用的口子；`f` 拿它们调工具（2026-11-28 帮手六十九：`output` 带 `wait`）。
    fn with_jobs(name: &str, f: impl FnOnce(&dyn Fn(&str, &str, &dyn Fn() -> bool) -> String)) {
        let dir = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/jobs-wait"
        ))
        .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建得了");
        let mut session = crate::store::create(&dir, "s1", &dir, "p/m").expect("建得了");
        let jobs = session.attach_jobs(None);
        let call = |tool: &str, args: &str, stop: &dyn Fn() -> bool| {
            let port = crate::tools::Port {
                jobs: &jobs,
                call: "call_1",
                agents: None,
                desk: None,
                wakeups: None,
                told: &[],
            };
            crate::tools::run_in(tool, args, &dir, stop, Some(&port), None).output
        };
        f(&call);
        jobs.close();
        drop(session);
        let _ = std::fs::remove_dir_all(&dir);
    }

    const BACKGROUND: &str =
        r#"{"command":"sleep 0.3; echo 完成 🎉","description":"等","run_in_background":true}"#;

    #[test]
    fn a_wait_returns_the_output_as_soon_as_the_job_ends() {
        with_jobs("ends", |call| {
            assert!(call("shell", BACKGROUND, &|| false).contains("j1"));
            let started = Instant::now();
            let out = call(
                "jobs",
                r#"{"action":"output","id":"j1","wait":30}"#,
                &|| false,
            );
            assert_eq!(out, "完成 🎉\n", "一次就拿到结束以后的输出");
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "结束了就回，不等满 30 秒"
            );
        });
    }

    #[test]
    fn a_wait_that_runs_out_says_the_job_is_still_running() {
        with_jobs("runs-out", |call| {
            let args =
                r#"{"command":"echo 开始; sleep 30","description":"长","run_in_background":true}"#;
            assert!(call("shell", args, &|| false).contains("j1"));
            let started = Instant::now();
            let out = call("jobs", r#"{"action":"output","id":"j1","wait":1}"#, &|| {
                false
            });
            let took = started.elapsed();
            assert_eq!(out, "开始\n(j1 is still running after a 1-second wait.)\n");
            assert!(
                took >= Duration::from_millis(950) && took < Duration::from_secs(10),
                "{took:?}"
            );
            // 不带 `wait`、写 0 的照旧当场读。
            let out = call("jobs", r#"{"action":"output","id":"j1","wait":0}"#, &|| {
                false
            });
            assert_eq!(out, "开始\n(j1 is still running.)\n");
        });
    }

    #[test]
    fn a_wait_is_cut_short_by_an_interrupt() {
        with_jobs("interrupt", |call| {
            let args = r#"{"command":"sleep 30","description":"长","run_in_background":true}"#;
            assert!(call("shell", args, &|| false).contains("j1"));
            let started = Instant::now();
            let stop = || started.elapsed() > Duration::from_millis(200);
            let out = call("jobs", r#"{"action":"output","id":"j1","wait":60}"#, &stop);
            let took = started.elapsed();
            assert_eq!(out, crate::tools::guard::cancelled_running().output);
            assert!(took < Duration::from_secs(2), "打断了当场回：{took:?}");
        });
    }

    #[test]
    fn a_wait_on_an_ended_job_or_past_the_limit_does_not_hang() {
        with_jobs("ended", |call| {
            assert!(call("shell", BACKGROUND, &|| false).contains("j1"));
            assert_eq!(
                call(
                    "jobs",
                    r#"{"action":"output","id":"j1","wait":30}"#,
                    &|| false
                ),
                "完成 🎉\n"
            );
            let started = Instant::now();
            // 已经结束的、写得比上限大的：当场回，不报错。
            let out = call(
                "jobs",
                r#"{"action":"output","id":"j1","wait":100000}"#,
                &|| false,
            );
            assert_eq!(out, "完成 🎉\n");
            assert!(started.elapsed() < Duration::from_secs(2));
            assert!(
                call(
                    "jobs",
                    r#"{"action":"output","id":"j1","wait":-1}"#,
                    &|| false
                )
                .starts_with("Bad arguments")
            );
        });
    }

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
