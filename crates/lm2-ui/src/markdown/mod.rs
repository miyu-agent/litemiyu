//! 她的回答按 Markdown 画（蓝图 `tui.md`「她的回答：Markdown」）：拿整段交给 pulldown-cmark，走一遍解析出的事件，
//! 排成一行行；回答还在流的时候只排后面没定下来的那一截（`split.rs`）。行首的列表记号、引用的竖线是引子，复制时不带；代码块的框线整行不复制。
//!
//! 视图投影做出来以前，解析暂时在头里（蓝图「还没有的」）。

mod blocks;
mod cjk;
mod code;
mod dollars;
mod html;
mod inline;
mod kit;
mod layout;
mod links;
mod paths;
mod pieces;
mod scripts;
mod split;
mod table;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Tag, TagEnd};
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

pub use code::Languages;
pub use inline::Folded;
use inline::{Piece, fold};
pub use kit::{Kit, Labels};
pub use scripts::ScriptTable;
pub use split::Stream;
use table::TableState;

use crate::theme;

/// 画好的一行。
#[derive(Debug, Clone)]
pub struct MdLine {
    /// 引子：列表记号、引用的竖线。画出来，复制时不带。
    pub lead: Vec<Span<'static>>,
    /// 内容。
    pub folded: Folded,
    /// 复制时带不带这一行：代码块的框线不带。
    pub copy: bool,
    /// 这一行是第几个 `<details>` 的标题：点它展开、收起。
    pub details: Option<usize>,
}

/// 把一段 Markdown 排成 `width` 列宽的行，照 `kit` 着色、写字。`flipped` 是这一条回答里点过的
/// `<details>`（第几个），和它写的 `open` 反过来。
pub fn render(text: &str, width: u16, kit: &Kit, flipped: &[usize]) -> Vec<MdLine> {
    // 制表符画不出来：先展开成空格（review C1）；`\[…\]`、`\(…\)` 换成 `$`（`dollars.rs`）。
    let expanded = crate::tabs::expand(text, kit.tab);
    let text = &*dollars::dollars(&expanded);
    let mut r = Renderer::new(width, kit, flipped);
    r.drive(text, None);
    r.finish()
}

