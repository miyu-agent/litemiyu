//! 代码块按语言着色。只是词法上的近似，不做语法分析：一行从左往右认一遍，先后照旧版的 `markdown/code/lexer.rs`，
//! 每种语言认什么在 `code.txt`。能跨行的只有块注释和三个引号的字符串，停在哪一种里和语言记在一起，见 [`paint`]。
//! 属于 head 层，md 用。都标着 `#[cold]`：没有带语言的代码块，这里一个字节都不载入。

use crate::base::split::lean;
use super::style::{Role, Sty};
use crate::base::opt::{index, split};

/// 一种语言一行，格子之间隔一个制表符：名字、开关、行注释的记号、块注释的头和尾、关键字、类型、常量。每个名字后面跟一个空格；
/// 每个词后面跟一个逗号，不分大小写的语言的关键字后面也是空格（见 [`index`]）。
///
/// 开关一个字母一样：`c` 大写开头的名字是类型，`q` 单引号、`b` 反引号括起来的也是字符串，`t` 三个引号的字符串，`m` `名字!` 是宏，
/// `a` `#[…]` 是属性，`p` 一行打头的 `#名字` 是预处理指令，`d` `@名字` 是装饰器，`v` `$名字` 是变量，`f` `-名字` 是参数，`s` `[名字]` 占一行的是段名，
/// `g` 有标签，`k`、`e` 后面跟着 `:`、`=` 的是键，`x` 是 diff。
const TABLE: &str = include_str!("code.txt");

/// 每种语言那一行从哪起；最后是末尾。
static ROWS: [u16; 24] = {
    let (mut rows, mut n, mut i) = ([0; 24], 0, 0);
    while i < TABLE.len() {
        if TABLE.as_bytes()[i] == b'\n' {
            n += 1;
            rows[n] = i as u16 + 1;
        }
        i += 1;
    }
    assert!(n == 22);
    rows[23] = i as u16 + 1;
    rows
};

