//! `session/delete`（规范 v1 的「Session Delete」，握手时报 `sessionCapabilities.delete`）：删掉磁盘上的会话，之后的
//! `session/list` 不再有它。照全屏界面删会话的规矩（`lm2-ui` 的 `engine/listing.rs` 的 `delete`，同旧程序 `remove_session`）：
//! 开在这条连接上的先关掉（在答的那一句回 `cancelled`、放开锁），再拿着锁删整个目录；别的窗口、别的进程开着的拒掉，不删。
//! 没有这个会话（编号不像编号、已经删过的）照规范算删成了（「SHOULD succeed silently」）。`session/close` 也在这里（从 `mod.rs`
//! 挪过来，2026-12-04 帮手四十腾行数）。

use lm2_core::setup::Paths;
use lm2_core::store::{self, OpenError};
use lm2_ui::json::Value;

use super::rpc::{self, obj};
use super::{Server, hello};

impl Server {
    /// `session/close`：停下这个会话在做的事（在答的那一句回 `cancelled`），放掉它占的东西（会话线程、锁）；磁盘上的会话还在，
    /// 之后可以再载入。关过的、没有的也回成功（规范：关闭是幂等的）。
    pub(super) fn close_session(&mut self, id: &Value, params: &Value) {
        if let Some(at) = self.find(params) {
            let handle = self.sessions.remove(at);
            handle.close(&self.ctx.rpc);
        }
        self.rpc().result(id, obj([]));
    }

    /// `session/delete`。
    pub(super) fn delete(&mut self, id: &Value, params: &Value) {
        let wanted = params["sessionId"].as_str().unwrap_or_default();
        if let Some(at) = self.find(params) {
            let handle = self.sessions.remove(at);
            handle.close(&self.ctx.rpc);
        }
        if !hello::looks_like_id(wanted) {
            return self.rpc().result(id, obj([]));
        }
        let removed = Paths::from_env()
            .map_err(|e| self.why(&e))
            .and_then(|paths| match store::remove(&paths.data, wanted) {
                Ok(()) | Err(OpenError::Missing) => Ok(()),
                Err(OpenError::Taken | OpenError::ParentTaken(_)) => {
                    Err(self.words().get("acp.taken").to_owned())
                }
                Err(OpenError::Io(e)) => Err(self.why(&e.to_string())),
                Err(OpenError::Broken { .. }) => Err(self.why("session log broken")),
            });
        match removed {
            Ok(()) => self.rpc().result(id, obj([])),
            Err(message) => self.rpc().error(id, rpc::INTERNAL, &message, None),
        }
    }
}