// 测试里数交给 pulldown-cmark 的字一共多少字节（`split.rs` 的 `drive` 加）：流完的回答沿用流的时候排好的行，不再整段交给它
// 解析（`ui/live_rows.rs` 的 `settle`）。
#[cfg(test)]
thread_local! {
    pub(crate) static PARSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// 引用、列表的一项、`<details>` 最多套几层（审计 #052 的做法）：再往里的不套，照原文写在一行里。
/// 每一行的引子一层一段，不限的话套 n 层排出 n 行、每行 n 段，时间和内存随层数平方涨（LM-2）。
pub(super) const NESTING: usize = 64;

/// 套在外面的一层：引用、列表的一项，或者展开着的 `<details>`。
enum Container {
    Quote,
    Item { marker: String, used: bool },
    Details,
}

struct Renderer<'a> {
    width: u16,
    languages: &'a Languages,
    scripts: &'a ScriptTable,
    labels: &'a Labels,
    /// 链接语法写的链接标题后面画不画地址（[`Kit::addresses`]）。
    addresses: bool,
    /// 这一条回答里点过的 `<details>`（第几个）。
    flipped: &'a [usize],
    /// 套着的 `<details>`，外层在前。
    details: Vec<html::Details>,
    /// 见过几个 `<details>`：下一个的编号。
    details_seen: usize,
    /// 刚画了 `<details>` 的标题，里面还没有内容：紧接着的内容前面不空行。
    just_titled: bool,
    /// 开着的行内 HTML 标签（`<b>`、`<a href>`、`<sup>` 这些）：名字、叠了什么。
    html_open: Vec<(String, html::Opened)>,
    /// 收走的 `<svg>` 在原文里的范围：里面的事件跳过。
    skip: Option<(usize, usize)>,
    out: Vec<MdLine>,
    containers: Vec<Container>,
    /// 每一层列表：有序的记着下一个数，无序的是 `None`。
    lists: Vec<Option<u64>>,
    /// 行内样子，一层叠一层：每层带编号，收的时候照编号拿掉自己那一层（Markdown 和行内 HTML 交错着收也不拿错）。
    styles: Vec<(u32, Style)>,
    /// Markdown 自己叠的那几层的编号（强调、加粗、删除线、标题、链接、图片），收尾时拿最后一个。
    md_styles: Vec<u32>,
    /// 下一层样子的编号。
    style_seq: u32,
    /// 链接开头时：地址、那时候收了几段。
    link_starts: Vec<(String, usize)>,
    /// 这一块收着的行内片段。
    pieces: Vec<Piece>,
    /// 在收的代码块：语言、正文。
    code: Option<(String, String)>,
    /// 刚收完的代码块在原文里有没有收尾的那一行（回答还在流时，最后一块可能还没收完）。
    code_closed: bool,
    /// 回答流着时从一个没收尾的代码块中间接着排（`split.rs`）：头一个代码块不空行、不画上面那条框线，着色从这里接着走。
    resume: Option<code::State>,
    /// 正在收的代码块是接着排的那一块：[`Renderer::resume`] 挪到这里，排它的时候用。
    resuming: Option<code::State>,
    /// 最近排的那个代码块：每一行代码排完时 `out` 有几行、着色走到哪了、这一行是不是空的（`split.rs` 照它在代码块里找
    /// 切口）。
    code_ends: Vec<(usize, code::State, bool)>,
    table: Option<TableState>,
    /// 列表这一项的第一段：前面不空行。
    /// 开着的外壳（`<p>`、`<div>`、`<center>`……）各自居不居中：有一层居中，排出来的行就居中（蓝图「她的回答：Markdown」第 12 条）。
    centered: Vec<bool>,
    fresh_item: bool,
    /// 过了 [`NESTING`] 层没套的引用、列表的一项（pulldown-cmark 的开头、结尾成对，照先后数）：结尾时先减它，减到 0 才拿掉一层。
    beyond: usize,
    /// 过了 [`NESTING`] 层照原样写的 `<details>`（HTML 的标签不一定成对，单数）：`</details>` 先减它。
    details_beyond: usize,
    /// 过了 [`NESTING`] 层照原样写的 `<blockquote>`：`</blockquote>` 先减它。
    quotes_beyond: usize,
    /// 收着的片段到这里为止只有过了 [`NESTING`] 层的列表记号（[`Renderer::bare`]）。拿走片段时清掉。
    bare: Option<usize>,
}

