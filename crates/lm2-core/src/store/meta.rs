//! `meta.json` 的读写（从 `store.rs` 挪出来；阶段 2 块二加了 `preview`、`turns`）。
//!
//! **怎么写**（2026-11-27 帮手五十六）：每个回合结束都在原来那个 `meta.json` 上原地盖写（[`put`]）：一次 `pwrite`，比原来短的照
//! 原来的长度补空格（读的时候顶层对象后面的空白不管），不写到旁边再改名。在 btrfs 上，改名会让同一个目录里下一次给日志刷盘
//! （`fdatasync`，日志原来每轮刷一次）多记一截目录的改动，本机量过一个回合多写盘约 17 kB；原地盖写不碰目录。还没有这个文件的（新建的会话）、盖写完
//! 超过一页（4 kB）的照旧写到旁边再改名。`meta.json` 只在一种时候刷盘：预设换成（或者换掉）会让能力变少的那一个的那一次写
//! （[`save`]，一般是建带预设的会话时那一次）。全部功能的会话一次都不刷。这一次保的不是对话的内容，是「少给了能力的会话断电以后
//! 不会变成全部功能」，2026-12-01 会话日志不再每轮刷盘时照旧留着。
//!
//! **断电以后读到什么**：原地盖写还没落盘的，读到的是上一次落了盘的那一份（旧的：最后几轮的更新时间、轮数，下一个回合结束就盖
//! 回来）。新建的会话的 `meta.json` 还没落盘的，可能是空的、半截的：再读一次（别的进程正在原地盖写的那一瞬间可能读到一半），还是
//! 读不懂的照日志补出来（[`recover`]），列会话、只读地看照它；补不出来的标题、派它的会话那几格照空的算。预设照日志里记的
//! （2026-11-28 帮手八十四，`store/preset.rs`）：记了的补出来就是对的，照常**打开**（拿锁接着说），补出来的那一份写回去（[`mend`]：
//! 不然每次列会话都要从头读一遍这个会话的日志）；日志里没记的（这一步以前建的会话、子会话）照旧报读不懂（[`load`] 交回
//! [`Recovered`]）：预设照空的算就是「全部功能」，原来带着预设、少给了工具的会话会变成什么工具都给。
//!
//! 带预设的会话记下预设的那一次 `meta.json` 照旧刷盘（日志里有了预设也还要）：建会话时先写的那一份 `meta.json` 是全部功能的，紧接着
//! 原地盖写成带预设的；不刷的话断电以后可能留下前一份（读得懂，照它就是全部功能），这时日志还一行都没写，没有可以对照的。

use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use lm2_json::{Reader, Writer};

use super::Meta;
use crate::presets::Chosen;

/// 原地盖写最多多大：一页以内的一次 `pwrite` 进程被杀也不会只写一半。
const PAGE: usize = 4096;

pub(super) fn read(path: &Path) -> io::Result<Meta> {
    let text = std::fs::read(path)?;
    let mut src = text.as_slice();
    let mut r = Reader::new(&mut src);
    let mut m = Meta::default();
    r.object(&mut |k, r| match k {
        "id" => r.string_into(&mut m.id),
        "title" => r.string_into(&mut m.title),
        "created" => r.u64().map(|v| m.created = v),
        "updated" => r.u64().map(|v| m.updated = v),
        "cwd" => r.string_into(&mut m.cwd),
        "model" => r.string_into(&mut m.model),
        "preview" => r.string_into(&mut m.preview),
        "turns" => r.u64().map(|v| m.turns = v),
        "parent" => r.string_into(&mut m.parent),
        "job" => r.string_into(&mut m.job),
        "depth" => r
            .u64()
            .map(|v| m.depth = u32::try_from(v).unwrap_or(u32::MAX)),
        "fork" => r.u64().map(|v| m.fork = Some(v)),
        "preset" => crate::presets::Chosen::read(r).map(|p| m.preset = p),
        _ => r.skip(),
    })
    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    Ok(m)
}

/// 读会话目录 `dir` 的 `meta.json`；读不懂（空的、半截的）的再读一次，还是不懂的照日志补出来。交回补没补（补出来的打不开，
/// 模块文档）。没有这个文件、读不了的照原样报。
pub(super) fn load(dir: &Path) -> io::Result<(Meta, Recovered)> {
    let path = dir.join("meta.json");
    match read(&path) {
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {}
        other => return other.map(|m| (m, Recovered::No)),
    }
    match read(&path) {
        Err(e) if e.kind() == io::ErrorKind::InvalidData => recover(dir),
        other => other.map(|m| (m, Recovered::No)),
    }
}

/// `meta.json` 是不是照日志补出来的。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Recovered {
    No,
    /// 补出来的，日志里记着预设：打得开。
    Known,
    /// 补出来的，日志里没记预设：打不开（模块文档）。
    Unknown,
}

