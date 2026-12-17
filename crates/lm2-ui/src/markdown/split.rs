//! 回答还在流的时候只排后面没定下来的那一截（帮手四十）：前面一截已经定下来、后面的字
//! 再也改不了它的排版，排好的行记下来（`ui/live_rows.rs`），每帧只把后面那一截交给 pulldown-cmark，排出来接在后面。
//!
//! **切口**（[`Watch`]）只切在顶层一块的开头，并且同时满足：
//! 1. 前面那一块是段落、标题、收了尾的围栏代码块、表格或分隔线。列表（后面隔空行接着同一个列表，整个列表变松）、引用、缩进
//!    代码块（隔空行还能接着）、HTML 块、脚注都不切在它们后面。
//! 2. 这一块从一行的开头起（前面只有缩进的空格），上一行是整行空白、在前一块收尾以后：setext 标题的 `===`、表格的分隔行、
//!    懒接续都只认紧挨着的下一行，隔了一个空行就接不上前面那一块。
//! 3. 排版的状态在这里是干净的：不在引用、列表、`<details>`、居中的 HTML、`<svg>` 里，没有开着的行内样子、链接、表格、代码块。
//!    这一截以前排出来的最后一行不是空行（后面那一截从「上一行是这一行」接着排，空不空行照它定）。
//! 4. 整段（前一截加后一截，展开制表符以后）没有引用式链接、脚注的定义（后面才出现的定义改前面的链接；照解析出来的认），
//!    代码块外面没有 `\[`、`\(`，也不同时有 `](` 和 `$`（`dollars.rs` 跨着块换写法、认链接地址）。有这几样的，照整段排
//!    （[`Marks`]）。
//! 5. 原文这一截里没有 kitty 的图格字（`tabs.rs` 去掉它时连后面零宽的字一起去掉，可能吃掉换行，展开前后的行对不上）。
//!
//! 前一截的状态里还要带到后一截的只有三样（[`Seed`]）：最后一行、见过几个 `<details>`（编号接着数）、行内样子的编号。
//! 拿不准的一律不切；`tests/split.rs` 拿一批回答在每一个字的位置截断，比「切开排再接起来」和「整段排」一字不差。

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag};

use super::{Kit, MdLine, Renderer, Sink, blocks, dollars};

/// 交给 pulldown-cmark 的选项。
const OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_MATH)
    .union(Options::ENABLE_FOOTNOTES);

/// 前一截排完时要带到后一截的：最后一行（块与块之间空不空行照它定）、见过几个 `<details>`、行内样子用到第几个编号，
/// 和前一截末尾 `dollars.rs` 认的围栏（后一截接着认哪些行在代码块外面，[`Marks`]）。
#[derive(Debug, Clone)]
pub struct Seed {
    last: MdLine,
    details_seen: usize,
    style_seq: u32,
    fence: dollars::Fence,
    /// 切在一个没收尾的围栏代码块中间（[`Watch`] 开头的说明）：接着排要的。
    code: Option<Resume>,
}

/// 从一个没收尾的围栏代码块中间接着排要的：开头那一行围栏（连缩进、语言、换行，原样），着色走到哪了。后一截前面补上这一行
/// 再交给 pulldown-cmark，它就照同一个代码块认后面的行（去掉一样多的缩进、认一样的收尾）。
#[derive(Debug, Clone)]
struct Resume {
    fence: String,
    state: super::code::State,
}

/// 几样会让后面的字改动前面排版的写法在不在（展开制表符以后的字里）。前后两截各记各的，合起来看。
///
/// 2026-11-28 帮手八十七（S3）：原来照字找，代码块里的 `]:`（Python 的 `lines[1:]:`、`dict[str, int]:`）、`\(` 也算，一条
/// 回答开头有一段这样的代码，此后每帧整段重排，整条流的代价是平方。现在 `\[`、`\(`、`](`、`$` 只看 `dollars.rs` 自己
/// 会换写法的那些行（它认的代码块外面，围栏照它的认法从前一截接着认），这些行里都没有时它对整段一个字都不换；定义照解析
/// 出来的认（pulldown-cmark 读到的引用式链接的定义、脚注的定义），代码块里的 `]:` 不是定义。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Marks {
    /// `\[`。
    bracket: bool,
    /// `\(`。
    paren: bool,
    /// `](`。
    link: bool,
    /// `$`。
    dollar: bool,
    /// 引用式链接的定义、脚注的定义（照解析出来的）。
    definition: bool,
}

