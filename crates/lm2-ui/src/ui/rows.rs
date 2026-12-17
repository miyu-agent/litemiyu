//! 把正文排成一行一行：每一行记着画什么、点它是什么、能复制的字从哪一列起。
//!
//! 行首的缩进和两格槽（你说的话的 `┃`、转圈）不算内容，复制时不带（`13-终端界面.md` 第六节）。

use crate::human::Human;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::{done_row, timeline};
use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};

use crate::config::Config;
use crate::input::pieces;
use crate::markdown::{self, MdLine};
use crate::theme;
use crate::transcript::{Entry, Kind};

mod laid;
pub use laid::{Laid, Packer, RowRef, Tail};

/// 点一行时点中的东西。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    /// 时间线的一段（第几条正文）：展开、收起。
    Segment(usize),
    /// 一段里的一步：点开、收起。
    Step(usize, usize),
    /// 正文的某一条（撤销那一行）：点开、收起。
    Entry(usize),
    /// 她的回答（第几条正文）里第几个 `<details>`：展开、收起（蓝图「她的回答：Markdown」第 15 条）。
    Details(usize, usize),
}

/// 排好的一行。
#[derive(Debug, Clone)]
pub struct Row {
    /// 画出来的样子，从正文区的左边算起。
    pub line: Line<'static>,
    /// 点它点中的东西。
    pub target: Option<Target>,
    /// 整行铺底色：点开的步骤。
    pub shade: bool,
    /// 内容的字，复制用。
    pub plain: String,
    /// 收起的块在这一行占的列和原文，复制时替换；原文跨折行共享。
    pub copy_blocks: Vec<CopyBlock>,
    /// 内容从正文区左边第几列起。
    pub content_x: u16,
    /// 这一行是上一行折下来的：复制时接回上一行，不加换行。
    pub joined: bool,
    /// 链接：从内容开头算的起列、止列（不含）、地址。
    pub links: Vec<(u16, u16, String)>,
    /// 复制时带不带这一行：代码块的框线不带。
    pub copy: bool,
    /// 点在字右边的空白（没有字的行整行）时开关的东西；`None` 的照 `target`。展开的时间线一段：没铺底色的空白收起整段，
    /// 点开的一步铺了底色的照旧是那一步（蓝图「时间线」第 17a 条，2026-10-19 项目主人）。
    pub blank: Option<Target>,
}

/// 收起的块的一截：显示列映射到整块原文；同一条目的同一块只复制一次。
#[derive(Debug, Clone)]
pub struct CopyBlock {
    /// 条目和块的编号；同名块也各是各的。
    pub id: (usize, usize),
    /// 这一行内容里的起列和止列（不含）。
    pub cols: (u16, u16),
    /// 整块原文或文件路径；折行只共享，不重复存全文。
    pub text: std::sync::Arc<str>,
}

/// 排版要的东西。
pub struct Ctx<'a> {
    /// 配置。
    pub config: &'a Config,
    /// 工具的显示名（仓库 `resources/software/basesystem/human/`）。
    pub human: &'a Human,
    /// 内容前面的缩进：正文区左边到两格槽。
    pub indent: String,
    /// 内容多宽，和输入框里的字一样宽。
    pub width: u16,
    /// 鼠标悬在哪。
    pub hover: Option<Target>,
    /// 回答排好的行，按「这一条的字、宽度」缓存。
    pub md: &'a RefCell<MdCache>,
    /// 最近列出来的会话（侧边栏、会话列表那一份）：留言发给别的会话的那一步接标题（`timeline/message.rs`）。
    pub sessions: &'a [crate::compat::session::Listed],
    /// 主会话的任务表：留言发给子代理的那一步接它的名字。
    pub jobs: Option<&'a crate::jobs::Jobs>,
    /// 回答里用链接语法写的链接画不画地址（`markdown::Kit::addresses`，MD-1）：全屏界面收得到点击、悬停时底栏写地址，
    /// 不画；shell 集成印在终端里、点不了，画。
    pub addresses: bool,
}

