//! 会话的日志：只追加，一行一条记录（[`crate::record`]）。内存里只留每一行的位置和长度，拼请求时要跳过的几段（撤掉的一轮、
//! 退回的排队话，[`crate::record::skip_of`]；恢复的一轮不再跳过），和几样标记在第几行（压缩、清空换掉前几行；第一句话前面的
//! 环境说明，阶段 2 块三）：一样一个数，不随对话长。
//!
//! 全屏界面里两条线程往里写（阶段 2 块一 1b）：会话的线程写回合里的记录，收界面命令的线程写回答进行中
//! 插的话（当场落盘、当场有序号，界面照序号认它、点它撤回）。所以索引放在锁后面；读一行在锁外照位置读（`pread`）。
//!
//! 应急模式（阶段 3 的 P14，[`crate::rescue`]）的日志不写盘，字节放在内存里（[`Backing::Memory`]）：索引、跳过的几段、压缩、
//! 拼请求、读回都是同一套，只有「追加」「照位置读」落在不同的地方。

use std::fs::File;
use std::io::{self, BufReader};
use std::os::unix::fs::FileExt;
use std::sync::{Mutex, MutexGuard};

use crate::record::Mark;

mod backing;
mod fork;
mod scan;
mod span;
mod tag;

use backing::Backing;

/// 一份打开着的日志。
pub struct Log {
    file: Backing,
    /// fork 子会话的底子（阶段 3 P1）：父会话的日志文件。前 [`Index::base`] 行照它读，自己的日志只存分叉以后的。
    parent: Option<File>,
    index: Mutex<Index>,
    /// 这个会话上一次量的技能指纹（阶段 3 的 P10，[`crate::skills::watch`]）和照它列出来的那一份（SY-1）：只在内存里，不写进日志。
    skills: Mutex<Option<crate::skills::watch::Seen>>,
}

/// fork 子会话接着读的父会话日志（[`Log`] 的底子）：父会话的日志文件、读它的前几行。
pub(super) struct Base {
    pub file: File,
    pub lines: usize,
}

/// 锁后面的那几样。
#[derive(Default)]
struct Index {
    /// 每一行从第几个字节起（一行 8 字节，一万轮的会话五万行是 400 kB，红线第 5 条）：一行多长照下一行的起点（最后一行照
    /// `end`）减去换行算。
    lines: Vec<u64>,
    /// 最后一个完整行之后的位置（自己的日志文件里）。
    end: u64,
    /// 写到一半写不进、又截不回去（[`Backing::append_whole`]）：末尾留着半行，以后一律不写。
    torn: bool,
    /// fork 子会话：前几行是父会话日志里的（`lines` 的前这几个是父会话文件里的位置），和底子最后一行之后的位置。
    base: usize,
    base_end: u64,
    /// 拼请求时跳过的行：半开的区间 `[from, to)`，照写进来的先后。
    skips: Vec<(usize, usize)>,
    /// 压缩、清空的那几行：第几行、换掉了前几行、是不是清空，照先后（[`crate::record::compact`]）。
    checkpoints: Vec<(usize, usize, bool)>,
    /// 带着环境说明的那几行（第一句话；头一轮撤掉了以后说的那一句另带一份）。
    contexts: Vec<usize>,
    /// 换模型、换思考强度的那几行（阶段 2 块四，[`crate::record::model`]、[`crate::record::effort`]）：重开会话照最后一条还原。
    settings: Vec<usize>,
    /// 头一行写的时候在最后带上的一格（会话的预设，[`tag`]）。
    tag: Option<Vec<u8>>,
}

/// 拼请求时照的那一次压缩、清空（[`Log::checkpoint`]）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checkpoint {
    /// 它在第几行。
    pub line: usize,
    /// 换掉了前几行。
    pub upto: usize,
    /// 是清空：什么都不出。
    pub clear: bool,
}

impl Log {
    /// 新建的空日志。
    pub(super) fn empty(file: File, base: Option<Base>) -> io::Result<Log> {
        Log::scanned(file, false, base)
    }

