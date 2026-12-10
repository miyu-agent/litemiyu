//! 对拍用的随机样本（[`super`]）：随机的 JSON、随机交几个字节的底下的读法。

use std::io::{self, BufRead, Read};

/// 可重现的随机数（xorshift）。
pub(super) struct Rng(pub(super) u64);

impl Rng {
    pub(super) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub(super) fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    pub(super) fn pick<'t, T>(&mut self, items: &'t [T]) -> &'t T {
        &items[self.below(items.len() as u64) as usize]
    }
}

/// 字符串里的一小段（原样写进 JSON 的字节）。
const PIECES: &[&[u8]] = &[
    b"a",
    b"key",
    b"abcdefghijklmnopqrstuvwxyz0123456789",
    b" ",
    "中文".as_bytes(),
    "é".as_bytes(),
    "😀".as_bytes(),
    "e\u{301}".as_bytes(),
    "\u{10FFFF}".as_bytes(),
    br"\n",
    br#"\""#,
    br"\\",
    br"\/",
    br"\b\f\r\t",
    br"\u0041",
    br"\u4e2d",
    br"\ud83d\ude00",
    br"\ud83d",
    br"\ude00",
    br"\ud83dx",
    br"\u00e9\u0301",
    br"\uZZZZ",
    br"\u12",
    br"\q",
    b"\x01",
    b"\x1f",
    b"\t",
    b"\xFF",
    b"\xC3",
    b"\xE4\xB8",
    b"\xED\xA0\x80",
    b"\xF4\x90\x80\x80",
    b"\x80",
];

fn string(rng: &mut Rng, out: &mut Vec<u8>) {
    out.push(b'"');
    // 大多数是好的字；少数夹坏的（PIECES 后面那几个）。
    let good = PIECES.len() - 13;
    let n = match rng.below(10) {
        0 => 0,
        1 => 40 + rng.below(400),
        _ => rng.below(8),
    };
    for _ in 0..n {
        let piece = if rng.below(30) == 0 {
            rng.pick(PIECES)
        } else {
            &PIECES[rng.below(good as u64) as usize]
        };
        out.extend_from_slice(piece);
    }
    out.push(b'"');
}

fn number(rng: &mut Rng, out: &mut Vec<u8>) {
    const ODD: &[&str] = &[
        "0",
        "-0",
        "1e5",
        "1.5E-3",
        "-12.5e+10",
        "0.0",
        "1E+2",
        "18446744073709551615",
        "18446744073709551616",
        "-9223372036854775808",
        "-9223372036854775809",
        "1e400",
        "-1e400",
        "01",
        "-",
        "1.",
        "1e",
        "1e+",
        ".5",
        "+1",
        "-a",
        "2.5",
        "007",
    ];
    if rng.below(4) == 0 {
        out.extend_from_slice(rng.pick(ODD).as_bytes());
        return;
    }
    if rng.below(2) == 0 {
        out.push(b'-');
    }
    let digits = if rng.below(20) == 0 {
        300 + rng.below(200)
    } else {
        1 + rng.below(12)
    };
    out.push(b'1' + rng.below(9) as u8);
    for _ in 1..digits {
        out.push(b'0' + rng.below(10) as u8);
    }
    if rng.below(3) == 0 {
        out.push(b'.');
        out.push(b'0' + rng.below(10) as u8);
    }
    if rng.below(4) == 0 {
        out.extend_from_slice(rng.pick(&[&b"e"[..], b"E+", b"e-"]));
        out.push(b'0' + rng.below(10) as u8);
    }
}

fn space(rng: &mut Rng, out: &mut Vec<u8>) {
    if rng.below(3) == 0 {
        for _ in 0..rng.below(3) {
            out.push(*rng.pick(b" \t\n\r"));
        }
    }
}

pub(super) fn value(rng: &mut Rng, out: &mut Vec<u8>, depth: u32) {
    space(rng, out);
    let kind = if depth > 6 {
        2 + rng.below(4)
    } else {
        rng.below(8)
    };
    match kind {
        0 | 6 => {
            out.push(b'{');
            for i in 0..rng.below(6) {
                if i > 0 {
                    out.push(b',');
                }
                space(rng, out);
                string(rng, out);
                space(rng, out);
                out.push(b':');
                value(rng, out, depth + 1);
            }
            space(rng, out);
            out.push(b'}');
        }
        1 | 7 => {
            out.push(b'[');
            for i in 0..rng.below(6) {
                if i > 0 {
                    out.push(b',');
                }
                value(rng, out, depth + 1);
            }
            space(rng, out);
            out.push(b']');
        }
        2 => string(rng, out),
        3 => number(rng, out),
        _ => out.extend_from_slice(rng.pick(&[
            &b"true"[..],
            b"false",
            b"null",
            b"tru",
            b"nul",
            b"falsy",
            b"nulL",
        ])),
    }
    space(rng, out);
}

/// 一份样本：一个值，一半再随机改坏、接上别的。
pub(super) fn sample(rng: &mut Rng) -> Vec<u8> {
    let mut out = Vec::new();
    value(rng, &mut out, 0);
    match rng.below(10) {
        0 if !out.is_empty() => out.truncate(rng.below(out.len() as u64) as usize),
        1 if !out.is_empty() => {
            let at = rng.below(out.len() as u64) as usize;
            out.insert(at, *rng.pick(b"{}[],:\"\\0-xe \x00\xff"));
        }
        2 if !out.is_empty() => {
            out.remove(rng.below(out.len() as u64) as usize);
        }
        3 => out.extend_from_slice(b"\n{\"next\":1}\n"),
        4 => out.extend_from_slice(b"1"),
        5 => out.extend_from_slice("  尾巴".as_bytes()),
        _ => {}
    }
    out
}

/// 每次随机交 1 到 `max` 个字节的一块（像网络、像比读法一截大的 `BufReader`）。`consume` 不许超过交出去的。
pub(super) struct Chunky<'d> {
    pub(super) data: &'d [u8],
    pub(super) pos: usize,
    /// 这一块到哪（`pos` 到它之间是交出去了、还没吃的）。
    pub(super) end: usize,
    pub(super) rng: Rng,
    pub(super) max: u64,
}

impl Read for Chunky<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = self.fill_buf()?.len().min(out.len());
        out[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.consume(n);
        Ok(n)
    }
}

impl BufRead for Chunky<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.pos == self.end {
            let n = 1 + self.rng.below(self.max) as usize;
            self.end = (self.pos + n).min(self.data.len());
        }
        Ok(&self.data[self.pos..self.end])
    }

    fn consume(&mut self, n: usize) {
        assert!(self.pos + n <= self.end, "consume 超过了交出去的字节");
        self.pos += n;
    }
}
