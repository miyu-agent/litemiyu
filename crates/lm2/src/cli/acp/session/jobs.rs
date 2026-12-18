//! 后台命令和子代理给手机应用（2026-12-04 帮手五十二，约定「核心经 ACP 补的几样（三续）」第十一节）：`_litemiyu/session/jobs/list`
//! 列这个会话派过的，`jobs/output` 取一条的输出，`jobs/stop` 停一个（同终端后台面板按 `x`：人停的，叫醒她），`stop_all` 全部停下
//! （在答的一句、后台命令、子代理一起停，这些回报不叫醒她）；派出去、结束了各发一条通知 `_litemiyu/session/jobs`（整份列表）。
//! `initialize` 声明 `_meta.litemiyu.jobs = 1`。
//!
//! 子代理再派的（孙辈，一层层往下）也在这个会话的列表里，每一项带 `parent`（2026-12-06 帮手九十八，`jobs = 2`，`nest.rs`）。
//!
//! 只有 Android 的程序编它（`session.rs` 里 `cfg(target_os = "android")`）。列表怎么拼、输出怎么截、字在 [`lm2_ui::remote::jobs`]
//! （本机的单元测试守着）；这里是薄壳：一个会话一块 [`Board`]（任务表、日志都不拿着，日志读到哪了），主线程照会话编号找它；读、停
//! 直接用任务表（一轮在跑时会话线程腾不出手，任务表本来就能跨线程用），停要等的另起线程。由模拟器上的走查守着。

use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use lm2_core::jobs::{JobError, Jobs, Notice, What};
use lm2_core::record::Record;
use lm2_core::store::{Log, Session};
use lm2_ui::json::Value;
use lm2_ui::remote::jobs::{self as remote, Live, Scan};
use lm2_ui::remote::undo::said;

use super::super::rpc::{self, obj, put};
use super::{Ctx, state};
use crate::cli::acp::Server;
use crate::cli::acp::children::agents::{self, INTERRUPT, SAY, Seen, UNVIEW, VIEW};

/// 方法名、通知名。
pub const LIST: &str = "_litemiyu/session/jobs/list";
pub const OUTPUT: &str = "_litemiyu/session/jobs/output";
pub const STOP: &str = "_litemiyu/session/jobs/stop";
pub const STOP_ALL: &str = "_litemiyu/session/stop_all";
pub const METHOD: &str = "_litemiyu/session/jobs";

mod nest;
pub use nest::{nested, nested_changed};

/// 约定的版本：`agentCapabilities._meta.litemiyu.jobs`（2：列表连孙辈，每一项带 `parent`）。
const VERSION: u64 = 2;

/// 握手的能力里加上 `_meta.litemiyu.jobs`（已经有 `_meta.litemiyu` 的接在里面）。
pub fn declared(capabilities: &mut Value) {
    if capabilities["_meta"]["litemiyu"].is_null() {
        put(capabilities, "_meta", obj([("litemiyu", obj([]))]));
    }
    put(
        &mut capabilities["_meta"]["litemiyu"],
        "jobs",
        VERSION.into(),
    );
}

/// 一个会话的：任务表、日志（会话歇下、关掉时跟着没，这里不拿着），日志读到哪了。
pub struct Board {
    id: String,
    ctx: Arc<Ctx>,
    jobs: Weak<Jobs>,
    log: Weak<Log>,
    scan: Mutex<Scan>,
    /// 子代理派的那几层：子会话编号、它的日志读到哪了（`nest.rs`）。
    kids: Mutex<Vec<(String, Scan)>>,
}

/// 开着的会话的那一块（歇下、关掉的下一次有新的一块进来时去掉）。
static BOARDS: Mutex<Vec<Arc<Board>>> = Mutex::new(Vec::new());

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 会话线程起来时（`woke.rs` 的 `wake_on`）：这个会话记一块新的，交回它（回报落了盘照它发通知）。没有任务表的没有。
pub fn attach(ctx: &Arc<Ctx>, id: &str, session: &Session) -> Option<Arc<Board>> {
    let board = Arc::new(Board {
        id: id.to_owned(),
        ctx: Arc::clone(ctx),
        jobs: Arc::downgrade(session.jobs()?),
        log: Arc::downgrade(session.log()),
        scan: Mutex::new(Scan::default()),
        kids: Mutex::new(Vec::new()),
    });
    let mut boards = locked(&BOARDS);
    boards.retain(|b| b.id != id && b.jobs.strong_count() > 0);
    boards.push(Arc::clone(&board));
    Some(board)
}