    /// 只在内存里的空日志（应急模式，[`crate::store::create_memory`]）：会话关了就没了。
    pub(super) fn memory() -> Log {
        Log {
            file: Backing::Memory(Mutex::new(Vec::new())),
            parent: None,
            skills: Mutex::new(None),
            index: Mutex::new(Index::default()),
        }
    }

    /// 打开已有的日志：扫一遍记下每一个完整的行（最后只写了一半的那一行截掉），认出跳过的几段。fork 子会话（`base`）先照父会话
    /// 日志的前几行记，自己的接在后面。
    pub(super) fn load(file: File, base: Option<Base>) -> io::Result<Log> {
        Log::scanned(file, true, base)
    }

    /// 只读地看已有的日志（别的进程可能开着、正在写）：同 [`Log::load`]，最后半行不截。
    pub(super) fn peek(file: File, base: Option<Base>) -> io::Result<Log> {
        Log::scanned(file, false, base)
    }

    fn scanned(file: File, cut: bool, base: Option<Base>) -> io::Result<Log> {
        let (mut lines, end, mut marked, mut contexts, mut settings) = scan(&file)?;
        if cut && file.metadata()?.len() > end {
            // 最后一行只写了一半：截掉。
            file.set_len(end)?;
        }
        let (parent, base, base_end) = match base {
            Some(b) => {
                let (head, head_end) =
                    fork::based(&b, (&mut lines, &mut marked, &mut contexts, &mut settings))?;
                (Some(b.file), head, head_end)
            }
            None => (None, 0, 0),
        };
        let log = Log {
            file: Backing::Disk(file),
            parent,
            skills: Mutex::new(None),
            index: Mutex::new(Index {
                lines,
                end,
                contexts,
                settings,
                base,
                base_end,
                ..Index::default()
            }),
        };
        let mut buf = Vec::new();
        for i in marked {
            log.read(i, &mut buf)?;
            log.marked(i, &buf);
        }
        Ok(log)
    }

    /// 只读地看日志的前 `upto` 行（中间坏了一行的会话，阶段 2 块二 T9）：不截、不认跳过的几段（不拼请求）。
    pub(super) fn view(file: File, upto: usize, base: Option<Base>) -> io::Result<Log> {
        let (mut lines, end, mut marked, mut contexts, mut settings) = scan(&file)?;
        let (parent, head, head_end) = match base {
            Some(b) => {
                let (head, head_end) =
                    fork::based(&b, (&mut lines, &mut marked, &mut contexts, &mut settings))?;
                (Some(b.file), head, head_end)
            }
            None => (None, 0, 0),
        };
        let end = lines
            .get(upto)
            .copied()
            .filter(|_| upto >= head)
            .unwrap_or(end);
        lines.truncate(upto.max(head));
        lines.shrink_to_fit();
        Ok(Log {
            file: Backing::Disk(file),
            parent,
            skills: Mutex::new(None),
            index: Mutex::new(Index {
                lines,
                end,
                base: head,
                base_end: head_end,
                ..Index::default()
            }),
        })
    }

    /// 前几行是父会话日志里的（fork 子会话，阶段 3 P1）：自己的从这一行起。
    pub fn base(&self) -> usize {
        self.index().base
    }

    /// 头一个读不懂的行（从 0 数）：从头顺着读一遍，每一行照 JSON 核一遍（[`crate::record::read::sound`]）。都读得懂的是
    /// `None`。一行一行读进同一块缓冲，读完就放（不留整份日志）。
    pub fn unsound(&self) -> io::Result<Option<usize>> {
        // 内存里的只有这个进程写的，不用核。
        let Backing::Disk(file) = &self.file else {
            return Ok(None);
        };
        let mut buf = Vec::new();
        let mut r = BufReader::with_capacity(64 * 1024, file);
        std::io::Seek::seek(&mut r, std::io::SeekFrom::Start(0))?;
        for i in self.base()..self.len() {
            let (_, len) = self.index().line(i);
            buf.clear();
            std::io::Read::read_to_end(
                &mut std::io::Read::take(&mut r, u64::from(len) + 1),
                &mut buf,
            )?;
            buf.pop();
            if !crate::record::read::sound(&buf) {
                return Ok(Some(i));
            }
            // 一行特别长的（大的命令输出）读完了不留着那一大块。
            if buf.capacity() > 256 * 1024 {
                buf = Vec::new();
            }
        }
        Ok(None)
    }

