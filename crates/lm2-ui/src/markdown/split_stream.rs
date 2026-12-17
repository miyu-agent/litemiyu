//! 一条还在流的回答记着的前一截（`split.rs` 的一部分，拆出来免得那一份超过 500 行）。
//!
//! 怎么认「字不是接着前一截往后写的」（帮手一百一十六）：原来记着前一截原文的一份拷贝，每帧拿它和整段字从头比一遍
//! （`starts_with`），回答到 90 kB 时每帧为此多五十多万条指令，和回答的长度成正比。现在不留原文，每帧只看几样，开销和
//! 前一截多长无关：
//! 1. 调的一方交「字被改写过几次」（`Entry::rewrites`：截短、换掉、改了中间，凡不是往后接字的改动都加一），和记的时候
//!    不一样就不算；
//! 2. 字至少有前一截那么长，切口落在字的边界上；
//! 3. 切口前面的 [`SEAM`] 个字节还是记的时候那几个（改了字却没加一的，碰到切口附近、变短了的也认得出来）。

use super::super::{Kit, MdLine, Sink};
use super::{Marks, Seed, render_rest, render_tail};

/// 切口前面核对几个字节。
const SEAM: usize = 16;

/// 一条还在流的回答记着的前一截：多长、记的时候字改写过几次、末尾几个字节（下一帧先核对新的字是不是接着它往后写的）、
/// 带到后一截的、[`Marks`]。排好的行不在这里，由用的一方记（界面记成正文的行，`ui/live_rows.rs`）。
#[derive(Debug, Default)]
pub struct Stream {
    /// 前一截有多少字节。
    settled: usize,
    /// 记的时候字改写过几次。
    rewrites: u64,
    /// 前一截末尾的几个字节（前一截不到 [`SEAM`] 个字节的，前面几个是它的全部）。
    seam: [u8; SEAM],
    seed: Option<Seed>,
    marks: Marks,
}

/// 这一帧排出来的：`reset` 是记着的前一截不算了（用的一方扔掉它记的行，`tail` 就是整段）；`head` 是这一帧新定下来、
/// 接到前一截后面的行；`tail` 是后面还没定的那一截。三样接起来（`reset` 时只有 `tail`）就是整段排出来的行。
#[derive(Debug)]
pub struct Step {
    /// 记着的前一截不算了。
    pub reset: bool,
    /// 这一帧新定下来的行。
    pub head: Vec<MdLine>,
    /// 还没定的那一截的行。
    pub tail: Vec<MdLine>,
}

impl Stream {
    /// 记着的前一截有多少字节。
    pub fn settled(&self) -> usize {
        self.settled
    }

    /// `text`（改写过 `rewrites` 次）是不是接着记着的前一截往后写的（开头的说明）。
    fn follows(&self, text: &str, rewrites: u64) -> bool {
        let n = self.settled;
        let k = n.min(SEAM);
        rewrites == self.rewrites
            && text.is_char_boundary(n)
            && text.as_bytes().get(n - k..n) == self.seam.get(..k)
    }

    /// 排现在收到的 `text`（改写过 `rewrites` 次）：接着记着的前一截往后排，往前挪切口。`text` 不是接着前一截往后写的
    /// （截掉了、换了字，开头的说明），或者整段有了 [`Marks::whole`] 那几样，前一截不算，整段排。
    pub fn next(
        &mut self,
        text: &str,
        rewrites: u64,
        width: u16,
        kit: &Kit,
        flipped: &[usize],
    ) -> Step {
        let mut reset = false;
        if self.settled > 0 && !self.follows(text, rewrites) {
            *self = Self::default();
            reset = true;
        }
        self.rewrites = rewrites;
        let start = self.settled;
        let tail = render_tail(&text[start..], width, kit, flipped, self.seed.as_ref());
        if self.marks.and(tail.marks).whole() {
            *self = Self {
                rewrites,
                ..Self::default()
            };
            let lines = if start > 0 {
                super::super::render(text, width, kit, flipped)
            } else {
                tail.lines
            };
            return Step {
                reset: true,
                head: Vec::new(),
                tail: lines,
            };
        }
        let (mut head, mut rest) = (Vec::new(), tail.lines);
        if let Some(cut) = tail.cut {
            let later = rest.split_off(cut.lines);
            head = std::mem::replace(&mut rest, later);
            self.settled = start + cut.at;
            let k = self.settled.min(SEAM);
            if let (Some(seam), Some(bytes)) = (
                self.seam.get_mut(..k),
                text.as_bytes().get(self.settled - k..self.settled),
            ) {
                seam.copy_from_slice(bytes);
            }
            self.seed = Some(cut.seed);
            self.marks = self.marks.and(cut.marks);
        }
        Step {
            reset,
            head,
            tail: rest,
        }
    }

    /// 收尾（长篇定稿、整段重排时，`ui/live_rows.rs`）：照记着的前一截把 `text`（改写过 `rewrites` 次）余下的那一截排完，
    /// 排出来的行一行行交给 `sink`，不攒成一整份。交给 `sink` 的行和 [`Stream::next`] 排同一个 `text` 交回的 `head`、`tail`
    /// 接起来一样；记着的前一截不算了的（同 `next` 的 `reset`）交回真，`sink` 先从头再收。判法和 `next` 一样，不找切口。
    pub fn finish(
        mut self,
        text: &str,
        rewrites: u64,
        width: u16,
        kit: &Kit,
        flipped: &[usize],
        sink: &mut dyn Sink,
    ) -> bool {
        let mut reset = false;
        if self.settled > 0 && !self.follows(text, rewrites) {
            self = Self::default();
            reset = true;
            sink.restart();
        }
        let start = self.settled;
        let marks = render_rest(
            &text[start..],
            width,
            kit,
            flipped,
            self.seed.as_ref(),
            sink,
        );
        if start > 0 && self.marks.and(marks).whole() {
            sink.restart();
            render_rest(text, width, kit, flipped, None, sink);
            return true;
        }
        reset
    }
}
