//! 字在终端里占几列、按词折行、截断。属于 head 层；宽度表是自带的两张范围表，不引 unicode-width。

use crate::base::split::lean;
use super::input::TAB_CHAR;
use super::opt;
pub use crate::base::fmt::barred;

/// 占 0 列的范围（组合字符、零宽字、变体选择符、肤色、标签字），按起点升序。
const ZERO: &[(u32, u32)] = &[
    (0x300, 0x36f), (0x483, 0x489), (0x591, 0x5bd), (0x5bf, 0x5bf), (0x5c1, 0x5c2), (0x5c4, 0x5c5),
    (0x5c7, 0x5c7), (0x610, 0x61a), (0x61c, 0x61c), (0x64b, 0x65f), (0x670, 0x670), (0x6d6, 0x6dc), (0x6df, 0x6e4),
    (0x6e7, 0x6e8), (0x6ea, 0x6ed), (0x900, 0x902), (0x93c, 0x93c), (0x941, 0x948), (0x94d, 0x94d),
    (0xe31, 0xe31), (0xe34, 0xe3a), (0xe47, 0xe4e), (0x1160, 0x11ff), (0x1ab0, 0x1aff), (0x1dc0, 0x1dff),
    (0x200b, 0x200f), (0x2028, 0x202e), (0x2060, 0x2064), (0x2066, 0x2069), (0x20d0, 0x20f0), (0x302a, 0x302d),
    (0x3099, 0x309a), (0xfe00, 0xfe0f), (0xfe20, 0xfe2f), (0xfeff, 0xfeff), (0x16fe4, 0x16fe4),
    (0x1f3fb, 0x1f3ff),
    (0xe0000, 0xe0fff),
];

/// 占 2 列的范围（中日韩、全角符号、默认画成图的表情），按起点升序。
const WIDE: &[(u32, u32)] = &[
    (0x1100, 0x115f), (0x231a, 0x231b), (0x2329, 0x232a), (0x23e9, 0x23ec), (0x23f0, 0x23f0),
    (0x23f3, 0x23f3), (0x25fd, 0x25fe), (0x2614, 0x2615), (0x2630, 0x2637), (0x2648, 0x2653), (0x267f, 0x267f),
    (0x268a, 0x268f), (0x2693, 0x2693), (0x26a1, 0x26a1), (0x26aa, 0x26ab), (0x26bd, 0x26be), (0x26c4, 0x26c5),
    (0x26ce, 0x26ce), (0x26d4, 0x26d4), (0x26ea, 0x26ea), (0x26f2, 0x26f3), (0x26f5, 0x26f5),
    (0x26fa, 0x26fa), (0x26fd, 0x26fd), (0x2705, 0x2705), (0x270a, 0x270b), (0x2728, 0x2728),
    (0x274c, 0x274c), (0x274e, 0x274e), (0x2753, 0x2755), (0x2757, 0x2757), (0x2795, 0x2797),
    (0x27b0, 0x27b0), (0x27bf, 0x27bf), (0x2b1b, 0x2b1c), (0x2b50, 0x2b50), (0x2b55, 0x2b55),
    (0x2e80, 0x303e), (0x3041, 0x3247), (0x3250, 0xa4cf), (0xa960, 0xa97f), (0xac00, 0xd7a3),
    (0xf900, 0xfaff), (0xfe10, 0xfe19), (0xfe30, 0xfe6f), (0xff01, 0xff60), (0xffe0, 0xffe6),
    (0x16fe0, 0x16fe3), (0x16ff0, 0x16ff1), (0x17000, 0x18d08), (0x1aff0, 0x1aff3), (0x1aff5, 0x1affb),
    (0x1affd, 0x1affe), (0x1b000, 0x1b2ff), (0x1d300, 0x1d356), (0x1d360, 0x1d376), (0x1f004, 0x1f004), (0x1f0cf, 0x1f0cf),
    (0x1f18e, 0x1f18e), (0x1f191, 0x1f19a), (0x1f200, 0x1f202), (0x1f210, 0x1f23b), (0x1f240, 0x1f248),
    (0x1f250, 0x1f251), (0x1f260, 0x1f265), (0x1f300, 0x1f320), (0x1f32d, 0x1f335), (0x1f337, 0x1f37c),
    (0x1f37e, 0x1f393), (0x1f3a0, 0x1f3ca), (0x1f3cf, 0x1f3d3), (0x1f3e0, 0x1f3f0), (0x1f3f4, 0x1f3f4),
    (0x1f3f8, 0x1f43e), (0x1f440, 0x1f440), (0x1f442, 0x1f4fc), (0x1f4ff, 0x1f53d), (0x1f54b, 0x1f54e),
    (0x1f550, 0x1f567), (0x1f57a, 0x1f57a), (0x1f595, 0x1f596), (0x1f5a4, 0x1f5a4), (0x1f5fb, 0x1f64f),
    (0x1f680, 0x1f6c5), (0x1f6cc, 0x1f6cc), (0x1f6d0, 0x1f6d2), (0x1f6d5, 0x1f6d7), (0x1f6dc, 0x1f6df),
    (0x1f6eb, 0x1f6ec), (0x1f6f4, 0x1f6fc), (0x1f7e0, 0x1f7eb), (0x1f7f0, 0x1f7f0), (0x1f90c, 0x1f93a),
    (0x1f93c, 0x1f945), (0x1f947, 0x1f9ff), (0x1fa70, 0x1fa7c), (0x1fa80, 0x1fa89), (0x1fa8f, 0x1fac6),
    (0x1face, 0x1fadc), (0x1fadf, 0x1fae9), (0x1faf0, 0x1faf8), (0x20000, 0x2fffd), (0x30000, 0x3fffd),
];

