//! 会话的存储。
//!
//! `data/sessions/<编号>/` 下面：
//! - `log.jsonl`：只追加的日志，一行一条中立的记录（[`crate::record`]）。内存里只留每一行的位置和长度。
//! - `meta.json`：标题、建的时间、更新的时间（毫秒）、工作目录、模型、第一句话的开头、跑过几轮。每个回合结束时原地盖写，
//!   读坏了的列会话时照日志补（[`meta`] 的模块文档）；列会话只读它。
//! - `lock`：开着这个会话的进程拿着它的文件锁，同一个会话同时只许一个进程开。
//! - `busy`：这个会话还有事在运行的时候有它（阶段 2 块二，T6；SA-1b 起连它派的子代理一起算，[`Busy`]），别的进程列会话时照它写
//!   「在别的窗口运行中」。
//!
//! 应急模式（阶段 3 的 P14，[`create_memory`]）的会话什么都不写盘：没有会话目录，日志放在内存里，`meta.json`、锁、`busy` 都没有，
//! 会话关了就没了。
//!
//! 日志和 `meta.json` 平常不刷盘（2026-12-01 项目主人定）：写进去的当场在系统的缓存里，程序崩溃、被杀掉不丢；断电可能丢掉最近几十秒
//! 写的。只有预设换成会让能力变少的（或者从它换掉）的那一次，日志、`meta.json` 各刷一次（`store/preset.rs`、[`meta`]）。日志的最后一行如果只写了一半（写的时候断了电、被杀了），重新打开时截掉那半行；中间有一行读不懂的，打不开（[`OpenError::Broken`]），
//! 只能只读地看坏行以前的（[`view`]）。日志本身在 [`log`]。

mod busy;
mod family;
mod follow;
mod lock;
mod log;
mod meta;
#[cfg(feature = "migrate")]
mod migrate;
mod preset;

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub use busy::Busy;
pub use family::{Lineage, children, create_child, descendants, reopen_child};
pub use follow::Follow;
pub use log::{Checkpoint, Log};
#[cfg(feature = "migrate")]
pub use migrate::{log_at, write_meta};
pub use preset::{last_switch, of_line as preset_of};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta {
    pub id: String,
    /// 人起的标题（`/rename`）；没起的是空的。
    pub title: String,
    pub created: u64,
    pub updated: u64,
    pub cwd: String,
    pub model: String,
    /// 第一句话的开头（[`preview`]）：没起标题的会话列表里照它写（阶段 2 块二）。
    pub preview: String,
    /// 跑过几轮（阶段 2 块二，T23）。
    pub turns: u64,
    /// 子会话（阶段 3 P1）：派它的会话、它在那里的任务编号、第几层（主会话是 0）、fork 的接着父会话日志的前几行。主会话这几格
    /// 是空的，`meta.json` 里不写。
    pub parent: String,
    pub job: String,
    pub depth: u32,
    pub fork: Option<u64>,
    /// 开会话时定下的预设（阶段 3 P7，[`crate::presets`]）：全部功能的不写。
    pub preset: crate::presets::Chosen,
}

#[derive(Debug)]
pub enum OpenError {
    /// 没有这个会话。
    Missing,
    /// 别的进程开着它。
    Taken,
    /// 日志中间第 `line` 行（从 1 数）读不懂：前面完整的有 `upto` 行（阶段 2 块二，T9）。只读地看坏行以前的照 [`view`]。
    Broken {
        line: usize,
        upto: usize,
    },
    /// 是子代理的会话，派出它的会话（编号）正开在别的窗口里（阶段 3 P1：子会话跟着它在那个进程里）。
    ParentTaken(String),
    Io(io::Error),
}

impl OpenError {
    /// 这一刻读不了、过一会儿再试也许就好了（读写出错，例如权限挡住）：不说成坏了、没有（T9）。
    pub fn passing(&self) -> bool {
        matches!(self, OpenError::Io(e) if e.kind() != io::ErrorKind::InvalidData)
    }
}

