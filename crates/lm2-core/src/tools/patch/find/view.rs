//! `find` 的看法（[`View`]，2026-12-12 帮手一百九十一从 `find.rs` 挪出来：那个文件过了 500 行）：照一层的规矩换过的原文，和换回
//! 原文位置的办法。

use std::borrow::Cow;
use std::ops::Range;

use super::Level;

/// 一份看法：换过的字，和它的字节来自原文的哪里（2026-11-27 帮手五十三改：原来每个字节记一对来处，改一个 50 kB 的文件那一张表
/// 就有 800 kB）。看法里大多数的字照原文原样搬来，位置只差一个常数（前面 CRLF 并成一个换行、行尾的空白去掉了这些，差多少）：
/// 这样的字不记；不是这样的字（换过的、并过的、前面差的数变了的）一个记一项 [`Mark`]。精确的那一层原文里没有 CRLF 的，看法就是
/// 原文本身，借着用、一项都不记。精确的那一层原文里有 CRLF 的也不记（ED-3）：只有 CRLF 并成了一个换行，照原文从前往后数 CRLF
/// 就换得回去（[`Walk`]）。
pub(super) struct View<'a> {
    pub(super) text: Cow<'a, str>,
    pub(super) marks: Vec<Mark>,
    /// 写到这里，照原样搬来的字在原文里的位置比看法里多多少（可以是负的）。
    shift: isize,
    /// 精确的那一层、原文里有 CRLF 的：照原文换回位置（不用 `marks`）。
    walk: Option<Walk<'a>>,
}

/// 精确的那一层、原文里有 CRLF 的看法换回原文的位置（ED-3）：原来每个 CRLF 记一项 [`Mark`]（短行的文件一行一项、一项四个数，
/// 1 MiB 的文件十来 MiB）。这一层的看法只是把每个 CRLF 并成一个换行，别的字节原样，所以从原文的开头往后数 CRLF 就知道看法里的
/// 一个位置来自原文的哪里。找到的几段总是从前往后换（[`super::find`] 照先后取起点、止点），这里记着走到了哪：接着往后的不从头数，
/// 一共只走一遍原文；往回的从头再数（只在测试里这样用）。
struct Walk<'a> {
    /// 原文。
    source: &'a str,
    /// 走到的地方：看法里的位置、原文里的位置（这一段照原样搬来的字的开头），和从这里往后原文里下一个 CRLF 在哪（没有的是
    /// 原文的长度）。
    at: std::cell::Cell<(usize, usize, usize)>,
}

impl Walk<'_> {
    /// 看法里第 `at` 个字节来自原文的哪一段：照原样搬来的字节是它自己那一个，CRLF 并成的换行是那两个字节。
    fn span(&self, at: usize) -> (usize, usize) {
        let (mut view, mut source, mut crlf) = self.at.get();
        if at < view {
            (view, source) = (0, 0);
            crlf = next_crlf(self.source, 0);
        }
        loop {
            let verbatim = crlf - source;
            if at < view + verbatim || crlf == self.source.len() {
                self.at.set((view, source, crlf));
                let from = source + (at - view);
                return (from, from + 1);
            }
            if at == view + verbatim {
                self.at.set((view, source, crlf));
                return (crlf, crlf + 2);
            }
            view += verbatim + 1;
            source = crlf + 2;
            crlf = next_crlf(self.source, source);
        }
    }
}

/// 原文 `text` 里从 `from` 起下一个 CRLF 的位置，没有的是原文的长度。
fn next_crlf(text: &str, from: usize) -> usize {
    text[from..].find("\r\n").map_or(text.len(), |at| from + at)
}

/// 看法里不是照原样搬来的一个字：在看法里从 `at` 到 `end`，来自原文的 `from..to`（同一个原文的字换成了几个的，每个都是那一段）。
/// 它后面照原样搬来的字，原文里的位置比看法里多 `to - end`。
#[derive(Clone, Copy)]
pub(super) struct Mark {
    at: usize,
    end: usize,
    from: usize,
    to: usize,
}

impl<'a> View<'a> {
    /// 照 `level` 给 `text` 造一份看法。
    pub(super) fn of(text: &'a str, level: Level) -> View<'a> {
        if level == Level::Exact {
            let first = next_crlf(text, 0);
            if first == text.len() {
                return View {
                    text: Cow::Borrowed(text),
                    marks: Vec::new(),
                    shift: 0,
                    walk: None,
                };
            }
            // 有 CRLF 的：每个 CRLF 并成一个换行，别的字节原样（同下面一个字一个字写的那一路），不记 `marks`（ED-3）。
            let mut owned = String::with_capacity(text.len());
            let (mut from, mut crlf) = (0, first);
            while crlf < text.len() {
                owned.push_str(&text[from..crlf]);
                owned.push('\n');
                from = crlf + 2;
                crlf = next_crlf(text, from);
            }
            owned.push_str(&text[from..]);
            return View {
                text: Cow::Owned(owned),
                marks: Vec::new(),
                shift: 0,
                walk: Some(Walk {
                    source: text,
                    at: std::cell::Cell::new((0, 0, first)),
                }),
            };
        }
        let mut view = View {
            text: Cow::Owned(String::with_capacity(text.len())),
            marks: Vec::new(),
            shift: 0,
            walk: None,
        };
        // 宽松的：空白先攒着，后面来了别的字才照写；到了行尾、文末就不要了。
        let mut blanks: Vec<(char, (usize, usize))> = Vec::new();
        let mut chars = text.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            let mut end = at + c.len_utf8();
            if c == '\r' && chars.peek().is_some_and(|(_, next)| *next == '\n') {
                // CRLF 当 LF 看：这一个换行来自原文的两个字节。
                if let Some((next, _)) = chars.next() {
                    end = next + 1;
                }
                blanks.clear();
                view.push('\n', (at, end));
                continue;
            }
            if c == '\n' {
                blanks.clear();
                view.push('\n', (at, end));
                continue;
            }
            match level {
                Level::Exact => view.push(c, (at, end)),
                Level::Loose | Level::Indent => {
                    for folded in fold(c) {
                        if folded == ' ' || folded == '\t' {
                            // 第三层：一行开头的空白不要（这一行里还没写过别的字）。
                            let fresh = view.text.is_empty() || view.text.ends_with('\n');
                            if !(level == Level::Indent && fresh) {
                                blanks.push((folded, (at, end)));
                            }
                            continue;
                        }
                        for (blank, span) in blanks.drain(..) {
                            view.push(blank, span);
                        }
                        view.push(folded, (at, end));
                    }
                }
            }
        }
        view.marks.shrink_to_fit();
        view
    }

