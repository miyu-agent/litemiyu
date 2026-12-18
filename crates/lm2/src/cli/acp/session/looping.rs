//! 循环（`/loop`）和定时触发（`schedule_wakeup`）在 ACP 的会话上（2026-12-04 帮手七十二，约定「核心经 ACP 补的几样（八续）」第二十
//! 节）。规矩是终端那一份（[`lm2_ui::remote::looping`]，本机的单元测试守着）；这里是薄壳：会话开好时备一份 [`Looper`]、交给
//! `schedule_wakeup`；到点交进来的那一句照后台任务的回报落盘、叫醒（[`lm2_core::jobs::Jobs::tell`]，同一条路开叫醒的一轮）；`/loop`
//! 办在会话线程上；状态变了发 `_litemiyu/session/loop`。由模拟器上的走查守着。
//!
//! 主线程照会话编号找它（[`of`]：全部停下、当场停（[`STOP`]）、歇不歇、关掉），会话线程在一轮收尾、撤回以后告诉它闲下来了（[`Owner::loop_settled`]）。
//! 锁的先后：先 [`Looper`] 的锁，再会话的 [`State`]（`Door` 的几个方法在拿着前一把时调）；拿着 [`State`] 时不调这里。

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use lm2_core::jobs::{Jobs, Notice, What};
use lm2_core::presets::Chosen;
use lm2_core::schedule;
use lm2_core::setup::Paths;
use lm2_core::store::Log;
use lm2_ui::json::Value;
use lm2_ui::remote::looping::{self as remote, LOOP, Looper, Port};

use super::super::compaction::notice;
use super::super::rpc::{self, obj, put};
use super::super::wire::chunk;
use super::{Ctx, Owner, State, state};
use crate::cli::acp::Server;

/// 通知名。
pub const METHOD: &str = "_litemiyu/session/loop";

/// 方法名：当场停掉循环和定时触发（2026-12-05 帮手七十五，约定第二十节第四小节）。
pub const STOP: &str = "_litemiyu/session/loop/stop";

/// 方法名：一轮在跑时当场开循环（2026-12-07 帮手一百二十一，约定第二十节第七小节）。
pub const START: &str = "_litemiyu/session/loop/start";

/// 约定的版本：`agentCapabilities._meta.litemiyu.loop`（2：有 [`STOP`]；1 的应用照旧发 `/loop off`；3：有 [`START`]）。
const VERSION: u64 = 3;

/// 握手的能力里加上 `_meta.litemiyu.loop`（已经有 `_meta.litemiyu` 的接在里面）。
pub fn declared(capabilities: &mut Value) {
    if capabilities["_meta"]["litemiyu"].is_null() {
        put(capabilities, "_meta", obj([("litemiyu", obj([]))]));
    }
    put(
        &mut capabilities["_meta"]["litemiyu"],
        "loop",
        VERSION.into(),
    );
}

/// 醒着的会话的那一份（会话线程退出时跟着没；歇下、关掉的下一次有新的一份进来时去掉）：会话编号、它、记下的样子（[`Snap`]）。
static LOOPERS: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

struct Entry {
    id: String,
    looper: Weak<Looper>,
    snap: Arc<Mutex<Option<Snap>>>,
}

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 会话 `id` 的那一份（能开循环的、醒着的）。
pub fn of(id: &str) -> Option<Arc<Looper>> {
    let loopers = locked(&LOOPERS);
    let entry = loopers.iter().find(|e| e.id == id);
    entry.and_then(|e| e.looper.upgrade())
}

/// 会话 `id` 开着循环或者挂着定时触发（这样的不歇下，同终端子会话）。
pub fn active(id: &str) -> bool {
    of(id).is_some_and(|l| l.active())
}

/// 全部停下（`session/jobs.rs` 的 `stop_all`）：停掉会话 `id` 的循环和定时触发，交回有没有停掉一个。
pub fn stop(id: &str) -> bool {
    of(id).is_some_and(|l| l.stop())
}

/// 会话在关（`handle.rs`）：定时器停下，日志里照旧记着开着（下次载入时补「已停止」）。
pub fn closed(id: &str) {
    if let Some(looper) = of(id) {
        looper.close();
    }
    locked(&LOOPERS).retain(|e| e.id != id && e.looper.strong_count() > 0);
}

