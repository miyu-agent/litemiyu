//! 不建树的 JSON 扫描器：按键路径找值、遍历对象、解转义，全程不分配。
//! 写的一侧只有字符串转义。

use crate::base::split::lean;
use super::fmt;

/// 一个值的原文切片（两头没有空白）。
#[derive(Clone, Copy)]
pub struct Raw<'a>(pub &'a str);

const DEPTH: u32 = 64;

fn ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && matches!(b[i], b' ' | b'\n' | b'\r' | b'\t') {
        i += 1;
    }
    i
}

/// 从引号开始跳过一个字符串，交回引号后面的位置。
fn skip_str(b: &[u8], mut i: usize) -> Option<usize> {
    i += 1;
    loop {
        match *b.get(i)? {
            b'"' => return Some(i + 1),
            b'\\' => i += 2,
            _ => i += 1,
        }
    }
}

/// 跳过一个值，交回它后面的位置。整段在内存里的走这个（递归的）：流过来的每个事件都要这样走好几遍，
/// 它比分块的 [`Scan`] 快（同一个场景量过，CPU 差两成）；两边认的语法只差 [`Scan`] 还放过 `NaN`、`Infinity`，别的都一样，有测试对着比。
fn skip(b: &[u8], i: usize, depth: u32) -> Option<usize> {
    let i = ws(b, i);
    match *b.get(i)? {
        b'"' => skip_str(b, i),
        c @ (b'{' | b'[') => {
            if depth >= DEPTH {
                return None;
            }
            let close = if c == b'{' { b'}' } else { b']' };
            let mut i = ws(b, i + 1);
            if *b.get(i)? == close {
                return Some(i + 1);
            }
            loop {
                if c == b'{' {
                    i = ws(b, i);
                    if *b.get(i)? != b'"' {
                        return None;
                    }
                    i = ws(b, skip_str(b, i)?);
                    if *b.get(i)? != b':' {
                        return None;
                    }
                    i += 1;
                }
                i = ws(b, skip(b, i, depth + 1)?);
                match *b.get(i)? {
                    b',' => i += 1,
                    x if x == close => return Some(i + 1),
                    _ => return None,
                }
            }
        }
        b't' => b[i..].starts_with(b"true").then_some(i + 4),
        b'f' => b[i..].starts_with(b"false").then_some(i + 5),
        b'n' => b[i..].starts_with(b"null").then_some(i + 4),
        b'-' | b'0'..=b'9' => {
            let mut j = i + 1;
            while j < b.len() && matches!(b[j], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-') {
                j += 1;
            }
            Some(j)
        }
        _ => None,
    }
}

/// 整段恰好是一个值，连字符串里面都合法：最严的服务也读得了。
#[cfg(any(test, feature = "testing", feature = "agent"))]
pub fn legal(text: &str) -> bool {
    let (mut scan, mut b) = (Scan::default(), text.as_bytes());
    loop {
        let (n, tok) = scan.next(b);
        b = &b[n..];
        match tok {
            Tok::Bad => return false,
            Tok::More => return scan.end() && !scan.flaw && !scan.odd,
            _ => {}
        }
    }
}

/// 整段是不是恰好一个合法的值。
#[cold]
pub fn valid(src: &str) -> bool {
    let b = src.as_bytes();
    skip(b, 0, 0).is_some_and(|e| ws(b, e) == b.len())
}

/// 整段作为一个值。
pub fn root(src: &str) -> Option<Raw<'_>> {
    let b = src.as_bytes();
    let s = ws(b, 0);
    let e = skip(b, s, 0)?;
    Some(Raw(&src[s..e]))
}

/// 按键路径找值；数组下标写成数字字符串。
pub fn get<'a>(src: &'a str, path: &[&str]) -> Option<Raw<'a>> {
    let mut cur = root(src)?;
    for key in path {
        cur = cur.child(key)?;
    }
    Some(cur)
}

impl<'a> Raw<'a> {
    /// 对象里键是 `key` 的头一格、数组里第 `key` 项（下标写成数字）；找到就停，后面的不看。
    pub fn child(self, key: &str) -> Option<Raw<'a>> {
        let (mut i, mut n) = (1, 0usize);
        let want = fmt::parse_u64(key);
        loop {
            let (k, v, next) = self.item(i)?;
            if k.map_or(want == Some(n as u64), |k| k == key) {
                return Some(v);
            }
            (i, n) = (next, n + 1);
        }
    }

    /// 容器里从第 `i` 个字节起的下一项：键（对象才有，原文）、值、再下一项从哪起。没有了、写坏了的是 `None`。
    pub fn item(self, i: usize) -> Option<(Option<&'a str>, Raw<'a>, usize)> {
        let b = self.0.as_bytes();
        let mut i = ws(b, i);
        let key = match *b.first()? {
            b'{' if b.get(i) == Some(&b'"') => {
                let ke = skip_str(b, i)?;
                let key = &self.0[i + 1..ke - 1];
                i = ws(b, ke);
                if b.get(i) != Some(&b':') {
                    return None;
                }
                i = ws(b, i + 1);
                Some(key)
            }
            b'[' if b.get(i).is_some_and(|&c| c != b']') => None,
            _ => return None,
        };
        let e = skip(b, i, 1)?;
        let next = ws(b, e);
        Some((key, Raw(&self.0[i..e]), if b.get(next) == Some(&b',') { next + 1 } else { next }))
    }

    pub fn is_object(self) -> bool {
        self.0.as_bytes().first() == Some(&b'{')
    }

    pub(crate) fn is_null(self) -> bool {
        self.0 == "null"
    }

    pub(crate) fn as_bool(self) -> Option<bool> {
        match self.0 {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }

    pub fn as_u64(self) -> Option<u64> {
        fmt::parse_u64(self.0)
    }

    /// 字符串的原文（仍带转义，不带两头的引号）。
    pub(crate) fn as_str_raw(self) -> Option<&'a str> {
        let s = self.0;
        (s.len() >= 2 && s.as_bytes()[0] == b'"').then(|| &s[1..s.len() - 1])
    }

    /// 字符串解掉转义接到 `out` 后面；不是字符串交回 false。
    pub fn unescape_into(self, out: &mut String) -> bool {
        match self.as_str_raw() {
            Some(s) => {
                unescape(s, out);
                true
            }
            None => false,
        }
    }

    /// 遍历数组的每一项。
    #[cold]
    pub fn each(self, f: &mut dyn FnMut(Raw<'a>)) {
        let mut i = 1;
        while let Some((None, v, next)) = self.item(i) {
            f(v);
            i = next;
        }
    }

    /// 遍历对象的每一格；键是原文（不带引号，不解转义）。
    pub fn fields(self, f: &mut dyn FnMut(&'a str, Raw<'a>)) {
        let mut i = 1;
        while let Some((Some(k), v, next)) = self.item(i) {
            f(k, v);
            i = next;
        }
    }
}

fn hex4(b: &[u8], i: usize) -> Option<u32> {
    let mut n = 0u32;
    for &c in b.get(i..i + 4)? {
        n = n << 4 | (c as char).to_digit(16)?;
    }
    Some(n)
}

