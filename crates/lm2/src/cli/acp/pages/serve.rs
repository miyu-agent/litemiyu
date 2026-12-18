//! 分段重放（PG-1）接到会话上的那几处：主线程回取一段、列你说的话（[`Server::pages`]），会话线程带 `replay` 载入时重放最近
//! 一段（[`Owner::latest`]）、还没有小表时建好再回（[`Owner::pages`]）。

use std::path::Path;
use std::sync::Arc;

use lm2_ui::json::Value;

use super::super::Server;
use super::super::rpc::{self, obj};
use super::super::session::{Ctx, How, Job, Owner};
use super::{Pages, Refused, Want};

impl Server {
    /// `_litemiyu/session/history`、`_litemiyu/session/spoken`（PG-1）：建了每轮起点小表的当场在主线程上回（正在流式的一轮不用
    /// 等）；还没建的（歇下了的先叫起来）交给会话线程建好再回。
    pub(in crate::cli::acp) fn pages(&mut self, id: &Value, params: &Value, spoken: bool) {
        let Some(at) = self.find(params) else {
            return self.not_found(id, params);
        };
        let handle = &self.sessions[at];
        if let Some(table) = self.rpc().pages(&handle.id) {
            let cwd = handle.cwd.clone();
            return answer_pages(&self.ctx, &cwd, id, params, &table, spoken);
        }
        if let Some(jobs) = self.wake(at, id, params)
            && jobs
                .send(Job::Pages(id.clone(), params.clone(), spoken))
                .is_err()
        {
            self.not_found(id, params);
        }
    }

    /// `session/load` 的 `_meta.litemiyu.replay`（别的请求、没写的是 `None`）：写得不对的回 `-32602`，交回 `Err`。
    pub(in crate::cli::acp) fn wanted(
        &self,
        id: &Value,
        params: &Value,
        how: How,
    ) -> Result<Option<Want>, ()> {
        match how {
            How::Load => super::wanted(params).map_err(|refused| refuse(&self.ctx, id, &refused)),
            _ => Ok(None),
        }
    }
}

impl Owner {
    /// 开会话时的重放：带 `replay` 载入的只重放最近一段（交回回答里 `_meta.litemiyu.history` 那一格），别的载入的整份重放，
    /// 新建的、接上的（`session/resume`）不重放（Android 上照日志起用量明细的账，不报）。
    pub(in crate::cli::acp) fn first_replay(
        &mut self,
        how: How,
        want: Option<Want>,
    ) -> Option<Value> {
        #[cfg(target_os = "android")]
        let want = want.filter(|_| how == How::Load);
        #[cfg(not(target_os = "android"))]
        if how != How::Load {
            return None;
        }
        if let Some(want) = want {
            // Android 上照 Android 的读法重放、记用量明细的账（`resumed.rs`）。
            #[cfg(target_os = "android")]
            return Some(self.latest_metered(want, true));
            #[cfg(not(target_os = "android"))]
            return Some(self.latest(want));
        }
        // Android 上另记用量明细的账、每一轮结束的地方报明细（`usage.rs`）。
        #[cfg(target_os = "android")]
        self.replay_metered(true, how == How::Load);
        #[cfg(not(target_os = "android"))]
        self.replay();
        None
    }

    /// 已经开在这条连接上的又载入一次（`replayed`）：带 `replay` 的只重放最近一段；不带的整份重放，从此现场更新不再带轮号、
    /// 小表放掉（要取一段时再建）。接上的什么都不重放。
    pub(in crate::cli::acp) fn replay_again(
        &mut self,
        replayed: bool,
        want: Option<Want>,
    ) -> Option<Value> {
        if !replayed {
            return None;
        }
        if let Some(want) = want {
            #[cfg(target_os = "android")]
            return Some(self.latest_metered(want, false));
            #[cfg(not(target_os = "android"))]
            return Some(self.latest(want));
        }
        self.paged = false;
        self.ctx.rpc.set_pages(&self.id, None);
        #[cfg(target_os = "android")]
        self.replay_metered(false, true);
        #[cfg(not(target_os = "android"))]
        self.replay();
        None
    }