/// 会话 `id` 的那一块（会话醒着的）。
fn of(id: &str) -> Option<Arc<Board>> {
    let boards = locked(&BOARDS);
    let board = boards
        .iter()
        .find(|b| b.id == id && b.jobs.strong_count() > 0);
    board.cloned()
}

/// 会话 `session` 派的子代理 `job`：它的子会话、标题（`peers.rs` 给发话那一步写发给了谁）；没有的是 `None`。
pub fn agent(session: &str, job: &str) -> Option<(String, String)> {
    let jobs = of(session)?.jobs.upgrade()?;
    let link = jobs.agent_link(job)?;
    let title = jobs.list().into_iter().find(|l| l.job == job);
    Some((
        link.session.clone(),
        title.map(|l| l.title).unwrap_or_default(),
    ))
}

/// 这一刻（毫秒，从 1970 年起）。
fn now() -> u64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
}

impl Board {
    /// 日志里新写的几行读进来（只往后读）。
    fn catch_up(scan: &mut Scan, log: &Log) {
        let mut buf = Vec::new();
        while scan.lines < log.len() {
            let at = scan.lines;
            scan.lines += 1;
            if log.read(at, &mut buf).is_err() {
                continue;
            }
            let Ok(light) = Record::parse(&buf, true) else {
                continue;
            };
            match Scan::wants_args(&light) {
                true => match Record::parse(&buf, false) {
                    Ok(full) => scan.feed(&full),
                    Err(_) => scan.feed(&light),
                },
                false => scan.feed(&light),
            }
        }
    }

    /// 整份列表（带 `sessionId`）：会话已经歇下、关掉的，编进程序的字读不懂的没有。
    fn snapshot(&self, scan: &mut Scan) -> Option<Value> {
        let (jobs, log) = (self.jobs.upgrade()?, self.log.upgrade()?);
        let words = self.ctx.usage.as_deref()?;
        Self::catch_up(scan, &log);
        let listed = jobs.list();
        let known = |job: &str| jobs.known(job);
        let peek = |job: &str| nest::peek_of(&*jobs.agent_link(job)?);
        let doing = |job: &str| agents::doing(&self.id, job);
        let live = Live {
            listed: &listed,
            known: &known,
            peek: &peek,
            doing: &doing,
            talkable: &lm2_core::agents::runner::control::talkable,
            now: now(),
        };
        let out = remote::snapshot(words, scan, &live);
        let mut out = self.grow(words, out);
        put(&mut out, "sessionId", self.id.as_str().into());
        Some(out)
    }

    /// 列表里记着 `job` 是子代理（以前的运行里派的、孙辈也认）。
    fn agent_seen(&self, job: &str) -> bool {
        let mine = locked(&self.scan)
            .seen()
            .iter()
            .any(|s| s.job == job && s.agent);
        mine || self.seen_nested(job).is_some_and(|s| s.agent)
    }

    /// 变了一项：发整份列表。
    fn changed(&self, scan: &mut Scan, job: &str) {
        if let Some(mut out) = self.snapshot(scan) {
            put(&mut out, "changed", job.into());
            self.ctx.rpc.notify(METHOD, out);
        }
    }

    /// 任务表落了盘的一条（`wake_on` 交来，在回报的那条线程上）：结束了的（命令、子代理）发通知；监视的一批行、子代理的留言不发。
    pub fn noticed(&self, notice: &Notice) {
        if matches!(notice.what, What::Ended { .. } | What::Agent { .. }) {
            self.changed(&mut locked(&self.scan), &notice.job);
        }
    }
}

/// 一步的结果是放到后台、派了子代理的（`StepDone` 给人看的那一句）：调用编号、代号、几格。别的交回 `None`。
pub type Started = (String, &'static str, Vec<(&'static str, String)>);

