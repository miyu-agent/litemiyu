//! `/jump`：列出这个会话里说过的话，选一条，正文跳过去。属于 head 层。
//!
//! 哪几行是人说的，正文的索引里有；说了什么、什么时候说的在日志里，由另一个线程去读，读好了才打开列表：主循环不等硬盘。

use crate::base::split::lean;
use std::sync::Arc;

use super::super::{peek, timeline};
use super::{App, Kind, ago, fmt, history::pair, tx};
use crate::base::disk::Out;
use crate::base::json;
use crate::base::opt::split;
use crate::core::log;

/// 列表至多这么多字节，从最近的一句列起，再早的不列。
pub(super) const MOST: usize = 256 << 10;

/// 读好了的列表：每一条照 [`peek::item`]；是不是没有列全；全文在哪个文件里。
#[derive(Default)]
pub(super) struct Got {
    pub all: String,
    pub cut: bool,
    pub from: Option<Arc<Out>>,
}

impl App {
    /// 去读说过的话；读好了打开列表。
    #[lean]
    pub(super) fn jump(&mut self) {
        // 一句 16 个字节，读完就放。
        let (sid, all) = (self.view.sid, self.view.said(&self.core));
        if all.is_empty() {
            return self.say(tx::NO_SAID.get(), false);
        }
        let log = self.core.log(sid);
        let (out, rev) = (log.out(), log.rev());
        self.gather(Kind::Jump, move || list(out, &all, rev));
    }

    /// 跳到选中的那一句，`key` 是它在日志的第几行、那时日志变过几次。列出来以后日志变了、没有这一句了的，说一声。
    #[lean]
    pub(super) fn jump_to(&mut self, key: &str) {
        let (line, rev) = split(key, ' ').unwrap_or_default();
        let (line, rev) = (fmt::parse_u64(line).unwrap_or(0) as u32, fmt::parse_u64(rev).unwrap_or(0) as u32);
        if line >= self.core.log(self.view.sid).kept(rev) || !self.view.jump(&self.core, line) {
            self.say(tx::NO_JUMP.get(), false);
        }
    }
}

