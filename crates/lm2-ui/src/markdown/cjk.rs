//! 中日韩文里紧挨着标点的强调（MD-2，2026-12-03 项目主人报：`**遥测（telemetry）**是指` 原样画出了两对星号）。
//!
//! CommonMark 认星号能不能开头、收尾看它两边的字：收尾的 `**` 前面是标点（`）`）、后面是字（`是`）时不算「右侧贴着字」，
//! 不能收尾。中文不写空格，模型常这样写。照 CommonMark 社区的修订提案「CommonMark CJK-friendly Amendments」
//! （<https://github.com/tats-u/markdown-cjk-friendly/blob/main/specification.md>，markdown-it、remark 的 `*-cjk-friendly` 插件
//! 照它做）放宽：「左侧贴着字」「右侧贴着字」里的「标点」只算非中日韩的标点，另一侧是中日韩的字（`ranges.md` 的表，下面的
//! [`CJK`]）、中日韩的字带异体选择符、表意异体选择符时也算。只放宽 `*` 和 `~~`（GFM 删除线，pulldown-cmark 收尾的规则和 `*`
//! 一样，有同样的毛病）；`_`、单个 `~` 照 CommonMark 不变。
//!
//! 怎么做（不改 pulldown-cmark）：交给它解析的是一份「影子」原文，和原文一样长（每个字节的位置不变，切口、`<svg>` 的范围、
//! 代码块的收尾照旧拿原文对），只把要放宽的星号旁边那一个中日韩的字换成同样字节数的替身：要它算「字」的换成私用区的字，
//! 要它算「标点」的换成 pulldown-cmark 认作标点的冷僻标点。换哪个、换成哪种，照提案算出这一串星号该不该能开头、能收尾，再照
//! pulldown-cmark 的规则（`firstpass.rs` 的 `delim_run_can_open`、`delim_run_can_close`）挑一种让它认得一样的换法；换了以后，挨着
//! 这个字的别的星号、下划线、波浪线照它算的结果有一样变了的，不换。解析出来的事件里的字（正文、代码、地址……）把替身换回原字，
//! 画出来、复制到的都是原文。
//!
//! 便宜的判断（[`shadow`] 开头）：一个字节一个字节找 `*`、`~`，挨着的两个字节都是 ASCII 的跳过；只有真要放宽的才分配。

use std::collections::HashMap;

use pulldown_cmark::{CodeBlockKind, CowStr, Event, Tag};

mod punct;

/// 提案 `ranges.md`「CJK characters」一节的区间（照抄，含两头）。
#[rustfmt::skip]
const CJK: &[(u32, u32)] = &[
    (0x1100, 0x11FF), (0x20A9, 0x20A9), (0x2329, 0x232A), (0x2630, 0x2637), (0x268A, 0x268F),
    (0x2E80, 0x2E99), (0x2E9B, 0x2EF3), (0x2F00, 0x2FD5), (0x2FF0, 0x303E), (0x3041, 0x3096),
    (0x3099, 0x30FF), (0x3105, 0x312F), (0x3131, 0x318E), (0x3190, 0x31E5), (0x31EF, 0x321E),
    (0x3220, 0x3247), (0x3250, 0xA48C), (0xA490, 0xA4C6), (0xA960, 0xA97C), (0xAC00, 0xD7A3),
    (0xD7B0, 0xD7C6), (0xD7CB, 0xD7FB), (0xF900, 0xFAFF), (0xFE10, 0xFE19), (0xFE30, 0xFE52),
    (0xFE54, 0xFE66), (0xFE68, 0xFE6B), (0xFF01, 0xFFBE), (0xFFC2, 0xFFC7), (0xFFCA, 0xFFCF),
    (0xFFD2, 0xFFD7), (0xFFDA, 0xFFDC), (0xFFE0, 0xFFE6), (0xFFE8, 0xFFEE), (0x16FE0, 0x16FE4),
    (0x16FF0, 0x16FF6), (0x17000, 0x18CDA), (0x18CFF, 0x18D20), (0x18D80, 0x18DF2), (0x18E00, 0x19191),
    (0x191A0, 0x191D2), (0x1AFF0, 0x1AFF3), (0x1AFF5, 0x1AFFB), (0x1AFFD, 0x1AFFE), (0x1B000, 0x1B128),
    (0x1B132, 0x1B132), (0x1B150, 0x1B152), (0x1B155, 0x1B155), (0x1B164, 0x1B168), (0x1B170, 0x1B2FB),
    (0x1D300, 0x1D356), (0x1D360, 0x1D376), (0x1F1AE, 0x1F1AE), (0x1F200, 0x1F200), (0x1F202, 0x1F202),
    (0x1F210, 0x1F219), (0x1F21B, 0x1F22E), (0x1F230, 0x1F231), (0x1F237, 0x1F237), (0x1F23B, 0x1F23B),
    (0x1F240, 0x1F248), (0x1F260, 0x1F265), (0x1F7DA, 0x1F7DA), (0x20000, 0x3FFFD),
];

