//! 回合进行中补报给手机应用的几件事（2026-12-04 帮手四十，约定「核心经 ACP 补报的几样」）：模型开始写一个工具调用就报「准备……」
//! 的那一步；要重试时报第几次、等多久、为什么，模型又出字、放弃了也报（扩展通知 `_litemiyu/session/retry`）。终端在时间线上、运行
//! 状态行上画的这几样，ACP 原来不报（`wire.rs` 的 `_ => {}`）。
//!
//! 只有 Android 的程序编它（`mod.rs` 里 `cfg(target_os = "android")`）：电脑上的 ACP、别的编辑器收到的一个字节都不变。编号怎么起、
//! 怎么对上、字怎么写在 [`lm2_ui::remote::live`]（本机的单元测试守着）；这一层把它交回的发出去，由模拟器上的走查守着。

use std::cell::RefCell;

use lm2_core::turn::Event;
use lm2_ui::json::Value;
use lm2_ui::remote::live::Live;
use lm2_ui::remote::usage::Words;

use super::rpc::{Rpc, obj, put};
use super::wire::{call_id, kind};
use crate::cli::ask::steps::{Human, Step};

/// 约定的版本：`agentCapabilities._meta.litemiyu.preparing`、`retry`。
const PREPARING: u64 = 1;
const RETRY: u64 = 1;

/// 重试的进度的通知。
const RETRYING: &str = "_litemiyu/session/retry";
/// 核心给人看的一句提示的通知（`Event::Notice`，帮手七十二）。
const NOTICE: &str = "_litemiyu/session/notice";

/// 握手的能力里加上这几样的能力号（已经有 `_meta.litemiyu` 的接在里面）。
pub fn declared(capabilities: &mut Value) {
    if capabilities["_meta"]["litemiyu"].is_null() {
        put(capabilities, "_meta", obj([("litemiyu", obj([]))]));
    }
    put(
        &mut capabilities["_meta"]["litemiyu"],
        "preparing",
        PREPARING.into(),
    );
    put(
        &mut capabilities["_meta"]["litemiyu"],
        "retry",
        RETRY.into(),
    );
}

/// 一轮里共用的那一份（[`super::wire::Wire`]、[`super::wire::Asker`] 都看）。
pub type Shared = RefCell<Live>;

/// 回合交来的一件事里和「准备……」有关的：一次请求开始、要重试时收掉没成的；开始了一次调用报「准备……」，交回起的编号（报给
/// 编辑器了，调的一方记进 `told`）；说完了照第几次调用对上模型的编号。读不了终端的字（安装坏了）的不报。
pub fn event(
    prep: &Shared,
    (rpc, session): (&Rpc, &str),
    (human, words): (&Human, Option<&Words>),
    line: usize,
    e: &Event<'_>,
) -> Option<String> {
    let mut live = prep.borrow_mut();
    if matches!(e, Event::Reasoning(_) | Event::Text(_) | Event::Call { .. })
        && let Some(params) = live.retrying.spoke()
    {
        notify(rpc, session, params);
    }
    let prep = &mut live.prep;
    let sent = match e {
        Event::Request { .. } => prep.request(),
        Event::Retry {
            attempt,
            limit,
            failure,
            ..
        } => {
            let gone = prep.settle();
            if let Some(words) = words {
                let wait = lm2_core::turn::retry_wait_ms(failure, *attempt);
                let params = live
                    .retrying
                    .retry(words, (*attempt, *limit), failure, wait);
                notify(rpc, session, params);
            }
            gone
        }
        // 核心给人看的一句提示（MCP 服务的工具超过上限……）：同终端弹的提示框，不进会话历史（约定第二十三节）。
        Event::Notice(said) => {
            let code = human.code();
            if let Some(text) = lm2_ui::remote::live::notice(code, said) {
                let params = obj([
                    ("sessionId", session.into()),
                    ("key", said.key.into()),
                    ("text", text.into()),
                ]);
                rpc.notify(NOTICE, params);
            }
            Vec::new()
        }
        Event::Replied { reply, .. } => {
            let calls: Vec<String> = reply.calls.iter().map(|c| call_id(line, &c.id)).collect();
            prep.replied(&calls)
        }
        Event::Call { index, name } => {
            let words = words?;
            let shown = Step::new(human, "", name, "").title;
            let title = lm2_ui::remote::live::preparing(words, &shown);
            let (id, update) = prep.call(line, (*index, name), (title, kind(name)));
            rpc.update(session, update);
            return Some(id);
        }
        _ => Vec::new(),
    };
    for update in sent {
        rpc.update(session, update);
    }
    None
}

/// 一轮结束：准备了却没成正式一步的收掉；重试过、之后再没出字的报放弃了。
pub fn settle(prep: &Shared, rpc: &Rpc, session: &str) {
    let mut live = prep.borrow_mut();
    for update in live.prep.settle() {
        rpc.update(session, update);
    }
    if let Some(params) = live.retrying.end() {
        notify(rpc, session, params);
    }
}

/// 发 `_litemiyu/session/retry`（参数接上 `sessionId`）。
pub(super) fn notify(rpc: &Rpc, session: &str, mut params: Value) {
    put(&mut params, "sessionId", session.into());
    rpc.notify(RETRYING, params);
}