impl Ctx<'_> {
    /// 内容从正文区左边第几列起：缩进加两格槽。
    pub fn content_x(&self) -> u16 {
        u16::try_from(self.indent.width() + 2).unwrap_or(u16::MAX)
    }

    /// 一行：缩进、两格槽、内容。
    pub fn row(&self, slot: Span<'static>, content: Vec<Span<'static>>) -> Row {
        self.led_row(slot, Vec::new(), content)
    }

    /// 一行：缩进、两格槽、引子、内容。引子（竖线 `│ `、缩进）画出来，复制时不带。
    pub fn led_row(
        &self,
        slot: Span<'static>,
        lead: Vec<Span<'static>>,
        content: Vec<Span<'static>>,
    ) -> Row {
        let plain = content.iter().map(|s| s.content.as_ref()).collect();
        let lead_width: usize = lead.iter().map(Span::width).sum();
        let mut spans = vec![Span::raw(self.indent.clone()), slot];
        spans.extend(lead);
        spans.extend(content);
        Row {
            line: Line::from(spans),
            target: None,
            shade: false,
            plain,
            copy_blocks: Vec::new(),
            content_x: self.content_x() + u16::try_from(lead_width).unwrap_or(0),
            joined: false,
            links: Vec::new(),
            copy: true,
            blank: None,
        }
    }

    /// 空的两格槽。
    pub fn blank_slot(&self) -> Span<'static> {
        Span::raw("  ")
    }
}

/// 正文第 `i` 条排成的行（不带前后的空行）。
pub fn entry_rows(i: usize, entry: &Entry, ctx: &Ctx) -> Vec<Row> {
    match (&entry.segment, entry.kind.clone()) {
        (Some(segment), _) => timeline::rows(i, segment, ctx),
        (None, Kind::Reply) => reply_parts(i, entry, ctx)
            .iter()
            .flat_map(|part| part.iter())
            .map(|r| r.to_row())
            .collect(),
        (None, Kind::User) => super::user_rows::rows(i, entry, ctx),
        (None, Kind::Answered) => super::answered_rows::rows(entry, ctx),
        (None, Kind::Undo) => super::undo_rows::rows(i, entry, ctx),
        (None, _) if entry.progress.is_some() => super::compaction_rows::rows(entry, ctx),
        // 后台任务、别的会话那几行（Miyu `Kind::Job`）：一行截断，有全文的能点开。
        (None, _) if entry.report || !entry.detail.trim().is_empty() => {
            super::report_rows::rows(i, entry, ctx)
        }
        (None, _) => text_rows(entry, ctx),
    }
}

/// 正文第 `i` 条排成的行，一块或几块：还在流的回答是定下来的几块加后面那一块（`live_rows.rs`），很长的回答流完以后照旧
/// 是流的时候排好的几块加最后一块（LR-1），别的一块。
pub fn entry_parts(i: usize, entry: &Entry, ctx: &Ctx) -> Vec<std::rc::Rc<Laid>> {
    if entry.live && entry.segment.is_none() && entry.kind == Kind::Reply {
        return super::live_rows::parts(i, entry, ctx);
    }
    // 流完了的回答：和 Markdown 缓存记着的共用同一份（`md_cache.rs`）。
    if entry.segment.is_none() && entry.kind == Kind::Reply {
        return reply_parts(i, entry, ctx);
    }
    vec![std::rc::Rc::new(Laid::pack(&entry_rows(i, entry, ctx)))]
}

/// 这一条画不画：藏起来的、排着队的、空的时间线段、空的字不画（撤销说明那一行没有字也画）。
pub fn shown(entry: &Entry) -> bool {
    !entry.hidden
        && !entry.queued
        && match &entry.segment {
            Some(segment) => !segment.steps.is_empty(),
            None => entry.kind == Kind::Undo || !entry.text.trim().is_empty(),
        }
}

/// 太长就截掉，末尾写 `…`，不折行（`13-终端界面.md` 第三节第 1 条）。
pub fn clip(text: &str, width: u16) -> String {
    crate::cells::clip(text, usize::from(width))
}

/// 缓存认的键：字、点过的 `<details>`、语言、换过几次颜色的哈希（终端回了颜色，排好的行照新颜色重排）、行首的缩进
/// （记的是做好了的正文的行，缩进在行里）、链接画不画地址（全屏界面和 shell 集成用同一份缓存，`/tui` 两边切，MD-1）。
fn cache_key(
    text: &str,
    details: &[usize],
    language: &str,
    (indent, addresses): (&str, bool),
) -> u64 {
    let mut hasher = DefaultHasher::new();
    (
        text,
        details,
        language,
        theme::generation(),
        indent,
        addresses,
    )
        .hash(&mut hasher);
    hasher.finish()
}

pub use super::md_cache::MdCache;