fn within(table: &[(u32, u32)], c: char) -> bool {
    let cp = u32::from(c);
    table
        .binary_search_by(|&(from, to)| {
            if to < cp {
                std::cmp::Ordering::Less
            } else if from > cp {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// pulldown-cmark 认不认它是标点（ASCII 的标点，和 Unicode 的 P、S 两类）。
pub(super) fn punct(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_punctuation()
    } else {
        within(punct::PUNCT, c)
    }
}

/// 中日韩的字（提案的「CJK character」）。
pub(super) fn cjk(c: char) -> bool {
    !c.is_ascii() && within(CJK, c)
}

/// 照提案分的一侧：空白（含行首行尾）、非中日韩的标点、中日韩的字（含标点、带异体选择符的、表意异体选择符）、别的字。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Space,
    Ncp,
    Cjk,
    Other,
}

fn side_of(c: char) -> Side {
    if c.is_whitespace() {
        Side::Space
    } else if cjk(c) {
        Side::Cjk
    } else if punct(c) {
        Side::Ncp
    } else {
        Side::Other
    }
}

/// 一串星号前面那一侧：照提案认「字带异体选择符」「表意异体选择符」「中日韩的弯引号带 U+FE01」。
fn before(text: &str, start: usize) -> Side {
    let mut back = text[..start].chars().rev();
    let Some(c) = back.next() else {
        return Side::Space;
    };
    if ('\u{E0100}'..='\u{E01EF}').contains(&c) {
        return Side::Cjk;
    }
    if ('\u{FE00}'..='\u{FE0E}').contains(&c) {
        return match back.next() {
            Some(base) if cjk(base) => Side::Cjk,
            Some('\u{2018}' | '\u{2019}' | '\u{201C}' | '\u{201D}') if c == '\u{FE01}' => Side::Cjk,
            Some(base) if punct(base) => Side::Ncp,
            _ => Side::Other,
        };
    }
    side_of(c)
}

fn after(text: &str, end: usize) -> Side {
    text[end..].chars().next().map_or(Side::Space, side_of)
}

/// 照提案：（能开头，能收尾）。`~~` 开头照 pulldown-cmark（后面不是空白就能开），只放宽收尾。
fn amended(delim: u8, prev: Side, next: Side) -> (bool, bool) {
    let left = next != Side::Space
        && (next != Side::Ncp || matches!(prev, Side::Space | Side::Ncp | Side::Cjk));
    let right = prev != Side::Space
        && (prev != Side::Ncp || matches!(next, Side::Space | Side::Ncp | Side::Cjk));
    match delim {
        b'~' => (next != Side::Space, right),
        _ => (left, right),
    }
}

/// 照 pulldown-cmark 0.13 的规则（`delim_run_can_open`、`delim_run_can_close`，表格里挨着 `|` 的不在这里算）：（能开头，能收尾）。
fn parsed(delim: u8, len: usize, prev: Option<char>, next: Option<char>) -> (bool, bool) {
    let intraword = delim == b'*' || (delim == b'~' && len > 1);
    let open = match (prev, next) {
        (_, None) => false,
        (_, Some(n)) if n.is_whitespace() => false,
        (None, _) => true,
        (Some(p), Some(n)) => {
            (delim == b'*' && !punct(n))
                || (delim == b'~' && len > 1)
                || p.is_whitespace()
                || punct(p)
        }
    };
    let close = match (prev, next) {
        (None, _) => false,
        (Some(p), _) if p.is_whitespace() => false,
        (_, None) => true,
        (Some(p), Some(n)) => (intraword && !punct(p)) || n.is_whitespace() || punct(n),
    };
    (open, close)
}

/// 一串分隔符：哪一种、在原文里的字节范围。
#[derive(Clone, Copy)]
struct Run {
    delim: u8,
    start: usize,
    end: usize,
}

impl Run {
    /// 能照提案放宽的：`*`，正好两个的 `~`（pulldown-cmark 的删除线只认一个、两个，三个以上不是）。
    fn relaxed(self) -> bool {
        self.delim == b'*' || (self.delim == b'~' && self.end - self.start == 2)
    }
}

/// 下一串 `delims` 里的分隔符（从 `from` 起）。
fn next_run(bytes: &[u8], from: usize, delims: &[u8]) -> Option<Run> {
    let start = from + bytes.get(from..)?.iter().position(|b| delims.contains(b))?;
    let delim = bytes[start];
    let end = start + bytes[start..].iter().take_while(|&&b| b == delim).count();
    Some(Run { delim, start, end })
}

/// 这一串是不是要放宽的（照原文：提案的结果和 pulldown-cmark 的不一样）。两边都是 ASCII 的先跳过，不解码。
fn wants(text: &str, run: Run) -> bool {
    let bytes = text.as_bytes();
    let wide = |i: Option<usize>| i.and_then(|i| bytes.get(i)).is_some_and(|&b| b >= 0x80);
    if !run.relaxed() || !(wide(run.start.checked_sub(1)) || wide(Some(run.end))) {
        return false;
    }
    let len = run.end - run.start;
    let (prev, next) = (
        text[..run.start].chars().next_back(),
        text[run.end..].chars().next(),
    );
    if prev == Some('\\') || prev == Some('|') || next == Some('|') {
        return false;
    }
    parsed(run.delim, len, prev, next)
        != amended(run.delim, before(text, run.start), after(text, run.end))
}

/// 交给 pulldown-cmark 的影子原文，和替身换回原字的表。
pub(super) struct Shadow {
    pub text: String,
    back: HashMap<char, char>,
}

/// 有要放宽的星号就造一份影子原文，没有的交 `None`（不分配）。
pub(super) fn shadow(text: &str) -> Option<Shadow> {
    let bytes = text.as_bytes();
    let mut at = 0;
    let mut any = false;
    while let Some(run) = next_run(bytes, at, b"*~") {
        if wants(text, run) {
            any = true;
            break;
        }
        at = run.end;
    }
    if !any {
        return None;
    }
    let mut work = Work::new(text);
    work.relax();
    work.finish()
}

/// 替身的两种：要 pulldown-cmark 认作字的、认作标点的。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Stand {
    Letter,
    Mark,
}

/// 替身从哪里挑（照字节数）：私用区（字）；冷僻的标点（补充标点、婆罗米文、楔形文字的标点）。
fn pool(stand: Stand, bytes: usize) -> &'static [(u32, u32)] {
    match (stand, bytes) {
        (Stand::Letter, 3) => &[(0xE000, 0xF8FF)],
        (Stand::Letter, _) => &[(0xF0000, 0xFFFFD)],
        (Stand::Mark, 3) => &[(0x2E00, 0x2E4F)],
        (Stand::Mark, _) => &[(0x11047, 0x1104D), (0x12470, 0x12474), (0x1E95E, 0x1E95F)],
    }
}