/// 闲着开一轮时前面带的那几块要的（会话线程照这时的样子记下，定时器线程照它算）。
struct Snap {
    cwd: PathBuf,
    provider: String,
    model: String,
    effort: Option<String>,
    paths: Paths,
    preset: Chosen,
}

/// 会话那一头：会话的 [`State`]、任务表、日志都不拿着（会话没了跟着没）。
struct Door {
    id: String,
    ctx: Arc<Ctx>,
    state: Weak<Mutex<State>>,
    jobs: Weak<Jobs>,
    log: Weak<Log>,
    snap: Arc<Mutex<Option<Snap>>>,
}

impl Port for Door {
    fn busy(&self) -> bool {
        self.state.upgrade().is_some_and(|s| state(&s).busy)
    }

    fn facts(&self) -> Option<String> {
        let snap = locked(&self.snap);
        let snap = snap.as_ref()?;
        let log = self.log.upgrade()?;
        lm2_core::prompt::facts(
            &log,
            &lm2_core::prompt::Identity {
                cwd: &snap.cwd,
                session: &self.id,
                provider: &snap.provider,
                model: &snap.model,
                effort: snap.effort.as_deref(),
                paths: &snap.paths,
                model_after: false,
                preset: &snap.preset,
                venue: None,
                mcp: None,
            },
        )
    }

    fn tell(&self, line: &[u8]) {
        let notice = Notice {
            seq: 0,
            job: LOOP.to_owned(),
            wakes: true,
            what: What::Message {
                text: String::new(),
                session: String::new(),
            },
        };
        match self.jobs.upgrade() {
            Some(jobs) => jobs.tell(line, notice),
            None => {
                if let Some(log) = self.log.upgrade() {
                    let _ = log.append(line);
                }
            }
        }
    }

    fn show(&self, now: Value) {
        let params = obj([("sessionId", self.id.as_str().into()), ("loop", now)]);
        self.ctx.rpc.notify(METHOD, params);
    }
}

impl Owner {
    /// 会话线程起来以前（`woke.rs` 的 `wake_on`）：能开循环的会话（预设给了模型 `schedule_wakeup`，同终端）备一份，交给
    /// `schedule_wakeup`；上一次关的时候还开着的补一条「已停止」（同终端重开会话）。
    pub(super) fn equip_loop(&mut self) {
        if !self.session.meta.parent.is_empty() || !self.conn.offers(schedule::NAME) {
            return;
        }
        let log = Arc::clone(self.session.log());
        remote::left_running(&log);
        let snap = Arc::new(Mutex::new(None));
        let door = Door {
            id: self.id.clone(),
            ctx: Arc::clone(&self.ctx),
            state: Arc::downgrade(&self.state),
            jobs: self.session.jobs().map_or_else(Weak::new, Arc::downgrade),
            log: Arc::downgrade(&log),
            snap: Arc::clone(&snap),
        };
        let looper = Looper::new(log, Box::new(door));
        self.session.set_wakeups(looper.wakeups());
        let mut loopers = locked(&LOOPERS);
        loopers.retain(|e| e.id != self.id && e.looper.strong_count() > 0);
        loopers.push(Entry {
            id: self.id.clone(),
            looper: Arc::downgrade(&looper),
            snap,
        });
    }

    /// 人敲 `/loop` 开的那一刻当场交的那一次：这一句的那一轮照它记（`context` 是前面带的变了的几块）。别的是 `None`。
    pub(super) fn loop_line(&self, context: Option<&str>) -> Option<Vec<u8>> {
        of(&self.id)?.take_typed(context)
    }

    /// 开了新的一轮（你说的一句、斜杠命令、叫醒的一轮）：以前的撤回恢复不了了。开着循环的记下这时的样子（到点时闲着开一轮的
    /// 那一句前面带的几块照它算）。
    pub(super) fn loop_started(&self) {
        if let Some(looper) = of(&self.id) {
            looper.started();
            self.loop_seen();
        }
    }

    /// 会话线程闲下来了（一轮收了尾、斜杠命令、撤回、恢复以后）：开着循环的告诉它，还有没有能恢复的撤回（同终端 `settled`）。
    pub(in crate::cli::acp) fn loop_settled(&self) {
        let Some(looper) = of(&self.id).filter(|l| l.active()) else {
            return;
        };
        self.loop_seen();
        looper.settled(lm2_ui::remote::undo::restorable(&self.session));
    }

