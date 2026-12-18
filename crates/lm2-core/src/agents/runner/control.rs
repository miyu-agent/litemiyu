//! 人往子代理的对话里说话、打断它这一轮（只在 Android 上，2026-12-07 帮手一百二十）：手机应用切进一个子代理以后，输入框里说的话、
//! 打断交给它，同终端（`lm2-ui` 的 `core/engine/viewing.rs` 的 `for_kid`：`Command::Send` 照 `live.say`，`Command::Interrupt`
//! 照 `live.interrupt`）。
//!
//! - 说话：同终端子会话里人说的一句（`record::user_told`，包一层 `<user-message>`，欠着的回报注明人插过话：[`super::Duty::from_person`]），
//!   当场落盘；它这一轮在跑的，下一次请求带上（同终端「插的话」），闲着、歇下了的叫起来开一轮。不是父会话的留言：不欠回报
//!   （终端同样只记「人插过话」）。停了的、叫不起来的不收。
//! - 打断：只取消在跑的这一轮（同终端打断子会话，不停掉它）：这一轮照「被打断」结束，欠着的回报照旧欠着（[`super::Duty::take`]
//!   不报被打断的），它闲着等下一句。还没被带上的人说的话照旧排着、接着开下一轮（同终端两下 `Esc`）；已经被在路上的请求带上、
//!   模型还一个字没回的留在被打断的这一轮（同终端 `carried` 为假，AF-4）。
//!
//! - 报完了的子代理被人说的话叫起来：任务表里那一格照在跑算（列表照它报），说的那一轮完了、不欠父会话回报的回到原来的结束
//!   （帮手一百二十一在模拟器上实测：原来一直算在跑，它上一级等它的回报也一直等）。
//!
//! 子代理的句柄由任务表里它那一格（`AgentLink` 的 `stop`）拿着，这里只记弱引用，按子会话编号找（孙辈也一样）。

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use super::{Duty, Handle, Kid, Life, Msg, locked};

/// 跑过的子代理：子会话编号、它的句柄（任务表里那一格没了就找不到）、人说话把它从报完了叫起来时它原来的结束（[`ended`]）。
type Held = (String, Weak<Handle>, Option<(&'static str, Duration)>);
static HELD: Mutex<Vec<Held>> = Mutex::new(Vec::new());

/// 记下刚派出去的子代理 `session` 的句柄，交回任务表里拿着的那一份（顺手去掉已经没了的）。
pub(super) fn held(session: &str, handle: Handle) -> Arc<Handle> {
    let handle = Arc::new(handle);
    let mut all = locked(&HELD);
    all.retain(|(_, h, _)| h.strong_count() > 0);
    all.push((session.to_owned(), Arc::downgrade(&handle), None));
    handle
}

fn find(session: &str) -> Option<Arc<Handle>> {
    locked(&HELD)
        .iter()
        .find(|(s, _, _)| s == session)
        .and_then(|(_, h, _)| h.upgrade())
}

/// 记下（`Some`）、取走（`None`）子代理 `session` 原来的结束。
fn rested(
    session: &str,
    was: Option<(&'static str, Duration)>,
) -> Option<(&'static str, Duration)> {
    let mut all = locked(&HELD);
    let one = all.iter_mut().find(|(s, _, _)| s == session)?;
    match was {
        Some(_) => std::mem::replace(&mut one.2, was),
        None => one.2.take(),
    }
}

/// 子代理 `session` 现在能不能说话：这一次运行里派的、没停、没叫不起来（以前的运行里派的、停了的不能）。
#[must_use]
pub fn talkable(session: &str) -> bool {
    find(session).is_some_and(|h| {
        !h.stopped.load(Ordering::SeqCst) && !matches!(*locked(&h.life), Life::Gone)
    })
}

/// 人对子代理 `session` 说了一句 `text`（原话）：落了盘、叫了它交回真；不能说话的（同 [`talkable`]）、写不进日志、叫不起来的交回假。
#[must_use]
pub fn say(session: &str, text: &str) -> bool {
    let Some(handle) = find(session) else {
        return false;
    };
    if handle.stopped.load(Ordering::SeqCst) {
        return false;
    }
    let line = crate::record::user_told(&crate::agents::person_said(text), None, text);
    // 报完了的先照在跑算（在落盘、叫它以前：它这一轮可能很快就完）；没说成的回去。
    let up = &handle.kin.upstream;
    let was = up.jobs.agent_heard(&up.job);
    if was.is_some() {
        rested(session, was);
    }
    let said = deliver(&handle, &line);
    if !said && let Some(was) = was {
        rested(session, None);
        up.jobs.agent_restored(&up.job, was);
    }
    said
}

/// 落盘、叫它（[`say`]）：醒着的写进日志、叫它看一眼，歇下了的叫起来。
fn deliver(handle: &Handle, line: &[u8]) -> bool {
    let mut life = locked(&handle.life);
    match std::mem::replace(&mut *life, Life::Gone) {
        Life::Awake(log) => {
            let said = match log.append(line) {
                Ok(at) => {
                    locked(&handle.heard).push(at as u64 + 1);
                    locked(&handle.tx).send(Msg::Wake).is_ok()
                }
                Err(_) => false,
            };
            *life = Life::Awake(log);
            said
        }
        Life::Asleep(resting) => match handle.wake(*resting, line, &handle.heard) {
            Some(log) => {
                *life = Life::Awake(log);
                true
            }
            None => false,
        },
        Life::Gone => false,
    }
}

/// 打断子代理 `session` 在跑的这一轮（不停掉它）：交回打断了没有（闲着的、找不到的是假）。
#[must_use]
pub fn interrupt(session: &str) -> bool {
    let Some(handle) = find(session) else {
        return false;
    };
    let cancel = locked(&handle.cancel).clone();
    match cancel {
        Some(cancel) => {
            cancel.cancel();
            true
        }
        None => false,
    }
}

/// 子会话线程开一轮以前：人说的、还没带上的几行（行号）交给 `due`，这一轮照「人插过话」记。
pub(super) fn heard(handle: &Handle, due: &mut Vec<u64>, duty: &mut Duty) {
    let heard: Vec<u64> = locked(&handle.heard).drain(..).collect();
    if !heard.is_empty() {
        duty.from_person();
        due.extend(heard);
    }
}

/// 一次请求带上了日志的第 `seen` 行以前的：人说的那几行带上了的，这一轮照「人插过话」记，不再排着。
pub(super) fn carried(handle: &Handle, seen: u64, duty: &mut Duty) {
    let mut heard = locked(&handle.heard);
    if heard.iter().any(|&s| s <= seen) {
        duty.from_person();
    }
    heard.retain(|&s| s > seen);
}

/// 一轮完了（在交回报以前）：不欠父会话回报的，人说话叫起来以前它原来的结束交回任务表（[`say`]）；再告诉看着的那一头。
pub(super) fn ended(handle: &Handle, duty: &Duty, kid: &Kid<'_>) {
    let was = (!duty.owes())
        .then(|| rested(&handle.kin.id, None))
        .flatten();
    if let Some(was) = was {
        let up = &handle.kin.upstream;
        up.jobs.agent_restored(&up.job, was);
    }
    if let Some(w) = &handle.kin.watch {
        w.ended(kid);
        if was.is_some() {
            w.rested(kid);
        }
    }
}

/// 没有人说的、还没带上的（歇下以前再看一眼）。
pub(super) fn quiet(handle: &Handle) -> bool {
    locked(&handle.heard).is_empty()
}