/// 她的回答：按 Markdown 排（蓝图 `tui.md`「她的回答：Markdown」），查缓存。缓存里记的是没悬停时的样子，和按条记着的行
/// 共用一份；悬停在这一篇的 `<details>` 标题上的，点中它的那几块拷一份、只改那几行的样子。一般是一块；很长的一篇流完时
/// 沿用流的时候排好的几块（`live_rows.rs` 的 `settle`）。
fn reply_parts(index: usize, entry: &Entry, ctx: &Ctx) -> Vec<std::rc::Rc<Laid>> {
    // 流完了：流的时候记着的前一截拿出来，排的条件没变的接上最后一截就是定稿的行，不再整段重排（`live_rows.rs` 的
    // `settle`）；用完放掉。还在流的（内联模式照这里排，`app/inline.rs`）照旧放掉、整段排。
    let live = if entry.live {
        ctx.md.borrow_mut().forget_live(entry.id);
        None
    } else {
        ctx.md.borrow_mut().take_live(entry.id)
    };
    let text = entry.text.trim_matches('\n');
    let hash = cache_key(
        text,
        &entry.details,
        ctx.config.language.code(),
        (&ctx.indent, ctx.addresses),
    );
    let rows = ctx
        .md
        .borrow_mut()
        .rows(index, (hash, text.len()), ctx.width, || {
            if let Some(parts) = super::live_rows::settle(index, entry, ctx, live) {
                return parts;
            }
            // 很长的一篇一截截排、装进同一块（审计 L-1）。
            if let Some(rows) = super::live_rows::whole(index, entry, ctx) {
                return vec![std::rc::Rc::new(rows)];
            }
            let kit = markdown::Kit {
                languages: ctx.config.languages(),
                scripts: ctx.config.scripts(),
                labels: &ctx.config.text().markdown,
                tab: ctx.config.layout.tab,
                addresses: ctx.addresses,
            };
            let lines = markdown::render(text, ctx.width, &kit, &entry.details);
            vec![std::rc::Rc::new(md_laid(index, lines, ctx, false))]
        });
    match ctx.hover {
        Some(hover @ Target::Details(i, _)) if i == index => rows
            .into_iter()
            .map(|part| {
                if part.any_target(hover) {
                    std::rc::Rc::new(part.lit(hover))
                } else {
                    part
                }
            })
            .collect(),
        _ => rows,
    }
}

/// 一行 Markdown；是 `<details>` 标题的，整行能点，悬停变亮（蓝图「她的回答：Markdown」第 15 条）。
#[cfg(test)]
pub(super) fn details_row(index: usize, line: MdLine, ctx: &Ctx) -> Row {
    let mut row = target_row(index, line, ctx);
    if row.target.is_some() && ctx.hover == row.target {
        light(&mut row);
    }
    row
}

/// 排好的 Markdown 行直接装成一块（不先造 [`Row`]）：和一行行照 `target_row`（`hover` 时照 `details_row`，悬停在
/// `<details>` 标题上的那几行变亮）造好再装的一样。
pub(super) fn md_laid(index: usize, lines: Vec<MdLine>, ctx: &Ctx, hover: bool) -> Laid {
    let mut out = Packer::new(lines.len());
    md_pack(&mut out, index, lines, ctx, hover);
    out.finish()
}

/// 排好的 Markdown 行接着装进 `out`（同 [`md_laid`]）：一篇很长的回答一截截排、装进同一块（`live_rows.rs` 的 `whole`）。
pub(super) fn md_pack(out: &mut Packer, index: usize, lines: Vec<MdLine>, ctx: &Ctx, hover: bool) {
    #[cfg(test)]
    PACKED_MOST.with(|most| most.set(most.get().max(lines.len())));
    let pack = MdPack::new(index, ctx, hover);
    for line in lines {
        pack.line(out, line);
    }
}

/// 一行行把排好的 Markdown 行装进一块（[`md_pack`]；长篇定稿时排出来一行装一行，`live_rows.rs`）：几样每一行都一样的先备好。
pub(super) struct MdPack<'c, 'a> {
    index: usize,
    ctx: &'c Ctx<'a>,
    hover: bool,
    indent: Span<'c>,
    slot: Span<'static>,
    x: u16,
}

impl<'c, 'a> MdPack<'c, 'a> {
    pub(super) fn new(index: usize, ctx: &'c Ctx<'a>, hover: bool) -> Self {
        Self {
            index,
            ctx,
            hover,
            indent: Span::raw(ctx.indent.as_str()),
            slot: ctx.blank_slot(),
            x: ctx.content_x(),
        }
    }

    /// 装一行。
    pub(super) fn line(&self, out: &mut Packer, line: MdLine) {
        let target = line.details.map(|k| Target::Details(self.index, k));
        let lit = self.hover && target.is_some() && self.ctx.hover == target;
        let lead: usize = line.lead.iter().map(Span::width).sum();
        out.push(
            &[&self.indent, &self.slot],
            &line.lead,
            &line.folded.spans,
            Tail {
                target,
                links: &line.folded.links,
                content_x: self.x + u16::try_from(lead).unwrap_or(0),
                joined: line.folded.joined,
                copy: line.copy,
                patch: lit.then(theme::hover),
            },
        );
    }
}

