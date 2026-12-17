//! 排好的一块行存成几段连续的内存（帮手六十五，2026-11-28）：一条正文排好的行原来是 `Rc<[Row]>`，每一行在堆上有片段的
//! `Vec`、每个片段的字、复制用的字好几块，长命的小块和排版时一大堆马上放掉的临时块挨着要，会话用久了钉住一页页只剩零星
//! 活块的页。这里一块（不管几行）只有字、片段表、行表、样子表四段，链接、收起的块有才有。一个片段只记字止在哪里和第几种
//! 样子（一块里不一样的样子只有几十种，一种 16 字节记一次）。
//!
//! 造行照旧造 [`Row`]（造行的十几处都不改），记进缓存时用 [`Laid::pack`] 装成一块；读的一方拿 [`RowRef`]，画、点、复制
//! 和原来的行一样。

use ratatui::layout::Alignment;
use ratatui::style::Style;

use super::{CopyBlock, Row, Target};

/// 一块排好的行。
#[derive(Debug, Clone, Default)]
pub struct Laid {
    /// 每一行的字接在一起：先是画出来的各片段的字；复制用的字是它们末尾一截的只记起止，不是的另接在后面；再接链接的地址。
    text: Box<str>,
    /// 每个片段：字止在 `text` 的哪里、第几种样子。
    segs: Box<[Seg]>,
    /// 这一块里用到的样子，片段和整行的样子都记第几种。
    looks: Box<[Style]>,
    /// 每一行。
    metas: Box<[Meta]>,
    /// 链接。
    links: Box<[Link]>,
    /// 收起的块。
    blocks: Box<[CopyBlock]>,
}

#[derive(Debug, Clone, Copy)]
struct Seg {
    end: u32,
    look: u32,
}

#[derive(Debug, Clone, Copy)]
struct Link {
    cols: (u16, u16),
    url: (u32, u32),
}

/// 一行：各段止在哪里（起点是上一行的止点），和几样标量。
#[derive(Debug, Clone, Copy)]
struct Meta {
    /// 这一行的字（连同另接的复制用的字、链接的地址）止在哪里。
    end: u32,
    /// 复制用的字的起止。
    plain: (u32, u32),
    segs_end: u32,
    links_end: u32,
    blocks_end: u32,
    target: Tag,
    blank: Tag,
    /// 整行的样子是第几种。
    look: u32,
    alignment: Option<Alignment>,
    content_x: u16,
    shade: bool,
    joined: bool,
    copy: bool,
}

/// 一行点中的东西，12 字节（`Option<Target>` 要 24 字节）：第几种和两个编号。编号是正文里第几条、第几步、第几个
/// `<details>`，到不了 40 亿。
#[derive(Debug, Clone, Copy)]
struct Tag {
    kind: u8,
    a: u32,
    b: u32,
}

impl Tag {
    fn of(target: Option<Target>) -> Self {
        let (kind, a, b) = match target {
            None => (0, 0, 0),
            Some(Target::Segment(a)) => (1, a, 0),
            Some(Target::Step(a, b)) => (2, a, b),
            Some(Target::Entry(a)) => (3, a, 0),
            Some(Target::Details(a, b)) => (4, a, b),
        };
        let n = |x: usize| u32::try_from(x).expect("正文的条数、步数不到 40 亿");
        Self {
            kind,
            a: n(a),
            b: n(b),
        }
    }

    fn get(self) -> Option<Target> {
        let (a, b) = (self.a as usize, self.b as usize);
        match self.kind {
            1 => Some(Target::Segment(a)),
            2 => Some(Target::Step(a, b)),
            3 => Some(Target::Entry(a)),
            4 => Some(Target::Details(a, b)),
            _ => None,
        }
    }
}

/// 一块里的位置都用 `u32` 记：一块排好的行的字到不了 4 GB（最大的一篇回答也只有几 MB，工具的输出界面上只留开头）。
fn at(n: usize) -> u32 {
    u32::try_from(n).expect("一块排好的行的字不到 4 GB")
}

impl Laid {
    /// 把造好的行装成一块。
    pub fn pack(rows: &[Row]) -> Self {
        let mut bytes = 0;
        let mut segs = 0;
        let mut links = 0;
        let mut blocks = 0;
        for row in rows {
            bytes += row
                .line
                .spans
                .iter()
                .map(|s| s.content.len())
                .sum::<usize>();
            bytes += row.links.iter().map(|l| l.2.len()).sum::<usize>();
            segs += row.line.spans.len();
            links += row.links.len();
            blocks += row.copy_blocks.len();
        }
        let mut out = Builder {
            text: String::with_capacity(bytes),
            segs: Vec::with_capacity(segs),
            looks: Looks::default(),
            metas: Vec::with_capacity(rows.len()),
            links: Vec::with_capacity(links),
            blocks: Vec::with_capacity(blocks),
        };
        for row in rows {
            out.push(row);
        }
        out.finish()
    }