    fn index(&self) -> MutexGuard<'_, Index> {
        // 拿着锁的一方不会在锁里出错退出（只改几个数），中毒了照样接着用。
        self.index
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 几行。
    pub fn len(&self) -> usize {
        self.index().lines.len()
    }

    /// 一行都没有。
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 追加一条记录（一个 JSON 对象，不带换行），交回它是第几行（从 0 数）。
    pub fn append(&self, record: &[u8]) -> io::Result<usize> {
        let mut index = self.index();
        // 头一行要带的那一格：写不进的这一行没写成，留给下一行（2026-11-28 审计第 4 条）。
        let kept = index.tag.clone();
        let record = &*tag::spliced(&mut index.tag, record);
        let written = u32::try_from(record.len())
            .map_err(|_| io::Error::other("一条记录超过 4 GB"))
            .and_then(|len| {
                let end = index.end;
                self.file.append_whole(record, end, &mut index.torn)?;
                Ok(len)
            });
        let len = match written {
            Ok(len) => len,
            Err(e) => {
                index.tag = kept;
                return Err(e);
            }
        };
        let at = index.lines.len();
        let start = index.end;
        index.lines.push(start);
        index.end += u64::from(len) + 1;
        if CONTEXTS.iter().any(|c| record.starts_with(c)) {
            index.contexts.push(at);
        }
        if SETTINGS.iter().any(|s| record.starts_with(s)) {
            index.settings.push(at);
        }
        drop(index);
        if record.starts_with(COMPACT) {
            self.marked(at, record);
        }
        Ok(at)
    }

    /// 一个动作的几条记录一起追加（`/redo` 的撤回和重发的几句，2026-11-28 审计第 4 条补的 4b）：要么都写进去，要么一个字节都不留、
    /// 索引不动。交回头一条是第几行。几条拼成一份一次写（这几样不常有，多拷一份不要紧）。
    pub fn append_all(&self, records: &[Vec<u8>]) -> io::Result<usize> {
        if records.is_empty() {
            return Ok(self.len());
        }
        let mut index = self.index();
        let kept = index.tag.clone();
        let mut records: Vec<std::borrow::Cow<'_, [u8]>> =
            records.iter().map(|r| r.as_slice().into()).collect();
        let head = tag::spliced(&mut index.tag, &records[0]).into_owned();
        records[0] = head.into();
        let mut lens = Vec::with_capacity(records.len());
        for r in &records {
            lens.push(u32::try_from(r.len()).map_err(|_| io::Error::other("一条记录超过 4 GB"))?);
        }
        let joined = records.join(&b'\n');
        let end = index.end;
        if let Err(e) = self.file.append_whole(&joined, end, &mut index.torn) {
            index.tag = kept;
            return Err(e);
        }
        let first = index.lines.len();
        for (r, &len) in records.iter().zip(&lens) {
            let at = index.lines.len();
            let start = index.end;
            index.lines.push(start);
            index.end += u64::from(len) + 1;
            if CONTEXTS.iter().any(|c| r.starts_with(c)) {
                index.contexts.push(at);
            }
            if SETTINGS.iter().any(|s| r.starts_with(s)) {
                index.settings.push(at);
            }
        }
        drop(index);
        for (k, r) in records.iter().enumerate() {
            if r.starts_with(COMPACT) {
                self.marked(first + k, r);
            }
        }
        Ok(first)
    }