fn listed(table: &[(u32, u32)], c: u32) -> bool {
    let i = table.partition_point(|r| r.1 < c);
    i < table.len() && table[i].0 <= c
}

/// 一个字符占几列：全角、表情 2，组合字符、零宽字、控制字符 0，其余 1。
pub fn char_width(c: char) -> u8 {
    let c = c as u32;
    if c < 0x300 {
        return (c >= 0x20 && !(0x7f..0xa0).contains(&c)) as u8;
    }
    if (0x4e00..0xa000).contains(&c) {
        return 2;
    }
    if crate::EDITS_FILE && c == TAB_CHAR as u32 {
        opt::TAB.get() as u8
    } else if listed(ZERO, c) {
        0
    } else if c >= 0x1100 && listed(WIDE, c) {
        2
    } else {
        1
    }
}

/// 国旗是两个「区域指示符」拼的，不能从中间拆开。
fn flag_half(c: char) -> bool {
    ('\u{1f1e6}'..='\u{1f1ff}').contains(&c)
}

/// 从 `s` 开头取一个「字」：基字连同跟在后面的组合字符、变体选择符、零宽连接符接上的字。交回它的字节数和列数；
/// 折行、截断、移动光标都以它为单位，不会把一个表情拆成两半。空串交回 (0, 0)。
pub fn cluster(s: &str) -> (usize, usize) {
    let b = s.as_bytes();
    // 两个 ASCII 挨着：后面那个不可能并进来。
    if b.len() >= 2 && b[0] < 0x80 && b[1] < 0x80 {
        return (1, (b[0] >= 0x20 && b[0] != 0x7f) as usize);
    }
    let mut rest = s.chars();
    let Some(base) = rest.next() else { return (0, 0) };
    let (mut end, mut w) = (base.len_utf8(), char_width(base) as usize);
    let mut half = flag_half(base);
    while let Some(c) = rest.next() {
        if c == '\u{200d}' {
            // 零宽连接符把后面的字并成同一个图形（一家人、职业的表情）。
            end += 3 + rest.next().map_or(0, char::len_utf8);
        } else if c == '\u{fe0f}' {
            // 变体选择符 16 要求画成图：原来 1 列的符号（❤、☀）、键帽（1️⃣）变 2 列。
            if w == 1 && (base >= '\u{a9}' || matches!(base, '0'..='9' | '#' | '*')) {
                w = 2;
            }
            end += 3;
        } else if half && flag_half(c) {
            (end, w, half) = (end + 4, w + 1, false);
        } else if c >= '\u{300}' && char_width(c) == 0 {
            end += c.len_utf8();
        } else {
            break;
        }
    }
    (end, w)
}

/// `s` 里一个一个的「字」（见 [`cluster`]）和各占几列。
pub fn clusters(mut s: &str) -> impl Iterator<Item = (&str, usize)> {
    core::iter::from_fn(move || {
        let (n, w) = cluster(s);
        let (c, rest) = s.split_at(n);
        s = rest;
        (n > 0).then_some((c, w))
    })
}

