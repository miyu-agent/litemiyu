//! 子代理的会话（阶段 3 P1，照 litemiyu `02f0b081` 的 `lm-engine/src/session/open/family.rs`、`open/fork.rs`）：`meta.json` 记
//! 派它的会话、它在那里的任务编号、第几层；fork 的另记接着父会话日志的前几行（[`Lineage::fork`]）。
//!
//! fork 子会话不拷父会话的日志，只记分叉点：父会话的日志只往后追加，分叉点以前的不会变，父会话后来压缩、撤销记的都在分叉点
//! 以后，子会话读不到（同旧程序）。所以父会话的日志没了，fork 子会话就打不开了。

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use super::log::{Base, Log};
use super::{Meta, OpenError, Session, meta, root, take_lock};

/// 子会话从哪里来。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lineage {
    /// 派它的会话。
    pub parent: String,
    /// 它在父会话里的任务编号（`j2`、`j2.1`）。
    pub job: String,
    /// 第几层：父会话的加一。
    pub depth: u32,
    /// fork 的：接着父会话日志的前几行（到派它的那一条回答为止）。
    pub fork: Option<u64>,
}

/// 同 [`super::open`]，派出它的会话就开在这个进程里（报完了、歇下的子代理再叫起来，2026-11-28 帮手七十五）：不看父会话的锁。
///
/// # Errors
///
/// 同 [`super::open`]（父会话开着的那一条除外）。
pub fn reopen_child(data: &Path, id: &str) -> Result<Session, OpenError> {
    open_in(data, super::dir_of(data, id)?)
}

/// [`super::open`] 拿锁以后的那几步（[`reopen_child`] 也走这里；从 `store.rs` 挪过来：那一份到了 500 行）。
pub(super) fn open_in(data: &Path, dir: PathBuf) -> Result<Session, OpenError> {
    let lock = take_lock(&dir)
        .map_err(OpenError::Io)?
        .ok_or(OpenError::Taken)?;
    let (meta, recovered) = meta::load(&dir).map_err(OpenError::Io)?;
    // 照日志补出来、日志里没记预设的报读不懂（[`meta`] 的模块文档）；记了的照常开，补出来的写回去。
    meta::usable(&dir, &meta, recovered).map_err(OpenError::Io)?;
    let base = base_of(data, &meta).map_err(OpenError::Io)?;
    let file = OpenOptions::new()
        .read(true)
        .append(true)
        .open(dir.join("log.jsonl"))
        .map_err(OpenError::Io)?;
    let log = Log::load(file, base).map_err(OpenError::Io)?;
    if let Some(bad) = log.unsound().map_err(OpenError::Io)? {
        return Err(OpenError::Broken {
            line: bad + 1,
            upto: bad,
        });
    }
    Ok(Session::assemble(meta, dir, log, Some(lock)))
}

/// 新建一个子代理的会话（拿着锁）：同 [`super::create`]，`meta.json` 另记从哪里来；fork 的接着父会话日志的前几行。
pub fn create_child(
    data: &Path,
    (id, cwd, model): (&str, &Path, &str),
    lineage: Lineage,
) -> io::Result<Session> {
    let dir = root(data).join(id);
    crate::private::dirs(&dir)?;
    let lock = take_lock(&dir)?.ok_or_else(|| io::Error::other("新建的会话被别的进程占着"))?;
    let file = crate::private::options()
        .create_new(true)
        .read(true)
        .append(true)
        .open(dir.join("log.jsonl"))?;
    let now = super::now_ms();
    let meta = Meta {
        id: id.to_owned(),
        created: now,
        updated: now,
        cwd: cwd.display().to_string(),
        model: model.to_owned(),
        parent: lineage.parent,
        job: lineage.job,
        depth: lineage.depth,
        fork: lineage.fork,
        ..Meta::default()
    };
    let base = base_of(data, &meta)?;
    let s = Session::assemble(meta, dir, Log::empty(file, base)?, Some(lock));
    meta::write(&s.dir, &s.meta)?;
    Ok(s)
}

/// fork 子会话的底子：父会话的日志（只读）和读它的前几行。不是 fork 的没有；父会话的日志没了的读不了。
pub(super) fn base_of(data: &Path, meta: &Meta) -> io::Result<Option<Base>> {
    let Some(lines) = meta.fork else {
        return Ok(None);
    };
    let file = File::open(root(data).join(&meta.parent).join("log.jsonl"))?;
    Ok(Some(Base {
        file,
        lines: usize::try_from(lines).unwrap_or(usize::MAX),
    }))
}

/// 会话 `id` 派的子代理的会话（直接派的一层）：照每个会话的 `meta.json` 认。读不了的跳过。
pub fn children(data: &Path, id: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root(data)) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let (meta, _) = meta::load(&entry.path()).ok()?;
            (meta.parent == id).then_some(meta.id)
        })
        .collect()
}

/// 会话 `id` 一层层往下派的子代理的会话（XM-1：`history` 照任务编号、会话编号读自己的子代理）：照派的先后一个个的
/// `meta.json`（编号、派它的会话、它在那里的任务编号 `j1`、`j1.2`）。只扫一遍目录；读不了的跳过。
pub fn descendants(data: &Path, id: &str) -> Vec<Meta> {
    let Ok(entries) = std::fs::read_dir(root(data)) else {
        return Vec::new();
    };
    let all: Vec<Meta> = entries
        .flatten()
        .filter_map(|entry| meta::load(&entry.path()).ok().map(|(m, _)| m))
        .filter(|m| !m.parent.is_empty())
        .collect();
    let mut found: Vec<Meta> = Vec::new();
    let mut parents = vec![id.to_owned()];
    while let Some(parent) = parents.pop() {
        for m in all.iter().filter(|m| m.parent == parent) {
            if m.id == id || found.iter().any(|f| f.id == m.id) {
                continue;
            }
            parents.push(m.id.clone());
            found.push(m.clone());
        }
    }
    found
}
