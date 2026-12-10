//! 字符串、数字、字面量的扫法：在手上的一截（`window`）上成块地扫，截和截之间的状态记在局部变量里。

use std::mem;

use super::Reader;
use crate::{Error, Token, syntax};

/// 一边扫一边核对 UTF-8（跳过字符串时用：不存字，也要知道它合法）。块和块之间的半个字记在里面。
#[derive(Default)]
struct Utf8 {
    /// 这个字还差几个接续字节。
    need: u8,
    /// 下一个接续字节许可的范围（挡住过长的写法、代理、超过 U+10FFFF 的）。
    lo: u8,
    hi: u8,
}

impl Utf8 {
    /// 核对一段；不对的交回第几个字节不对。
    ///
    /// 不在半个字中间的（大多数时候）先整段交给标准库核（成块地核，ASCII 一次核一大截）；整段合法就完了。不合法、或者结尾是半个
    /// 字的，从标准库认定合法的那一截后面（正好在字的边界上）接着一个字节一个字节地核：报错的位置、留到下一块的半个字同原来一样。
    fn feed(&mut self, seg: &[u8]) -> Result<(), usize> {
        let mut from = 0;
        if self.need == 0 {
            match std::str::from_utf8(seg) {
                Ok(_) => return Ok(()),
                Err(e) => from = e.valid_up_to(),
            }
        }
        self.feed_bytes(&seg[from..]).map_err(|i| from + i)
    }

    /// 一个字节一个字节地核（[`Utf8::feed`] 的后一半）。
    fn feed_bytes(&mut self, seg: &[u8]) -> Result<(), usize> {
        for (i, &b) in seg.iter().enumerate() {
            if self.need == 0 {
                if b < 0x80 {
                    continue;
                }
                (self.need, self.lo, self.hi) = match b {
                    0xC2..=0xDF => (1, 0x80, 0xBF),
                    0xE0 => (2, 0xA0, 0xBF),
                    0xE1..=0xEC | 0xEE..=0xEF => (2, 0x80, 0xBF),
                    0xED => (2, 0x80, 0x9F),
                    0xF0 => (3, 0x90, 0xBF),
                    0xF1..=0xF3 => (3, 0x80, 0xBF),
                    0xF4 => (3, 0x80, 0x8F),
                    _ => return Err(i),
                };
            } else {
                if b < self.lo || b > self.hi {
                    return Err(i);
                }
                self.need -= 1;
                (self.lo, self.hi) = (0x80, 0xBF);
            }
        }
        Ok(())
    }
}

impl<'a> Reader<'a> {
    pub(super) fn literal(&mut self, word: &[u8]) -> Result<(), Error> {
        let mut i = 0;
        while i < word.len() {
            if !self.more()? {
                return Err(Error::Eof);
            }
            let buf = &self.win[self.lo..];
            let n = buf.len().min(word.len() - i);
            if let Some(k) = (0..n).find(|&k| buf[k] != word[i + k]) {
                return Err(syntax(
                    self.pos + k as u64,
                    "认不得的字（不是 true、false、null）",
                ));
            }
            self.eat(n);
            i += n;
        }
        self.after_value();
        Ok(())
    }

    /// 读一个数字，照 RFC 8259 的文法核对。`keep` 的把字面放进 `text`。
    pub(super) fn number(&mut self, keep: bool) -> Result<(), Error> {
        // 0 开头；1 负号后；2 打头的 0 后；3 整数位；4 小数点后；5 小数位；6 e 后；7 指数的正负号后；8 指数位。
        let mut st = 0u8;
        loop {
            let eof = !self.more()?;
            let buf = &self.win[self.lo..];
            let mut end = eof;
            let mut bad = None;
            let mut i = 0;
            while i < buf.len() {
                st = match (st, buf[i]) {
                    (0, b'-') => 1,
                    (0 | 1, b'0') => 2,
                    (0 | 1, b'1'..=b'9') | (3, b'0'..=b'9') => 3,
                    (2 | 3, b'.') => 4,
                    (4 | 5, b'0'..=b'9') => 5,
                    (2 | 3 | 5, b'e' | b'E') => 6,
                    (6, b'+' | b'-') => 7,
                    (6..=8, b'0'..=b'9') => 8,
                    (2, b'0'..=b'9') => {
                        bad = Some("数字不能以 0 打头");
                        break;
                    }
                    _ => {
                        end = true;
                        break;
                    }
                };
                i += 1;
            }
            if keep {
                // 都是 ASCII。
                self.text.extend(buf[..i].iter().map(|&b| b as char));
            }
            self.eat(i);
            if let Some(what) = bad {
                return Err(syntax(self.pos, what));
            }
            if end {
                return match st {
                    2 | 3 | 5 | 8 => Ok(()),
                    _ if eof => Err(Error::Eof),
                    _ => Err(syntax(self.pos, "数字不完整")),
                };
            }
        }
    }

