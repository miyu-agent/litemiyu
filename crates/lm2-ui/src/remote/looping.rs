//! 循环（`/loop`）和定时触发（`schedule_wakeup`）给 ACP 的会话（2026-12-04 帮手七十二，约定「核心经 ACP 补的几样（八续）」第二十
//! 节）。规矩是终端那一份（`core/engine/looping/run.rs`，AD-57 拆出来的）：间隔下限、同一时间至多一个、到点时搁着欠一次、补交、
//! AI 没再定的下一次定在 25 分钟后（主线 LP-1），一条没另写。这里是 ACP 会话那一头（[`Looper`]）：状态放在自己的锁里，会话在不在跑、闲着时前面带的环境、
//! 怎么落盘叫醒、怎么告诉应用由 `lm2` 那一层给（[`Port`]）。
//!
//! 锁的先后：先 [`Looper`] 的锁，再 [`Port`] 里会话的锁（`Port` 的几个方法在拿着这把锁时调）；`lm2` 那一层拿着会话的锁时不调
//! 这里。到点交的那一句落盘、叫醒走后台任务回报那一条路（`Port::tell`）；人敲 `/loop` 开的那一刻当场交的那一次不落盘，暂存着，
//! 由这一句的 `session/prompt` 那一轮当成这一轮的那一句记（[`Looper::take_typed`]）。

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use lm2_core::record::{self, read::Record};
use lm2_core::schedule::{self, Answer, Ask, Kind, Refused};
use lm2_core::store::Log;

use super::live::Cause;
use super::usage::Words;
use super::wire::obj;
use crate::compat::session::Pace;
use crate::core::loop_run::{self as run, Fire, Host, LoopRun, Seat};
use crate::json::Value;

/// 到点交进来的那一句落盘时交给会话那一头的任务编号（`lm2_core::jobs::Notice::job`）：后台任务的编号是 `j1` 这样的，撞不上。
pub const LOOP: &str = "loop";

/// 会话那一头（`lm2` 的 ACP 会话给）。在拿着 [`Looper`] 的锁时调。
pub trait Port: Send + Sync + 'static {
    /// 会话在跑一轮（你说的一句、叫醒的一轮）。
    fn busy(&self) -> bool;
    /// 闲着开一轮的那一句前面带的变了的几块（同你说的话）。
    fn facts(&self) -> Option<String>;
    /// 把到点交进来的那一句落盘、照后台任务的回报那样叫醒她（闲着的开一轮，在跑的下一次请求带上）。
    fn tell(&self, line: &[u8]);
    /// 循环这一刻的样子（约定第二十节第五小节的 `loop`，没有的是 `null`）变了。
    fn show(&self, now: Value);
}

/// 一个 ACP 会话的循环和定时触发。
pub struct Looper {
    inner: Mutex<Inner>,
    port: Box<dyn Port>,
    log: Arc<Log>,
    /// 上一次告诉应用的样子：一样的不再发。
    shown: Mutex<Value>,
    me: Weak<Looper>,
}

#[derive(Default)]
struct Inner {
    run: LoopRun,
    /// 有一次撤回还能恢复（会话线程照日志告诉这里，[`Looper::settled`]）。
    undoable: bool,
    closing: bool,
    /// 人敲 `/loop` 开的那一刻当场交的那一次（不落盘，这一句的那一轮拿去记）。
    typed: Option<Typed>,
    /// 现在这个循环交过几次（`counted` 是哪一个的）。
    count: u32,
    counted: String,
}

/// 人敲 `/loop` 开的那一刻当场交的那一次。
struct Typed {
    id: String,
    kind: Kind,
    prompt: String,
    typed: String,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 拿着 [`Looper`] 的锁的那一份。
struct Here<'a> {
    looper: &'a Looper,
    inner: &'a mut Inner,
}

impl Seat for Here<'_> {
    fn run(&mut self) -> &mut LoopRun {
        &mut self.inner.run
    }

    fn undoable(&self) -> bool {
        self.inner.undoable
    }

    fn closing(&self) -> bool {
        self.inner.closing
    }

    fn quiet(&self) -> bool {
        !self.looper.port.busy()
    }

    fn mark(&self, on: bool) {
        if self.looper.log.append(&record::looped(on, false)).is_err() {}
    }

    fn show(&self) {
        let now = shown(self.inner);
        let mut last = locked(&self.looper.shown);
        if *last != now {
            last.clone_from(&now);
            drop(last);
            self.looper.port.show(now);
        }
    }

    fn land(&mut self, fire: Fire<'_>) {
        let inner = &mut *self.inner;
        if inner.counted != fire.id {
            fire.id.clone_into(&mut inner.counted);
            inner.count = 0;
        }
        inner.count = inner.count.saturating_add(1);
        if let Some(typed) = fire.typed {
            inner.typed = Some(Typed {
                id: fire.id.to_owned(),
                kind: fire.kind,
                prompt: fire.prompt,
                typed: typed.to_owned(),
            });
            return;
        }
        let port = &self.looper.port;
        let context = (!port.busy()).then(|| port.facts()).flatten();
        let text = schedule::wrapped(fire.id, fire.kind, &fire.prompt);
        let line = record::user_woke(
            &text,
            context.as_deref(),
            (fire.id, fire.kind),
            &fire.prompt,
            None,
        );
        port.tell(&line);
    }
}