impl Marks {
    /// `text` 里 `dollars.rs` 会换写法的那些行（代码块外面）有哪几样；`fence` 是 `text` 开头时它认的围栏，走完是末尾的。
    /// `definition` 不在这里认，照解析出来的（[`render_tail`]）。
    fn of(text: &str, fence: &mut dollars::Fence) -> Self {
        let mut marks = Self::default();
        for line in text.split_inclusive('\n') {
            if dollars::prose_line(fence, line) {
                marks.bracket |= line.contains("\\[");
                marks.paren |= line.contains("\\(");
                marks.link |= line.contains("](");
                marks.dollar |= line.contains('$');
            }
        }
        marks
    }

    /// 两截合起来。两截在一行的开头接上（前一截以换行结尾），这几样都不会跨在两截中间。
    pub fn and(self, other: Self) -> Self {
        Self {
            bracket: self.bracket || other.bracket,
            paren: self.paren || other.paren,
            link: self.link || other.link,
            dollar: self.dollar || other.dollar,
            definition: self.definition || other.definition,
        }
    }

    /// 有这几样就得整段排：`dollars.rs` 换写法（跨块找收尾、认链接地址）、后面的定义改前面的链接。
    pub fn whole(self) -> bool {
        self.bracket || self.paren || self.definition || (self.link && self.dollar)
    }
}

/// 后一截排出来的：行、这一截的 [`Marks`]，和这一截里最后一个能切的地方。
#[derive(Debug)]
pub struct Tail {
    /// 排好的行，接在前一截后面（前一截的最后一行不在里面）。
    pub lines: Vec<MdLine>,
    /// 这一截（展开制表符以后）有哪几样。
    pub marks: Marks,
    /// 这一截里最后一个能切的地方；没有的是 `None`。
    pub cut: Option<Cut>,
}

/// 这一截里能切的地方：切口以前的那几行以后不会再变。
#[derive(Debug)]
pub struct Cut {
    /// 切在这一截原文的第几个字节（一行的开头）。
    pub at: usize,
    /// 切口以前有几行（[`Tail::lines`] 的前几行）。
    pub lines: usize,
    /// 从切口接着排要带上的。
    pub seed: Seed,
    /// 切口以前那一截的 [`Marks`]。
    pub marks: Marks,
}

/// 把回答的后一截（`tail`，原文里一行的开头起，到现在收到的末尾）排成行：`seed` 是前一截带过来的，没有的是从头排。
/// 不带 `seed` 时排出来的行和 [`super::render`] 一样。
pub fn render_tail(
    tail: &str,
    width: u16,
    kit: &Kit,
    flipped: &[usize],
    seed: Option<&Seed>,
) -> Tail {
    let expanded = crate::tabs::expand(tail, kit.tab);
    let mut r = Renderer::new(width, kit, flipped);
    let Run {
        start,
        mut marks,
        text,
        pre,
        watch,
    } = run(&mut r, &expanded, seed);
    let seeded = r.spill.seeded;
    let text = &*text;
    marks.definition = !watch.defs.is_empty();
    let spot = code_spot(&r, &watch, text, seeded).or(watch.cut);
    let mut lines = r.finish();
    // 带过来的那一行不是空行，收尾去空行时不会被去掉：它在最前面。
    if seeded == 1 && !lines.is_empty() {
        lines.remove(0);
    }
    // 要整段排的不切：`dollars` 换过写法，展开以后的字和交给解析的字不是同一份。
    let cut = spot.filter(|_| !marks.whole()).and_then(|spot| {
        let spot_at = spot.at.checked_sub(pre)?;
        let newlines = expanded.as_bytes()[..spot_at]
            .iter()
            .filter(|&&b| b == b'\n')
            .count();
        let at = line_start(tail, newlines)?;
        if !crate::tabs::keeps_lines(&tail[..at]) {
            return None;
        }
        let last = lines.get(spot.lines.checked_sub(1)?)?.clone();
        let mut fence = start;
        let mut marks = Marks::of(&expanded[..spot_at], &mut fence);
        marks.definition = watch.defs.iter().any(|&d| d < spot.at);
        Some(Cut {
            at,
            lines: spot.lines,
            seed: Seed {
                last,
                details_seen: spot.details_seen,
                style_seq: spot.style_seq,
                fence,
                code: spot.resume,
            },
            marks,
        })
    });
    Tail { lines, marks, cut }
}

