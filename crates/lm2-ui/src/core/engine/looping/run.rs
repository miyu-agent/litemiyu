//! 循环和定时触发里不依赖界面的那一层（2026-12-04 帮手七十二从 `looping.rs` 挪出来，代码照原样）：循环的状态（[`LoopRun`]）、
//! 定时器（[`arm`]）、到点办什么（[`due`]、[`fire`]）、人开停（[`order`]、[`stop`]）、闲下来时看一眼（[`settled`]）、
//! `schedule_wakeup` 问到的（[`schedule`]）、重开时补的记录（[`left_running`]）。
//!
//! 会话那一头是什么由调的一方给：拿着会话的锁的那一份（[`Seat`]：状态放在哪、闲不闲、撤回能不能恢复、交这一次怎么落盘、怎么
//! 告诉界面），定时器线程到点怎么拿住会话、怎么叫会话线程看一眼（[`Host`]）。全屏界面给的是 `looping.rs` 里那一份；别的
//! 用法（Android 上 ACP 的会话）另给一份，规矩都是这一份。

use lm2_core::mpsc;
use std::time::Duration;

use lm2_core::record;
use lm2_core::schedule::{self, Answer, Ask, Kind, Refused};

use crate::compat::session::{Looping, Pace};
use crate::time::Timestamp;

/// 定时器线程的栈：到点时落盘、拼环境说明、推给界面。
const STACK: usize = 128 * 1024;

/// 她自己定节奏的循环，一轮结束了她没定下一次、也没停掉的，下一次在这么久以后（LP-1，2026-12-05 项目主人：固定 25 分钟，
/// 不做设置项）。给模型看的字（`resources/software/loop/`）里写着这个数，改了要一起改。
pub const IDLE_NEXT: Duration = Duration::from_secs(25 * 60);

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

/// 会话里这次运行的循环：现在的那一个、开过几个（编号 `t1`、`t2` 照它数）、定时器。
#[derive(Default)]
pub struct LoopRun {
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
    pub(super) fn start(&mut self, pace: Pace, prompt: String, once: bool) -> String {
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

    /// 定时器停下（会话关了时也这样停）：状态留着。
    pub fn disarm(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.timer = None;
    }

    /// 开着循环或者挂着到点继续（换走时留在后台接着跑，同旧程序 `working`）。
    pub fn active(&self) -> bool {
        self.now.is_some()
    }

    /// 现在的那一个是到点继续（ACP 告诉应用 `once` 时照它）。
    #[cfg(any(target_os = "android", test))]
    pub fn once(&self) -> bool {
        self.once
    }

    /// 她自己定节奏的循环交过了、下一次还没定、也没欠着。
    pub(super) fn unpaced(&self) -> bool {
        !self.once
            && self
                .now
                .as_ref()
                .is_some_and(|l| l.pace == Pace::Dynamic && l.next.is_none() && !l.held)
    }
}

/// 交这一次的那一句：循环的编号、哪一种、原话、人亲手敲 `/loop` 的那一行（只有开的那一刻有）。
pub struct Fire<'a> {
    pub id: &'a str,
    pub kind: Kind,
    pub prompt: String,
    pub typed: Option<&'a str>,
}

/// 拿着会话的锁的那一份：循环的状态放在哪、会话这一刻的样子，交这一次、记开着没有、告诉界面怎么办。
pub trait Seat {
    /// 这个会话的循环。
    fn run(&mut self) -> &mut LoopRun;
    /// 有一次撤回还能恢复（到点的这一次搁着、欠一次）。
    fn undoable(&self) -> bool;
    /// 会话在关（不再起定时器、到点不交）。
    fn closing(&self) -> bool;
    /// 会话线程闲下来了：没有在跑的一轮、没有排着没听到的话、没有会叫醒她还没带上的回报（[`settled`] 照它）。
    fn quiet(&self) -> bool;
    /// 开着没有记进日志（重开时照最后一条认，[`left_running`]）。
    fn mark(&self, on: bool);
    /// 循环这一刻的样子交给界面。
    fn show(&self);
    /// 交这一次：落盘、推给界面、记进会叫醒她的（状态已经照这一次改好了）。
    fn land(&mut self, fire: Fire<'_>);
}

/// 定时器线程那一头：到点怎么拿住会话办一次、怎么叫会话线程看一眼。
pub trait Host: Send + 'static {
    /// 到点：会话还在的拿住它交给 [`due_now`]；会话没了、这条定时器过时了交回 `None`（线程退出），不然交回下一次（`None` 是
    /// 没有下一次）。
    fn due(&self, generation: u64) -> Option<Option<i64>>;
    /// 叫会话线程看一眼。
    fn poke(&self);
}

