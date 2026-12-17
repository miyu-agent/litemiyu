//! 切进子会话（阶段 3 P1，旧程序 `core/engine/view.rs`，Miyu 蓝图 `tui.md`「切进子会话」）在引擎线程这一头：人切进主会话派的
//! 一个子会话时，从它的日志边读边交（[`Update::Viewed`]，同打开旧会话；fork 的只读它自己的那一段，分叉以前的在主会话里），读完
//! 交它的限额、「钟回到现在」，之后它推的另交一份（`children.rs` 的 `wrap`，在跑的接着出字）。读的时候它推的先不另交，读到日志
//! 不再长为止（同打开留在后台的会话）。停了的子会话照它的日志只读地看。退回主会话就不再另交。
//!
//! 看着子会话时输入框里说的话、`!` 命令、打断、撤回这些交给它（旧程序 `Engine::ask` 照 `viewing` 交）；确认、提问照编号交（`asking.rs`）。

use lm2_core::mpsc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::children::locked;
use super::live::{Edited, Job};
use super::{Command, Engine, Push, Update};

impl Engine {
    /// 切进子会话 `id`、退回主会话（`None`）。找不到那个子会话的照旧看着主会话，交 [`Update::Unviewable`]：界面清掉
    /// 「正在切换会话」、提示切不进去（2026-11-28 帮手八十三，清单甲 5：原来什么都不交，界面一直等 [`Update::Viewed`]）。
    pub(super) fn view(&mut self, id: Option<String>) {
        self.view_with(id, peeked);
    }

    /// 同 [`Engine::view`]，停了的子会话照 `peek` 只读地看（测试换一个读法，不碰真的数据目录）。
    fn view_with(
        &mut self,
        id: Option<String>,
        peek: fn(&str) -> Result<Arc<lm2_core::store::Log>, String>,
    ) {
        self.unview();
        let Some(id) = id else {
            return;
        };
        // 报完了歇下的先叫起来（看着的醒着，人在里面说话、读回都照它开着的日志；不看了再歇，`unview`）。
        let found = {
            let mut kids = locked(&self.kids);
            kids.iter_mut().find(|k| k.id == id).and_then(|k| {
                let viewed = Arc::clone(&k.viewed);
                k.awake(&self.kids).map(|live| {
                    let log = Arc::clone(live.log());
                    (log, (viewed, live.flight()), live.busy())
                })
            })
        };
        let (log, viewed, busy) = match found {
            Some((log, viewed, busy)) => (log, Some(viewed), busy),
            None => match peek(&id) {
                Ok(log) => (log, None, false),
                Err(message) => {
                    let _ = (self.deliver)(Update::Unviewable {
                        session: id,
                        message,
                    });
                    return;
                }
            },
        };
        let (done, _) = mpsc::channel();
        if !(self.deliver)(Update::Viewed {
            session: id.clone(),
            pushes: Vec::new(),
            first: true,
            done,
        }) {
            return;
        }
        let session = id.clone();
        let wrap = move |pushes: Vec<Push>, done| Update::Viewed {
            session: session.clone(),
            pushes,
            first: false,
            done,
        };
        let read = super::open::replay_with(&self.deliver, &log, (log.base(), busy), !busy, &wrap);
        let read = match read {
            Ok(end) => end,
            Err(message) => {
                let (done, _) = mpsc::channel();
                let _ = (self.deliver)(Update::Failed(message));
                let _ = (self.deliver)(wrap(vec![Push::Clock(None)], done));
                log.len()
            }
        };
        // 它的限额（窗口、压缩线）、用的模型和思考强度：同打开旧会话时交一次（CT-9i：原来只交限额，底栏在它答完第一句以前不写
        // 模型，一直不写思考强度）。
        let now = {
            let kids = locked(&self.kids);
            kids.iter()
                .find(|k| k.id == id)
                .and_then(|k| k.live.as_ref())
                .map(|live| live.ctx().now())
        };
        // 读完到现在之间刚落盘的行、正在流还没落盘的那一次请求（开头、已经到了的字）拿着它的闸的锁补交，再另交它之后推的
        // （CT-9e）：原来直接另交，正在流的那一块没有开头，接着到的字接进了日志里同编号的那一块。
        if let Some((viewed, flight)) = &viewed {
            flight.open_view(&self.deliver, viewed, &log, read, &id);
        }
        if let Some(now) = now {
            for push in super::now::model_pushes(&now) {
                let _ = (self.deliver)(Update::ViewPush {
                    session: id.clone(),
                    push,
                });
            }
        }
        self.viewing = Some((id, log));
    }

