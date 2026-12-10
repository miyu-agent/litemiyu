//! 后台任务表（阶段 3 P2，照 litemiyu `02f0b081` 的 `lm-engine/src/session/jobs.rs`、内核 `session/jobs.rs`、`watch.rs`）：
//! `shell` 放到后台的命令（`run_in_background`、`watch`、前台到时挪过去的）活过起它的那一次调用，由这里管。一个会话一张
//! （[`Jobs`]，会话那一头拿着：全屏界面的 `Live`、`ask`、ACP），子会话（阶段 3 P1）有自己的一张、编号前面带它在父会话里的编号。
//!
//! - 编号照日志往后数（[`Jobs::next_id`]）：头一回派的时候扫一遍日志里用过的最大编号，`j1`、`j2`……，子会话是 `j2.1`。
//! - 输出一直写进会话目录的 `jobs/<编号>.out`，不截，每条至多 100 MiB、一个会话加起来至多 500 MiB（[`run`]、`budget.rs`）；结束了
//!   数出有多少个字、留最后一段（回报里直接带上）。
//! - 结束了、监视的命令出了一批行：照旧程序的字拼成一块（[`render`]），当一句「别处来的话」写进日志（`k` 是 `user`，另记
//!   `job`、`report` 这几格给界面重开会话时画），再告诉会话那一头（[`Notice`]）：叫不叫醒她照旧程序（`wakes`）。
//! - 起它的那次调用的结果落盘以前就结束了的（`echo`），先扣下，那条结果落了盘（[`Jobs::landed`]）再交，免得回报排在调用的
//!   结果前面。
//! - 一轮在跑的时候到的监视行不一批一条：同一条命令的合在一起，下一次请求以前（[`Jobs::flush`]）、回合结束时记下。
//! - 停：人停的（面板里按 `x`）叫醒她，她自己用 `jobs` 停的不叫醒；会话停下（`/new` 闲着的、关窗口、`ask` 收尾）在跑的各记一条
//!   `restarted`（不叫醒），再整组杀掉（[`Jobs::close`]）。程序退出前 [`stop_all`] 把每一张都这样收掉。
//! - 开会话造表时照日志记下以前的运行里派的（[`past`]，2026-11-27 帮手四十三）：`jobs list` 列得出、`jobs output` 读得到；上一次
//!   运行没跑完就没了的后台命令补一条 `aborted`（同旧程序载入时补的）。
//! - 程序被 `kill -9` 时，后台命令照样跟着没：每条命令的进程组里先起一个看门的（[`run::start`]，同旧程序 `lifeline`）。
//!
//! 和旧程序不一样的：输出不另存成 blob（`jobs/<编号>.out` 就是那一份）。

mod agents;
mod batch;
mod budget;
mod busy;
mod manage;
mod past;
pub(crate) mod place;
mod pulse;
pub(crate) mod render;
pub(crate) mod run;
mod sink;
#[cfg(test)]
mod tests;

use crate::mpsc;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use crate::store::Log;
pub use agents::{AgentLink, Peek, Report, latest, peek, used};
#[cfg(feature = "migrate")]
pub(crate) use agents::{message_line, report_line};
pub use batch::Batch;
pub use budget::TOTAL as OUTPUT_TOTAL;
pub use manage::{JobError, Listed};
pub use pulse::{Now, Pulse};
pub use render::Why;

/// 后台命令最多跑多久，出厂的（`jobs.max_running`，同旧程序：30 分钟）。
pub const LONGEST: Duration = Duration::from_secs(30 * 60);
/// `jobs.max_running` 能写的范围，秒（同旧程序：1 分钟到 2 小时）。
const LONGEST_RANGE: (u64, u64) = (60, 7200);
/// 一条监视最近一小时最多记几批（同旧程序 `CHATTY`）：记满了再来的不记，停下报 `too_chatty`。
const CHATTY: usize = 120;
/// `jobs list` 列最近结束的几个（同旧程序 `RECENT`）。
pub(super) const RECENT: usize = 5;
/// 人停、她停一个任务最多等它收好尾多久。
pub(super) const STOP_WAIT: Duration = Duration::from_secs(10);