pub struct Session {
    pub meta: Meta,
    dir: PathBuf,
    /// 日志：全屏界面里收界面命令的线程也拿着一份，往里写回答进行中插的话（[`Session::log`]）。
    log: Arc<Log>,
    /// 会话的文件锁（[`Session::shadow`] 的那一份没有：锁在开着它的那一份手里）。
    _lock: Option<File>,
    /// 这个会话的后台任务表（阶段 3 P2）：会话那一头开好会话时交进来（[`Session::set_jobs`]），回合里 `shell`、`jobs` 照它用。
    jobs: Option<Arc<crate::jobs::Jobs>>,
    /// 派子代理的那一头（阶段 3 P1）：会话那一头开好会话时交进来（[`Session::set_agents`]），回合里 `subagent` 照它派。
    agents: Option<Arc<dyn crate::agents::Spawn>>,
    /// 发话的那一头（阶段 3 P3，[`Session::set_desk`]）。
    desk: Option<Arc<crate::peers::desk::Desk>>,
    /// 开着的会话那一头（阶段 3 P6，[`Session::set_wakeups`]）：`schedule_wakeup` 照它定下一次。
    wakeups: Option<Arc<dyn crate::schedule::Wakeups>>,
    /// 这个会话的通道（CT-1，[`crate::door`]）：会话那一头开好会话时开（[`Session::open_door`]），会话放下时跟着关。
    door: Option<crate::door::Door>,
    /// `meta.json` 里落了盘的预设（[`meta::Saved`]）：换成会让能力变少的那一次写刷盘。
    saved: meta::Saved,
    /// 这个会话还有没有事在运行（[`Busy`]）：会话那一头记一轮，任务表记子代理。
    busy: Arc<Busy>,
}

