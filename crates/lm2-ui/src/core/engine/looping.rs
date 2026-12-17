//! 循环和定时触发（阶段 3 P6，照 litemiyu `02f0b081` 的 `lm-engine/src/session/looping.rs`、`session/actor/looping.rs`、界面
//! `core/engine/looping.rs`）：人敲 `/loop`、她调 `schedule_wakeup`，到点把那句话交进这个会话开一轮。
//!
//! 只在窗口开着时有（LiteMiyu 没有常驻的进程）：状态记在会话的 [`Shared`] 里（[`LoopRun`]），窗口关了、会话关了就停；日志里
//! 只记开着没有（`loop` 那一种记录，[`lm2_core::record::looped`]），重开时最后一条还开着的记一条 `closed`，界面写一行「上次
//! 关闭窗口时循环和定时触发已停止」（[`left_running`]）。一个会话至多一个循环：再开一个换掉原来的；挂着的到点继续（她在没开着
//! 循环时调 `schedule_wakeup` 写了那句话）和循环是同一格、同一个定时器。
//!
//! 定时器是一条用到才起的小线程（128 kB 栈，[`arm`]）：开着循环、挂着到点继续时才有，停了、换了、会话关了就退出（它等的
//! 通道断开）。空闲的窗口一条都不起（第七节红线）。到点时：有一次撤回还能恢复的这一次不交、记着欠一次（界面写「循环在等
//! 撤回处理」，撤回处理了由 [`settled`] 补交）；别的照「别处来的话」交（落盘、推给界面、记进会叫醒她的，同后台命令的回报）：
//! 闲着开一轮，正忙的下一次请求带上。固定间隔的照交的那一刻往后数下一次；她自己定节奏的等她定，那一轮结束了（出错、被打断
//! 的也算）她没定下一次、也没停掉的，下一次定在 [`IDLE_NEXT`] 以后（LP-1，2026-12-05 项目主人），只有明确的停才结束
//! （她带 `stop`、`/loop off`、`/stop`、关窗口）；到点继续的交一次就没了。

use lm2_core::mpsc;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use lm2_core::record;
use lm2_core::schedule::{self, Answer, Ask, Kind, Refused};

use super::live::{Ctx, Job, Live, Shared};
use super::{Push, Update, push};
use crate::compat::session::{Looping, Pace};
use crate::time::Timestamp;

/// 定时器线程的栈：到点时落盘、拼环境说明、推给界面。
const STACK: usize = 128 * 1024;

/// 她自己定节奏的循环，一轮结束了她没定下一次、也没停掉的，下一次在这么久以后（LP-1，2026-12-05 项目主人：固定 25 分钟，
/// 不做设置项）。给模型看的字（`resources/software/loop/`）里写着这个数，改了要一起改。
pub(in crate::core::engine) const IDLE_NEXT: Duration = Duration::from_secs(25 * 60);

/// 测试的口子（同 `lm2_core` 的 `turn/quiet.rs` 的 `LITEMIYU_TEST_IDLE_MS`）：写多少毫秒就用多少换掉 [`IDLE_NEXT`]，不靠真等
/// 25 分钟（`tests/pty/looping_idle.rs`）。
const TEST_IDLE_NEXT: &str = "LITEMIYU_TEST_LOOP_IDLE_MS";

/// 没定下一次的那一轮以后等多久（毫秒）。
fn idle_next_ms() -> i64 {
    static MS: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *MS.get_or_init(|| {
        std::env::var(TEST_IDLE_NEXT)
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(IDLE_NEXT.as_millis() as i64)
    })
}

/// 叫醒会话线程的通道（[`super::live::Live`] 的 `wake`）：关会话时放掉，定时器不拿着它，会话线程才收得到「没人再交了」。
pub(in crate::core::engine) type Slot = Arc<Mutex<Option<mpsc::Sender<Job>>>>;

/// 叫会话线程看一眼；关了的没处叫。
fn poke(wake: &Slot) {
    let wake = wake
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(tx) = wake.as_ref()
        && tx.send(Job::Wake).is_err()
    {}
}

/// 会话里这次运行的循环：现在的那一个、开过几个（编号 `t1`、`t2` 照它数）、定时器。
#[derive(Default)]
pub(in crate::core::engine) struct LoopRun {
    /// 现在的循环，或者挂着的到点继续。
    pub now: Option<Looping>,
    /// 现在的那一个是到点继续：到点交一次就没了。
    once: bool,
    made: u32,
    /// 定时器的代数：换、停以后旧的那一条认出自己过时了。
    generation: u64,
    /// 放下它，定时器线程等的通道就断开、退出。
    timer: Option<mpsc::Sender<()>>,
}