/// 定时器线程拿着的那一头：会话的循环没了（会话关了）就退出。到点落盘时已经照回报那样叫醒了，不另叫。
struct Timer(Weak<Looper>);

impl Host for Timer {
    fn due(&self, generation: u64) -> Option<Option<i64>> {
        let looper = self.0.upgrade()?;
        let mut inner = looper.lock();
        run::due_now(
            &mut Here {
                looper: &looper,
                inner: &mut inner,
            },
            generation,
        )
    }

    fn poke(&self) {}
}

impl Looper {
    /// 会话开好时备一份：`log` 是这个会话的日志（记开着没有），`port` 是会话那一头。
    #[must_use]
    pub fn new(log: Arc<Log>, port: Box<dyn Port>) -> Arc<Looper> {
        Arc::new_cyclic(|me| Looper {
            inner: Mutex::new(Inner::default()),
            port,
            log,
            shown: Mutex::new(Value::Null),
            me: me.clone(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        locked(&self.inner)
    }

    fn timer(&self) -> Timer {
        Timer(self.me.clone())
    }

    /// 交给会话的 `schedule_wakeup` 那一头（`Session::set_wakeups`）：它拿着这一份，会话没了这一份跟着没（定时器线程退出）。
    #[must_use]
    pub fn wakeups(self: &Arc<Self>) -> Arc<dyn schedule::Wakeups> {
        Arc::new(Wakeups(Arc::clone(self)))
    }

    /// 人敲的 `/loop`（会话线程上）：开一个（换掉原来的），开的那一刻当场交的那一次暂存着（[`Looper::take_typed`]）；`Off`
    /// 停掉。交回停掉了没有（回执照它写）。
    pub fn order(&self, asked: &schedule::Asked<'_>, typed: &str) -> bool {
        let mut inner = self.lock();
        let mut here = Here {
            looper: self,
            inner: &mut inner,
        };
        run::order(&mut here, asked, typed, &|| self.timer()).0
    }

    /// 人敲 `/loop` 开的那一刻当场交的那一次，照它写这一轮的那一句（`context` 是前面带的变了的几块）；没有的是 `None`。
    pub fn take_typed(&self, context: Option<&str>) -> Option<Vec<u8>> {
        let typed = self.lock().typed.take()?;
        let text = schedule::wrapped(&typed.id, typed.kind, &typed.prompt);
        Some(record::user_woke(
            &text,
            context,
            (&typed.id, typed.kind),
            &typed.prompt,
            Some(&typed.typed),
        ))
    }

    /// 一轮在跑时敲的 `/loop`（`_litemiyu/session/loop/start`，2026-12-07 帮手一百二十一）：开的那一刻当场交的那一次不等这一句的
    /// 那一轮（没有那一轮），照到点交的那样落盘、叫醒（[`Port::tell`]：在跑的下一次请求带上，没带上的这一轮完了开一轮），同终端
    /// 在跑时敲 `/loop`（`core/engine/looping.rs` 的 `land`：当场写进日志，在跑时不带环境那几块）。交回交了没有（没开的、交过的是假）。
    pub fn hand_typed(&self) -> bool {
        // `Port` 的几个方法照锁的先后在拿着这把锁时调（同 `land`）。
        let context = {
            let _inner = self.lock();
            (!self.port.busy()).then(|| self.port.facts()).flatten()
        };
        let Some(line) = self.take_typed(context.as_deref()) else {
            return false;
        };
        let _inner = self.lock();
        self.port.tell(&line);
        true
    }

    /// 全部停下（同终端 `/stop`）：停掉循环和挂着的定时触发，交回有没有停掉一个。
    pub fn stop(&self) -> bool {
        let mut inner = self.lock();
        let had = inner.run.active();
        run::stop(&mut Here {
            looper: self,
            inner: &mut inner,
        });
        had
    }

    /// 开了新的一轮（你说的一句、叫醒的一轮）：以前的撤回恢复不了了（同终端开轮时）。
    pub fn started(&self) {
        self.lock().undoable = false;
    }

    /// 会话线程闲下来了（一轮收了尾、撤回、恢复以后）：`undoable` 是这时还有没有能恢复的撤回。她自己定节奏的没定下一次的，下一次
    /// 定在 25 分钟后（主线 LP-1），欠着的补交（同终端 `settled`，都在 `run::settled`）。
    pub fn settled(&self, undoable: bool) {
        let mut inner = self.lock();
        inner.undoable = undoable;
        let mut here = Here {
            looper: self,
            inner: &mut inner,
        };
        run::settled(&mut here, &|| self.timer());
    }

    /// 会话在关（关掉、歇下、核心退出）：定时器停下，日志里照旧记着开着（下次载入时补「已停止」，[`left_running`]）。
    pub fn close(&self) {
        let mut inner = self.lock();
        inner.closing = true;
        inner.run.disarm();
    }

    /// 开着循环或者挂着定时触发（这样的会话不歇下）。
    #[must_use]
    pub fn active(&self) -> bool {
        self.lock().run.active()
    }

    /// 测试专用的口子：`ms` 毫秒以后到点（给人用的间隔照旧不短于 60 秒）。
    #[cfg(test)]
    fn arm_in(&self, ms: i64) {
        let mut inner = self.lock();
        let at = lm2_core::clock::now_ms() + ms;
        let mut here = Here {
            looper: self,
            inner: &mut inner,
        };
        run::arm(&mut here, at, &|| self.timer());
    }

    /// 这一刻的样子（约定的 `loop`；没有的是 `null`）：会话开好时有的补发一次。
    #[must_use]
    pub fn now(&self) -> Value {
        shown(&self.lock())
    }
}

/// `schedule_wakeup` 问这个会话（会话线程上，回合里）。
struct Wakeups(Arc<Looper>);

impl schedule::Wakeups for Wakeups {
    fn schedule(&self, ask: Ask) -> Result<Answer, Refused> {
        let looper = &self.0;
        let mut inner = looper.lock();
        let mut here = Here {
            looper,
            inner: &mut inner,
        };
        run::schedule(&mut here, ask, &|| looper.timer())
    }
}

/// 循环这一刻的样子写成约定的 `loop`（`count` 是现在这一个交过几次：还没交过的是 0）。
fn shown(inner: &Inner) -> Value {
    let run = &inner.run;
    let Some(l) = &run.now else {
        return Value::Null;
    };
    let count = if inner.counted == l.id {
        inner.count
    } else {
        0
    };
    let auto = lm2_core::schedule::autonomous() == l.prompt.trim();
    let pace = match l.pace {
        _ if run.once() => "once",
        Pace::Fixed { .. } => "fixed",
        Pace::Dynamic => "dynamic",
    };
    let mut out = obj([
        ("id", l.id.as_str().into()),
        ("pace", pace.into()),
        ("prompt", l.prompt.as_str().into()),
        ("auto", (auto && pace != "once").into()),
        ("held", l.held.into()),
        ("count", u64::from(count).into()),
    ]);
    if let (Value::Object(map), Pace::Fixed { every }) = (&mut out, l.pace) {
        map.insert("every".to_owned(), every.into());
    }
    if let (Value::Object(map), Some(next)) = (&mut out, l.next) {
        map.insert("next".to_owned(), next.unix_millis().into());
    }
    out
}

/// 到点交进来的那一句（日志第 `seq` 行的 `rec`）写成叫醒的原因（同终端正文那一行「循环 · 原话」「定时触发 · 原话」）；人敲
/// `/loop` 开的那一次、别的是 `None`（人敲的那一次照你说的话）。现场、重放共用。
#[must_use]
pub fn cause(words: &Words, seq: u64, rec: &Record) -> Option<Cause> {
    let (id, pace) = rec.woke.as_ref()?;
    if rec.typed.is_some() {
        return None;
    }
    let texts = words.texts();
    let once = pace == "once";
    let auto = !once && lm2_core::schedule::autonomous() == rec.text.trim();
    let label = if once {
        &texts.woke_once
    } else {
        &texts.woke_loop
    };
    let said = match auto {
        true => texts.woke_auto.clone(),
        false => one_line(&rec.text),
    };
    Some(Cause {
        seq,
        kind: "timer",
        job: id.clone(),
        title: rec.text.clone(),
        line: format!("{label} · {said}"),
        session: None,
    })
}

/// 重开会话时：上一次关的时候循环还开着的记一条 `closed`（同终端重开会话，[`closed`] 照它写那一行）。
pub fn left_running(log: &Log) {
    run::left_running(log);
}

/// 重开会话时补的「已停止」那一条（`loop` 记录带 `closed`）的那句话（终端正文那一行）；别的是 `None`。
#[must_use]
pub fn closed(words: &Words, rec: &Record) -> Option<String> {
    (rec.kind == lm2_core::record::read::Kind::Loop && rec.closed)
        .then(|| words.texts().loop_stopped.clone())
}

/// `/loop` 的回执（终端的那一句，照 `language`）。
#[must_use]
pub fn receipt(language: &str, asked: &schedule::Asked<'_>, stopped: bool) -> String {
    let said = crate::core::loop_receipt(asked, stopped);
    crate::human::Human::load(language)
        .say(&said)
        .unwrap_or_default()
}

/// `available_commands_update` 里 `/loop` 那一条：说明、参数的提示照终端命令列表（`resources/tui/commands.json`）。
#[must_use]
pub fn command(words: &Words) -> Value {
    let (summary, argument) = &words.loop_command;
    obj([
        ("name", "loop".into()),
        ("description", summary.as_str().into()),
        ("input", obj([("hint", argument.as_str().into())])),
    ])
}

/// 原话写成一行：换行写成空格。
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests;