/// 照 `StepDone`、`InnerDone` 认派出去了一个（`wire.rs` 在报这一步的结果以前调，报完了交给 [`dispatched`]）。
pub fn started(e: &lm2_core::turn::Event<'_>) -> Option<Started> {
    use lm2_core::turn::Event;
    // 经命令派的子代理（`tool agent`，CT-5 的内层调用）同原生的那一步（AD-104）。
    let (Event::StepDone {
        id,
        said: Some(said),
        ..
    }
    | Event::InnerDone {
        id,
        said: Some(said),
        ..
    }) = e
    else {
        return None;
    };
    matches!(
        said.key,
        "shell/background" | "shell/moved" | "agent/started" | "send_message/sent"
    )
    .then(|| ((*id).to_owned(), said.key, said.fields.clone()))
}

/// 派出去了一个（这一步的 `tool_call_update` 报完了）：记下、发通知。结果还没写进日志，命令照已经写进日志的那次调用读。
pub fn dispatched(session: &str, (call, key, fields): Started) {
    let Some(board) = of(session) else {
        return;
    };
    let field = |name: &str| {
        (fields.iter())
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.clone())
    };
    // 给报完了的子代理发了话、它又干起活来（第十五节）：照编号认是这个会话的子代理的，发一条（`agent_resumed` 已经办完了）。
    if key == "send_message/sent" {
        let to = field("to").unwrap_or_default();
        let ours = board
            .jobs
            .upgrade()
            .is_some_and(|j| j.agent_link(&to).is_some());
        if ours {
            board.changed(&mut locked(&board.scan), &to);
        }
        return;
    }
    let Some(job) = field("job") else {
        return;
    };
    let mut scan = locked(&board.scan);
    if let Some(log) = board.log.upgrade() {
        Board::catch_up(&mut scan, &log);
    }
    scan.dispatched(&call, key, &field, now());
    board.changed(&mut scan, &job);
}

/// 子代理 `job` 在做什么变了（`agents.rs`）：这一刻还在跑的，发整份列表。
pub fn touched(session: &str, job: &str) {
    let Some(board) = of(session) else {
        return;
    };
    let Some(own) = board.jobs.upgrade() else {
        return;
    };
    let running = board.table_of(&own, job).and_then(|j| j.known(job));
    if running != Some(true) {
        return;
    }
    // 派它的那一步还没报完（列表里还没有它的子会话、名字）的不发：派出去的那一条通知（`dispatched`）随后就到，带着这时的状态。
    // 孙辈不另等（它派出去的那一条在 `nest.rs` 照它的上一级的那一步发）。
    let nested = own.known(job).is_none();
    let mut scan = locked(&board.scan);
    if nested || scan.seen().iter().any(|s| s.job == job) {
        board.changed(&mut scan, job);
    }
}

/// 停一个、全部停下最多一起等多久以前回（任务表每一条最多等 10 秒）。另起的线程的栈。
const STACK: usize = 256 * 1024;

impl Server {
    /// `_litemiyu/session/jobs/…`、`stop_all`：认会话（歇下了的先叫起来），列、取输出当场回，停的另起线程、停完了回。
    pub(in crate::cli::acp) fn jobs_ext(&mut self, method: &str, id: &Value, params: &Value) {
        let Some(at) = self.find(params) else {
            return self.not_found(id, params);
        };
        if self.wake(at, id, params).is_none() {
            return;
        }
        let found =
            of(&self.sessions[at].id).and_then(|b| Some((b.jobs.upgrade()?, b.log.upgrade()?, b)));
        let Some((jobs, log, board)) = found else {
            return self.not_found(id, params);
        };
        if method == STOP_ALL {
            return self.stop_all(at, id, (jobs, log));
        }
        if method == LIST {
            return match board.snapshot(&mut locked(&board.scan)) {
                Some(out) => self.rpc().result(id, out),
                None => internal(&self.ctx, id, "words not loaded"),
            };
        }
        let Some(job) = params["job"].as_str() else {
            return bad_value(&self.ctx, id, "job");
        };
        // 孙辈照它所在那一层的任务表办（`nest.rs`）；那一层歇下了、以前的运行里派的照日志认（结束了的）。
        let (jobs, running) = match board.table_of(&jobs, job) {
            Some(table) => {
                let running = table.known(job).unwrap_or(false);
                (table, running)
            }
            None if board.seen_nested(job).is_some() => (jobs, false),
            None => return ended(&self.ctx, id, rpc::INVALID_PARAMS, ("job", "unknown_job")),
        };
        match method {
            VIEW | UNVIEW => self.view(method, id, (&board, &jobs), job),
            SAY | INTERRUPT => {
                let agent = jobs.agent_link(job).is_some() || board.agent_seen(job);
                agents::talk(
                    &self.ctx,
                    method,
                    (id, params),
                    (&board.id, &jobs, job, agent),
                );
            }
            OUTPUT => self.output(id, params, (&board, &jobs), (job, running)),
            STOP if !running => ended(&self.ctx, id, rpc::INVALID_REQUEST, ("", "job_ended")),
            STOP => self.stop_one(id, jobs, job.to_owned()),
            _ => self
                .rpc()
                .error(id, rpc::NO_METHOD, "Method not found", None),
        }
    }

