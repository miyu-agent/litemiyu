//! 自己写的 Markdown 排版：逐行认块（引用、列表、代码块、表格、标题、段落），块收尾时把行内格式排成 `Line`。
//! 属于 head 层。不建语法树：容器是一个栈，段落攒在一个缓冲里，代码行、表格行来一行排一行。
//! 原文是一行一行喂进来的，排出来的行交给一个只留一截的窗口（`Win`）；沿路在顶层的块边界上记「记号」，
//! 以后可以从任何一个记号接着排，不用看它前面的原文。

use crate::base::split::lean;
use super::geo::rep;
use super::md_table::{self, Table};
use super::style::{BOLD, DECOR, ITALIC, Line, Role, STRIKE, Sty, UNDER};
use super::{code, opt, text, tx, words};
use super::win::{GAP, Mark, Meta, Win};
use crate::base::{fmt, opt::split};

pub(super) const TEXT: Sty = Sty::of(Role::Text);
pub(super) const DIM: Sty = Sty::of(Role::Dim);
/// 引用、列表最多套几层；再深的照原文当字画。
const NESTING: usize = 64;
/// 不知道这一行在源里的偏移（不能在这里记记号）。
pub const NO_OFF: u32 = u32::MAX;

/// 记号的种类：顶层的一块的开头；同上、前一行刚收掉一个无序的列表项；刚收掉一个有序的项（`aux` 是它的编号）；
/// 顶层代码块里的一行（`aux` 是围栏）；顶层表格的一个正文行（`aux` 是表头那一行的偏移）；太长的一段（[`LONG`]）中间的一行。
const AT_BLOCK: u8 = 0;
const AFTER_ITEM: u8 = 1;
const AFTER_NUM: u8 = 2;
const IN_CODE: u8 = 3;
const IN_TABLE: u8 = 4;
const IN_PARA: u8 = 5;
/// 一段字攒到这么多字节还没完，就从下一行起当成接着的另一段：行内格式不跨过去，别的照旧（段里的换行本来就换行）。
pub(super) const LONG: usize = 16 << 10;

/// 整段排（`mi --md` 用；正文是一截一截排的，见 timeline）：`src` 是 Markdown 原文，`width` 是内容宽（列），
/// 排好的行放进 `out`。
pub fn layout(src: &str, width: u16, out: &mut Vec<Line>) {
    let (mut meta, mut marks, mut tab) = (Vec::new(), Vec::new(), Table::default());
    let mut win = Win { rows: out, meta: &mut meta, at: 0, row: 0, lo: 0, hi: usize::MAX, keep: 0 };
    let mut md = Md::new(width, &mut win, &mut marks, &mut tab, Mark::default());
    let mut off = 0;
    // 末尾的换行后面不算还有一行。
    for l in src.strip_suffix('\n').unwrap_or(src).split('\n') {
        md.line(l, off);
        if let Some(from) = md.wants() {
            src[from as usize..].split('\n').all(|l| md.look(l));
            md.fit();
        }
        off += l.len() as u32 + 1;
    }
    md.finish();
}

/// 把 `src` 的 `a..b` 字节连同样式接到 `out`：样式叠上 `attr`，角色是 `swap.0` 的换成 `swap.1`。
pub(super) fn copy(src: &Line, a: usize, b: usize, attr: u8, swap: (Role, Role), out: &mut Line) {
    let mut i = src.spans.partition_point(|s| s.0 as usize <= a);
    let mut at = a;
    while at < b {
        let (end, mut sty) = src.spans[i];
        let end = (end as usize).min(b);
        sty.attr |= attr;
        if sty.role == swap.0 {
            sty.role = swap.1;
        }
        out.push(&src.text[at..end], sty);
        (at, i) = (end, i + 1);
    }
}

/// `copy` 不换角色时用的。
pub(super) const SAME: (Role, Role) = (Role::Text, Role::Text);

/// 一层容器的引子。
#[derive(Clone, Copy)]
enum Lead {
    Quote,
    /// 无序记号和它在第几层列表里。
    Bullet(u8),
    Num(u32),
    Done,
    Todo,
}

/// 开着的一层容器。
struct Cont {
    mark: Lead,
    /// 列表项：续行要缩进几列才算在这一项里。
    indent: u8,
    /// 引子占几列。
    w: u8,
    /// 列表项的记号还没画。
    fresh: bool,
}

enum Leaf {
    None,
    /// 原文行攒在 `buf` 里。
    Para,
    /// 表头和列宽在 `tab` 里，正文行来一行排一行。
    Table,
    /// 代码块开头的围栏，从低到高四个字节：围栏字符、长度、围栏前的缩进；是什么语言、上一行停在哪（见 [`code::paint`]），0 是不着色。
    /// 照原样记在记号里（[`Mark::aux`]）。
    Code(u32),
}

pub struct Md<'o, 'w> {
    pub(super) win: &'o mut Win<'w>,
    marks: &'o mut Vec<Mark>,
    pub(super) tab: &'o mut Table,
    /// 链接的地址要不要记进 `tab`：动过鼠标才用得到。
    pub hand: bool,
    /// 链接的地址写在标题后面：印在 shell 里的点不了，也看不到它指向哪里。
    pub whole: bool,
    /// 要先把一张表格看一遍（见 [`Md::wants`]）：从源里的哪起；看到哪了：0 是轮到表头，1 是分隔行，再往后是 2 加上
    /// 看过的正文行有多少字节。
    want: Option<u32>,
    seen: usize,
    width: usize,
    stack: Vec<Cont>,
    leaf: Leaf,
    /// 段落攒着的原文行；代码块里当展开制表符的草稿。
    pub(super) buf: String,
    /// 行内解析的中间结果（还带着强调记号）和最终结果。
    pub(super) tmp: Line,
    pub(super) il: Line,
    delims: Vec<Delim>,
    pub(super) ranges: Vec<(u32, u32)>,
    /// 排表格用的草稿：一行各格到哪为止、各格折好的行、每格的第一行在其中的下标。
    pub(super) ends: Vec<usize>,
    pub(super) parts: Vec<(usize, usize)>,
    pub(super) first: Vec<usize>,
    /// 下一行前面要先画的空行（带着当时各层的引子）。
    gap: Option<Line>,
    /// 从记号接着排：记号前面那一行刚收掉的列表项（下一行可能是同一个列表的下一项）。
    carry: Option<Lead>,
    /// 上一行、这一行在源里的偏移。
    offs: (u32, u32),
    /// 洗过的这一行（原文里有转义序列、控制字符时才用）。
    raw: String,
    /// 表格的头一个正文行还没画。
    pub(super) first_row: bool,
}

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

/// 行首的空白占几列。制表符算 4 列：这是 Markdown 认缩进的规矩，和画成几个空格（`tui.tab`）无关。
fn indent(s: &str) -> usize {
    s.bytes().take_while(|b| matches!(b, b' ' | b'\t')).map(|b| if b == b'\t' { 4 } else { 1 }).sum()
}