/// 一张表的事交给会话那一头：回报、一批行落了盘（`seq` 是那一行的序号，从 1 数），叫不叫醒她。
pub type Notify = Arc<dyn Fn(Notice) + Send + Sync>;

/// 落了盘的一条（[`Notify`]）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// 日志的第几行（从 1 数）。
    pub seq: u64,
    pub job: String,
    /// 这一条会叫醒她（闲着的开一轮，正忙的下一次请求带上、回合结束还没带上的接着开一轮）。
    pub wakes: bool,
    pub what: What,
}

/// 落了盘的是什么。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// 后台命令结束了：原因（`exited`、`stopped`……）、退出码、信号、用时。
    Ended {
        reason: &'static str,
        exit: Option<i32>,
        signal: Option<i32>,
        ms: Option<u64>,
    },
    /// 监视的命令出了一批行：这一批的字、原来几行。
    Lines { text: String, lines: u64 },
    /// 子代理报回来了（阶段 3 P1）：为什么报（`done`、`stopped`、`undone`、`aborted`）、它交回来的回答、子会话。
    Agent {
        reason: &'static str,
        text: String,
        session: String,
    },
    /// 子代理给这个会话留言了（阶段 3 P1，`send_message` 写 `parent`）：说的字、子会话。
    Message { text: String, session: String },
    /// 报完了的子代理又在跑了、又歇着了（SA-1a，`running.rs`）：不落盘，`seq` 是 0，不叫醒她。
    Running { session: String, running: bool },
}