    /// 两块接成一块（流式时定下来的几块并起来，`live_rows.rs`）。
    pub fn join(a: &Self, b: &Self) -> Self {
        if a.is_empty() {
            return b.clone();
        }
        Self::concat(&[a, b])
    }

    /// 几块照先后接成一块（不长的回答流完时把流的时候排好的几块和最后一截接起来，`live_rows.rs` 的 `settle`）。样子表照接上的先后
    /// 去重（同 [`Looks::of`] 头一次见到才记），所以接出来的和把这些行一口气装成一块的每一样都一样，连样子的编号也一样。
    pub fn concat(parts: &[&Self]) -> Self {
        let total = |f: fn(&Self) -> usize| parts.iter().map(|p| f(p)).sum::<usize>();
        let mut out = Builder {
            text: String::with_capacity(total(|p| p.text.len())),
            segs: Vec::with_capacity(total(|p| p.segs.len())),
            looks: Looks::default(),
            metas: Vec::with_capacity(total(|p| p.metas.len())),
            links: Vec::with_capacity(total(|p| p.links.len())),
            blocks: Vec::with_capacity(total(|p| p.blocks.len())),
        };
        for part in parts {
            let (text, segs, links, blocks) = (
                at(out.text.len()),
                at(out.segs.len()),
                at(out.links.len()),
                at(out.blocks.len()),
            );
            // 这一块的第几种样子在接出来的那一块里是第几种。
            let map: Vec<u32> = part.looks.iter().map(|s| out.looks.of(*s)).collect();
            let look = |k: u32| map.get(k as usize).copied().unwrap_or_default();
            out.text.push_str(&part.text);
            out.segs.extend(part.segs.iter().map(|s| Seg {
                end: s.end + text,
                look: look(s.look),
            }));
            out.links.extend(part.links.iter().map(|l| Link {
                url: (l.url.0 + text, l.url.1 + text),
                ..*l
            }));
            out.blocks.extend(part.blocks.iter().cloned());
            out.metas.extend(part.metas.iter().map(|m| Meta {
                end: m.end + text,
                look: look(m.look),
                plain: (m.plain.0 + text, m.plain.1 + text),
                segs_end: m.segs_end + segs,
                links_end: m.links_end + links,
                blocks_end: m.blocks_end + blocks,
                ..*m
            }));
        }
        out.finish()
    }

    /// 拷一份，点中 `hover` 的那几行整行变亮（每个片段的样子叠上 `theme::hover()`，同 `rows.rs` 的 `light`）。
    pub fn lit(&self, hover: Target) -> Self {
        let mut out = self.clone();
        let mut segs = out.segs.to_vec();
        let mut looks = Looks(out.looks.to_vec(), 0);
        for (k, meta) in self.metas.iter().enumerate() {
            if meta.target.get() == Some(hover) {
                let range = self.segs_start(k)..meta.segs_end as usize;
                for seg in segs.get_mut(range).unwrap_or_default() {
                    let lit = self.look(seg.look).patch(crate::theme::hover());
                    seg.look = looks.of(lit);
                }
            }
        }
        out.segs = segs.into_boxed_slice();
        out.looks = looks.0.into_boxed_slice();
        out
    }

    /// 有几行。
    pub fn len(&self) -> usize {
        self.metas.len()
    }

    /// 一行都没有。
    pub fn is_empty(&self) -> bool {
        self.metas.is_empty()
    }