    /// 记下这时的工作目录、模型、思考程度、预设（开着循环的才记）。
    fn loop_seen(&self) {
        let snap = locked(&LOOPERS)
            .iter()
            .find(|e| e.id == self.id && e.looper.upgrade().is_some_and(|l| l.active()))
            .map(|e| Arc::clone(&e.snap));
        let Some(snap) = snap else {
            return;
        };
        let model = self.model.split_once('/').map_or("", |(_, name)| name);
        *locked(&snap) = Some(Snap {
            cwd: self.cwd.clone(),
            provider: self.conn.provider_shown.clone(),
            model: model.to_owned(),
            effort: self.conn.effort().map(str::to_owned),
            paths: self.paths.clone(),
            preset: self.conn.preset().clone(),
        });
    }

    /// `available_commands_update` 报的几条：能开循环的会话另报 `/loop`。
    pub(super) fn commands(&self, mut list: Vec<Value>) -> Vec<Value> {
        if of(&self.id).is_some()
            && let Some(words) = self.ctx.usage.as_deref()
        {
            list.push(remote::command(words));
        }
        list
    }

    /// 会话开好（新建、载入、再载入一次）：开着循环的补发一条这时的样子。
    pub(super) fn loop_shown(&self) {
        if let Some(looper) = of(&self.id).filter(|l| l.active()) {
            let params = obj([
                ("sessionId", self.id.as_str().into()),
                ("loop", looper.now()),
            ]);
            self.ctx.rpc.notify(METHOD, params);
        }
    }

    /// `/loop …`（`words` 是后面的字）：先说回执（带 `_meta.litemiyu.notice`）；开的接着把当场交的那一次当这一句的一轮跑（同终端
    /// 「AI 马上执行的就是这一次」），停的、读不懂的回 `end_turn`。这个会话开不了循环的照平常的话交给模型（同 ACP 认不出的斜杠命令）。
    pub(super) fn loop_slash(&mut self, request: &Value, words: Option<&str>) {
        let typed = match words.map(str::trim).filter(|w| !w.is_empty()) {
            Some(words) => format!("/loop {words}"),
            None => "/loop".to_owned(),
        };
        let Some(looper) = of(&self.id) else {
            return self.prompt(request, &typed, Vec::new());
        };
        let (said, meta, started) = match schedule::parse(words.unwrap_or_default()) {
            Err(_) => (
                self.refused("bad_params"),
                notice::slash("loop", "bad_params", None),
                false,
            ),
            Ok(asked) => {
                let stopped = looper.order(&asked, &typed);
                let said = remote::receipt(self.ctx.words.code(), &asked, stopped);
                (
                    said,
                    receipt_meta(&asked, stopped),
                    !matches!(asked, schedule::Asked::Off),
                )
            }
        };
        let mut update = chunk("agent_message_chunk", &said);
        put(&mut update, "_meta", meta);
        self.ctx.rpc.update(&self.id, update);
        if started {
            return self.prompt(request, &typed, Vec::new());
        }
        self.finish(request, Ok(obj([("stopReason", "end_turn".into())])));
        self.loop_settled();
    }
}

impl Server {
    /// `_litemiyu/session/loop/stop`：在主线程上当场办，不交给会话线程（一轮在跑时 `/loop off` 要排到这一轮结束）。只停循环和挂着
    /// 的定时触发、在跑的这一轮照常（同终端 `/loop off`，同一段 [`Looper::stop`]：日志、状态通知同 `/loop off`、全部停下）。
    /// 没有这个会话的回「没有这个会话」；歇下了的（开着循环的不歇）、用不了循环的本来就没有循环，回 `stopped: false`，不叫起来。
    pub(in crate::cli::acp) fn loop_stop(&self, id: &Value, params: &Value) {
        let Some(at) = self.find(params) else {
            return self.not_found(id, params);
        };
        let stopped = of(&self.sessions[at].id).is_some_and(|l| l.stop());
        let said = remote::receipt(self.ctx.words.code(), &schedule::Asked::Off, stopped);
        let out = obj([("stopped", stopped.into()), ("said", said.into())]);
        self.rpc().result(id, out);
    }
}

