//! ACP 的会话里派的子代理（阶段 3 P1，同旧程序 `cli/acp/mod.rs`）：子会话各一条线程跑在这个进程里
//! （`lm2_core::agents::runner`），回报写进父会话的日志、下一句话时带上（同后台命令，编辑器那一头不另开一轮）。子代理不问人：
//! 要人确认的那一套 2026-12-05 随「把别的 agent 当模型」一起去掉了（RM-1）；高危命令以前直接拒，2026-12-07 起不再拦（HZ-3）。

use std::path::Path;
use std::sync::Arc;

use lm2_core::setup::{Model, Paths};
use lm2_core::store::Session;
use lm2_core::tools::ask_user::Question;
use lm2_core::turn::{Cancel, Gate, Replied};

use super::session::Ctx;

/// 给 ACP 的会话备好派子代理、发话的两头：子会话各一条线程，要人确认的照这个会话的编号问编辑器；「空了告诉我」的通知记进日志，
/// 下一句话时带上。
pub fn equip(session: &mut Session, ctx: &Arc<Ctx>, (paths, model, cwd): (&Paths, &Model, &Path)) {
    let id = session.meta.id.clone();
    follow(session, ctx, (paths, model, cwd));
    let desk = lm2_core::peers::desk::Desk::logged(
        Arc::clone(session.log()),
        paths.data.clone(),
        id,
        None,
    );
    session.set_desk(Arc::new(desk));
}

/// 派子代理的那一头照 `model` 重备一份：开会话时、编辑器换了模型以后（`session/set_config_option`）。之后派的子代理照这时的模型
/// （2026-11-30 帮手一百零四：原来照开会话时的模型，开在对方 agent 上、换到自己的模型以后派的子代理还交给对方 agent；同旧程序
/// `Inherit::of` 照父会话这时生效的引用，全屏界面同一处 2026-11-28 已改）。已经派出去的不受影响。
pub fn follow(
    session: &mut Session,
    _ctx: &Arc<Ctx>,
    (paths, model, cwd): (&Paths, &Model, &Path),
) {
    let Some(parent) = lm2_core::agents::Parent::of(session, paths, model, cwd) else {
        return;
    };
    let gates: lm2_core::agents::runner::Gates =
        Arc::new(move |_cancel: &Cancel| Box::new(ChildAsker) as Box<dyn Gate + Send>);
    let spawner = lm2_core::agents::runner::Spawner::new(parent, gates);
    session.set_agents(Arc::new(spawner));
}

/// 子代理问编辑器的那一头：子代理不问人，题一律答不了。
pub struct ChildAsker;

impl Gate for ChildAsker {
    fn ask(&mut self, _id: &str, _questions: &[Question]) -> Replied {
        Replied::Unanswerable
    }
}