/// 解字符串原文里的转义，接到 `out` 后面。落单的代理写成 U+FFFD。
/// 不许内联：用它的地方有十几处，每处抄一份多出约 700 字节。
#[inline(never)]
pub fn unescape(s: &str, out: &mut String) {
    let at = out.len();
    out.push_str(s);
    // SAFETY: 就地解只在反斜杠（ASCII）处动手，挪的是两个反斜杠之间的整段，写进去的是完整的字，所以还是合法的 UTF-8。
    let v = unsafe { out.as_mut_vec() };
    let n = unescape_in(&mut v[at..]);
    v.truncate(at + n);
}

/// 就地解转义（解出来不会比原文长），交回解完的长度。原文是合法的 UTF-8 时解出来的也是。
/// 坏的转义（`\u` 后面不是四个十六进制数字、末尾落单的反斜杠）照字面留下：[`valid`] 不看转义里面写的什么，
/// 这种串进得来，不能因为它丢掉后面的字。
pub fn unescape_in(b: &mut [u8]) -> usize {
    let Some(mut r) = b.iter().position(|&c| c == b'\\') else { return b.len() };
    let mut w = r;
    loop {
        // 这里 b[r] 是反斜杠：它这个转义解成哪个字、原文占几个字节。
        let (ch, used) = match b.get(r + 1) {
            Some(b'n') => ('\n', 2),
            Some(b't') => ('\t', 2),
            Some(b'r') => ('\r', 2),
            Some(b'b') => ('\x08', 2),
            Some(b'f') => ('\x0c', 2),
            Some(b'u') => match hex4(b, r + 2) {
                Some(hi) if (0xD800..0xDC00).contains(&hi) => match (b.get(r + 6), b.get(r + 7), hex4(b, r + 8)) {
                    (Some(b'\\'), Some(b'u'), Some(lo)) if (0xDC00..0xE000).contains(&lo) => {
                        (char::from_u32(0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)).unwrap_or('\u{FFFD}'), 12)
                    }
                    _ => ('\u{FFFD}', 6),
                },
                Some(u) => (char::from_u32(u).unwrap_or('\u{FFFD}'), 6),
                None => ('\\', 1),
            },
            // 转义的都是 ASCII（`"`、`\\`、`/`）；别的照字面。
            Some(&x) if x < 0x80 => (x as char, 2),
            // 后面是多字节的字：只丢掉反斜杠，那个字留给下面照原样挪。
            Some(_) => {
                r += 1;
                ('\0', 0)
            }
            None => ('\\', 1),
        };
        if used > 0 {
            w += ch.encode_utf8(&mut b[w..]).len();
            r += used;
        }
        let next = b[r..].iter().position(|&c| c == b'\\').map_or(b.len(), |p| r + p);
        b.copy_within(r..next, w);
        w += next - r;
        r = next;
        if r == b.len() {
            return w;
        }
    }
}

/// 一个字符串值的原文（带着两头的引号）就地变成它的内容，不另拷一份；不是字符串的是 `None`。
pub fn into_string(mut raw: Vec<u8>) -> Option<String> {
    let last = raw.len().checked_sub(1).filter(|&l| l > 0 && raw[0] == b'"' && raw[l] == b'"')?;
    let n = unescape_in(&mut raw[1..last]);
    raw.copy_within(1..1 + n, 0);
    raw.truncate(n);
    String::from_utf8(raw).ok()
}

/// 写转义后的字符串内容（不带引号）。
pub fn esc_inner(s: &str, out: &mut Vec<u8>) {
    const H: &[u8; 16] = b"0123456789abcdef";
    let b = s.as_bytes();
    let mut from = 0;
    for (i, &c) in b.iter().enumerate() {
        let rep: &[u8] = match c {
            b'"' => b"\\\"",
            b'\\' => b"\\\\",
            b'\n' => b"\\n",
            b'\r' => b"\\r",
            b'\t' => b"\\t",
            0..=0x1f => b"",
            _ => continue,
        };
        out.extend_from_slice(&b[from..i]);
        if rep.is_empty() {
            out.extend_from_slice(b"\\u00");
            out.push(H[(c >> 4) as usize]);
            out.push(H[(c & 15) as usize]);
        } else {
            out.extend_from_slice(rep);
        }
        from = i + 1;
    }
    out.extend_from_slice(&b[from..]);
}

/// 字符串内容（还带着转义）一截一截到的时候：`b` 的开头这么多个字节可以先拿去用，剩下的（至多 11 个字节）是
/// 没收全的半个转义、成对代理的前一半、半个字，等下一截到了接在前面再看。`b` 要从一个完整的地方起头。
pub fn whole(b: &[u8]) -> usize {
    let mut end = b.len();
    // 半个字：最后三个字节里有一个领头的字节，它要的长度还没到齐。
    if let Some(p) = b[end.saturating_sub(3)..].iter().rposition(|&c| c >= 0xC0) {
        let p = end.saturating_sub(3) + p;
        let need = if b[p] >= 0xF0 { 4 } else if b[p] >= 0xE0 { 3 } else { 2 };
        if end - p < need {
            end = p;
        }
    }
    // 结尾的转义：最后六个字节里最后一个反斜杠，前面连着奇数个（算它自己）才是一个转义的开头。
    while let Some(p) = b[end.saturating_sub(6)..end].iter().rposition(|&c| c == b'\\') {
        let p = end.saturating_sub(6) + p;
        if b[..=p].iter().rev().take_while(|&&c| c == b'\\').count() % 2 == 0 {
            break;
        }
        // `\u` 后面已经来了的不全是十六进制数字：再等也收不全，[`unescape`] 照字面留下它，算收全了。
        let need = if b.get(p + 1).is_none_or(|&c| c == b'u') && b[p + 1..].iter().skip(1).take(4).all(u8::is_ascii_hexdigit) { 6 } else { 2 };
        // 收全了的：只有成对代理的前一半还要等后一半。
        let lone = end - p == 6 && need == 6 && hex4(b, p + 2).is_some_and(|u| (0xD800..0xDC00).contains(&u));
        if end - p >= need && !lone {
            break;
        }
        end = p;
        // 再往前还是一个前一半的，后面跟着的已经不是它的后一半了：不用等。
        if lone {
            break;
        }
    }
    end
}

/// 字符串内容写得不合法的（[`Scan::flaw`]）重新写一遍：先照 [`unescape`] 解出来再转义，所以和界面上看到的字一样。
#[lean]
pub fn mend(raw: &str) -> String {
    let (mut text, mut out) = (String::new(), Vec::new());
    unescape(raw, &mut text);
    esc_inner(&text, &mut out);
    String::from_utf8(out).unwrap_or_default()
}

/// 不切在转义中间的一截字符串内容（还带着转义）是不是以落单的前一半代理结尾（`\ud83d` 这样六个字节）：后一半可能在
/// 下一截里，单独解出来就成了两个 U+FFFD。
pub fn half(b: &[u8]) -> bool {
    b.len() - whole(b) == 6
}

