//! 会话目录里的 `meta.json`，和列磁盘上的会话。属于 core 层。
//!
//! 键名和旧版的一样，不认识的格重写时原样放回去。日志是正本，`meta.json` 只是让列会话时不用读日志：缺了、读不懂的照日志补。补出来的不写回去，
//! 下一个回合结束时本来就整份重写。

use crate::base::split::{boot, lean, left};
use std::fs;
use std::io::{Error, ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use crate::base::disk::{self, Out};
use crate::base::opt::split;
use crate::base::split::apart;
use crate::base::{ev, fmt, fsx, json, sys};

use super::api::Enc;
use super::door::{self, State};
use super::log::{self, Cost, Log, Paid};
use super::opt;
use super::peers::fits;
use super::recent;
use super::tools::{Arg::{N, S}, fill, join};

/// 会话用的预设写在 `meta.json`、日志头一行里的那一格，写法和旧版的一样。
pub const PRESET: &str = apart!("cold", ",\"preset\":");

/// 人在会话里设的上下文窗口写在 `meta.json` 的这一格；旧版不认识，在那边说过一轮就没有了。
pub const WINDOW: &str = "context_window";
/// 能设多大：再小，系统提示和工具说明就占掉一大半。
pub const WINDOWS: core::ops::RangeInclusive<u64> = 8_000..=100_000_000;

/// 磁盘上的一个会话。
#[derive(Default)]
pub struct Meta {
    pub id: String,
    pub cwd: String,
    /// 标题：第一句话的开头。人起了名字（`/rename`）的，名字写在它前面，隔一个换行（见 [`shown`]）；列出来的只有要显示的那一段。两格都没有字的是空的。
    pub title: String,
    /// 最后有过动静的时刻（毫秒）：人说了一句，或者一轮自己结束了。只看过的、停下的、改了名字和设置的不算；正看着哪个另外记，见 [`recent`]。
    pub updated: u64,
    /// 在哪里开着，有没有事在运行。只有列出来的（[`Listing`]）才看。
    pub live: Live,
    /// 挂着 `schedule_wakeup`、`/loop`，过一会儿自己会跑。
    pub wakes: bool,
    /// 旧版派给子代理的：这一次运行里没有打开的不列。
    pub sub: bool,
    /// `rest` 最前面这么多个字节是用的预设（从 [`PRESET`] 起，见 [`super::preset::off`]）；没有的是 0。
    pub cut: u32,
    /// 原样写回去的几格，每格前面带着逗号：预设、派它的是谁、人设的窗口、不认识的。
    pub rest: String,
    /// 人在会话里设的上下文窗口（[`WINDOW`]），没有的、不像话的是 0。
    pub window: u32,
    /// 用掉了多少；没有记着的（这一版以前的、在旧版里说过话的）是空的，打开它说一轮就有了。
    pub paid: Paid,
    /// 别的进程正在做的那一轮，是从几时说的一句话开始的（秒，填在空着的四个字节里，不变大）；没有在做的、没有找到的是 0。要读日志，
    /// [`Listing::later`] 说了要才看。
    pub since: u32,
    /// 上一轮在后台做完了，人还没有打开看过：1 是做完，2 是出错停下，0 是没有。写在 `meta.json` 的 `unseen` 里，关了窗口也还在。
    pub unseen: u8,
}

/// 列会话的那一刻，一个会话在哪里开着、有没有事在运行。
#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(any(test, feature = "testing"), derive(Debug))]
pub enum Live {
    #[default]
    Closed,
    /// 这个进程里开着，空闲、有事在运行（见 [`super::Core::works`]）。
    Idle,
    Busy,
    /// 别的进程开着，空闲、有事在运行。
    Elsewhere,
    BusyElsewhere,
    /// 没有开着，上次退出时有一轮没有做完，打开就接着做。
    Halted,
}

impl Meta {
    /// 派它的会话；不是子代理的是 `None`。
    #[lean]
    pub fn parent(&self) -> Option<String> {
        json::get(&join(&["{\"k\":0", self.rest.get(self.cut as usize..)?, "}"]), &["parent"])?.as_str_raw().filter(|p| !p.is_empty()).map(String::from)
    }

    /// 从派它的会话分出来的：前面的对话是那边日志的头几个字节，那边的编号。旧版记的是第几行（`"fork":5`），不认。
    #[cold]
    pub fn fork(&self) -> Option<(u64, String)> {
        let n = json::root(&join(&["{\"k\":0", self.rest.get(self.cut as usize..)?, "}"]))?.child("fork")?.child("bytes")?.as_u64()?;
        Some((n, self.parent().filter(|p| fmt::is_uuid(p))?))
    }
}

/// `dir` 里的会话，和它的日志这时候的样子；没有日志的不是会话。`meta.json` 没有、读不懂的，时刻照日志的修改时间，别的都是空的。
/// `ended`：断在一轮里的，时刻要不要照日志最后改动的时候；用不到时刻、内存里有的不用看。
#[cold]
#[inline(never)]
pub fn read(dir: &Path, ended: bool) -> Option<(Meta, fsx::Stamp)> {
    let log = fsx::stat(&dir.join("log.jsonl")).ok()?;
    let mut m = Meta { updated: log.ms(), ..Meta::default() };
    let text = std::fs::read_to_string(dir.join("meta.json")).unwrap_or_default();
    if let Some(root) = json::root(&text) {
        root.fields(&mut #[cold] |k, v| match k {
            "cwd" => {
                v.unescape_into(&mut m.cwd);
            }
            "title" | "preview" => {
                let mut said = String::new();
                v.unescape_into(&mut said);
                let said = said.replace('\n', " ");
                m.title = if k == "preview" { join(&[&m.title, &said]) } else { titled(&said, &m.title) };
            }
            "updated" => m.updated = v.as_u64().unwrap_or(m.updated),
            "preset" => {
                m.rest = join(&[PRESET, v.0, &m.rest]);
                m.cut = (PRESET.len() + v.0.len()) as u32;
            }
            "spent" => m.paid = paid(v),
            "halted" => {
                // 停下以后日志又长了、短了的，是接着做过、说过话了，不算。
                if v.as_u64() == Some(log.size) {
                    m.live = Live::Halted;
                }
            }
            "unseen" => m.unseen = v.as_u64().unwrap_or(0).min(2) as u8,
            "id" | "created" | "model" | "turns" => {}
            _ => {
                m.sub |= k == "parent" && v.as_str_raw().is_some_and(|p| !p.is_empty());
                if k == WINDOW {
                    m.window = v.as_u64().filter(|n| WINDOWS.contains(n)).unwrap_or(0) as u32;
                }
                m.rest += &join(&[",\"", k, "\":", v.0]);
            }
        });
    }
    // 人说了一句，要到这一轮结束才重写 `meta.json`：没有等到（被杀了、断电了）、还没有等到（别的窗口里正在做）的，它最后有过动静是在日志最后改动的时候。
    if ended && fsx::stat(&dir.join("meta.json")).is_ok_and(#[cold] |s| log.ms() > s.ms()) && open_ended(&dir.join("log.jsonl"), log.size) {
        m.updated = m.updated.max(log.ms());
    }
    Some((m, log))
}