/// 造影子原文的过程：全部分隔符、换了哪些字（位置 → 替身）、替身 → 原字、（原字，种类）→ 替身。
struct Work<'t> {
    text: &'t str,
    runs: Vec<Run>,
    swapped: HashMap<usize, char>,
    back: HashMap<char, char>,
    given: HashMap<(char, Stand), char>,
}

impl<'t> Work<'t> {
    fn new(text: &'t str) -> Self {
        let mut runs = Vec::new();
        let mut at = 0;
        while let Some(run) = next_run(text.as_bytes(), at, b"*_~") {
            runs.push(run);
            at = run.end;
        }
        Work {
            text,
            runs,
            swapped: HashMap::new(),
            back: HashMap::new(),
            given: HashMap::new(),
        }
    }

    /// 影子原文里 `at` 那个字（换过的是替身）。
    fn char_at(&self, at: usize) -> Option<char> {
        self.swapped
            .get(&at)
            .copied()
            .or_else(|| self.text[at..].chars().next())
    }

    /// 影子原文里这一串前后的字。
    fn around(&self, run: Run) -> (Option<char>, Option<char>) {
        let prev = self.text[..run.start]
            .char_indices()
            .next_back()
            .and_then(|(i, _)| self.char_at(i));
        (prev, self.char_at(run.end))
    }

