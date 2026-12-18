//! 循环和定时触发（阶段 3 P6，照 litemiyu `02f0b081` 的 `lm-engine/src/session/looping.rs`、`session/actor/looping.rs`、界面
//! `core/engine/looping.rs`）：人敲 `/loop`、她调 `schedule_wakeup`，到点把那句话交进这个会话开一轮。
//!
//! 只在窗口开着时有（LiteMiyu 没有常驻的进程）：状态记在会话的 [`Shared`] 里（[`LoopRun`]），窗口关了、会话关了就停；日志里
//! 只记开着没有（`loop` 那一种记录，[`lm2_core::record::looped`]），重开时最后一条还开着的记一条 `closed`，界面写一行「上次
//! 关闭窗口时循环和定时触发已停止」（[`left_running`]）。一个会话至多一个循环：再开一个换掉原来的；挂着的到点继续（她在没开着
//! 循环时调 `schedule_wakeup` 写了那句话）和循环是同一格、同一个定时器。
//!
//! 定时器是一条用到才起的小线程（128 kB 栈，[`run::arm`]）：开着循环、挂着到点继续时才有，停了、换了、会话关了就退出（它等的
//! 通道断开）。空闲的窗口一条都不起（第七节红线）。到点时：有一次撤回还能恢复的这一次不交、记着欠一次（界面写「循环在等
//! 撤回处理」，撤回处理了由 [`settled`] 补交）；别的照「别处来的话」交（落盘、推给界面、记进会叫醒她的，同后台命令的回报）：
//! 闲着开一轮，正忙的下一次请求带上。固定间隔的照交的那一刻往后数下一次；她自己定节奏的等她定，那一轮结束了（出错、被打断
//! 的也算）她没定下一次、也没停掉的，下一次定在 [`run::IDLE_NEXT`] 以后（LP-1，2026-12-05 项目主人），只有明确的停才结束
//! （她带 `stop`、`/loop off`、`/stop`、关窗口）；到点继续的交一次就没了。

use lm2_core::mpsc;
use std::sync::{Arc, Mutex, Weak};

use lm2_core::schedule::{self, Answer, Ask, Refused};

use super::live::{Ctx, Job, Live, Shared};
use super::{Push, Update, push};
use crate::compat::session::Looping;

/// 不依赖界面的那一层（2026-12-04 帮手七十二从这里挪出去，规矩照原样）：这里是全屏界面那一头（[`Here`]、[`Term`]）。
pub(crate) mod run;

#[cfg(test)]
use run::IDLE_NEXT;
pub(in crate::core::engine) use run::{LoopRun, left_running};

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
    if ctx
        .log
        .append(&lm2_core::record::looped(on, false))
        .is_err()
    {}
}

/// 拿着会话的锁的全屏界面那一头。
struct Here<'a> {
    ctx: &'a Ctx,
    shared: &'a mut Shared,
}

impl run::Seat for Here<'_> {
    fn run(&mut self) -> &mut LoopRun {
        &mut self.shared.looping
    }

    fn undoable(&self) -> bool {
        self.shared.undoable
    }

    fn closing(&self) -> bool {
        self.shared.closing
    }

    fn quiet(&self) -> bool {
        let shared = &self.shared;
        shared.cancel.is_none() && shared.unheard.is_empty() && shared.wakers.is_empty()
    }

    fn mark(&self, on: bool) {
        mark(self.ctx, on);
    }

    fn show(&self) {
        show(self.ctx, self.shared);
    }

    /// 落盘、推给界面、记进会叫醒她的。
    fn land(&mut self, fire: run::Fire<'_>) {
        let (ctx, shared) = (self.ctx, &mut *self.shared);
        let run::Fire {
            id,
            kind,
            prompt,
            typed,
        } = fire;
        // 列表里照第一句话写名字：人亲手敲的那一行就是第一句（同发行版）。
        if ctx.fresh() {
            shared.first = Some(typed.unwrap_or(&prompt).to_owned());
        }
        // 开一个回合的那一句前面带变了的几块（同你说的话）。
        let idle = shared.cancel.is_none();
        let context = idle.then(|| ctx.facts(&shared.now)).flatten();
        let text = schedule::wrapped(id, kind, &prompt);
        let line =
            lm2_core::record::user_woke(&text, context.as_deref(), (id, kind), &prompt, typed);
        let Ok(at) = ctx.log.append(&line) else {
            return;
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
                looping: kind != schedule::Kind::Once,
            },
        };
        push(&ctx.deliver, shown);
        shared.wakers.push(seq);
    }
}

/// 定时器线程拿着的全屏界面那一头：会话（关了就升不上来）、叫醒会话线程的通道。
struct Term {
    ctx: Weak<Ctx>,
    wake: Slot,
}

impl Term {
    fn of(ctx: &Arc<Ctx>, wake: &Slot) -> Term {
        Term {
            ctx: Arc::downgrade(ctx),
            wake: Arc::clone(wake),
        }
    }
}

impl run::Host for Term {
    fn due(&self, generation: u64) -> Option<Option<i64>> {
        let ctx = self.ctx.upgrade()?;
        let mut shared = ctx.shared();
        run::due_now(
            &mut Here {
                ctx: &ctx,
                shared: &mut shared,
            },
            generation,
        )
    }

    fn poke(&self) {
        poke(&self.wake);
    }
}

/// 人敲的 `/loop`（引擎线程上）：开一个（换掉原来的），开的那一刻当场交一次（带着人敲的那一行）；`Off` 停掉。交回停掉了没有。
pub(in crate::core::engine) fn order(
    ctx: &Arc<Ctx>,
    asked: &schedule::Asked<'_>,
    typed: &str,
    wake: &Slot,
) -> bool {
    let mut shared = ctx.shared();
    let mut here = Here {
        ctx,
        shared: &mut shared,
    };
    let (stopped, starting) = run::order(&mut here, asked, typed, &|| Term::of(ctx, wake));
    drop(shared);
    if starting {
        poke(wake);
    }
    stopped
}

/// `/stop`、`/loop off` 以外停掉（`/stop` 一并停掉循环和挂着的到点继续，同旧程序 LM-44）：有的记一条、交给界面。
pub(in crate::core::engine) fn stop(ctx: &Ctx) {
    let mut shared = ctx.shared();
    run::stop(&mut Here {
        ctx,
        shared: &mut shared,
    });
}

/// 会话线程闲下来（送完一批）时看一眼（同旧程序 `loop_settled`，规矩在 [`run::settled`]）。
pub(in crate::core::engine) fn settled(ctx: &Arc<Ctx>, wake: &Slot) {
    let mut shared = ctx.shared();
    let mut here = Here {
        ctx,
        shared: &mut shared,
    };
    if run::settled(&mut here, &|| Term::of(ctx, wake)) {
        drop(shared);
        poke(wake);
    }
}

/// 会话关了（关窗口、`/new` 闲着的、退出）：定时器停下；日志里照旧记着开着（重开时说停了）。
pub(in crate::core::engine) fn close(shared: &mut Shared) {
    shared.looping.disarm();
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
        let mut here = Here {
            ctx: &ctx,
            shared: &mut shared,
        };
        run::schedule(&mut here, ask, &|| Term::of(&ctx, &self.wake))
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
pub(crate) fn receipt(asked: &schedule::Asked<'_>, stopped: bool) -> crate::compat::event::Said {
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
