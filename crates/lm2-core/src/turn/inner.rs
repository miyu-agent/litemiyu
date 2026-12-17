//! 办经通道来的调用（CT-1，[`crate::door`]）：模型在 shell 里执行 `"$LITEMIYU_BIN" tool <名> …`，命令把调用交回会话，这里在会话
//! 线程上照原生调用的那一套跑（[`super::dispatch::body`]），结果交回命令。
//!
//! 什么时候办：前台 `shell` 跑着时轮询的每一圈（`tools/shell.rs` 的 `execute`，办掉的时长不算进外层的时限）；回合里每次发请求
//! 以前；闲着时由各个前端被叫醒以后（全屏界面、ACP、`ask`、子代理）。等模型回答的时候办不了：排着，等这次请求结束。
//!
//! 允许的命令（[`allows`]）：这个会话允许用的工具里有的（[`Conn::lists`]：预设、应急模式、子代理裁掉的都已经算进去了，CT-3 起
//! 预设里的工具开关就是「这个会话允许用哪些命令」），去掉原生工具（`shell` 不嵌套，CT-9b 起 `view`、`schedule_wakeup` 也不做成命令）。结果另记一条 `inner`（[`crate::record::inner_pieces`]，带外层调用的编号），拼请求不带。

use std::path::Path;

use super::{Conn, Event, dispatch, step};

#[cfg(test)]
mod agent_tests;
mod help;
use crate::door::{Ask, Op, Status};
use crate::openai::Call;
use crate::store::Session;

/// MCP 工具在命令里的名字是 `<服务>.<工具>`，交给模型的名字是 `mcp__<服务>__<工具>`。
const MCP: &str = "mcp__";

/// 办掉排着的全部调用。`stop` 交回真时（人打断了、外层被杀）内层的调用照样停下。
pub fn serve(
    s: &mut Session,
    conn: &Conn,
    cwd: &Path,
    stop: &(dyn Fn() -> bool + Sync),
    on: &mut dyn FnMut(Event<'_>),
) {
    serve_into(s, (conn, cwd), stop, on, None);
}

/// 同 [`serve`]，结果那几条先不写进日志、记进 `held`（人用 `!` 打的命令跑着时：那一条按跑以前的日志长度定了行号，要先落），
/// 由 [`flush`] 在那一条后面写。
pub fn serve_held(
    s: &mut Session,
    (conn, cwd): (&Conn, &Path),
    stop: &(dyn Fn() -> bool + Sync),
    on: &mut dyn FnMut(Event<'_>),
    held: &mut Vec<(Vec<u8>, String)>,
) {
    serve_into(s, (conn, cwd), stop, on, Some(held));
}

/// 把 [`serve_held`] 记下的几条写进日志（这几次调用起的后台任务这时才交得出回报）。
pub fn flush(s: &Session, held: Vec<(Vec<u8>, String)>) {
    for (record, id) in held {
        let _ = s.append(&record);
        if let Some(jobs) = s.jobs() {
            jobs.landed(&id);
        }
    }
}

fn serve_into(
    s: &mut Session,
    (conn, cwd): (&Conn, &Path),
    stop: &(dyn Fn() -> bool + Sync),
    on: &mut dyn FnMut(Event<'_>),
    mut held: Option<&mut Vec<(Vec<u8>, String)>>,
) {
    while let Some(ask) = s.door().and_then(crate::door::Door::take) {
        // 先写日志再答：命令打印出结果时日志里已经有它了。
        if let Some((ask, (status, output), record)) = one(s, (conn, cwd), stop, on, ask) {
            match held.as_deref_mut() {
                Some(held) => held.push(record),
                None => flush(s, vec![record]),
            }
            ask.answer(status, output);
        }
    }
}

/// 经命令调删掉的工具（CT-3b：`read`、`write`、`edit`、`ask_user`，`"$LITEMIYU_BIN" tool read …`）时交给模型的那一句改用什么，
/// 同原生调用回的那一句；别的名字是 `None`。
pub fn moved(name: &str) -> Option<&'static str> {
    dispatch::moved_text(name)
}

/// 这个会话允许经命令调的工具（照交给模型的名字）。原生工具（`shell`、`view`、`schedule_wakeup`，[`crate::prompt::NATIVE`]）
/// 不做成命令（`shell` 不嵌套；CT-9b 起 `view`、`schedule_wakeup` 也只走原生调用）：`tool list` 里没有，调了回「没有这件命令」。
pub(crate) fn allows(conn: &Conn, name: &str) -> bool {
    match name {
        // 只做成命令的（CT-2）：说明不在工具说明里，开关照预设的 `apply_patch`（CT-3b；应急模式、子代理裁掉的也照它）。
        PATCH => conn.allows_patch(),
        _ => !crate::prompt::NATIVE.contains(&name) && conn.lists(name),
    }
}

/// 只做成命令、不交给模型当原生工具的 `apply_patch`（CT-2）和它的说明。
const PATCH: &str = "apply_patch";
const PATCH_SPEC: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/apply_patch.json"
));

