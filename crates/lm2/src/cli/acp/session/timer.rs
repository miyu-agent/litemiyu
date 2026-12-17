//! ACP 主会话的定时醒来（CT-14）：`schedule_wakeup` 同全屏的「到点继续」（`lm2-ui` 的 `core/engine/looping.rs`）。定时器用子代理
//! 那一份（`lm2_core::agents::wakeup` 的 [`Timer`]、[`Port`]）：一个会话一个，再调换时刻（带 `prompt` 的换那句话），带 `stop`
//! 取消；到点把那句话包成 `<scheduled-task>` 落盘，交给会话线程（[`Job::Woke`]，同回报叫醒她）：闲着的开一轮，正忙的由这一轮的
//! 下一次请求带上，这一轮最后一次请求以后才落盘的，这一轮跑完补开一轮（`heard` 比它小）。落盘时会话闲着的，前面带上变了的环境块
//! （同全屏，[`Seen`]）。
//!
//! 同全屏：`session/cancel`（全屏按 `Esc`）只停这一轮，挂着的照旧；关会话、进程退出时取消（`handle.rs` 的 `stop`），重开的不恢复。
//! 挂着的会话不歇下（`Handle::idle`，同子代理定着下一次时不歇）；歇下那一刻正好到点的，照回报那样记在 `missed`，叫起来以后再交。

use lm2_core::mpsc::Sender;
use std::sync::Arc;

use lm2_core::agents::wakeup::{Port, Timer};
use lm2_core::presets::Chosen;
use lm2_core::prompt;

use super::{Job, Owner, state};

/// 环境块要的、换模型和思考程度时会变的那几样：会话线程每办完一件照它自己记一遍（[`Owner::note_seen`]），定时器线程到点时照它拼。
#[derive(Clone, Default)]
pub struct Seen {
    provider: String,
    model: String,
    effort: Option<String>,
    preset: Chosen,
}

impl Owner {
    /// 记下环境块要的那几样（同 `prompt` 里拼环境块用的）。
    pub(super) fn note_seen(&self) {
        let seen = Seen {
            provider: self.conn.provider_shown.clone(),
            model: (self.model.split_once('/'))
                .map_or("", |(_, name)| name)
                .to_owned(),
            effort: self.conn.effort().map(str::to_owned),
            preset: self.conn.preset().clone(),
        };
        state(&self.state).seen = seen;
    }
}

/// 给会话接上定时器（`schedule_wakeup` 照它定），交回它：主线程看它挂没挂着（挂着的不歇下）、关会话时取消。到点叫醒会话线程用
/// 不算数的发送端（不拖住会话线程收尾）。
pub fn arm(owner: &mut Owner, inbox: &Sender<Job>) -> Arc<Timer> {
    owner.note_seen();
    let knock = inbox.downgrade();
    let shared = Arc::clone(&owner.state);
    let fired = move |seq: u64| {
        let mut s = state(&shared);
        if s.resting {
            s.missed = Some(s.missed.map_or(seq, |m| m.max(seq)));
            return;
        }
        drop(s);
        let _ = knock.send(Job::Woke(seq));
    };
    let shared = Arc::clone(&owner.state);
    let log = Arc::clone(owner.session.log());
    let (cwd, id, paths) = (owner.cwd.clone(), owner.id.clone(), owner.paths.clone());
    // 落盘时会话闲着的带上变了的环境块，正忙的不带（同全屏 `fire`）。
    let context = move || {
        let seen = {
            let s = state(&shared);
            if s.busy {
                return None;
            }
            s.seen.clone()
        };
        let who = prompt::Identity {
            cwd: &cwd,
            session: &id,
            provider: &seen.provider,
            model: &seen.model,
            effort: seen.effort.as_deref(),
            paths: &paths,
            model_after: false,
            preset: &seen.preset,
            venue: None,
            mcp: None,
        };
        prompt::facts(&log, &who)
    };
    let timer = Timer::with_context(
        Arc::clone(owner.session.log()),
        Box::new(fired),
        Some(Box::new(context)),
    );
    owner
        .session
        .set_wakeups(Arc::new(Port(Arc::clone(&timer))));
    timer
}