    /// 第 `at` 行是一条标记（[`crate::record::mark_of`]）：照它记下跳过的、不再跳过的几段，压缩、清空在哪。
    fn marked(&self, at: usize, line: &[u8]) {
        match crate::record::mark_of(line) {
            Some(Mark::Skip(skips)) => {
                for (from, to) in skips {
                    self.skip(from, to);
                }
            }
            Some(Mark::Unskip(skips)) => {
                for (from, to) in skips {
                    self.unskip(from, to);
                }
            }
            Some(Mark::Compact { upto, clear }) => {
                self.index().checkpoints.push((at, upto, clear));
            }
            None => {}
        }
    }

    /// 读第 `i` 行进 `buf`（长短照这一行；原来留着的字节不先清零，读满了盖掉，2026-11-28 帮手四十九）。
    pub fn read(&self, i: usize, buf: &mut Vec<u8>) -> io::Result<()> {
        let (start, len, own) = {
            let index = self.index();
            let (start, len) = index.line(i);
            (start, len, i >= index.base)
        };
        buf.truncate(len as usize);
        buf.resize(len as usize, 0);
        match (&self.parent, own) {
            (Some(parent), false) => parent.read_exact_at(buf, start),
            _ => self.file.read_at(buf, start),
        }
    }

    /// 拼请求时跳过 `[from, to)` 这几行（撤掉的一轮、退回的排队话）。
    pub fn skip(&self, from: usize, to: usize) {
        if from < to {
            self.index().skips.push((from, to));
        }
    }

    /// 恢复：`[from, to)` 这几行不再跳过（去掉最近记下的一样的那一段）。
    pub fn unskip(&self, from: usize, to: usize) {
        let mut index = self.index();
        if let Some(at) = index.skips.iter().rposition(|&s| s == (from, to)) {
            index.skips.remove(at);
        }
    }

    /// 拼请求时跳过的几段，照写进来的先后（拼一次请求照一份，两遍编的一样）。
    pub fn skips(&self) -> Vec<(usize, usize)> {
        self.index().skips.clone()
    }

    /// 前 `before` 行里最近一次还算数（那一行没被跳过）的压缩、清空：拼请求照它。没有的是 `None`。
    pub fn checkpoint(&self, before: usize) -> Option<Checkpoint> {
        let index = self.index();
        index
            .checkpoints
            .iter()
            .rev()
            .find(|&&(line, ..)| line < before && !index.skipped(line))
            .map(|&(line, upto, clear)| Checkpoint { line, upto, clear })
    }

    /// `[from, to)` 这几行里还算数的压缩、清空各几次（撤掉一轮时说撤掉了什么）。
    pub fn compactions_in(&self, from: usize, to: usize) -> (u64, u64) {
        let index = self.index();
        let mut counts = (0, 0);
        for &(line, _, clear) in &index.checkpoints {
            if (from..to).contains(&line) && !index.skipped(line) {
                if clear {
                    counts.1 += 1;
                } else {
                    counts.0 += 1;
                }
            }
        }
        counts
    }

    /// 前 `before` 行里最近一条还算数、带着环境说明的那一行。
    pub fn context_line(&self, before: usize) -> Option<usize> {
        let index = self.index();
        index
            .contexts
            .iter()
            .rev()
            .copied()
            .find(|&line| line < before && !index.skipped(line))
    }

    /// 最后一条还算数的换模型（`model`）、换思考强度（`effort`）的那一行（阶段 2 块四）：重开会话照它还原。没有的是 `None`。
    pub fn setting(&self, kind: &str) -> Option<usize> {
        self.last_mark(kind, true)
    }