    /// 第 `k` 行。
    pub fn get(&self, k: usize) -> Option<RowRef<'_>> {
        Some(RowRef {
            laid: self,
            k,
            meta: self.metas.get(k)?,
        })
    }

    /// 从头到尾每一行。
    pub fn iter(&self) -> impl Iterator<Item = RowRef<'_>> {
        self.metas.iter().enumerate().map(|(k, meta)| RowRef {
            laid: self,
            k,
            meta,
        })
    }

    /// 有没有哪一行点中的是 `target`（悬停在 `<details>` 标题上时要不要拷一份变亮）。
    pub fn any_target(&self, target: Target) -> bool {
        self.metas.iter().any(|m| m.target.get() == Some(target))
    }

    /// 行里带着条目的位置：有点中的东西（点它、点它右边的空白）或者收起的块（编号里有第几条）。不带的，条目挪了位置照旧能用
    /// （`row_cache`）。
    pub fn placed(&self) -> bool {
        !self.blocks.is_empty()
            || self
                .metas
                .iter()
                .any(|m| m.target.kind != 0 || m.blank.kind != 0)
    }

    /// 第 `k` 行前面那一行（第 0 行没有）：各段从它的止点起。
    fn before(&self, k: usize) -> Option<&Meta> {
        self.metas.get(k.checked_sub(1)?)
    }

    fn text_start(&self, k: usize) -> usize {
        self.before(k).map_or(0, |m| m.end as usize)
    }

    fn segs_start(&self, k: usize) -> usize {
        self.before(k).map_or(0, |m| m.segs_end as usize)
    }

    fn links_start(&self, k: usize) -> usize {
        self.before(k).map_or(0, |m| m.links_end as usize)
    }

    fn blocks_start(&self, k: usize) -> usize {
        self.before(k).map_or(0, |m| m.blocks_end as usize)
    }

    /// 第几种样子；取不到（不该有）的是默认的样子。
    fn look(&self, k: u32) -> Style {
        self.looks.get(k as usize).copied().unwrap_or_default()
    }

    /// 字里的一段；位置都是装的时候记的，取不到（不该有）的交空。
    fn text(&self, from: usize, to: usize) -> &str {
        self.text.get(from..to).unwrap_or_default()
    }
}

impl From<Vec<Row>> for Laid {
    fn from(rows: Vec<Row>) -> Self {
        Self::pack(&rows)
    }
}

/// 一块里用到的样子，一样的只记一次；第二格是上一次交出去的是第几种（同一行挨着的片段多半是同一种，先看它）。
#[derive(Default)]
struct Looks(Vec<Style>, usize);

impl Looks {
    /// `style` 是第几种：没有的接在后面。一块里只有几十种，从后往前找（同一行的片段多半挨着用同几种）。
    fn of(&mut self, style: Style) -> u32 {
        if self.0.get(self.1) != Some(&style) {
            self.1 = match self.0.iter().rposition(|s| *s == style) {
                Some(k) => k,
                None => {
                    self.0.push(style);
                    self.0.len() - 1
                }
            };
        }
        at(self.1)
    }
}

/// 装的时候先放进容量算好了的几个 `Vec`，装完换成 `Box`（容量正好，不再挪）。
struct Builder {
    text: String,
    segs: Vec<Seg>,
    looks: Looks,
    metas: Vec<Meta>,
    links: Vec<Link>,
    blocks: Vec<CopyBlock>,
}

impl Builder {
    fn push(&mut self, row: &Row) {
        let start = self.text.len();
        for span in &row.line.spans {
            self.text.push_str(&span.content);
            self.segs.push(Seg {
                end: at(self.text.len()),
                look: self.looks.of(span.style),
            });
        }
        let look = self.looks.of(row.line.style);
        let line_end = self.text.len();
        // 复制用的字多半就是画出来的字的末尾一截（缩进、槽、引子在前面）；不是的另接在后面。
        let plain = if self
            .text
            .get(start..)
            .is_some_and(|line| line.ends_with(row.plain.as_str()))
        {
            (line_end - row.plain.len(), line_end)
        } else {
            self.text.push_str(&row.plain);
            (line_end, self.text.len())
        };
        for (from, to, url) in &row.links {
            let s = self.text.len();
            self.text.push_str(url);
            self.links.push(Link {
                cols: (*from, *to),
                url: (at(s), at(self.text.len())),
            });
        }
        self.blocks.extend(row.copy_blocks.iter().cloned());
        self.metas.push(Meta {
            end: at(self.text.len()),
            plain: (at(plain.0), at(plain.1)),
            segs_end: at(self.segs.len()),
            links_end: at(self.links.len()),
            blocks_end: at(self.blocks.len()),
            target: Tag::of(row.target),
            blank: Tag::of(row.blank),
            look,
            alignment: row.line.alignment,
            content_x: row.content_x,
            shade: row.shade,
            joined: row.joined,
            copy: row.copy,
        });
    }

    fn finish(self) -> Laid {
        Laid {
            text: self.text.into_boxed_str(),
            segs: self.segs.into_boxed_slice(),
            looks: self.looks.0.into_boxed_slice(),
            metas: self.metas.into_boxed_slice(),
            links: self.links.into_boxed_slice(),
            blocks: self.blocks.into_boxed_slice(),
        }
    }
}

mod packer;
mod view;

pub use packer::{Packer, Tail};
pub use view::RowRef;

#[cfg(test)]
#[path = "laid_tests.rs"]
mod tests;
