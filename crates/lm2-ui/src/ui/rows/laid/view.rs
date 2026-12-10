//! 读一块里的一行：画、点、复制用的各样。

use ratatui::buffer::Buffer;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::{CopyBlock, Laid, Link, Meta, Row, Seg, Target};

/// 一块里的一行。
#[derive(Debug, Clone, Copy)]
pub struct RowRef<'a> {
    pub(super) laid: &'a Laid,
    pub(super) k: usize,
    pub(super) meta: &'a Meta,
}

impl<'a> RowRef<'a> {
    fn meta(&self) -> &'a Meta {
        self.meta
    }

    /// 点它点中的东西。
    pub fn target(&self) -> Option<Target> {
        self.meta().target.get()
    }

    /// 点在字右边的空白时开关的东西（[`Row::blank`]）。
    pub fn blank(&self) -> Option<Target> {
        self.meta().blank.get()
    }

    /// 整行铺底色。
    pub fn shade(&self) -> bool {
        self.meta().shade
    }

    /// 内容的字，复制用。
    pub fn plain(&self) -> &'a str {
        let (s, e) = self.meta().plain;
        self.laid.text(s as usize, e as usize)
    }

    /// 内容从正文区左边第几列起。
    pub fn content_x(&self) -> u16 {
        self.meta().content_x
    }

    /// 这一行是上一行折下来的。
    pub fn joined(&self) -> bool {
        self.meta().joined
    }

    /// 复制时带不带这一行。
    pub fn copy(&self) -> bool {
        self.meta().copy
    }

    /// 链接：起列、止列（不含）、地址。
    pub fn links(&self) -> impl Iterator<Item = (u16, u16, &'a str)> + use<'a> {
        let laid = self.laid;
        let links: &'a [Link] = laid
            .links
            .get(laid.links_start(self.k)..self.meta().links_end as usize)
            .unwrap_or_default();
        links.iter().map(move |l| {
            (
                l.cols.0,
                l.cols.1,
                laid.text(l.url.0 as usize, l.url.1 as usize),
            )
        })
    }

    /// 收起的块在这一行占的列和原文。
    pub fn copy_blocks(&self) -> &'a [CopyBlock] {
        self.laid
            .blocks
            .get(self.laid.blocks_start(self.k)..self.meta().blocks_end as usize)
            .unwrap_or_default()
    }

    /// 各片段：字和样子。
    pub fn spans(&self) -> impl Iterator<Item = (&'a str, Style)> + use<'a> {
        let laid = self.laid;
        let mut from = laid.text_start(self.k);
        let segs: &'a [Seg] = laid
            .segs
            .get(laid.segs_start(self.k)..self.meta().segs_end as usize)
            .unwrap_or_default();
        segs.iter().map(move |seg| {
            let text = laid.text(from, seg.end as usize);
            from = seg.end as usize;
            (text, laid.look(seg.look))
        })
    }

    /// 画出来的样子（借着字），比较、测试用；画用 [`RowRef::draw`]。
    pub fn line(&self) -> Line<'a> {
        let meta = self.meta();
        let mut line = Line::from(
            self.spans()
                .map(|(text, style)| Span::styled(text, style))
                .collect::<Vec<_>>(),
        )
        .style(self.laid.look(meta.look));
        line.alignment = meta.alignment;
        line
    }

    /// 画进 `buf` 的 `(x, y)` 起、最多 `max_width` 列：和 `Buffer::set_line` 一段段写的一模一样，不另造 `Line`。
    pub fn draw(&self, buf: &mut Buffer, x: u16, y: u16, max_width: u16) {
        let style = self.laid.look(self.meta().look);
        let mut remaining = max_width;
        let mut x = x;
        for (text, own) in self.spans() {
            if remaining == 0 {
                break;
            }
            let pos = buf.set_stringn(x, y, text, usize::from(remaining), style.patch(own));
            let w = pos.0.saturating_sub(x);
            x = pos.0;
            remaining = remaining.saturating_sub(w);
        }
    }

    /// 拷回成一行 [`Row`]：内联模式（`app/inline.rs`）照 `entry_rows` 要整行、测试比较用。
    pub fn to_row(self) -> Row {
        let line = self.line();
        Row {
            line: Line {
                style: line.style,
                alignment: line.alignment,
                spans: line
                    .spans
                    .into_iter()
                    .map(|s| Span::styled(s.content.into_owned(), s.style))
                    .collect(),
            },
            target: self.target(),
            shade: self.shade(),
            plain: self.plain().to_string(),
            copy_blocks: self.copy_blocks().to_vec(),
            content_x: self.content_x(),
            joined: self.joined(),
            links: self
                .links()
                .map(|(a, b, u)| (a, b, u.to_string()))
                .collect(),
            copy: self.copy(),
            blank: self.blank(),
        }
    }
}
