//! 回答里的一次工具调用从头到尾（2026-11-27 帮手四十一从 `turn.rs` 挪出来）：交事、派（[`dispatch::one`]，那一道「没给模型的
//! 工具不跑」排在最前面）、收结果、存图、记 `files`、写日志。
//!
//! 结果交回的图（`view` 读到的、MCP 服务交回的）这时存成 blob（[`crate::drivers::media::put_blob`]），日志里只记哈希；这一步读过、
//! 写过的文件记进结果的 `files`（[`tools::Done::files`]：压缩以后重读时认尾巴里碰过的）。CT-3b 以前 `write`、`edit`、前台的 `shell`
//! 跑以前还照日志重建模型看过的文件（`seen`），只为 `write`、`edit` 改之前核对，跟着它们删了。

use std::path::Path;

use super::{Cancel, Conn, Event, Failure, dispatch, fail};
use crate::drivers::media::{self, Image};
use crate::openai;
use crate::store::Session;
use crate::tools;

/// 一次调用从头到尾：交「开始跑一步」，派（[`dispatch::one`]：没给模型的工具不跑，排在最前面），交回的图存成 blob，造好
/// 连同读过写过的文件的那一条结果，交「跑完了」（输出整份交出去，不再留一份），再把那一条写进日志。
/// 写不进日志的交回出错。
pub(super) fn one(
    s: &mut Session,
    conn: &Conn,
    cwd: &Path,
    call: &openai::Call,
    cancel: &Cancel,
    on: &mut dyn FnMut(Event<'_>),
) -> Result<(), Failure> {
    on(Event::Step {
        id: &call.id,
        name: &call.name,
        args: &call.arguments,
    });
    // 前台 `shell` 跑着时经命令调的工具交回的图（CT-4，MCP 工具的）收起来，挂到这次 `shell` 的结果上。
    let outer = call.name == "shell";
    if let Some(door) = s.door().filter(|_| outer) {
        door.collect(&call.id);
    }
    let mut done = dispatch::one(s, conn, cwd, call, cancel, &mut *on);
    let cancelled = !done.ok && cancel.is_cancelled();
    // 交回的图这时存成 blob，图本身当场放掉（写日志时不和写好的那一条同时攥着）。
    let pictures = done.more.as_mut().map(|m| std::mem::take(&mut m.images));
    let mut images = keep(conn, pictures.as_deref().unwrap_or_default());
    drop(pictures);
    if let Some(door) = s.door().filter(|_| outer) {
        images.extend(door.collected());
    }
    // 有计划地停下（阶段 3 P5）：跑到一半的调用照「重启了」那一句写进日志；交出去的照旧是跑出来的那一份。
    let (ran, done) = match cancelled && cancel.is_restart() {
        true => (Some(done), tools::guard::restarted()),
        false => (None, done),
    };
    // 结果写成日志的一条：交回的图（已经存成 blob 的）、这一步读过写过的文件一起记进去（2026-11-27 帮手四十一）。结果在这里用完
    // 就放掉，写日志时不和写好的那一条同时攥着两份（帮手四十）。
    let record = crate::record::tool_pieces(
        &call.id,
        &call.name,
        done.ok,
        &done.output,
        done.said.as_ref(),
        cancelled,
        &images,
        done.files(),
        done.pieces(),
    );
    // 「跑完了」在写日志以前交（界面照后面的推送认日志里有了它，`transcript/output.rs`）；输出整份交出去，这边只留造好的那一条。
    let shown = ran.unwrap_or(done);
    on(Event::StepDone {
        id: &call.id,
        ok: shown.ok,
        output: shown.output,
        said: shown.said.as_ref(),
    });
    s.append(&record)
        .map_err(|e| fail("other", format!("写不进会话日志：{e}")))?;
    // 这次调用起的后台命令，结果落了盘以后它的回报才交得出去。
    if let Some(jobs) = s.jobs() {
        jobs.landed(&call.id);
    }
    Ok(())
}

/// 交回的图存成 blob（应急模式放在内存里）；存不下来的那一张不交（磁盘满了这类，少见）。
pub(super) fn keep(conn: &Conn, pictures: &[tools::Picture]) -> Vec<Image> {
    pictures
        .iter()
        .filter_map(|p| {
            let blob = media::put_blob(&conn.blobs, &p.bytes).ok()?;
            Some(Image {
                blob,
                media_type: p.media_type.clone(),
                name: None,
                path: None,
                width: p.width,
                height: p.height,
            })
        })
        .collect()
}