    /// 切进去看子代理、不看了（第十五节，`children/agents/view.rs`）：不是子代理的回 `not_agent`。
    fn view(&self, method: &str, id: &Value, (board, jobs): (&Board, &Arc<Jobs>), job: &str) {
        let (seen, reason) = {
            let mut scan = locked(&board.scan);
            // 列表里它结束的原因（孙辈照上一级的写过了，AD-72）：切进去时它收摊写的回报照它写（帮手一百一十四）。
            let all = board.snapshot(&mut scan).unwrap_or_default();
            let row = (all["jobs"].as_array().into_iter().flatten()).find(|j| j["job"] == job);
            let reason = row.and_then(|j| j["reason"].as_str()).map(str::to_owned);
            (scan.seen().iter().find(|s| s.job == job).cloned(), reason)
        };
        let seen = seen.or_else(|| board.seen_nested(job));
        let agent = jobs.agent_link(job).is_some() || seen.as_ref().is_some_and(|s| s.agent);
        if !agent {
            return ended(&self.ctx, id, rpc::INVALID_PARAMS, ("job", "not_agent"));
        }
        let seen = seen.unwrap_or_default();
        let seen = Seen {
            session: seen.session,
            fork: seen.fork,
            title: seen.title,
            reason,
        };
        let parent = board.id.as_str();
        agents::request(&self.ctx, method, (id, parent, job), (jobs, seen));
    }

    /// `jobs/output`：后台命令读末尾，子代理读它最近说的一段。
    fn output(
        &self,
        id: &Value,
        params: &Value,
        (board, jobs): (&Board, &Arc<Jobs>),
        (job, running): (&str, bool),
    ) {
        let Some(max) = remote::max_bytes(params) else {
            return bad_value(&self.ctx, id, "maxBytes");
        };
        let Some(words) = self.ctx.usage.as_deref() else {
            return internal(&self.ctx, id, "words not loaded");
        };
        let agent = {
            let mut scan = locked(&board.scan);
            if let Some(log) = board.log.upgrade() {
                Board::catch_up(&mut scan, &log);
            }
            scan.seen()
                .iter()
                .find(|s| s.job == job)
                .map(|s| (s.agent, s.session.clone()))
        };
        let agent = agent.or_else(|| board.seen_nested(job).map(|s| (s.agent, s.session)));
        let out = match (jobs.agent_link(job), agent) {
            (Some(link), _) => {
                let peek = (link.log)()
                    .map(|log| {
                        remote::Peek::of(lm2_core::jobs::peek(&log), lm2_core::jobs::doing(&log))
                    })
                    .unwrap_or_default();
                remote::agent_output(job, &peek, Some(&link.session), max)
            }
            // 以前的运行里派的子代理：子会话不在这一头，同 AI 用 `jobs output` 读到的一样是空的。
            (None, Some((true, session))) => {
                remote::agent_output(job, &remote::Peek::default(), session.as_deref(), max)
            }
            _ => {
                let text = jobs.output_tail(job);
                let size = std::fs::metadata(jobs.output_path(job))
                    .ok()
                    .map(|m| m.len());
                let shown = (text.as_deref(), size, jobs.cleared(job));
                remote::command_output(words, (job, running), shown, max)
            }
        };
        self.rpc().result(id, out);
    }