/// 打开时（拿着锁）：补出来、日志里没记预设的报读不懂；记了的把补出来的写回去。
pub(super) fn usable(dir: &Path, m: &Meta, recovered: Recovered) -> io::Result<()> {
    match recovered {
        Recovered::No => Ok(()),
        Recovered::Known => {
            mend(dir, m);
            Ok(())
        }
        Recovered::Unknown => Err(io::Error::new(io::ErrorKind::InvalidData, "meta.json")),
    }
}

/// 列会话时读一个：补出来、记着预设的，这一刻没有进程开着它的写回去（开着它的进程自己会写）。
pub(super) fn listed(dir: &Path) -> io::Result<Meta> {
    let (m, recovered) = load(dir)?;
    if recovered == Recovered::Known
        && let Ok(Some(_lock)) = super::lock::now(dir)
    {
        mend(dir, &m);
    }
    Ok(m)
}

/// 补出来的写回去（写到旁边再改名、不刷盘）：写不进的不管，下一次再补。
fn mend(dir: &Path, m: &Meta) {
    if write(dir, m).is_err() {}
}

/// `meta.json` 里落了盘的预设：会话从磁盘上开的照读到的那一个，新建的是「全部功能」（还没写过的照它算）。
#[derive(Clone, Debug)]
pub(super) struct Saved {
    preset: Chosen,
    /// 日志里记着的预设（`store/preset.rs`）：主会话照 `meta.json` 起头，子会话不记（`None`）。
    pub(super) logged: Option<Chosen>,
    /// 测试数刷了几次。
    #[cfg(test)]
    pub(super) syncs: usize,
}

impl Saved {
    pub(super) fn of(m: &Meta) -> Saved {
        Saved {
            preset: m.preset.clone(),
            logged: m.parent.is_empty().then(|| m.preset.clone()),
            #[cfg(test)]
            syncs: 0,
        }
    }
}

/// 预设 `p` 比全部功能给得少（无功能；自己定义的里名单外照关、或者名单里关了哪一样）。和全部功能给得一样多的自定义预设断电丢了
/// 照「全部功能」补，不会多给，不用为它刷盘。
pub(super) fn restricts(p: &Chosen) -> bool {
    match p {
        Chosen::Full => false,
        Chosen::Bare => true,
        Chosen::Custom(pin) => !pin.unlisted || pin.features.values().any(|on| !on),
    }
}

/// 写 `meta.json`：原地盖写（[`put`]）。预设和落了盘的那一个不一样、两边有一个会让能力变少的，这一次刷盘（2026-11-28 帮手
/// 五十六：断电以后照日志补出来的预设只能是「全部功能」，带预设的会话那样就打不开了，[`load`]）；全部功能的会话一次都不刷。
pub(super) fn save(dir: &Path, m: &Meta, saved: &mut Saved) -> io::Result<()> {
    let sync = m.preset != saved.preset && (restricts(&m.preset) || restricts(&saved.preset));
    put(dir, &body(m)?, sync)?;
    if sync {
        #[cfg(test)]
        super::log::SYNCS.with(|n| n.set(n.get() + 1));
        saved.preset = m.preset.clone();
        #[cfg(test)]
        {
            saved.syncs += 1;
        }
    }
    Ok(())
}

/// 写到会话目录 `dir` 旁边再改名，不刷盘（新建的会话、迁移工具）。
pub(super) fn write(dir: &Path, m: &Meta) -> io::Result<()> {
    aside(dir, &body(m)?, false)
}

fn body(m: &Meta) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut w = Writer::new(&mut out);
    w.begin_object()?;
    for (k, v) in [("id", &m.id), ("title", &m.title)] {
        w.key(k)?;
        w.string(v)?;
    }
    for (k, v) in [("created", m.created), ("updated", m.updated)] {
        w.key(k)?;
        w.u64(v)?;
    }
    for (k, v) in [
        ("cwd", &m.cwd),
        ("model", &m.model),
        ("preview", &m.preview),
    ] {
        w.key(k)?;
        w.string(v)?;
    }
    w.key("turns")?;
    w.u64(m.turns)?;
    // 预设（阶段 3 P7）：全部功能的不写，这一步以前的 `meta.json` 一个字节不变。
    m.preset.write(&mut w)?;
    // 子会话才有的几格（阶段 3 P1）：主会话的 `meta.json` 一个字节不变。
    if !m.parent.is_empty() {
        for (k, v) in [("parent", &m.parent), ("job", &m.job)] {
            w.key(k)?;
            w.string(v)?;
        }
        w.key("depth")?;
        w.u64(u64::from(m.depth))?;
        if let Some(fork) = m.fork {
            w.key("fork")?;
            w.u64(fork)?;
        }
    }
    w.end_object()?;
    Ok(out)
}