/// 一段字占几列。
pub fn width(s: &str) -> usize {
    let (mut i, mut w) = (0, 0);
    while i < s.len() {
        let (n, cw) = cluster(&s[i..]);
        (i, w) = (i + n, w + cw);
    }
    w
}

/// 不放在行首的字。这两张表里 ASCII 的都写在末尾（见 [`has`]）。
const NO_START: &str = "。，、．：；！？）］｝」』】〕〉》〗〙〛”’…—～ー々ゝゞ,.;:!?)]}%";
/// 不放在行尾的字。
const NO_END: &str = "（［｛「『【〔〈《〖〘〚“‘([{";

fn has(set: &str, c: char) -> bool {
    // 汉字占绝大多数，不在这两张表里，不用逐个比；ASCII 的都排在表的末尾，只比那几个。
    if c.is_ascii() {
        return set.bytes().rev().take_while(u8::is_ascii).any(|x| x == c as u8);
    }
    !('\u{4e00}'..='\u{9fff}').contains(&c) && set.chars().any(|x| x == c)
}

/// 把 `s`（不含换行）按 `width` 列折成几行，`out` 先清空再写入每行的字节范围；空串也有一行。
/// 拉丁词不拆，空白后面、中日韩字前后能断；`NO_START` 的字不落行首、`NO_END` 的字不落行尾；
/// 满格处是 ASCII 空格时它留在本行末尾（可以超出 `width`，调用方裁掉它），下一行不以它开头；一个词比一行还宽时硬拆。
pub fn wrap(s: &str, width: usize, out: &mut Vec<(u32, u32)>) {
    out.clear();
    let width = width.max(1);
    let (mut start, mut used, mut i) = (0, 0, 0);
    // 本行里最后一个能断的位置，和它前面已经用掉的列数。
    let mut brk = None;
    // 前一个字：起点、列数、头一个字符。
    let mut prev = (0, 0, ' ');
    // 一个字占的列数不超过它的字节数（留着制表符的除外）：后面的字节放得进这一行剩下的列，就都在这一行，不用再量。
    while i < s.len() && (crate::EDITS_FILE || used + s.len() - i > width) {
        let (n, w) = cluster(&s[i..]);
        let c = s[i..].chars().next().unwrap_or(' ');
        if i > start {
            let (_, pw, pc) = prev;
            if (pc.is_whitespace() || pw > 1 || w > 1) && !has(NO_START, c) && !has(NO_END, pc) {
                brk = Some((i, used));
            }
            if used + w > width {
                // 只有 ASCII 空格、制表符挂在行末：调用方只裁 ' '。别的空白（全角空格等）照普通的字折到下一行。
                let (cut, before) = if c == ' ' || crate::EDITS_FILE && c == TAB_CHAR {
                    i += n;
                    (i, used)
                } else if let Some(b) = brk {
                    b
                } else if prev.0 > start && has(NO_START, c) {
                    (prev.0, used - pw)
                } else {
                    (i, used)
                };
                out.push((start as u32, cut as u32));
                (start, used, brk) = (cut, used - before, None);
                continue;
            }
        }
        used += w;
        prev = (i, w, c);
        i += n;
        // 一个词里挨着的英文字母、数字、符号各占一列，中间不能断：一口气走过去。
        while prev.2.is_ascii_graphic() && used < width && matches!(s.as_bytes()[i..], [b'!'..=b'~', 0..=0x7f, ..]) {
            prev = (i, 1, s.as_bytes()[i] as char);
            (used, i) = (used + 1, i + 1);
        }
    }
    out.push((start as u32, s.len() as u32));
}