/// 现在的毫秒。
fn now_ms() -> i64 {
    lm2_core::clock::now_ms()
}

/// 过 `seconds` 秒以后的时刻（毫秒）：写不下的照最晚的；测试换过「一秒」的照它算（CT-4c，[`lm2_core::schedule::after`]）。
fn after(seconds: u64) -> i64 {
    lm2_core::schedule::after(seconds)
}

fn stamp(ms: i64) -> Option<Timestamp> {
    Timestamp::from_unix_millis(ms).or_else(|| Timestamp::from_unix_millis(253_402_207_200_000))
}

/// 在 `ms` 那一刻到点的定时器换上（旧的那一条退出）。`host` 造定时器线程拿着的那一头（会话在关的不起，也就不造）。
pub fn arm<S: Seat, H: Host>(seat: &mut S, at_ms: i64, host: &dyn Fn() -> H) {
    seat.run().disarm();
    if seat.closing() {
        return;
    }
    let generation = seat.run().generation;
    let (keep, stopped) = mpsc::channel::<()>();
    let host = host();
    let started = std::thread::Builder::new()
        .name("loop".into())
        .stack_size(STACK)
        .spawn(move || tick(&host, generation, at_ms, &stopped));
    if started.is_ok() {
        seat.run().timer = Some(keep);
    }
}

/// 定时器线程：等到点（通道断开就是换了、停了、会话关了），到点办一次；固定间隔的接着等下一次。
fn tick<H: Host>(host: &H, generation: u64, mut at_ms: i64, stopped: &mpsc::Receiver<()>) {
    loop {
        let wait = u64::try_from(at_ms.saturating_sub(now_ms())).unwrap_or(0);
        match stopped.recv_timeout(Duration::from_millis(wait)) {
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            // 换了、停了、会话关了。
            _ => return,
        }
        let Some(next) = host.due(generation) else {
            return;
        };
        host.poke();
        match next {
            Some(ms) => at_ms = ms,
            None => return,
        }
    }
}

/// 定时器线程到点、拿着会话的锁：这条定时器过时了、会话在关的交回 `None`；不然办一次（[`due`]）、交给界面，交回下一次。
pub fn due_now<S: Seat>(seat: &mut S, generation: u64) -> Option<Option<i64>> {
    if seat.run().generation != generation || seat.closing() {
        return None;
    }
    let next = due(seat);
    seat.show();
    Some(next)
}

/// 到点了：有一次撤回还能恢复的搁着、欠一次，别的交这一次。交回固定间隔的下一次（同一条线程接着等）。
fn due<S: Seat>(seat: &mut S) -> Option<i64> {
    if seat.undoable() {
        let once = seat.run().once;
        let looping = seat.run().now.as_mut()?;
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
    fire(seat, None)
}

/// 交这一次：状态照这一次改好，交给 [`Seat::land`]。`typed` 是人亲手敲 `/loop` 的那一行（只有开的那一刻有）。交回固定间隔的
/// 下一次。
fn fire<S: Seat>(seat: &mut S, typed: Option<&str>) -> Option<i64> {
    let once = seat.run().once;
    let looping = seat.run().now.as_mut()?;
    looping.held = false;
    let (id, prompt, pace) = (looping.id.clone(), looping.prompt.clone(), looping.pace);
    let (kind, next) = match (once, pace) {
        (true, _) => (Kind::Once, None),
        (false, Pace::Fixed { every }) => (Kind::Fixed, Some(after(every))),
        (false, Pace::Dynamic) => (Kind::Dynamic, None),
    };
    looping.next = next.and_then(stamp);
    if once {
        seat.run().stop();
        seat.mark(false);
    }
    seat.land(Fire {
        id: &id,
        kind,
        prompt,
        typed,
    });
    next
}

/// 人敲的 `/loop`：开一个（换掉原来的），开的那一刻当场交一次（带着人敲的那一行）；`Off` 停掉。交回停掉了没有、开了没有（开了的
/// 调的一方放开锁以后叫会话线程看一眼）。
pub fn order<S: Seat, H: Host>(
    seat: &mut S,
    asked: &schedule::Asked<'_>,
    typed: &str,
    host: &dyn Fn() -> H,
) -> (bool, bool) {
    let stopped = seat.run().stop();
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
            seat.run().start(pace, prompt, false);
            if !stopped {
                seat.mark(true);
            }
            if let Some(next) = fire(seat, Some(typed)) {
                arm(seat, next, host);
            }
        }
        None if stopped => seat.mark(false),
        None => {}
    }
    seat.show();
    (stopped, starting)
}