/// 一条后台命令在表里的样子。
struct Entry {
    id: String,
    title: String,
    /// 起它的那次调用。
    call: String,
    started: Instant,
    /// 结束了：原因、用时。
    ended: Option<(&'static str, Duration)>,
    /// 叫等它的那条线程停下（结束了的没有）。
    control: Option<mpsc::Sender<run::Ctl>>,
    /// 监视的：最近一小时记下的几批是什么时候，记满了停过了没有。
    batches: Vec<Instant>,
    chatty: bool,
    /// 起它的那次调用的结果落在日志的第几行（撤掉那一轮时照它认）。
    line: Option<usize>,
    /// 派它的那一轮撤掉了：回报不进请求（同旧程序「派它的那一轮撤掉了的不渲染」）。
    hidden: bool,
    /// 是子代理（阶段 3 P1）：子会话那一头。
    agent: Option<Arc<AgentLink>>,
    /// 以前的运行里派的子代理（[`past`]：没有子会话那一头，只列）：它的子会话。
    was_agent: Option<String>,
}

/// 锁后面的。
#[derive(Default)]
struct State {
    /// 用过的最大编号（最后一段）；还没扫过日志的是 `None`。
    used: Option<u64>,
    entries: Vec<Entry>,
    /// 一轮在跑：监视的行挂起来，下一次请求以前合成一条记下。
    turn: bool,
    /// 挂起来的监视行：哪一条、合好的一批。
    pending: Vec<(String, Batch)>,
    /// 起了命令、结果还没落盘的调用。
    unlanded: Vec<String>,
    /// 扣着的：哪次调用的、要写的记录、落了盘以后的通知（序号先空着）。
    held: Vec<(String, Vec<u8>, Notice)>,
    /// 记了结束、回报还没交出去（没扣下、没落盘告诉会话那一头）的有几条：[`Jobs::running`] 照在跑算。不算的话别的线程在这中间
    /// 看到「都结束了」却等不到回报（`ask` 照它收尾，叫醒她的那一条就丢了）。
    reporting: usize,
    /// 停下了：不再收新的。
    closed: bool,
}

/// 一个会话的后台任务表。
pub struct Jobs {
    log: Arc<Log>,
    /// 会话目录：输出写在它下面的 `jobs/`。
    dir: PathBuf,
    /// 子会话的编号前缀（它在父会话里的编号，阶段 3 P1）：主会话没有。
    prefix: Option<String>,
    /// 读 `jobs.max_running` 的配置：没有的照出厂的。
    config: Option<PathBuf>,
    /// 日志只在内存里的会话（应急模式，阶段 3 的 P14）：输出也放在内存里，照编号（[`place::Place`]）。平常的没有。
    memory: Option<Mutex<Vec<(String, place::Held)>>>,
    state: Mutex<State>,
    /// 有一条记了结束（命令退出、被停，子代理报回来了）：在 `jobs output` 带 `wait` 等着的（[`Jobs::wait_end`]）当场醒（2026-11-28
    /// 帮手六十九）。和 [`Jobs::state`] 那把锁配着用。
    settled: Condvar,
    notify: Mutex<Option<Notify>>,
    /// 会话的「还有事在运行」（[`crate::store::Busy`]，SA-1b）：没报完的子代理有几个照表记进去。会话外面造的表没有。
    busy: Mutex<Option<Arc<crate::store::Busy>>>,
}

/// 开着的每一张（[`stop_all`] 照它收）。
static TABLES: Mutex<Vec<Weak<Jobs>>> = Mutex::new(Vec::new());

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // 拿着锁的一方不会在锁里出错退出，中毒了照样接着用。
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 截回报的正文（阶段 3 P1，[`crate::agents::cut`]）：同监视的行的截法（同旧程序 `Reports::cut`），上限是 `chars` 个字。
pub(crate) fn cut_report(text: &str, chars: usize) -> (String, bool) {
    batch::cut(text, chars)
}

/// 程序退出前：每一张表都有计划地停下（在跑的记 `restarted`、整组杀），交回停了几条还在跑的。几张表共用一个期限（[`STOP_WAIT`]），
/// 已经停下过的表不再等（2026-11-27 帮手四十三：原来一张表一个 10 秒，几张表连着等）。
pub fn stop_all() -> usize {
    stop_all_by(Instant::now() + STOP_WAIT)
}

/// 同 [`stop_all`]，等到 `deadline` 为止（2026-11-27 帮手四十七：收到信号退出时照收尾的总期限，不等满 10 秒）。
pub fn stop_all_by(deadline: Instant) -> usize {
    let tables: Vec<Arc<Jobs>> = locked(&TABLES).iter().filter_map(Weak::upgrade).collect();
    tables.iter().map(|t| t.close_by(deadline)).sum()
}

impl Jobs {
    /// 一张新表：日志是 `log`、会话目录是 `dir`；`config` 是配置文件（读 `jobs.max_running`）。
    pub fn new(
        log: Arc<Log>,
        dir: &Path,
        prefix: Option<String>,
        config: Option<PathBuf>,
    ) -> Arc<Jobs> {
        let memory = log.in_memory().then(|| Mutex::new(Vec::new()));
        let jobs = Arc::new(Jobs {
            log,
            dir: dir.to_path_buf(),
            prefix,
            config,
            memory,
            state: Mutex::new(State::default()),
            settled: Condvar::new(),
            notify: Mutex::new(None),
            busy: Mutex::new(None),
        });
        // 以前的运行里派的（同旧程序照日志列，没跑完就没了的补 `aborted`）：日志只在内存里的会话是新开的，没有以前。
        if jobs.memory.is_none() {
            jobs.recall();
        }
        let mut tables = locked(&TABLES);
        tables.retain(|t| t.strong_count() > 0);
        tables.push(Arc::downgrade(&jobs));
        jobs
    }

    /// 落了盘的交给 `notify`（会话那一头：全屏界面推给界面、叫醒会话线程；`ask` 记着等）。
    pub fn on_notice(&self, notify: Notify) {
        *locked(&self.notify) = Some(notify);
    }

    /// 不再告诉会话那一头（会话线程要退出了：交给它的通道放掉，它才收得到「没人再交了」）。
    pub fn forget_notice(&self) {
        *locked(&self.notify) = None;
    }

    fn state(&self) -> MutexGuard<'_, State> {
        locked(&self.state)
    }

    /// 后台命令最多跑多久：配置里的 `jobs.max_running`（`30m`、`2h`、秒数），写得不对、超出范围的照出厂的。
    pub fn longest(&self) -> Duration {
        let Some(file) = &self.config else {
            return LONGEST;
        };
        let text = std::fs::read_to_string(file).unwrap_or_default();
        let doc = crate::toml::parse(text.trim_start_matches('\u{feff}')).ok();
        let written = doc.as_ref().and_then(|d| d.get(&["jobs", "max_running"]));
        let seconds = match written {
            Some(crate::toml::Value::Str(s)) => render::seconds(s),
            Some(crate::toml::Value::Int(n)) => u64::try_from(*n).ok(),
            _ => None,
        };
        match seconds {
            Some(s) if (LONGEST_RANGE.0..=LONGEST_RANGE.1).contains(&s) => Duration::from_secs(s),
            _ => LONGEST,
        }
    }

