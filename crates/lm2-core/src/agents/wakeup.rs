//! `ask`、ACP 跑的子代理和 ACP 主会话（CT-14）的定时醒来（CT-4c，2026-12-14 项目主人定：子代理也有 `schedule_wakeup`，到点自己开下一轮）。全屏界面的
//! 子代理是一个完整的会话，走界面自己的 `core/engine/looping.rs`；这里是 [`super::runner`] 那一头的同一套，语义照全屏的「到点
//! 继续」（子代理不能 `/loop`）：没定着的带 `prompt` 定一次，定着的再调改时刻（带 `prompt` 的换掉那句话），带 `stop` 取消；到点把
//! 那句话包成 `<scheduled-task>` 落盘（[`crate::record::user_woke`]，编号 `t1`、`t2` 照这一次运行里定过几次数，同全屏），交给
//! 跑它的那一头开一轮。开着没有同全屏记进日志（`loop` 那一种记录）。
//!
//! 定时器是一条用到才起的小线程（同全屏 128 kB 栈）：定着时才有，取消、换了、[`Timer`] 放掉就退出（它等的通道断开）。父会话停掉
//! 这个子代理、会话停下时取消（[`Timer::cancel`]）；程序关了就没了（LiteMiyu 没有常驻的进程）。

use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use crate::mpsc;
use crate::record;
use crate::schedule::{self, Answer, Ask, Kind, Refused};
use crate::store::Log;

/// 定时器线程的栈：到点时落盘、叫醒跑它的那一头。
const STACK: usize = 128 * 1024;

/// 到点落盘以后交给跑它的那一头：那一句落在日志的第几行（从 1 数）。
pub type Fired = Box<dyn Fn(u64) + Send + Sync>;

/// 到点落盘时那一句前面带的环境块（同全屏 `looping.rs` 的 `fire`：会话闲着、环境变了的才有）。ACP 的主会话交进来（CT-14）；
/// 子代理不带。
pub type Context = Box<dyn Fn() -> Option<String> + Send + Sync>;

/// 一个子会话的定时醒来：交进会话（[`crate::store::Session::set_wakeups`]），`schedule_wakeup` 照它定。
pub struct Timer {
    log: Arc<Log>,
    fired: Fired,
    context: Option<Context>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// 定着的那一次：编号、到点交的那句话。
    now: Option<(String, String)>,
    /// 这一次运行里定过几次（编号照它数）。
    made: u32,
    /// 定时器的代数：换、取消以后旧的那一条认出自己过时了。
    generation: u64,
    /// 放下它，定时器线程等的通道就断开、退出。
    keep: Option<mpsc::Sender<()>>,
    /// 取消了（子代理停下）：不再定。
    closed: bool,
}

impl State {
    fn disarm(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.keep = None;
    }
}

impl Timer {
    /// `log` 是子会话的日志，到点落盘以后照 `fired` 叫醒跑它的那一头。
    pub fn new(log: Arc<Log>, fired: Fired) -> Arc<Timer> {
        Timer::with_context(log, fired, None)
    }

    /// 同 [`Timer::new`]，到点那一句前面带 `context` 交回的环境块（CT-14，ACP 的主会话）。
    pub fn with_context(log: Arc<Log>, fired: Fired, context: Option<Context>) -> Arc<Timer> {
        Arc::new(Timer {
            log,
            fired,
            context,
            state: Mutex::default(),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 定着下一次（这一轮结束时照它报 `scheduled`，[`super::Duty::scheduled`]）。
    pub fn pending(&self) -> bool {
        self.state().now.is_some()
    }

    /// 取消（父会话停掉它、会话停下）：定时器退出，以后也不再定。
    pub fn cancel(&self) {
        let mut state = self.state();
        state.closed = true;
        state.now = None;
        state.disarm();
    }

    /// 开着没有记进日志。写不进去的不碍事（同全屏）。
    fn mark(&self, on: bool) {
        if self.log.append(&record::looped(on, false)).is_err() {}
    }

    /// 在 `at_ms` 那一刻到点的定时器换上（旧的那一条退出）。
    fn arm(self: &Arc<Self>, state: &mut State, at_ms: i64) {
        state.disarm();
        let generation = state.generation;
        let (keep, stopped) = mpsc::channel::<()>();
        let weak = Arc::downgrade(self);
        let started = std::thread::Builder::new()
            .name("wakeup".into())
            .stack_size(STACK)
            .spawn(move || tick(&weak, generation, at_ms, &stopped));
        if started.is_ok() {
            state.keep = Some(keep);
        }
    }

    /// 到点了：定着的那一次交出去（落盘），交回落在第几行。过时了、取消了的没有。
    fn due(&self, generation: u64) -> Option<u64> {
        let mut state = self.state();
        if state.generation != generation || state.closed {
            return None;
        }
        let (id, prompt) = state.now.take()?;
        state.disarm();
        self.mark(false);
        let text = schedule::wrapped(&id, Kind::Once, &prompt);
        let context = self.context.as_ref().and_then(|c| c());
        let line = record::user_woke(&text, context.as_deref(), (&id, Kind::Once), &prompt, None);
        self.log.append(&line).ok().map(|at| at as u64 + 1)
    }
}

/// 定时器线程：等到点（通道断开就是换了、取消了、[`Timer`] 放掉了），到点交一次。
fn tick(timer: &Weak<Timer>, generation: u64, at_ms: i64, stopped: &mpsc::Receiver<()>) {
    let wait = u64::try_from(at_ms.saturating_sub(crate::clock::now_ms())).unwrap_or(0);
    match stopped.recv_timeout(Duration::from_millis(wait)) {
        Err(mpsc::RecvTimeoutError::Timeout) => {}
        _ => return,
    }
    let Some(timer) = timer.upgrade() else {
        return;
    };
    if let Some(seq) = timer.due(generation) {
        (timer.fired)(seq);
    }
}

/// `schedule_wakeup` 问的那一头：同全屏 `looping.rs` 的 `Wakeups`，只有「到点继续」那一路。
pub struct Port(pub Arc<Timer>);

impl schedule::Wakeups for Port {
    fn schedule(&self, ask: Ask) -> Result<Answer, Refused> {
        let timer = &self.0;
        let mut state = timer.state();
        if state.closed {
            return Err(Refused::Unavailable);
        }
        match (state.now.is_some(), ask) {
            (false, Ask::Stop) => Err(Refused::NoLoop),
            (false, Ask::Wakeup { prompt: None, .. }) => Err(Refused::NoPrompt),
            (
                false,
                Ask::Wakeup {
                    delay,
                    prompt: Some(prompt),
                },
            ) => {
                state.made = state.made.saturating_add(1);
                state.now = Some((format!("t{}", state.made), prompt));
                let next = schedule::after(delay);
                timer.mark(true);
                timer.arm(&mut state, next);
                Ok(Answer::Woken { next_ms: next })
            }
            (true, Ask::Stop) => {
                state.now = None;
                state.disarm();
                timer.mark(false);
                Ok(Answer::Stopped)
            }
            (true, Ask::Wakeup { delay, prompt }) => {
                if let (Some(prompt), Some(now)) = (prompt, state.now.as_mut()) {
                    now.1 = prompt;
                }
                let next = schedule::after(delay);
                timer.mark(true);
                timer.arm(&mut state, next);
                Ok(Answer::Woken { next_ms: next })
            }
        }
    }
}

#[cfg(test)]
mod tests;
