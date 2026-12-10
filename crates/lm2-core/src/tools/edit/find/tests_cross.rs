//! 新旧两个 `find` 对拍（2026-11-27 帮手五十三）：随机造文件（CRLF、单个 `\r`、行尾空白、行首缩进不同、BOM、多字节的字、宽松那一层
//! 认的弯引号、全角、省略号、连字，重复的段）和要找的字，新的（记「变了的地方」）和旧的（每个字节记一对来处，`old.rs`）找出来的
//! 逐项相等；三层看法本身，每个字的边界换回原文的位置也逐个相等。

use super::{Level, View, find, old};

/// 不加依赖的伪随机数（xorshift64*），种子固定：红了照种子重现。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }
}

const WORDS: &[&str] = &[
    "fn",
    "let",
    "x",
    "total",
    "items",
    "中文",
    "汉字",
    "é",
    "😀",
    "\u{201C}hi\u{201D}",
    "it\u{2019}s",
    "a\u{00A0}b",
    "\u{FF21}\u{FF22}",
    "wait\u{2026}",
    "\u{FB01}le",
    "a\u{2014}b",
    "\u{2122}",
    "x\u{00B2}",
    "(",
    ")",
    "{",
    "}",
    ";",
    "=",
    "\"q\"",
    "'q'",
    "-",
    "...",
    "fi",
];
const BLANKS: &[&str] = &["", "", "", " ", "  ", "\t", " \t", "\u{3000}", "\u{00A0}"];
const BREAKS: &[&str] = &["\n", "\n", "\n", "\r\n", "\r\n", "\r", ""];

fn text(rng: &mut Rng) -> String {
    let mut out = String::new();
    if rng.below(8) == 0 {
        out.push('\u{FEFF}');
    }
    let lines = rng.below(12);
    let mut made: Vec<String> = Vec::new();
    for _ in 0..lines {
        // 重复的段：照抄前面的一行。
        if !made.is_empty() && rng.below(4) == 0 {
            let again = made[rng.below(made.len())].clone();
            out.push_str(&again);
            continue;
        }
        let mut line = String::new();
        line.push_str(rng.pick(&["", "", "    ", "\t", "  ", "        ", " \t"]));
        for i in 0..rng.below(6) {
            if i > 0 {
                line.push_str(rng.pick(&[" ", " ", "  ", "\t", "\u{2003}"]));
            }
            line.push_str(rng.pick(WORDS));
        }
        line.push_str(rng.pick(BLANKS));
        line.push_str(rng.pick(BREAKS));
        out.push_str(&line);
        made.push(line);
    }
    out
}

/// 字的边界上切一段。
fn slice(rng: &mut Rng, text: &str) -> String {
    let bounds: Vec<usize> = (0..=text.len())
        .filter(|i| text.is_char_boundary(*i))
        .collect();
    let a = bounds[rng.below(bounds.len())];
    let b = bounds[rng.below(bounds.len())];
    text[a.min(b)..a.max(b)].to_owned()
}

/// 要找的字：原文的一段原样、改一改（宽松那一层认的换法、换行、缩进）、另造的。
fn needle(rng: &mut Rng, text: &str) -> String {
    let piece = slice(rng, text);
    match rng.below(6) {
        0 | 1 => piece,
        2 => piece
            .replace("\r\n", "\n")
            .replace(['\u{201C}', '\u{201D}'], "\"")
            .replace('\u{2019}', "'")
            .replace('\u{00A0}', " ")
            .replace('\u{2026}', "..."),
        3 => piece
            .lines()
            .map(|l| format!("{}{}", rng.pick(&["", "  ", "\t", "    "]), l.trim()))
            .collect::<Vec<_>>()
            .join(rng.pick(&["\n", "\r\n"])),
        4 => piece.trim_end().replace(' ', "  "),
        _ => self::text(rng).lines().next().unwrap_or("").to_owned(),
    }
}

#[test]
fn the_new_find_matches_the_old_one_on_random_files() {
    let mut rng = Rng(0x5EED_0053);
    let mut cases = 0;
    let mut hits = [0usize; 4];
    while cases < 6000 {
        let text = text(&mut rng);
        let old_string = needle(&mut rng, &text);
        let all = rng.below(3) == 0;
        let new = find(&text, &old_string, all);
        let was = old::find(&text, &old_string, all);
        assert_eq!(
            format!("{new:?}"),
            format!("{was:?}"),
            "text={text:?} old={old_string:?} all={all}"
        );
        hits[match new {
            super::Found::At(_) => 0,
            super::Found::Many { .. } => 1,
            super::Found::Indented { .. } => 2,
            super::Found::Missing(_) => 3,
        }] += 1;
        cases += 1;
    }
    // 四种结果都碰到了不少：不是一直走同一条路。
    assert!(hits.iter().all(|n| *n > 100), "{hits:?}");
}

#[test]
fn every_view_maps_back_like_the_old_table() {
    let mut rng = Rng(0xF1E1_D053);
    for _ in 0..3000 {
        let text = text(&mut rng);
        for (level, was) in [
            (Level::Exact, old::Level::Exact),
            (Level::Loose, old::Level::Loose),
            (Level::Indent, old::Level::Indent),
        ] {
            let new = View::of(&text, level);
            let old = old::View::of(&text, was);
            assert_eq!(new.text.as_ref(), old.text, "{text:?}");
            let bounds: Vec<usize> = (0..=new.text.len())
                .filter(|i| new.text.is_char_boundary(*i))
                .collect();
            for (i, a) in bounds.iter().enumerate() {
                if *a < new.text.len() {
                    assert_eq!(
                        new.start_of(*a),
                        old.spans[*a].0,
                        "{text:?} {level:?} 起 {a}"
                    );
                }
                for b in &bounds[i + 1..] {
                    assert_eq!(
                        new.original(*a..*b),
                        old.spans[*a].0..old.spans[*b - 1].1,
                        "{text:?} {level:?} {a}..{b}"
                    );
                }
            }
        }
    }
}

#[test]
fn an_exact_view_of_a_file_without_crlf_borrows_it() {
    let text = "fn a() {}\n  x \u{201C}y\u{201D}\n";
    let view = View::of(text, Level::Exact);
    assert!(matches!(view.text, std::borrow::Cow::Borrowed(_)));
    assert!(view.marks.is_empty());
    // 有 CRLF 的：一行一项。
    let crlf = View::of("a\r\nb\r\nc", Level::Exact);
    assert_eq!(crlf.marks.len(), 2);
}
