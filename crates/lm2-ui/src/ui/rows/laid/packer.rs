//! 不先造 `Row`、直接装一行（Markdown 的行）。

use ratatui::style::Style;
use ratatui::text::Span;

use super::{Builder, Laid, Link, Looks, Meta, Seg, Tag, Target, at};

/// 一行一行装：造行的地方能直接交各段片段的（Markdown 的行，`rows.rs` 的 `md_laid`），不先拼成
/// `Row`：少要片段的 `Vec`、缩进那一段的拷贝、复制用的字三块，排一篇回答的指令和临时内存都少一截。
pub struct Packer(Builder);

/// 直接装的一行除了片段以外的几样。
pub struct Tail<'a> {
    /// 点它点中的东西。
    pub target: Option<Target>,
    /// 链接。
    pub links: &'a [(u16, u16, String)],
    /// 内容从正文区左边第几列起。
    pub content_x: u16,
    /// 是上一行折下来的。
    pub joined: bool,
    /// 复制时带不带。
    pub copy: bool,
    /// 每个片段的样子再叠上这一样（悬停变亮，同 `rows.rs` 的 `light`）。
    pub patch: Option<Style>,
}

impl Packer {
    /// 大约要装 `rows` 行。
    pub fn new(rows: usize) -> Self {
        Self(Builder {
            text: String::new(),
            segs: Vec::new(),
            looks: Looks::default(),
            metas: Vec::with_capacity(rows),
            links: Vec::new(),
            blocks: Vec::new(),
        })
    }

    /// 装一行：画出来的片段照 `head`、`lead`、`content` 的先后接起来（同 `Ctx::led_row` 拼的 `Line`），复制用的字是 `content`
    /// 那几段的字（同 `led_row` 的 `plain`）；整行的样子、对齐是默认的，没有收起的块、不铺底色、空白处不另点中什么。
    pub fn push(
        &mut self,
        head: &[&Span<'_>],
        lead: &[Span<'_>],
        content: &[Span<'_>],
        tail: Tail<'_>,
    ) {
        let b = &mut self.0;
        for span in head.iter().copied().chain(lead) {
            put(b, span, tail.patch);
        }
        let plain = b.text.len();
        for span in content {
            put(b, span, tail.patch);
        }
        let line_end = b.text.len();
        let look = b.looks.of(Style::default());
        for (from, to, url) in tail.links {
            let s = b.text.len();
            b.text.push_str(url);
            b.links.push(Link {
                cols: (*from, *to),
                url: (at(s), at(b.text.len())),
            });
        }
        b.metas.push(Meta {
            end: at(b.text.len()),
            plain: (at(plain), at(line_end)),
            segs_end: at(b.segs.len()),
            links_end: at(b.links.len()),
            blocks_end: at(b.blocks.len()),
            target: Tag::of(tail.target),
            blank: Tag::of(None),
            look,
            alignment: None,
            content_x: tail.content_x,
            shade: false,
            joined: tail.joined,
            copy: tail.copy,
        });
    }

    /// 装完。
    pub fn finish(self) -> Laid {
        self.0.finish()
    }
}

/// 接上一个片段：字、止在哪里、第几种样子（叠上 `patch`）。
fn put(b: &mut Builder, span: &Span<'_>, patch: Option<Style>) {
    b.text.push_str(&span.content);
    let style = patch.map_or(span.style, |p| span.style.patch(p));
    b.segs.push(Seg {
        end: at(b.text.len()),
        look: b.looks.of(style),
    });
}