/// 不是程序自己写的字（模型、命令、文件、粘贴、配置里来的）往终端写以前都过这里，免得终端把它当命令执行。
/// 一个字一个字地读：转义序列整段不要（`ESC [` 起的 CSI，`ESC ]`、`ESC P` 等起的字符串序列到 BEL 或 ST 为止，
/// 连同 8 位的写法 U+009B、U+009D 等），别的 [`barred`] 的字不要；制表符、换行原样交出，由调用方照自己的规矩处理。
/// `esc` 是读到哪了（0 不在序列里）：流着来的内容一截一截地读，状态接着上一截；换行回到 0，没收尾的序列最多吞到行尾。
pub fn strip(esc: &mut u8, c: char, out: &mut String) {
    const ESC: u8 = 1;
    const CSI: u8 = 2;
    const STR: u8 = 3;
    match (*esc, c) {
        (_, '\n') => {
            *esc = 0;
            out.push('\n');
        }
        (STR, '\x07' | '\u{9c}') => *esc = 0,
        // 字符串序列里的 ESC：`ESC \` 是收尾，那个 `\` 照两个字的序列丢掉；别的照新序列的头。
        (STR, '\x1b') => *esc = ESC,
        (STR, _) => {}
        (ESC, '[') => *esc = CSI,
        (ESC, ']' | 'P' | 'X' | '^' | '_') => *esc = STR,
        // 中间字（`ESC ( B`）接着读，到结尾的字为止。
        (ESC, '\x1b' | ' '..='/') | (CSI, ' '..='?') => {}
        (ESC, '0'..='~') | (CSI, '@'..='~') => *esc = 0,
        (_, '\x1b') => *esc = ESC,
        (_, '\u{9b}') => *esc = CSI,
        (_, '\u{90}' | '\u{98}' | '\u{9d}' | '\u{9e}' | '\u{9f}') => *esc = STR,
        // 不在序列里，或者序列里来了不该有的字（序列到此为止，这个字照常看）。
        _ => {
            *esc = 0;
            if c == '\t' || !barred(c) {
                out.push(c);
            }
        }
    }
}

/// `s` 里有没有 [`strip`] 要去掉的字（制表符、换行不算）。
pub fn dirty(s: &str) -> bool {
    s.bytes().enumerate().any(|(i, x)| (x < 0x20 && x != b'\t' && x != b'\n') || x == 0x7f || matches!(x, 0xc2 | 0xd8 | 0xe2) && s[i..].starts_with(barred))
}

/// 洗过的 `s`：没有要洗的交回 `s` 本身（不拷），有的洗进 `buf` 交回它。
pub fn tidy<'a>(s: &'a str, buf: &'a mut String) -> &'a str {
    if !dirty(s) {
        return s;
    }
    buf.clear();
    let mut esc = 0;
    s.chars().for_each(|c| strip(&mut esc, c, buf));
    buf
}

/// 显示在一行里的字（名字、说明、出错的原话）：洗过，制表符、换行换成空格。没有要洗的交回 `s` 本身（不拷），
/// 有的洗进 `buf` 交回它。
pub fn one_line<'a>(s: &'a str, buf: &'a mut String) -> &'a str {
    if !s.contains(barred) {
        return s;
    }
    buf.clear();
    let mut esc = 0;
    for c in s.chars() {
        match c {
            '\n' | '\t' => {
                esc = 0;
                buf.push(' ');
            }
            _ => strip(&mut esc, c, buf),
        }
    }
    buf
}

/// 把 `s[from..]` 就地截到 `width` 列以内；截了的末尾带 `…`（算在 `width` 里）。
#[inline(never)]
pub fn cut(s: &mut String, from: usize, width: usize) {
    let (all, keep) = fit(&s[from..], width);
    if from + all < s.len() {
        s.truncate(from + keep);
        if width > 0 {
            s.push_str("…");
        }
    }
}

/// `s` 开头放得进 `width` 列的那一截到哪（停在字的边界），和再让出一列（给 `…`）时到哪；只走到放不下为止。
/// 沿着字走到放不下的地方只有这一处：截断、屏幕按窗口宽截、命令预览瘦身都用它。
pub fn fit(s: &str, width: usize) -> (usize, usize) {
    let (mut i, mut used, mut keep) = (0, 0, 0);
    while i < s.len() {
        let (n, w) = cluster(&s[i..]);
        used += w;
        if used > width {
            break;
        }
        i += n;
        if used < width {
            keep = i;
        }
    }
    (i, keep)
}

/// 把 `s` 截到 `width` 列以内接在 `out` 后面，规矩同 [`cut`]；只拷留下的那一截。不内联：调用的地方有十几处，
/// 内联进去每处多一段拷贝和调用，最小构建多约 1 kB。
#[inline(never)]
pub fn truncate(s: &str, width: usize, out: &mut String) {
    let (all, keep) = fit(s, width);
    if all == s.len() {
        return out.push_str(s);
    }
    out.push_str(&s[..keep]);
    if width > 0 {
        out.push('…');
    }
}

