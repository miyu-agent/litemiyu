//! 会话改名（2026-12-04 帮手四十二，约定「核心经 ACP 补的几样（续）」第五节）：`_litemiyu/session/rename` 自己起名、去掉标题
//! （同终端 `/rename 名字`、`/rename -`）。改完写 `meta.json`（`session/list` 跟着变），另发规范里的 `session_info_update`。
//! `initialize` 声明 `_meta.litemiyu.rename = 1`。原来 `ai: true` 让 AI 照最近的对话重起一个（同终端只打 `/rename`）；主线 MV-3
//! （2026-12-08）把起标题整个删了（终端只打 `/rename` 印用法），这里跟着：`ai: true` 回 `-32602`、`data.reason` 是 `unsupported`，
//! 话照终端的那一句用法。
//!
//! 只有 Android 的程序编它（`mod.rs` 里 `cfg(target_os = "android")`）。标题怎么认、几句话在 [`lm2_ui::remote::rename`]（本机的
//! 单元测试守着）；这里是薄壳，由模拟器上的走查守着。会话的 `_litemiyu/session/…` 方法都从 [`Server::session_ext`] 分出去。

use lm2_ui::json::Value;
use lm2_ui::remote::rename::{self, Refused};
use lm2_ui::remote::undo::said;

use super::rpc::{self, obj, put};
use super::session::{Job, Owner, jobs, state};
use super::{Server, undo};

/// 方法名。
pub const METHOD: &str = "_litemiyu/session/rename";

/// 会话的扩展方法都以它开头。
pub const PREFIX: &str = "_litemiyu/session/";

/// 约定的版本：`agentCapabilities._meta.litemiyu.rename`。
const VERSION: u64 = 1;

/// 握手的能力里加上 `_meta.litemiyu.rename`（已经有 `_meta.litemiyu` 的接在里面）。
pub fn declared(capabilities: &mut Value) {
    if capabilities["_meta"]["litemiyu"].is_null() {
        put(capabilities, "_meta", obj([("litemiyu", obj([]))]));
    }
    put(
        &mut capabilities["_meta"]["litemiyu"],
        "rename",
        VERSION.into(),
    );
}

impl Server {
    /// `_litemiyu/session/…`：撤回、改名；认不得的回「没有这个方法」。
    pub(super) fn session_ext(&mut self, method: &str, id: &Value, params: &Value) {
        match method {
            undo::METHOD => self.undo(id, params),
            undo::RESTORE => self.restore(id, params),
            METHOD => self.rename(id, params),
            super::session::looping::STOP => self.loop_stop(id, params),
            super::session::looping::START => self.loop_start(id, params),
            jobs::LIST
            | jobs::OUTPUT
            | jobs::STOP
            | jobs::STOP_ALL
            | super::children::agents::VIEW
            | super::children::agents::UNVIEW
            | super::children::agents::SAY
            | super::children::agents::INTERRUPT => self.jobs_ext(method, id, params),
            _ => self
                .rpc()
                .error(id, rpc::NO_METHOD, "Method not found", None),
        }
    }

    /// `_litemiyu/session/rename`：认会话、认参数（标题照终端的规矩当场认），一轮在跑的回「还在忙」；歇下了的先叫起来，交给会话
    /// 线程，由它回。`ai: true`（让 AI 起名）主线已经没有了：回 `unsupported`，话照终端只打 `/rename` 印的用法。
    fn rename(&mut self, id: &Value, params: &Value) {
        let Some(at) = self.find(params) else {
            return self.not_found(id, params);
        };
        let language = self.ctx.words.code();
        let bad = |field: &str| {
            let message = said(language, "bad_value", field);
            let data = obj([("field", field.into()), ("reason", "bad_value".into())]);
            (message, data)
        };
        let ai = match &params["ai"] {
            Value::Null => false,
            Value::Bool(on) => *on,
            _ => {
                let (message, data) = bad("ai");
                return (self.rpc()).error(id, rpc::INVALID_PARAMS, &message, Some(data));
            }
        };
        if ai {
            let message = match self.ctx.usage.as_deref() {
                Some(words) => rename::usage(words),
                None => said(language, "bad_value", "ai"),
            };
            let data = obj([("field", "ai".into()), ("reason", "unsupported".into())]);
            return (self.rpc()).error(id, rpc::INVALID_PARAMS, &message, Some(data));
        }
        let given = match &params.get("title") {
            Some(Value::Null) => None,
            Some(Value::String(text)) => Some(text.as_str()),
            _ => {
                let (message, data) = bad("title");
                return (self.rpc()).error(id, rpc::INVALID_PARAMS, &message, Some(data));
            }
        };
        let title = match self.ctx.usage.as_deref() {
            Some(words) => rename::title(words, given),
            None => Ok(given
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_string)),
        };
        let title = match title {
            Ok(title) => title,
            Err(Refused { reason, message }) => {
                let data = obj([("field", "title".into()), ("reason", reason.into())]);
                return (self.rpc()).error(id, rpc::INVALID_PARAMS, &message, Some(data));
            }
        };
        if state(&self.sessions[at].state).busy {
            return self.busy(id);
        }
        let Some(jobs) = self.wake(at, id, params) else {
            return;
        };
        if jobs.send(Job::Rename(id.clone(), title)).is_err() {
            self.not_found(id, params);
        }
    }

    /// 回「还在忙」（`data.reason` 是 `busy`，同撤回）。
    fn busy(&self, id: &Value) {
        let message = self.words().get("acp.busy");
        let data = obj([("reason", "busy".into())]);
        (self.rpc()).error(id, rpc::INVALID_REQUEST, message, Some(data));
    }
}

impl Owner {
    /// 在会话线程上改名（`None` 是去掉）：写 `meta.json`，回改完的标题，报 `session_info_update`。写不进的回 `-32603`，标题留在
    /// 手上、收尾时再写（同终端）。
    pub(super) fn rename(&mut self, request: &Value, title: Option<String>) {
        self.session.meta.title = title.clone().unwrap_or_default();
        if let Err(error) = self.session.save_meta() {
            let message = rename::unsaved(self.ctx.words.code(), &error.to_string());
            let data = obj([("reason", "internal".into())]);
            return (self.ctx.rpc).error(request, rpc::INTERNAL, &message, Some(data));
        }
        self.ctx
            .rpc
            .result(request, obj([("title", title.clone().into())]));
        let update = obj([
            ("sessionUpdate", "session_info_update".into()),
            ("title", title.into()),
        ]);
        self.ctx.rpc.update(&self.id, update);
    }
}
