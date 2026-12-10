//! 任务表把没报完的子代理计数同步给会话的「还有事在运行」（SA-1b）。

use std::sync::Arc;

use super::{Jobs, locked};

impl Jobs {
    /// 没报完的子代理有几个记进会话的「还有事在运行」（[`crate::store::Busy`]）：派出、报完、停掉时都记一次。
    pub(crate) fn track(&self, busy: Arc<crate::store::Busy>) {
        busy.agents(self.agents_running());
        *locked(&self.busy) = Some(busy);
    }

    /// 会话的「还有事在运行」（全屏界面订它变了，告诉界面这个窗口有没有事在运行）；会话外面造的表没有。
    pub fn busy(&self) -> Option<Arc<crate::store::Busy>> {
        locked(&self.busy).clone()
    }

    /// 子代理派出、报完、又干活、停掉以后：没报完的有几个照表重记（[`Jobs::track`]）。
    pub(super) fn recount(&self) {
        let busy = locked(&self.busy).clone();
        if let Some(busy) = busy {
            busy.agents(self.agents_running());
        }
    }
}