impl LoopRun {
    fn start(&mut self, pace: Pace, prompt: String, once: bool) -> String {
        self.disarm();
        self.made = self.made.saturating_add(1);
        let id = format!("t{}", self.made);
        self.once = once;
        self.now = Some(Looping {
            id: id.clone(),
            pace,
            prompt,
            next: None,
            held: false,
        });
        id
    }

    /// 停掉：有的交回真。
    pub fn stop(&mut self) -> bool {
        self.disarm();
        self.once = false;
        self.now.take().is_some()
    }

    fn disarm(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.timer = None;
    }

    /// 开着循环或者挂着到点继续（换走时留在后台接着跑，同旧程序 `working`）。
    pub fn active(&self) -> bool {
        self.now.is_some()
    }

    /// 她自己定节奏的循环交过了、下一次还没定、也没欠着。
    fn unpaced(&self) -> bool {
        !self.once
            && self
                .now
                .as_ref()
                .is_some_and(|l| l.pace == Pace::Dynamic && l.next.is_none() && !l.held)
    }
}

/// 现在的毫秒。
fn now_ms() -> i64 {
    lm2_core::clock::now_ms()
}

/// 过 `seconds` 秒以后的时刻（毫秒）：写不下的照最晚的；测试换过「一秒」的照它算（CT-4c，[`schedule::after`]）。
fn after(seconds: u64) -> i64 {
    schedule::after(seconds)
}

fn stamp(ms: i64) -> Option<Timestamp> {
    Timestamp::from_unix_millis(ms).or_else(|| Timestamp::from_unix_millis(253_402_207_200_000))
}

/// 循环这一刻的样子交给界面。派出去的子代理定的（CT-4c）不交：它的那一头照编号转给父会话的界面，交了会换掉主会话输入框上面
/// 那一行。
fn show(ctx: &Ctx, shared: &Shared) {
    if ctx.role.as_ref().is_some_and(|r| r.upstream.is_some()) {
        return;
    }
    if !(ctx.deliver)(Update::LoopNow(shared.looping.now.clone())) {}
}

/// 开着没有记进日志（重开时照最后一条认，[`left_running`]）。写不进去的不碍事：重开时少说一句。
fn mark(ctx: &Ctx, on: bool) {
    if ctx.log.append(&record::looped(on, false)).is_err() {}
}

/// 在 `ms` 那一刻到点的定时器换上（旧的那一条退出）。
fn arm(ctx: &Arc<Ctx>, shared: &mut Shared, at_ms: i64, wake: &Slot) {
    shared.looping.disarm();
    if shared.closing {
        return;
    }
    let generation = shared.looping.generation;
    let (keep, stopped) = mpsc::channel::<()>();
    let weak = Arc::downgrade(ctx);
    let wake = Arc::clone(wake);
    let started = std::thread::Builder::new()
        .name("loop".into())
        .stack_size(STACK)
        .spawn(move || tick(&weak, generation, at_ms, &stopped, &wake));
    if started.is_ok() {
        shared.looping.timer = Some(keep);
    }
}

/// 定时器线程：等到点（通道断开就是换了、停了、会话关了），到点办一次；固定间隔的接着等下一次。
fn tick(
    ctx: &Weak<Ctx>,
    generation: u64,
    mut at_ms: i64,
    stopped: &mpsc::Receiver<()>,
    wake: &Slot,
) {
    loop {
        let wait = u64::try_from(at_ms.saturating_sub(now_ms())).unwrap_or(0);
        match stopped.recv_timeout(Duration::from_millis(wait)) {
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            // 换了、停了、会话关了。
            _ => return,
        }
        let Some(ctx) = ctx.upgrade() else {
            return;
        };
        let next = {
            let mut shared = ctx.shared();
            if shared.looping.generation != generation || shared.closing {
                return;
            }
            let next = due(&ctx, &mut shared);
            show(&ctx, &shared);
            next
        };
        poke(wake);
        match next {
            Some(ms) => at_ms = ms,
            None => return,
        }
    }
}

/// 到点了：有一次撤回还能恢复的搁着、欠一次，别的交这一次。交回固定间隔的下一次（同一条线程接着等）。
fn due(ctx: &Ctx, shared: &mut Shared) -> Option<i64> {
    if shared.undoable {
        let once = shared.looping.once;
        let looping = shared.looping.now.as_mut()?;
        looping.held = true;
        if once {
            return None;
        }
        return match looping.pace {
            Pace::Fixed { every } => {
                let next = after(every);
                looping.next = stamp(next);
                Some(next)
            }
            Pace::Dynamic => {
                looping.next = None;
                None
            }
        };
    }
    fire(ctx, shared, None)
}

