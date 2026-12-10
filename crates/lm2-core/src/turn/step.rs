//! 回答里的一次工具调用从头到尾（2026-11-27 帮手四十一从 `turn.rs` 挪出来）：交事、派（[`dispatch::one`]，那一道「没给模型的
//! 工具不跑」排在最前面）、收结果、存图、记 `files`、写日志。
//!
//! 结果交回的图（`read` 读到的、MCP 服务交回的）这时存成 blob（[`crate::drivers::media::put_blob`]），日志里只记哈希；这一步读过、
//! 写过的文件记进结果的 `files`（[`tools::seen`]）。`write`、`edit`、前台的 `shell` 跑以前照日志重建模型看过的文件（[`seen`]）。

use std::path::Path;

use super::{Cancel, Conn, Event, Failure, dispatch, fail, gate};
use crate::drivers::media::{self, Image};
use crate::openai;
use crate::record;
use crate::store::Session;
use crate::tools;

/// 模型看过的文件，照日志里没撤掉的工具结果的 `files` 重建（同旧程序 `session/effects.rs` 的 `seen_in`：撤掉的那几轮里的不算，
/// 压缩不清它）。长度缓存里记着哪几行带着 `files`（`body/plan.rs` 的 `HAS_FILES`），只读那几行；缓存以后写进来的几行逐行看。
///
/// 读过的记在 [`Conn`] 上（[`SeenCache`]，2026-11-28 帮手四十九：原来每次 `write`、`edit`、`shell` 以前从头重读带着文件的工具结果，
/// 拟真剧本 80 轮里一共重读 190 MB）：照到第几行、那时跳过的几段、读出来的那一张表，下一次只看后来写进来的几行。换了会话、跳过的
/// 几段变了（撤回、恢复撤回、退回排着的话）、日志比记着的短的，从头重建；哪一行读不出来的，这一次照旧从头读到尾、不记下。
pub(super) fn seen(conn: &Conn, s: &Session) -> tools::Seen {
    let skips = s.log().skips();
    let mut cache = conn.seen.borrow_mut();
    if cache.id != s.meta.id || cache.skips != skips || cache.upto > s.len() {
        *cache = SeenCache {
            id: s.meta.id.clone(),
            skips: skips.clone(),
            ..SeenCache::default()
        };
    }
    let len = s.len();
    let mut seen = cache.seen.clone();
    match scan(conn, s, &skips, cache.upto..len, &mut seen) {
        true => {
            cache.seen.clone_from(&seen);
            cache.upto = len;
        }
        false => {
            seen = tools::Seen::default();
            scan(conn, s, &skips, 0..len, &mut seen);
        }
    }
    seen
}

/// 记在 [`Conn`] 上的「模型看过的文件」（[`seen`]）：哪个会话、照到第几行、那时跳过的几段、那一张表。
#[derive(Default)]
pub(super) struct SeenCache {
    id: String,
    upto: usize,
    skips: Vec<(usize, usize)>,
    seen: tools::Seen,
}

/// 照 `lines` 这几行记进 `seen`：交回每一行都读出来了没有。
fn scan(
    conn: &Conn,
    s: &Session,
    skips: &[(usize, usize)],
    lines: std::ops::Range<usize>,
    seen: &mut tools::Seen,
) -> bool {
    let cache = conn.lens.borrow();
    let known = if cache.0 == s.meta.id {
        cache.2.len()
    } else {
        0
    };
    let mut buf = Vec::new();
    let mut all = true;
    for i in lines {
        if skips.iter().any(|&(from, to)| (from..to).contains(&i)) {
            continue;
        }
        if i < known
            && cache
                .2
                .get(i)
                .is_some_and(|k| k & super::body::HAS_FILES == 0)
        {
            continue;
        }
        match s.read(i, &mut buf) {
            Ok(()) => seen.note(&record::tool_files(&buf)),
            Err(_) => all = false,
        }
    }
    all
}

/// 一次调用从头到尾：交「开始跑一步」，派（[`dispatch::one`]：没给模型的工具不跑，排在最前面），交回的图存成 blob，造好
/// 连同读过写过的文件的那一条结果，交「跑完了」（输出整份交出去，不再留一份），再把那一条写进日志。
/// 写不进日志的交回出错。
pub(super) fn one(
    s: &mut Session,
    conn: &Conn,
    cwd: &Path,
    call: &openai::Call,
    gate: Option<&mut (dyn gate::Gate + '_)>,
    cancel: &Cancel,
    on: &mut dyn FnMut(Event<'_>),
) -> Result<(), Failure> {
    on(Event::Step {
        id: &call.id,
        name: &call.name,
        args: &call.arguments,
    });
    let seen = (conn.offered(&call.name)
        && matches!(call.name.as_str(), "write" | "edit" | "shell"))
    .then(|| seen(conn, s));
    let mut done = dispatch::one(s, conn, cwd, call, cancel, gate, seen.as_ref());
    drop(seen);
    let cancelled = !done.ok && cancel.is_cancelled();
    // 交回的图这时存成 blob，图本身当场放掉（写日志时不和写好的那一条同时攥着）。
    let pictures = done.more.as_mut().map(|m| std::mem::take(&mut m.images));
    let images = keep(conn, pictures.as_deref().unwrap_or_default());
    drop(pictures);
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
fn keep(conn: &Conn, pictures: &[tools::Picture]) -> Vec<Image> {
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
