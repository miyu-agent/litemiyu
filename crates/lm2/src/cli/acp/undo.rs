//! 撤回（手机应用的约定「撤回」，2026-12-03 帮手三十六）：`_litemiyu/session/undo` 撤掉点名的那一轮和它后面还没撤的（「重新
//! 生成」「编辑」用），回撤掉的轮号、开头那一轮你说的话（内容块同重放）、一起撤掉了什么，再照重新载入的算法报一次用量。
//! `session/prompt` 的回答、重放的 `user_message_chunk` 带上轮号（`_meta.litemiyu.turn`），应用照它点名。`initialize` 声明
//! `_meta.litemiyu.undo = 1`。`_litemiyu/session/restore` 恢复最近一次撤回（同终端 `/restore`，`_meta.litemiyu.restore = 1`，
//! 2026-12-04 帮手四十四）。
//!
//! 只有 Android 的程序编它（`mod.rs` 里 `cfg(target_os = "android")`）。认哪几轮、怎么记、停哪些任务在
//! [`lm2_ui::remote::undo`]（照终端 `/undo` 的那一份，本机的单元测试守着）；这里是薄壳，由模拟器上的走查守着。

use lm2_ui::json::Value;
use lm2_ui::remote::undo::{self, Refused};

use super::rpc::{self, obj, put};
use super::session::{Job, Owner, state};
use super::{Server, replay};
use crate::cli::why::Why;

/// 方法名。
pub const METHOD: &str = "_litemiyu/session/undo";

/// 恢复撤回的方法名。
pub const RESTORE: &str = "_litemiyu/session/restore";

/// 约定的版本：`agentCapabilities._meta.litemiyu.undo`（`restore` 同号）。
const VERSION: u64 = 1;

/// 握手的能力里加上 `_meta.litemiyu.undo`（已经有 `_meta.litemiyu` 的接在里面）。
pub fn declared(capabilities: &mut Value) {
    if capabilities["_meta"]["litemiyu"].is_null() {
        put(capabilities, "_meta", obj([("litemiyu", obj([]))]));
    }
    let lm = &mut capabilities["_meta"]["litemiyu"];
    put(lm, "undo", VERSION.into());
    put(lm, "restore", VERSION.into());
}

/// `_meta.litemiyu.turn`。
fn meta(turn: u64) -> Value {
    obj([("litemiyu", obj([("turn", turn.into())]))])
}

/// `session/prompt` 的回答带上这一句开的那一轮的轮号：成了的在 `result._meta`，出错的在 `data._meta`；这一句没写进日志的不带。
pub fn tag(mut answer: Answer, turn: Option<u64>) -> Answer {
    if let Some(turn) = turn {
        match &mut answer {
            Ok(result) => put(result, "_meta", meta(turn)),
            Err((_, _, data)) => put(data.get_or_insert_with(|| obj([])), "_meta", meta(turn)),
        }
    }
    answer
}

/// `session/prompt` 的回答：成了的结果，出错的错误码、给人看的话、`data`。
type Answer = Result<Value, (i64, String, Option<Value>)>;

impl Server {
    /// `_litemiyu/session/undo`：认会话、认参数，一轮在跑的当场回「还在忙」；歇下了的先叫起来，交给会话线程，由它回。
    pub(super) fn undo(&mut self, id: &Value, params: &Value) {
        let Some(at) = self.find(params) else {
            return self.not_found(id, params);
        };
        let turn = match &params["turn"] {
            Value::Null => None,
            given => match given.as_u64() {
                Some(turn) => Some(turn),
                None => {
                    let message = undo::said(self.ctx.words.code(), "bad_value", "turn");
                    let data = obj([("field", "turn".into()), ("reason", "bad_value".into())]);
                    return self
                        .rpc()
                        .error(id, rpc::INVALID_PARAMS, &message, Some(data));
                }
            },
        };
        if state(&self.sessions[at].state).busy {
            let message = self.words().get("acp.busy");
            let data = obj([("reason", "busy".into())]);
            return self
                .rpc()
                .error(id, rpc::INVALID_REQUEST, message, Some(data));
        }
        if let Some(jobs) = self.wake(at, id, params)
            && jobs.send(Job::Undo(id.clone(), turn)).is_err()
        {
            self.not_found(id, params);
        }
    }

    /// `_litemiyu/session/restore`：认会话，一轮在跑的当场回「还在忙」；歇下了的先叫起来，交给会话线程，由它回。
    pub(super) fn restore(&mut self, id: &Value, params: &Value) {
        let Some(at) = self.find(params) else {
            return self.not_found(id, params);
        };
        if state(&self.sessions[at].state).busy {
            let message = self.words().get("acp.busy");
            let data = obj([("reason", "busy".into())]);
            return self
                .rpc()
                .error(id, rpc::INVALID_REQUEST, message, Some(data));
        }
        if let Some(jobs) = self.wake(at, id, params)
            && jobs.send(Job::Restore(id.clone())).is_err()
        {
            self.not_found(id, params);
        }
    }
}