/// 代码块开头的一行 `t`：围栏后面头一个词是语言的名字，是第几种（从 1 数）；没有写、不认得的是 0。
#[cold]
#[inline(never)]
pub fn find(t: &str) -> u32 {
    // 一个个字节看：`trim_start_matches` 四个字一起比，要在平常的一段里放 16 个字节的常数。
    let info = &t[t.bytes().position(#[cold] |b| !matches!(b, b'`' | b'~' | b' ' | b'\t')).unwrap_or(t.len())..];
    let name = &info[..info.bytes().position(#[cold] |b| b <= b' ').unwrap_or(info.len())];
    let mut row = 0;
    while row + 1 < ROWS.len() {
        if split(&TABLE[ROWS[row] as usize..], '\t').is_some_and(#[cold] |(names, _)| index(names, b' ', name).is_some()) {
            return row as u32 + 1;
        }
        row += 1;
    }
    0
}

/// 名字里的字。自己写几段标点和符号，不用标准库的字母表：平常走的代码用不到它，为这里带进来不值得。
#[cold]
#[inline(never)]
fn word(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || c == '_'
        || c >= '\u{c0}'
            && !matches!(c, '×' | '÷' | '\u{2000}'..='\u{3004}' | '\u{3008}'..='\u{3020}' | '・' | '\u{e000}'..='\u{f8ff}'
                | '\u{fe00}'..='\u{ff0f}' | '\u{ff1a}'..='\u{ff20}' | '\u{ff3b}'..='\u{ff40}' | '\u{ff5b}'..='\u{ff65}' | '\u{ffe0}'..='\u{1faff}')
}

/// 代码里碰得到的空白。
#[cold]
fn blank(c: char) -> bool {
    matches!(c, ' ' | '\u{a0}' | '\u{3000}')
}

struct Pen<'a> {
    s: &'a str,
    /// 从第几个字节到第几个字节露得出来：别处的字不用查是什么。
    show: (usize, usize),
    /// 有哪几个开关，一个字母一位。
    has: u32,
    line: &'a str,
    block: Option<(&'a str, &'a str)>,
    /// 关键字、类型、常量。
    words: [&'a str; 3],
    /// 在 `<标签 …>` 里。
    tag: bool,
    /// 里面的变量要分开着色的字符串到哪为止。
    quote: usize,
}

impl<'a> Pen<'a> {
    #[cold]
    fn has(&self, c: u8) -> bool {
        self.has >> (c & 31) & 1 > 0
    }

    /// 第 `i` 个字节起的那个字；过了末尾是 `\0`。
    #[cold]
    fn at(&self, i: usize) -> char {
        self.s.get(i..).and_then(|s| s.chars().next()).unwrap_or('\0')
    }

    /// 从第 `i` 个字节起，连着的名字里的字到哪为止。
    #[cold]
    fn run(&self, mut i: usize) -> usize {
        while word(self.at(i)) {
            i += self.at(i).len_utf8();
        }
        i
    }

    /// 第 `i` 个字节以前、以后头一个不是空白的字；没有的是 `\0`。
    #[cold]
    #[inline(never)]
    fn before(&self, mut i: usize) -> char {
        loop {
            let c = self.s[..i].chars().next_back().unwrap_or('\0');
            if !blank(c) {
                return c;
            }
            i -= c.len_utf8();
        }
    }

    #[cold]
    fn after(&self, mut i: usize) -> char {
        while blank(self.at(i)) {
            i += self.at(i).len_utf8();
        }
        self.at(i)
    }

    /// 能跨行的第 `kind` 种（1 块注释，2、3 三个双引号、单引号），从第 `from` 个字节起找它的收尾：到哪为止，什么颜色，到行尾还没有收尾的是哪一种。
    #[cold]
    #[inline(never)]
    fn long(&self, kind: u32, from: usize) -> (usize, Role, u32) {
        let (end, role) = match kind {
            1 => (self.block.map_or("", |b| b.1), Role::Faint),
            2 => ("\"\"\"", Role::Good),
            _ => ("'''", Role::Good),
        };
        for i in from..self.s.len() {
            if self.s.as_bytes()[i..].starts_with(end.as_bytes()) {
                return (i + end.len(), role, 0);
            }
        }
        (self.s.len(), role, kind)
    }

    /// 从第 `i` 个字节的引号起的字符串到哪为止：没有收尾的到行尾。
    #[cold]
    fn string(&self, i: usize) -> usize {
        let (b, mut j) = (self.s.as_bytes(), i + 1);
        while j < b.len() {
            match b[j] {
                b'\\' => j += 2,
                c if c == b[i] => return j + 1,
                _ => j += 1,
            }
        }
        b.len()
    }

    /// `$名字`、`${…}`、`$(…)`、`$1`、`$?` 到哪为止。
    #[cold]
    fn variable(&self, i: usize) -> usize {
        let close = match self.at(i + 1) {
            '{' => b'}',
            '(' => b')',
            '@' | '#' | '?' | '*' | '!' | '$' | '-' => return i + 2,
            _ => return self.run(i + 1),
        };
        (self.till(i + 2, #[cold] |b| b == close) + 1).min(self.s.len())
    }

    /// 从第 `i` 个字节起，头一个 `to` 认的字节在哪；没有的是末尾。
    #[lean]
    fn till(&self, mut i: usize, to: impl Fn(u8) -> bool) -> usize {
        while i < self.s.len() && !to(self.s.as_bytes()[i]) {
            i += 1;
        }
        i
    }

    /// 这个名字、字符串是不是键：在一行的开头，或者 `{`、`,`、`-` 后面，后面跟着键的记号。
    #[cold]
    #[inline(never)]
    fn key(&self, i: usize, end: usize) -> bool {
        let next = self.after(end);
        (self.has(b'k') && next == ':' || self.has(b'e') && next == '=') && matches!(self.before(i), '\0' | '{' | ',' | '-') && self.at(end + self.at(end).len_utf8()) != ':'
    }

    /// `w` 在不在第 `k` 串词里。这一串里最后一个字节就是隔开它们的那个。
    #[cold]
    fn known(&self, k: usize, w: &str) -> bool {
        self.words[k].as_bytes().last().is_some_and(|&sep| index(self.words[k], sep, w).is_some())
    }

    /// 一个名字：宏、键、标签、常量、关键字、类型、函数，照这个先后认。
    #[cold]
    #[inline(never)]
    fn name(&self, i: usize) -> (usize, Role, u32) {
        let end = self.run(i);
        if self.has(b'm') && self.at(end) == '!' && self.at(end + 1) != '=' {
            return (end + 1, Role::Code, 0);
        }
        // 露不出来的不用查。
        if end <= self.show.0 || i >= self.show.1 {
            return (end, Role::Text, 0);
        }
        let (w, next) = (&self.s[i..end], self.after(end));
        let (mut n, mut low, mut letter) = (0, false, false);
        for c in w.chars() {
            n += 1;
            low |= matches!(c, 'a'..='z' | '\u{df}'..='\u{ff}' | 'α'..='ω' | 'а'..='џ');
            letter |= c != '_' && !c.is_ascii_digit();
        }
        let role = if self.tag && next == '=' || self.key(i, end) {
            Role::CodeProperty
        } else if self.tag && matches!(self.before(i), '<' | '/') {
            Role::Chip
        } else if self.known(2, w) {
            Role::CodeNumber
        } else if self.known(0, w) {
            Role::Chip
        } else if self.known(1, w) {
            Role::CodeType
        } else if n > 1 && letter && !low {
            // 全大写的当常量。
            Role::CodeNumber
        } else if next == '(' {
            Role::Accent
        } else if low && self.has(b'c') && w.as_bytes()[0].is_ascii_uppercase() {
            Role::CodeType
        } else {
            Role::Text
        };
        (end, role, 0)
    }

    /// 从第 `i` 个字节起的一样东西，交回的同 [`Pen::long`]。
    #[cold]
    #[inline(never)]
    fn token(&mut self, i: usize) -> (usize, Role, u32) {
        let (b, rest) = (self.s.as_bytes(), &self.s[i..]);
        let (c, prev) = (self.at(i), self.s[..i].chars().next_back());
        let next = if c.is_ascii() { self.at(i + 1) } else { '\0' };
        let apart = prev.is_none_or(blank);
        // 双引号里的变量会展开的语言：字符串里的变量分开着色。
        if c == '"' && self.has(b'v') && i >= self.quote {
            self.quote = self.string(i);
        }
        if i < self.quote {
            if c == '$' && i + 1 < self.quote {
                return (self.variable(i).min(self.quote), Role::Code, 0);
            }
            let mut j = i;
            while j < self.quote && !(b[j] == b'$' && j > i && j + 1 < self.quote) {
                j += 1 + (b[j] == b'\\') as usize;
            }
            return (j.min(self.quote), Role::Good, 0);
        }
        if let Some((open, _)) = self.block
            && rest.starts_with(open)
        {
            return self.long(1, i + open.len());
        }
        if self.has(b'a') && (rest.starts_with("#[") || rest.starts_with("#![")) {
            // 方括号配平为止。
            let (mut deep, mut j) = (0, i);
            while j < b.len() {
                deep += (b[j] == b'[') as i32 - (b[j] == b']') as i32;
                j += 1;
                if deep == 0 && b[j - 1] == b']' {
                    break;
                }
            }
            return (j, Role::Code, 0);
        }
        // `a#b` 里的 `#` 不是注释。
        if !self.line.is_empty() && rest.starts_with(self.line) && (apart || self.line != "#") {
            return (b.len(), Role::Faint, 0);
        }
        if word(next) && (c == '@' && self.has(b'd') || c == '#' && self.has(b'p') && self.before(i) == '\0') {
            return (self.run(i + 1), Role::Code, 0);
        }
        if c == '$' && self.has(b'v') {
            return (self.variable(i), Role::Code, 0);
        }
        if c == '<' && self.has(b'g') && (word(next) || next == '/') {
            self.tag = true;
            return (i + 1 + (next == '/') as usize, Role::CodeOperator, 0);
        }
        if c == '>' && self.tag {
            self.tag = false;
            return (i + 1, Role::CodeOperator, 0);
        }
        if self.has(b't') && (rest.starts_with("\"\"\"") || rest.starts_with("'''")) {
            return self.long(if c == '"' { 2 } else { 3 }, i + 3);
        }
        if c == '"' || c == '\'' && self.has(b'q') || c == '`' && self.has(b'b') {
            let end = self.string(i);
            return (end, if self.key(i, end) { Role::CodeProperty } else { Role::Good }, 0);
        }
        if c.is_ascii_digit() && !prev.is_some_and(word) {
            return (self.till(i, #[cold] |b| !b.is_ascii_alphanumeric() && b != b'.' && b != b'_'), Role::CodeNumber, 0);
        }
        if c == '-' && apart && self.has(b'f') && (next == '-' || word(next) && next != '_' && !next.is_ascii_digit()) {
            let mut j = i;
            while !matches!(self.at(j), '\0' | '=') && !blank(self.at(j)) {
                j += self.at(j).len_utf8();
            }
            return (j, Role::Warn, 0);
        }
        if word(c) {
            return self.name(i);
        }
        let end = self.till(i, #[cold] |b| !b"=+-*/%<>!&|^~?:".contains(&b));
        if end > i {
            return (end, Role::CodeOperator, 0);
        }
        // 别的一个字，连同后面的空格。
        (self.till(i + c.len_utf8(), #[cold] |b| b != b' '), Role::Text, 0)
    }
}

/// 代码块里的一行 `s` 着色，每一段到哪为止、什么样子接在 `out` 后面。`hue` 的低 5 位是语言（[`find`]），高 3 位是上一行停在哪一种没有收尾的里
/// （[`Pen::long`]，0 是没有）；交回这一行停在哪，给下一行用。只有第 `show.0` 到第 `show.1` 个字节露得出来，别处照平常的样子。
#[cold]
#[inline(never)]
pub fn paint(hue: u32, s: &str, show: (u32, u32), out: &mut Vec<(u32, Sty)>) -> u32 {
    let lang = hue as usize & 31;
    let mut row = &TABLE[ROWS[lang - 1] as usize..ROWS[lang] as usize - 1];
    let mut cell = #[cold] || {
        let (cell, rest) = split(row, '\t').unwrap_or((row, ""));
        row = rest;
        cell
    };
    cell(); // 名字
    let mut pen = Pen {
        s,
        show: (show.0 as usize, show.1 as usize),
        has: cell().bytes().fold(0, #[cold] |m, b| m | 1 << (b & 31)),
        line: cell(),
        block: split(cell(), ' '),
        words: [cell(), cell(), cell()],
        tag: false,
        quote: 0,
    };
    // 露不出来的只看停在哪：没有接着上一行、也没有能跨行的记号的，不用一样一样认。
    if show.0 == show.1 && hue >> 5 == 0 {
        let long = [pen.block.map_or("", #[cold] |b| b.0), if pen.has(b't') { "\"\"\"" } else { "" }, if pen.has(b't') { "'''" } else { "" }];
        let b = s.as_bytes();
        if !(0..b.len()).any(#[cold] |i| long.iter().any(#[cold] |l| l.as_bytes().first() == Some(&b[i]) && b[i..].starts_with(l.as_bytes()))) {
            return hue;
        }
    }
    let all = if pen.has(b'x') {
        Some(match s.as_bytes() {
            [b'+', b'+', b'+', ..] | [b'-', b'-', b'-', ..] | [b'@', b'@', ..] => Role::Code,
            [b'+', ..] => Role::Good,
            [b'-', ..] => Role::Error,
            _ => Role::Text,
        })
    } else {
        (pen.has(b's') && pen.after(0) == '[' && pen.before(s.len()) == ']').then_some(Role::CodeType)
    };
    let (mut i, mut open) = (0, hue >> 5);
    while i < s.len() {
        let (end, role);
        (end, role, open) = match all {
            Some(role) => (s.len(), role, 0),
            None if open > 0 => pen.long(open, i),
            None => pen.token(i),
        };
        let sty = Sty::of(if end <= pen.show.0 || i >= pen.show.1 { Role::Text } else { role });
        match out.last_mut() {
            Some(last) if last.1 == sty => last.0 = end as u32,
            _ => out.push((end as u32, sty)),
        }
        i = end;
    }
    lang as u32 | open << 5
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一段代码一行一行着色，交回每一段的字和颜色；顺便查段是连着的、盖住整行、颜色不一样才分开，还有露出来的那一截和整行着色的一样。
    fn colored(code: &str, lang: &str) -> Vec<(String, Role)> {
        let mut hue = find(lang);
        assert!(hue > 0, "{lang}");
        let mut all = Vec::new();
        for s in code.split('\n') {
            let (mut spans, n) = (Vec::new(), s.len() as u32);
            let next = paint(hue, s, (0, n), &mut spans);
            let look = |spans: &[(u32, Sty)], i: usize| spans[spans.partition_point(|p| p.0 as usize <= i)].1;
            for (a, b) in [(0, 0), (n / 3, n / 2), (n / 2, n)] {
                let mut part = Vec::new();
                assert_eq!(paint(hue, s, (a, b), &mut part), next, "露不露得出来，停在的地方一样：{s}");
                (a..b).for_each(|i| assert!(look(&part, i as usize) == look(&spans, i as usize), "{s} 的第 {i} 个字节，只看 {a}..{b}"));
            }
            hue = next;
            let mut from = 0;
            for w in spans.windows(2) {
                assert!(w[0].0 < w[1].0 && w[0].1 != w[1].1, "{spans:?}");
            }
            assert_eq!(spans.last().map_or(0, |p| p.0), n);
            for (end, sty) in spans {
                all.push((s[from..end as usize].to_string(), sty.role));
                from = end as usize;
            }
        }
        all
    }

    /// `word` 是哪一段里的字，那一段什么颜色。
    fn role(all: &[(String, Role)], word: &str) -> Role {
        all.iter().find(|(s, _)| s.trim() == word).unwrap_or_else(|| panic!("没有单独的一段 {word}：{all:?}")).1
    }

    #[test]
    fn every_language_is_found_by_its_names() {
        assert_eq!(ROWS.windows(2).filter(|w| w[0] < w[1]).count(), 23);
        for (i, row) in TABLE.split('\n').enumerate() {
            let cells: Vec<&str> = row.split('\t').collect();
            assert!(cells.len() <= 7 && cells[0].ends_with(' '), "{row}");
            for name in cells[0].split_whitespace() {
                assert_eq!([name.to_string(), format!("```{name}"), format!("~~~~ {} x", name.to_uppercase())].map(|t| find(&t)), [i as u32 + 1; 3], "{name}");
            }
            for words in cells.iter().skip(4).filter(|w| !w.is_empty()) {
                assert!(words.ends_with([',', ' ']) && !words.contains(if words.ends_with(' ') { ',' } else { ' ' }), "{words}");
            }
        }
        for name in ["", " ", "没有", "rus", "rustt", "rs,", "text", "a rust"] {
            assert_eq!(find(name), 0, "{name}");
        }
    }

    /// 照搬旧版 `markdown/code/tests.rs` 的几段，颜色换成这里的角色。
    #[test]
    fn each_kind_of_word_has_its_own_color() {
        use Role::*;
        let cases: &[(&str, &str, &[(&str, Role)])] = &[
            ("Py", r#"def norm(x): return "a\"b" + 0.5  # done"#, &[("def", Chip), ("norm", Accent), (r#""a\"b""#, Good), ("0.5", CodeNumber), ("# done", Faint)]),
            (
                "rs",
                "#[derive(Debug)]\nlet v: Vec<String> = vec![MAX_SIZE, 1]; // 注释\nfn f() -> i32 { true }",
                &[("#[derive(Debug)]", Code), ("let", Chip), ("Vec", CodeType), ("String", CodeType), ("vec!", Code), ("MAX_SIZE", CodeNumber), ("=", CodeOperator), ("// 注释", Faint), ("i32", CodeType), ("->", CodeOperator), ("true", CodeNumber)],
            ),
            ("rust", "/* 一\n二 */ let x\n/*/ 三 */ fn", &[("/* 一", Faint), ("二 */", Faint), ("let", Chip), ("/*/ 三 */", Faint), ("fn", Chip)]),
            ("python", "@dataclass\nx = \"\"\"doc\n'''more\"\"\" + None", &[("@dataclass", Code), ("\"\"\"doc", Good), ("'''more\"\"\"", Good), ("None", CodeNumber)]),
            ("json", r#"{"name": "x", "n": 1, "ok": true}"#, &[(r#""name""#, CodeProperty), (r#""x""#, Good), (r#""n""#, CodeProperty), ("true", CodeNumber)]),
            ("yaml", "key: value\n- item: 2", &[("key", CodeProperty), ("item", CodeProperty), ("2", CodeNumber)]),
            ("toml", "[server]\nport = 80", &[("[server]", CodeType), ("port", CodeProperty), ("80", CodeNumber)]),
            ("css", "a { color: red; }", &[("color", CodeProperty)]),
            ("bash", "rm $HOME/tmp ${X} --force -v a#b", &[("$HOME", Code), ("${X}", Code), ("--force", Warn), ("-v", Warn), ("a#b", Text)]),
            ("bash", r#"echo "hi $USER, ${HOME}!" 'no $X'"#, &[("$USER", Code), ("${HOME}", Code), (r#""hi"#, Good), ("'no $X'", Good)]),
            ("diff", "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-旧的\n+新的\n 不变", &[("--- a/x", Code), ("@@ -1 +1 @@", Code), ("-旧的", Error), ("+新的", Good), ("不变", Text)]),
            ("html", r#"<div class="a">x</div> <!-- 注 -->"#, &[("div", Chip), ("class", CodeProperty), (r#""a""#, Good), ("<!-- 注 -->", Faint)]),
            ("python", "def 求和é(甲): return 1", &[("求和é", Accent)]),
            ("ts", "interface Foo { bar: string }", &[("interface", Chip), ("Foo", CodeType), ("string", CodeType)]),
            ("c", "#include <stdio.h>\n  #define MAX 10", &[("#include", Code), ("#define", Code), ("MAX", CodeNumber)]),
            ("sql", "SELECT id from t where n = NULL -- 注", &[("SELECT", Chip), ("from", Chip), ("NULL", Chip), ("-- 注", Faint)]),
        ];
        for (lang, code, want) in cases {
            let all = colored(code, lang);
            for (word, r) in *want {
                assert_eq!(role(&all, word), *r, "{lang} 的 {word}：{all:?}");
            }
        }
    }

    /// 没有收尾的、只有半个记号的、空的、一行只有多字节的字，都走得到头，切在字的边界上。
    #[test]
    fn half_written_lines_are_colored_to_their_end() {
        let odd = ["", " ", "\\", "\"\\", "'", "\"", "`", "/*", "/", "$", "\"$", "\"a$", "${", "$(中", "\"${中\"", "#", "#[", "#[[中]", "@", "<", "</", ">", "-", "--", "- ", "\"\"\"", "'''", "\"\"\"中\\", "中文", "😀", "e\u{301}", "　全角　", "r!", "r!=", "a::b", "'\\中'", "\"\\中$x\""];
        for row in TABLE.split('\n') {
            let name = row.split(' ').next().unwrap();
            for a in odd {
                colored(a, name);
                odd.iter().for_each(|b| drop(colored(&format!("{a}{b}\n{b} {a}"), name)));
            }
        }
    }
}