    /// 种类是 `kind` 的设置里最后一条；`live` 的只认还算数的，不是的撤掉了的那几轮里的也算（循环的开关不跟着撤回走，阶段 3 P6）。
    pub fn last_mark(&self, kind: &str, live: bool) -> Option<usize> {
        let head = format!(r#"{{"k":"{kind}""#);
        let found: Vec<usize> = {
            let index = self.index();
            let all = index.settings.iter().rev().copied();
            all.filter(|&line| !live || !index.skipped(line)).collect()
        };
        let mut buf = Vec::new();
        (found.into_iter())
            .find(|&line| self.read(line, &mut buf).is_ok() && buf.starts_with(head.as_bytes()))
    }

    /// 第 `i` 行拼请求时跳过。
    pub fn skipped(&self, i: usize) -> bool {
        self.index().skipped(i)
    }

    /// 刷盘。会话平常不刷（2026-12-01 项目主人定：断电最多丢最近几十秒写的）；只有会话当中另记一条会让能力变少（或者从它换掉）
    /// 的预设时刷一次（`store/preset.rs`），迁移工具写完新日志、改名以前刷一次（`store/migrate.rs`）。
    pub fn sync(&self) -> io::Result<()> {
        #[cfg(test)]
        SYNCS.with(|n| n.set(n.get() + 1));
        match &self.file {
            Backing::Disk(file) => file.sync_data(),
            Backing::Memory(_) => Ok(()),
        }
    }

    /// 这个会话上一次量的技能指纹（[`crate::skills::watch`]）和照它列出来的那一份：回合开始照它看技能变没变，没变的不再找。
    pub fn skills_stamp(&self) -> MutexGuard<'_, Option<crate::skills::watch::Seen>> {
        self.skills
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 日志只在内存里（应急模式）。
    pub fn in_memory(&self) -> bool {
        matches!(self.file, Backing::Memory(_))
    }
}

impl Index {
    fn skipped(&self, i: usize) -> bool {
        self.skips.iter().any(|&(from, to)| (from..to).contains(&i))
    }

    /// 第 `i` 行从第几个字节起、多长（不带换行）。
    fn line(&self, i: usize) -> (u64, u32) {
        let start = self.lines[i];
        let next = match i + 1 == self.base {
            true => self.base_end,
            false => self.lines.get(i + 1).copied().unwrap_or(self.end),
        };
        (start, u32::try_from(next - start - 1).unwrap_or(u32::MAX))
    }
}

/// 标记的开头（[`crate::record::mark_of`] 认的几种）。
const MARKS: [&[u8]; 4] = [
    br#"{"k":"revert""#,
    br#"{"k":"withdraw""#,
    br#"{"k":"unrevert""#,
    COMPACT,
];
const COMPACT: &[u8] = br#"{"k":"compact""#;
/// 带着环境说明的那一句（`context` 写在 `k` 后面头一格），开回合时补的那几块（[`crate::prompt::opened_record`]）。
const CONTEXTS: [&[u8]; 2] = [br#"{"k":"user","context":"#, br#"{"k":"opened","context":"#];
/// 换模型、换思考强度、对方 agent 的会话编号（[`Log::setting`]；`acp` 是以前「把别的 agent 当模型」记的，这个功能 2026-12-05
/// 去掉了（RM-1），不再写；留在这里只为读旧日志：照设置行认，不当成别的记录编进请求）、
/// 会话定下的技能列表（阶段 3 的 P10，`prompt/pin.rs`）、循环开着没有（阶段 3 P6，[`crate::record::looped`]）、会话当中换的预设
/// （2026-11-30，`store/preset.rs`）。
const SETTINGS: [&[u8]; 6] = [
    br#"{"k":"model""#,
    br#"{"k":"effort""#,
    br#"{"k":"acp""#,
    br#"{"k":"skills""#,
    br#"{"k":"loop""#,
    br#"{"k":"preset""#,
];
/// 认开头要看几个字节。
const HEAD: usize = 24;

#[cfg(test)]
thread_local! {
    /// 测试数这条线程上刷了几次会话的日志、`meta.json`（全部功能的会话一次都不该有）。
    pub(super) static SYNCS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// 扫一遍日志得到的：每一行的位置和长度、最后一个换行之后的位置、标记的那几行、带着环境说明的那几行。
type Scanned = (Vec<u64>, u64, Vec<usize>, Vec<usize>, Vec<usize>);

/// 扫一遍日志，记下每一个完整的行。
fn scan(file: &File) -> io::Result<Scanned> {
    scan::scan_from(file, 0)
}
