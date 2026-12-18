//! 预设、MCP 的几个 `_litemiyu/…` 方法（2026-12-07 帮手一百一十四：列预设、`session/new` 指定预设；MCP 服务的列表和开关）：规则、
//! 参数、回答、错误码在 [`lm2_ui::acp_ext`]（`lm2-ui` 的单元测试守着），这里是薄壳，把回答写到标准输出上。都不联网，当场回。和设置
//! 扩展（`ext.rs`）不重名。同设置扩展只在 Android 上编（帮手一百一十四做成了电脑上也有，2026-12-07 帮手一百二十照管主线的会话定的
//! 收回：电脑上不要，不为它多 24 kB）。

use std::path::Path;

use lm2_core::presets::Chosen;
use lm2_core::setup::Paths;
use lm2_core::store;
use lm2_core::turn::Conn;
use lm2_ui::acp_ext::{self, Refusal};
use lm2_ui::json::Value;

use super::session::Ctx;
use super::{Opened, Server, Unopened};

impl Server {
    /// `session/new`（Android）：指定了预设的（[`wanted`]）照它开，同 `mod.rs` 的 `create`，只是不照默认预设（帮手一百二十一：
    /// 电脑上的 `create` 回到主线原文，这一份只在 Android 上编）；没指定的就是 `create`。
    pub(super) fn create_as(&self, cwd: &Path, wanted: Option<Chosen>) -> Result<Opened, Unopened> {
        let Some(chosen) = wanted else {
            return self.create(cwd);
        };
        let other = |e: String| Unopened::Other(self.why(&e));
        let paths = Paths::from_env().map_err(other)?;
        let model = self.default_model(&paths)?;
        let mut conn = Conn::new(&paths, &model).map_err(other)?;
        let mut session = store::create(&paths.data, &store::session_id(), cwd, &conn.label)
            .map_err(|e| other(format!("session not created on disk: {e}")))?;
        crate::cli::preset::pin_chosen(&mut conn, &mut session, chosen)
            .map_err(|e| other(format!("session not created on disk: {e}")))?;
        session.attach_jobs(Some(paths.config_file()));
        Ok((paths, model, conn, session))
    }
}

/// `method` 是不是这里办的。
pub fn handles(method: &str) -> bool {
    method
        .strip_prefix(acp_ext::PREFIX)
        .is_some_and(acp_ext::knows)
}

/// 办一个，当场回。
pub fn request(ctx: &Ctx, method: &str, id: &Value, params: &Value) {
    let name = &method[acp_ext::PREFIX.len()..];
    let answered = Paths::from_env()
        .map_err(|e| Refusal::internal(&e))
        .and_then(|paths| acp_ext::answer(&paths, ctx.words.code(), name, params));
    match answered {
        Ok(result) => ctx.rpc.result(id, result),
        Err(refused) => refuse(ctx, id, refused),
    }
}

/// `session/new`（`new` 为真；载入、接上的不看）要的预设（`_meta.litemiyu.preset`）：没给的是 `Some(None)`（照默认预设）；不收的回了
/// 请求 `id` 的错，交回 `None`。
pub fn wanted(ctx: &Ctx, id: &Value, params: &Value, new: bool) -> Option<Option<Chosen>> {
    if !new || params["_meta"]["litemiyu"]["preset"].is_null() {
        return Some(None);
    }
    let wanted = Paths::from_env()
        .map_err(|e| Refusal::internal(&e))
        .and_then(|paths| acp_ext::presets::wanted(&paths, ctx.words.code(), params));
    wanted.map_err(|refused| refuse(ctx, id, refused)).ok()
}

fn refuse(ctx: &Ctx, id: &Value, refused: Refusal) {
    ctx.rpc
        .error(id, refused.code, &refused.message, Some(refused.data));
}