#[cfg(test)]
thread_local! {
    /// 测试看：[`md_pack`] 一次最多交来几行（一截截排的，一次只造一截的行，`live_rows/whole_tests.rs`）。
    pub(super) static PACKED_MOST: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// 一行 Markdown，是 `<details>` 标题的记上点它点中的东西；不管悬停（`details_row`）。测试里当对照（[`md_laid`] 直接装）。
#[cfg(test)]
fn target_row(index: usize, line: MdLine, ctx: &Ctx) -> Row {
    let details = line.details;
    let mut row = md_row(line, ctx);
    row.target = details.map(|k| Target::Details(index, k));
    row
}

/// 悬停在上面：整行变亮。
#[cfg(test)]
fn light(row: &mut Row) {
    for span in &mut row.line.spans {
        span.style = span.style.patch(theme::hover());
    }
}

/// 排好的一行 Markdown 放进正文。
#[cfg(test)]
pub(super) fn md_row(line: MdLine, ctx: &Ctx) -> Row {
    let mut row = ctx.led_row(ctx.blank_slot(), line.lead, line.folded.spans);
    row.joined = line.folded.joined;
    row.links = line.folded.links;
    row.copy = line.copy;
    row
}

/// 一条字：旁白、出错、收尾行、答完的引用块，平铺；折行按显示宽度。你说的话在 `user_rows.rs`。
fn text_rows(entry: &Entry, ctx: &Ctx) -> Vec<Row> {
    let layout = &ctx.config.layout;
    let (slot, style) = match entry.kind {
        Kind::Note | Kind::Done => (ctx.blank_slot(), theme::dim()),
        Kind::Answered => (
            Span::styled(layout.user_bar.clone(), theme::dim()),
            theme::dim(),
        ),
        Kind::Error => (ctx.blank_slot(), theme::error()),
        Kind::User | Kind::Reply | Kind::Steps | Kind::Undo => (ctx.blank_slot(), Style::new()),
    };
    // 前面带绿色记号的（压好了的 `● `）：记号是引子，折下来的行和字对齐（「正文」第 9 条）。
    let mark_style = match entry.mark_tone {
        crate::transcript::MarkTone::Good => theme::good(),
        crate::transcript::MarkTone::Bad => theme::error(),
        crate::transcript::MarkTone::Quiet => theme::dim(),
        crate::transcript::MarkTone::Accent => theme::accent(),
    };
    let mark = entry.mark.as_deref().unwrap_or_default();
    let mark_width = u16::try_from(mark.width()).unwrap_or(0);
    let width = ctx.width.saturating_sub(mark_width).max(1);
    let pieces = match entry.kind {
        // 收尾行只在 ` · ` 处折（「窗口小的时候」第 5 条）。图标打头、和正文同一缩进，紧凑版面也一样（2026-10-27 项目主人：
        // 挂到第 0 列「有点丑」）。
        Kind::Done => done_row::pieces(&done_row::line(&entry.text, layout), width),
        // 模型的回答常以换行开头、结尾，前后的空行不画。
        _ => pieces(entry.text.trim_matches('\n'), width),
    };
    pieces
        .into_iter()
        .enumerate()
        .map(|(i, (piece, joined))| {
            let lead = match (mark.is_empty(), i) {
                (true, _) => Vec::new(),
                (false, 0) => vec![Span::styled(mark.to_string(), mark_style)],
                (false, _) => vec![Span::raw(" ".repeat(usize::from(mark_width)))],
            };
            let mut row = ctx.led_row(slot.clone(), lead, vec![Span::styled(piece, style)]);
            row.joined = joined;
            row
        })
        .collect()
}

/// 一段字照 `style` 画，搜索 `query` 对上的那几个字换成强调色加粗（`fuzzy::marks`，2026-10-23 项目主人：「搜索匹配到的
/// 文字我希望颜色能不一样」）；没在搜的整段一个样子。
pub fn marked(
    text: &str,
    query: &str,
    style: ratatui::style::Style,
) -> Vec<ratatui::text::Span<'static>> {
    use ratatui::text::Span;
    let marks = crate::fuzzy::marks(query, text);
    if marks.is_empty() {
        return vec![Span::styled(text.to_string(), style)];
    }
    let hit = style
        .patch(crate::theme::accent())
        .add_modifier(ratatui::style::Modifier::BOLD);
    let mut out: Vec<Span<'static>> = Vec::new();
    for (i, c) in text.chars().enumerate() {
        let want = if marks.binary_search(&i).is_ok() {
            hit
        } else {
            style
        };
        match out.last_mut() {
            Some(last) if last.style == want => last.content.to_mut().push(c),
            _ => out.push(Span::styled(c.to_string(), want)),
        }
    }
    out
}

#[cfg(test)]
mod tests;
