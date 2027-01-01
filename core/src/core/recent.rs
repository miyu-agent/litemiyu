//! 最近用过哪些会话，记在 `sessions` 旁边的一个小文件里，几个窗口合用一份：要列最近几个、要挑 `--continue` 打开的那一个，不用把每个会话都读一遍。属于 core 层。
//!
//! 头一行是人正看着的会话和从什么时候起，没有的写 `-`；下面一行一个编号，近的在前，子代理的不在内。末尾有 [`MORE`] 的，是还有别的没有记着；再下面一行是
//! 还有几个，没有这一行的是不知道（以前的版本写的、刚开始记）。
//!
//! 只记先后，先后没有变就不写：一直在同一个会话里说话的，只有头一句写一次。时刻在各个会话的 `meta.json` 里。它丢了、写坏了、和会话对不上，都只是先后不对：
//! 整个列一遍的时候照会话改正（[`amend`]）。

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use crate::base::opt::split;
use crate::base::split::{boot, lean};
use crate::base::{fmt, fsx, sys};

use super::tools::join;
use super::watch::{self, Do};

const FILE: &str = "recent";
/// 最多记着这么多个，一个 37 字节。
pub const MOST: usize = 500;
/// 末尾的这一行：还有别的会话没有记着。
const MORE: &str = "+";

/// 文件在哪里，`root` 是 `sessions` 那个目录。
#[inline(always)]
fn beside(root: &Path) -> PathBuf {
    root.parent().unwrap_or(root).join(FILE)
}

/// 头一行：正看着的是哪一个、从什么时候起，没有正看着的是空的。不像话的是 `None`，整个文件都不算。
#[inline(always)]
fn head(line: &str) -> Option<(&str, u64)> {
    if line == "-" {
        return Some(("", 0));
    }
    let (id, at) = split(line, ' ')?;
    Some((id, fmt::parse_u64(at)?)).filter(|_| fmt::is_uuid(id))
}

/// 会话 `id` 在 `at`（毫秒）有过动静，`seen` 的是人在看着它：这样记着的头两行要不要改；要改的交回新的头一行写着谁。`text` 至少要有头两行。
///
/// 看着的那一个，别的会话再有动静就不算了：`--continue` 打开的是后有动静的那个。比 `at` 还晚才看的照旧，不管谁先轮到写盘；比现在还晚的是时钟往回调过。
#[boot("turn")]
#[inline(never)]
fn moved<'a>(text: &'a str, id: &'a str, at: u64, seen: bool) -> Option<Option<&'a str>> {
    let mut lines = text.lines();
    let now = lines.next().unwrap_or_default();
    let first = lines.next() == Some(id);
    let (on, since) = head(now).unwrap_or_default();
    let later = on != id && since > at && since <= fmt::now_ms();
    if seen {
        // 没有看着别的，它又本来就在最前面：打开的已经是它。
        return if on == id || later || on.is_empty() && first { None } else { Some(None) };
    }
    if first && (on.is_empty() || on == id || later) { None } else { Some(Some(if later { now } else { "-" })) }
}

/// 这个进程最后记的是哪一个会话，和那时文件的样子：还是那个样子的，再记它一次什么都不会变，不用去看写了什么。
#[derive(Default)]
pub struct Top {
    dir: PathBuf,
    /// 记着先后的那个文件，和 `dir` 在最前面、也没有人看着别的时它的样子。
    at: Option<(PathBuf, fsx::Stamp)>,
    /// 还有几次排着没有记。
    left: u32,
}

/// 交给写盘的线程去 [`mark`]。一直在同一个会话里说话、别的窗口也没有动过的，只看一眼文件变没变，不叫醒它。
#[optimize(size)]
#[inline(never)]
pub fn note(top: &Arc<Mutex<Top>>, dir: &Path, at: u64, seen: bool) {
    let t = top.lock().unwrap_or_else(PoisonError::into_inner);
    let same = t.left == 0 && t.dir.as_os_str() == dir.as_os_str() && t.at.as_ref().is_some_and(|(file, was)| fsx::stat(file).is_ok_and(|now| now == *was));
    drop(t);
    if same {
        return;
    }
    // 不放在启动的那一段里：写盘的线程一做完就把那一段放掉，这边要是还没有走完，会又载入一片。
    top.lock().unwrap_or_else(PoisonError::into_inner).left += 1;
    watch::send(Do::Note(top.clone(), dir.to_owned(), at, seen));
}

#[boot("turn")]
#[inline(never)]
pub fn noted(top: &Mutex<Top>, dir: &Path, at: u64, seen: bool) {
    let at = mark(dir, at, seen).zip(dir.parent()).map(|(at, root)| (beside(root), at));
    let mut t = top.lock().unwrap_or_else(PoisonError::into_inner);
    *t = Top { dir: dir.into(), at, left: t.left - 1 };
}