/// 写带引号的 JSON 字符串。
pub fn esc(s: &str, out: &mut Vec<u8>) {
    out.push(b'"');
    esc_inner(s, out);
    out.push(b'"');
}

/// 分块喂的严格扫描器：喂的时候不用整段在内存里。拉式：[`Scan::next`] 往前走到下一个值的开头或者结尾就停，
/// 交回用掉了几个字节，所以调用方能把一个值的原文一截一截原样拷走、随时停下。
///
/// 这个文件里有三个扫描器，各有各的用处：
/// - 整段在内存里的（[`valid`]、[`root`]、[`Raw`] 的几个方法）走递归的 `skip`：要的是「从这个字节起跳过一个值」，
///   递归的写法比拿 `Scan` 来跳快两成。它和 `Scan` 认的语法一样（只有 `Scan` 放过 `NaN`、`Infinity`），有测试拿随机改动的文档对着比。
/// - `Scan`：一行不整个在内存里的时候用（日志的行、请求体、SSE）。
/// - [`Walk`]：给界面用。不合法的也尽量往下读，各层的键都留着，字符串一截一截交、不切在转义和字的中间。
///   没有并进 `Scan`：它的十几处用法都在界面里（`Walk::key`、`Ev`、容错的行为都是界面照着写的），并了要跟着改界面；
///   核心这边原来借它找字符串的切点，那一点已经另有 [`whole`]。
#[derive(Clone, Copy)]
pub struct Scan {
    st: u8,
    /// 现在在第几层容器里；各层是不是对象（按位）。
    depth: u8,
    objs: u64,
    /// `true`、`false`、`null` 还没走到的那几个字节。`NaN`、`Infinity`、`-Infinity` 也认：有的 Python 服务会写进来。
    lit: &'static [u8],
    /// 碰到过 `NaN`、`Infinity`：不是真的 JSON，要写进请求的（调用的参数）算坏的。
    pub odd: bool,
    /// 走过的字符串里有认不得的转义、落单的代理、没有转义的控制字：语法宽一点的读得了，别的读不了，照抄进请求会被拒。键里只看 `\u`。
    pub flaw: bool,
    /// 刚读到的键（原文，超长的截掉）。
    key: [u8; KEY],
    klen: u8,
    /// 正在走的字符串到这里为止是不是以 `\n` 这个转义结尾。
    nl: bool,
    /// 切在两块里的、代理的 `\u`：到这里为止的四位数。
    unit: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(any(test, feature = "testing"), derive(Debug))]
pub enum Tok {
    /// 这一块用完了。
    More,
    /// 下一个字节是一个值的开头（还没用掉）。
    Value,
    /// 一个值刚走完。
    End,
    Bad,
}

const S_VALUE: u8 = 0;
/// 刚报过 `Value`，下一个字节就是值的开头。
const S_START: u8 = 1;
const S_ARRAY: u8 = 2;
const S_OBJECT: u8 = 3;
const S_KEY: u8 = 4;
const S_IN_KEY: u8 = 5;
const S_COLON: u8 = 6;
const S_STR: u8 = 7;
const S_NUM: u8 = 8;
const S_LIT: u8 = 9;
const S_AFTER: u8 = 10;
const S_BAD: u8 = 11;
/// 加在 `S_IN_KEY`、`S_STR` 上：上一个字节是反斜杠。
const S_ESC: u8 = 16;
/// 在 `S_STR` 的一个 `\u` 里，加的是下一个字节排在第几（从反斜杠数起；前一半代理后面要紧跟着后一半，接着数到 11）。
const S_UNIT: u8 = 32;
/// 加在 `S_UNIT` 上：这个 `\u` 在键里。
const S_KEYED: u8 = 64;

impl Default for Scan {
    fn default() -> Scan {
        Scan { st: S_VALUE, depth: 0, objs: 0, lit: b"", odd: false, flaw: false, key: [0; KEY], klen: 0, nl: false, unit: 0 }
    }
}

impl Scan {
    /// 现在在第几层容器里（刚报的值是这一层容器的一项；最外面的值是 0）。
    pub fn depth(&self) -> u8 {
        self.depth
    }

    /// 最里面的那一层容器是不是对象。
    pub fn in_object(&self) -> bool {
        self.depth > 0 && self.objs >> (self.depth - 1) & 1 == 1
    }

    /// 最近读到的键：刚报的值在对象里时就是它的键。
    pub fn key(&self) -> &[u8] {
        &self.key[..self.klen as usize]
    }

    /// 刚走完的字符串是不是以换行（`\n` 这个转义）结尾。
    pub fn ended_nl(&self) -> bool {
        self.nl
    }

    /// 后面没有了：是不是恰好走完了一个值。
    pub fn end(&mut self) -> bool {
        if self.st == S_NUM {
            self.st = S_AFTER;
        }
        self.st == S_AFTER && self.depth == 0
    }

    /// 正在读键的话，把这个字节接到键后面。
    fn put_key(&mut self, c: u8) {
        if self.st & !S_ESC == S_IN_KEY && (self.klen as usize) < KEY {
            self.key[self.klen as usize] = c;
            self.klen += 1;
        }
    }

    /// 字符串里反斜杠后面是 `c`，再后面是 `rest`：对不对。交回 `rest` 里顺便看过了几个字节。
    #[inline(never)]
    fn escape(&mut self, c: u8, rest: &[u8]) -> usize {
        match c {
            b'u' if hex4(rest, 0).is_some_and(|u| !(0xD800..0xE000).contains(&u)) => return 4,
            b'u' => self.st = S_UNIT + 2,
            _ => self.flaw |= !matches!(c, b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't'),
        }
        0
    }

    /// [`S_UNIT`] 的下一个字节，交回用掉了没有。不对的记下来，照平常的字接着走。
    #[cold]
    #[inline(never)]
    fn unit(&mut self, c: u8) -> usize {
        let (key, at) = (self.st & S_KEYED, self.st & 15);
        let hex = (c as char).to_digit(16);
        let good = match at {
            6 => c == b'\\',
            7 => c == b'u',
            _ => {
                self.unit = self.unit << 4 | hex.unwrap_or(0) as u16;
                hex.is_some()
            }
        };
        let half = self.unit >> 10; // 0x36 是前一半，0x37 是后一半
        let whole = at == 5 && half != 0x36 || at == 11;
        self.flaw |= !good || whole && (half == 0x37) != (at == 11);
        self.nl = at == 7 && c == b'n';
        let (used, back) = (good || at == 7, if key > 0 { S_IN_KEY } else { S_STR });
        let then = if good && !whole { self.st + 1 } else { back };
        self.st = back;
        if used {
            self.put_key(c);
        }
        self.st = then;
        used as usize
    }

    fn close(&mut self) -> Tok {
        self.depth -= 1;
        self.st = S_AFTER;
        Tok::End
    }

