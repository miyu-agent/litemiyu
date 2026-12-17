//! 长篇定稿、整段重排时排出来一行交一行（LR-1，`ui/live_rows.rs`）：[`Sink`] 收行，[`Renderer`] 里只留还可能改的末尾几行。

use super::{MdLine, Renderer};

/// [`Renderer`] 排出来一行交一行时记的几样。
#[derive(Default)]
pub(super) struct Spill<'a> {
    /// 给了的：定下来的行交给它（[`Renderer::put`]），`out` 里只留还可能改的末尾几行。
    pub(super) sink: Option<&'a mut dyn Sink>,
    /// 已经交出去（连同不交的带过来的那几行）的行数：`out` 的第一行是整段的第几行。
    pub(super) gone: usize,
    /// 最前面几行是前一截带过来的（`split.rs` 的 `render_tail`）：不交出去。
    pub(super) seeded: usize,
}

/// 一行行收排好的行的一方（长篇定稿、整段重排时，`ui/live_rows.rs`）：定下来的行排出来就交给它，[`Renderer`] 里只留
/// 还可能改的末尾几行，不把整篇的行攒成一整份再交（LR-1：512 KiB 的连续列表攒出来的行有二十来 MB）。
pub trait Sink {
    /// 接着收一行。
    fn line(&mut self, line: MdLine);
    /// 收过的都不算了，从头再收（记着的前一截不算了、整段重排，`split.rs` 的 `Stream::finish`）。
    fn restart(&mut self);
}

/// 给了 [`Sink`] 的，`out` 攒到这么多行时把定下来的交出去（一行行交太勤，`out` 前面的挪动多）。
pub(super) const HOLD: usize = 32;

impl Renderer<'_> {
    /// 排好一行，接在后面。给了 [`Sink`] 的，攒够 [`HOLD`] 行时把定下来的交出去。
    pub(super) fn put(&mut self, line: MdLine) {
        self.out.push(line);
        if self.spill.sink.is_some() && self.out.len() >= HOLD {
            self.drain(false);
        }
    }

    /// 排好了几行（连同交出去的）：后面的位置（代码块每一行排到哪、`<details>` 的内容从哪起）都照它记。
    pub(super) fn lines(&self) -> usize {
        self.spill.gone + self.out.len()
    }

    /// 把定下来的行交给 [`Sink`]（没给的不动）：`all` 的是收尾，全交；不然留下最后一行不空的行和它后面的空行（`gap` 照最后
    /// 一行定空不空行，收尾时去掉末尾的空行），收着的 `<details>` 的标题和里面的内容（收尾时截掉内容）。带过来的那几行不交。
    fn drain(&mut self, all: bool) {
        if self.spill.sink.is_none() {
            return;
        }
        let mut keep = if all {
            self.out.len()
        } else {
            self.out.iter().rposition(|l| !l.is_blank()).unwrap_or(0)
        };
        if let Some(body) = self.held_from().filter(|_| !all) {
            keep = keep.min(body.saturating_sub(1).saturating_sub(self.spill.gone));
        }
        let Some(sink) = self.spill.sink.as_deref_mut() else {
            return;
        };
        for line in self.out.drain(..keep) {
            if self.spill.gone >= self.spill.seeded {
                sink.line(line);
            }
            self.spill.gone += 1;
        }
    }

    pub(super) fn finish(mut self) -> Vec<MdLine> {
        self.flush();
        self.close_all_details();
        while self.out.last().is_some_and(MdLine::is_blank) {
            self.out.pop();
        }
        self.drain(true);
        self.out
    }
}
