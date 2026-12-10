//! 会话的「还有事在运行」（SA-1b）。

use std::path::PathBuf;
use std::sync::Arc;

/// 这个会话还有事在运行（SA-1b）：一轮在跑（会话那一头照 [`super::Session::mark_busy`] 记），或者它派的子代理还有没报完的（任务表照
/// [`Busy::agents`] 记，子代理自己又派的算在它没报完里，一层层往上）。两样都没有了才删 `busy` 文件，谁都不单独删。
/// 开着这个会话的那一头另外能订「变了」（[`Busy::watch`]），全屏界面照它告诉界面这个窗口有没有事在运行（herdr）。
pub struct Busy {
    /// `busy` 文件；只在内存里的会话没有。
    path: Option<PathBuf>,
    state: std::sync::Mutex<(bool, usize)>,
    watcher: std::sync::Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

/// 会话放掉了还记着在运行的（会话线程出了大错退出这类）：`busy` 文件跟着删，不留到下一次。
impl Drop for Busy {
    fn drop(&mut self) {
        if self.running()
            && let Some(path) = &self.path
            && std::fs::remove_file(path).is_err()
        {}
    }
}

impl Busy {
    /// `path` 是拿着锁开的会话的 `busy` 文件：上一次运行被杀掉、崩溃留下的先删掉（这时还没有事在运行）。
    pub(super) fn new(path: Option<PathBuf>) -> Arc<Busy> {
        if let Some(path) = &path
            && std::fs::remove_file(path).is_err()
        {}
        Arc::new(Busy {
            path,
            state: std::sync::Mutex::new((false, 0)),
            watcher: std::sync::Mutex::new(None),
        })
    }

    /// 还有事在运行：一轮在跑，或者有没报完的子代理。
    pub fn running(&self) -> bool {
        let (turn, agents) = *self.lock();
        turn || agents > 0
    }

    /// 一轮开始了（`true`）、结束了。
    pub(crate) fn turn(&self, on: bool) {
        self.change(|s| s.0 = on);
    }

    /// 没报完的子代理现在有几个（任务表交）。
    pub(crate) fn agents(&self, n: usize) {
        self.change(|s| s.1 = n);
    }

    /// 「还有事在运行」变了的时候调 `f`（在改它的那条线程上调，别在里面拿会话的锁）。
    pub fn watch(&self, f: Arc<dyn Fn() + Send + Sync>) {
        *self
            .watcher
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(f);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, (bool, usize)> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 改了以后「还有事在运行」变了的：建、删 `busy` 文件（在锁里，先后不乱），再告诉订了的。建不成、删不掉的不管：只是列表上
    /// 少写一句。
    fn change(&self, f: impl FnOnce(&mut (bool, usize))) {
        let changed = {
            let mut state = self.lock();
            let was = state.0 || state.1 > 0;
            f(&mut state);
            let now = state.0 || state.1 > 0;
            if was != now
                && let Some(path) = &self.path
            {
                let done = match now {
                    true => crate::private::create(path).map(drop),
                    false => std::fs::remove_file(path),
                };
                if done.is_err() {}
            }
            was != now
        };
        let watcher = self
            .watcher
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if changed && let Some(f) = watcher {
            f();
        }
    }
}
