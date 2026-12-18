//! 往子代理的对话里说话、打断它这一轮（2026-12-07 帮手一百二十，约定第十五节「只读」那一段放开的两样，能力号
//! `_meta.litemiyu.agents = 2`）：同终端切进子代理以后输入框里说的话、打断交给它（`lm2-ui` 的 `core/engine/viewing.rs` 的
//! `for_kid`）。规矩在 [`lm2_core::agents::runner::control`]（说的话当场落盘、在跑的下一次请求带上；打断只停这一轮、不停掉它）。
//! 都当场回，不等它这一轮；它的进展照第十五节「之后跟着它长」推（看着它的）、列表照第十一节报。只有 Android 的程序编它。

use std::sync::Arc;

use lm2_core::agents::runner::control;
use lm2_core::jobs::Jobs;
use lm2_ui::json::Value;
use lm2_ui::remote::undo::said;

use super::super::super::rpc::{self, obj};
use super::super::super::session::{Ctx, jobs};

/// 方法名：往子代理说一句（`{"sessionId", "job", "prompt": [内容块]}`）。
pub const SAY: &str = "_litemiyu/session/agents/say";
/// 方法名：打断子代理这一轮（`{"sessionId", "job"}`）。
pub const INTERRUPT: &str = "_litemiyu/session/agents/interrupt";

/// `agents/say`、`agents/interrupt`：`table` 是子代理 `job` 所在那一层的任务表（孙辈的是它上一级的，`jobs.rs` 找好了），`parent`
/// 是主会话的编号（列表的通知照它发），`agent` 是列表里记着它是子代理（以前的运行里派的也算）。
pub fn talk(
    ctx: &Ctx,
    method: &str,
    (id, params): (&Value, &Value),
    (parent, table, job, agent): (&str, &Arc<Jobs>, &str, bool),
) {
    if !agent {
        return jobs::ended(ctx, id, rpc::INVALID_PARAMS, ("job", "not_agent"));
    }
    // 以前的运行里派的、这一次运行里没有它的句柄：说不了话，也没有在跑的一轮。
    let session = table.agent_link(job).map(|link| link.session.clone());
    if method == INTERRUPT {
        let interrupted = session.as_deref().is_some_and(control::interrupt);
        return ctx
            .rpc
            .result(id, obj([("interrupted", interrupted.into())]));
    }
    // 子会话里附的图不另存（同终端：照只发字办）。
    let text = super::super::super::said::said(&params["prompt"]).map(|(text, _)| text);
    let Some(text) = text.filter(|t| !t.trim().is_empty()) else {
        return jobs::bad_value(ctx, id, "prompt");
    };
    let said_ok = session
        .as_deref()
        .is_some_and(|s| !table.agent_stopped(job) && control::say(s, &text));
    if !said_ok {
        let message = said(ctx.words.code(), "session_stopped", "job");
        let data = jobs::data(("job", "session_stopped"));
        return ctx
            .rpc
            .error(id, rpc::INVALID_REQUEST, &message, Some(data));
    }
    // 报完了又说话的照在跑算（同终端 TR-1 的 `resumed`；`control::say` 办了，说的那一轮完了回到报完了），列表跟着报。
    jobs::touched(parent, job);
    ctx.rpc.result(id, obj([]));
}