/// 目录是 `dir` 的会话在 `at`（毫秒）有过动静，`seen` 的是人切换到了它、看着它退出。先后没有变的不写。交回的见 [`Top::at`]。
///
/// 先看一眼头两行，多半就够了：不用排队，也不用分配内存。
#[boot("turn")]
#[inline(never)]
pub fn mark(dir: &Path, at: u64, seen: bool) -> Option<fsx::Stamp> {
    // 目录的名字就是编号，编号都是 36 个字节；前面的路径不一定是 UTF-8。
    let id = dir.as_os_str().as_encoded_bytes().last_chunk::<36>().and_then(|d| core::str::from_utf8(d).ok());
    let (root, id) = (dir.parent()?, id?);
    let mut buf = [0; 128];
    let file = fs::File::open(beside(root)).ok();
    let n = file.as_ref().and_then(|mut f| f.read(&mut buf).ok()).unwrap_or(0);
    // 头两行都是单字节的字。
    let text = core::str::from_utf8(&buf[..n]).unwrap_or_default();
    if moved(text, id, at, seen).is_some() {
        // 头一轮还没有做完的，`meta.json` 还没有写。
        let new = fsx::stat(&dir.join("meta.json")).is_err();
        if let Some((_held, was)) = hold(root)
            && let Some(new) = edited(&was, id, (at, seen), new)
        {
            put(root, &new);
        }
        return None;
    }
    // 以后不管什么时候再有动静，都不用改的。
    file.filter(|_| moved(text, id, u64::MAX, false).is_none()).and_then(|f| fsx::fstat(&f).ok())
}

/// 照 [`moved`] 说的改好的一份。`new` 是刚建的会话：不是的又没有记着，「还有几个」就说不准了。
#[boot("turn")]
#[inline(never)]
fn edited(was: &str, id: &str, (at, seen): (u64, bool), new_one: bool) -> Option<String> {
    let on = moved(was, id, at, seen)?;
    let mut new = String::with_capacity(was.len() + 80);
    match on {
        Some(on) => fmt::put(&mut new, &[on, "\n", id, "\n"]),
        None => {
            fmt::put(&mut new, &[id, " "]);
            fmt::num(at, &mut new);
            new.push('\n');
        }
    }
    let (mut left, mut out, mut had, rest) = (MOST - on.is_some() as usize, 0, on.is_none() || new_one, known(was).1);
    for line in rest.lines().take_while(|l| *l != MORE) {
        if on.is_some() && line == id {
            had = true;
        } else if left == 0 {
            out += 1;
        } else {
            fmt::put(&mut new, &[line, "\n"]);
            left -= 1;
        }
    }
    let beyond = beyond(rest);
    if out > 0 || beyond != Some(0) {
        // 没有记着的又有了动静，说不准它原来算没算在里面：写成不知道，下次打开列表重新数。
        more(beyond.filter(|_| had).map(|n| n + out), &mut new);
    }
    Some(new)
}

/// 下面的几行说还有几个没有记着；不知道的是 `None`，写着 0 个的、多得不像话的也是。启动的那一段里、少用的那一段里都要，各放一份：读一遍列表不该把启动的那一段又载入进来。
#[inline(always)]
fn beyond(rest: &str) -> Option<usize> {
    let Some(at) = fmt::find(rest.as_bytes(), b"+\n") else { return if rest.ends_with(MORE) { None } else { Some(0) } };
    fmt::parse_u64(rest[at + 2..].trim_ascii_end()).filter(|n| (1..1 << 32).contains(n)).map(|n| n as usize)
}

/// 写上还有 `n` 个没有记着。
#[boot("turn")]
#[inline(never)]
fn more(n: Option<usize>, new: &mut String) {
    fmt::put(new, &[MORE, "\n"]);
    if let Some(n) = n {
        fmt::num(n as u64, new);
        new.push('\n');
    }
}

/// 文件里的两段：头一行，下面的几行。没有的、头一行读不懂的，当作什么都还没有记着、有别的会话。
#[inline(always)]
fn known(text: &str) -> (&str, &str) {
    split(text, '\n').filter(|t| head(t.0).is_some()).unwrap_or(("-", "+\n"))
}

