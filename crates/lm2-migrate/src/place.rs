//! 迁移以后东西放哪：新旧两版的会话目录是同一个（`<数据目录>/sessions/<编号>/`），
//! 文件名不撞（旧的是 `<12 位数字>.jsonl` 的段和 `summary.json`，新的是 `log.jsonl` 和 `meta.json`；`lock` 两版都只拿它的文件锁、
//! 不写字），所以新日志直接写进同一个会话目录：编号不变，旧文件一个字节不动，装回旧版照样打得开。
//!
//! 中途被杀（`kill -9`、断电）不留半个会话：新日志先写在 `log.jsonl.migrating`，写完、刷盘以后改名成 `log.jsonl`，最后写
//! `meta.json`（新程序只认有 `meta.json` 的会话目录，它就是写完的记号）。再跑时有 `meta.json` 的跳过；没有的，上一次留下的
//! `log.jsonl.migrating`、`log.jsonl` 删掉重来（只删这两个本工具写的名字）。

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use lm2_core::presets::{Chosen, Pin};
use lm2_core::store::Meta;

use crate::convert::Convert;
use crate::json;
use crate::old::{self, Problem};
use crate::skeleton::{self, Skeleton};

/// 写到一半的新日志。
pub const PARTIAL: &str = "log.jsonl.migrating";

/// 一个会话目录是什么样子。
#[derive(Debug, PartialEq, Eq)]
pub enum State {
    /// 没有旧程序的段：不是旧会话（新程序自己的、别的东西）。
    NotOld,
    /// 有旧的段，也有 `meta.json`：迁过了。
    Done,
    /// 有旧的段，还没迁。
    Pending,
}

pub fn state(dir: &Path) -> io::Result<State> {
    if old::segments(dir)?.is_empty() {
        return Ok(State::NotOld);
    }
    Ok(match dir.join("meta.json").exists() {
        true => State::Done,
        false => State::Pending,
    })
}

/// 迁不了的原因。
#[derive(Debug)]
pub enum Fail {
    /// 旧程序或者新程序正开着它（拿不到 `lock` 的文件锁）。
    Busy,
    /// 日志第几行（全部段连起来数）读不懂、序号不接着。
    Broken(u64),
    /// 没有 `session.created`（不是一个完整的旧会话）。
    Headless,
    Io(io::Error),
}

impl From<Problem> for Fail {
    fn from(p: Problem) -> Fail {
        match p {
            Problem::Broken { line } | Problem::Gap { line } => Fail::Broken(line),
            Problem::Io(e) => Fail::Io(e),
        }
    }
}

/// 迁完的样子。
#[derive(Debug, Default)]
pub struct Done {
    pub events: u64,
    pub lines: usize,
    /// 旧日志最后一行只写了一半，没转。
    pub cut: bool,
    /// 标题，没起的照第一句话。
    pub name: String,
}

/// 会话的名字：标题，没起的照第一句话。
pub fn name_of(sk: &Skeleton) -> String {
    match sk.title.is_empty() {
        true => sk.preview.clone().unwrap_or_default(),
        false => sk.title.clone(),
    }
}

/// 只看不写：读一遍，交回会不会成、有多少条（`--dry-run`）。
pub fn check(dir: &Path) -> Result<Skeleton, Fail> {
    let sk = skeleton::scan(dir)?;
    if sk.created_at == 0 && sk.tail.events > 0 {
        return Err(Fail::Headless);
    }
    Ok(sk)
}

/// 拿会话目录里 `lock` 的文件锁（只拿锁，不建、不写这个文件）：开着它的窗口拿着，拿不到就是开着。没有这个文件的不拿。
fn claim(dir: &Path) -> Result<Option<File>, Fail> {
    let path = dir.join("lock");
    let file = match OpenOptions::new().read(true).write(true).open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Fail::Io(e)),
    };
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Err(Fail::Busy),
        Err(TryLockError::Error(e)) => Err(Fail::Io(e)),
    }
}

fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