    /// pulldown-cmark 照影子原文对这一串会怎么认。
    fn shadowed(&self, run: Run) -> (bool, bool) {
        let (prev, next) = self.around(run);
        parsed(run.delim, run.end - run.start, prev, next)
    }

    /// 这一串应当怎么认：能放宽的照提案，别的照原文。
    fn wanted(&self, run: Run) -> (bool, bool) {
        if run.relaxed() {
            amended(
                run.delim,
                before(self.text, run.start),
                after(self.text, run.end),
            )
        } else {
            let (prev, next) = (
                self.text[..run.start].chars().next_back(),
                self.text[run.end..].chars().next(),
            );
            parsed(run.delim, run.end - run.start, prev, next)
        }
    }

    /// 给原字 `c` 挑一个 `stand` 种类的替身（同样字节数，原文里没有）；挑不出的是 `None`。
    fn stand_in(&mut self, c: char, stand: Stand) -> Option<char> {
        if let Some(&given) = self.given.get(&(c, stand)) {
            return Some(given);
        }
        let found = pool(stand, c.len_utf8())
            .iter()
            .flat_map(|&(from, to)| (from..=to).filter_map(char::from_u32))
            .find(|&s| {
                s.len_utf8() == c.len_utf8()
                    && (stand == Stand::Letter) != punct(s)
                    && !self.back.contains_key(&s)
                    && !self.text.contains(s)
            })?;
        self.given.insert((c, stand), found);
        self.back.insert(found, c);
        Some(found)
    }

    /// 照先后看每一串要放宽的，挑一种换法。
    fn relax(&mut self) {
        for run in self.runs.clone() {
            if !wants(self.text, run) || self.shadowed(run) == self.wanted(run) {
                continue;
            }
            let prev = self.text[..run.start].char_indices().next_back();
            let next = self.text[run.end..].chars().next().map(|c| (run.end, c));
            let spots: Vec<(usize, char)> = prev
                .into_iter()
                .chain(next)
                .filter(|&(at, c)| cjk(c) && !self.swapped.contains_key(&at))
                .collect();
            let stands = [Stand::Letter, Stand::Mark];
            let mut tries: Vec<Vec<(usize, char, Stand)>> = Vec::new();
            for &(at, c) in &spots {
                for &s in &stands {
                    tries.push(vec![(at, c, s)]);
                }
            }
            if let [(a, x), (b, y)] = spots[..] {
                for &s in &stands {
                    for &t in &stands {
                        tries.push(vec![(a, x, s), (b, y, t)]);
                    }
                }
            }
            for change in tries {
                if self.attempt(run, &change) {
                    break;
                }
            }
        }
    }