impl Session {
    pub(super) fn assemble(mut meta: Meta, dir: PathBuf, log: Log, lock: Option<File>) -> Session {
        // 会话当中换过预设的照日志里最后一条（`store/preset.rs`）：写进日志以后 `meta.json` 没写成的也对。
        if let Some(p) = meta.parent.is_empty().then(|| last_switch(&log)).flatten() {
            meta.preset = p;
        }
        let busy = Busy::new((!log.in_memory()).then(|| dir.join("busy")));
        Session {
            saved: meta::Saved::of(&meta),
            meta,
            dir,
            log: Arc::new(log),
            busy,
            _lock: lock,
            jobs: None,
            agents: None,
            desk: None,
            wakeups: None,
            door: None,
        }
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// 会话编号：照时间排得开的 UUID 第 7 版的样子（毫秒时间 + 随机），随机的那一段读 `/dev/urandom`。
pub fn session_id() -> String {
    use std::io::Read;
    let ms = now_ms();
    let mut rand = [0u8; 10];
    // 读不到随机数时退到进程号和时间：编号只要在这台机器上不撞。
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut rand))
        .is_err()
    {
        rand[..4].copy_from_slice(&std::process::id().to_be_bytes());
        rand[4..].copy_from_slice(&ms.to_be_bytes()[2..]);
    }
    let mut b = [0u8; 16];
    b[..6].copy_from_slice(&ms.to_be_bytes()[2..]);
    b[6..].copy_from_slice(&rand);
    b[6] = 0x70 | (b[6] & 0x0f);
    b[8] = 0x80 | (b[8] & 0x3f);
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// 没起标题的会话照它写的那一行（同 litemiyu 会话列表的 `preview`）：第一句话的第一行，至多 50 个字。
pub fn preview(text: &str) -> String {
    text.trim()
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(50)
        .collect()
}

/// 会话们在哪：`<数据目录>/sessions`。
pub fn root(data: &Path) -> PathBuf {
    data.join("sessions")
}

/// 新建一个会话。
pub fn create(data: &Path, id: &str, cwd: &Path, model: &str) -> io::Result<Session> {
    let dir = root(data).join(id);
    crate::private::dirs(&dir)?;
    crate::private::tighten(data);
    let lock = take_lock(&dir)?.ok_or_else(|| io::Error::other("新建的会话被别的进程占着"))?;
    let file = crate::private::options()
        .create_new(true)
        .read(true)
        .append(true)
        .open(dir.join("log.jsonl"))?;
    let now = now_ms();
    let meta = Meta {
        id: id.to_owned(),
        title: String::new(),
        created: now,
        updated: now,
        cwd: cwd.display().to_string(),
        model: model.to_owned(),
        ..Meta::default()
    };
    let s = Session::assemble(meta, dir, Log::empty(file, None)?, Some(lock));
    s.log.tag_first(preset::field(&s.meta.preset));
    meta::write(&s.dir, &s.meta)?;
    Ok(s)
}

/// 新建一个只在内存里的会话（应急模式）：不建目录、不拿锁，日志放在内存里（拼请求、压缩、撤回照旧从它读），`meta.json` 只
/// 记在这一份里。
pub fn create_memory(id: &str, cwd: &Path, model: &str) -> Session {
    let now = now_ms();
    let meta = Meta {
        id: id.to_owned(),
        created: now,
        updated: now,
        cwd: cwd.display().to_string(),
        model: model.to_owned(),
        ..Meta::default()
    };
    Session::assemble(meta, PathBuf::new(), Log::memory(), None)
}

/// 打开一个已有的会话：拿锁、读 `meta.json`、扫一遍日志（最后半行截掉），核对每一行都读得懂。中间有读不懂的一行的放开锁、
/// 报 [`OpenError::Broken`]（日志一个字节都不动）。
pub fn open(data: &Path, id: &str) -> Result<Session, OpenError> {
    crate::private::tighten(data);
    let dir = dir_of(data, id)?;
    parent_free(data, &dir)?;
    family::open_in(data, dir)
}

/// 只读地看会话 `id` 日志的前 `upto` 行（中间坏了一行的，T9）：不拿锁、不截、不写，交回 `meta.json` 和日志。
pub fn view(data: &Path, id: &str, upto: usize) -> Result<(Meta, Log), OpenError> {
    let dir = dir_of(data, id)?;
    let (meta, _) = meta::load(&dir).map_err(OpenError::Io)?;
    let base = family::base_of(data, &meta).map_err(OpenError::Io)?;
    let file = File::open(dir.join("log.jsonl")).map_err(OpenError::Io)?;
    let log = Log::view(file, upto, base).map_err(OpenError::Io)?;
    Ok((meta, log))
}

/// 只读地看会话 `id` 的日志（`history` 读别的会话的）：不拿锁、不截、不写，认跳过的几段和压缩（照它们挑还算数的）。
pub fn peek(data: &Path, id: &str) -> io::Result<Log> {
    let dir = dir_of(data, id).map_err(|_| io::Error::other("no such session"))?;
    let (meta, _) = meta::load(&dir)?;
    let base = family::base_of(data, &meta)?;
    Log::peek(File::open(dir.join("log.jsonl"))?, base)
}

/// 会话 `id` 在不在、别的进程开没开着它（只看，不留锁，不读日志）：命令行 `-s`、`-c` 进全屏以前查。
pub fn check(data: &Path, id: &str) -> Result<(), OpenError> {
    let dir = dir_of(data, id)?;
    parent_free(data, &dir)?;
    match take_lock(&dir).map_err(OpenError::Io)? {
        Some(_) => Ok(()),
        None => Err(OpenError::Taken),
    }
}

/// 子代理的会话：派出它的会话开在别的窗口里的不让开（阶段 3 P1：子会话跟着它在那个进程里，自己的锁也在那个进程手里）。
fn parent_free(data: &Path, dir: &Path) -> Result<(), OpenError> {
    let parent = meta::load(dir).map_or_else(|_| String::new(), |(m, _)| m.parent);
    match !parent.is_empty() && taken(data, &parent) {
        true => Err(OpenError::ParentTaken(parent)),
        false => Ok(()),
    }
}

/// 会话 `id` 现在有没有进程开着（试着拿一下锁，拿到了当场放开；拿不到的再试几次，[`lock`]）。看不了的照没开着算。
pub fn taken(data: &Path, id: &str) -> bool {
    matches!(check(data, id), Err(OpenError::Taken))
}

/// 同 [`taken`]，只试一次、不看派它的会话（列会话一个个地问，不为每个多等）：刚放掉的会话这一瞬间可能还算开着（[`lock`]）。
pub fn taken_now(data: &Path, id: &str) -> bool {
    dir_of(data, id).is_ok_and(|dir| matches!(lock::free_now(&dir), Ok(false)))
}

/// 删掉会话 `id`：拿着锁删整个目录（同 litemiyu 的 `remove_session`），连同它派的子代理的会话（阶段 3 P1，子会话再派的一起）。
/// 别的进程开着它、开着它的哪一个子会话的不删。
pub fn remove(data: &Path, id: &str) -> Result<(), OpenError> {
    let dir = dir_of(data, id)?;
    let lock = take_lock(&dir)
        .map_err(OpenError::Io)?
        .ok_or(OpenError::Taken)?;
    // 被杀掉的窗口留下的门铃（C-202，同旧程序删会话时删它）：要照还在的目录算名字。
    crate::peers::bell::forget(&dir);
    let mut locks = vec![lock];
    let mut dirs = vec![dir];
    let mut parents = vec![id.to_owned()];
    while let Some(parent) = parents.pop() {
        for child in children(data, &parent) {
            let child_dir = root(data).join(&child);
            let held = take_lock(&child_dir)
                .map_err(OpenError::Io)?
                .ok_or(OpenError::Taken)?;
            locks.push(held);
            dirs.push(child_dir);
            parents.push(child);
        }
    }
    // 子会话先删：删到一半出错的，主会话还在，下次照旧删得到它们。
    let removed = dirs
        .iter()
        .rev()
        .try_for_each(std::fs::remove_dir_all)
        .map_err(OpenError::Io);
    drop(locks);
    removed
}

/// 会话 `id` 的目录：没有这个会话（编号不对、没有 `meta.json`）的报 [`OpenError::Missing`]。
fn dir_of(data: &Path, id: &str) -> Result<PathBuf, OpenError> {
    let dir = root(data).join(id);
    if id.is_empty() || id.contains('/') || id == ".." || !dir.join("meta.json").is_file() {
        return Err(OpenError::Missing);
    }
    Ok(dir)
}

/// 列出全部会话：照更新的时间从新到旧，一样的照编号倒着排（同 litemiyu 的 `list_sessions`）。读不了的 `meta.json` 跳过。
pub fn list(data: &Path) -> io::Result<Vec<Meta>> {
    let mut out = Vec::new();
    crate::private::tighten(data);
    let entries = match std::fs::read_dir(root(data)) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e),
    };
    for entry in entries.flatten() {
        // 子代理的会话不列（阶段 3 P1：只能照编号打开）。
        if let Ok(meta) = meta::listed(&entry.path())
            && meta.parent.is_empty()
        {
            out.push(meta);
        }
    }
    out.sort_by(|a, b| (b.updated, &b.id).cmp(&(a.updated, &a.id)));
    Ok(out)
}