/// `said` 里的几句（见 [`timeline::View::said`]，老的在前）写成列表，新的在前：键是第几行和 `rev`，在文件的哪里照原样写。
#[lean]
pub(super) fn list(out: Arc<Out>, said: &[(u64, u32, u32)], rev: u32) -> Got {
    let (now, mut all, mut cut) = (fmt::now_ms(), String::new(), false);
    let [mut key, mut place, mut head, mut buf, mut note] = [const { String::new() }; 5];
    for &(off, l, len) in said.iter().rev() {
        cut = all.len() > MOST;
        if cut {
            break;
        }
        for (s, a, b) in [(&mut key, l as u64, rev as u64), (&mut place, off, len as u64)] {
            s.clear();
            fmt::num(a, s);
            s.push(' ');
            fmt::num(b, s);
        }
        (head.clear(), note.clear());
        let more = words(&#[cold] |b, at| out.read_at(b, at).is_ok(), &place, peek::HEAD, &mut head).unwrap_or(0);
        let mut tail = [0; 32];
        let tail = &mut tail[..(len as usize).min(32)];
        if out.read_at(tail, (off >> 3) + (len as usize - tail.len()) as u64).is_ok()
            && let Some(at) = timeline::at_of(tail)
        {
            ago(now.saturating_sub(at) / 1000, &mut note);
        }
        peek::item(&key, &place, &note, (timeline::washed(&head, false, &mut buf).trim(), more), &mut all);
    }
    Got { all, cut, from: Some(out) }
}

/// 数换行：头尾空着的几行不算。
#[derive(Default)]
struct Count {
    n: usize,
    owed: usize,
}

impl Count {
    #[lean]
    fn add(&mut self, p: &str) {
        let body = p.trim_end_matches('\n');
        if !body.is_empty() {
            self.n += core::mem::take(&mut self.owed) + body.matches('\n').count();
        }
        self.owed += p.len() - body.len();
    }
}

/// `place` 说的那一行日志里的话接到 `out` 后面，够 `most` 个字节就不再接；贴的长的字写成块上的字。交回里面一共有几个换行，读不到的没有。`read` 从
/// 文件的一处起读满一块，读不满交回 false。只要开头的也读到底：后面还有几行、贴的有几行，都要数完才知道。
#[lean]
pub(super) fn words(read: &dyn Fn(&mut [u8], u64) -> bool, place: &str, most: usize, out: &mut String) -> Option<usize> {
    let line = pair(place)?;
    let key = log::said_in((line.0 as u8 & 3) << 3);
    out.push_str(if key == "shell" { "! " } else { "" });
    let from = out.len();
    let (mut cuts, mut at, mut now) = (timeline::Cuts::default(), (0, 0), 0);
    if line.0 & 4 != 0 {
        // 从哪到哪是贴的，写在这一行的末尾：最后一块里没有的才从头找。话里的引号都转义过，不会当成这一格。
        let mut tail = vec![0; timeline::CHUNK.min(line.1 as usize)];
        let from = (line.0 >> 3) + line.1 - tail.len() as u64;
        if !read(&mut tail, from) {
            return None;
        }
        let mut cut = #[cold] |w: &json::Walk, ev: json::Ev| _ = timeline::cut_at(w, ev, &mut cuts);
        if let Some(i) = fmt::find(&tail, b",\"pasted\":[") {
            tail[i] = b'{';
            json::Walk::default().feed(&tail[i..], true, &mut cut);
        } else {
            feed(read, line, &mut cut)?;
        }
    }
    let (mut all, mut fold, [mut piece, mut name]) = (Count::default(), Count::default(), [const { String::new() }; 2]);
    // 到了第 `k` 段：前面收着的一块写上去。
    let turn = #[cold] |k: usize, name: &str, now: &mut usize, fold: &mut Count, all: &mut Count, out: &mut String| {
        if k != core::mem::replace(now, k) && k % 2 == 0 {
            timeline::chip(name, fold.n as u64 + 1, out);
            all.add("]");
            *fold = Count::default();
        }
    };
    feed(read, line, &mut #[cold] |w, ev| {
        let json::Ev::Str(s) = ev else { return };
        if w.depth() != 1 || w.key(1) != key {
            return;
        }
        piece.clear();
        json::unescape(s, &mut piece);
        timeline::part(&cuts.at, &mut at, &piece, &mut #[cold] |k, mut p| {
            let entered = k != now;
            turn(k, &name, &mut now, &mut fold, &mut all, out);
            if k % 2 == 1 {
                if entered {
                    name = cuts.name(k, p).into();
                }
                fold.add(p);
                return true;
            }
            if out.len() == from {
                p = p.trim_start();
            }
            all.add(p);
            if out.len() < most {
                out.push_str(p);
            }
            true
        });
    })?;
    if now % 2 == 1 {
        turn(now + 1, &name, &mut now, &mut fold, &mut all, out);
    }
    Some(all.n)
}

/// 日志里从 `off` 起（往上挪了三位，见 [`timeline::View::said`]）长 `len` 的一行，一块一块喂给扫描器。
#[lean]
fn feed(read: &dyn Fn(&mut [u8], u64) -> bool, (off, len): (u64, u64), f: &mut dyn FnMut(&json::Walk, json::Ev)) -> Option<()> {
    let (mut w, mut from, len) = (json::Walk::default(), 0, len as usize);
    let mut block = vec![0; timeline::CHUNK.min(len)];
    while from < len {
        let n = block.len().min(len - from);
        if !read(&mut block[..n], (off >> 3) + from as u64) {
            return None;
        }
        let used = w.feed(&block[..n], from + n == len, f);
        if used == 0 || from + n == len {
            break;
        }
        from += used;
    }
    Some(())
}