impl Owner {
    /// 在会话线程上撤：认要撤的几轮，取开头那一轮你说的话，记进日志，回答；再照重新载入的算法重记这个会话的账、报一次用量。
    pub(super) fn undo(&mut self, request: &Value, turn: Option<u64>) {
        let language = self.ctx.words.code();
        let turns = match undo::plan(self.session.log(), turn) {
            Ok(turns) => turns,
            Err(refused) => {
                // 「已经撤回了」和「撤不到」分开说（2026-12-04 帮手七十）：代号照旧，`data.undone` 告诉应用是哪一种。
                let undone = turn.is_some_and(|t| undo::was_undone(self.session.log(), t));
                let (code, data, said) = match refused {
                    Refused::Nothing => (
                        rpc::INVALID_REQUEST,
                        obj([("reason", refused.reason().into())]),
                        refused.reason(),
                    ),
                    Refused::UnknownTurn => (
                        rpc::INVALID_PARAMS,
                        obj([
                            ("field", "turn".into()),
                            ("reason", refused.reason().into()),
                            ("undone", undone.into()),
                        ]),
                        if undone {
                            "undone_turn"
                        } else {
                            "unreachable_turn"
                        },
                    ),
                };
                let message = undo::said(language, said, "turn");
                return self.ctx.rpc.error(request, code, &message, Some(data));
            }
        };
        let prompt = self.prompt_of(&turns[0]);
        let undone = match undo::revert(&self.session, &turns) {
            Ok(undone) => undone,
            Err(e) => {
                let message = format!("session log not written: {e}");
                let data = obj([("reason", "internal".into())]);
                return (self.ctx.rpc).error(request, rpc::INTERNAL, &message, Some(data));
            }
        };
        let undid = obj([
            ("compactions", undone.compactions.into()),
            ("clears", undone.clears.into()),
            ("jobs", undone.jobs.into()),
        ]);
        let turns: Vec<Value> = undone.turns.into_iter().map(Value::from).collect();
        let result = obj([
            ("turns", turns.into()),
            ("prompt", prompt.into()),
            ("undid", undid),
        ]);
        self.ctx.rpc.result(request, result);
        // 照日志从头重记这个会话的账（同重新载入）：撤掉的几轮不再算进轮的明细、上下文，花掉的钱和 token 照样算（撤回不退钱，
        // 同终端底栏和核心的账），变了的报一条 `usage_update`。
        self.recount();
    }

    /// 照日志从头重记这个会话的用量明细的账（同重新载入），花费照核心那一份账算（SU-3，`usage()`），报一条 `usage_update`。
    fn recount(&mut self) {
        self.replay_metered(true, false);
        self.usage();
        // 撤回、恢复以后：循环到点搁着的照撤回还能不能恢复办（`session/looping.rs`）。
        self.loop_settled();
    }

    /// 在会话线程上恢复最近一次撤回：回恢复的轮号、还能不能再恢复，再重记账、报一次用量。没有能恢复的照终端的话拒。
    pub(super) fn restore(&mut self, request: &Value) {
        match undo::restore(&self.session) {
            Ok(Some((turn, more))) => {
                let result = obj([("turn", turn.into()), ("more", more.into())]);
                self.ctx.rpc.result(request, result);
                self.recount();
            }
            Ok(None) => {
                let message = Why::refusal(self.ctx.words.code(), "nothing_to_unrevert");
                let data = obj([("reason", "nothing_to_unrevert".into())]);
                self.ctx
                    .rpc
                    .error(request, rpc::INVALID_REQUEST, &message, Some(data));
            }
            Err(e) => {
                let message = format!("session log not written: {e}");
                let data = obj([("reason", "internal".into())]);
                (self.ctx.rpc).error(request, rpc::INTERNAL, &message, Some(data));
            }
        }
    }

    /// 开 `turn` 这一轮你说的话，照重放的样子写成内容块：字一块，图一张一块（存成了文件的是 `resource_link`）。
    fn prompt_of(&self, turn: &undo::Turn) -> Vec<Value> {
        let blobs = self.paths.data.join("blobs");
        let mut blocks = Vec::new();
        for rec in undo::opening(self.session.log(), turn) {
            let said = match &rec.shell {
                Some(shell) => shell.command.as_str(),
                None => rec.text.as_str(),
            };
            if !said.is_empty() {
                blocks.push(obj([("type", "text".into()), ("text", said.into())]));
            }
            blocks.extend(rec.images.iter().filter_map(|i| replay::shown(&blobs, i)));
        }
        blocks
    }
}
