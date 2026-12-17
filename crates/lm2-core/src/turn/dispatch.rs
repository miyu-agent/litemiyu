//! 回答里的一次工具调用交给谁跑（从 `turn.rs` 挪出来：那一份到了 500 行）。
//!
//! 派以前先照这一次请求交给模型的工具（[`Conn::offered`]）查一遍：不在里面的一件都不跑，照「没有这件工具」答（同旧内核
//! `kernel/session/tools.rs` 的 `start_tools`：工具面上没有这个名字的当场记一条出错的结果，比参数读不读得懂都早）。
//! 预设、应急模式、普通子代理筛掉的，MCP 服务被关掉的、它这时不给的，模型编出来的名字，都走这一条。

use std::cell::RefCell;
use std::path::Path;

use super::{Cancel, Conn, Event, compact, inner};
use crate::openai::Call;
use crate::store::Session;
use crate::tools::{self, Done};

/// CT-3b 删掉的四件工具：名字、交给模型的那一句（换成什么用）、给人看的那一句的编号。旧会话里模型又调了它们（历史里还有它们的调用，
/// 模型照着学），不跑，回一句新用法；opencode 档案点名的占位 `read`（opencode Zen 的免费档要求工具面里有它，
/// `resources/models/profiles.toml`）也是这一条。
const MOVED: [(&str, &str, &str); 4] = [
    (
        "read",
        include_str!("../../../../resources/core/tool-results/read-moved.txt"),
        "core/tool-results/read-moved",
    ),
    (
        "write",
        include_str!("../../../../resources/core/tool-results/write-moved.txt"),
        "core/tool-results/write-moved",
    ),
    (
        "edit",
        include_str!("../../../../resources/core/tool-results/edit-moved.txt"),
        "core/tool-results/edit-moved",
    ),
    (
        "ask_user",
        include_str!("../../../../resources/core/tool-results/ask-user-moved.txt"),
        "core/tool-results/ask-user-moved",
    ),
];

/// 删掉的工具 `name` 交给模型的那一句改用什么（[`MOVED`]）；别的名字是 `None`。经命令调的也回这一句（[`super::inner::moved`]）。
pub(super) fn moved_text(name: &str) -> Option<&'static str> {
    MOVED
        .iter()
        .find(|(gone, ..)| *gone == name)
        .map(|&(_, output, _)| output)
}

/// 模型调了删掉的工具：回一句改用什么（[`MOVED`]）；别的名字是 `None`。
fn moved(name: &str) -> Option<Done> {
    let &(_, output, key) = MOVED.iter().find(|(gone, ..)| *gone == name)?;
    Some(Done {
        ok: false,
        output: output.to_owned(),
        said: Some(tools::Said {
            key,
            fields: Vec::new(),
            one: false,
        }),
        ..Done::default()
    })
}

/// 直接调用了 `tool` 下面的命令 `name`（CT-15）：交给模型的那一句（`core/tool-results/is-command.txt`，带着行尾的换行）；给人看的
/// 同「没有这件工具」。
fn is_command(name: &str) -> Done {
    Done {
        ok: false,
        output: include_str!("../../../../resources/core/tool-results/is-command.txt")
            .replace("{name}", name),
        said: Some(tools::Said {
            key: "core/tool-results/unknown",
            fields: Vec::new(),
            one: false,
        }),
        ..Done::default()
    }
}

/// 跑一次调用，交回它的结果。`on` 交给前台 `shell` 跑着时办经通道来的内层调用（[`inner::serve`]）。
pub(super) fn one(
    s: &mut Session,
    conn: &Conn,
    cwd: &Path,
    call: &Call,
    cancel: &Cancel,
    on: &mut dyn FnMut(Event<'_>),
) -> Done {
    if cancel.is_cancelled() {
        // 同旧内核：带着行尾的换行（`resources/` 里的原样）。
        return tools::guard::cancelled_before();
    }
    // 删掉的四件（CT-3b）：不管交没交给模型（只有 opencode 的占位 `read` 在请求里），都回一句改用什么，排在「没有这件工具」前面。
    if let Some(done) = moved(&call.name) {
        return done;
    }
    if !conn.offered(&call.name) {
        // 这个名字是会话的一件命令（CT-15）：说它是 `tool` 下面的命令、怎么看它的说明。没有 `shell` 的会话跑不了命令，照旧。
        if conn.offered("shell") && inner::is_command(conn, cwd, &call.name) {
            return is_command(&call.name);
        }
        return crate::mcp::unknown_tool(&call.name);
    }
    let done = body(s, conn, cwd, call, &|| cancel.is_cancelled(), Some(on));
    // `view` 交回这个模型收不了的种类（CT-9h）：回一句客观的话，不交那份内容。现在 `view` 交得回的只有图，收不了图的会话不给
    // `view`（[`Conn`] 的 `images`），这一条守着以后 `view` 交得回更多种类时同样成立。
    match call.name == crate::prompt::VIEW && !conn.images {
        true => tools::view::untaken(done),
        false => done,
    }
}

/// 派的主体（原生调用和经通道来的内层调用共用，CT-1）：MCP、`history`、`session_usage`，其余交给 [`tools::run_as`]。`stop` 交回
/// 真时停下；给了 `on` 的，前台 `shell` 跑着时经通道来的调用当场办（[`inner::serve`]，内层调用不给：不嵌套）。
pub(super) fn body(
    s: &mut Session,
    conn: &Conn,
    cwd: &Path,
    call: &Call,
    stop: &(dyn Fn() -> bool + Sync),
    on: Option<&mut dyn FnMut(Event<'_>)>,
) -> Done {
    if let Some(done) = conn.run_mcp(&call.name, &call.arguments, stop) {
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
        let cost = tools::usage::cost(&crate::price::bill::session(s, conn));
        return ends_with_newline(tools::usage::run(s, context, cost));
    }
    let jobs = s.jobs().cloned();
    let agents = s.agents().cloned();
    let desk = s.desk().cloned();
    let wakeups = s.wakeups().cloned();
    // 命令拿得到这一轮的模型、思考强度、会话日志的目录（只在内存里的会话没有，同旧程序）。
    let log = (!s.in_memory()).then(|| s.dir());
    let told = tools::shell::told(&conn.model, conn.effort(), log);
    // 通道（CT-1）：命令拿得到程序的位置、套接字、带着这次调用编号的令牌。
    let vars = s.door().map(|d| d.vars(&call.id)).unwrap_or_default();
    // 前台 `shell` 跑着时办经通道来的调用：会话、事件的回调借给轮询的那一圈，一次办完排着的。
    let lent = on.map(|on| RefCell::new((&mut *s, on)));
    let serve = || {
        if let Some(lent) = lent.as_ref() {
            let mut lent = lent.borrow_mut();
            let (s, on) = &mut *lent;
            inner::serve(s, conn, cwd, stop, *on);
        }
    };
    let port = jobs.as_ref().map(|jobs| tools::Port {
        jobs,
        call: &call.id,
        agents: agents.as_ref(),
        desk: desk.as_ref(),
        wakeups: wakeups.as_ref(),
        told: &told,
        effort: conn.effort(),
        inner: tools::shell::Inner {
            vars: &vars,
            serve: lent.is_some().then_some(&serve as tools::shell::Serve<'_>),
        },
    });
    // 预设关了记忆的（2026-11-30）：`apply_patch` 写进项目记忆以后不记项目根（PM-1）；读写照旧（OP-1）。
    tools::run_as(
        &call.name,
        &call.arguments,
        cwd,
        stop,
        port.as_ref(),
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
