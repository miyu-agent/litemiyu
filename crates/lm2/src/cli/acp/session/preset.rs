//! 会话里换预设（`_litemiyu/session/preset`，2026-12-07 帮手一百一十四；能力号 `_meta.litemiyu.presets = 2`，只在 Android 上）：照终端
//! `/preset` 的回车、`s`（`lm2-ui` 的 `core/engine/session/switch.rs` 的 `switch_preset`）。交给会话线程，排在在跑的那一轮后面办
//! （同换模型；终端回答进行中按的也是等这一轮结束），从下一句话起生效。
//!
//! - `how` 是 `ask`（不写的同）：这个会话有可压缩的内容（同 `/compact` 的 [`compact::compactable`]）的先不换，回答里交回终端问的
//!   那一句和三个选项（「确认」「压缩并切换」「取消」）；应用照选的再发：确认是 `how: "now"`，压缩并切换是先发 `/compact`（照常的
//!   `session/prompt`），压成了再发 `how: "now"`，取消就不发。`now`：直接换。
//! - 换：`meta.preset` 改成它、写 `meta.json`，日志里另记一条（重开会话照它），忘掉照旧预设列的技能（[`lm2_core::prompt::forget_skills`]），连供应商要的照它重备
//!   （[`lm2_core::turn::Conn::switch_preset`]：工具、技能、注入的环境信息）。记不下的这一次运行里照样换了（同终端）。换了以后发
//!   一条通知（`_litemiyu/session/preset`），再报一次斜杠命令（换到没有 `schedule_wakeup` 的预设，`/loop` 就没了）。
//! - 选的就是现在用的那一个的不换；`default` 为真的照样记成默认预设（同终端回车）。
//! - `default` 为真：换成了（或者本来就是它）以后把它记成默认预设（`sessions.default`，以后新开的会话用它）。写不成的照样换了，
//!   回答里带 `defaultError`（同终端「写成了才说设了默认，写不成的照实说」）。

use lm2_core::presets::Chosen;
use lm2_core::turn::compact;
use lm2_ui::acp_ext::presets;
use lm2_ui::json::Value;

use super::super::rpc::{self, obj};
use super::{Job, Owner};
use crate::cli::acp::Server;

/// 方法名，也是换了以后那条通知的名字。
pub const METHOD: &str = "_litemiyu/session/preset";

impl Server {
    /// `_litemiyu/session/preset`：`{"sessionId", "preset", "how": "ask"|"now", "default": false}`。认会话、认参数（预设照这一刻的
    /// 配置查），歇下了的先叫起来，交给会话线程（排在在跑的那一轮后面），由它回。
    pub(in crate::cli::acp) fn preset_switch(&mut self, id: &Value, params: &Value) {
        let Some(at) = self.find(params) else {
            return self.not_found(id, params);
        };
        let language = self.ctx.words.code();
        let bad = |field: &str| {
            let message = lm2_ui::acp_ext::said_bad_value(language, field);
            let data = obj([("field", field.into()), ("reason", "bad_value".into())]);
            (message, data)
        };
        let ask = match params["how"].as_str() {
            None if params["how"].is_null() => true,
            Some("ask") => true,
            Some("now") => false,
            _ => {
                let (message, data) = bad("how");
                return (self.rpc()).error(id, rpc::INVALID_PARAMS, &message, Some(data));
            }
        };
        let default = match &params["default"] {
            Value::Null => false,
            Value::Bool(on) => *on,
            _ => {
                let (message, data) = bad("default");
                return (self.rpc()).error(id, rpc::INVALID_PARAMS, &message, Some(data));
            }
        };
        let chosen = lm2_core::setup::Paths::from_env()
            .map_err(|e| lm2_ui::acp_ext::Refusal::internal(&e))
            .and_then(|paths| presets::named(&paths, language, &params["preset"]));
        let to = match chosen {
            Ok(to) => to,
            Err(refused) => {
                let data = Some(refused.data);
                return (self.rpc()).error(id, refused.code, &refused.message, data);
            }
        };
        let Some(jobs) = self.wake(at, id, params) else {
            return;
        };
        if jobs
            .send(Job::Preset(id.clone(), Box::new(to), default, ask))
            .is_err()
        {
            self.not_found(id, params);
        }
    }
}

impl Owner {
    /// 在会话线程上换预设（见模块说明），回请求 `request`：`{"changed", "preset", "said", "default"}`，或者先问的
    /// `{"changed": false, "ask": {"text", "choices"}}`。
    pub(super) fn preset(&mut self, request: &Value, to: Chosen, default: bool, ask: bool) {
        let language = self.ctx.words.code();
        let words = match presets::switching(&self.paths, language, &to) {
            Ok(words) => words,
            Err(refused) => {
                let data = Some(refused.data);
                return (self.rpc()).error(request, refused.code, &refused.message, data);
            }
        };
        let same = *self.conn.preset() == to;
        if ask && !same && compact::compactable(&self.session, &self.conn) {
            let out = obj([("changed", false.into()), ("ask", words.ask)]);
            return self.rpc().result(request, out);
        }
        if !same {
            self.session.meta.preset = to.clone();
            // 记不下的：这一次运行里照样换了（同终端），原因印在标准错误上（编辑器收进它的日志）。
            let saved = self.session.save_meta();
            lm2_core::prompt::forget_skills(self.session.log());
            if let Err(e) = saved {
                eprintln!("litemiyu: preset switch not recorded: {e}");
            }
            self.conn.switch_preset(to.clone());
            let note = obj([
                ("sessionId", self.id.as_str().into()),
                ("preset", words.shown.clone()),
                ("said", words.said.as_str().into()),
            ]);
            self.rpc().notify(METHOD, note);
            self.commands_shown();
        }
        let mut out = obj([
            ("changed", (!same).into()),
            ("preset", words.shown),
            ("said", if same { Value::Null } else { words.said.into() }),
            ("default", default.into()),
        ]);
        if default && let Err(refused) = presets::set_default(&self.paths, language, to.name()) {
            rpc::put(&mut out, "defaultError", refused.message.into());
        }
        self.rpc().result(request, out);
    }
}