    /// 歇下以后照日志重开好了：照开会话时那样把 MCP 服务备上；带 `replay` 载入过的，歇下时放掉的小表照日志重建。
    pub(in crate::cli::acp) fn rewoken(&mut self) {
        self.conn.refresh_mcp();
        if self.paged {
            let pages = Pages::build(self.session.log(), true);
            self.ctx.rpc.set_pages(&self.id, Some(pages));
            #[cfg(target_os = "android")]
            self.keep_kit();
        }
    }

    /// 带 `replay` 载入（PG-1）：每轮起点小表没建的照日志建，以后现场更新带轮号，重放最近一段；交回回答里
    /// `_meta.litemiyu.history` 那一格。Android 上是 `resumed.rs` 的 `latest_metered`。
    #[cfg(not(target_os = "android"))]
    pub(in crate::cli::acp) fn latest(&mut self, want: Want) -> Value {
        let ctx = Arc::clone(&self.ctx);
        let pages = match ctx.rpc.pages(&self.id) {
            Some(pages) => pages,
            None => {
                let pages = Pages::build(self.session.log(), true);
                ctx.rpc.set_pages(&self.id, Some(Arc::clone(&pages)));
                pages
            }
        };
        pages.set_live(true);
        self.paged = true;
        let id = self.id.as_str();
        pages.latest(want, (&self.cwd, &ctx.human), &mut |update| {
            ctx.rpc.update(id, update);
        })
    }

    /// 取一段、列你说的话，主线程那一头还没有每轮起点小表的（PG-1）：照日志建好、记上，再回。
    pub(in crate::cli::acp) fn pages(&mut self, request: &Value, params: &Value, spoken: bool) {
        let ctx = Arc::clone(&self.ctx);
        let pages = match ctx.rpc.pages(&self.id) {
            Some(pages) => pages,
            None => {
                let pages = Pages::build(self.session.log(), self.paged);
                ctx.rpc.set_pages(&self.id, Some(Arc::clone(&pages)));
                pages
            }
        };
        #[cfg(target_os = "android")]
        self.keep_kit();
        answer_pages(&ctx, &self.cwd, request, params, &pages, spoken);
    }
}

/// 回取一段、列你说的话（PG-1）：照小表 `table` 办（工作目录 `cwd` 照报文件的绝对路径用）。
fn answer_pages(
    ctx: &Arc<Ctx>,
    cwd: &Path,
    id: &Value,
    params: &Value,
    table: &Pages,
    spoken: bool,
) {
    if spoken {
        ctx.rpc.result(id, table.spoken());
        // Android 上回答发出去以后把这一下做 JSON 空出来的还给系统（AD-96，`lm2-macmem` 的 `purge`）。
        #[cfg(target_os = "android")]
        lm2_macmem::purge();
        return;
    }
    // Android 上照 Android 的读法报（`resumed.rs`）。
    #[cfg(target_os = "android")]
    let answer = {
        let kit = ctx
            .rpc
            .kit(params["sessionId"].as_str().unwrap_or_default());
        table.history_resumed((ctx, kit), cwd, params)
    };
    #[cfg(not(target_os = "android"))]
    let answer = table.history(params, (cwd, &ctx.human));
    match answer {
        Ok(result) => ctx.rpc.result(id, result),
        Err(refused) => refuse(ctx, id, &refused),
    }
    #[cfg(target_os = "android")]
    lm2_macmem::purge();
}

/// 分段的参数不对、游标失效：`-32602`，`data.reason` 是 `bad_value`（带 `field`）、`stale_cursor`。
fn refuse(ctx: &Ctx, id: &Value, refused: &Refused) {
    let (message, data) = match refused {
        Refused::Stale => (
            ctx.words.get("acp.stale_cursor"),
            obj([("reason", "stale_cursor".into())]),
        ),
        Refused::Bad(field) => (
            ctx.words.get("acp.bad_paging"),
            obj([("field", (*field).into()), ("reason", "bad_value".into())]),
        ),
    };
    ctx.rpc.error(id, rpc::INVALID_PARAMS, message, Some(data));
}

/// 回答里的 `_meta.litemiyu.history`（PG-1）。
pub(in crate::cli::acp) fn paged(history: Value) -> Value {
    obj([("litemiyu", obj([("history", history)]))])
}