    /// 下一个是数字的话读进 `text`，交回它开头的位置；不是的不动，算 `Type` 错。
    pub(super) fn number_text(&mut self, wanted: &'static str) -> Result<u64, Error> {
        if self.head()? != Some(Token::Number) {
            return Err(Error::Type {
                at: self.pos,
                wanted,
            });
        }
        let at = self.pos;
        self.next()?;
        Ok(at)
    }

    /// 把下一个字符串解码进 `text`（先清空）。
    pub(super) fn read_text(&mut self) -> Result<(), Error> {
        let mut t = mem::take(&mut self.text);
        t.clear();
        let r = self.decode_into(&mut t);
        self.text = t;
        r
    }

    /// 把下一个字符串解码，追加到 `out` 后面。出错时 `out` 回到原样。
    ///
    /// 只核这一次解出来的那一截是不是 UTF-8，不重核 `out` 里原有的字：流式的回答一段段接在同一个 `String` 后面（`reply.text`、
    /// 思考、调用的参数），每一段都核整段的话，一段回答下来核的字节是平方量级。`out` 本来是合法的 `String`，接上的一截自己合法，
    /// 接起来就合法（UTF-8 自同步：一截的开头不会是接续字节，否则这一截自己就不合法）。
    pub(super) fn decode_into(&mut self, out: &mut String) -> Result<(), Error> {
        if !out.is_empty() {
            // 先解进一块新的（只核它），解成了再接上；出错的不接，`out` 原样。
            let mut piece = String::new();
            let r = self.decode_into(&mut piece);
            if r.is_ok() {
                out.push_str(&piece);
            }
            return r;
        }
        let mut v = mem::take(out).into_bytes();
        let r = self.scan_string(Some(&mut v));
        #[cfg(test)]
        checked::add(v.len());
        // 原始的字节原样搬进来，解出来的转义都是完整的字，所以整段合法就是输入合法。
        match String::from_utf8(v) {
            Ok(mut s) => {
                if r.is_err() {
                    s.clear();
                }
                *out = s;
                r
            }
            Err(e) => {
                let mut v = e.into_bytes();
                v.clear();
                *out = String::from_utf8(v).unwrap_or_default();
                r.and(Err(syntax(self.pos, "字符串不是合法的 UTF-8")))
            }
        }
    }

    /// 读一个字符串（从开头的引号起，到收尾的引号止）。`dst` 是 `None` 的只核对、不存。
    pub(super) fn scan_string(&mut self, mut dst: Option<&mut Vec<u8>>) -> Result<(), Error> {
        // 开头的引号 `head` 已经看过，在缓冲里。
        self.eat(1);
        let mut utf8 = Utf8::default();
        // 等着配对的高位代理（0 是没有）。
        let mut high = 0u32;
        loop {
            if !self.more()? {
                return Err(Error::Eof);
            }
            let buf = &self.win[self.lo..];
            let stop = stop_at(buf);
            let seg = &buf[..stop.unwrap_or(buf.len())];
            let stop = stop.map(|n| buf[n]);
            match dst.as_deref_mut() {
                Some(v) => {
                    if !seg.is_empty() {
                        flush_high(v, &mut high);
                        v.extend_from_slice(seg);
                    }
                }
                None => {
                    if let Err(k) = utf8.feed(seg) {
                        return Err(syntax(self.pos + k as u64, "字符串不是合法的 UTF-8"));
                    }
                }
            }
            let n = seg.len();
            self.eat(n);
            let Some(stop) = stop else { continue };
            if utf8.need != 0 {
                return Err(syntax(self.pos, "字符串不是合法的 UTF-8"));
            }
            match stop {
                b'"' => {
                    self.eat(1);
                    if let Some(v) = dst {
                        flush_high(v, &mut high);
                    }
                    return Ok(());
                }
                b'\\' => {
                    self.eat(1);
                    self.escape(dst.as_deref_mut(), &mut high)?;
                }
                _ => return Err(syntax(self.pos, "字符串里有没转义的控制字符")),
            }
        }
    }