/// 去掉行首至多 `cols` 列的空白。
fn skip(s: &str, cols: usize) -> &str {
    let mut n = 0;
    for (i, b) in s.bytes().enumerate() {
        if n >= cols || (b != b' ' && b != b'\t') {
            return &s[i..];
        }
        n += if b == b'\t' { 4 } else { 1 };
    }
    ""
}

/// 列表记号：交回有序列表的编号（无序是 `None`）和记号的字节数。
fn marker(t: &str) -> Option<(Option<u32>, usize)> {
    let b = t.as_bytes();
    let d = b.iter().take_while(|c| c.is_ascii_digit()).count();
    let (num, len) = match b.first()? {
        b'-' | b'*' | b'+' => (None, 1),
        _ if (1..=9).contains(&d) && matches!(b.get(d), Some(b'.' | b')')) => (Some(fmt::parse_u64(&t[..d])? as u32), d + 1),
        _ => return None,
    };
    matches!(b.get(len), None | Some(b' ' | b'\t')).then_some((num, len))
}

/// 围栏代码块的开头：围栏字符和长度。
fn fence(t: &str) -> Option<(u8, usize)> {
    let ch = *t.as_bytes().first()?;
    let n = t.bytes().take_while(|&b| b == ch).count();
    ((ch == b'`' || ch == b'~') && n >= 3 && !(ch == b'`' && t[n..].contains('`'))).then_some((ch, n))
}

/// `#` 标题的级别。
fn hashes(t: &str) -> Option<usize> {
    let n = t.bytes().take_while(|&b| b == b'#').count();
    ((1..=6).contains(&n) && matches!(t.as_bytes().get(n), None | Some(b' ' | b'\t'))).then_some(n)
}

/// 分隔线：三个以上同一种 `-`、`*`、`_`，中间可以有空格。
fn is_rule(t: &str) -> bool {
    let ch = t.as_bytes()[0];
    matches!(ch, b'-' | b'*' | b'_') && t.bytes().all(|b| b == ch || b == b' ') && t.bytes().filter(|&b| b == ch).count() >= 3
}

/// 这一行会不会另起一块（是的话不能当上一段的续行）。`t` 不空、不以空白开头。
pub(super) fn block_start(t: &str) -> bool {
    t.starts_with('>') || hashes(t).is_some() || fence(t).is_some() || is_rule(t) || marker(t).is_some()
}

impl<'o, 'w> Md<'o, 'w> {
    /// 从记号 `from` 接着排（从头排就给默认的记号）：`width` 是内容宽（列），排好的行交给 `win`（它的行号调用方已经
    /// 拨到记号那里），行里带列表记号和引用竖线。折在空白上的行，那个空白留在行末（复制时接得回去），这样的行会比
    /// `width` 多出行末的空白。沿路的记号记进 `marks`；`tab` 是留着的那张表格的列宽，从表格中间接着排时用。
    /// 用法：原文一行一行给 [`Md::line`]，最后 [`Md::finish`]；刚建好和每喂一行以后看一下 [`Md::wants`]。
    #[inline(never)] // 内联的话，平常走的代码里多抄一份
    pub fn new(width: u16, win: &'o mut Win<'w>, marks: &'o mut Vec<Mark>, tab: &'o mut Table, from: Mark) -> Md<'o, 'w> {
        let mut md = Md {
            win,
            marks,
            tab,
            hand: false,
            whole: false,
            want: None,
            seen: 0,
            width: width.max(1) as usize,
            stack: Vec::new(),
            leaf: Leaf::None,
            buf: String::new(),
            tmp: Line::new(),
            il: Line::new(),
            delims: Vec::new(),
            ranges: Vec::new(),
            ends: Vec::new(),
            parts: Vec::new(),
            first: Vec::new(),
            gap: None,
            carry: None,
            offs: (NO_OFF, NO_OFF),
            raw: String::new(),
            first_row: false,
        };
        match from.kind {
            AFTER_ITEM => md.carry = Some(Lead::Bullet(0)),
            AFTER_NUM => md.carry = Some(Lead::Num(from.aux)),
            IN_PARA => md.leaf = Leaf::Para,
            IN_CODE => md.leaf = Leaf::Code(from.aux),
            IN_TABLE => {
                md.leaf = Leaf::Table;
                // 手里留着的不是这张表：从表头那一行起重新看一遍。
                if md.tab.at != Some(from.aux) {
                    md.want = Some(from.aux);
                }
            }
            _ => {}
        }
        md
    }

    /// 顶层的块边界：记一个记号。最新的两处总留着（还在长的原文每次从末尾接着排，最后一处又可能跟着没写完的
    /// 那一行作废）；再往前的，和它前面那一处隔不到 `GAP` 就不留。表格前面的那一处例外：表格没收尾的时候
    /// 它里面的记号都不作数，要从它排起。
    fn note(&mut self, off: u32, kind: u8, aux: u32) {
        if off != NO_OFF && self.stack.is_empty() && self.marks.last().is_none_or(|m| m.off < off) {
            let n = self.marks.len();
            if n >= 3 && self.marks[n - 2].off - self.marks[n - 3].off < GAP && (self.marks[n - 2].kind == IN_TABLE || self.marks[n - 1].kind != IN_TABLE) {
                self.marks.remove(n - 2);
            }
            self.marks.push(Mark { off, rows: self.win.row.min(u16::MAX as usize - 1) as u16, kind, aux });
        }
    }

    /// 停在代码块里的，从这里接着排的记号；不在的是从头排。
    #[cold]
    pub fn fence(&self) -> Mark {
        match self.leaf {
            Leaf::Code(f) => Mark { kind: IN_CODE, aux: f, ..Mark::default() },
            _ => Mark::default(),
        }
    }

    /// 从代码块里接着排、上边框却没有画过的：先画出来。
    #[cold]
    pub fn frame(&mut self) {
        let leaf = std::mem::replace(&mut self.leaf, Leaf::None);
        self.line("```", NO_OFF);
        self.leaf = leaf;
    }

    /// 没收尾、列宽也还没定的表格的表头在源里的偏移：后面再来一行，这张表里已经排的行都可能变，表头以后的记号不作数。
    pub fn loose(&self) -> Option<u32> {
        self.tab.at.filter(|_| matches!(self.leaf, Leaf::Table) && !self.tab.settled)
    }

    /// 原文都喂完了：没收尾的块照到此为止画。交回这时的 [`Md::loose`]。
    pub fn finish(&mut self) -> Option<u32> {
        let open = self.loose();
        if let Leaf::Para = self.leaf {
            // 流到一半的表格：最后一行以 `|` 开头就先当表头画；分隔行还没写完（只有 `|:- `）时只画它上面的表头。
            // 这样表格从第一个格子起就是表格的样子，不会先露出一行竖线再变。
            let last = self.buf.rfind('\n').map_or(0, |i| i + 1);
            let prev = self.buf[..last.saturating_sub(1)].rfind('\n').map_or(0, |i| i + 1);
            if last > 0 && self.buf[prev..].starts_with('|') && self.buf[last..].bytes().all(|b| b"|:- ".contains(&b)) {
                self.buf.truncate(last - 1);
                self.table(prev, false);
            } else if self.buf[last..].starts_with('|') {
                self.table(last, false);
            }
        }
        self.close_leaf();
        self.pop(0);
        open
    }