/// 交这一次：落盘、推给界面、记进会叫醒她的。`typed` 是人亲手敲 `/loop` 的那一行（只有开的那一刻有）。交回固定间隔的下一次。
fn fire(ctx: &Ctx, shared: &mut Shared, typed: Option<&str>) -> Option<i64> {
    let once = shared.looping.once;
    let looping = shared.looping.now.as_mut()?;
    looping.held = false;
    let (id, prompt, pace) = (looping.id.clone(), looping.prompt.clone(), looping.pace);
    let (kind, next) = match (once, pace) {
        (true, _) => (Kind::Once, None),
        (false, Pace::Fixed { every }) => (Kind::Fixed, Some(after(every))),
        (false, Pace::Dynamic) => (Kind::Dynamic, None),
    };
    looping.next = next.and_then(stamp);
    if once {
        shared.looping.stop();
        mark(ctx, false);
    }
    // 列表里照第一句话写名字：人亲手敲的那一行就是第一句（同发行版）。
    if ctx.fresh() {
        shared.first = Some(typed.unwrap_or(&prompt).to_owned());
    }
    // 开一个回合的那一句前面带变了的几块（同你说的话）。
    let idle = shared.cancel.is_none();
    let context = idle.then(|| ctx.facts(&shared.now)).flatten();
    let text = schedule::wrapped(&id, kind, &prompt);
    let line = record::user_woke(&text, context.as_deref(), (&id, kind), &prompt, typed);
    let Ok(at) = ctx.log.append(&line) else {
        return next;
    };
    let seq = at as u64 + 1;
    let shown = match typed {
        Some(typed) => Push::Said {
            seq,
            text: typed.to_owned(),
        },
        None => Push::Woke {
            seq,
            text: prompt,
            looping: kind != Kind::Once,
        },
    };
    push(&ctx.deliver, shown);
    shared.wakers.push(seq);
    next
}

/// 人敲的 `/loop`（引擎线程上）：开一个（换掉原来的），开的那一刻当场交一次（带着人敲的那一行）；`Off` 停掉。交回停掉了没有。
pub(in crate::core::engine) fn order(
    ctx: &Arc<Ctx>,
    asked: &schedule::Asked<'_>,
    typed: &str,
    wake: &Slot,
) -> bool {
    let mut shared = ctx.shared();
    let stopped = shared.looping.stop();
    let start = match asked {
        schedule::Asked::Off => None,
        schedule::Asked::Fixed { every, prompt } => {
            Some((Pace::Fixed { every: *every }, (*prompt).to_owned()))
        }
        schedule::Asked::Dynamic { prompt } => Some((Pace::Dynamic, (*prompt).to_owned())),
        schedule::Asked::Autonomous => Some((Pace::Dynamic, schedule::autonomous().to_owned())),
    };
    let starting = start.is_some();
    match start {
        Some((pace, prompt)) => {
            shared.looping.start(pace, prompt, false);
            if !stopped {
                mark(ctx, true);
            }
            if let Some(next) = fire(ctx, &mut shared, Some(typed)) {
                arm(ctx, &mut shared, next, wake);
            }
        }
        None if stopped => mark(ctx, false),
        None => {}
    }
    show(ctx, &shared);
    drop(shared);
    if starting {
        poke(wake);
    }
    stopped
}

/// `/stop`、`/loop off` 以外停掉（`/stop` 一并停掉循环和挂着的到点继续，同旧程序 LM-44）：有的记一条、交给界面。
pub(in crate::core::engine) fn stop(ctx: &Ctx) {
    let mut shared = ctx.shared();
    if shared.looping.stop() {
        mark(ctx, false);
        show(ctx, &shared);
    }
}

/// 会话线程闲下来（送完一批）时看一眼（同旧程序 `loop_settled`）：她自己定节奏的循环交过了、闲下来了、她没定下一次（那一轮
/// 出错、被打断的也算），下一次定在 [`IDLE_NEXT`] 以后（LP-1），和她自己定的同一个定时器；欠着一次的、撤回不再能恢复了、会话闲着，补交这一次（固定间隔的从这一刻往后数下一次）。只在这时看，不另起定时器去问。
pub(in crate::core::engine) fn settled(ctx: &Arc<Ctx>, wake: &Slot) {
    let mut shared = ctx.shared();
    let idle = shared.cancel.is_none() && shared.unheard.is_empty() && shared.wakers.is_empty();
    if !idle || shared.closing {
        return;
    }
    if shared.looping.unpaced() {
        let next = now_ms().saturating_add(idle_next_ms());
        if let Some(l) = shared.looping.now.as_mut() {
            l.next = stamp(next);
        }
        arm(ctx, &mut shared, next, wake);
        show(ctx, &shared);
        return;
    }
    let held = shared.looping.now.as_ref().is_some_and(|l| l.held);
    if !held || shared.undoable {
        return;
    }
    if let Some(next) = fire(ctx, &mut shared, None) {
        arm(ctx, &mut shared, next, wake);
    }
    show(ctx, &shared);
    drop(shared);
    poke(wake);
}