    /// 照 `change` 换上替身，这一串和挨着换了的字的每一串都认得对就留下，不然退回去。
    fn attempt(&mut self, run: Run, change: &[(usize, char, Stand)]) -> bool {
        let mut put = Vec::new();
        for &(at, c, stand) in change {
            let Some(s) = self.stand_in(c, stand) else {
                self.undo(&put);
                return false;
            };
            self.swapped.insert(at, s);
            put.push(at);
        }
        let touched = |r: &Run| {
            change
                .iter()
                .any(|&(at, c, _)| r.end == at || r.start == at + c.len_utf8())
        };
        let near: Vec<Run> = self.runs.iter().copied().filter(touched).collect();
        let fine = self.shadowed(run) == self.wanted(run)
            && near.iter().all(|&r| {
                let (prev, next) = self.around(r);
                prev != Some('\\')
                    && prev != Some('|')
                    && next != Some('|')
                    && self.shadowed(r) == self.wanted(r)
            });
        if !fine {
            self.undo(&put);
        }
        fine
    }

    fn undo(&mut self, put: &[usize]) {
        for at in put {
            self.swapped.remove(at);
        }
    }

    /// 换好了的影子原文；一处都没换成的交 `None`。
    fn finish(self) -> Option<Shadow> {
        if self.swapped.is_empty() {
            return None;
        }
        let mut spots: Vec<(usize, char)> = self.swapped.into_iter().collect();
        spots.sort_unstable();
        let mut out = String::with_capacity(self.text.len());
        let mut at = 0;
        for (i, s) in spots {
            out.push_str(&self.text[at..i]);
            out.push(s);
            at = i + s.len_utf8();
        }
        out.push_str(&self.text[at..]);
        debug_assert_eq!(out.len(), self.text.len(), "影子原文和原文一样长");
        Some(Shadow {
            text: out,
            back: self.back,
        })
    }
}

impl Shadow {
    /// 事件里的字把替身换回原字。
    pub(super) fn restore<'a>(&self, event: Event<'a>) -> Event<'a> {
        match event {
            Event::Text(s) => Event::Text(self.fix(s)),
            Event::Code(s) => Event::Code(self.fix(s)),
            Event::InlineMath(s) => Event::InlineMath(self.fix(s)),
            Event::DisplayMath(s) => Event::DisplayMath(self.fix(s)),
            Event::Html(s) => Event::Html(self.fix(s)),
            Event::InlineHtml(s) => Event::InlineHtml(self.fix(s)),
            Event::FootnoteReference(s) => Event::FootnoteReference(self.fix(s)),
            Event::Start(tag) => Event::Start(self.tag(tag)),
            other => other,
        }
    }

    fn tag<'a>(&self, tag: Tag<'a>) -> Tag<'a> {
        match tag {
            Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            } => Tag::Link {
                link_type,
                dest_url: self.fix(dest_url),
                title: self.fix(title),
                id: self.fix(id),
            },
            Tag::Image {
                link_type,
                dest_url,
                title,
                id,
            } => Tag::Image {
                link_type,
                dest_url: self.fix(dest_url),
                title: self.fix(title),
                id: self.fix(id),
            },
            Tag::CodeBlock(CodeBlockKind::Fenced(info)) => {
                Tag::CodeBlock(CodeBlockKind::Fenced(self.fix(info)))
            }
            Tag::FootnoteDefinition(name) => Tag::FootnoteDefinition(self.fix(name)),
            other => other,
        }
    }

    fn fix<'a>(&self, s: CowStr<'a>) -> CowStr<'a> {
        if !s.chars().any(|c| self.back.contains_key(&c)) {
            return s;
        }
        let fixed: String = s
            .chars()
            .map(|c| self.back.get(&c).copied().unwrap_or(c))
            .collect();
        CowStr::from(fixed)
    }
}

/// 测试拿来和 pulldown-cmark 逐个区间对照的标点表（`tests/cjk_emphasis.rs`）。
#[cfg(test)]
pub(super) fn tests_punct_ranges() -> &'static [(u32, u32)] {
    punct::PUNCT
}
