//! 这个窗口里有没有事在运行（SA-1b）：正在说话的会话、留在后台的会话，各自的「还有事在运行」（`lm2_core::store::Busy`：一轮在跑，
//! 或者派的子代理还有没报完的）一变，这里当场汇总一次，变了的交给界面（[`Update::Running`]）。herdr 报不报工作中、会话列表和
//! 侧边栏「最近会话」里后台的会话转不转圈都照它，界面不自己拼。
//!
//! 留在后台的会话在后台跑完了（不再有事在运行）、人还没切过去看的，记成「已完成」（[`Running::done`]），切过去（成了正在说话的）
//! 就消掉。只记在内存里，不写盘；别的窗口的会话不记（交给别的窗口了的、删掉了的消掉）。

use std::sync::{Arc, Mutex, MutexGuard, Weak};

use lm2_core::store::Busy;

use super::{Deliver, Update};
use crate::core::Running;

/// 汇总的那一份，引擎线程和会话线程共用（会话线程上改了「还有事在运行」时调它）。
pub(super) struct Activity {
    deliver: Deliver,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// 正在说话的、留在后台的会话，醒着的子会话（人切进去说话的那一轮也算）：编号、它的「还有事在运行」、是不是主会话（子会话
    /// 不记「已完成」）。
    watched: Vec<(String, Arc<Busy>, bool)>,
    /// 正在说话的那一个。
    current: Option<String>,
    /// 在后台跑完了、人还没切过去看的。
    done: Vec<String>,
    /// 上一次交给界面的。
    told: Option<Running>,
}

impl Activity {
    pub fn new(deliver: Deliver) -> Arc<Activity> {
        Arc::new(Activity {
            deliver,
            state: Mutex::new(State::default()),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 引擎线程办完一条命令以后：这一刻正在说话的（`current`）、看着的是哪几个（`watched`，连正在说话的）。新来的订它变了；
    /// 正在说话的不再算「已完成」。
    pub fn set(self: &Arc<Self>, watched: Vec<(String, Arc<Busy>, bool)>, current: Option<String>) {
        let mut state = self.state();
        for (id, busy, _) in &watched {
            let known = state.watched.iter().any(|(_, b, _)| Arc::ptr_eq(b, busy));
            if !known {
                let (me, id) = (Arc::downgrade(self), id.clone());
                busy.watch(Arc::new(move || changed(&me, &id)));
            }
        }
        state.watched = watched;
        if let Some(id) = &current {
            state.done.retain(|d| d != id);
        }
        state.current = current;
        self.publish(&mut state);
    }

    /// 不再记 `id` 是「已完成」（删掉了、交给别的窗口了）。
    pub fn forget(&self, id: &str) {
        let mut state = self.state();
        state.done.retain(|d| d != id);
        self.publish(&mut state);
    }

    /// 变了的交给界面。
    fn publish(&self, state: &mut State) {
        let now = Running {
            busy: state
                .watched
                .iter()
                .filter(|(_, b, _)| b.running())
                .map(|(id, ..)| id.clone())
                .collect(),
            done: state.done.clone(),
        };
        if state.told.as_ref() != Some(&now) {
            state.told = Some(now.clone());
            if !(self.deliver)(Update::Running(now)) {}
        }
    }
}

/// 会话 `id` 的「还有事在运行」变了（会话线程、任务表那一头调）：留在后台的跑完了记成「已完成」，又跑起来的不再是，再汇总一次。
fn changed(me: &Weak<Activity>, id: &str) {
    let Some(me) = me.upgrade() else {
        return;
    };
    let mut state = me.state();
    let found = state
        .watched
        .iter()
        .find(|(w, _, main)| *main && w == id)
        .map(|(_, b, _)| b.running());
    state.done.retain(|d| d != id);
    if found == Some(false) && state.current.as_deref() != Some(id) {
        state.done.push(id.to_owned());
    }
    me.publish(&mut state);
}

impl super::Engine {
    /// 办完一条命令：正在说话的、留在后台的、醒着的子会话交给 [`Activity`] 看着（子会话不记「已完成」）。
    pub(super) fn watch(&mut self) {
        let mut watched: Vec<(String, Arc<Busy>, bool)> = self
            .live
            .iter()
            .chain(&self.parked)
            .filter_map(|l| Some((l.id().to_owned(), l.busy_mark()?, true)))
            .collect();
        for kid in super::children::locked(&self.kids).iter() {
            if let Some(busy) = kid.live.as_ref().and_then(super::Live::busy_mark) {
                watched.push((kid.id.clone(), busy, false));
            }
        }
        let current = self.live.as_ref().map(|l| l.id().to_owned());
        self.activity.set(watched, current);
    }
}

#[cfg(test)]
mod tests;