/// 要改这个文件了：锁上它在的目录，交回锁和现在写着的，写回去用 [`put`]。锁不上的（别的窗口停住了）是 `None`：丢的只是一次先后。
#[boot("turn")]
#[inline(never)]
fn hold(root: &Path) -> Option<(fs::File, String)> {
    let dir = fs::File::open(root.parent()?).ok()?;
    // 等的时候日志也排在后面，所以至多等 100 毫秒。
    let mut left = 10;
    while fsx::lock(&dir).is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock) {
        if left == 0 {
            return None;
        }
        left -= 1;
        // 一个描述符都不看，只睡十毫秒。
        sys::ready(-1, false, 10);
    }
    Some((dir, fs::read_to_string(beside(root)).unwrap_or_default()))
}

/// 先写旁边的再改名，不 `sync`；写不成的就算了，原来的还在。
#[boot("turn")]
#[inline(never)]
fn put(root: &Path, new: &str) {
    let tmp = root.parent().unwrap_or(root).join("recent.new");
    if fsx::write_atomic(&beside(root), &tmp, new.as_bytes()).is_err() {
        let _ = fsx::unlink(&tmp, false);
    }
}

/// 记着的：近的在前的编号、是不是还有别的没有记着。
#[derive(Default)]
pub struct Recent {
    pub ids: Vec<String>,
    pub more: bool,
    /// 读到的原文，见 [`amend`]。
    was: String,
}

/// 读 `root`（`sessions` 那个目录）旁边记着的。没有的、读不懂的，里面是空的、有别的。
#[lean]
pub fn load(root: &Path) -> Recent {
    let was = fs::read_to_string(beside(root)).unwrap_or_default();
    let rest = known(&was).1;
    let ids = rest.lines().filter(#[cold] |l| fmt::is_uuid(l)).map(String::from).collect();
    Recent { ids, more: rest.lines().any(#[cold] |l| l == MORE), was }
}

impl Recent {
    /// 还有几个没有记着，不知道的是 `None`。
    #[lean]
    pub fn beyond(&self) -> Option<usize> {
        beyond(known(&self.was).1)
    }
}

/// 记着的里面，正看着的在前，别的近的在前，头一个 `fits` 的。
#[cold]
#[inline(never)]
pub fn first(root: &Path, fits: &mut dyn FnMut(&str) -> bool) -> Option<String> {
    let was = fs::read_to_string(beside(root)).ok()?;
    let (now, mut rest) = known(&was);
    let mut id = head(now)?.0;
    loop {
        if fmt::is_uuid(id) && fits(id) {
            return Some(id.into());
        }
        (id, rest) = split(rest, '\n')?;
    }
}

/// 整个列过一遍了：`ids` 是全部的会话，近的在前，头一个最后有过动静是在 `newest`（毫秒）。和记着的不一样就改成这样。`old` 是开始列以前读的：以后又变过的
/// 不改，那是列的时候别处有了动静。走到了启动的那一段，叫的人用完要放掉（`split::left`）。
#[lean]
pub fn amend(root: &Path, old: &Recent, ids: &[[u8; 16]], newest: u64) {
    // 一个都没有的，多半是目录读不了。
    if ids.is_empty() {
        return;
    }
    let mut want = String::new();
    for id in ids.iter().take(MOST) {
        fmt::put(&mut want, &[&fmt::unpack(id), "\n"]);
    }
    if ids.len() > MOST {
        more(Some(ids.len() - MOST), &mut want);
    }
    // 看着的那一个，以后别的会话（在旧版里）又有过动静的，不算了。
    let keep = #[cold] |now: &str| head(now).is_some_and(#[cold] |(on, at)| at >= newest || ids.first().is_some_and(#[cold] |id| fmt::unpack(id) == on));
    let (now, rest) = known(&old.was);
    if (rest != want || !keep(now) && now != "-")
        && let Some((_held, was)) = hold(root)
        && was == old.was
    {
        put(root, &join(&[if keep(now) { now } else { "-" }, "\n", &want]));
    }
}

/// 会话 `id` 删掉了，或者列不出来了（`gone` 是不是删掉了）。同 [`amend`]，用完要放掉。
#[lean]
pub fn forget(root: &Path, id: &str, gone: bool) {
    let Some((_held, was)) = hold(root).filter(#[cold] |h| !h.1.is_empty()) else { return };
    let (now, rest) = known(&was);
    let mut new = join(&[if gone && head(now).unwrap_or_default().0 == id { "-" } else { now }, "\n"]);
    let mut had = false;
    for l in rest.lines().take_while(#[cold] |l| *l != MORE) {
        had |= l == id;
        if l != id {
            fmt::put(&mut new, &[l, "\n"]);
        }
    }
    let left = beyond(rest);
    if left != Some(0) {
        // 没有记着的，可能别的窗口已经删过一次、减过了：同 [`edited`]。
        more(left.filter(#[cold] |_| had || !gone), &mut new);
    }
    if new != was {
        put(root, &new);
    }
}

#[cfg(test)]
#[path = "recent_tests.rs"]
mod tests;