    /// 写一个字：它来自原文的 `from..to`。照原样搬来的（位置差和前面的一样、长短一样）不记。
    fn push(&mut self, c: char, (from, to): (usize, usize)) {
        let text = self.text.to_mut();
        let at = text.len();
        text.push(c);
        let end = text.len();
        if from as isize - at as isize == self.shift && to - from == end - at {
            return;
        }
        self.marks.push(Mark { at, end, from, to });
        self.shift = to as isize - end as isize;
    }

    /// 看法里第 `at` 个字节前面（含它）最近的那一项：`at` 落在那一项里的交回它；不然 `at` 是照原样搬来的字，交回它在原文里的
    /// 位置比看法里多多少。
    fn near(&self, at: usize) -> Result<Mark, isize> {
        let before = self.marks.partition_point(|m| m.at <= at);
        match before.checked_sub(1).map(|i| self.marks[i]) {
            Some(mark) if at < mark.end => Ok(mark),
            Some(mark) => Err(mark.to as isize - mark.end as isize),
            None => Err(0),
        }
    }

    /// 看法里一个字开头的字节，来自原文的哪里（那个字在原文里的开头）。
    pub(super) fn start_of(&self, at: usize) -> usize {
        if let Some(walk) = &self.walk {
            return walk.span(at).0;
        }
        match self.near(at) {
            Ok(mark) => mark.from,
            Err(shift) => at.saturating_add_signed(shift),
        }
    }

    /// `needle` 在看法里从 `from`（字的边界上）起的每一个起点，重叠的也算，从前往后一个一个交出来（ED-2：不收成一张表；CT-2，
    /// `block` 用）。
    pub(super) fn starts_at<'b>(
        &'b self,
        needle: &'b str,
        from: usize,
    ) -> impl Iterator<Item = usize> + 'b {
        let mut from = from;
        std::iter::from_fn(move || {
            let at = from + self.text.get(from..)?.find(needle)?;
            // 往后挪一个字接着找：停在字的边界上。
            let step = self.text[at..].chars().next().map_or(1, char::len_utf8);
            from = at + step;
            Some(at)
        })
    }

    /// 看法里的一段（起止都在字的边界上），换回原文里的一段：从第一个字的来处起，到最后一个字的来处止。
    pub(super) fn original(&self, range: Range<usize>) -> Range<usize> {
        if let Some(walk) = &self.walk {
            let start = walk.span(range.start).0;
            return start..walk.span(range.end - 1).1;
        }
        let end = match self.near(range.end - 1) {
            Ok(mark) => mark.to,
            Err(shift) => range.end.saturating_add_signed(shift),
        };
        self.start_of(range.start)..end
    }
}

/// 宽松的一个字：先做 NFKC，再把弯引号、各种破折号、各种空格换成普通的。
fn fold(c: char) -> impl Iterator<Item = char> {
    nfkc(c).map(|c| match c {
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\u{2032}' => '\'',
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{2033}' => '"',
        '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
        '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => ' ',
        other => other,
    })
}

/// 不加依赖的 NFKC（[`fold`] 用）：全角的 ASCII 换成半角，省略号换成三个点，几个连字、上标数字拆开；别的照原样。
fn nfkc(c: char) -> std::vec::IntoIter<char> {
    let out: Vec<char> = match c {
        '\u{FF01}'..='\u{FF5E}' => vec![char::from_u32(c as u32 - 0xFEE0).unwrap_or(c)],
        '\u{2026}' => vec!['.', '.', '.'],
        '\u{2025}' => vec!['.', '.'],
        '\u{2024}' => vec!['.'],
        '\u{FB00}' => vec!['f', 'f'],
        '\u{FB01}' => vec!['f', 'i'],
        '\u{FB02}' => vec!['f', 'l'],
        '\u{FB03}' => vec!['f', 'f', 'i'],
        '\u{FB04}' => vec!['f', 'f', 'l'],
        '\u{00B9}' => vec!['1'],
        '\u{00B2}' => vec!['2'],
        '\u{00B3}' => vec!['3'],
        '\u{2122}' => vec!['T', 'M'],
        '\u{2002}'..='\u{200A}'
        | '\u{2000}'
        | '\u{2001}'
        | '\u{00A0}'
        | '\u{202F}'
        | '\u{205F}'
        | '\u{3000}' => vec![' '],
        c => vec![c],
    };
    out.into_iter()
}
