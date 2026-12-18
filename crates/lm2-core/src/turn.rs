//! 一个回合（第四节第 1、3 条）：发请求 → 流式收回答 → 跑工具 → 再发，直到模型不再调工具。全屏界面和 `ask` 都走它。
//!
//! 会话的线程调 [`run`]，每次请求、读到的字、开始和跑完的每一步经回调交出去（[`Event`]）。停下的几种：被取消（Esc、Ctrl+C）、
//! 到了时限、到了请求次数的上限、出错。停在跑工具的中间时，没跑完的调用照样写一条结果（「已取消」），日志照旧能载入、接着说。
//!
//! 请求体怎么编在 `body.rs`，发一次请求、重试在 `request.rs`。

mod body;
pub mod breaker;
pub mod compact;
mod conn;
mod continuing;
mod dispatch;
pub(crate) mod estimate;
pub(crate) mod forged;
pub mod inner;
#[cfg(test)]
mod inner_tests;
mod prepare;
pub(crate) mod quiet;
mod refresh;
pub(crate) mod request;
pub(crate) mod sight;
mod step;
#[cfg(test)]
mod step_tests;
mod supersede;
pub use supersede::Supersede;
// 用 `prlimit --nproc` 限住线程数，只有 Linux 有（macOS 没有 `prlimit`，`RLIMIT_NPROC` 也只数进程、不数线程）。
#[cfg(all(test, target_os = "linux"))]
mod timer_tests;
#[cfg(test)]
mod unreadable_tests;
use request::fail;
pub(crate) mod truncated;

pub use compact::{Compacted, compact_now};
pub use conn::{Carried, Conn, Ends, Mcp};
#[cfg(any(target_os = "android", test))]
pub use request::backoff::wait_ms as retry_wait_ms;
pub(crate) use request::error_message;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub use lm2_net::Cancel;

use crate::openai;
use crate::record::{self, Usage};
use crate::store::Session;
use crate::tools;