/// 命令里写的名字换成交给模型的名字（`<服务>.<工具>` 换成 `mcp__<服务>__<工具>`）。
fn tool_name(command: &str) -> String {
    match command.split_once('.') {
        Some((service, tool)) => format!("{MCP}{service}__{tool}"),
        None => command.to_owned(),
    }
}

/// 允许的工具的说明：这个会话允许用的工具说明数组里允许的那几项，原文照抄，拼成一个数组。
fn listed(conn: &Conn) -> String {
    let ends = conn.ends();
    let mut out = String::from("[");
    let read = lm2_json::raw::elements(ends.listed.as_bytes(), &mut |raw| {
        let text = std::str::from_utf8(raw).unwrap_or_default();
        let name = crate::presets::name_of(text);
        if name.is_some_and(|name| allows(conn, name)) {
            if out.len() > 1 {
                out.push(',');
            }
            // `tool agent --help` 的 `model` 照这时的配置写（CT-5d）。
            match name {
                Some(AGENT) => out.push_str(&help::subagent(conn, text)),
                _ => out.push_str(text),
            }
        }
        Ok(())
    });
    if read.is_err() {
        return "[]".to_owned();
    }
    if allows(conn, PATCH) {
        if out.len() > 1 {
            out.push(',');
        }
        out.push_str(PATCH_SPEC.trim_end());
    }
    out.push(']');
    out
}

/// tools 目录的两处和缓存目录（CT-4，[`Op::Dirs`]），再加随程序装的目录（没装的是空行）、那里面开着的几件的名字（空格隔开，
/// CT-10）和 `LITEMIYU_TOOL_PATH` 里的目录（冒号隔开，CT-27；没设的是空行），一行一项；路径里有换行的（写不成一行）答失败。
fn dirs(conn: &Conn, cwd: &Path) -> (Status, String) {
    let d = tool_dirs(conn, cwd);
    let lines = [
        Some(d.project.as_path()),
        Some(d.global.as_path()),
        Some(conn.paths().cache.as_path()),
        d.bundled.as_deref(),
    ]
    .map(|p| p.map_or(Some(""), Path::to_str));
    match lines {
        [Some(a), Some(b), Some(c), Some(e)] if !format!("{a}{b}{c}{e}").contains('\n') => {
            // `extra` 里的都是写得成一行的 UTF-8、不带冒号（[`crate::tooldir::path_dirs`] 照冒号拆出来的）。
            let extra: Vec<&str> = d.extra.iter().filter_map(|p| p.to_str()).collect();
            (
                Status::Ok,
                format!(
                    "{a}\n{b}\n{c}\n{e}\n{}\n{}\n",
                    d.on.join(" "),
                    extra.join(":")
                ),
            )
        }
        _ => (Status::Failed, String::new()),
    }
}

/// 这个会话的各级 tools 目录（`LITEMIYU_TOOL_PATH` 照会话进程自己的环境，CT-27；随程序装的那一级连同开着的几件）。
fn tool_dirs(conn: &Conn, cwd: &Path) -> crate::tooldir::Dirs {
    let paths = conn.paths();
    let mut d = crate::tooldir::Dirs::of(cwd, &paths.config).with_env();
    d.bundled = crate::tooldir::bundled_dir();
    d.on = d.bundled.as_deref().map_or_else(Vec::new, |dir| {
        let doc = crate::setup::config(paths)
            .ok()
            .flatten()
            .unwrap_or_default();
        let allows = |name: &str| conn.preset_allows(name);
        crate::tooldir::bundled_names(dir)
            .into_iter()
            .filter(|name| crate::tooldir::bundled_on(&doc, name, &allows))
            .collect()
    });
    d
}