    /// 反斜杠后面的转义（反斜杠已经吃掉）。
    fn escape(&mut self, dst: Option<&mut Vec<u8>>, high: &mut u32) -> Result<(), Error> {
        let e = self.byte()?;
        let c = match e {
            b'"' | b'\\' | b'/' => e as u32,
            b'b' => 8,
            b'f' => 12,
            b'n' => 10,
            b'r' => 13,
            b't' => 9,
            b'u' => {
                let mut c = 0;
                for _ in 0..4 {
                    let b = self.byte()?;
                    let d = (b as char)
                        .to_digit(16)
                        .ok_or(syntax(self.pos - 1, "\\u 后面要四位十六进制数"))?;
                    c = c * 16 + d;
                }
                c
            }
            _ => return Err(syntax(self.pos - 1, "认不得的转义")),
        };
        let Some(v) = dst else { return Ok(()) };
        let c = if (0xDC00..0xE000).contains(&c) && *high != 0 {
            let c = 0x10000 + ((*high - 0xD800) << 10) + (c - 0xDC00);
            *high = 0;
            c
        } else {
            flush_high(v, high);
            if (0xD800..0xDC00).contains(&c) {
                *high = c;
                return Ok(());
            }
            c
        };
        // 落单的低位代理 `from_u32` 不认，换成 U+FFFD。
        let ch = char::from_u32(c).unwrap_or('\u{FFFD}');
        v.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
        Ok(())
    }

    /// 吃掉一个字节交回来。只在转义里用（少，一个一个取不碍事）。
    fn byte(&mut self) -> Result<u8, Error> {
        if !self.more()? {
            return Err(Error::Eof);
        }
        let b = self.win[self.lo];
        self.eat(1);
        Ok(b)
    }
}

/// 字符串里下一个要停下来的字节（引号、反斜杠、没转义的控制字符）在哪。
///
/// 一次看 8 个字节（拼成一个 `u64`，照「哪个字节是 0」「哪个字节小于 n」的位运算），8 个里一个都没有的整个跳过；有的那 8 个
/// 再逐字节找。结果同逐字节的 `position` 一样。
///
/// 原来一次看 32 个字节、用不提前退出的 `fold`，指望编成 SIMD；可程序照 `opt-level = "s"` 编，编出来是逐字节的比较，还总要
/// 把 32 个字节看完：键、短的字大多不到 32 个字节，收尾引号后面的字节也白看了一遍（2026-11-28 帮手六十六量到建模型目录的
/// 索引时这里占两成）。位运算的写法不靠编译器，一个字节摊一两条指令。
pub(crate) fn stop_at(buf: &[u8]) -> Option<usize> {
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = 0x8080_8080_8080_8080;
    let stop = |b: u8| b == b'"' || b == b'\\' || b < 0x20;
    let mut at = 0;
    for chunk in buf.as_chunks::<8>().0 {
        let w = u64::from_le_bytes(*chunk);
        let quote = w ^ (ONES * u64::from(b'"'));
        let slash = w ^ (ONES * u64::from(b'\\'));
        // 某个字节是 0（`x - 1` 借了位、自己的最高位又不是 1）；某个字节小于 0x20 同理。只用来认「8 个里有没有」，是准的。
        let hit = (quote.wrapping_sub(ONES) & !quote)
            | (slash.wrapping_sub(ONES) & !slash)
            | (w.wrapping_sub(ONES * 0x20) & !w);
        if hit & HIGH != 0 {
            break;
        }
        at += 8;
    }
    buf[at..].iter().position(|&b| stop(b)).map(|k| at + k)
}

/// 还没配上对的高位代理落了单：换成 U+FFFD。
fn flush_high(v: &mut Vec<u8>, high: &mut u32) {
    if *high != 0 {
        v.extend_from_slice("\u{FFFD}".as_bytes());
        *high = 0;
    }
}

#[cfg(test)]
mod edge;

/// 只在测试里编：[`Reader::decode_into`] 一共核了多少字节的 UTF-8（每条线程各记各的，测试并行跑不互相干扰）。
#[cfg(test)]
pub(crate) mod checked {
    use std::cell::Cell;

    thread_local! {
        static BYTES: Cell<u64> = const { Cell::new(0) };
    }

    pub(crate) fn add(n: usize) {
        BYTES.with(|b| b.set(b.get() + n as u64));
    }

    /// 交回记着的数并清零。
    pub(crate) fn take() -> u64 {
        BYTES.with(|b| b.replace(0))
    }
}