/// `/stop`、`/loop off` 以外停掉（`/stop` 一并停掉循环和挂着的到点继续，同旧程序 LM-44）：有的记一条、交给界面。
pub fn stop<S: Seat>(seat: &mut S) {
    if seat.run().stop() {
        seat.mark(false);
        seat.show();
    }
}

/// 会话线程闲下来（送完一批）时看一眼（同旧程序 `loop_settled`）：她自己定节奏的循环交过了、闲下来了、她没定下一次（那一轮
/// 出错、被打断的也算），下一次定在 [`IDLE_NEXT`] 以后（LP-1），和她自己定的同一个定时器；欠着一次的、撤回不再能恢复了、会话
/// 闲着，补交这一次（固定间隔的从这一刻往后数下一次）。只在这时看，不另起定时器去问。
/// 交回补交了没有（补交了的调的一方放开锁以后叫会话线程看一眼）。
pub fn settled<S: Seat, H: Host>(seat: &mut S, host: &dyn Fn() -> H) -> bool {
    if !seat.quiet() || seat.closing() {
        return false;
    }
    if seat.run().unpaced() {
        unpaced(seat, host);
        return false;
    }
    let held = seat.run().now.as_ref().is_some_and(|l| l.held);
    if !held || seat.undoable() {
        return false;
    }
    if let Some(next) = fire(seat, None) {
        arm(seat, next, host);
    }
    seat.show();
    true
}

/// LP-1 的兜底：她自己定节奏、没定下一次的，下一次定在 [`IDLE_NEXT`] 以后。单独一个不内联的函数（2026-12-06 帮手九十八）：
/// 放在 [`settled`] 里时它跟着内联进终端的会话线程（`session::Owner::run`），电脑版的程序比主线多五百来字节；一轮结束只走一次，
/// 多一次调用不算什么。
#[inline(never)]
fn unpaced<S: Seat, H: Host>(seat: &mut S, host: &dyn Fn() -> H) {
    let next = now_ms().saturating_add(idle_next_ms());
    if let Some(l) = seat.run().now.as_mut() {
        l.next = stamp(next);
    }
    arm(seat, next, host);
    seat.show();
}

/// 重开会话时：上一次关窗口时循环还开着的记一条 `closed`（补发照它写一行「已停止」）。
pub fn left_running(log: &lm2_core::store::Log) {
    let Some(line) = log.last_mark("loop", false) else {
        return;
    };
    let mut buf = Vec::new();
    let on = log.read(line, &mut buf).is_ok()
        && record::Record::parse(&buf, true).is_ok_and(|rec| rec.on);
    if on && log.append(&record::looped(false, true)).is_err() {}
}

/// `schedule_wakeup` 问开着的这个会话（会话线程上，回合里）：同旧程序 `schedule_asked`。
pub fn schedule<S: Seat, H: Host>(
    seat: &mut S,
    ask: Ask,
    host: &dyn Fn() -> H,
) -> Result<Answer, Refused> {
    let run = seat.run();
    let running = match &run.now {
        Some(_) if run.once => Some(Pace::Dynamic),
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
            seat.run().start(Pace::Dynamic, prompt, true);
            if let Some(l) = seat.run().now.as_mut() {
                l.next = stamp(next);
            }
            seat.mark(true);
            arm(seat, next, host);
            Ok(Answer::Woken { next_ms: next })
        }
        (Some(Pace::Dynamic), Ask::Stop) => {
            seat.run().stop();
            seat.mark(false);
            Ok(Answer::Stopped)
        }
        (Some(Pace::Dynamic), Ask::Wakeup { delay, prompt }) => {
            let next = after(delay);
            if let Some(l) = seat.run().now.as_mut() {
                l.next = stamp(next);
                // 欠着一次的：她自己定的下一次盖过它，不再补交。
                l.held = false;
                if let Some(prompt) = prompt {
                    l.prompt = prompt;
                }
            }
            seat.mark(true);
            arm(seat, next, host);
            Ok(Answer::Woken { next_ms: next })
        }
    };
    seat.show();
    answered
}
