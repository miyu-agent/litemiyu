//! 切回、重开一个会话时，子代理状态行要的（SA-1a，2026-12-09 项目主人：「从一个有子代理会话切到别的会话再切回来，子代理状态行
//! 的读秒和 token 计数就异常了，似乎被重置了」）：界面换会话时把子代理那一张表清了，读回日志只认得出派出去、报回来的那几条。
//! 这里照引擎的任务表补上各子代理这时在不在跑（报完了又被留言叫醒、还没再报的，日志里看不出来），和各一共用了多少 token：
//! 这个窗口里醒着、歇下的子会话照它的账，别的（重开的会话以前派的）照它的日志末尾往前读（`lm2_core::jobs::used`，最多读
//! 8 MiB），在一条短命的线程里读完再交一回。读秒照日志里派出去、报回来的时刻算（`replay/jobs.rs`），不在这里。

use std::path::Path;
use std::sync::Arc;

use super::super::children::{Kids, locked};
use super::super::live::Live;
use super::super::{Deliver, Update};

/// 交 `live` 派的子代理这时的样子（[`Update::AgentsNow`]）。一个都没派过的不交。
pub(super) fn tell(deliver: &Deliver, live: &Live, kids: &Kids, data: Option<&Path>) {
    let Some(jobs) = live.ctx().jobs.as_ref() else {
        return;
    };
    let agents = jobs.agents_now();
    if agents.is_empty() {
        return;
    }
    let session = live.id().to_owned();
    let running = agents.iter().map(|(_, s, on)| (s.clone(), *on)).collect();
    let mut tokens = Vec::new();
    let mut unknown = Vec::new();
    {
        let kids = locked(kids);
        for (_, id, _) in &agents {
            let kid = kids.iter().find(|k| &k.id == id);
            let tally = kid.and_then(|k| match (&k.live, &k.asleep) {
                (Some(live), _) => Some(live.tally(false)),
                (None, Some(asleep)) => Some(asleep.tally.clone()),
                _ => None,
            });
            match tally {
                Some(tally) => tokens.push((id.clone(), tally.tokens())),
                None => unknown.push(id.clone()),
            }
        }
    }
    let _ = deliver(Update::AgentsNow {
        session: session.clone(),
        running,
        tokens,
    });
    let Some(data) = data.filter(|_| !unknown.is_empty()) else {
        return;
    };
    let (deliver, data) = (Arc::clone(deliver), data.to_path_buf());
    let spawned = std::thread::Builder::new()
        .name("agents-now".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            let tokens: Vec<(String, u64)> = unknown
                .into_iter()
                .filter_map(|id| {
                    let log = lm2_core::store::peek(&data, &id).ok()?;
                    Some((id, lm2_core::jobs::used(&log)))
                })
                .collect();
            if !tokens.is_empty() {
                let _ = deliver(Update::AgentsNow {
                    session,
                    running: Vec::new(),
                    tokens,
                });
            }
        });
    if spawned.is_err() {}
}