    /// 领下一个编号：头一回照日志里用过的最大编号往下数。
    fn next_id(&self, state: &mut State) -> String {
        let used = *state.used.get_or_insert_with(|| self.scan_used());
        state.used = Some(used + 1);
        match &self.prefix {
            Some(p) => format!("{p}.{}", used + 1),
            None => format!("j{}", used + 1),
        }
    }

    /// 日志里用过的最大编号（最后一段）：工具结果给人看的那一句、回报那一条记着的 `"job":"…"`。
    fn scan_used(&self) -> u64 {
        let mut max = 0;
        let mut buf = Vec::new();
        let want = match &self.prefix {
            Some(p) => format!("{p}."),
            None => "j".to_owned(),
        };
        for i in 0..self.log.len() {
            if self.log.read(i, &mut buf).is_err() {
                continue;
            }
            for n in render::job_numbers(&buf, &want) {
                max = max.max(n);
            }
        }
        max
    }

    /// 输出文件在哪。
    pub fn output_path(&self, job: &str) -> PathBuf {
        self.dir.join("jobs").join(format!("{job}.out"))
    }

    /// 输出在哪：平常是 [`Jobs::output_path`]，日志只在内存里的会话放在内存里。
    pub(crate) fn output_place(&self, job: &str) -> place::Place {
        let Some(memory) = &self.memory else {
            return place::Place::File(self.output_path(job));
        };
        let mut held = locked(memory);
        let bytes = match held.iter().find(|(id, _)| id == job) {
            Some((_, bytes)) => Arc::clone(bytes),
            None => {
                let bytes = Arc::new(Mutex::new(Vec::new()));
                held.push((job.to_owned(), Arc::clone(&bytes)));
                bytes
            }
        };
        place::Place::Memory(bytes)
    }

    /// 起好的命令登记进表：领编号、交回编号和等它的那条线程要的。会话停下了的收不下。
    fn register(
        &self,
        title: &str,
        call: &str,
    ) -> Result<(String, mpsc::Receiver<run::Ctl>), std::io::Error> {
        let mut state = self.state();
        if state.closed {
            return Err(std::io::Error::other("the session stopped"));
        }
        let id = self.next_id(&mut state);
        let (control, ctl) = mpsc::channel();
        state.entries.push(Entry {
            id: id.clone(),
            title: title.to_owned(),
            call: call.to_owned(),
            started: Instant::now(),
            ended: None,
            control: Some(control),
            batches: Vec::new(),
            chatty: false,
            line: None,
            hidden: false,
            agent: None,
            was_agent: None,
        });
        state.unlanded.push(call.to_owned());
        Ok((id, ctl))
    }

