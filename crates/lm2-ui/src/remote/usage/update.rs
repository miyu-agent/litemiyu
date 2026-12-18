//! 用量明细的账交出去的那一条 `usage_update`（2026-12-10 帮手一百三十八从 `lm2` 的 `cli/acp/usage.rs` 挪来：分段重放在本机的
//! 单元测试里也要照它报，那边只在 Android 上编）。

use super::Book;
use crate::json::{Map, Value};

impl Book {
    /// `usage_update` 的 `_meta`：`litemiyu.session` 每一条都带，`turn`（一轮的明细）有的带。
    pub fn meta(&self, turn: Option<Value>) -> Value {
        let mut litemiyu = Map::new();
        litemiyu.insert("session".into(), self.session());
        if let Some(turn) = turn {
            litemiyu.insert("turn".into(), turn);
        }
        let mut meta = Map::new();
        meta.insert("litemiyu".into(), Value::Object(litemiyu));
        Value::Object(meta)
    }

    /// 回合里、读旧日志时报的那一条 `usage_update`（上下文照账里记的这时装了多少；窗口不知道的 `size` 给 0）。
    pub fn update(&self, turn: Option<Value>) -> Value {
        let mut update = Map::new();
        update.insert("sessionUpdate".into(), "usage_update".into());
        update.insert("used".into(), self.context.into());
        update.insert("size".into(), self.limits.window.unwrap_or(0).into());
        update.insert("_meta".into(), self.meta(turn));
        Value::Object(update)
    }
}