/// 同 [`render_tail`]，不找切口：排出来的行不攒着，定下来一行就交给 `sink` 一行（长篇定稿、整段重排时，LR-1）。交给 `sink`
/// 的行接起来和 [`render_tail`] 交回的 `lines` 一样；交回这一截的 [`Marks`]（连同照解析出来的定义）。
pub fn render_rest(
    tail: &str,
    width: u16,
    kit: &Kit,
    flipped: &[usize],
    seed: Option<&Seed>,
    sink: &mut dyn Sink,
) -> Marks {
    let expanded = crate::tabs::expand(tail, kit.tab);
    let mut r = Renderer::new(width, kit, flipped);
    r.spill.sink = Some(sink);
    let Run {
        mut marks, watch, ..
    } = run(&mut r, &expanded, seed);
    marks.definition = !watch.defs.is_empty();
    drop(r.finish());
    marks
}

/// [`render_tail`]、[`render_rest`] 共用的那一段：认几样写法、接上前一截带过来的，把展开制表符以后的这一截交给
/// pulldown-cmark 排进 `r`。
struct Run<'t> {
    /// 这一截开头时 `dollars.rs` 认的围栏。
    start: dollars::Fence,
    /// 这一截有哪几样（定义还没算）。
    marks: Marks,
    /// 交给解析的字（切在代码块中间的，前面补了开头那一行围栏）。
    text: std::borrow::Cow<'t, str>,
    /// 补的那一行围栏有几个字节。
    pre: usize,
    watch: Watch,
}

fn run<'t>(r: &mut Renderer, expanded: &'t str, seed: Option<&Seed>) -> Run<'t> {
    let start = seed.and_then(|s| s.fence);
    let mut fence = start;
    let marks = Marks::of(expanded, &mut fence);
    // 围栏照前一截接着认（同整段排时 `dollars` 走到这里的认法）。
    let text = dollars::dollars_from(expanded, start);
    let seeded = usize::from(seed.is_some());
    r.spill.seeded = seeded;
    if let Some(seed) = seed {
        r.out.push(seed.last.clone());
        r.details_seen = seed.details_seen;
        r.style_seq = seed.style_seq;
    }
    // 切在代码块中间的：前面补上开头那一行围栏（`pre` 个字节），解析出来的位置减掉它。
    let resume = seed.and_then(|s| s.code.as_ref());
    r.resume = resume.map(|c| c.state);
    let pre = resume.map_or(0, |c| c.fence.len());
    let text = match resume {
        Some(c) => std::borrow::Cow::Owned(format!("{}{text}", c.fence)),
        None => text,
    };
    let mut watch = Watch::new(seeded);
    r.drive(&text, Some(&mut watch));
    Run {
        start,
        marks,
        text,
        pre,
        watch,
    }
}

/// 第 `n` 个换行后面那一行从第几个字节起；`n` 是 0 的是开头。
fn line_start(text: &str, n: usize) -> Option<usize> {
    if n == 0 {
        return Some(0);
    }
    text.match_indices('\n').nth(n - 1).map(|(i, _)| i + 1)
}

