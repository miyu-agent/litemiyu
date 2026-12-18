//! ACP 的会话里派的子代理（阶段 3 P1，同旧程序 `cli/acp/mod.rs`）：子会话各一条线程跑在这个进程里
//! （`lm2_core::agents::runner`），回报写进父会话的日志、下一句话时带上（同后台命令，编辑器那一头不另开一轮）。子代理不问人：
//! 要人确认的那一套 2026-12-05 随「把别的 agent 当模型」一起去掉了（RM-1）；高危命令以前直接拒，2026-12-07 起不再拦（HZ-3）；
//! 模型问人的 `ask_user` 2026-12-14 删了（CT-3b）。

use std::path::Path;
use std::sync::Arc;

use lm2_core::setup::{Model, Paths};
use lm2_core::store::Session;

#[cfg(target_os = "android")]
pub mod agents;
use super::session::Ctx;

/// 给 ACP 的会话备好派子代理、发话的两头：子会话各一条线程；「空了告诉我」的通知记进日志，下一句话时带上。
pub fn equip(session: &mut Session, ctx: &Arc<Ctx>, (paths, model, cwd): (&Paths, &Model, &Path)) {
    #[cfg(not(target_os = "android"))]
    let id = session.meta.id.clone();
    follow(session, ctx, (paths, model, cwd));
    // Android 上收得到别的会话的话（`session/peers.rs`）。
    #[cfg(target_os = "android")]
    let desk = super::session::peers::desk(session, &paths.data);
    #[cfg(not(target_os = "android"))]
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
pub fn follow(session: &mut Session, ctx: &Arc<Ctx>, (paths, model, cwd): (&Paths, &Model, &Path)) {
    let Some(parent) = lm2_core::agents::Parent::of(session, paths, model, cwd) else {
        return;
    };
    // 看着子代理跑（第十五节，只在 Android 上，`agents.rs`）；电脑上用不到 `ctx`。
    #[cfg(target_os = "android")]
    let watch = agents::watcher(ctx, &session.meta.id, cwd);
    #[cfg(not(target_os = "android"))]
    let _ = ctx;
    let spawner = lm2_core::agents::runner::Spawner::new(parent);
    #[cfg(target_os = "android")]
    let spawner = spawner.watched(watch);
    session.set_agents(Arc::new(spawner));
}