/// 会话关了（关窗口、`/new` 闲着的、退出）：定时器停下；日志里照旧记着开着（重开时说停了）。
pub(in crate::core::engine) fn close(shared: &mut Shared) {
    shared.looping.disarm();
}

/// 重开会话时：上一次关窗口时循环还开着的记一条 `closed`（补发照它写一行「已停止」）。
pub(in crate::core::engine) fn left_running(log: &lm2_core::store::Log) {
    let Some(line) = log.last_mark("loop", false) else {
        return;
    };
    let mut buf = Vec::new();
    let on = log.read(line, &mut buf).is_ok()
        && record::Record::parse(&buf, true).is_ok_and(|rec| rec.on);
    if on && log.append(&record::looped(false, true)).is_err() {}
}

/// `schedule_wakeup` 问开着的这个会话（会话线程上，回合里）：同旧程序 `schedule_asked`。
pub(in crate::core::engine) struct Wakeups {
    pub ctx: Weak<Ctx>,
    pub wake: Slot,
}

impl schedule::Wakeups for Wakeups {
    fn schedule(&self, ask: Ask) -> Result<Answer, Refused> {
        let ctx = self.ctx.upgrade().ok_or(Refused::Unavailable)?;
        let mut shared = ctx.shared();
        let running = match &shared.looping.now {
            Some(_) if shared.looping.once => Some(Pace::Dynamic),
            Some(l) => Some(l.pace),
            None => None,
        };
        let answered = match (running, ask) {
            (Some(Pace::Fixed { .. }), _) | (None, Ask::Stop) => Err(Refused::NoLoop),
            (None, Ask::Wakeup { prompt: None, .. }) => Err(Refused::NoPrompt),
            (
                None,
                Ask::Wakeup {
                    delay,
                    prompt: Some(prompt),
                },
            ) => {
                let next = after(delay);
                shared.looping.start(Pace::Dynamic, prompt, true);
                if let Some(l) = shared.looping.now.as_mut() {
                    l.next = stamp(next);
                }
                mark(&ctx, true);
                arm(&ctx, &mut shared, next, &self.wake);
                Ok(Answer::Woken { next_ms: next })
            }
            (Some(Pace::Dynamic), Ask::Stop) => {
                shared.looping.stop();
                mark(&ctx, false);
                Ok(Answer::Stopped)
            }
            (Some(Pace::Dynamic), Ask::Wakeup { delay, prompt }) => {
                let next = after(delay);
                if let Some(l) = shared.looping.now.as_mut() {
                    l.next = stamp(next);
                    // 欠着一次的：她自己定的下一次盖过它，不再补交。
                    l.held = false;
                    if let Some(prompt) = prompt {
                        l.prompt = prompt;
                    }
                }
                mark(&ctx, true);
                arm(&ctx, &mut shared, next, &self.wake);
                Ok(Answer::Woken { next_ms: next })
            }
        };
        show(&ctx, &shared);
        answered
    }
}

impl Live {
    /// 这个会话认不认 `/loop`。
    pub fn loops(&self) -> bool {
        self.ctx().loops
    }

    /// 人敲的 `/loop`：开、停这个会话的循环，交回停掉了没有。
    pub fn order_loop(&self, asked: &schedule::Asked<'_>, typed: &str) -> bool {
        order(self.ctx(), asked, typed, &self.wake)
    }

    /// 循环这一刻的样子（切回来时交给界面）。
    pub fn looping_now(&self) -> Option<Looping> {
        self.ctx().shared().looping.now.clone()
    }
}

/// 人敲的那一整行：`/loop` 和后面的字，光打的就是 `/loop`（同旧程序 `core/engine/looping.rs`）。
pub(in crate::core::engine) fn typed(words: &str) -> String {
    match words.trim() {
        "" => "/loop".to_owned(),
        words => format!("/loop {words}"),
    }
}

/// 开了、停了的回执：`stopped` 是停的时候真停掉了一个（同旧程序）。
pub(in crate::core::engine) fn receipt(
    asked: &schedule::Asked<'_>,
    stopped: bool,
) -> crate::compat::event::Said {
    use crate::compat::event::Said;
    match asked {
        schedule::Asked::Off if stopped => Said::new("core/commands/loop-off"),
        schedule::Asked::Off => Said::new("core/commands/loop-none"),
        schedule::Asked::Fixed { every, prompt } => Said::new("core/commands/loop-fixed")
            .with("every", schedule::span(*every))
            .with("text", one_line(prompt)),
        schedule::Asked::Dynamic { prompt } => {
            Said::new("core/commands/loop-dynamic").with("text", one_line(prompt))
        }
        schedule::Asked::Autonomous => Said::new("core/commands/loop-auto"),
    }
}

/// 回执里的原话：换行写成空格（回执是一行）。
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests;