impl<'a> Renderer<'a> {
    pub(super) fn new(width: u16, kit: &'a Kit, flipped: &'a [usize]) -> Self {
        Renderer {
            width,
            languages: kit.languages,
            scripts: kit.scripts,
            labels: kit.labels,
            addresses: kit.addresses,
            flipped,
            details: Vec::new(),
            details_seen: 0,
            just_titled: false,
            html_open: Vec::new(),
            skip: None,
            code_closed: false,
            resume: None,
            resuming: None,
            code_ends: Vec::new(),
            out: Vec::new(),
            spill: super::sink::Spill::default(),
            containers: Vec::new(),
            lists: Vec::new(),
            styles: Vec::new(),
            md_styles: Vec::new(),
            style_seq: 0,
            link_starts: Vec::new(),
            pieces: Vec::new(),
            code: None,
            table: None,
            fresh_item: false,
            centered: Vec::new(),
            beyond: 0,
            details_beyond: 0,
            quotes_beyond: 0,
            bare: None,
        }
    }

    /// 解析 `text`，一个个事件排进来；给了 `watch` 的，边走边记能切的地方、定义从哪里起。
    pub(super) fn drive(&mut self, text: &str, mut watch: Option<&mut Watch>) {
        #[cfg(test)]
        super::PARSED.with(|c| c.set(c.get() + text.len()));
        // 中日韩文里紧挨着标点的强调：交给解析的是一样长的影子原文，事件里的字换回原字（`cjk.rs`，MD-2）。没有要放宽的照原文。
        let shadow = super::cjk::shadow(text);
        let parsed = shadow.as_ref().map_or(text, |s| s.text.as_str());
        let events = Parser::new_ext(parsed, OPTIONS).into_offset_iter();
        if let Some(watch) = watch.as_deref_mut() {
            // 引用式链接的定义：解析一开头（分块那一遍）就全认出来了。
            let defs = events.reference_definitions().iter();
            watch.defs.extend(defs.map(|(_, def)| def.span.start));
        }
        for (event, range) in events {
            let event = match &shadow {
                Some(shadow) => shadow.restore(event),
                None => event,
            };
            if let Some(watch) = watch.as_deref_mut() {
                watch.see(self, text, &event, &range);
            }
            if self.skips(&event, range.start) || self.svg(text, &event, range.start) {
                continue;
            }
            if matches!(event, Event::End(pulldown_cmark::TagEnd::CodeBlock)) {
                self.code_closed = blocks::closed(&text[range]);
            }
            self.event(event);
        }
    }

    /// 在顶层两块之间，排版的状态是干净的：不在哪一层里，没有收着的字、开着的样子。
    fn clean(&self) -> bool {
        self.containers.is_empty()
            && self.lists.is_empty()
            && self.styles.is_empty()
            && self.md_styles.is_empty()
            && self.link_starts.is_empty()
            && self.pieces.is_empty()
            && self.code.is_none()
            && self.table.is_none()
            && self.html_open.is_empty()
            && self.details.is_empty()
            && self.centered.is_empty()
            && self.skip.is_none()
            && self.beyond == 0
            && self.details_beyond == 0
            && self.quotes_beyond == 0
            && !self.fresh_item
            && !self.just_titled
    }
}

/// 顶层正在走的那一块能不能当切口前面的那一块。
#[derive(Debug, Clone, Copy)]
enum Top {
    /// 段落、标题、表格。
    Safe,
    /// 围栏代码块：收了尾才算。
    Fenced,
    /// 别的。
    Unsafe,
}

/// 能切的一处（在交给解析的字里）。
#[derive(Debug, Clone)]
struct Spot {
    at: usize,
    lines: usize,
    details_seen: usize,
    style_seq: u32,
    /// 切在没收尾的代码块中间的：接着排要的。
    resume: Option<Resume>,
}