    /// 起它的那次调用的结果落了盘：扣着的交出去。
    pub fn landed(&self, call: &str) {
        let line = self.log.len().checked_sub(1);
        let held: Vec<(Vec<u8>, Notice)> = {
            let mut state = self.state();
            state.unlanded.retain(|c| c != call);
            for entry in state.entries.iter_mut().filter(|e| e.call == call) {
                entry.line = line;
            }
            let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut state.held)
                .into_iter()
                .partition(|(c, ..)| c == call);
            state.held = rest;
            mine.into_iter().map(|(_, r, n)| (r, n)).collect()
        };
        for (record, notice) in held {
            self.deliver(&record, notice);
        }
    }

    /// 一轮开始了、结束了：结束时挂起来的监视行记下。
    pub fn turn(&self, running: bool) {
        self.state().turn = running;
        if !running {
            self.flush();
        }
    }

    /// 下一次请求以前：挂起来的监视行一条命令一条记下。
    pub fn flush(&self) {
        let pending = std::mem::take(&mut self.state().pending);
        for (job, batch) in pending {
            self.lines_now(&job, batch);
        }
    }

    /// 写进日志，告诉会话那一头。写不进去的什么都不交（日志写不进去时别处也会报错）。
    fn deliver(&self, record: &[u8], mut notice: Notice) {
        let Ok(at) = self.log.append(record) else {
            return;
        };
        notice.seq = at as u64 + 1;
        let notify = locked(&self.notify).clone();
        if let Some(notify) = notify {
            notify(notice);
        }
    }

    /// 交一条：起它的那次调用的结果还没落盘的先扣下。
    fn hand(&self, call: &str, record: Vec<u8>, notice: Notice) {
        {
            let mut state = self.state();
            if state.unlanded.iter().any(|c| c == call) {
                state.held.push((call.to_owned(), record, notice));
                return;
            }
        }
        self.deliver(&record, notice);
    }

    /// 等它的那条线程报它结束了（自己退出、被停）：记下、拼回报、交出去。表里没有、已经报过的不报。
    fn ended(&self, job: &str, how: &run::Ended) {
        let (title, call, hidden) = {
            let mut state = self.state();
            let Some(entry) = state.entries.iter_mut().find(|e| e.id == job) else {
                return;
            };
            if entry.ended.is_some() {
                return;
            }
            entry.ended = Some((how.why.reason(), how.took));
            entry.control = None;
            let found = (entry.title.clone(), entry.call.clone(), entry.hidden);
            state.reporting += 1;
            found
        };
        self.settled.notify_all();
        let record = render::report(job, &title, how, hidden);
        let notice = Notice {
            seq: 0,
            job: job.to_owned(),
            wakes: how.why.wakes(),
            what: What::Ended {
                reason: how.why.reason(),
                exit: how.exit,
                signal: how.signal,
                ms: Some(how.took.as_millis() as u64),
            },
        };
        self.hand(&call, record, notice);
        self.handed();
    }

    /// 一条记了结束的回报交出去了（扣下了，或者落了盘、告诉了会话那一头）。
    fn handed(&self) {
        let mut state = self.state();
        state.reporting = state.reporting.saturating_sub(1);
        drop(state);
        // 等着的（`jobs output` 的 `wait`）要等回报落了盘才回：不然回报晚于下一次请求，答完了又被它叫醒多开一轮。
        self.settled.notify_all();
    }

    /// 监视的命令攒好了一批：还在跑的才收；最近一小时记满了的停下（`too_chatty`，叫醒她）；一轮在跑的挂起来。
    fn lines(&self, job: &str, batch: Batch) {
        let mut state = self.state();
        let turn = state.turn;
        let Some(entry) = state.entries.iter_mut().find(|e| e.id == job) else {
            return;
        };
        if entry.ended.is_some() {
            return;
        }
        let now = Instant::now();
        entry
            .batches
            .retain(|t| now.duration_since(*t) < Duration::from_secs(3600));
        if entry.batches.len() >= CHATTY {
            if !std::mem::replace(&mut entry.chatty, true)
                && let Some(control) = entry.control.clone()
            {
                drop(state);
                let _ = control.send(run::Ctl::Stop(Why::TooChatty, None));
            }
            return;
        }
        if turn {
            match state.pending.iter_mut().find(|(j, _)| j == job) {
                Some((_, into)) => into.merge(batch),
                None => state.pending.push((job.to_owned(), batch)),
            }
            return;
        }
        drop(state);
        self.lines_now(job, batch);
    }

    /// 记下一批监视行（记一批算一次「最近一小时」）。
    fn lines_now(&self, job: &str, batch: Batch) {
        let (title, call) = {
            let mut state = self.state();
            let Some(entry) = state.entries.iter_mut().find(|e| e.id == job) else {
                return;
            };
            if entry.ended.is_some() {
                return;
            }
            entry.batches.push(Instant::now());
            (entry.title.clone(), entry.call.clone())
        };
        let record = render::lines(job, &title, &batch);
        let notice = Notice {
            seq: 0,
            job: job.to_owned(),
            wakes: true,
            what: What::Lines {
                text: batch.text,
                lines: batch.lines,
            },
        };
        self.hand(&call, record, notice);
    }
}