impl Renderer<'_> {
    fn event(&mut self, event: Event) {
        self.content_arrives(&event);
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => match &mut self.code {
                Some((_, body)) => body.push_str(&text),
                None => self.text(&text),
            },
            Event::Code(text) => self.pathed(&text, theme::md_code()),
            Event::SoftBreak | Event::HardBreak => self.line_break(),
            Event::Html(html) => self.html(&html, true),
            Event::InlineHtml(html) => self.html(&html, false),
            Event::Rule => self.rule(),
            Event::TaskListMarker(done) => {
                if let Some(Container::Item {
                    marker,
                    used: false,
                }) = self.containers.last_mut()
                {
                    *marker = crate::sheet::read(|s| {
                        let task = &s.marks.task;
                        if done {
                            task.done.to_string()
                        } else {
                            task.todo.to_string()
                        }
                    });
                }
            }
            Event::InlineMath(tex) => self.inline_math(&tex),
            Event::DisplayMath(tex) => self.display_math(&tex),
            // 脚注（2026-10-23 review：原来没开，`[^1]: …` 被当成链接定义，正文写成 `^1 <…>`）：引用写暗色的 `[1]`，
            // 定义照列表的一项排，记号是 `[1] `。
            Event::FootnoteReference(name) => self.push(&format!("[{name}]"), theme::dim()),
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => {
                if !std::mem::take(&mut self.fresh_item) {
                    self.flush();
                    self.gap();
                }
            }
            Tag::Heading { level, .. } => {
                self.flush();
                self.gap();
                // 不写 `#`；只加粗、不上颜色，一级标题加下划线，别的级别一个样（蓝图「她的回答：Markdown」第 3 条）。
                let style = if level == HeadingLevel::H1 {
                    theme::md_title().add_modifier(Modifier::UNDERLINED)
                } else {
                    theme::md_title()
                };
                self.push_md_style(style);
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.gap();
                if self.deep() {
                    self.beyond += 1;
                } else {
                    self.containers.push(Container::Quote);
                }
            }
            Tag::CodeBlock(kind) => {
                self.resuming = self.resume.take();
                // 接着排的那一块：前一截已经排了它前面的空行和上面那条框线。
                if self.resuming.is_none() {
                    self.flush();
                    self.gap();
                }
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_string()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((lang, String::new()));
            }
            Tag::List(start) => {
                if !self.bare() {
                    self.flush();
                }
                if self.lists.is_empty() {
                    self.gap();
                }
                self.lists.push(start);
            }
            Tag::Item => {
                if !self.bare() {
                    self.flush();
                }
                let depth = self.lists.len();
                let marker = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        let m = format!("{n}. ");
                        *n += 1;
                        m
                    }
                    _ => format!("{} ", self.labels.bullets[depth.saturating_sub(1).min(2)]),
                };
                // 套得太深：不再缩进，记号照字写在这一项前面（照原文一行）。
                if self.deep() {
                    self.beyond += 1;
                    self.push(&marker, theme::md_list());
                    self.bare = Some(self.pieces.len());
                    return;
                }
                self.containers.push(Container::Item {
                    marker,
                    used: false,
                });
                self.fresh_item = true;
            }
            Tag::Emphasis => self.push_md_style(theme::md_italic()),
            Tag::Strong => self.push_md_style(theme::md_bold()),
            Tag::Strikethrough => self.push_md_style(Style::new().crossed_out()),
            Tag::Link { dest_url, .. } => {
                self.push_md_style(theme::md_link());
                self.link_starts
                    .push((dest_url.to_string(), self.pieces.len()));
            }
            Tag::Image { dest_url, .. } => {
                self.push_md_style(theme::md_image());
                // 先记起点再写「[图片: 」：整行一条链接，悬停时下划线从头连到尾（蓝图第 9、12 条）。
                self.link_starts
                    .push((dest_url.to_string(), self.pieces.len()));
                let label = self.labels.image.clone();
                self.push(&label, Style::new());
            }
            Tag::Table(aligns) => {
                self.flush();
                self.gap();
                self.table = Some(TableState {
                    aligns,
                    head: Vec::new(),
                    rows: Vec::new(),
                    row: Vec::new(),
                });
            }
            Tag::TableCell => drop(self.take_pieces()),
            Tag::FootnoteDefinition(name) => {
                self.flush();
                self.gap();
                let marker = format!("[{name}] ");
                if self.deep() {
                    self.beyond += 1;
                    self.push(&marker, Style::new());
                    return;
                }
                self.containers.push(Container::Item {
                    marker,
                    used: false,
                });
                self.fresh_item = true;
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => self.flush(),
            TagEnd::Heading(_) => {
                self.pop_md_style();
                self.flush();
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.pop_container();
            }
            TagEnd::CodeBlock => self.code_block(),
            TagEnd::HtmlBlock => self.flush(),
            TagEnd::List(_) => {
                self.flush();
                self.lists.pop();
            }
            TagEnd::Item | TagEnd::FootnoteDefinition => {
                self.flush();
                self.pop_container();
                self.fresh_item = false;
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => self.pop_md_style(),
            TagEnd::Link => {
                self.pop_md_style();
                self.end_link(false);
            }
            TagEnd::Image => {
                self.pop_md_style();
                self.end_link(true);
            }
            TagEnd::TableCell => {
                let cell = self.take_pieces();
                if let Some(t) = &mut self.table {
                    t.row.push(cell);
                }
            }
            TagEnd::TableHead => {
                if let Some(t) = &mut self.table {
                    t.head = std::mem::take(&mut t.row);
                }
            }
            TagEnd::TableRow => {
                if let Some(t) = &mut self.table {
                    let row = std::mem::take(&mut t.row);
                    t.rows.push(row);
                }
            }
            TagEnd::Table => {
                if let Some(t) = self.table.take() {
                    let lines = table::render(&t.head, &t.rows, &t.aligns, self.room());
                    for folded in lines {
                        let lead = self.lead(true);
                        self.out.push(MdLine {
                            lead,
                            folded,
                            copy: true,
                            details: None,
                        });
                    }
                }
            }
            _ => {}
        }
    }

    /// 一段字：不在链接里的，认出裸地址；在 `<sub>`、`<sup>` 里的转成下标、上标。
    fn text(&mut self, text: &str) {
        let text = self.scripted(text).into_owned();
        let text = text.as_str();
        let style = self.style();
        if !self.link_starts.is_empty() {
            self.push(text, Style::new());
            return;
        }
        let mut at = 0;
        for (start, end) in links::bare_urls(text) {
            self.pathed(&text[at..start], Style::new());
            let url = &text[start..end];
            self.pieces
                .push(Piece::linked(url, style.patch(theme::md_url()), url));
            at = end;
        }
        self.pathed(&text[at..], Style::new());
    }

    /// 同 [`Self::push`]，在链接外面的本机路径（文件真在的）记成链接，样子不变、悬停才加下划线（第 10a 条）。
    fn pathed(&mut self, text: &str, extra: Style) {
        if !self.link_starts.is_empty() {
            return self.push(text, extra);
        }
        let style = self.style().patch(extra);
        let mut at = 0;
        for (start, end, file) in paths::local_paths(text) {
            self.push(&text[at..start], extra);
            self.pieces
                .push(Piece::linked(&text[start..end], style, &file));
            at = end;
        }
        self.push(&text[at..], extra);
    }

    /// 收一段字，样子叠在当前的行内样子上；在链接里的记着地址。
    fn push(&mut self, text: &str, extra: Style) {
        if text.is_empty() {
            return;
        }
        let style = self.style().patch(extra);
        let link = self.link_starts.last().map(|(url, _)| url.clone());
        self.pieces.push(Piece {
            text: text.to_string(),
            style,
            link,
        });
    }

    fn style(&self) -> Style {
        let quoted = self
            .containers
            .iter()
            .any(|c| matches!(c, Container::Quote));
        let base = if quoted {
            theme::md_quote()
        } else {
            Style::new()
        };
        self.styles.iter().fold(base, |s, (_, next)| s.patch(*next))
    }

    /// 把收着的行内片段排出来。独占一行的「标题 (地址)」改写成链接（蓝图第 9 条）：
    /// 段落、列表项都走这里，所以列表里的也认。
    fn flush(&mut self) {
        self.close_open_tags();
        let pieces = self.take_pieces();
        if !pieces.is_empty() {
            self.emit_from(links::relink_title(pieces), true, true);
        }
    }

    fn emit(&mut self, pieces: Vec<Piece>, copy: bool) {
        self.emit_from(pieces, copy, true);
    }

    /// 同 [`Renderer::emit`]；`first` 是这一段的头一块（列表的记号只在头一行）。
    fn emit_from(&mut self, pieces: Vec<Piece>, copy: bool, first: bool) {
        let room = self.room();
        let centered = self.centered.iter().any(|c| *c);
        for (i, folded) in fold(&pieces, room).into_iter().enumerate() {
            let mut lead = self.lead(first && i == 0);
            // 居中：左边补空格，放在引子里（复制时不带，链接的列不用挪）。
            if centered {
                let used = folded.spans.iter().map(Span::width).sum::<usize>();
                let pad = usize::from(room).saturating_sub(used) / 2;
                lead.push(Span::raw(" ".repeat(pad)));
            }
            self.out.push(MdLine {
                lead,
                folded,
                copy,
                details: None,
            });
        }
    }

    /// 已经套了 [`NESTING`] 层：再来的引用、列表的一项、`<details>` 不再往里套。
    fn deep(&self) -> bool {
        self.beyond > 0 || self.containers.len() + self.untitled() >= NESTING
    }

    /// 过了上限的一项除了记号还没有字（`- - - … x`，一行里每个 `- ` 开一层）：下一层列表、下一项不另起一行，记号接着
    /// 写在这一行（审计 L-5，2026-12-04：原来每个记号排成一行、每行带满 [`NESTING`] 层的引子，内存是输入的约 2000 倍）。
    /// 一项有了字的照旧另起一行（每层一行写的深列表照原来排）。
    fn bare(&self) -> bool {
        self.bare == Some(self.pieces.len())
    }

    /// 引用、列表的一项收尾：过了上限没套的先收（[`Renderer::beyond`]），不然拿掉最里面一层。
    fn pop_container(&mut self) {
        if self.beyond > 0 {
            self.beyond -= 1;
        } else {
            self.containers.pop();
        }
    }

    fn finish(mut self) -> Vec<MdLine> {
        self.flush();
        self.close_all_details();
        while self.out.last().is_some_and(MdLine::is_blank) {
            self.out.pop();
        }
        self.out
    }
}

#[cfg(test)]
mod speed;
#[cfg(test)]
mod tests;