    /// `jobs/stop`：人停的（叫醒她，同终端后台面板按 `x`），等它收好尾（回报写进了会话）才回。
    fn stop_one(&self, id: &Value, jobs: Arc<Jobs>, job: String) {
        let (ctx, request) = (Arc::clone(&self.ctx), id.clone());
        let spawned = spawn(move || match jobs.stop(&job, false) {
            Ok(()) => {
                let out = obj([
                    ("job", job.as_str().into()),
                    ("state", "stopped".into()),
                    ("reason", "stopped".into()),
                ]);
                ctx.rpc.result(&request, out);
            }
            Err(JobError::Ended) => ended(&ctx, &request, rpc::INVALID_REQUEST, ("", "job_ended")),
            Err(JobError::Unknown) => {
                ended(&ctx, &request, rpc::INVALID_PARAMS, ("job", "unknown_job"))
            }
        });
        if let Err(e) = spawned {
            internal(&self.ctx, id, &e.to_string());
        }
    }

    /// `stop_all`：当场停下在答的一句（同 `session/cancel`），叫醒的一轮先不开；另起线程把在跑的后台命令、子代理一个个停下（人停的，
    /// 和终端 `/stop` 同一段，[`remote::stop_running`]），停完了以前落盘的回报都不叫醒她（[`super::State::hushed`]，同终端 `/stop`
    /// 清掉还没带上的回报），回停了几个。
    fn stop_all(&self, at: usize, id: &Value, (jobs, log): (Arc<Jobs>, Arc<Log>)) {
        let handle = &self.sessions[at];
        // 循环、定时触发一起停（同终端 `/stop`，`looping.rs`）：先停，停的时候不再到点。
        let looped = super::looping::stop(&handle.id);
        let (cancels, before) = {
            let mut s = state(&handle.state);
            let before = std::mem::replace(&mut s.hushed, u64::MAX);
            (s.cancels(false), before)
        };
        let turn = !cancels.is_empty();
        // 同 `session/cancel`：在跑的那一轮和排着的那一句一起停（主线 CT-9j）；拿出来以后再取消（取消时会话线程要拿这把锁收尾）。
        for cancel in cancels {
            cancel.cancel();
        }
        let (ctx, request, shared) = (Arc::clone(&self.ctx), id.clone(), Arc::clone(&handle.state));
        let spawned = spawn(move || {
            let (commands, agents) = remote::stop_running(&jobs);
            state(&shared).hushed = log.len() as u64;
            let out = obj([
                ("turn", turn.into()),
                ("commands", commands.into()),
                ("agents", agents.into()),
                ("loop", looped.into()),
            ]);
            ctx.rpc.result(&request, out);
        });
        if let Err(e) = spawned {
            state(&handle.state).hushed = before;
            internal(&self.ctx, id, &e.to_string());
        }
    }
}

/// 起一条办停的线程。
fn spawn(f: impl FnOnce() + Send + 'static) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("acp-jobs".into())
        .stack_size(STACK)
        .spawn(f)
}

/// `data`：`{"field", "reason"}`（`field` 空的不带）。
pub(in crate::cli::acp) fn data((field, reason): (&str, &str)) -> Value {
    let mut data = obj([("reason", reason.into())]);
    if !field.is_empty() {
        put(&mut data, "field", field.into());
    }
    data
}

/// 没有这一条、已经结束了：话照终端停一个找不到时的那一句（「任务已结束」）。
pub(in crate::cli::acp) fn ended(ctx: &Ctx, id: &Value, code: i64, reason: (&str, &str)) {
    let message = ctx
        .usage
        .as_deref()
        .map_or("job ended", remote::already_ended);
    ctx.rpc.error(id, code, message, Some(data(reason)));
}

/// 参数不对：`-32602`，话照别的扩展方法的「值不对」。
pub(in crate::cli::acp) fn bad_value(ctx: &Ctx, id: &Value, field: &str) {
    let message = said(ctx.words.code(), "bad_value", field);
    ctx.rpc.error(
        id,
        rpc::INVALID_PARAMS,
        &message,
        Some(data((field, "bad_value"))),
    );
}

/// 办不成（编进程序的字读不懂、起不了线程）：`-32603`。
fn internal(ctx: &Ctx, id: &Value, why: &str) {
    ctx.rpc
        .error(id, rpc::INTERNAL, why, Some(data(("", "internal"))));
}