/// 边解析边记顶层的块从哪里起、到哪里收，找最后一个能切的地方（见开头的规则）。
pub(super) struct Watch {
    /// 现在套在几层块里。
    depth: usize,
    /// 正在走的顶层那一块。
    open: Top,
    /// 上一块顶层的：能不能当切口前面那一块、在哪里收尾。
    last: Option<(bool, usize)>,
    /// `out` 最前面有几行是前一截带过来的。
    seeded: usize,
    /// 最后一个能切的地方。
    cut: Option<Spot>,
    /// 定义（引用式链接的、脚注的）从哪里起：后面才出现的定义改前面的链接，有的整段排。
    defs: Vec<usize>,
    /// 顶层最后一块是还没收尾的围栏代码块（[`code_spot`]）。
    code: Option<Open>,
}

impl Watch {
    fn new(seeded: usize) -> Self {
        Self {
            depth: 0,
            open: Top::Unsafe,
            last: None,
            seeded,
            cut: None,
            defs: Vec::new(),
            code: None,
        }
    }

    /// 排这个事件以前看一眼。
    fn see(&mut self, r: &Renderer, text: &str, event: &Event, range: &Range<usize>) {
        if let Event::Start(Tag::FootnoteDefinition(_)) = event {
            self.defs.push(range.start);
        }
        match event {
            Event::Start(tag) => {
                if self.depth == 0 {
                    self.consider(r, text, range.start);
                    self.open = match tag {
                        Tag::Paragraph | Tag::Heading { .. } | Tag::Table(_) => Top::Safe,
                        Tag::CodeBlock(CodeBlockKind::Fenced(_)) => Top::Fenced,
                        _ => Top::Unsafe,
                    };
                    self.code = matches!(self.open, Top::Fenced).then(|| Open {
                        line: text[..range.start].rfind('\n').map_or(0, |i| i + 1),
                        clean: r.clean(),
                    });
                }
                self.depth += 1;
            }
            Event::End(_) => {
                self.depth = self.depth.saturating_sub(1);
                if self.depth == 0 {
                    let safe = match self.open {
                        Top::Safe => true,
                        Top::Fenced => blocks::closed(&text[range.clone()]),
                        Top::Unsafe => false,
                    };
                    if safe {
                        self.code = None;
                    }
                    self.last = Some((safe, range.end));
                }
            }
            Event::Rule if self.depth == 0 => {
                self.consider(r, text, range.start);
                self.last = Some((true, range.end));
                self.code = None;
            }
            _ if self.depth == 0 => {
                self.last = Some((false, range.end));
                self.code = None;
            }
            _ => {}
        }
    }

    /// 顶层一块从 `start` 起：在它前面切行不行（开头的第 1～3 条）。
    fn consider(&mut self, r: &Renderer, text: &str, start: usize) {
        let Some((true, end)) = self.last else {
            return;
        };
        let line = text[..start].rfind('\n').map_or(0, |i| i + 1);
        if line == 0 || !text.as_bytes()[line..start].iter().all(|&b| b == b' ') {
            return;
        }
        // 上一行：整行空白，在前一块收尾以后。
        let blank = text[..line - 1].rfind('\n').map_or(0, |i| i + 1);
        if blank < end || !text.as_bytes()[blank..line - 1].iter().all(|&b| b == b' ') {
            return;
        }
        if !r.clean() {
            return;
        }
        let lines = r.out.len().saturating_sub(self.seeded);
        if lines == 0 || r.out.last().is_none_or(MdLine::is_blank) {
            return;
        }
        self.cut = Some(Spot {
            at: line,
            lines,
            details_seen: r.details_seen,
            style_seq: r.style_seq,
            resume: None,
        });
    }
}

#[path = "split_code.rs"]
mod in_code;
#[path = "split_stream.rs"]
mod stream;
use in_code::{Open, code_spot};
pub use stream::Stream;

#[cfg(test)]
#[path = "tests/split.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/sink.rs"]
mod sink_tests;