/// 把 `s` 截到 `width` 列以内接在 `out` 后面，截的是中间，换成 `…`。
#[lean]
pub fn middle(s: &str, width: usize, out: &mut String) {
    let (all, _) = fit(s, width);
    if all == s.len() || width == 0 {
        return out.push_str(&s[..all]);
    }
    let (head, mut rest) = s.split_at(fit(s, width / 2).0);
    let (room, mut left) = (width - 1 - self::width(head), self::width(rest));
    while left > room {
        let (n, w) = cluster(rest);
        (rest, left) = (&rest[n..], left - w);
    }
    out.push_str(head);
    super::words::put('…', rest, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_too_long_loses_its_middle() {
        let cut = |s, w| {
            let mut out = String::new();
            middle(s, w, &mut out);
            assert!(width(&out) <= w, "{out} {w}");
            out
        };
        assert_eq!([4, 5, 6, 7, 8].map(|w| cut("abcdefgh", w)), ["ab…h", "ab…gh", "abc…gh", "abc…fgh", "abcdefgh"]);
        assert_eq!([0, 1, 2, 3, 4, 7, 9].map(|w| cut("模型甲乙😀", w)), ["", "…", "…", "…😀", "模…", "模…乙😀", "模型…乙😀"]);
    }

    fn fold(s: &str, w: usize) -> Vec<&str> {
        let mut r = Vec::new();
        wrap(s, w, &mut r);
        r.iter().map(|&(a, b)| &s[a as usize..b as usize]).collect()
    }

    fn cut(s: &str, w: usize) -> String {
        let mut out = String::new();
        truncate(s, w, &mut out);
        out
    }

    #[test]
    fn truncating_a_long_string_copies_only_what_it_keeps() {
        for tail in ["结尾是中文", "结尾是表情😀"] {
            let s = "长".repeat(400_000) + tail;
            let mut out = String::new();
            truncate(&s, 10, &mut out);
            assert_eq!((out.as_str(), out.capacity() < 64), ("长长长长…", true), "截下来的容量是 {}", out.capacity());
            // 放得下的整串照拷；正好放得下的不截。
            out.clear();
            truncate(tail, 12, &mut out);
            assert_eq!(out, tail);
        }
    }

    #[test]
    fn widths_of_cjk_fullwidth_emoji_and_marks() {
        for (s, w) in [
            ("abc", 3),
            ("你好", 4),
            ("，。（）", 8),
            ("ＡＢ１", 6),
            ("\u{3000}", 2),
            ("a\u{a0}b", 3),
            ("かな カナ 한글", 14),
            ("😀", 2),
            ("e\u{301}", 1),
            ("👍🏽", 2),
            ("👨‍👩‍👧‍👦", 2),
            ("🇨🇳", 2),
            ("🇨🇳🇯🇵", 4),
            ("❤\u{fe0f}", 2),
            ("1\u{fe0f}\u{20e3}#\u{fe0f}\u{20e3}*\u{fe0f}\u{20e3}", 6),
            ("a\u{fe0f}1\u{20e3}", 2),
            ("末尾是键帽9\u{fe0f}\u{20e3}", 12),
            ("❤", 1),
            ("…—", 2),
            ("─│┌", 3),
            ("▪•◦☑☐✓▏", 7),
            ("a\u{200b}b", 2),
            ("\t\u{1}", 0),
            ("", 0),
            ("末尾是表情🎉", 12),
            ("☰⚊𝌆𝍠", 8),
            ("㉈㉏", 2),
            ("㉇㉐", 4),
            ("末尾是卦象䷿", 12),
        ] {
            assert_eq!(width(s), w, "{s:?}");
        }
        assert_eq!(char_width('中'), 2);
        assert_eq!(char_width('\u{301}'), 0);
        assert_eq!(char_width('\u{200d}'), 0);
        assert_eq!(char_width('é'), 1);
        for (c, w) in [(0x16fe3, 2), (0x16fe4, 0), (0x16ff0, 2), (0x16ff1, 2), (0x18d08, 2), (0x18d09, 1), (0x1aff0, 2), (0x1aff4, 1), (0x1affb, 2), (0x1affc, 1), (0x1affe, 2), (0x1d356, 2), (0x1d357, 1), (0x1d376, 2), (0x2637, 2), (0x2638, 1), (0x268f, 2), (0x2690, 1), (0x4dc0, 2), (0x4dff, 2)] {
            assert_eq!(char_width(char::from_u32(c).unwrap()), w, "{c:x}");
        }
    }

    #[test]
    fn the_tables_are_sorted_and_do_not_overlap() {
        for t in [ZERO, WIDE] {
            assert!(t.iter().all(|r| r.0 <= r.1));
            assert!(t.windows(2).all(|p| p[0].1 < p[1].0));
        }
    }

    #[test]
    fn a_cluster_keeps_joined_emoji_and_marks_whole() {
        assert_eq!(cluster("👨‍👩‍👧x"), ("👨‍👩‍👧".len(), 2));
        assert_eq!(cluster("e\u{301}x"), (3, 1));
        assert_eq!(cluster("🇨🇳🇯🇵"), (8, 2));
        assert_eq!(cluster("ab"), (1, 1));
        assert_eq!(cluster("a\u{301}b"), (3, 1));
        assert_eq!(cluster("好"), (3, 2));
        assert_eq!(cluster(""), (0, 0));
    }

    // 以下五条照搬旧版 `linebreak.rs` 的测试。
    #[test]
    fn english_breaks_at_spaces_and_chinese_anywhere() {
        assert_eq!(fold("hello wonderful world", 12), ["hello ", "wonderful ", "world"]);
        assert_eq!(fold("你好世界", 5), ["你好", "世界"]);
    }

    #[test]
    fn an_english_word_after_chinese_is_not_split() {
        assert_eq!(fold("派子代理，prompt 写：先", 14), ["派子代理，", "prompt 写：先"]);
    }

    #[test]
    fn closing_punctuation_never_starts_a_line() {
        assert_eq!(fold("会先睡十五秒再读文件。）", 20), ["会先睡十五秒再读文", "件。）"]);
        assert_eq!(fold("say hi, world", 6), ["say ", "hi, ", "world"]);
    }

    #[test]
    fn opening_brackets_never_end_a_line_and_ellipses_stay_whole() {
        assert_eq!(fold("看这里（注释）", 8), ["看这里", "（注释）"]);
        assert_eq!(fold("等一下……好", 7), ["等一", "下……好"]);
    }

    #[test]
    fn a_word_longer_than_the_line_is_cut_and_a_full_space_stays_behind() {
        assert_eq!(fold("abcdefgh", 3), ["abc", "def", "gh"]);
        assert_eq!(fold("ab cd", 2), ["ab ", "cd"]);
        assert_eq!(fold("", 5), [""]);
    }

    #[test]
    fn emoji_are_never_split_and_every_width_terminates() {
        assert_eq!(fold("好👨‍👩‍👧好🎉", 4), ["好👨‍👩‍👧", "好🎉"]);
        assert_eq!(fold("🇨🇳🇯🇵🇨🇳", 3), ["🇨🇳", "🇯🇵", "🇨🇳"]);
        assert_eq!(fold("你好。", 1), ["你", "好", "。"]);
        let s = "混排 mixed，文字（with brackets）和 emoji 🎉🎉 以及一个很长的词 supercalifragilistic……结尾😀";
        for w in 0..40 {
            let lines = fold(s, w);
            assert_eq!(lines.concat(), s, "宽 {w}：字一个不少");
            for l in &lines {
                assert!(width(l.trim_end()) <= w.max(2), "宽 {w}：{l:?}");
            }
        }
    }

    /// 一个字一个字量、每个字都看一遍能不能断的写法：[`wrap`] 抄近路的几处（剩下的放得进一行就不量、一串英文一口气走过去）
    /// 折出来都得和它一样。
    fn plainly(s: &str, width: usize) -> Vec<(u32, u32)> {
        let (width, mut out) = (width.max(1), Vec::new());
        let (mut start, mut used, mut i, mut brk, mut prev) = (0, 0, 0, None, (0, 0, ' '));
        while i < s.len() {
            let (n, w) = cluster(&s[i..]);
            let c = s[i..].chars().next().unwrap();
            let (_, pw, pc) = prev;
            if i > start && !NO_START.contains(c) && !NO_END.contains(pc) && (pc.is_whitespace() || pw > 1 || w > 1) {
                brk = Some((i, used));
            }
            if i > start && used + w > width {
                let (cut, before) = match brk {
                    _ if c == ' ' => (i + n, used),
                    Some(b) => b,
                    None if prev.0 > start && NO_START.contains(c) => (prev.0, used - pw),
                    None => (i, used),
                };
                i = i.max(cut);
                out.push((start as u32, cut as u32));
                (start, used, brk) = (cut, used - before, None);
                continue;
            }
            (used, prev, i) = (used + w, (i, w, c), i + n);
        }
        out.push((start as u32, s.len() as u32));
        out
    }

    #[test]
    fn the_short_cuts_break_where_measuring_every_character_does() {
        const BITS: [&str; 28] = [
            "a", "word", "target/release/mi", "--features=\"tls", "x,", "(y)", "[", "!", "~", " ", "  ", "\t", "\u{1}", "\u{7f}", "é", "a\u{301}", "汉字", "，", "（", "。）", "……", "\u{3000}", "😀", "👨‍👩‍👧", "🇨🇳",
            "❤\u{fe0f}", "~\u{fe0f}", "尾\u{200b}",
        ];
        let mut rnd = crate::core::log::tests::dice(31);
        let mut got = Vec::new();
        for _ in 0..4000 {
            let mut s: String = (0..rnd(24)).map(|_| BITS[rnd(BITS.len())]).collect();
            s.push_str(["", "结尾是中文", "😀", " "][rnd(4)]);
            for w in [0, 1, 2, 3, 5, 8, 13, 20, 39, 60, s.len().max(1) - 1, s.len(), s.len() + 1, width(&s)] {
                wrap(&s, w, &mut got);
                assert_eq!(got, plainly(&s, w), "{s:?} 宽 {w}");
            }
        }
        for (set, c) in [NO_START, NO_END].iter().flat_map(|s| (0..0x10000).filter_map(char::from_u32).map(move |c| (s, c))) {
            assert_eq!(has(set, c), set.contains(c), "{c:?}");
        }
        // 常用的汉字不查表，和表里写的一样。
        assert!((0x4e00..0xa000).all(|c| listed(WIDE, c) && !listed(ZERO, c) && char_width(char::from_u32(c).unwrap()) == 2));
        assert_eq!(['\u{4dff}', '\u{a000}', '\u{a4d0}'].map(char_width), [2, 2, 1]);
    }

    /// 改字的先后的（Unicode 里带 Bidi_Control 的就是这十二个）。
    const TURNS: [char; 12] =
        ['\u{61c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}'];

    fn washed(s: &str) -> String {
        let (mut out, mut esc) = (String::new(), 0);
        s.chars().for_each(|c| strip(&mut esc, c, &mut out));
        out
    }

    #[test]
    fn escape_sequences_and_control_characters_never_get_through() {
        for (s, want) in [
            // CSI：颜色、移光标、清屏；带中间字、私有记号
            ("红\x1b[31m字\x1b[0m尾", "红字尾"),
            ("\x1b[2J\x1b[H\x1b[?1049h\x1b[>1u\x1b[1;5H结尾是中文", "结尾是中文"),
            // OSC：BEL 收尾、ST（ESC \）收尾、8 位的 ST 收尾；OSC 52 写剪贴板、改标题
            ("前\x1b]52;c;aGk=\x07后", "前后"),
            ("前\x1b]0;标题😀\x1b\\后", "前后"),
            ("前\x1b]8;;http://x\u{9c}链接\x1b]8;;\u{9c}后", "前链接后"),
            // DCS、APC、PM、SOS
            ("a\x1bPq#0;2;0;0;0\x1b\\b\x1b_Gi=1\x1b\\c\x1b^x\x07d\x1bXy\x07e", "abcde"),
            // C1 的 8 位写法：CSI、OSC、DCS，和别的 C1
            ("前\u{9b}31m中\u{9d}0;t\u{7}后\u{90}x\u{9c}尾\u{85}\u{8d}", "前中后尾"),
            // 两个字的序列（ESC c 重置终端、ESC 7）、带中间字的（ESC ( B）
            ("a\x1bcb\x1b7c\x1b(Bd", "abcd"),
            // 别的控制字符和 DEL；制表符、换行原样
            ("a\x00b\x07c\x08d\re\x7ff\u{1}\tg\nh", "abcdef\tg\nh"),
            // 单独一个 ESC 结尾、没收尾的序列
            ("结尾是中文\x1b", "结尾是中文"),
            ("结尾\x1b[31", "结尾"),
            ("结尾\x1b]0;标题没收尾", "结尾"),
            // 没收尾的序列到行尾为止，下一行照常
            ("\x1b]0;标题\n下一行😀", "\n下一行😀"),
            ("\x1b[12\n下一行", "\n下一行"),
            // 序列里来了不该有的字：序列到此为止，这个字照常
            ("\x1b[3中文", "中文"),
            ("\x1b中", "中"),
            // 夹在中文、表情之间的控制符
            ("中\x1b[1m😀\u{9b}2K文\u{7f}字🎉", "中😀文字🎉"),
            // 让后面的字反着排的
            ("前\u{202e}反着\u{202c}后\u{2066}😀\u{2069}结尾是中文\u{200f}", "前反着后😀结尾是中文"),
            ("", ""),
        ] {
            assert_eq!(washed(s), want, "{s:?}");
            // 一个字一个字分开来读（流着来的内容），结果一样
            let (mut out, mut esc) = (String::new(), 0);
            for (i, c) in s.char_indices() {
                let mut part = String::new();
                strip(&mut esc, c, &mut part);
                out.push_str(&part);
                assert!(!part.contains(|c: char| c != '\t' && c != '\n' && (c.is_control() || TURNS.contains(&c))), "{s:?} 第 {i} 字节");
            }
            assert_eq!(out, want, "{s:?} 分开读");
            assert_eq!(dirty(s), s.contains(|c: char| c != '\t' && c != '\n' && (c.is_control() || TURNS.contains(&c))), "{s:?}");
            let mut buf = String::new();
            assert_eq!(tidy(s, &mut buf), want, "{s:?}");
        }
        let mut buf = String::new();
        assert_eq!(one_line("名字\x1b[31m\t说明\n第二行\u{9b}1m结尾是中文", &mut buf), "名字 说明 第二行结尾是中文");
        assert_eq!(one_line("干净的😀", &mut buf).as_ptr(), "干净的😀".as_ptr());
        assert_eq!(one_line("名\u{202e}字😀", &mut buf), "名字😀");
        // 0 到 0x2100 的每一个字：控制字符、改字的先后的都不出来，别的都原样（零宽连接符是表情的一部分）
        for n in 0..0x2100u32 {
            let c = char::from_u32(n).unwrap();
            let got = washed(&format!("{c}好"));
            let kept = c == '\t' || c == '\n' || !c.is_control() && !TURNS.contains(&c);
            assert_eq!(dirty(&format!("好{c}")), !kept, "{n:#x}");
            let opens_string = [0x90, 0x98, 0x9d, 0x9e, 0x9f].contains(&n);
            assert!(got == format!("{c}好") && kept || !kept && (got == "好" || opens_string && got.is_empty()), "{n:#x}：{got:?}");
        }
    }

    #[test]
    fn only_an_ascii_space_may_hang_past_the_width() {
        // 调用方只裁行末的 ' '：别的空白（全角空格、不换行空格、em 空格）落在满格处时不能挂在行末。
        for s in ["一二三四五六七八九十一二\u{3000}结尾是中文", "abcdefghijkl\u{a0}mn", "一二三四五六\u{2003}表情😀", "一二三四五六七八九十一\u{3000}\u{3000}尾"] {
            for w in 1..30 {
                for l in fold(s, w) {
                    assert!(width(l.trim_end_matches(' ')) <= w.max(2), "宽 {w}：{l:?}");
                }
                assert_eq!(fold(s, w).concat(), s, "宽 {w}：字一个不少");
            }
        }
        assert_eq!(fold("一二三四五六七八九十一二\u{3000}尾", 24), ["一二三四五六七八九十一二", "\u{3000}尾"]);
        assert_eq!(fold("ab cd", 2), ["ab ", "cd"]);
    }

    #[test]
    fn truncation_counts_the_ellipsis_and_keeps_characters_whole() {
        assert_eq!(cut("hello", 5), "hello");
        assert_eq!(cut("hello!", 5), "hell…");
        assert_eq!(cut("你好世界", 5), "你好…");
        assert_eq!(cut("你好世界", 4), "你…");
        assert_eq!(cut("表情🎉🎉", 7), "表情🎉…");
        assert_eq!(cut("表情🎉🎉", 8), "表情🎉🎉");
        assert_eq!(cut("👨‍👩‍👧家", 3), "👨‍👩‍👧…");
        assert_eq!(cut("abc", 1), "…");
        assert_eq!(cut("abc", 0), "");
    }
}