/// 迁一个会话：`data` 是数据目录（blob 在它下面），`dir` 是会话目录。
pub fn migrate(data: &Path, dir: &Path, id: &str) -> Result<Done, Fail> {
    let _lock = claim(dir)?;
    let sk = check(dir)?;
    let partial = dir.join(PARTIAL);
    let log_path = dir.join("log.jsonl");
    for left in [&partial, &log_path] {
        match std::fs::remove_file(left) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(Fail::Io(e)),
        }
    }
    let base = match &sk.forked {
        Some((parent, upto)) => fork_base(data, parent, *upto)?,
        None => crate::convert::Base::default(),
    };
    let fork = sk.forked.as_ref().map(|_| base.lines as u64);
    // 主会话的预设也记进日志头一行（同主程序建的会话）：`meta.json` 坏了照日志补得出来。
    let meta = meta(&sk, id, data, fork);
    let tag = meta.parent.is_empty().then_some(&meta.preset);
    let log = lm2_core::store::log_at(&partial, tag).map_err(Fail::Io)?;
    Convert::new(&log, &sk, data, base).run(dir)?;
    let lines = log.len();
    drop(log);
    std::fs::rename(&partial, &log_path).map_err(Fail::Io)?;
    sync_dir(dir).map_err(Fail::Io)?;
    lm2_core::store::write_meta(dir, &meta).map_err(Fail::Io)?;
    sync_dir(dir).map_err(Fail::Io)?;
    Ok(Done {
        events: sk.tail.events,
        lines,
        cut: sk.tail.cut,
        name: name_of(&sk),
    })
}

/// 新主干的 `meta.json`：照旧日志现算（同旧程序 `summary.json` 的算法），不读 `summary.json`（它可能没写、是旧的）。
fn meta(sk: &Skeleton, id: &str, data: &Path, fork: Option<u64>) -> Meta {
    Meta {
        id: id.to_owned(),
        title: sk.title.clone(),
        created: sk.created_at,
        updated: sk.updated.max(sk.created_at),
        cwd: sk.cwd.clone(),
        model: sk.model.clone(),
        preview: sk.preview.clone().unwrap_or_default(),
        turns: sk.turns,
        parent: sk.parent.clone(),
        job: sk.job.clone(),
        depth: sk.depth,
        fork,
        preset: preset(data, &sk.policy, sk.no_tools),
    }
}

/// fork 子会话的底子：把父会话照样转一遍、转到分叉点那一条为止（写进只在内存里的日志），交回父会话新日志的前几行有多少行、
/// 每条事件处理以前的行数、那时收着的调用编号。父会话读不了的，子会话也转不了（新主干照父会话的日志读它）。
fn fork_base(data: &Path, parent: &str, upto: u64) -> Result<crate::convert::Base, Fail> {
    let dir = lm2_core::store::root(data).join(parent);
    let sk = skeleton::scan(&dir)?;
    // 父会话自己也是 fork 的（第二层）：先算它的底子。
    let base = match &sk.forked {
        Some((grand, at)) if grand != parent => fork_base(data, grand, *at)?,
        _ => crate::convert::Base::default(),
    };
    let session = lm2_core::store::create_memory(parent, Path::new("/"), "");
    let mut conv = Convert::new(session.log(), &sk, data, base);
    conv.stop_after(upto);
    conv.run(&dir)?;
    Ok(conv.into_base())
}

/// 会话用的预设：策略快照里写了 `no_tools` 的是无功能，写了 `preset` 的是那一张自己定义的，别的是全部功能。
fn preset(data: &Path, policy: &str, bare: bool) -> Chosen {
    if bare {
        return Chosen::Bare;
    }
    let hex = policy.strip_prefix("sha256:").unwrap_or(policy);
    let path: PathBuf = lm2_core::drivers::media::blob_path(&data.join("blobs"), hex);
    let Ok(text) = std::fs::read(path) else {
        return Chosen::Full;
    };
    let Some(raw) = json::get(&text, "preset").filter(|r| r.first() == Some(&b'{')) else {
        return Chosen::Full;
    };
    let mut pin = Pin {
        name: json::get_text(raw, "name").unwrap_or_default(),
        unlisted: json::get(raw, "unlisted").is_some_and(json::yes),
        ..Pin::default()
    };
    if let Some(f) = json::get(raw, "features") {
        json::object(f, &mut |k, v| {
            pin.features.insert(k.to_owned(), json::yes(v));
        });
    }
    match pin.name.as_str() {
        "" | lm2_core::presets::FULL => Chosen::Full,
        lm2_core::presets::BARE => Chosen::Bare,
        _ => Chosen::Custom(pin),
    }
}