/// 会话 `id` 的目录里有 `busy`（[`Busy`]：一轮在跑、有没报完的子代理时有它，T6、SA-1b）：开着它的进程还有事在运行。没有进程开着的（跑到一半被杀了）
/// 调的一方照 [`taken`] 另看。
pub fn marked_busy(data: &Path, id: &str) -> bool {
    root(data).join(id).join("busy").exists()
}

/// 拿会话的锁（[`lock`]：拿不到的再试几次）。
fn take_lock(dir: &Path) -> io::Result<Option<File>> {
    lock::take(dir)
}

impl Session {
    pub fn len(&self) -> usize {
        self.log.len()
    }

    /// 同一份日志的另一个把手，只读着用（阶段 3：提前在后台压好的那一次摘要请求在另一条线程上编请求体，`turn/prepare.rs`）：不拿
    /// 文件锁、没有后台任务表、派子代理和发话的那一头；会话关了以后它照样读得到已经写下的。
    pub fn shadow(&self) -> Session {
        Session {
            meta: self.meta.clone(),
            dir: self.dir.clone(),
            log: Arc::clone(&self.log),
            _lock: None,
            jobs: None,
            agents: None,
            desk: None,
            wakeups: None,
            door: None,
            saved: self.saved.clone(),
            // 只读着用的：不记，也不动 `busy` 文件。
            busy: Busy::new(None),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.log.is_empty()
    }

    /// 日志：交给别的线程往里写（全屏界面收界面命令的那一条，写回答进行中插的话）。
    pub fn log(&self) -> &Arc<Log> {
        &self.log
    }

    /// 只在内存里（应急模式，[`create_memory`]）：没有会话目录。
    pub fn in_memory(&self) -> bool {
        self.log.in_memory()
    }

    /// 会话目录（只在内存里的是空的）。
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// 交进这个会话的后台任务表（阶段 3 P2）。
    pub fn set_jobs(&mut self, jobs: Arc<crate::jobs::Jobs>) {
        self.jobs = Some(jobs);
    }

    /// 这个会话的后台任务表；没交进来的（会话外面的调用）没有。
    pub fn jobs(&self) -> Option<&Arc<crate::jobs::Jobs>> {
        self.jobs.as_ref()
    }

    /// 交进派子代理的那一头（阶段 3 P1）。
    pub fn set_agents(&mut self, agents: Arc<dyn crate::agents::Spawn>) {
        self.agents = Some(agents);
    }

    /// 开这个会话的通道（CT-1，[`crate::door::Door::open`]）：`wake` 在命令交进来一问时叫，叫醒闲着的会话线程。开过的不再开；
    /// 开不了的照旧没有（命令拿不到通道）。
    pub fn open_door(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        if self.door.is_none() {
            self.door = crate::door::Door::open(wake);
        }
    }

    /// 这个会话的通道；没开的没有。
    pub fn door(&self) -> Option<&crate::door::Door> {
        self.door.as_ref()
    }

    /// 交进发话的那一头（阶段 3 P3）。
    pub fn set_desk(&mut self, desk: Arc<crate::peers::desk::Desk>) {
        self.desk = Some(desk);
    }

    /// 交进开着的会话那一头（阶段 3 P6）。
    pub fn set_wakeups(&mut self, wakeups: Arc<dyn crate::schedule::Wakeups>) {
        self.wakeups = Some(wakeups);
    }

    /// 开着的会话那一头（阶段 3 P6）。
    pub fn wakeups(&self) -> Option<&Arc<dyn crate::schedule::Wakeups>> {
        self.wakeups.as_ref()
    }

    /// 发话的那一头；没交进来的发不了。
    pub fn desk(&self) -> Option<&Arc<crate::peers::desk::Desk>> {
        self.desk.as_ref()
    }

    /// 派子代理的那一头；没交进来的派不了。
    pub fn agents(&self) -> Option<&Arc<dyn crate::agents::Spawn>> {
        self.agents.as_ref()
    }

    /// 照这个会话的日志、目录造一张后台任务表交进来，交回它（`config` 是读 `jobs.max_running` 的配置文件）。子会话的编号前面
    /// 带它在父会话里的编号（阶段 3 P1：子代理的会话里派的是 `j2.1`）。
    pub fn attach_jobs(&mut self, config: Option<PathBuf>) -> Arc<crate::jobs::Jobs> {
        let prefix = (!self.meta.job.is_empty()).then(|| self.meta.job.clone());
        let jobs = crate::jobs::Jobs::new(Arc::clone(&self.log), &self.dir, prefix, config);
        jobs.track(Arc::clone(&self.busy));
        self.jobs = Some(Arc::clone(&jobs));
        jobs
    }

    /// 追加一条记录（一个 JSON 对象，不带换行）。
    pub fn append(&self, record: &[u8]) -> io::Result<()> {
        self.log.append(record).map(|_| ())
    }

    /// 读第 `i` 行进 `buf`（先清空）。
    pub fn read(&self, i: usize, buf: &mut Vec<u8>) -> io::Result<()> {
        self.log.read(i, buf)
    }

    /// 写 `meta.json`（[`meta`] 的模块文档：原地盖写，只有预设换成会让能力变少的那一次刷盘），`updated` 换成现在。
    pub fn save_meta(&mut self) -> io::Result<()> {
        self.meta.updated = self.meta.updated.max(now_ms());
        if self.in_memory() {
            return Ok(());
        }
        preset::log(self)?;
        meta::save(&self.dir, &self.meta, &mut self.saved)
    }

    /// 一轮在跑（`true`）、跑完了：和没报完的子代理一起定 `busy` 文件在不在（[`Busy`]），别的进程列会话时照它写「在别的窗口
    /// 运行中」（T6）。
    pub fn mark_busy(&self, busy: bool) {
        self.busy.turn(busy);
    }

    /// 这个会话还有没有事在运行（[`Busy`]）：开着它的那一头订「变了」用。
    pub fn busy(&self) -> &Arc<Busy> {
        &self.busy
    }
}

#[cfg(test)]
mod tests;