    /// 往前走到下一个记号，交回（用掉了几个字节，记号）。
    pub fn next(&mut self, b: &[u8]) -> (usize, Tok) {
        let mut i = 0;
        loop {
            if matches!(self.st, S_VALUE | S_ARRAY | S_OBJECT | S_KEY | S_COLON | S_AFTER) {
                i = ws(b, i);
            }
            let Some(&c) = b.get(i) else { return (i, Tok::More) };
            match self.st {
                S_ARRAY if c == b']' => return (i + 1, self.close()),
                S_VALUE | S_ARRAY => {
                    self.st = S_START;
                    return (i, Tok::Value);
                }
                S_START => {
                    i += 1;
                    match c {
                        b'"' => (self.st, self.nl) = (S_STR, false),
                        b'{' | b'[' if (self.depth as u32) < DEPTH => {
                            let obj = c == b'{';
                            self.objs = self.objs & !(1 << self.depth) | (obj as u64) << self.depth;
                            self.depth += 1;
                            self.st = if obj { S_OBJECT } else { S_ARRAY };
                        }
                        b't' => (self.st, self.lit) = (S_LIT, b"rue"),
                        b'f' => (self.st, self.lit) = (S_LIT, b"alse"),
                        b'n' => (self.st, self.lit) = (S_LIT, b"ull"),
                        b'N' => (self.st, self.lit, self.odd) = (S_LIT, b"aN", true),
                        b'I' => (self.st, self.lit, self.odd) = (S_LIT, b"nfinity", true),
                        b'-' | b'0'..=b'9' => self.st = S_NUM,
                        _ => self.st = S_BAD,
                    }
                }
                S_OBJECT if c == b'}' => return (i + 1, self.close()),
                S_OBJECT | S_KEY if c == b'"' => {
                    i += 1;
                    (self.st, self.klen) = (S_IN_KEY, 0);
                }
                S_COLON if c == b':' => {
                    i += 1;
                    self.st = S_VALUE;
                }
                S_AFTER if self.depth > 0 => {
                    i += 1;
                    let obj = self.in_object();
                    match c {
                        b',' => self.st = if obj { S_KEY } else { S_VALUE },
                        b'}' if obj => return (i, self.close()),
                        b']' if !obj => return (i, self.close()),
                        _ => self.st = S_BAD,
                    }
                }
                S_STR => {
                    // 字符串占了一行的绝大部分：这一圈里不回上面去分状态。
                    let mut nl = self.nl;
                    loop {
                        match b.get(i) {
                            Some(b'"') => {
                                (self.st, self.nl) = (S_AFTER, nl);
                                return (i + 1, Tok::End);
                            }
                            Some(b'\\') if i + 1 < b.len() => {
                                let c = b[i + 1];
                                nl = c == b'n';
                                i += 2;
                                if !matches!(c, b'n' | b'"' | b'\\') {
                                    i += self.escape(c, &b[i..]);
                                    if self.st != S_STR {
                                        self.nl = false;
                                        break;
                                    }
                                }
                            }
                            Some(b'\\') => {
                                self.st |= S_ESC;
                                return (i + 1, Tok::More);
                            }
                            Some(&c) => {
                                if c < b' ' {
                                    self.flaw = true;
                                }
                                nl = false;
                                i += 1;
                            }
                            None => {
                                self.nl = nl;
                                return (i, Tok::More);
                            }
                        }
                    }
                }
                S_IN_KEY => {
                    i += 1;
                    match c {
                        b'"' => self.st = S_COLON,
                        b'\\' => {
                            self.put_key(c);
                            self.st |= S_ESC;
                        }
                        _ => self.put_key(c),
                    }
                }
                S_NUM if c == b'I' => self.st = S_START,
                S_NUM => {
                    if !matches!(c, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-') {
                        self.st = S_AFTER;
                        return (i, Tok::End);
                    }
                    i += 1;
                }
                S_LIT => {
                    i += 1;
                    if c != self.lit[0] {
                        self.st = S_BAD;
                    } else if self.lit.len() == 1 {
                        self.st = S_AFTER;
                        return (i, Tok::End);
                    } else {
                        self.lit = &self.lit[1..];
                    }
                }
                S_BAD => return (b.len(), Tok::Bad),
                st if st & S_ESC != 0 => {
                    // 反斜杠后面的那个字节：是什么都跳过。
                    i += 1;
                    self.st = st & !S_ESC;
                    self.put_key(c);
                    self.nl = c == b'n';
                    if self.st == S_STR {
                        i += self.escape(c, &b[i..]);
                    } else if c == b'u' {
                        self.st = S_KEYED + S_UNIT + 2;
                    }
                }
                S_UNIT.. => i += self.unit(c),
                _ => self.st = S_BAD,
            }
        }
    }
}

/// 分块喂的扫描器：一行 JSON 不整个读进内存也能取出里面的值（日志里一条回答可以有几百 kB）。
/// 每喂一块，沿路碰到的东西交给回调；字符串是一截一截交的（还带着转义，但不会把一个转义或者一个字切成两半）。
pub struct Walk {
    /// 现在在第几层容器里；各层是不是对象（按位）。
    depth: u8,
    objs: u64,
    state: u8,
    /// 正在读的字符串是键；下一个字符串是键。
    is_key: bool,
    want_key: bool,
    /// 第 1 到 4 层的对象里刚读到的键（原文，超长的截掉）。
    keys: [[u8; KEY]; 5],
    klen: [u8; 5],
    tok: [u8; 24],
    tlen: u8,
    /// 见 [`Walk::at`]。
    at: usize,
}