    /// 不再另交正在看的子会话推来的。
    pub(super) fn unview(&mut self) {
        if let Some((id, _)) = self.viewing.take() {
            for kid in locked(&self.kids).iter().filter(|k| k.id == id) {
                kid.viewed.store(false, Ordering::SeqCst);
                // 没人看着了：报完了、闲着的歇下（叫会话线程看一眼，`session/rest.rs`）。
                if let Some(live) = &kid.live {
                    live.hand(Job::Wake);
                }
            }
        }
    }

    /// 看着子会话时要它办的交给它，交回 `None`；别的原样交回（照主会话办）。它停了的照「没发出去」「被拒」报。
    pub(super) fn for_kid(&mut self, command: Command) -> Option<Command> {
        let Some((id, _)) = &self.viewing else {
            return Some(command);
        };
        let routed = matches!(
            command,
            Command::Send { .. }
                | Command::Shell { .. }
                | Command::Interrupt { .. }
                | Command::Stop
                | Command::Withdraw(_)
                | Command::Revert
                | Command::Unrevert
                | Command::Redo { .. }
                | Command::Clear
                | Command::Compact(_)
                | Command::Title(_)
        );
        if !routed {
            return Some(command);
        }
        let mut kids = locked(&self.kids);
        let Some(live) = kids
            .iter_mut()
            .find(|k| &k.id == id)
            .and_then(|k| k.awake(&self.kids))
        else {
            drop(kids);
            let stopped = || "session stopped".to_owned();
            let update = match command {
                Command::Send { .. } | Command::Shell { .. } | Command::Redo { .. } => {
                    Update::Unsent {
                        reason: None,
                        message: stopped(),
                    }
                }
                _ => Update::Refused {
                    reason: None,
                    message: stopped(),
                },
            };
            let _ = (self.deliver)(update);
            return None;
        };
        let refused = |reason: &str| Update::Refused {
            reason: Some(reason.to_owned()),
            message: reason.to_owned(),
        };
        let update = match command {
            // 子会话里附的图不另存（照只发字办）。
            Command::Send { text, .. } => live
                .say(Job::Say(text, Vec::new(), Vec::new()))
                .err()
                .map(|message| Update::Unsent {
                    reason: None,
                    message,
                }),
            Command::Shell { text } => {
                live.say(Job::Shell(text))
                    .err()
                    .map(|message| Update::Unsent {
                        reason: None,
                        message,
                    })
            }
            Command::Interrupt { send, carried } => {
                live.interrupt(send, carried);
                None
            }
            Command::Stop => {
                live.stop();
                None
            }
            Command::Withdraw(seq) => live.withdraw(seq).err().map(refused),
            Command::Revert if live.running() => Some(refused("turn_running")),
            Command::Revert => {
                live.hand(Job::Revert);
                None
            }
            Command::Unrevert => {
                live.hand(Job::Unrevert);
                None
            }
            // 子会话里附的图不另存、粘贴块不另记（同上面的 `Send`，只发字）。
            Command::Redo { text, .. } if !live.running() => {
                live.hand_held(Job::Redo(text.map(|text| Edited {
                    text,
                    ..Edited::default()
                })));
                None
            }
            Command::Clear | Command::Compact(_) | Command::Redo { .. } if live.running() => {
                Some(refused("turn_running"))
            }
            Command::Clear => {
                live.hand_held(Job::Clear);
                None
            }
            Command::Compact(asked) => {
                live.hand_held(Job::Compact(asked));
                None
            }
            Command::Title(title) => {
                live.rename(title);
                None
            }
            _ => None,
        };
        drop(kids);
        if let Some(update) = update {
            let _ = (self.deliver)(update);
        }
        None
    }
}

/// 停了的子会话：只读地看它的日志。读不了的交回原话（目录不在了是 `no such session`）。
fn peeked(id: &str) -> Result<Arc<lm2_core::store::Log>, String> {
    let paths = lm2_core::setup::Paths::from_env()?;
    lm2_core::store::peek(&paths.data, id)
        .map(Arc::new)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "viewing_tests.rs"]
mod tests;