    /// 开着的容器从外到里认领这一行：交回去掉各层引子以后的字、认领了几层。
    fn claim<'a>(&self, line: &'a str) -> (&'a str, usize) {
        let (mut rest, mut keep) = (line, 0);
        for c in &self.stack {
            if let Lead::Quote = c.mark {
                let Some(r) = rest.trim_start_matches(' ').strip_prefix('>') else {
                    break;
                };
                rest = r.strip_prefix(' ').unwrap_or(r);
            } else if !blank(rest) {
                if indent(rest) < c.indent as usize {
                    break;
                }
                rest = skip(rest, c.indent as usize);
            }
            keep += 1;
        }
        (rest, keep)
    }

    /// 处理一行原文（不带换行符）；`off` 是它在源里的偏移（不知道就给 `NO_OFF`）。转义序列和控制字符先洗掉
    /// （制表符留着，各种块照自己的规矩展开），后面的排版只见到洗过的字。
    pub fn line(&mut self, line: &str, off: u32) {
        let mut raw = std::mem::take(&mut self.raw);
        self.tidy_line(text::tidy(line.strip_suffix('\r').unwrap_or(line), &mut raw), off);
        self.raw = raw;
    }

    fn tidy_line(&mut self, line: &str, off: u32) {
        self.offs = (self.offs.1, off);
        let (mut rest, keep) = self.claim(line);
        let all = keep == self.stack.len();
        if let Leaf::Code(f) = self.leaf
            && all
        {
            self.note(off, IN_CODE, f);
            let t = rest.trim_start_matches(' ');
            let n = t.bytes().take_while(|&b| b == f as u8).count();
            if n >= (f >> 8) as u8 as usize && blank(&t[n..]) {
                self.close_leaf();
            } else {
                self.code_line(skip(rest, (f >> 16) as u8 as usize));
                if f >> 24 > 0 {
                    self.tint(f);
                }
            }
            return;
        }
        if !all {
            // 懒接续：没带容器记号，但只是上一段的下一行。
            if let Leaf::Para = self.leaf
                && !blank(rest)
                && !block_start(rest.trim_start())
            {
                self.buf.push('\n');
                self.buf.push_str(rest.trim());
                return;
            }
            self.close_leaf();
        }
        let mut popped = self.pop(keep).or(self.carry.take());
        if blank(rest) {
            self.close_leaf();
            return;
        }
        // 顶层、前面的块都收了尾：从这里往后的排版不依赖前文，只要记得刚收掉的是不是列表项（这一行可能接着编号）。
        if let Leaf::None = self.leaf {
            match popped {
                Some(Lead::Num(n)) => self.note(off, AFTER_NUM, n),
                Some(Lead::Bullet(_) | Lead::Done | Lead::Todo) => self.note(off, AFTER_ITEM, 0),
                _ => self.note(off, AT_BLOCK, 0),
            }
        }
        loop {
            let ind = indent(rest);
            let t = rest.trim_start();
            match self.leaf {
                Leaf::Para => {
                    // 上一段下面的一行 `===`、`---` 把它变成标题。至少两个字符：单独一个 `-` 多半是列表项刚写了个头。
                    let u = t.trim_end().as_bytes();
                    if u.len() > 1 && (u.iter().all(|&b| b == b'=') || u.iter().all(|&b| b == b'-')) {
                        self.leaf = Leaf::None;
                        let buf = std::mem::take(&mut self.buf);
                        self.heading(if u[0] == b'=' { 1 } else { 2 }, &buf);
                        self.buf = buf;
                        return;
                    }
                    let head = self.buf.rfind('\n').map_or(0, |i| i + 1);
                    if md_table::is_delim(t, md_table::cells(&self.buf[head..]).count()) {
                        return self.table(head, true);
                    }
                }
                Leaf::Table if block_start(t) => self.close_leaf(),
                Leaf::Table => {
                    if !self.first_row
                        && let Some(at) = self.tab.at
                    {
                        self.note(off, IN_TABLE, at);
                    }
                    return md_table::row(self, t);
                }
                _ => {}
            }
            let para = matches!(self.leaf, Leaf::Para);
            let nest = self.stack.len() < NESTING;
            if let Some(r) = t.strip_prefix('>')
                && nest
            {
                self.close_leaf();
                self.gap();
                self.stack.push(Cont { mark: Lead::Quote, indent: 0, w: 2, fresh: false });
                rest = r.strip_prefix(' ').unwrap_or(r);
                popped = None;
            } else if is_rule(t) {
                self.close_leaf();
                self.gap();
                let room = self.lead().1;
                if let Some(mut l) = self.open() {
                    rep(&mut l, "─", (self.width / 3).clamp(16, 40).min(room), DIM);
                    self.put(l);
                }
                return;
            } else if let Some((num, len)) = marker(t)
                && nest
                // 段落中间只有非空的无序项和从 1 起的有序项能打断它。
                && !(para && (blank(&t[len..]) || num.is_some_and(|n| n != 1)))
            {
                self.close_leaf();
                let level = self.stack.iter().filter(|c| !matches!(c.mark, Lead::Quote)).count();
                // 紧接着刚收掉的同一种列表项：是同一个列表，编号接着数。
                let (mut mark, sibling) = match (num, popped.take()) {
                    (Some(_), Some(Lead::Num(p))) => (Lead::Num(p.saturating_add(1)), true),
                    (Some(n), _) => (Lead::Num(n), false),
                    (None, p) => (Lead::Bullet(level as u8), matches!(p, Some(Lead::Bullet(_) | Lead::Done | Lead::Todo))),
                };
                if !sibling && level == 0 {
                    self.gap();
                }
                let after = &t[len..];
                let pad = if blank(after) || indent(after) > 4 { 1 } else { indent(after) };
                rest = skip(after, pad);
                for (tag, m) in [("[ ]", Lead::Todo), ("[x]", Lead::Done), ("[X]", Lead::Done)] {
                    if let Some(r) = rest.strip_prefix(tag)
                        && num.is_none()
                        && matches!(r.as_bytes().first(), None | Some(b' '))
                    {
                        (mark, rest) = (m, r.trim_start());
                    }
                }
                let mut w = 2;
                if let Lead::Num(mut n) = mark {
                    while n > 0 {
                        (n, w) = (n / 10, w + 1);
                    }
                    w = w.max(3);
                }
                self.stack.push(Cont { mark, indent: (ind + len + pad).min(255) as u8, w, fresh: true });
            } else if let Some((ch, n)) = fence(t) {
                self.close_leaf();
                self.gap();
                let room = self.lead().1;
                let hue = if t.len() > n { code::find(t) } else { 0 };
                self.leaf = Leaf::Code(ch as u32 | (n.min(255) as u32) << 8 | (ind.min(255) as u32) << 16 | hue << 24);
                if let Some(mut l) = self.open() {
                    let at = l.text.len();
                    // 「╭─ code 语言 ───」，窄的时候截：语言名截到放得下，再窄连「code」一起截。
                    l.text.push_str("╭─ code ");
                    if let Some(lang) = t[n..].split_whitespace().next() {
                        l.text.push_str(lang);
                        l.text.push(' ');
                    }
                    text::cut(&mut l.text, at, room);
                    l.spans.push((l.text.len() as u32, DIM));
                    let used = text::width(&l.text[at..]);
                    rep(&mut l, "─", room.saturating_sub(used), DIM);
                    l.lead = DECOR;
                    self.put(l);
                }
                return;
            } else if let Some(n) = hashes(t) {
                self.close_leaf();
                // 标题末尾的一串 `#` 是收尾记号。
                let body = t[n..].trim();
                let open = body.trim_end_matches('#');
                let body = if open.is_empty() || open.ends_with(' ') { open } else { body };
                return self.heading(n, body.trim_end());
            } else {
                break;
            }
            if blank(rest) {
                return;
            }
        }
        let para = matches!(self.leaf, Leaf::Para);
        if para && self.buf.len() < LONG {
            if !self.buf.is_empty() {
                self.buf.push('\n');
            }
        } else {
            if para {
                self.close_leaf();
                self.note(off, IN_PARA, 0);
            } else {
                self.gap();
            }
            self.leaf = Leaf::Para;
            self.buf.clear();
        }
        self.buf.push_str(rest.trim());
    }

    /// 段落的最后一行其实是表头（`buf` 里从 `head` 起）：它前面的照段落排掉。`delim`：这一行是它的分隔行，
    /// 后面的正文行要先看一遍才知道列宽；不是的话（流到一半）这张表只有表头。
    fn table(&mut self, head: usize, delim: bool) {
        let buf = std::mem::take(&mut self.buf);
        if head > 0 {
            self.text(&buf[..head - 1], self.plain());
        }
        self.leaf = Leaf::Table;
        self.first_row = true;
        md_table::begin(self, &buf[head..], Some(self.offs.0).filter(|&at| delim && at != NO_OFF));
        self.buf = buf;
        if delim && self.offs.1 != NO_OFF {
            (self.want, self.seen) = (Some(self.offs.1), 1);
        } else {
            self.fit();
        }
    }

    /// 表格的列宽要看完整张表才定。交回 `Some(从哪)` 时，调用方把源里从那里起的行一行一行给 [`Md::look`]，
    /// 到它交回 false（或者源到头）为止，再调 [`Md::fit`]，然后才接着喂后面的行。看的时候只记列宽，不留内容。
    pub fn wants(&self) -> Option<u32> {
        self.want
    }

    pub fn look(&mut self, line: &str) -> bool {
        let mut raw = std::mem::take(&mut self.raw);
        let seen = self.look_tidy(text::tidy(line.strip_suffix('\r').unwrap_or(line), &mut raw));
        self.raw = raw;
        seen
    }

    fn look_tidy(&mut self, line: &str) -> bool {
        let (rest, keep) = self.claim(line);
        let t = rest.trim_start();
        let seen = self.seen;
        self.seen += if seen < 2 { 1 } else { line.len() };
        match seen {
            // 头两行是表头和分隔行：从表格中间接着排、手里没有这张表的时候才会重新读到表头。
            0 => md_table::begin(self, t, self.want),
            1 => md_table::aligns(self, t),
            // 表格到哪为止：和 `line` 里收掉表格的三种情况一样。
            _ if keep < self.stack.len() || blank(rest) || block_start(t) => return false,
            // 看够了：前面的行都收全了，列宽就照它们定。
            _ if seen >= md_table::LOOK => {
                self.tab.settled = true;
                return false;
            }
            _ => md_table::widen(self, t),
        }
        true
    }

    pub fn fit(&mut self) {
        (self.want, self.seen) = (None, 0);
        md_table::fit(self);
        // 刚认出来的表：画上框线和表头。
        if self.first_row {
            md_table::open(self);
        }
    }

    fn close_leaf(&mut self) {
        match std::mem::replace(&mut self.leaf, Leaf::None) {
            Leaf::None => {}
            Leaf::Para => {
                let buf = std::mem::take(&mut self.buf);
                self.text(&buf, self.plain());
                self.buf = buf;
            }
            Leaf::Table => md_table::close(self),
            Leaf::Code(_) => {
                let room = self.lead().1;
                if let Some(mut l) = self.open() {
                    rep(&mut l, "─", room, DIM);
                    l.lead = DECOR;
                    self.put(l);
                }
            }
        }
    }

    /// 收掉第 `keep` 层以里的容器，交回最后收掉的那一层的记号。
    fn pop(&mut self, keep: usize) -> Option<Lead> {
        let mut last = None;
        while self.stack.len() > keep {
            // 空的列表项也要把记号画出来。
            if self.stack.last().is_some_and(|c| c.fresh)
                && let Some(l) = self.open()
            {
                self.put(l);
            }
            last = self.stack.pop().map(|c| c.mark);
        }
        // 没画出字的块留下的空行带着已经收掉的容器的引子，不要了；下一块自己会要。
        if last.is_some() {
            self.gap = None;
        }
        last
    }

    /// 窄窗口里外层的引子少画几层（最里面一层总画），给字留 10 列：交回从第几层画起、内容还剩几列。
    pub(super) fn lead(&self) -> (usize, usize) {
        let floor = 10.min(self.width / 2);
        let mut used: usize = self.stack.iter().map(|c| c.w as usize).sum();
        let mut from = 0;
        while from + 1 < self.stack.len() && used + floor > self.width {
            used -= self.stack[from].w as usize;
            from += 1;
        }
        (from, self.width.saturating_sub(used).max(1))
    }

    /// 新的一行，先画好各层容器的引子。
    fn start(&mut self) -> Line {
        let from = self.lead().0;
        let mut l = Line::new();
        for (i, c) in self.stack.iter_mut().enumerate() {
            let fresh = std::mem::take(&mut c.fresh);
            if i < from {
                continue;
            }
            let accent = Sty::of(Role::Accent);
            match c.mark {
                Lead::Quote => l.push("│ ", DIM),
                _ if !fresh => rep(&mut l, " ", c.w as usize, TEXT),
                Lead::Bullet(d) => l.mark(words::nth_char(opt::ICON_BULLETS.text(tx::BULLETS), d.min(2) as usize), accent),
                Lead::Done => l.mark(opt::ICON_CHECKED.char(), accent),
                Lead::Todo => l.mark(opt::ICON_UNCHECKED.char(), accent),
                Lead::Num(n) => {
                    let mut s = String::new();
                    fmt::num(n as u64, &mut s);
                    s.push_str(". ");
                    l.push(&s, accent);
                }
            }
        }
        l.lead = l.text.len() as u16;
        l
    }

    /// 下一块前面要空一行（引子照现在这几层，先要的算数）；列表项里的第一块紧跟在记号后面，不空。
    pub(super) fn gap(&mut self) {
        if self.gap.is_none() && !self.stack.iter().any(|c| c.fresh) {
            let g = self.start();
            self.gap = Some(if blank(&g.text) { Line::new() } else { g });
        }
    }

    /// 要画下一行了：欠着的空行先算上（空行到真有下一行时才画，所以文末不会留空行；最前面也不留）。
    /// 这一行落在要的那一截里就交回画好引子的行，画完用 [`Md::put`] 交出去；在外面的只数不画，交回 `None`。
    pub(super) fn open(&mut self) -> Option<Line> {
        if let Some(g) = self.gap.take()
            && self.win.row > 0
        {
            self.win.push(g, Meta::default());
        }
        if self.win.skip() {
            self.stack.iter_mut().for_each(|c| c.fresh = false);
            return None;
        }
        Some(self.start())
    }

    pub(super) fn put(&mut self, l: Line) {
        self.win.push(l, Meta::default());
    }

    /// 不在强调、代码、链接里的字用的样式：引用里是引用色加斜体。
    pub(super) fn plain(&self) -> Sty {
        if self.stack.iter().any(|c| matches!(c.mark, Lead::Quote)) { Sty::of(Role::Quote).with(ITALIC) } else { TEXT }
    }

    fn heading(&mut self, level: usize, body: &str) {
        self.gap();
        self.text(body, Sty::of(Role::Heading).with(if level == 1 { BOLD | UNDER } else { BOLD }));
    }

    /// 排一段带行内格式的字。
    fn text(&mut self, s: &str, base: Sty) {
        self.il.text.clear();
        self.il.spans.clear();
        self.inline(s, base, false);
        let il = std::mem::replace(&mut self.il, Line::new());
        self.flow(&il);
        self.il = il;
    }

    /// 把排好行内格式的一段按内容宽折行画出来；`\n` 是硬换行。
    pub(super) fn flow(&mut self, src: &Line) {
        if src.text.is_empty() {
            return;
        }
        let room = self.lead().1;
        let mut ranges = std::mem::take(&mut self.ranges);
        let mut from = 0;
        for seg in src.text.split('\n') {
            text::wrap(seg, room, &mut ranges);
            for (k, &(a, b)) in ranges.iter().enumerate() {
                if let Some(mut l) = self.open() {
                    copy(src, from + a as usize, from + b as usize, 0, SAME, &mut l);
                    l.joined = k > 0;
                    self.put(l);
                }
            }
            from += seg.len() + 1;
        }
        self.ranges = ranges;
    }

    fn code_line(&mut self, s: &str) {
        let mut buf = std::mem::take(&mut self.buf);
        buf.clear();
        let mut col = 0;
        for c in s.chars() {
            if c == '\t' {
                let tab = opt::TAB.get() as usize;
                let n = tab - col % tab;
                buf.extend(std::iter::repeat_n(' ', n));
                col += n;
            } else {
                buf.push(c);
                col += text::char_width(c) as usize;
            }
        }
        if buf.is_empty() {
            buf.push(' ');
        }
        let room = self.lead().1;
        let mut ranges = std::mem::take(&mut self.ranges);
        text::wrap(&buf, room, &mut ranges);
        for (k, &(a, b)) in ranges.iter().enumerate() {
            if let Some(mut l) = self.open() {
                l.push(&buf[a as usize..b as usize], TEXT);
                l.joined = k > 0;
                self.put(l);
            }
        }
        (self.buf, self.ranges) = (buf, ranges);
    }

    /// 刚照平常的字排好的一行代码，照语言着色：原文还在 `buf` 里，折成的几行在 `ranges` 里。只给落在要的那一截里的几行着色，别的只看停在哪。
    #[cold]
    #[inline(never)]
    fn tint(&mut self, f: u32) {
        let n = self.ranges.len();
        let [lo, hi] = [self.win.lo, self.win.hi].map(#[cold] |r| r.saturating_add(n).saturating_sub(self.win.row).min(n));
        let show = if lo < hi { (self.ranges[lo].0, self.ranges[hi - 1].1) } else { (0, 0) };
        let mut line = core::mem::take(&mut self.tmp);
        line.spans.clear();
        core::mem::swap(&mut line.text, &mut self.buf);
        let hue = code::paint(f >> 24, &line.text, show, &mut line.spans);
        self.leaf = Leaf::Code(f & 0xff_ffff | hue << 24);
        // 每一行自己的分段先接在整行的后面，数清了再抄过去：留着的正好那么长。
        let all = line.spans.len();
        for (l, &(a, b)) in self.win.rows.iter_mut().rev().zip(self.ranges[lo..hi].iter().rev()) {
            // 字和引子留着，只换后面的分段。
            let from = l.text.len() as u32 - (b - a);
            if l.spans.pop().is_some() && from > l.spans.last().map_or(0, #[cold] |s| s.0) {
                l.spans.push((from, TEXT));
            }
            line.spans.truncate(all);
            let (mut at, mut k) = (a, line.spans.partition_point(#[cold] |s| s.0 <= a));
            while at < b {
                let (end, sty) = line.spans[k];
                let end = end.min(b);
                // 空格看不出颜色，跟着这一行里的前一段：分段少了，留着的、写给终端的都跟着少。
                let blank = line.text.as_bytes()[at as usize..end as usize].iter().all(#[cold] |&c| c == b' ');
                match line.spans[all..].last_mut() {
                    Some(last) if blank || last.1 == sty => last.0 = from + end - a,
                    _ => line.spans.push((from + end - a, sty)),
                }
                (at, k) = (end, k + 1);
            }
            l.spans.reserve_exact(line.spans.len() - all);
            l.spans.extend_from_slice(&line.spans[all..]);
        }
        core::mem::swap(&mut line.text, &mut self.buf);
        self.tmp = line;
    }

    /// 刚扫完的 `s` 里每个链接的地址记进 `tab`，中间结果里它的字记下是第几个。
    #[cold]
    #[inline(never)]
    fn addresses(&mut self, s: &str) {
        // 走过的段里的地址攒到一半，把没有用的放掉，给这一段让出地方。
        self.tab.sweep(self.win.rows, &self.il, 128);
        // 中间结果里已经是链接的样子的，字就是地址。
        let mut from = 0;
        for (end, sty) in &mut self.tmp.spans {
            if sty.role == Role::Link {
                sty.link = self.tab.link(&self.tmp.text[from..*end as usize]);
            }
            from = *end as usize;
        }
        // `[标题](地址)`：标题里还有图片的，都算外面这个链接的。
        let (mut depth, mut open) = (0, (0, 0));
        for d in &self.delims {
            if d.on[0] > 0 {
                if depth == 0 {
                    open = (d.pos as usize, d.prev as usize);
                }
                depth += 1;
            } else if d.off[0] > 0 {
                depth -= 1;
                if depth == 0 {
                    let link = self.tab.link(&s[d.prev as usize..open.1]);
                    self.tmp.over(open.0 + 1, d.pos as usize, 0, link);
                }
            }
        }
    }

    /// 解析 `s` 的行内格式，结果接在 `il` 后面。`cell`：在表格格子里（行内代码里的 `\|` 是竖线）。
    pub(super) fn inline(&mut self, s: &str, base: Sty, cell: bool) {
        scan(s, base, (cell, self.whole), &mut self.tmp, &mut self.delims);
        if self.hand {
            self.addresses(s);
        }
        pair(&mut self.delims);
        // 中间结果里强调记号还在：用掉的记号去掉，它们之间的字叠上样式。
        let mut on = [0i32; 4];
        let mut at = 0;
        for i in 0..=self.delims.len() {
            let d = self.delims.get(i);
            let to = d.map_or(self.tmp.text.len(), |d| d.pos as usize);
            let attr = [ITALIC, BOLD, STRIKE, BOLD | UNDER].iter().zip(on).filter(|p| p.1 > 0).fold(0, |a, p| a | p.0);
            let role = if on[3] > 0 {
                Role::Link
            } else if on[1] > 0 {
                Role::Strong
            } else if on[0] > 0 {
                Role::Emph
            } else {
                base.role
            };
            copy(&self.tmp, at, to, attr, (base.role, role), &mut self.il);
            let Some(d) = d else { break };
            // 一串记号先收尾、剩下没配上的照原样画、再开头。
            let kind = |n: usize| match d.ch {
                b'~' => 2,
                b'[' | b']' => 3,
                _ => n,
            };
            for n in 0..2 {
                on[kind(n)] -= d.off[n] as i32;
            }
            copy(&self.tmp, to, to + d.rem as usize, 0, SAME, &mut self.il);
            for n in 0..2 {
                on[kind(n)] += d.on[n] as i32;
            }
            at = to + d.len as usize;
        }
    }
}

/// 一串强调记号（`*`、`_`、`~~`），或者链接的 `[`、`]`（长度 1 和 0，配对在扫的时候就做了；图片的 `[` 还没有收尾时，长度带着后面的
/// 字，见 [`opens`]）。
struct Delim {
    /// 在中间结果里的位置。
    pos: u32,
    len: u8,
    /// 还没配上对的个数。
    rem: u8,
    ch: u8,
    open: bool,
    close: bool,
    /// 往回找开头时的上一个候选（下标加一，0 是没有）；配上对以后中间的候选被跳过。扫的时候 `[` 用它串成栈，
    /// 配成了链接的两个记着原文里地址到哪为止、从哪起。
    prev: u32,
    /// 用一个、两个记号开了几层，收了几层；链接记在第一个里。
    on: [u8; 2],
    off: [u8; 2],
}

// 测试里数行内扫描一共往前、往后看了多少个字节，量它是不是按长度线性地涨；别的时候什么都不做。
#[cfg(test)]
thread_local!(pub(super) static LOOKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });

fn looked(_n: usize) {
    #[cfg(test)]
    LOOKED.with(|c| c.set(c.get() + _n as u64));
}

/// 六个实体，后面各是它代表的字，都拿一个空格隔开。写成一整串：一项一个 `&str` 的表，每个都是启动时要改写的地址，那样的地方快满一页了。
const ENTITIES: &str = "&amp; & &lt; < &gt; > &quot; \" &nbsp; \u{a0} &#39; ' ";

/// 开头是一个实体的：它是哪个字、占几个字节。
#[lean]
fn entity(s: &str) -> Option<(&'static str, usize)> {
    let mut all = ENTITIES;
    while let Some((name, rest)) = split(all, ' ') {
        let (c, rest) = split(rest, ' ')?;
        if s.starts_with(name) {
            return Some((c, name.len()));
        }
        all = rest;
    }
    None
}

/// `s` 里第 `i` 个字节是 `!` 后面的 `[`，刚记进 `delims`：不是 `\!` 转义出来的，就是图片的开头，`[图片: ` 先排进 `tmp`。
/// 后来没有收尾的，只画 `[`，照原文。交回 `s` 里又排了几个字节。
#[lean]
fn opens(s: &str, i: usize, base: Sty, tmp: &mut Line, delims: &mut [Delim]) -> usize {
    if s.as_bytes()[..i - 1].iter().rev().take_while(|c| **c == b'\\').count() % 2 == 1 {
        return 0;
    }
    let word = tx::IMAGE_OF.get();
    tmp.push(word, base);
    delims[delims.len() - 1].len = word.len() as u8;
    1
}

/// 记下 `tmp` 末尾的一串记号：`side` 是能不能开头、能不能收尾，别的见 [`Delim`]。三处用它，不内联。
#[inline(never)]
fn note(tmp: &Line, delims: &mut Vec<Delim>, len: u8, ch: u8, (open, close): (bool, bool), prev: u32) {
    let pos = tmp.text.len() as u32;
    delims.push(Delim { pos, len, rem: len, ch, open, close, prev, on: [0; 2], off: [(ch == b']') as u8, 0] });
}

/// 链接里少见的几种收尾，第 `open` 个（从 1 数）是它的开头，最后一个是刚记下的收尾：
/// - 图片去掉前面的 `!`，没有写说明的写文件名，再接上 `]`。
/// - 标题看不见的画地址。
/// - `whole` 是 [`Md::whole`]：地址接在标题后面，标题就是地址的不用再写一遍。
#[lean]
fn ends(s: &str, base: Sty, (open, whole): (usize, bool), tmp: &mut Line, delims: &mut [Delim]) {
    let from = delims[delims.len() - 1].prev as usize;
    let d = &mut delims[open - 1];
    let addr = &s[from..d.prev as usize];
    let title = (d.pos + d.len as u32) as usize;
    let empty = blank(&tmp.text[title..]);
    if d.len > 1 {
        (d.pos, d.len) = (d.pos - 1, 1);
        if empty {
            let path = &addr[..addr.bytes().position(|c| c == b'?' || c == b'#').unwrap_or(addr.len())];
            let path = path.trim_end_matches('/');
            tmp.push(path.rsplit('/').next().unwrap_or(path), base);
        }
        // 不写成 `"]"`：这一个字会单独存在别处，为它多载入一片。
        tmp.text.push(']');
        tmp.paint(base);
        delims[delims.len() - 1].pos = tmp.text.len() as u32;
    } else if empty {
        // 前后可能紧跟着别的地址，样式不一样才不会并成一段（见 [`Md::addresses`]）。
        tmp.push(addr, Sty { role: Role::Link, link: 2, ..base.with(UNDER) });
        return;
    }
    if whole && tmp.text[title..] != *addr {
        fmt::put(&mut tmp.text, &[" <", addr, ">"]);
        tmp.paint(Sty { role: Role::Dim, ..base });
    }
}

/// 一遍扫完行内格式：代码、地址、`<br>`、转义、实体直接排进 `tmp`；强调记号和 `[` 照原样留在 `tmp` 里，位置记进 `delims`。
/// `whole` 见 [`Md::whole`]。
fn scan(s: &str, base: Sty, (cell, whole): (bool, bool), tmp: &mut Line, delims: &mut Vec<Delim>) {
    tmp.text.clear();
    tmp.spans.clear();
    delims.clear();
    let b = s.as_bytes();
    let (mut i, mut run) = (0, 0);
    let mut url = Sty { role: Role::Link, ..base.with(UNDER) };
    // 最近一个还没配上 `]` 的 `[`（在 `delims` 里的下标加一）。
    let mut top = 0;
    // 第 n 位：n 个反引号的串后面已经找不到收尾。
    let mut no_ticks = 0u32;
    while i < b.len() {
        let c = b[i];
        if !matches!(c, b'\\' | b'`' | b'*' | b'_' | b'~' | b'[' | b']' | b'<' | b'&' | b'h' | b'\t') {
            i += 1;
            continue;
        }
        tmp.push(&s[run..i], base);
        // 认不出东西时这个字符照原样留在下一段字里；认出东西的分支自己挪 `run`。
        run = i;
        // `c` 连着有几个（只有反引号和强调记号用得着）。
        let n = if matches!(c, b'`' | b'*' | b'_' | b'~') { b[i..].iter().take_while(|&&x| x == c).count() } else { 1 };
        match c {
            b'\\' if b.get(i + 1).is_some_and(|x| x.is_ascii_punctuation() || *x == b'\n') => {
                run = i + 1;
                i += 2;
            }
            b'`' => {
                let known = n < 32 && no_ticks >> n & 1 == 1;
                if let Some(j) = (!known).then(|| ticks(b, i + n, n)).flatten() {
                    code(&s[i + n..j], Sty { role: Role::Code, ..base }, cell, tmp);
                    run = j + n;
                } else if n < 32 {
                    no_ticks |= 1 << n;
                }
                i = run.max(i + n);
            }
            b'*' | b'_' | b'~' => {
                if n <= 16 && (c != b'~' || n == 2) {
                    let side = flank(s, i, i + n);
                    if side.0 || side.1 {
                        note(tmp, delims, n as u8, c, side, 0);
                    }
                }
                i += n;
            }
            b'[' => {
                note(tmp, delims, 1, c, (false, false), top);
                top = delims.len() as u32;
                if i > 0 && b[i - 1] == b'!' {
                    run += opens(s, i, base, tmp, delims);
                }
                i += 1;
            }
            b']' => {
                // 和最近的 `[` 配；后面紧跟 `(地址)` 才是链接，不是的话两边都照原样画。
                let open = top as usize;
                let dest = if open > 0 && b.get(i + 1) == Some(&b'(') { link_dest(s, i + 2) } else { None };
                top = delims.get(open.wrapping_sub(1)).map_or(0, |d| d.prev);
                if let Some((end, addr)) = dest {
                    let d = &mut delims[open - 1];
                    (d.rem, d.on[0], d.prev) = (0, 1, addr.1 as u32);
                    let (title, image) = ((d.pos + d.len as u32) as usize, d.len > 1);
                    note(tmp, delims, 0, c, (false, false), addr.0 as u32);
                    if whole || image || blank(&tmp.text[title..]) {
                        ends(s, base, (open, whole), tmp, delims);
                    }
                    // 链接里不套链接：更早的 `[` 都作废。图片可以在链接的标题里。
                    if !image {
                        top = 0;
                    }
                    run = end;
                }
                i = run.max(i + 1);
            }
            b'<' => {
                let t = &s[i + 1..];
                let end = url_end(t);
                if let Some(k) = br(t.as_bytes()) {
                    tmp.push("\n", base);
                    run = i + 1 + k;
                } else if end > 0 && t.as_bytes().get(end) == Some(&b'>') {
                    tmp.push(&t[..end], url);
                    // 后面可能紧跟着另一个地址，样式不一样才不会并成一段（见 [`Md::addresses`]）。
                    url.link ^= 1;
                    run = i + end + 2;
                }
                i = run.max(i + 1);
            }
            b'&' => {
                // 平常的 `A & B`、`R&D` 走不到少用的那一段。
                if matches!(b.get(i + 1), Some(b'a' | b'l' | b'g' | b'q' | b'n' | b'#'))
                    && let Some((c, n)) = entity(&s[i..])
                {
                    tmp.push(c, base);
                    run = i + n;
                }
                i = run.max(i + 1);
            }
            b'h' => {
                // 裸地址；前一个字是字母数字的不算。
                if !(i > 0 && b[i - 1].is_ascii_alphanumeric()) {
                    let end = url_end(&s[i..]);
                    tmp.push(&s[i..i + end], url);
                    url.link ^= 1;
                    run = i + end;
                }
                i = run.max(i + 1);
            }
            b'\t' => {
                tmp.push(" ", base);
                (i, run) = (i + 1, i + 1);
            }
            _ => i += 1,
        }
    }
    tmp.push(&s[run..], base);
}

/// 从 `i` 起找一串正好 `n` 个的反引号。
fn ticks(b: &[u8], mut i: usize, n: usize) -> Option<usize> {
    loop {
        looked(b[i..].iter().position(|&c| c == b'`').unwrap_or(b.len() - i));
        i += b[i..].iter().position(|&c| c == b'`')?;
        let k = b[i..].iter().take_while(|&&c| c == b'`').count();
        if k == n {
            return Some(i);
        }
        i += k;
    }
}

/// `<` 后面是不是 `br>`、`br/>`、`BR />` 这些：交回到 `>` 为止的字节数。别的标签都照原文画。
fn br(b: &[u8]) -> Option<usize> {
    let mut i = 2;
    if !b.get(..i)?.eq_ignore_ascii_case(b"br") {
        return None;
    }
    while b.get(i) == Some(&b' ') {
        i += 1;
    }
    i += (b.get(i) == Some(&b'/')) as usize;
    (b.get(i) == Some(&b'>')).then_some(i + 1)
}

/// 行内代码：换行和制表符画成空格，两头各有一个空格时去掉。
fn code(t: &str, sty: Sty, cell: bool, tmp: &mut Line) {
    let t = if t.starts_with(' ') && t.ends_with(' ') && !blank(t) { &t[1..t.len() - 1] } else { t };
    for (k, line) in t.split(['\n', '\t']).enumerate() {
        if k > 0 {
            tmp.push(" ", sty);
        }
        // 没有换行的一段再按 `\n` 切就是它自己。
        for (m, part) in line.split(if cell { "\\|" } else { "\n" }).enumerate() {
            if m > 0 {
                tmp.push("|", sty);
            }
            tmp.push(part, sty);
        }
    }
}

/// `from` 是 `](` 后面：认 `地址 "说明")`，交回整个链接的终点和地址的范围。
fn link_dest(s: &str, from: usize) -> Option<(usize, (usize, usize))> {
    let b = s.as_bytes();
    let spaces = |mut i: usize| {
        while matches!(b.get(i), Some(b' ' | b'\n')) {
            i += 1;
        }
        i
    };
    let from = spaces(from);
    let (addr, mut i);
    if b.get(from) == Some(&b'<') {
        // 尖括号里不能有 `<` 和换行（CommonMark）：找到它们就停，后面一串 `](<` 各自只看到下一个 `<`。
        let to = from + 1 + b[from + 1..].iter().position(|&c| matches!(c, b'<' | b'>' | b'\n')).unwrap_or(b.len() - from - 1);
        looked(to - from);
        if b.get(to) != Some(&b'>') {
            return None;
        }
        (addr, i) = ((from + 1, to), to + 1);
    } else {
        // 地址里成对的括号算地址的一部分，最多套 `NEST` 层（CommonMark 准许设上限，cmark 也是 32）：
        // 一串 `[a](x` 里每个 `](` 都多开一层，所以每个地址最多看到后面 32 个链接的开头为止，排一段是线性的。
        const NEST: u32 = 32;
        let mut depth = 0;
        i = from;
        loop {
            looked(1);
            match *b.get(i)? {
                b'(' if depth == NEST => return None,
                b'(' => depth += 1,
                b')' if depth == 0 => break,
                b')' => depth -= 1,
                b' ' | b'\n' => break,
                _ => {}
            }
            i += 1;
        }
        addr = (from, i);
    }
    i = spaces(i);
    if let Some(&q) = b.get(i)
        && (q == b'"' || q == b'\'')
    {
        looked(b[i + 1..].iter().position(|&c| c == q).unwrap_or(b.len() - i));
        i = spaces(i + 2 + b[i + 1..].iter().position(|&c| c == q)?);
    }
    (b.get(i) == Some(&b')')).then_some((i + 1, addr))
}

/// `t` 开头的裸地址（`http://`、`https://`）有多长；不是地址交回 0。末尾的标点和没配对的右括号不算，走到 `](` 为止：
/// `[https://甲](https://乙)` 是标题写着甲、去乙的链接。
fn url_end(t: &str) -> usize {
    let scheme = if t.starts_with("https://") {
        8
    } else if t.starts_with("http://") {
        7
    } else {
        return 0;
    };
    let b = t.as_bytes();
    let mut end = (0..b.len()).find(|&i| !b[i].is_ascii_graphic() || b"<>\"`{}|\\^*".contains(&b[i]) || b[i..].starts_with(b"](")).unwrap_or(b.len());
    // 括号各有几个先数一遍；往回去掉一个右括号就减一个，不每去一个字重数一遍。
    let mut n = [0usize; 4];
    for &c in &b[..end] {
        if let Some(k) = b"()[]".iter().position(|&x| x == c) {
            n[k] += 1;
        }
    }
    looked(end);
    while end > scheme {
        looked(1);
        let c = b[end - 1];
        let keep = match c {
            b')' => n[1] <= n[0],
            b']' => n[3] <= n[2],
            _ => !b".,;:!?'\"".contains(&c),
        };
        if keep {
            return end;
        }
        n[1] -= (c == b')') as usize;
        n[3] -= (c == b']') as usize;
        end -= 1;
    }
    0
}

/// `a..z` 这一串强调记号能不能当开头、当收尾。下划线照 CommonMark；星号和波浪线照「CJK-friendly」的提案放宽：
/// 全角标点不算标点，挨着中日韩字和挨着空白一样（`**遥测（telemetry）**是指` 能加粗）。
pub(super) fn flank(s: &str, a: usize, z: usize) -> (bool, bool) {
    let under = s.as_bytes()[a] == b'_';
    let prev = s[..a].chars().next_back().unwrap_or(' ');
    let next = s[z..].chars().next().unwrap_or(' ');
    let wide = |c: char| text::char_width(c) == 2;
    let punct = |c: char| {
        c.is_ascii_punctuation()
            || ('\u{a1}'..='\u{bf}').contains(&c)
            || ('\u{2010}'..='\u{205e}').contains(&c)
            || under && matches!(c, '\u{3000}'..='\u{303f}' | '\u{fe10}'..='\u{fe6f}' | '\u{ff01}'..='\u{ff0f}' | '\u{ff1a}'..='\u{ff20}' | '\u{ff3b}'..='\u{ff40}' | '\u{ff5b}'..='\u{ff65}')
    };
    let free = |c: char| c.is_whitespace() || punct(c) || !under && wide(c);
    let left = !next.is_whitespace() && (!punct(next) || free(prev));
    let right = !prev.is_whitespace() && (!punct(prev) || free(next));
    if under { (left && (!right || punct(prev)), right && (!left || punct(next))) } else { (left, right) }
}

/// 给强调记号配对（CommonMark 的做法）：每个能收尾的往回找最近的、同一种字符的开头，两边都剩两个以上时配成粗体，否则斜体。
fn pair(d: &mut [Delim]) {
    // 找不到开头的收尾记下「这以下不用再找」，按字符、长度除 3 的余数、能不能当开头分开记，保证总共只走线性的步数。
    let mut bottom = [0u32; 18];
    for k in 0..d.len() {
        d[k].prev = k as u32;
        if !d[k].close {
            continue;
        }
        let ch = match d[k].ch {
            b'*' => 0,
            b'_' => 1,
            _ => 2,
        };
        let slot = (ch * 3 + d[k].len as usize % 3) * 2 + d[k].open as usize;
        while d[k].rem > 0 {
            let mut j = d[k].prev;
            while j > bottom[slot] {
                looked(1);
                let o = &d[j as usize - 1];
                // 「三的倍数」规则：两头有一个既能开又能收时，长度之和是 3 的倍数的不配（除非各自都是）。
                let odd = (o.close || d[k].open) && (o.len + d[k].len) % 3 == 0 && (o.len % 3 != 0 || d[k].len % 3 != 0);
                if o.ch == d[k].ch && o.open && o.rem > 0 && !odd {
                    break;
                }
                j = o.prev;
            }
            if j <= bottom[slot] {
                bottom[slot] = d[k].prev;
                break;
            }
            let j = j as usize - 1;
            let n = if d[j].rem >= 2 && d[k].rem >= 2 { 2 } else { 1 };
            d[j].rem -= n;
            d[j].on[n as usize - 1] += 1;
            d[k].rem -= n;
            d[k].off[n as usize - 1] += 1;
            // 中间的候选作废；开头用完了也跳过。
            d[k].prev = if d[j].rem == 0 { d[j].prev } else { j as u32 + 1 };
        }
    }
}