pub enum Ev<'a> {
    Open,
    Close,
    /// 字符串值的一截原文；整个值给完了再来一个 `End`。
    Str(&'a str),
    End,
    /// 数字、`true`、`false`、`null`。
    Scalar(&'a str),
}

const KEY: usize = 16;
const BETWEEN: u8 = 0;
const IN_STR: u8 = 1;
const IN_SCALAR: u8 = 2;
const BAD: u8 = 3;

impl Default for Walk {
    fn default() -> Walk {
        Walk { depth: 0, objs: 0, state: BETWEEN, is_key: false, want_key: false, keys: [[0; KEY]; 5], klen: [0; 5], tok: [0; 24], tlen: 0, at: 0 }
    }
}

impl Walk {
    /// 正在交的这个值在第几层（最外面那个对象的值是第 1 层）。
    pub fn depth(&self) -> u8 {
        self.depth
    }

    /// 刚交的这件事到这一块的第几个字节为止。
    pub fn at(&self) -> usize {
        self.at
    }

    /// 第 `d` 层是对象（不然是数组）。
    pub fn in_object(&self, d: usize) -> bool {
        self.objs >> d & 1 == 1
    }

    /// 第 `d` 层（1 到 4）的对象里现在读到的键。
    pub fn key(&self, d: usize) -> &str {
        core::str::from_utf8(&self.keys[d][..self.klen[d] as usize]).unwrap_or("")
    }

    /// 喂一块，交回用掉了多少字节：没用掉的（半个转义、半个字）连同后面的下一次再喂。`last` 是后面没有了。
    /// 一块至少要有 12 个字节（一对代理的转义那么长），不然可能一个字节也用不掉。
    pub fn feed(&mut self, b: &[u8], last: bool, f: &mut dyn FnMut(&Walk, Ev)) -> usize {
        let mut i = 0;
        while i < b.len() {
            match self.state {
                IN_STR => {
                    // 找到这一截能交到哪：到引号，或者到这一块里最后一个完整的转义、完整的字为止。
                    let (mut j, mut closed, mut held) = (i, false, false);
                    while j < b.len() {
                        match b[j] {
                            b'"' => {
                                closed = true;
                                break;
                            }
                            b'\\' => {
                                let u = b.get(j + 1) == Some(&b'u');
                                // 前一半代理要连着后一半一起交。
                                let pair = u && hex4(b, j + 2).is_some_and(|h| (0xD800..0xDC00).contains(&h));
                                let need = if pair { 12 } else if u { 6 } else { 2 };
                                if j + need > b.len() && !(pair && j + 6 <= b.len() && last) {
                                    held = true;
                                    break;
                                }
                                j += if u { 6 } else { 2 };
                            }
                            _ => j += 1,
                        }
                    }
                    let mut end = j;
                    if !closed && !held {
                        // 这一块用完了：末尾不完整的那个字留到下一次。
                        end = match core::str::from_utf8(&b[i..j]) {
                            Ok(_) => j,
                            Err(e) if e.error_len().is_none() => i + e.valid_up_to(),
                            Err(_) => {
                                self.state = BAD;
                                return b.len();
                            }
                        };
                        held = end < j;
                    }
                    let piece = core::str::from_utf8(&b[i..end]).unwrap_or("");
                    if self.is_key {
                        let d = self.depth as usize;
                        if d < self.keys.len() {
                            let n = piece.len().min(KEY - self.klen[d] as usize);
                            self.keys[d][self.klen[d] as usize..][..n].copy_from_slice(&piece.as_bytes()[..n]);
                            self.klen[d] += n as u8;
                        }
                    } else if !piece.is_empty() {
                        self.at = end;
                        f(self, Ev::Str(piece));
                    }
                    i = end;
                    if closed {
                        i += 1;
                        self.state = BETWEEN;
                        if !self.is_key {
                            self.at = i;
                            f(self, Ev::End);
                        }
                    } else if held {
                        // 后面没有了：半个转义、半个字不要了。
                        return if last { b.len() } else { i };
                    }
                }
                IN_SCALAR => {
                    if matches!(b[i], b',' | b'}' | b']' | b' ' | b'\n' | b'\r' | b'\t') {
                        (self.state, self.at) = (BETWEEN, i);
                        f(self, Ev::Scalar(core::str::from_utf8(&self.tok[..self.tlen as usize]).unwrap_or("")));
                    } else {
                        if (self.tlen as usize) < self.tok.len() {
                            self.tok[self.tlen as usize] = b[i];
                            self.tlen += 1;
                        }
                        i += 1;
                    }
                }
                BETWEEN => {
                    let c = b[i];
                    i += 1;
                    self.at = i;
                    match c {
                        b' ' | b'\n' | b'\r' | b'\t' => {}
                        b'{' | b'[' => {
                            if self.depth >= 63 {
                                self.state = BAD;
                                return b.len();
                            }
                            self.depth += 1;
                            self.objs = self.objs & !(1 << self.depth) | ((c == b'{') as u64) << self.depth;
                            self.want_key = c == b'{';
                            f(self, Ev::Open);
                        }
                        b'}' | b']' => {
                            if self.depth == 0 {
                                self.state = BAD;
                                return b.len();
                            }
                            f(self, Ev::Close);
                            self.depth -= 1;
                            self.want_key = false;
                        }
                        b',' => self.want_key = self.objs >> self.depth & 1 == 1,
                        b':' => self.want_key = false,
                        b'"' => {
                            self.state = IN_STR;
                            self.is_key = self.want_key;
                            if self.is_key && (self.depth as usize) < self.keys.len() {
                                self.klen[self.depth as usize] = 0;
                            }
                        }
                        _ => {
                            (self.state, self.tlen) = (IN_SCALAR, 0);
                            i -= 1;
                        }
                    }
                }
                _ => return b.len(),
            }
        }
        if last && self.state == IN_SCALAR {
            self.state = BETWEEN;
            f(self, Ev::Scalar(core::str::from_utf8(&self.tok[..self.tlen as usize]).unwrap_or("")));
        }
        b.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn un(s: &str) -> String {
        let mut o = String::new();
        unescape(s, &mut o);
        o
    }

    #[test]
    fn get_by_path_and_index() {
        let s = r#" {"a":{"b":[10,{"c":"x\"y"},[1,2]],"d":null},"e":true,"f":-1.5e3,"中":"文😀"} "#;
        assert_eq!(get(s, &["a", "b", "0"]).unwrap().as_u64(), Some(10));
        assert_eq!(get(s, &["a", "b", "1", "c"]).unwrap().as_str_raw(), Some(r#"x\"y"#));
        assert_eq!(get(s, &["a", "b", "2", "1"]).unwrap().as_u64(), Some(2));
        assert!(get(s, &["a", "d"]).unwrap().is_null());
        assert_eq!(get(s, &["e"]).unwrap().as_bool(), Some(true));
        assert_eq!(get(s, &["f"]).unwrap().as_u64(), None);
        assert_eq!(get(s, &["中"]).unwrap().as_str_raw(), Some("文😀"));
        assert!(get(s, &["a", "b", "3"]).is_none());
        assert!(get(s, &["a", "x"]).is_none());
        assert!(get(s, &["a", "b", ""]).is_none());
    }

    #[test]
    fn skipping_does_not_get_lost_in_strings() {
        let s = r#"{"x":"}]\\\"{[","y":[{"z":"]"}],"w":7}"#;
        assert_eq!(get(s, &["w"]).unwrap().as_u64(), Some(7));
        assert_eq!(get(s, &["y", "0", "z"]).unwrap().as_str_raw(), Some("]"));
    }

    #[test]
    fn unescape_handles_u_and_surrogates() {
        assert_eq!(un(r#"a\n\t\"\\\/b"#), "a\n\t\"\\/b");
        assert_eq!(un(r"\u4e2d\u6587"), "中文");
        assert_eq!(un(r"\ud83d\ude00"), "😀");
        assert_eq!(un(r"结尾是表情\ud83d\ude00"), "结尾是表情😀");
        assert_eq!(un("原样的中文和表情😀"), "原样的中文和表情😀");
        // 落单的代理
        assert_eq!(un(r"x\ud83d"), "x\u{FFFD}");
        assert_eq!(un(r"\ude00y"), "\u{FFFD}y");
        assert_eq!(un(r"\ud83dz"), "\u{FFFD}z");
        // 坏的转义（截断的、不是十六进制的 `\u`，末尾落单的反斜杠）照字面留下：不越界，一个字也不丢。
        assert_eq!(un(r"ab\u12"), r"ab\u12");
        assert_eq!(un("ab\\"), "ab\\");
        assert_eq!(un(r"前\uZZZZ后面的字"), r"前\uZZZZ后面的字");
        assert_eq!(un(r"\u\n\u00é\u4e2d，结尾是中文"), "\\u\n\\u00é中，结尾是中文");
        assert_eq!(un("\\中"), "中");
        // 长的一段：解出来的字符串只占原文那么大，不是一路翻倍翻上去的。
        let raw = r"一行字\n".repeat(5000) + r"\ud83d\ude00结尾是中文";
        let mut out = String::new();
        unescape(&raw, &mut out);
        assert!(out.ends_with("一行字\n😀结尾是中文") && out.len() == 5000 * 10 + 19);
        assert_eq!(out.capacity(), raw.len());
    }

    #[test]
    fn whole_never_cuts_an_escape_a_pair_or_a_character() {
        // 各种东西挨着放：不管从哪里切，先交的那一截加上留下的接着切，解出来和整段一次解的一样。
        let src = r#"中文😀\"引号\\\\反斜杠\\\"\n\ud83d\ude00é\u00e9\\ud83d\ud83d\ud83d\ude00\ud83dx\ude00\u4e2d结尾是中文\ud83d\ude00"#.as_bytes();
        let mut want = String::new();
        unescape(core::str::from_utf8(src).unwrap(), &mut want);
        for size in 1..40 {
            let (mut got, mut held): (String, Vec<u8>) = Default::default();
            for (k, block) in src.chunks(size).enumerate() {
                held.extend_from_slice(block);
                let n = whole(&held);
                assert!(held.len() - n <= 11, "块长 {size} 第 {k} 块：留了 {}", held.len() - n);
                unescape(core::str::from_utf8(&held[..n]).unwrap(), &mut got);
                held.drain(..n);
            }
            unescape(core::str::from_utf8(&held).unwrap(), &mut got);
            assert_eq!(got, want, "块长 {size}");
        }
        // 结尾是完整的：全交。落单的后一半、普通的 \u、成对的两半都在：全交。
        for all in [r"abc", r"a\\", r"\n", r"\ude00", r"\u4e2d", r"\ud83d\ude00", r"\ud83dx", r"a\\\\u12", "中😀"] {
            assert_eq!(whole(all.as_bytes()), all.len(), "{all}");
        }
        // 留下的：半个转义、成对代理的前一半（连同它后面没收全的）、半个字。
        for (src, n) in [(r"ab\", 2), (r"ab\u12", 2), (r"ab\ud83d", 2), (r"ab\ud83d\", 2), (r"ab\ud83d\ude0", 2), (r"a\\\", 3), (r"ab\ud83d\ud83d", 8), (r"ab\ud83d\ud83d\ud83d", 14), (r"ab\ud83d\ud83d\u", 8)] {
            assert_eq!(whole(src.as_bytes()), n, "{src}");
        }
        assert_eq!((whole(&"中".as_bytes()[..2]), whole(&"a😀".as_bytes()[..4]), whole(&"aé".as_bytes()[..2])), (0, 1, 1));
    }

    #[test]
    fn however_badly_it_is_written_at_most_eleven_bytes_wait() {
        // 留下的放在 12 个字节的格子里，多一个就越界；一截四千字节的一个都不交，参数那里就一直转。每样五个拼在一起，从每一处切开：
        // 分两次解的和一次解的一样。
        const PARTS: [&str; 8] = [r"\u", r"\ud83d", r"\ude00", r"\", "1", "中", "u", r"\n"];
        let read = |b: &[u8], out: &mut String| unescape(core::str::from_utf8(b).unwrap(), out);
        for k in 0..PARTS.len().pow(5) {
            let src: String = (0..5).map(|i| PARTS[k / PARTS.len().pow(i) % PARTS.len()]).collect();
            let (b, mut want) = (src.as_bytes(), String::new());
            read(b, &mut want);
            for cut in 0..=b.len() {
                let (n, mut got) = (whole(&b[..cut]), String::new());
                assert!(cut - n <= 11, "{src} 切在 {cut}：留了 {}", cut - n);
                read(&b[..n], &mut got);
                read(&b[n..], &mut got);
                assert_eq!(got, want, "{src} 切在 {cut}");
            }
        }
    }

    #[test]
    fn esc_round_trips_with_chinese_and_emoji_at_the_end() {
        for s in ["", "plain", "引号\"和\\反斜杠\n换行\t制表\r", "控制\u{1}\u{1f}字符", "结尾是中文", "结尾是表情😀", "👨‍👩‍👧"] {
            let mut v = Vec::new();
            esc(s, &mut v);
            let text = std::str::from_utf8(&v).unwrap();
            assert!(valid(text), "{text}");
            let mut back = String::new();
            assert!(Raw(text).unescape_into(&mut back));
            assert_eq!(back, s);
        }
        let mut v = Vec::new();
        esc("a\u{1}😀", &mut v);
        assert_eq!(v, "\"a\\u0001😀\"".as_bytes());
    }

    #[test]
    fn each_and_fields() {
        let s = r#"{"k":"user","list":[1,"二",{"三":3}],"t":"好😀"}"#;
        let mut keys = Vec::new();
        root(s).unwrap().fields(&mut |k, v| keys.push((k, v.0)));
        assert_eq!(keys, [("k", "\"user\""), ("list", r#"[1,"二",{"三":3}]"#), ("t", "\"好😀\"")]);
        let items: Vec<_> = ["0", "1", "2", "3"].iter().map(|n| get(s, &["list", n]).map(|v| v.0)).collect();
        assert_eq!(items, [Some("1"), Some("\"二\""), Some(r#"{"三":3}"#), None]);
    }

    #[test]
    fn valid_rejects_garbage() {
        assert!(valid(r#"{"a":[1,2,{"b":null}]}"#));
        assert!(valid(" [] "));
        assert!(!valid(r#"{"a":1"#));
        assert!(!valid(r#"{"a":1} x"#));
        assert!(!valid(r#"{"a" 1}"#));
        assert!(!valid(r#"{"command":"ls"#));
        assert!(!valid(""));
        let deep = "[".repeat(100) + &"]".repeat(100);
        assert!(!valid(&deep));
    }

    /// 把一行切成 `size` 字节一块喂进去，记下每个字符串值（键路径 → 解了转义的内容）和标量、容器的开合。
    fn walked(src: &str, size: usize, cut_short: bool) -> Vec<String> {
        let (mut w, mut out, mut cur, mut off) = (Walk::default(), Vec::new(), String::new(), 0);
        let b = src.as_bytes();
        loop {
            let n = size.min(b.len() - off);
            let last = off + n == b.len();
            let used = w.feed(&b[off..off + n], last && !cut_short, &mut |w, ev| {
                let path = format!("{}/{}/{}@{}", w.key(1), w.key(2), w.key(3), w.depth());
                match ev {
                    Ev::Str(p) => unescape(p, &mut cur),
                    Ev::End => out.push(format!("{path}={}", core::mem::take(&mut cur))),
                    Ev::Scalar(t) => out.push(format!("{path}:{t}")),
                    Ev::Open => out.push(format!("{path}<")),
                    Ev::Close => out.push(format!("{path}>")),
                }
            });
            off += used;
            if last || used == 0 {
                break;
            }
        }
        if !cur.is_empty() {
            out.push(format!("…{cur}"));
        }
        out
    }

    #[test]
    fn walk_gives_the_same_values_however_the_line_is_cut() {
        // 转义、成对的代理、多字节的字都会落在块的边界上：每种块长切出来的结果都得和整块喂的一样。
        let line = r#"{"k":"assistant","reasoning":"先想\n再想，结尾是中文","text":"表情\ud83d\ude00和\u4e2d\u6587\\\"引号\"，结尾是中文","calls":[{"id":"c1","name":"shell","args":"{\"command\":\"echo 完\"}"},{"id":"c2","name":"view","args":"{}"}],"usage":{"input":1000,"output":200,"cache_read":680},"ok":true,"none":null,"first":500,"at":4000}"#;
        let whole = walked(line, line.len(), false);
        assert_eq!(whole[..6], ["//@1<", "k//@1=assistant", "reasoning//@1=先想\n再想，结尾是中文", "text//@1=表情😀和中文\\\"引号\"，结尾是中文", "calls//@2<", "calls//@3<"]);
        assert!(whole.contains(&"calls//args@3={\"command\":\"echo 完\"}".to_string()) && whole.contains(&"calls//id@3=c2".to_string()), "{whole:?}");
        assert_eq!(whole[whole.len() - 10..], ["usage//args@2<", "usage/input/args@2:1000", "usage/output/args@2:200", "usage/cache_read/args@2:680", "usage/cache_read/args@2>", "ok/cache_read/args@1:true", "none/cache_read/args@1:null", "first/cache_read/args@1:500", "at/cache_read/args@1:4000", "at/cache_read/args@1>"]);
        for size in 12..80 {
            assert_eq!(walked(line, size, false), whole, "块长 {size}");
        }
        // 没写完的一行（正在流的参数）：到最后一个完整的转义、完整的字为止。
        for (cut, want) in [(r#"{"command":"a\nb\"#, "…a\nb"), (r#"{"command":"a\u4e"#, "…a"), (r#"{"command" : "结尾😀"#, "…结尾😀"), (r#"{"command":"x\ud83d"#, "…x\u{FFFD}")] {
            assert_eq!(walked(cut, 64, false).last().unwrap(), want);
        }
        let half = "{\"command\":\"结尾是中".to_string();
        let bytes = [half.as_bytes(), &"文".as_bytes()[..2]].concat();
        let (mut w, mut got) = (Walk::default(), String::new());
        w.feed(&bytes, true, &mut |_, ev| {
            if let Ev::Str(p) = ev {
                got.push_str(p)
            }
        });
        assert_eq!(got, "结尾是中");
        // 中间不停下来等的那种喂法：半个字留给下一块。
        assert_eq!(walked(r#"{"a":"结尾是中文"}"#, 14, true), ["//@1<", "a//@1=结尾是中文", "a//@1>"]);
        // 不是 JSON 的、嵌得太深的：不越界，不交东西出来。
        assert!(walked("}{", 16, false).is_empty());
        assert!(walked(&"[".repeat(100), 16, false).len() == 63);
    }

    /// 把一段切成 `size` 字节一块喂进去，记下每个记号：在第几个字节、第几层、键、是不是在对象里。
    fn scanned(src: &[u8], size: usize) -> (Vec<String>, bool) {
        let (mut s, mut out, mut at) = (Scan::default(), Vec::new(), 0);
        for block in src.chunks(size) {
            let mut b = block;
            loop {
                let (n, tok) = s.next(b);
                at += n;
                b = &b[n..];
                match tok {
                    Tok::More => break,
                    Tok::Bad => return (out, false),
                    Tok::Value => out.push(format!("{at}<{}{}{}", s.depth(), if s.in_object() { "o" } else { "a" }, String::from_utf8_lossy(s.key()))),
                    Tok::End => out.push(format!("{at}>{}{}", s.depth(), if src[at - 1] == b'"' && s.ended_nl() { "n" } else { "" })),
                }
            }
        }
        let ok = s.end();
        (out, ok)
    }

    const DOCS: [&str; 6] = [
        r#"{"k":"assistant","reasoning":"先想\n再想，结尾是中文\n","text":"表情\ud83d\ude00和\u4e2d\\\"引号\"，结尾是表情😀","calls":[{"id":"c1","name":"shell","args":"{\"command\":\"echo 完\"}"},{}],"usage":{"input":1000,"cache_read":-6.8e+2},"ok":true,"none":null,"no":false,"at":4000}"#,
        r#" [ 1 , [ ] , { } , "" , [[[ "深" ]]] , { "一个很长很长的键，比十六个字节长" : 0 } ] "#,
        "\"只是一个字符串，结尾是中文\"",
        "-12.5e3",
        "null",
        r#"{"a\"b":"\\","\\":"x\\n","c":"\n"}"#,
    ];

    #[test]
    fn scan_tokens_are_the_same_however_the_input_is_cut() {
        let (whole, ok) = scanned(DOCS[0].as_bytes(), DOCS[0].len());
        assert!(ok);
        // 值的开头报在它的第一个字节前面，带着层数和键；结尾报在最后一个字节后面，层数和开头时一样。
        assert_eq!(whole[..6], ["0<0a", "5<1ok", "16>1", "29<1oreasoning", "65>1n", "73<1otext"]);
        for part in ["<2acalls", "<3oid", "<3oargs", "<2ocache_read"] {
            assert!(whole.iter().any(|t| t.ends_with(part)), "{part}: {whole:?}");
        }
        assert_eq!(whole.last().unwrap(), &format!("{}>0", DOCS[0].len()));
        for doc in DOCS {
            let whole = scanned(doc.as_bytes(), doc.len());
            assert!(whole.1, "{doc}");
            // 多字节的字、转义、成对的代理、键、数字、字面量都会落在块的边界上。
            for size in 1..40 {
                assert_eq!(scanned(doc.as_bytes(), size), whole, "块长 {size}：{doc}");
            }
        }
        let (toks, _) = scanned(DOCS[5].as_bytes(), 3);
        assert_eq!(toks, ["0<0a", "8<1oa\\\"b", "12>1", "18<1o\\\\", "24>1", "29<1oc", "33>1n", "34>0"]);
    }

    /// 字符串的内容合不合法：照标准一条条写的，不借上面的函数。代理要成对。
    fn strict(s: &[u8]) -> bool {
        let unit = |i: usize| {
            let e = s.get(i..i + 6)?;
            (e.starts_with(b"\\u") && e[2..].iter().all(u8::is_ascii_hexdigit)).then(|| u32::from_str_radix(core::str::from_utf8(&e[2..]).unwrap(), 16).unwrap())
        };
        let mut i = 0;
        while i < s.len() {
            i += match s[i] {
                0..=31 => return false,
                b'\\' => match (s.get(i + 1), unit(i), unit(i + 6)) {
                    (Some(b'u'), Some(0xD800..=0xDBFF), Some(0xDC00..=0xDFFF)) => 12,
                    (Some(b'u'), Some(0..=0xD7FF | 0xE000..), _) => 6,
                    (Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't'), ..) => 2,
                    _ => return false,
                },
                _ => 1,
            };
        }
        true
    }

    #[test]
    fn strings_that_only_a_lenient_reader_takes_are_noticed_and_mended() {
        const PARTS: [&str; 26] = [
            "中", "结尾😀", "a", "0", "d83d", "u", r"\n", r"\\", r#"\""#, r"\/", r"\b", r"\u4e2d", r"\u000A", r"\uE000", r"\ud83d", r"\uDE00", r"\ud83d\ude00", r"\uDBFF\uDFFF", r"\u12", r"\u", r"\q", r"\x41", r"\中", "\u{1}", "\t", "\u{1f}",
        ];
        let mut seed = 7u32;
        let mut rnd = |n: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize % n
        };
        let mut good = 0;
        for k in 0..4000 {
            // 先一样一样地来，再随手拼。
            let parts: Vec<&str> = if k < PARTS.len() { vec![PARTS[k]] } else { (0..1 + rnd(4)).map(|_| PARTS[rnd(PARTS.len())]).collect() };
            let s = parts.concat();
            let want = strict(s.as_bytes());
            good += want as usize;
            // 前后都有好的字符串。在键里的只看 `\u`，键还是原文。
            let in_key: String = parts.iter().map(|p| if matches!(*p, r"\q" | r"\x41" | r"\中" | "\u{1}" | "\t" | "\u{1f}") { "x" } else { p }).collect();
            let docs = [format!("{{\"头\":\"头\\n\",\"a\":[\"{s}\",1],\"b\":\"尾\"}}"), format!("[\"头\\n\",{{\"{s}\":\"尾\"}}]")];
            for (doc, size) in docs.iter().flat_map(|d| [1, 2, 3, 5, 7, d.len()].map(|n| (d, n))) {
                let mut scan = Scan::default();
                for mut b in doc.as_bytes().chunks(size) {
                    while let (n, Tok::Value | Tok::End) = scan.next(b) {
                        b = &b[n..];
                    }
                }
                let (want, key) = if doc.starts_with('{') { (want, "b") } else { (strict(in_key.as_bytes()), &*s) };
                assert_eq!((scan.end(), scan.flaw), (true, !want), "{doc:?} 块长 {size}");
                assert_eq!(scan.key(), &key.as_bytes()[..key.len().min(KEY)], "{doc:?} 块长 {size}");
            }
            let fixed = mend(&s);
            assert!(strict(fixed.as_bytes()) && un(&fixed) == un(&s), "{s:?} 成了 {fixed:?}");
        }
        assert!(good > 1000 && good < 3000, "{good}");
    }

    #[test]
    fn scan_accepts_exactly_what_the_recursive_scanner_does() {
        let whole = |b: &[u8]| skip(b, 0, 0).is_some_and(|e| ws(b, e) == b.len());
        let mut cases: Vec<Vec<u8>> = ["", " ", "{", "}", "[1,]", "{\"a\":1,}", "{\"a\" 1}", "tru", "truex", "nul l", "-", "1 2", "\"x", "\"\\", "[1 2]", "{1:2}", "{\"a\":}", "[,1]", "01e+-.5", "{\"a\":1}x"]
            .iter()
            .map(|s| s.as_bytes().to_vec())
            .collect();
        cases.push("[".repeat(64).into_bytes());
        cases.push(("[".repeat(64) + &"]".repeat(64)).into_bytes());
        cases.push(("[".repeat(65) + &"]".repeat(65)).into_bytes());
        cases.push(("{\"a\":".repeat(64) + "1" + &"}".repeat(64)).into_bytes());
        // 合法的文档上随手改一两个字节（删、换、插），两边的结论都得一样。
        let mut seed = 0x9E37_79B9u32;
        let mut rnd = |n: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize % n
        };
        const BYTES: &[u8] = b"{}[]\",:\\ tfn-0e.1x\n";
        for doc in DOCS {
            for _ in 0..3000 {
                let mut b = doc.as_bytes().to_vec();
                for _ in 0..1 + rnd(2) {
                    let at = rnd(b.len());
                    match rnd(3) {
                        0 => drop(b.remove(at)),
                        1 => b[at] = BYTES[rnd(BYTES.len())],
                        _ => b.insert(at, BYTES[rnd(BYTES.len())]),
                    }
                    if b.is_empty() {
                        break;
                    }
                }
                cases.push(b);
            }
        }
        let mut good = 0;
        for b in &cases {
            let want = whole(b);
            good += want as usize;
            for size in [b.len().max(1), 1, 5] {
                assert_eq!(scanned(b, size).1, want, "块长 {size}：{}", String::from_utf8_lossy(b));
            }
        }
        // 改过的里面合法的、不合法的都得有不少，不然这条测试没有比到什么。
        assert!(good > 500 && cases.len() - good > 5000, "{good} / {}", cases.len());
    }

    #[test]
    fn unescape_in_place_never_writes_past_what_it_has_read() {
        for (raw, want) in [
            (r"\n", "\n"),
            (r"头\u4e2d\ud83d\ude00尾，结尾是中文", "头中😀尾，结尾是中文"),
            (r"\ud83d", "\u{FFFD}"),
            (r"\ud83d\u4e2d", "\u{FFFD}中"),
            (r#"a\\\\b\/c\""#, "a\\\\b/c\""),
            ("\\中文", "中文"),
            ("没有转义，结尾是表情😀", "没有转义，结尾是表情😀"),
            (r"x\u00", r"x\u00"),
        ] {
            let mut b = raw.as_bytes().to_vec();
            let n = unescape_in(&mut b);
            assert_eq!(core::str::from_utf8(&b[..n]).unwrap(), want, "{raw}");
            let mut whole = String::new();
            unescape(raw, &mut whole);
            assert_eq!(whole, want, "{raw}");
        }
        assert_eq!(into_string(r#""引号\"和\u4e2d，结尾是表情\ud83d\ude00""#.as_bytes().to_vec()).unwrap(), "引号\"和中，结尾是表情😀");
        assert_eq!(into_string(b"\"\"".to_vec()).unwrap(), "");
        for not in ["", "\"", "12", "{\"a\":1}", "\"没有收尾的引号"] {
            assert_eq!(into_string(not.as_bytes().to_vec()), None, "{not}");
        }
        // `valid` 不看转义里面写的什么，所以坏的转义进得来：照字面留下，不崩、不丢字。
        for (raw, want) in [(r#""\u12""#, r"\u12"), (r#""\uZZZZ""#, r"\uZZZZ"), (r#""\u""#, r"\u"), (r#""ab\u12""#, r"ab\u12"), (r#""中\uZZZZ，结尾是中文""#, r"中\uZZZZ，结尾是中文")] {
            assert!(valid(raw), "{raw}");
            assert_eq!(into_string(raw.as_bytes().to_vec()).as_deref(), Some(want), "{raw}");
        }
    }
}