/// 回调交出去的事，照先后：每次请求一个 `Request`，接着回答里的一段段（`Reasoning`、`Text`、`Call`、`CallArgs`），说完了一个
/// `Replied`（出错要再来的是 `Retry`）；回答里调了工具的，每一步一个 `Step`、一个 `StepDone`。
pub enum Event<'a> {
    /// 要发一次请求了，带上日志的前 `seen` 行（全屏界面照它认排着队的话被听到了）。
    /// `changed`：前缀和上一次请求比变了（同旧程序 `first_difference`，侧边栏数「缓存断裂」照它）。
    Request {
        seen: u64,
        changed: bool,
    },
    Reasoning(&'a str),
    Text(&'a str),
    /// 回答里开始了第 `index` 次工具调用。
    Call {
        index: usize,
        name: &'a str,
    },
    /// 第 `index` 次调用的参数又到了一段。
    CallArgs {
        index: usize,
        text: &'a str,
    },
    /// 这一次请求说完了，回答写进了日志：用量、调用照它取；出第一个字、整次用了多少毫秒。`cut`：回答后面模型编的下一轮截掉了
    /// 的，从流着交出去的字的第几个字节起截掉（`turn/forged.rs`，界面照它截短；`reply` 是截剩下的）。
    Replied {
        reply: &'a openai::Reply,
        first_ms: Option<u64>,
        ms: u64,
        cut: Option<usize>,
    },
    /// 这一次请求出了能再来的错，等一会儿再来：第几次、最多几次、错，这一次报了的用量（流断在中间的也收钱，同旧程序算进账）。
    Retry {
        attempt: u32,
        limit: u32,
        failure: &'a Failure,
        spent: &'a Usage,
    },
    /// 开始跑一步（一次工具调用）。
    Step {
        id: &'a str,
        name: &'a str,
        args: &'a str,
    },
    /// 这一步跑完了：`said` 是给人看的那一句（[`tools::Said`]）。输出整份交出去（结果那一条已经造好、还没写进日志：要留着
    /// 它的接过去就是，不用再拷一份，帮手五十八 2026-11-27）。
    StepDone {
        id: &'a str,
        ok: bool,
        output: String,
        said: Option<&'a tools::Said>,
    },
    /// 在压缩（阶段 2 块三，[`compact`]）：摘要写了多少字、估计要写多少；是不是手动压缩。摘要请求发出去时先交一次 0。
    Compacting {
        written: u64,
        expected: u64,
        manual: bool,
    },
    /// 压完了：压之前、压完估的用量，摘要请求的用量；`prepared` 的是换上了提前在后台压好的那一份（`turn/prepare.rs`）。
    Compacted {
        before: u64,
        after: u64,
        usage: &'a Usage,
        prepared: bool,
    },
    /// 提前在后台压（`turn/prepare.rs`）：开始了；没换上就扔掉了的那一次花掉的用量（照辅助请求算进账）。
    Prepare(Prepare<'a>),
    /// 压缩没成（到线自动压缩没成的这一轮出错结束，[`breaker`]），或者摘要回复调了工具、接着改走隔离式（`bad_summary`）。
    CompactFailed {
        failure: &'a Failure,
        manual: bool,
    },
    /// 自动压缩暂停了（[`breaker`]，同旧程序 `context.compaction_paused`）：连着 `failures` 轮没成；没有的是压完很快又到线
    /// （`too_large`）。
    CompactPaused {
        failures: Option<u32>,
    },
    /// 经通道来了一次内层调用（CT-1，[`inner`]）：外层调用的编号（`!` 命令里的是空的）、它自己的编号、哪件工具、参数原文（CT-5）、
    /// 调用时 shell 所在的目录（CT-9d：参数里的相对路径照它算；命令没交的是 `None`，照会话的工作目录）。
    Inner {
        parent: &'a str,
        id: &'a str,
        name: &'a str,
        args: &'a str,
        cwd: Option<&'a std::path::Path>,
    },
    /// 那一次内层调用跑完了（CT-5）：同 [`Event::StepDone`]，另带外层调用的编号（`tool agent` 的是派出去了，报告另到）。
    #[rustfmt::skip]
    InnerDone { parent: &'a str, id: &'a str, ok: bool, output: &'a str, said: Option<&'a tools::Said> },
    /// 给人看的一句提示，不是对话（不写进日志）：MCP 服务的工具过了上限没收全（审计 L-6）。
    Notice(&'a tools::Said),
    /// tools 目录里多了（`added`）、少了一件（CT-4，[`crate::tooldir::tell`]）：名字、在不在项目级。给人看，不写进日志。
    ToolsChanged {
        name: &'a str,
        path: &'a std::path::Path,
        project: bool,
        added: bool,
    },
}

/// 提前在后台压的两件事（[`Event::Prepare`]）。
pub enum Prepare<'a> {
    Started,
    Spent(&'a Usage),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Completed,
    Interrupted,
    TimedOut,
    MaxSteps,
    Failed,
}

/// 出错的种类：`resources/tui/cli/*.json` 里 `cli.class.<种类>` 的那一格；`detail` 是给人看的原因。
#[derive(Debug)]
pub struct Failure {
    pub class: &'static str,
    pub detail: String,
    /// 供应商说要等多久才恢复（毫秒，[`crate::drivers::classify`]）。
    pub wait_ms: Option<u64>,
}

pub struct Outcome {
    pub end: End,
    pub failure: Option<Failure>,
    /// 最后一次回答的字。
    pub text: String,
    pub usage: Usage,
    /// 发了几次请求。
    pub requests: u32,
    /// 这一轮压完很快又到线、暂停了自动压缩（[`breaker`]：记在这一轮结束那一条上）。
    pub paused: bool,
}

#[derive(Default)]
pub struct Limits {
    pub max_steps: Option<u32>,
    pub timeout: Option<Duration>,
}

/// 跑一个回合：给了 `user`（[`record::user`] 写好的一条）的先把它写进日志；没给的是那句话已经在日志里了（全屏界面收到话
/// 当场落盘）。
pub fn run(
    s: &mut Session,
    conn: &Conn,
    cwd: &Path,
    user: Option<&[u8]>,
    limits: &Limits,
    cancel: &Cancel,
    on: &mut dyn FnMut(Event<'_>),
) -> Outcome {
    let mut out = Outcome {
        end: End::Completed,
        failure: None,
        text: String::new(),
        usage: Usage::default(),
        requests: 0,
        paused: false,
    };
    if let Some(Err(e)) = user.map(|u| s.append(u)) {
        out.end = End::Failed;
        out.failure = Some(fail("other", format!("写不进会话日志：{e}")));
        return out;
    }
    // 后台任务表（阶段 3 P2）：一轮在跑时监视的行挂起来，下一次请求以前记下。
    if let Some(jobs) = s.jobs() {
        jobs.turn(true);
    }
    let timed_out = Arc::new(AtomicBool::new(false));
    let timer = limits
        .timeout
        .and_then(|t| start_timer(t, cancel.clone(), timed_out.clone()));
    // 起不了计时的线程（线程数到了上限）：每一步之间看一眼到点没有，到点照「到了时限」停；一次请求的半中间到点的要等它回来
    // （2026-11-28 帮手八十八：原来在这里 `expect`，单进程里就是整个程序结束）。
    let unwatched = limits
        .timeout
        .filter(|_| timer.is_none())
        .and_then(|t| std::time::Instant::now().checked_add(t));
    let stopped = |c: &Cancel| {
        if unwatched.is_some_and(|d| std::time::Instant::now() >= d) {
            timed_out.store(true, Ordering::SeqCst);
            c.cancel();
        }
        if timed_out.load(Ordering::SeqCst) {
            End::TimedOut
        } else if c.is_cancelled() {
            End::Interrupted
        } else {
            End::Completed
        }
    };
    // 回合开始换 MCP 服务的工具；服务交的说明和有效历史里的比，变了的记一条事实（[`crate::prompt::mcp_opened`]）。
    conn.refresh_mcp();
    if !conn.preset().is_bare()
        && let Some(context) = crate::prompt::mcp_opened(s.log(), &conn.mcp_blocks())
    {
        let _ = s.append(&crate::prompt::opened_record(&context));
    }
    crate::tooldir::tell(conn, cwd, on);
    // MCP 服务的工具过了上限没收全的，提示一句（审计 L-6）。
    for said in conn.mcp_servers().map(|s| s.untold()).unwrap_or_default() {
        on(Event::Notice(&said));
    }
    conn.settle_learned();
    steps(&mut out, s, conn, cwd, limits, cancel, on, &stopped);
    // 别的请求（手动压缩）不带这一轮最后那一次主请求的输出上限。
    conn.set_cap(None);
    if let Some((done, handle)) = timer {
        // 计时的线程收到就退；它已经退了也不碍事。
        let _ = done.send(());
        let _ = handle.join();
    }
    // 一轮结束记一条（重开时照它分开一轮轮）；有计划地停下、交给别的窗口的（阶段 3 P5）照「重启了」记，那边打开以后接着做。
    let restarted = cancel
        .is_restart()
        .then(|| record::end(record::RESTARTED, None));
    let _ = s.append(&restarted.unwrap_or_else(|| end_record(&out)));
    if let Some(jobs) = s.jobs() {
        jobs.turn(false);
    }
    out
}

/// 自己跑的一回合：发请求、跑工具，直到模型不再调工具（结果写进 `out`）。
#[allow(clippy::too_many_arguments)]
fn steps(
    out: &mut Outcome,
    s: &mut Session,
    conn: &Conn,
    cwd: &Path,
    limits: &Limits,
    cancel: &Cancel,
    on: &mut dyn FnMut(Event<'_>),
    stopped: &dyn Fn(&Cancel) -> End,
) {
    // 供应商报太长、刚压过要再来的这一次不再自动压（报了用量才知道压完多大）；供应商报太长的只压一回。
    let mut compacted = false;
    let mut overflowed = false;
    // 自动压缩连着几轮没成、暂停着（`breaker.rs`）：到线了才算，一轮算一次。
    let mut paused: Option<bool> = None;
    // 连着几次写到了输出上限（`truncated.rs`）。
    let mut truncations = 0u32;
    // 这一轮有过回答了：之后压缩完补的那几行照位置排（`refresh.rs`）。
    let mut replied = false;
    loop {
        // 经通道排着的调用（后台命令里发起的，CT-1）：每次发请求以前办掉，等模型的时候办不了。
        inner::serve(s, conn, cwd, &|| cancel.is_cancelled(), on);
        if limits.max_steps.is_some_and(|m| out.requests >= m) {
            out.end = End::MaxSteps;
            break;
        }
        // 模型用不上（配置里没有这一家、推不出地址、key 取不到）：不发，照旧程序「没有可用的模型」结束这一轮。
        if let Some(why) = conn.unusable() {
            out.end = End::Failed;
            out.failure = Some(fail("no_model", why));
            break;
        }
        // 现在的用量（估）：过了压缩线的先压（`prepare.rs`），放不下整份输出预留的这一次的回答压到窗口剩下的，过了起压线的在后台
        // 提前压。
        let mut used = compact::used(s, conn).ok();
        let over = used.zip(compact::line(conn)).is_some_and(|(u, l)| u > l);
        // 压完很快又到线、连着到了次数（`breaker.rs`）：这一次不压，暂停。
        if !compacted
            && over
            && !*paused.get_or_insert_with(|| breaker::paused(s))
            && breaker::refills(s) >= breaker::REFILLS
        {
            paused = Some(true);
            out.paused = true;
            on(Event::CompactPaused { failures: None });
        }
        if !compacted && over && paused == Some(false) {
            // 没有能压的（留下的尾巴就是全部）不算没成，照旧发（同旧程序：那时不到压缩的时候）。
            let failed = prepare::at_the_line(s, conn, (cwd, replied), &mut used, cancel, on)
                .filter(|f| f.class != "nothing_to_compact");
            if let Some(f) = &failed {
                on(Event::CompactFailed {
                    failure: f,
                    manual: false,
                });
            }
            if cancel.is_cancelled() {
                out.end = stopped(cancel);
                break;
            }
            // 没压成的这一轮出错结束（同旧程序：压缩失败那一行说了原因，这一轮不再发主请求）；连着到了次数的暂停。
            if failed.is_some() {
                let failures = breaker::failures(s).saturating_add(1);
                if failures >= breaker::PAUSE_AFTER {
                    on(Event::CompactPaused {
                        failures: Some(failures),
                    });
                }
                out.end = End::Failed;
                out.failure = Some(fail(breaker::CLASS, ""));
                break;
            }
        }
        // 暂停着、这一次明知放不下的不发（同旧程序 `Before::Refuse`）。
        if over
            && paused == Some(true)
            && let Some(why) = used.and_then(|u| prepare::wont_fit(conn, u))
        {
            out.end = End::Failed;
            out.failure = Some(fail(breaker::REFUSED, why));
            break;
        }
        prepare::before_request(s, conn, used, on);
        // 看不了图的模型：这一次请求里还没转述过的图先交给 `models.vision` 看（`sight.rs`）。
        sight::look(s, conn, cancel, out.requests == 0);
        out.requests += 1;
        // 挂起来的监视行这时记下：这一次请求带上它们（同旧程序内核 `watch.rs`）。
        if let Some(jobs) = s.jobs() {
            jobs.flush();
        }
        let answered = match request::request_again(s, conn, cancel, on, &mut out.usage) {
            Ok(r) => r,
            Err(f) if f.class == "context_too_long" && !overflowed && !cancel.is_cancelled() => {
                overflowed = true;
                out.requests -= 1;
                conn.set_cap(None);
                match compact::compact(s, conn, cancel, compact::Trigger::Overflow, None, on) {
                    Ok(_) => {
                        refresh::after_compaction(s, conn, cwd, replied);
                        compacted = true;
                        continue;
                    }
                    Err(e) => {
                        on(Event::CompactFailed {
                            failure: &e,
                            manual: false,
                        });
                        out.end = End::Failed;
                        out.failure = Some(f);
                        break;
                    }
                }
            }
            Err(f) => {
                out.end = match stopped(cancel) {
                    End::Completed => End::Failed,
                    e => e,
                };
                if out.end == End::Failed {
                    out.failure = Some(f);
                }
                break;
            }
        };
        compacted = false;
        out.usage.add(&answered.reply.usage);
        // 写到了输出上限的：调用一个不派，照留下的记（`truncated.rs`）。
        let short = truncated::short(&answered.reply);
        let kept = short.then(|| truncated::kept(&answered.reply));
        let reply = kept.as_ref().unwrap_or(&answered.reply);
        if (!short || !truncated::empty(reply))
            && let Err(e) = s.append(&record::assistant_cut(
                reply,
                &conn.label,
                Some(&answered.timing),
                answered.cut.as_ref(),
            ))
        {
            out.end = End::Failed;
            out.failure = Some(fail("other", format!("写不进会话日志：{e}")));
            break;
        }
        if short && truncated::empty(reply) {
            crate::price::bill::note(s, &reply.usage, &conn.label);
        }
        replied = true;
        on(Event::Replied {
            reply,
            first_ms: answered.first_ms,
            ms: answered.ms,
            cut: answered.cut.as_ref().map(|c| c.at),
        });
        out.text.clone_from(&reply.text);
        if short {
            match truncated::follow(&answered.reply, &mut truncations) {
                Ok(line) => {
                    // 写不进去的话下一次请求里没有这一句，她照样看得到留下的那一截。
                    let _ = s.append(line);
                    out.requests -= 1;
                    continue;
                }
                Err(f) => {
                    out.end = End::Failed;
                    out.failure = Some(f);
                    break;
                }
            }
        }
        truncations = 0;
        if reply.calls.is_empty() {
            break;
        }
        for call in &reply.calls {
            if let Err(f) = step::one(s, conn, cwd, call, cancel, on) {
                out.end = End::Failed;
                out.failure = Some(f);
                break;
            }
            crate::tooldir::tell(conn, cwd, on);
        }
        if out.end == End::Failed {
            break;
        }
        let end = stopped(cancel);
        if end != End::Completed {
            out.end = end;
            break;
        }
    }
}

/// 一轮结束的那一条（[`record::end`]）：照 `ask` 的说法，到了时限、到了请求次数上限的算打断。
pub fn end_record(out: &Outcome) -> Vec<u8> {
    let reason = match out.end {
        End::Completed => "completed",
        End::Failed => "error",
        End::Interrupted | End::TimedOut | End::MaxSteps => "interrupted",
    };
    let failure = out.failure.as_ref().map(|f| (f.class, f.detail.as_str()));
    record::end_paused(reason, failure, out.paused)
}

/// 到了时限就取消：交回叫它别等了的口子和线程；线程起不来的交回 `None`。
fn start_timer(
    t: Duration,
    cancel: Cancel,
    timed_out: Arc<AtomicBool>,
) -> Option<(crate::mpsc::Sender<()>, std::thread::JoinHandle<()>)> {
    let (tx, rx) = crate::mpsc::channel::<()>();
    let handle = std::thread::Builder::new()
        .name("timer".into())
        .stack_size(32 * 1024)
        .spawn(move || {
            if let Err(crate::mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(t) {
                timed_out.store(true, Ordering::SeqCst);
                cancel.cancel();
            }
        })
        .ok()?;
    Some((tx, handle))
}