/// `size` 个字节的日志，最后一轮没有写下结束。只看末尾 4 kB，不管日志多大；结束行、改设置的几行都很短，更长的一行是一轮里面的。
#[cold]
#[inline(never)]
fn open_ended(path: &Path, size: u64) -> bool {
    let mut buf = [0; 4096];
    let from = size.saturating_sub(buf.len() as u64);
    let n = fs::File::open(path).and_then(#[cold] |mut f| f.seek(SeekFrom::Start(from)).and_then(#[cold] |_| f.read(&mut buf))).unwrap_or(0);
    // 末尾半行没有写完的，也是断在一轮里面。
    let Some(mut rest) = buf[..n].strip_suffix(b"\n") else { return n > 0 };
    loop {
        let at = rest.iter().rposition(#[cold] |b| *b == b'\n');
        let line = &rest[at.map_or(0, #[cold] |i| i + 1)..];
        if at.is_none() && from > 0 || kind(line, "user") || kind(line, "assistant") || kind(line, "tool") {
            return true;
        }
        let Some(i) = at.filter(#[cold] |_| !kind(line, "end")) else { return false };
        rest = &rest[..i];
    }
}

/// 日志的这一行是不是 `k` 这一种。
#[cold]
fn kind(line: &[u8], k: &str) -> bool {
    line.strip_prefix(b"{\"k\":\"").and_then(#[cold] |l| l.strip_prefix(k.as_bytes())).is_some_and(#[cold] |l| l.first() == Some(&b'"'))
}

/// `spent` 那一格。有一样不像话的整格不算，以后从头加。
#[cold]
#[inline(never)]
fn paid(v: json::Raw) -> Paid {
    let n = #[cold] |key| v.child(key).and_then(json::Raw::as_u64);
    let Some((rows, tokens)) = n("rows").and_then(#[cold] |r| u32::try_from(r).ok()).zip(n("tokens")) else { return Paid::default() };
    let (mut cost, all, mut at) = (Vec::new(), v.child("cost"), 1);
    while let Some((_, x, next)) = all.and_then(#[cold] |c| c.item(at)) {
        let unit = x.child("currency").map_or(Some([0; 3]), #[cold] |u| u.as_str_raw()?.as_bytes().try_into().ok());
        let one = x.child("n").and_then(json::Raw::as_u64).zip(unit).filter(#[cold] |c| c.1 == [0; 3] || c.1.iter().all(u8::is_ascii_uppercase));
        let Some((n, unit)) = one else { return Paid::default() };
        cost.push(Cost { n, unit });
        at = next;
    }
    Paid { rows, tokens, cost }
}

/// 整份的字，键的先后也和旧版的一样。`updated`、`title` 同 [`Meta`] 的；`rest` 是别的几格，预设在最前面，再是读来的 [`Meta::rest`]。
#[optimize(size)]
pub fn text(id: &str, cwd: &Path, model: &str, title: &str, updated: u64, log: &Log, rest: &str) -> Vec<u8> {
    let turns = log.entries()[log.own()..].iter().filter(|e| e.kind == log::END).count() as u64;
    let form = "{\"id\":\"@\",\"title\":\"@\",\"created\":%,\"updated\":%,\"cwd\":\"@\",\"model\":\"@\",\"preview\":\"@\",\"turns\":%%}\n";
    let (name, said) = split(title, '\n').unwrap_or(("", title));
    let args = [S(id), S(name), N(fmt::uuid_ms(id)), N(updated), S(&cwd.to_string_lossy()), S(model), S(said), N(turns), S(rest)];
    fill(form, &args).into_bytes()
}

/// `title`（见 [`Meta::title`]）换一个名字；空的是不要名字了。
#[cold]
#[inline(never)]
pub fn titled(name: &str, title: &str) -> String {
    let said = split(title, '\n').map_or(title, |t| t.1);
    if name.is_empty() { said.into() } else { join(&[name, "\n", said]) }
}

/// `title`（见 [`Meta::title`]）里要显示的那一段：名字，没有起的是第一句话的开头。
#[cold]
pub fn shown(title: &str) -> &str {
    split(title, '\n').map_or(title, |t| t.0)
}

/// 一句话的开头，拿来当标题。平常一个会话只有头一句用到，那时刚读完技能的列表，起来时走的那一段还没有放掉。
#[boot("turn")]
#[inline(never)]
pub fn title(said: &str) -> String {
    said.trim().lines().next().unwrap_or("").chars().take(opt::TITLE_CHARS.get() as usize).collect()
}

/// 照日志补出来的标题；人还没说过话（或者都撤掉了）的是空的。
#[lean]
pub fn heading(log: &Log, io: &mut [u8]) -> String {
    let mut raw = Vec::new();
    log.first_said().map(|(i, key)| log.value(i, key, io, &mut raw));
    title(&json::into_string(raw).unwrap_or_default())
}

/// `root` 下面会话 `id` 派出去的子代理，它们再派的：各在哪个目录，派的在被派的前面。照每个会话的 `meta.json` 认，目录只看一遍。
#[lean]
fn family(root: &Path, id: &str) -> Vec<PathBuf> {
    let mut subs: Vec<(PathBuf, String)> = Vec::new();
    // 自己不算：手改成互相派的，会绕回来。
    for e in fs::read_dir(root).into_iter().flatten().flatten() {
        if e.file_name() != id
            && let Some(up) = read(&e.path(), false).and_then(#[cold] |(m, _)| m.parent())
        {
            subs.push((e.path(), up));
        }
    }
    let (mut out, mut from, mut k) = (Vec::new(), id.to_owned(), 0);
    loop {
        // 找到的从表里拿掉：手改成互相派的也停得下来。
        while let Some(at) = subs.iter().position(|x| x.1 == from) {
            out.push(subs.swap_remove(at).0);
        }
        let Some(next): Option<&PathBuf> = out.get(k) else { return out };
        from = next.file_name().unwrap_or_default().to_string_lossy().into_owned();
        k += 1;
    }
}

/// 锁上 `dir` 里的日志，拿着交回的那一份就锁着；`held` 是这个进程里开着的几份，锁本来就在它们手里。别处开着的报 `WouldBlock`，
/// 没有日志的不用锁。
#[lean]
fn seize(dir: &Path, held: &[Arc<Out>]) -> Result<Option<fs::File>, Error> {
    // 它不看这边的锁：这个进程里开着的，它也可能开着。
    door::older(dir)?;
    let log = dir.join("log.jsonl");
    match fsx::stat(&log) {
        // 开着的时候文件被换成了别的，手里那把锁管不着它。
        Ok(now) if !held.iter().any(#[cold] |o| fsx::fstat(&o.file).is_ok_and(#[cold] |s| s.same_file(&now))) => {
            let file = fsx::open_to_lock(&log)?;
            #[cfg(any(test, feature = "testing"))]
            fsx::let_go(&file);
            fsx::lock(&file)?;
            // 锁上以前别处刚好删了、换了它。
            if !fsx::fstat(&file)?.same_file(&fsx::stat(&log)?) {
                return Err(ErrorKind::WouldBlock.into());
            }
            Ok(Some(file))
        }
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(None),
    }
}

/// 删掉目录 `dir` 里的会话，连同它派出去的子代理的会话，交回有没有留下别的文件（目录也就还在）。`held` 是这个进程里开着它们的日志，
/// 锁在这几份手里；没有开着的在这里锁。有一个别处开着，就一个字节都不动，报 `WouldBlock`。
///
/// 里面的先删：删到一半出错的，派它的还在，下次照样找得到剩下的。
#[lean]
pub fn erase(dir: &Path, held: Vec<Arc<Out>>) -> Result<bool, Error> {
    let _lock = seize(dir, &held)?;
    let subs = match (dir.parent(), dir.file_name()) {
        (Some(root), Some(id)) => family(root, &id.to_string_lossy()),
        _ => Vec::new(),
    };
    // 先都看一遍。不一直锁着：派过几百个的，文件描述符不够用。
    for sub in &subs {
        seize(sub, &held)?;
    }
    // 子代理的本来就没有记着，不能当成是「还有几个」里的一个。
    let own = !read(dir, false).is_some_and(#[cold] |(m, _)| m.sub);
    let mut kept = false;
    for sub in subs.iter().rev() {
        let _lock = seize(sub, &held)?;
        kept |= wipe(sub)?;
    }
    kept |= wipe(dir)?;
    if let (Some(root), Some(id), true) = (dir.parent(), dir.file_name(), own) {
        recent::forget(root, &id.to_string_lossy(), true);
        left();
    }
    Ok(kept)
}

/// `name` 是不是照 `pat` 起的：`#` 是几个数字，`~` 是几个十六进制的数字，至少一个，别的照写。
#[lean]
fn like(name: &str, pat: &str) -> bool {
    let mut n = name.as_bytes();
    for p in pat.bytes() {
        let k = match p {
            b'#' => n.iter().take_while(#[cold] |c| c.is_ascii_digit()).count(),
            b'~' => n.iter().take_while(#[cold] |c| c.is_ascii_hexdigit()).count(),
            _ => (n.first() == Some(&p)) as usize,
        };
        if k == 0 {
            return false;
        }
        n = &n[k..];
    }
    n.is_empty()
}

/// 收件目录里的一封信；旧版的名字是另一种（时刻、随机数、进程号），没有写完的前面多一个点、后面多 `.tmp`，交不出去的另记一个文件。
#[cold]
fn letter(name: &str) -> bool {
    let n = name.strip_prefix('.').and_then(#[cold] |n| n.strip_suffix(".tmp")).unwrap_or(name);
    door::stamp(name).is_some() || n == "handover.refused" || name.strip_prefix('.').unwrap_or(name) == door::STOPPED || n.find('-') == Some(16) && n[17..].find('-') == Some(8) && like(n, "~-~-#.json")
}

/// 会话的目录里，和里面的几个目录里，哪些是程序自己写的，照删的先后。`attachments` 放会话里的命令存下的图片，旧版放贴进来的，名字什么样的都有。
#[cold]
fn ours(at: &str, n: &str) -> bool {
    match at {
        "jobs" => like(n, "j#.out") || like(n, "j#.cleared"),
        "attachments" => true,
        // 2026.11 以前分成几段的日志，转换以后还留着。
        "" => matches!(n, "lock" | "busy" | "summary.json" | "log.jsonl.migrating") || n.len() == 18 && like(n, "#.jsonl"),
        _ => letter(n),
    }
}

/// 删掉 `dir` 里认得的几个文件，已经锁上了。交回有没有留下别的。
///
/// 日志最后删：有它才算一个会话，所以断在哪一步，会话要么还读得全，要么已经不在了。只删认得的几个文件，不递归：AI 的命令拿得到这个目录，
/// 里面可能有别的东西。
#[lean]
fn wipe(dir: &Path) -> Result<bool, Error> {
    for at in ["jobs", door::INBOX, "inbox.bad", "attachments", ""] {
        let sub = dir.join(at);
        // 指向别处的链接不进去。
        if !fsx::is_dir(&sub) {
            continue;
        }
        for name in fsx::names(&sub)? {
            let path = sub.join(&name);
            if ours(at, &name) && !fsx::is_dir(&path) {
                fsx::unlink(&path, false)?;
            }
        }
        // 里面还有别的，留着；会话自己的目录最后才删。
        if !at.is_empty() {
            let _ = fsx::unlink(&sub, true);
        }
    }
    for name in ["sock", "meta.json", "meta.json.tmp", "log.jsonl"] {
        fsx::unlink(&dir.join(name), false)?;
    }
    Ok(fsx::unlink(dir, true).is_err())
}

/// `root` 下面叫 `id` 的会话，和它的日志这时候的样子；`ended` 见 [`read`]。
#[cold]
#[inline(never)]
fn one(root: &Path, id: String, ended: bool) -> Option<(Meta, fsx::Stamp)> {
    let (mut m, log) = read(&root.join(&id), ended)?;
    m.title.truncate(shown(&m.title).len());
    // 原样留着的几格用不到。
    (m.id, m.rest) = (id, String::new());
    Some((m, log))
}

/// `root` 下面的会话，一个个交给 `f`。
#[cold]
#[inline(never)]
fn each(root: &Path, f: &mut dyn FnMut(Meta, fsx::Stamp)) {
    for e in fs::read_dir(root).into_iter().flatten().flatten() {
        if let Some((m, log)) = e.file_name().into_string().ok().and_then(#[cold] |id| one(root, id, true)) {
            f(m, log);
        }
    }
}

/// 旧版分段存的日志，头一段的文件名。
pub const FIRST: &str = "000000000001.jsonl";

/// 人写的 `to` 说的是 `root` 下面的哪些会话，规矩见 [`fits`]：至多找两个，有第二个就是说得不清楚。日志没有了的（删过、留着别的文件）不算；
/// 是旧版分段存的、没有权限读的也交回：为什么打不开，由打开它的说，和写全了编号的一样。
/// 只看目录里的名字，几千个也不一个个读。
#[lean]
pub fn named(root: &Path, to: &str) -> [Option<String>; 2] {
    let there = #[cold] |dir: &Path, file| !fsx::stat(&dir.join(file)).is_err_and(#[cold] |e| e.kind() == std::io::ErrorKind::NotFound);
    let mut found = [None, None];
    for e in fs::read_dir(root).into_iter().flatten().flatten() {
        if let Ok(id) = e.file_name().into_string()
            && fits(&id, to)
            && fmt::is_uuid(&id)
            && (there(&e.path(), "log.jsonl") || there(&e.path(), FIRST))
        {
            found = [Some(id), found[0].take()];
            if found[1].is_some() {
                break;
            }
        }
    }
    found
}

/// `root` 下面最近使用过的会话的编号，也就是人正看着、最后看着的，或者以后又有过动静的那一个（见 [`recent`]）；没有记着的，照每一个最后有过动静的时刻。
/// 派给子代理的不算；名字不是编号的（人拷出来的一份）、日志是空的（断电以后剩下的）打不开，也不算。
#[cold]
#[inline(never)]
pub fn last(root: &Path) -> Option<String> {
    let fits = #[cold] |m: &Meta, log: &fsx::Stamp| !m.sub && fmt::is_uuid(&m.id) && log.size > 0;
    let noted = recent::first(root, &mut #[cold] |id| one(root, id.into(), true).is_some_and(#[cold] |(m, log)| fits(&m, &log)));
    if noted.is_some() {
        return noted;
    }
    let mut last = Meta::default();
    each(root, &mut #[cold] |mut m, log| {
        // 刚说完、正要退出的，新的时刻可能还没有写进 `meta.json`，日志里已经有那一回合了。别的不看日志的时刻：拷贝一次就全变了。
        if log.ms() > m.updated.max(last.updated) && door::leaving(&root.join(&m.id)) {
            m.updated = log.ms();
        }
        let later = m.updated > last.updated || m.updated == last.updated && m.id > last.id;
        if later && fits(&m, &log) {
            last = m;
        }
    });
    Some(last.id).filter(|id| !id.is_empty())
}

/// 这个进程里开着的一个会话：编号，最后有过动静的时刻，标题是不是照内存里的写。照内存的不用去日志里找：刚说了头一句的，`meta.json` 还没有写。
pub type Own = (String, u64, bool);

/// 在另一个线程里列着的会话（ACP 的 `session/list`）：会话多、硬盘慢的时候要读好一阵子，事件循环不等。
pub struct Listing {
    root: PathBuf,
    /// 这个进程里开着的几个：它们怎么样不用去问，盘上写着的时刻可能是旧的。
    mine: Vec<Own>,
    /// 只要最近的几个，和开着的几个，见 [`few`]。
    most: usize,
    /// 看不看 [`Meta::since`]。
    since: bool,
    found: Mutex<Option<Vec<Meta>>>,
}

impl Listing {
    /// 开始列 `root` 下面的会话，`mine` 是这个进程里开着的。列好了会叫醒事件循环（[`ev::LANDED`]）。
    pub fn start(root: PathBuf, mine: Vec<Own>) -> Arc<Listing> {
        let l = Arc::new(Listing { root, mine, most: usize::MAX, since: false, found: Mutex::new(None) });
        Listing::go(l.clone());
        l
    }

    #[cold]
    fn go(l: Arc<Listing>) {
        let l = Arc::into_raw(l).cast_mut().cast();
        if !sys::thread(run, l, 256 * 1024) {
            // 起不了线程：就地列。
            run(l);
        }
    }

    /// 同上，排在前面的都写完了才开始列；只要最近的 `most` 个，和开着的几个。
    #[cold]
    #[inline(never)]
    pub fn later(root: PathBuf, mine: Vec<Own>, most: usize, since: bool) -> Arc<Listing> {
        let l = Arc::new(Listing { root, mine, most, since, found: Mutex::new(None) });
        let one = l.clone();
        disk::task(Box::new(#[cold] move || Listing::go(one)));
        l
    }

    /// 列好了的取走，近的在前；还没好的是 `None`。
    pub fn take(&self) -> Option<Vec<Meta>> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// 全部会话，连同在哪里开着。
#[lean]
fn every(l: &Listing, old: &recent::Recent) -> Vec<Meta> {
    let (mut round, mut found) = (Round::new(&l.root, &l.mine), Vec::new());
    while let Some(m) = round.next() {
        found.push(m);
    }
    round.order(old);
    found
}

/// 记着的不够的时候，全部列一遍，近的在前的几个。另起一个函数：侧边栏每一轮都走 `run`，平常不用载入它。
#[lean]
fn nearest(l: &Listing, old: &recent::Recent) -> Vec<String> {
    let mut out = Vec::new();
    for id in Round::new(&l.root, &l.mine).order(old).iter().take(l.most * 2) {
        out.push(fmt::unpack(id));
    }
    out
}

#[cold]
#[inline(never)]
extern "C" fn run(mine: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    // SAFETY: [`Listing::start`] 交来的那一份，只收这一次。
    let l = unsafe { Arc::from_raw(mine.cast_const().cast::<Listing>()) };
    let old = recent::load(&l.root);
    let mut found = if l.most == usize::MAX {
        every(&l, &old)
    } else {
        let mut found = few(&l.root, &l.mine, &old.ids, l.most);
        // 记着的不够，还有别的没有记着：全部列一遍，定下先后，再读那几个。读过的都放掉了才读，堆不会一直大着。
        if found.len() < l.most && old.more {
            drop(found);
            found = few(&l.root, &l.mine, &nearest(&l, &old), l.most);
        }
        for m in &mut found {
            if state(&l.root, &l.mine, m) && l.since {
                since(&l.root, m);
            }
        }
        found
    };
    for (id, at, titled) in &l.mine {
        if !found.iter().any(#[cold] |m| m.id == *id)
            && let Some((mut m, _)) = one(&l.root, id.clone(), false)
        {
            if !titled {
                name(&l.root, &mut m);
                left();
            }
            m.updated = *at;
            found.push(m);
        }
    }
    sort(&mut found);
    *l.found.lock().unwrap_or_else(PoisonError::into_inner) = Some(found);
    ev::poke();
    core::ptr::null_mut()
}

/// 编号的 16 个字节，见 [`fmt::pack`]。
pub type Uid = [u8; 16];

/// 列会话时要读的一段。全部会话的先后在头一次定下，以后不动；`meta.json` 看到哪里读到哪里，一次几十个。
pub enum Ask {
    /// 先后，和这个会话前面、后面各这么多个；没有它的从头起。先后照记着的（[`recent`]）；没有记着的、不知道一共有几个的，全部读一遍。
    Near(String, usize),
    /// 这几个。
    These(Vec<Uid>),
    /// 全部读一遍：合这个函数的（标题是空的也问），读到就交，攒一阵交一次；最后（[`Page::last`]）交全部的先后。
    All(Fits),
}

/// 要不要这一个：函数，和它照着看的字。不用闭包：每多一种，平常也占着的指针表就长一截。
pub struct Fits(pub fn(&Meta, &str) -> bool, pub String);

/// [`Ask::All`] 攒到这么多个、隔了这么多毫秒，交一次：平常几十毫秒就读完了，一次交齐。
const HEAP: usize = 256;
const HEAP_MS: u64 = 100;

/// 读到的一段。
#[derive(Default)]
pub struct Page {
    /// 会话的编号，近的在前。只有问先后的才有；还没有读到的里面，可能有打不开的。
    pub ids: Vec<Uid>,
    /// 还有几个没有记着。
    pub beyond: usize,
    /// 全部读完了，`ids` 是全部的（[`Ask::All`]）。
    pub last: bool,
    /// 要的那几个，照先后；没有了的、没有标题的、子代理的不在内。
    pub metas: Vec<Meta>,
}

/// 在另一个线程里读着的一段。不要了的放掉就是，没有人取；[`Ask::All`] 的当场就不读了，[`Ask::Near`] 要全部读一遍的，读完照样把先后记下来。
pub struct Asked {
    root: PathBuf,
    /// 同 [`Listing`] 的。
    mine: Vec<Own>,
    what: Ask,
    found: Mutex<Option<Page>>,
}

impl Asked {
    /// 排在前面的都写完了才开始读，读好了会叫醒事件循环（[`ev::LANDED`]）。
    #[lean]
    pub fn later(root: PathBuf, mine: Vec<Own>, what: Ask) -> Arc<Asked> {
        let a = Arc::new(Asked { root, mine, what, found: Mutex::new(None) });
        let one = a.clone();
        disk::task(Box::new(#[cold] move || {
            let one = Arc::into_raw(one).cast_mut().cast();
            if !sys::thread(turn, one, 256 * 1024) {
                turn(one);
            }
        }));
        a
    }

    /// 要的是不是先后和其中的一段（[`Ask::Near`]）。
    #[cold]
    pub fn near(&self) -> bool {
        matches!(self.what, Ask::Near(..))
    }

    /// 要的是哪几个（[`Ask::These`]）。
    #[cold]
    pub fn these(&self) -> &[Uid] {
        if let Ask::These(ids) = &self.what { ids } else { &[] }
    }

    /// 读好了的取走，还没好的是 `None`。
    #[lean]
    pub fn take(&self) -> Option<Page> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    /// 就在这个线程里读。
    #[cfg(test)]
    pub fn at_once(root: PathBuf, what: Ask) -> Page {
        Asked { root, mine: Vec::new(), what, found: Mutex::new(None) }.read(None)
    }

    /// `me` 是这个线程拿着的那一份：只剩它了，就没有人要了。
    #[lean]
    fn read(&self, me: Option<&Arc<Asked>>) -> Page {
        let (at, most) = match &self.what {
            Ask::These(ids) => {
                let mut metas = Vec::new();
                for id in ids.iter().map(fmt::unpack) {
                    match self.one(&id) {
                        Some(m) => metas.push(m),
                        None => self.lost(&id),
                    }
                }
                return Page { metas, ..Page::default() };
            }
            Ask::Near(id, n) => (fmt::pack(id), *n),
            Ask::All(fits) => return self.sift(fits, me),
        };
        let old = recent::load(&self.root);
        let (mut ids, mut beyond) = (Vec::<Uid>::new(), old.beyond().unwrap_or(0));
        // 不知道还有几个的，数不出一共几个。
        if old.beyond().is_none() {
            ids = Round::new(&self.root, &self.mine).order(&old);
        } else {
            for id in old.ids.iter().filter_map(#[cold] |id| fmt::pack(id)) {
                // 人改过的、写坏了的，可能写了两遍。
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        // 这个窗口里开着的，可能没有记下来，放在末尾。没有说过话的不算。
        for (id, ..) in &self.mine {
            if let Some(uid) = fmt::pack(id)
                && !ids.contains(&uid)
                && self.one(id).is_some()
            {
                ids.push(uid);
                // 它原来算在没有记着的里面。
                beyond = beyond.saturating_sub(1);
            }
        }
        let i = ids.iter().position(#[cold] |x| at == Some(*x)).unwrap_or(0);
        let (from, most) = (i.saturating_sub(most), i.min(most) + 2 * most);
        let mut metas = Vec::new();
        while metas.len() < most.min(ids.len() - from) {
            let at = from + metas.len();
            let id = fmt::unpack(&ids[at]);
            match self.one(&id) {
                Some(m) => metas.push(m),
                None => {
                    self.lost(&id);
                    ids.remove(at);
                }
            }
        }
        Page { ids, beyond, metas, last: false }
    }

    /// 记着的会话 `id` 列不出来：不在了，没有标题（说过的都撤回了）。当场不再记着，数出来的才对。别的窗口开着的、一时读不了的不动：可能还会有。
    #[lean]
    fn lost(&self, id: &str) {
        let dir = self.root.join(id);
        let gone = fsx::stat(&dir).is_err_and(#[cold] |e| e.kind() == ErrorKind::NotFound) && fsx::is_dir(&self.root);
        let bare = #[cold] || !shut(&dir) && read(&dir, false).is_some() && matches!(door::state(&dir), State::Closed);
        if !self.mine.iter().any(#[cold] |x| x.0 == id) && (gone || bare()) {
            recent::forget(&self.root, id, gone);
            left();
        }
    }

    /// 全部读一遍，见 [`Ask::All`]。这个窗口里开着的都交，照不照要的由人看：盘上的标题可能是旧的。
    #[lean]
    fn sift(&self, fits: &Fits, me: Option<&Arc<Asked>>) -> Page {
        let (old, mut heap, mut told) = (recent::load(&self.root), Vec::new(), fmt::mono_ms());
        let mut round = Round::new(&self.root, &self.mine);
        while let Some(m) = round.next() {
            if me.is_some_and(#[cold] |a| Arc::strong_count(a) == 1) {
                left();
                return Page::default();
            }
            if !m.sub && (self.mine.iter().any(#[cold] |x| x.0 == m.id) || !m.title.is_empty() && fits.0(&m, &fits.1)) {
                heap.push(m);
            }
            if heap.len() >= HEAP || !heap.is_empty() && fmt::mono_ms() - told >= HEAP_MS {
                told = fmt::mono_ms();
                self.hand(Page { metas: core::mem::take(&mut heap), ..Page::default() });
            }
        }
        Page { ids: round.order(&old), metas: heap, last: true, ..Page::default() }
    }

    /// 交一段；上一段还没有取走的接在后面。
    #[lean]
    fn hand(&self, mut new: Page) {
        let mut found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(old) = found.take() {
            let mut metas = old.metas;
            metas.append(&mut new.metas);
            new.metas = metas;
        }
        *found = Some(new);
        drop(found);
        ev::poke();
    }

    /// 同 [`good`]，连同在哪里开着。
    #[lean]
    fn one(&self, id: &str) -> Option<Meta> {
        let mut m = good(&self.root, &self.mine, id)?;
        state(&self.root, &self.mine, &mut m);
        Some(m)
    }
}

#[cold]
#[inline(never)]
extern "C" fn turn(mine: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    // SAFETY: [`Asked::later`] 交来的那一份，只收这一次。
    let a = unsafe { Arc::from_raw(mine.cast_const().cast::<Asked>()) };
    let page = a.read(Some(&a));
    a.hand(page);
    core::ptr::null_mut()
}

/// 一个列得出来的会话排在哪里要看的：什么时候，是谁，是不是别的窗口正在它里面做一轮。几千个的时候，整份的 [`Meta`] 有一兆多。
struct Spot {
    updated: u64,
    id: Uid,
    held: bool,
}

/// `m` 排在哪里要看的，连同它在哪里开着；不列的是 `None`。
#[lean]
fn spot(root: &Path, mine: &[Own], m: &mut Meta) -> Option<Spot> {
    let held = state(root, mine, m);
    fmt::pack(&m.id).filter(#[cold] |_| !m.sub && !m.title.is_empty()).map(#[cold] |id| Spot { updated: m.updated, id, held })
}

/// `dir` 里的日志在，这时候读不了（权限、盘出错、描述符用完了）：不能当成没有了。
#[lean]
fn shut(dir: &Path) -> bool {
    let shut = #[cold] |f: &str| fs::File::open(&*dir.join(f)).is_err_and(#[cold] |e| !matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory));
    shut("log.jsonl") || shut("meta.json")
}

/// 全部会话读一遍，一次交出来一个，读完了照 [`Round::order`]。不收闭包：每多一种，平常也占着的指针表就长一截。
struct Round<'a> {
    root: &'a Path,
    mine: &'a [Own],
    dir: Option<fs::ReadDir>,
    spots: Vec<Spot>,
    /// 有读不了的。
    odd: bool,
}

impl<'a> Round<'a> {
    #[lean]
    fn new(root: &'a Path, mine: &'a [Own]) -> Round<'a> {
        let mut round = Round { root, mine, dir: None, spots: Vec::new(), odd: false };
        if let Ok(dir) = fs::read_dir(root) {
            round.dir = Some(dir);
        }
        round
    }

    #[lean]
    fn next(&mut self) -> Option<Meta> {
        loop {
            let Ok(e) = self.dir.as_mut()?.next()? else {
                self.odd = true;
                continue;
            };
            let Some((mut m, _)) = e.file_name().into_string().ok().and_then(#[cold] |id| one(self.root, id, true)) else {
                self.odd |= shut(&e.path());
                continue;
            };
            name(self.root, &mut m);
            let at = spot(self.root, self.mine, &mut m);
            self.odd |= at.is_none() && !m.sub && shut(&e.path());
            self.spots.extend(at);
            return Some(m);
        }
    }

    /// 全部的编号，近的在前；和记着的 `old` 不一样的改正，有读不了的不改。
    #[lean]
    fn order(mut self, old: &recent::Recent) -> Vec<Uid> {
        while self.next().is_some() {}
        right(self.root, old, self.spots, !self.odd)
    }
}

/// `m` 在哪里开着、最后什么时候有过动静，`mine` 同 [`Listing`] 的。交回是不是别的窗口正在它里面做一轮。
#[cold]
#[inline(never)]
fn state(root: &Path, mine: &[Own], m: &mut Meta) -> bool {
    if let Some(mine) = mine.iter().find(#[cold] |x| x.0 == m.id) {
        m.updated = mine.1;
    } else if !m.sub {
        let now = door::state(&root.join(&m.id));
        m.live = match now {
            State::Closed => m.live,
            State::Idle => Live::Elsewhere,
            State::Jobs | State::Busy => Live::BusyElsewhere,
        };
        return matches!(now, State::Busy);
    }
    false
}

/// 填上 [`Meta::since`]。单独一个：侧边栏每一轮也走 [`run`]，它那几片里正好放满（`tools/cold.ld`）。
#[cold]
#[inline(never)]
fn since(root: &Path, m: &mut Meta) {
    m.since = (spoke(&root.join(&m.id).join("log.jsonl")) / 1000) as u32;
}

/// 日志里还没有结束的一轮是几时开始的（毫秒），没有找到的是 0：上一轮结束以后的头一句话，或者重新打开以后接着做的那一刻；
/// 后来又插进去的不算，撤掉了的也不算（退出时停下的后台命令的回报）。从末尾往前找，一次 64 kB，至多 4 MB：再往前还没有到头的，照找到的里面最早的一句。
#[lean]
pub fn spoke(path: &Path) -> u64 {
    const PART: usize = 64 << 10;
    const MOST: u64 = 4 << 20;
    const SAID: &[u8] = b"\n{\"k\":\"user\",";
    const AGAIN: &[u8] = b"\n{\"k\":\"resume\",";
    const OVER: &[u8] = b"\n{\"k\":\"end\",";
    const GONE: &[u8] = b"\n{\"k\":\"withdraw\",";
    let Ok(f) = fs::File::open(path) else { return 0 };
    let size = f.metadata().map_or(0, #[cold] |m| m.len());
    let mut buf = Vec::with_capacity(sys::ALONE);
    // `end` 是看过的一段里头一个换行，也就是往前找到的那一行的末尾；还没有写完的一行不算。`said` 是找到的最早的一句的末尾。
    let (mut hi, mut end, mut said) = (size, None, None);
    'all: while hi > 0 && size - hi < MOST {
        let lo = hi.saturating_sub(PART as u64);
        // 正好断在两段中间的，前一段多读几个字节。
        buf.resize(((hi - lo) as usize + GONE.len()).min((size - lo) as usize), 0);
        if fsx::read_at(&f, &mut buf, lo).is_err() {
            break;
        }
        for i in (0..(hi - lo) as usize).rev().filter(#[cold] |&i| buf[i] == b'\n') {
            // 一轮中间也会撤（没有收下的回答），后面还没有话的接着往前找。
            if end.is_some() && buf[i..].starts_with(OVER) || said.is_some() && buf[i..].starts_with(GONE) {
                break 'all;
            }
            if buf[i..].starts_with(SAID) || buf[i..].starts_with(AGAIN) {
                said = end.or(said);
            }
            end = Some(lo + i as u64);
        }
        if lo == 0 && buf.starts_with(&SAID[1..]) {
            said = end.or(said);
        }
        hi = lo;
    }
    said.map_or(0, #[cold] |end| told(&f, end))
}

/// 到第 `end` 个字节为止的那一行，末尾的 `"at":` 写的时刻。
#[cold]
#[inline(never)]
fn told(f: &fs::File, end: u64) -> u64 {
    let mut buf = [0; 32];
    let n = buf.len().min(end as usize);
    if fsx::read_at(f, &mut buf[..n], end - n as u64).is_err() {
        return 0;
    }
    let line = buf[..n].strip_suffix(b"}").unwrap_or_default();
    let (head, at) = line.split_at(line.iter().rposition(#[cold] |b| !b.is_ascii_digit()).map_or(0, #[cold] |i| i + 1));
    core::str::from_utf8(at).ok().filter(#[cold] |_| head.ends_with(b"\"at\":")).and_then(fmt::parse_u64).unwrap_or(0)
}

/// `found` 是列得出来的会话：排好，交回先后。`whole` 是一个都没有漏：和记着的 `old` 不一样的改正；有读不了的不改，不然它好了以后也列不出来。
///
/// 别的窗口里正做着一轮的，人什么时候在它里面说的话还没有写下来，日志又一直在变：它原来记在第几个，还放在第几个，别的照改。挂着后台命令的不算，它的一轮
/// 已经完了。
#[cold]
#[inline(never)]
fn right(root: &Path, old: &recent::Recent, mut found: Vec<Spot>, whole: bool) -> Vec<Uid> {
    let was: Vec<Uid> = old.ids.iter().filter_map(#[cold] |id| fmt::pack(id)).collect();
    shell(&mut found, #[cold] |a, b| (a.updated, a.id) > (b.updated, b.id));
    let (mut ids, mut held, mut newest) = (Vec::with_capacity(found.len()), Vec::new(), 0);
    for s in &found {
        if s.held && was.contains(&s.id) {
            held.push(s.id);
        } else {
            newest = s.updated.max(newest);
            ids.push(s.id);
        }
    }
    drop(found);
    // 已经没有了的不占位置。
    let mut i = 0;
    for id in was.iter().filter(#[cold] |_| !held.is_empty()) {
        if held.contains(id) {
            ids.insert(i.min(ids.len()), *id);
        }
        i += ids.contains(id) as usize;
    }
    if whole {
        recent::amend(root, old, &ids, newest);
    }
    // 改正先后、读的时候照日志补标题，都走到了启动的那一段：现在就放掉，不然占到下一个回合开始。
    left();
    ids
}

/// `m` 的标题没有写着的，照日志补。
#[cold]
#[inline(never)]
fn name(root: &Path, m: &mut Meta) {
    if m.title.is_empty() && !m.sub {
        m.title = Log::skim(&root.join(&m.id).join("log.jsonl"), 0, &mut Enc::meter(false)).map_or(String::new(), #[cold] |log| heading(&log, &mut [0; 4096]));
    }
}

/// `root` 下面的会话，近的在前。
#[cold]
#[inline(never)]
pub fn all(root: &Path) -> Vec<Meta> {
    let mut found: Vec<Meta> = Vec::new();
    each(root, &mut #[cold] |mut m, _| {
        name(root, &mut m);
        found.push(m);
    });
    sort(&mut found);
    found
}

/// `ids`（近的在前，见 [`recent`]）里头几个还在的，要 `most` 个。只读这几个。
#[cold]
#[inline(never)]
fn few(root: &Path, mine: &[Own], ids: &[String], most: usize) -> Vec<Meta> {
    ids.iter().filter_map(#[cold] |id| good(root, mine, id)).take(most).collect()
}

/// 会话 `id`；没有了的、没有标题的、子代理的是 `None`。
#[cold]
#[inline(never)]
fn good(root: &Path, mine: &[Own], id: &str) -> Option<Meta> {
    let own = mine.iter().find(#[cold] |x| x.0 == id);
    let (mut m, _) = one(root, id.into(), own.is_none())?;
    // 多半有标题：不走到 `name`，它在另外几片里。
    let titled = !m.title.is_empty() || own.is_some_and(|x| x.2);
    if !titled {
        name(root, &mut m);
        left();
    }
    Some(m).filter(#[cold] |m| !m.sub && (titled || !m.title.is_empty()))
}

/// 近的在前，同一毫秒的照编号。希尔排序：标准库的排序每多一种类型，程序大 3 kB；一个个插到位的，几千个要挪几百兆字节，等得出来。
#[cold]
#[inline(never)]
pub fn sort(v: &mut [Meta]) {
    shell(v, #[cold] |a, b| (a.updated, &a.id) > (b.updated, &b.id));
}

/// `before`：前一个该排在后一个的前面。
#[lean]
fn shell<T>(v: &mut [T], before: fn(&T, &T) -> bool) {
    let mut gap = v.len();
    while gap > 1 {
        gap = (gap * 5 / 11).max(1);
        for i in gap..v.len() {
            let mut k = i;
            while k >= gap && before(&v[k], &v[k - gap]) {
                v.swap(k, k - gap);
                k -= gap;
            }
        }
    }
}
