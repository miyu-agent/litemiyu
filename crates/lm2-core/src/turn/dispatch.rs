//! 回答里的一次工具调用交给谁跑（从 `turn.rs` 挪出来：那一份到了 500 行）。
//!
//! 派以前先照这一次请求交给模型的工具（[`Conn::offered`]）查一遍：不在里面的一件都不跑，照「没有这件工具」答（同旧内核
//! `kernel/session/tools.rs` 的 `start_tools`：工具面上没有这个名字的当场记一条出错的结果，比参数读不读得懂都早）。
//! 预设、应急模式、普通子代理筛掉的，MCP 服务被关掉的、它这时不给的，模型编出来的名字，都走这一条。

use std::path::Path;

use super::{Cancel, Conn, Gate, compact, gate};
use crate::openai::Call;
use crate::store::Session;
use crate::tools::{self, Done};

/// 跑一次调用，交回它的结果。`seen` 是模型看过的文件（[`tools::seen`]，`write`、`edit`、前台 `shell` 要，调的一方照需要重建）。
pub(super) fn one<'g>(
    s: &mut Session,
    conn: &Conn,
    cwd: &Path,
    call: &Call,
    cancel: &Cancel,
    gate: Option<&mut (dyn Gate + 'g)>,
    seen: Option<&tools::Seen>,
) -> Done {
    if cancel.is_cancelled() {
        // 同旧内核：带着行尾的换行（`resources/` 里的原样）。
        return tools::guard::cancelled_before();
    }
    if !conn.offered(&call.name) {
        return crate::mcp::unknown_tool(&call.name);
    }
    if let Some(done) = gate::before(gate, s, (&call.id, &call.name, &call.arguments), cancel) {
        return done;
    }
    if let Some(done) = conn.run_mcp(&call.name, &call.arguments, &|| cancel.is_cancelled()) {
        return done;
    }
    if call.name == "history" {
        return ends_with_newline(tools::history::run(&call.arguments, s, &conn.data));
    }
    if call.name == tools::usage::NAME {
        let context = compact::used(s, conn)
            .ok()
            .map(|used| tools::usage::Context {
                used,
                window: conn.window,
                line: compact::line(conn),
            });
        return ends_with_newline(tools::usage::run(s, context));
    }
    let jobs = s.jobs().cloned();
    let agents = s.agents().cloned();
    let desk = s.desk().cloned();
    let wakeups = s.wakeups().cloned();
    // 命令拿得到这一轮的模型、思考强度、会话日志的目录（只在内存里的会话没有，同旧程序）。
    let log = (!s.in_memory()).then(|| s.dir());
    let told = tools::shell::told(&conn.model, conn.effort(), log);
    let port = jobs.as_ref().map(|jobs| tools::Port {
        jobs,
        call: &call.id,
        agents: agents.as_ref(),
        desk: desk.as_ref(),
        wakeups: wakeups.as_ref(),
        told: &told,
    });
    // 预设关了记忆的（2026-11-30）：记忆的文件夹不对文件工具放开。
    tools::run_as(
        &call.name,
        &call.arguments,
        cwd,
        &|| cancel.is_cancelled(),
        port.as_ref(),
        seen,
        conn.preset().remembers(),
    )
}

/// `history`、`session_usage` 的结果以换行结尾（同旧程序：每一句都带着行尾的换行）。
fn ends_with_newline(mut done: Done) -> Done {
    if !done.output.is_empty() && !done.output.ends_with('\n') {
        done.output.push('\n');
    }
    done
}
