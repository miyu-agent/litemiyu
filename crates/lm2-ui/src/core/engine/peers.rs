//! 窗口之间的话在全屏界面这一头（阶段 3 P3，旧程序 `lm-engine/src/session/peers*`、界面 `Push::Foreign`、`Push::PeerIdle`）：
//! 主会话开好以后起一条等收件目录的小线程（`lm2_core::peers::Listener`，空闲的窗口不起），读到的一封封办：
//!
//! - 别的会话发来的话：包一层 `<session-message>` 落盘（界面照原话画「从会话 … 收到消息」），记进还没被听到的，叫醒会话线程。
//! - 「空了告诉我」的登记：记进名单（这时闲着的当场回一封 `idle`）；会话闲下来、关了时回（`session.rs`、[`Live::close`]）。
//! - 等的会话空了、关了：是在等的才记一条（`<session-idle>`），空了的叫醒她；对方没开着的订的时候当场照 `closed` 记（`Desk::watch`）。

use lm2_core::mpsc;
use lm2_core::peers::desk::{Desk, Note};
use lm2_core::peers::{Letter, Listener, render};
use lm2_core::record;
use std::sync::{Arc, Mutex};

use super::live::{Ctx, Job};
use super::{Push, push};

/// 等的作废了多久（小时，同旧程序 `WATCH_HOURS`）：写进 `expired` 那一句。
const WATCH_HOURS: u64 = 24;

/// 照会话那一头备一份发话的：通知落盘、推给界面，空了的叫醒会话线程（`wake` 是交给它的通道，关会话时放掉）。
pub(super) fn desk_for(
    ctx: &Arc<Ctx>,
    upstream: Option<(Arc<lm2_core::jobs::Jobs>, String)>,
    wake: Arc<Mutex<Option<mpsc::Sender<Job>>>>,
) -> Arc<Desk> {
    let weak = Arc::downgrade(ctx);
    let note: Note = Box::new(move |peer, reason, status| {
        if let Some(ctx) = weak.upgrade() {
            ctx.peer_note(peer, reason, status, &wake);
        }
    });
    Arc::new(Desk::new(
        ctx.paths().data.clone(),
        ctx.id.clone(),
        upstream,
        note,
    ))
}

impl Ctx {
    /// 一条「空了告诉我」的通知：落盘、推给界面；空了的记进会叫醒她的，叫醒会话线程。
    fn peer_note(
        &self,
        peer: &str,
        reason: &str,
        status: Option<&str>,
        wake: &Arc<Mutex<Option<mpsc::Sender<Job>>>>,
    ) {
        let text = render::idle(peer, reason, status, WATCH_HOURS);
        let Ok(at) = self
            .log
            .append(&record::peer_idle(&text, peer, reason, status))
        else {
            return;
        };
        push(
            &self.deliver,
            Push::PeerIdle {
                session: peer.to_owned(),
                reason: reason.to_owned(),
                status: status.map(str::to_owned),
            },
        );
        if reason == "idle" {
            self.shared().wakers.push(at as u64 + 1);
            poke(wake);
        }
    }

    /// 别的会话 `from` 发来的一句：包一层标签落盘（开回合的那一句前面带变了的几块），推给界面，记进还没被听到的。
    fn foreign(&self, from: &str, text: &str) -> bool {
        let mut shared = self.shared();
        let idle = shared.cancel.is_none();
        let context = idle.then(|| self.facts(&shared.now)).flatten();
        let block = render::message(from, text);
        let line = record::user_from(&block, context.as_deref(), from, Some(text));
        let Ok(at) = self.log.append(&line) else {
            return false;
        };
        let seq = at as u64 + 1;
        push(
            &self.deliver,
            Push::Foreign {
                seq,
                from: from.to_owned(),
                text: text.to_owned(),
            },
        );
        shared.unheard.push(seq);
        true
    }
}

fn poke(wake: &Arc<Mutex<Option<mpsc::Sender<Job>>>>) {
    let wake = wake
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(tx) = wake.as_ref()
        && tx.send(Job::Wake).is_err()
    {}
}

/// 起等收件目录的线程（主会话）：读到的照 [`arrived`] 办。起不了的不起（信留着，下次打开再读）。
pub(super) fn listen(
    ctx: &Arc<Ctx>,
    desk: &Arc<Desk>,
    dir: &std::path::Path,
    wake: Arc<Mutex<Option<mpsc::Sender<Job>>>>,
    holder: Holder,
) -> Option<Listener> {
    let (ctx, desk) = (Arc::clone(ctx), Arc::clone(desk));
    Listener::start(
        dir,
        Arc::new(move |letter| arrived(&ctx, &desk, letter, &wake, &holder)),
    )
}

/// 拿着会话的这一头（阶段 3 P5）：界面看不看着它（留在后台的关着闸）、收件目录（回绝的记号放这里）。
pub(super) type Holder = (Arc<std::sync::atomic::AtomicBool>, std::path::PathBuf);

/// 收件目录里的一封：办了的交回真（删掉），会话在停下的交回假（留着下次打开再读）。
fn arrived(
    ctx: &Ctx,
    desk: &Desk,
    letter: &Letter,
    wake: &Arc<Mutex<Option<mpsc::Sender<Job>>>>,
    (muted, inbox): &Holder,
) -> bool {
    if ctx.shared().closing {
        return false;
    }
    match letter {
        Letter::Message { from, text, .. } => {
            desk.outbox.heard(from);
            if !ctx.foreign(from, text) {
                return false;
            }
            poke(wake);
        }
        // 订进名单（同旧程序 `waiters.rs`：闲着时订的「不上膛」，等它下一次忙完）；闲着、订的那一刻以后忙完过一轮的（登记晚读到）
        // 当场回（C-206）。
        Letter::Watch { from, since } => {
            let idle = ctx.shared().cancel.is_none();
            match idle && desk.finished_since(*since) {
                true => {
                    let status = lm2_core::jobs::peek(&ctx.log).reply;
                    desk.waited_by(from, *since, Some(status.as_deref()));
                }
                false => desk.waited_by(from, *since, None),
            }
        }
        Letter::Idle { from, status, .. } => {
            desk.outbox.heard(from);
            if desk.answered(from) {
                (desk.note)(from, "idle", status.as_deref());
            }
        }
        Letter::Closed { from, .. } => {
            if desk.answered(from) {
                (desk.note)(from, "closed", None);
            }
        }
        // 人从命令行说的一句（P4）：照人在输入框里打的一句办。
        Letter::Say { id, text, .. } => {
            if ctx.cli_say(text, id).is_err() {
                return false;
            }
            poke(wake);
        }
        // 请放手（P5）：留在后台的停下放开锁，会话线程收尾退出；正显示着的不放（`handover.rs`）。
        Letter::Handover { at, .. } => {
            if super::handover::asked(ctx, *at, muted, inbox) {
                poke(wake);
            }
        }
    }
    true
}