impl Server {
    /// `_litemiyu/session/loop/start`（`{"sessionId", "words"}`，`words` 同 `/loop` 后面的字）：一轮在跑时在主线程上当场办，不等这一轮
    /// （同终端在跑时敲 `/loop`：当场停旧的、开新的，回执当场出）。开的那一刻当场交的那一次照到点交的那样落盘：在跑的这一轮下一次
    /// 请求带上，没带上的这一轮完了开叫醒的一轮（[`Looper::hand_typed`]）。会话闲着、歇下了的回 `not_running`（照旧发
    /// `session/prompt` 的 `/loop …`）；用不了循环的回 `loop_unavailable`；读不懂的回 `bad_params`（话同 `/loop` 读不懂的回执）。
    pub(in crate::cli::acp) fn loop_start(&self, id: &Value, params: &Value) {
        let Some(at) = self.find(params) else {
            return self.not_found(id, params);
        };
        let Some(words) = params["words"].as_str() else {
            return super::jobs::bad_value(&self.ctx, id, "words");
        };
        let refuse = |code, reason: &str, message: &str| {
            let data = super::jobs::data(("", reason));
            self.rpc().error(id, code, message, Some(data));
        };
        let code = self.ctx.words.code();
        if !state(&self.sessions[at].state).busy {
            let message = lm2_ui::remote::undo::said(code, "not_running", "");
            return refuse(rpc::INVALID_REQUEST, "not_running", &message);
        }
        let Some(looper) = of(&self.sessions[at].id) else {
            let message = lm2_ui::remote::undo::said(code, "loop_unavailable", "");
            return refuse(rpc::INVALID_REQUEST, "loop_unavailable", &message);
        };
        let Ok(asked) = schedule::parse(words) else {
            let reason = crate::cli::why::Why::refusal(code, "bad_params");
            let message = self
                .words()
                .say("acp.slash_refused", &[("reason", &reason)]);
            let data = obj([("field", "words".into()), ("reason", "bad_params".into())]);
            return self
                .rpc()
                .error(id, rpc::INVALID_PARAMS, &message, Some(data));
        };
        let typed = match words.trim() {
            "" => "/loop".to_owned(),
            words => format!("/loop {words}"),
        };
        let stopped = looper.order(&asked, &typed);
        looper.hand_typed();
        let said = remote::receipt(code, &asked, stopped);
        let meta = receipt_meta(&asked, stopped);
        let out = obj([
            ("said", said.into()),
            ("notice", meta["litemiyu"]["notice"].clone()),
        ]);
        self.rpc().result(id, out);
    }
}

/// 回执的 `_meta`：`notice` 带 `command: "loop"`、`result`，开的另带 `pace`（固定间隔的带 `every` 秒）。
fn receipt_meta(asked: &schedule::Asked<'_>, stopped: bool) -> Value {
    let (result, pace, every) = match asked {
        schedule::Asked::Off if stopped => ("stopped", None, None),
        schedule::Asked::Off => ("none", None, None),
        schedule::Asked::Fixed { every, .. } => ("started", Some("fixed"), Some(*every)),
        schedule::Asked::Dynamic { .. } => ("started", Some("dynamic"), None),
        schedule::Asked::Autonomous => ("started", Some("auto"), None),
    };
    let mut meta = notice::slash("loop", result, None);
    let shown = &mut meta["litemiyu"]["notice"];
    if let Some(pace) = pace {
        put(shown, "pace", pace.into());
    }
    if let Some(every) = every {
        put(shown, "every", every.into());
    }
    meta
}

/// 日志第 `seq` 行到点交进来的那一句写成叫醒的原因（叫醒的一轮开始时，`woken.rs`）；读不到的是 `None`。
pub fn cause(
    log: &Log,
    words: &lm2_ui::remote::usage::Words,
    seq: u64,
) -> Option<lm2_ui::remote::live::Cause> {
    let mut buf = Vec::new();
    log.read(usize::try_from(seq).ok()?.checked_sub(1)?, &mut buf)
        .ok()?;
    let rec = lm2_core::record::Record::parse(&buf, true).ok()?;
    remote::cause(words, seq, &rec)
}