/// 模型直接调用的 `name` 是这个会话的一件命令（CT-15，`"$LITEMIYU_BIN" tool <名>` 的名字）：自带的（`subagent` 在命令里叫
/// `agent`）、只做成命令的 `apply_patch`，或者 tools 目录里的一件。MCP 的（命令里写作 `<服务>.<工具>`，和直接调用的名字不同）不算。
pub(super) fn is_command(conn: &Conn, cwd: &Path, name: &str) -> bool {
    if name.starts_with(MCP) || name == AGENT {
        return false;
    }
    if allows(conn, if name == "agent" { AGENT } else { name }) {
        return true;
    }
    !crate::tooldir::reserved(name)
        && crate::tooldir::scan(&tool_dirs(conn, cwd))
            .iter()
            .any(|t| t.name == name)
}

/// 派子代理的工具（`tool agent` 照它派，[`Op::Agent`]）。
const AGENT: &str = "subagent";

/// 跑完的一件：问、答它的状态和结果、要写进日志的那一条和这次调用的编号。
type Ran = (Ask, (Status, String), (Vec<u8>, String));

/// 办一件，交回跑完的（不是调用的、不允许的当场答掉，没有）。
fn one(
    s: &mut Session,
    (conn, cwd): (&Conn, &Path),
    stop: &(dyn Fn() -> bool + Sync),
    on: &mut dyn FnMut(Event<'_>),
    mut ask: Ask,
) -> Option<Ran> {
    // 刚配好、回合开始时还没列出工具的 MCP 服务（CT-4）：`list`、调一件这时还没有的命令时等它列完，换上它的工具（只换进
    // 命令能用的那一份，请求的工具说明不变）。
    let unknown = ask.op == Op::Call && !allows(conn, &tool_name(&ask.name));
    if (ask.op == Op::List || unknown)
        && conn
            .mcp_servers()
            .is_some_and(|servers| servers.settle(&|| stop() || ask.gone()))
    {
        conn.refresh_mcp();
    }
    if ask.op == Op::List {
        ask.answer(Status::Ok, listed(conn));
        return None;
    }
    if ask.op == Op::Dirs {
        let (status, text) = dirs(conn, cwd);
        ask.answer(status, text);
        return None;
    }
    // `tool agent`（CT-1c）：照原生的 `subagent` 派，派出去就答（CT-9f2）。报告不交给命令：子代理报回来时照原生派的那条路
    // 作为一句别处来的话写进日志、叫醒会话（`jobs/agents.rs`），派它的这次内层调用落盘以前到的先扣下。
    let name = match ask.op {
        Op::Agent => AGENT.to_owned(),
        _ => tool_name(&ask.name),
    };
    if !allows(conn, &name) {
        ask.answer(Status::Unknown, String::new());
        return None;
    }
    let id = s
        .door()
        .map(|d| d.inner_id(&ask.parent))
        .unwrap_or_default();
    let call = Call {
        id,
        name,
        arguments: std::mem::take(&mut ask.args),
    };
    // 相对路径照命令那一头的工作目录算（CT-9b：模型在 shell 里 `cd` 了以后调 `apply_patch`，文件要落在 cd 到的地方）；没给的、
    // 不是绝对路径的照会话的工作目录。数据目录拒写这类检查照旧在工具里按解析出来的绝对路径判。事件、日志里记着它（CT-9d：界面、
    // ACP 照它找补丁改的文件）。
    let there = ask.cwd.take().filter(|p| p.is_absolute());
    let here = there.as_deref().unwrap_or(cwd);
    on(Event::Inner {
        parent: &ask.parent,
        id: &call.id,
        name: &call.name,
        args: &call.arguments,
        cwd: there.as_deref(),
    });
    let stopped = || stop() || ask.gone();
    let mut done = dispatch::body(s, conn, here, &call, &stopped, None);
    let cancelled = !done.ok && stopped();
    let pictures = done.more.as_mut().map(|m| std::mem::take(&mut m.images));
    let images = step::keep(conn, pictures.as_deref().unwrap_or_default());
    drop(pictures);
    // 交回的图（MCP 工具的）也挂到外层前台 `shell` 的结果上（CT-4）。
    if let Some(door) = s.door().filter(|_| !images.is_empty()) {
        door.attach(&ask.parent, &images);
    }
    on(Event::InnerDone {
        parent: &ask.parent,
        id: &call.id,
        ok: done.ok,
        output: &done.output,
        said: done.said.as_ref(),
    });
    let record = crate::record::inner_pieces(
        (&ask.parent, &call.arguments, there.as_deref()),
        (&call.id, &call.name, done.ok, &done.output),
        done.said.as_ref(),
        cancelled,
        &images,
        done.files(),
        done.pieces(),
    );
    let status = match done.ok {
        true => Status::Ok,
        false => Status::Failed,
    };
    Some((ask, (status, done.output), (record, call.id)))
}
