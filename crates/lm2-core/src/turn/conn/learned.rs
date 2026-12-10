//! 报错学到的窗口（从 `conn.rs` 挪出来：那一份到了 500 行）。

use super::Conn;
use crate::models;

impl Conn {
    /// 这时的窗口：这一次运行里学到的（配置里没写窗口的才算）、开会话时的。
    pub(in crate::turn) fn window_now(&self) -> Option<u64> {
        self.learned
            .get()
            .0
            .filter(|_| self.spec.window.is_none())
            .or(self.window)
    }

    /// 一轮开始：上一轮学到的窗口换上（[`Conn::learn`]）。
    pub(in crate::turn) fn settle_learned(&self) {
        if let (_, Some(later)) = self.learned.get() {
            self.learned.set((Some(later), None));
        }
    }

    /// 报上下文太长、报了上限 `limit` 的（同旧程序 `route/exchange.rs` 的 `Learn::limit`）：比这时的窗口小（或者不知道窗口）就记进
    /// `learned.json`，这一次运行里接着照它算。
    ///
    /// 比这一次请求的固定部分（系统提示加工具说明，`Ends::fixed`）还小的不记（清单乙 8，2026-11-28 帮手八十一）：这么小
    /// 的窗口连一句话都放不下，只会是报错报错了（中转站临时转给了小模型这类），记下来以后每一轮都在本地就报上下文太长。应急模式
    /// 里只记在内存里，不写 `learned.json`（清单己 1：应急模式什么都不写盘）。
    pub(in crate::turn) fn learn(&self, limit: u64) {
        let (_, later) = self.learned.get();
        if limit < self.floor() || self.window_now().or(later).is_some_and(|w| w <= limit) {
            return;
        }
        if !crate::rescue::on() {
            let state = &self.paths.state;
            // 写不进去的不管：丢了重新学（同旧程序）。
            let _ = models::learned::learn(
                state,
                &self.spec.provider,
                &self.spec.name,
                limit,
                self.floor(),
            );
        }
        self.learned.set((self.learned.get().0, Some(limit)));
    }

    /// 学到的窗口至少多大才算数：这一次请求的固定部分（[`Conn::learn`]）。
    fn floor(&self) -> u64 {
        self.ends().fixed
    }

    /// 开会话时读进来的、`learned.json` 里的窗口比固定部分还小的（这一步以前记下的错报）：当没有，照模型目录的（清单乙 8）。
    /// 配置里写了窗口的照配置，不看它。
    pub(in crate::turn) fn drop_bad_learned(&mut self) {
        let Some(learned) = self.spec.learned else {
            return;
        };
        if self.spec.window.is_some() || learned >= self.floor() {
            return;
        }
        let model = crate::setup::Model {
            learned: None,
            ..self.spec.clone()
        };
        self.window = models::facts(&self.paths.cache, &model).window;
    }
}