/// 已经有 `meta.json`、盖写完不超过一页的原地盖写（比原来短的补空格）；别的写到旁边再改名。`sync` 的刷盘：原地盖写的刷这个文件
/// （`fsync`，连同它的目录项：新建会话时改名出来的这个文件和日志一样，靠文件系统在刷文件时把新建的目录项一起落盘）；写到旁边
/// 的刷临时文件、改名以后再刷目录。
fn put(dir: &Path, body: &[u8], sync: bool) -> io::Result<()> {
    match OpenOptions::new().write(true).open(dir.join("meta.json")) {
        Ok(file) => {
            let old = usize::try_from(file.metadata()?.len()).unwrap_or(usize::MAX);
            if body.len().max(old) <= PAGE {
                let mut padded = body.to_vec();
                padded.resize(body.len().max(old), b' ');
                if padded.len() > old {
                    // 变长的先在后面补够空格，再盖写前面：补到一半写不进的（文件大小上限这一类）文件还是原来那一份后面跟着几个
                    // 空格，读得懂；盖写前面时文件不再变长（2026-11-28 审计第 4 条一并查的）。
                    file.write_all_at(&vec![b' '; padded.len() - old], old as u64)?;
                }
                file.write_all_at(&padded, 0)?;
                return if sync { file.sync_all() } else { Ok(()) };
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    aside(dir, body, sync)
}

/// 写到旁边的 `meta.json.tmp` 再改名；`sync` 的改名前刷文件、改名后刷目录。
fn aside(dir: &Path, body: &[u8], sync: bool) -> io::Result<()> {
    let tmp = dir.join("meta.json.tmp");
    let mut f = crate::private::create(&tmp)?;
    f.write_all(body)?;
    if sync {
        f.sync_data()?;
    }
    drop(f);
    std::fs::rename(&tmp, dir.join("meta.json"))?;
    if sync {
        File::open(dir)?.sync_all()?;
    }
    Ok(())
}

/// 照日志补一份 `meta.json` 的内容：编号照目录名；工作目录、模型照第一句话前面的环境说明；第一句话的开头照第一条 `user`；轮数
/// 照收尾的 `end` 数；建的时间照锁文件（建会话时建、之后不写），更新的时间照日志最后改的时间；预设照日志里最后记的那一次
/// （`store/preset.rs`，没记的照「全部功能」算、交回 [`Recovered::Unknown`]）。标题、派它的会话那几格日志里没有，照空的算。
pub(super) fn recover(dir: &Path) -> io::Result<(Meta, Recovered)> {
    let ms = |t: io::Result<SystemTime>| {
        t.ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as u64)
    };
    let log = dir.join("log.jsonl");
    let file = File::open(&log)?;
    let mut m = Meta {
        id: dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        updated: ms(file.metadata().and_then(|x| x.modified())),
        ..Meta::default()
    };
    m.created = ms(std::fs::metadata(dir.join("lock")).and_then(|x| x.modified())).min(m.updated);
    let mut src = BufReader::new(file);
    let mut line = Vec::new();
    let mut first = true;
    let (mut preset, mut top) = (None, true);
    let mut from = String::new();
    loop {
        line.clear();
        if src.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if (std::mem::take(&mut top) || line.starts_with(super::preset::HEAD))
            && let Some(p) = super::preset::of_line(line.strip_suffix(b"\n").unwrap_or(&line))
        {
            preset = Some(p);
        }
        if line.starts_with(br#"{"k":"end""#) {
            m.turns += 1;
        } else if first && line.starts_with(br#"{"k":"user""#) {
            first = false;
            let (mut text, mut context) = (String::new(), String::new());
            let mut slice = line.as_slice();
            let read = Reader::new(&mut slice).object(&mut |k, r| match k {
                "text" => r.string_into(&mut text),
                "context" => r.string_into(&mut context),
                "from" => r.string_into(&mut from),
                _ => r.skip(),
            });
            if read.is_ok() {
                m.preview = super::preview(&text);
                m.cwd = between(&context, " cwd=\"", "\"/>").to_owned();
                let provider = between(&context, "<model provider=\"", "\" name=\"");
                let name = between(&context, "\" name=\"", "\" effort=\"");
                if !provider.is_empty() && !name.is_empty() {
                    m.model = format!("{provider}/{name}");
                }
            }
        }
    }
    let known = match preset {
        Some(p) => {
            m.preset = p;
            Recovered::Known
        }
        // 子代理的会话头一句是派它的会话交的（`record::user_from` 的 `from`，帮手六十八 B-1）：照它补 `parent`，列会话时不当主会话
        // 列、删父会话时跟着删。记着预设的是主会话（子会话不记），头一句是别的会话发来的话（`peers.rs` 也用 `user_from`）也不当成
        // 子会话；这一步以前建的主会话头一句正好是别的会话发来的，补出来会当成子会话、不列（本来也打不开）。
        None => {
            m.parent = from;
            Recovered::Unknown
        }
    };
    Ok((m, known))
}

/// `text` 里 `from` 之后、`to` 之前的那一段；没有的是空的。
fn between<'a>(text: &'a str, from: &str, to: &str) -> &'a str {
    text.split_once(from)
        .and_then(|(_, rest)| rest.split_once(to))
        .map_or("", |(v, _)| v)
}
