//! [`Utf8::feed`] 先交给标准库核、[`stop_at`] 一次看一块以后，同原来逐字节的写法对一批随机字节结果一样（连报错的位置、块和块
//! 之间留着的半个字）。

use super::{Utf8, stop_at};

/// 简单的 xorshift：可重现的随机字节。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// 一段随机字节：大半是 ASCII 和合法的多字节字，夹着坏的字节、切开的字、引号、反斜杠、控制字符。
fn sample(rng: &mut Rng) -> Vec<u8> {
    const PIECES: &[&[u8]] = &[
        b"a",
        b"abcdefgh",
        b"\"",
        b"\\",
        b"\x01",
        b"\x1f",
        b" ",
        "中".as_bytes(),
        "é".as_bytes(),
        "😀".as_bytes(),
        "\u{10FFFF}".as_bytes(),
        b"\xFF",
        b"\xC0\xAF",
        b"\xE0\x80\x80",
        b"\xED\xA0\x80",
        b"\xF4\x90\x80\x80",
        b"\xE4\xB8",
        b"\xF0\x9F",
        b"\x80",
        b"\xC3",
    ];
    let len = (rng.next() % 300) as usize;
    let mut v = Vec::with_capacity(len + 8);
    while v.len() < len {
        if rng.next() % 6 == 0 {
            v.extend(std::iter::repeat_n(b'x', (rng.next() % 80) as usize));
        } else {
            v.extend_from_slice(PIECES[(rng.next() % PIECES.len() as u64) as usize]);
        }
    }
    v
}

/// 切成几块一块块地喂：交回每一块的结果（报错的位置）和最后还差几个接续字节。
fn feed_all(chunks: &[&[u8]], bytes_only: bool) -> (Vec<Result<(), usize>>, u8) {
    let mut u = Utf8::default();
    let mut out = Vec::new();
    for c in chunks {
        let r = if bytes_only {
            u.feed_bytes(c)
        } else {
            u.feed(c)
        };
        out.push(r);
        if r.is_err() {
            break;
        }
    }
    (out, u.need)
}

#[test]
fn feed_same_as_byte_by_byte() {
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    for _ in 0..5000 {
        let v = sample(&mut rng);
        // 随机切成至多 4 块（多字节的字会被切开）。
        let mut cuts: Vec<usize> = (0..rng.next() % 4)
            .map(|_| (rng.next() as usize) % (v.len() + 1))
            .collect();
        cuts.sort_unstable();
        let mut chunks = Vec::new();
        let mut at = 0;
        for c in cuts {
            chunks.push(&v[at..c]);
            at = c;
        }
        chunks.push(&v[at..]);
        assert_eq!(
            feed_all(&chunks, false),
            feed_all(&chunks, true),
            "{v:?} 切成 {chunks:?}"
        );
    }
}

#[test]
fn feed_edges() {
    let mut u = Utf8::default();
    assert_eq!(u.feed(b""), Ok(()));
    assert_eq!(u.feed("abc中".as_bytes()), Ok(()));
    // 结尾是半个字：留到下一块。
    assert_eq!(u.feed(&"中".as_bytes()[..2]), Ok(()));
    assert_eq!(u.need, 1);
    assert_eq!(u.feed(&"中".as_bytes()[2..]), Ok(()));
    assert_eq!(u.need, 0);
    // 坏的字节报在它自己的位置上（不是那个字开头的位置）。
    assert_eq!(Utf8::default().feed(b"ab\xE4\xB8x"), Err(4));
    assert_eq!(Utf8::default().feed(b"ab\xFF"), Err(2));
    assert_eq!(Utf8::default().feed(b"\xED\xA0\x80"), Err(1));
    // 长的一段：坏的字节在第 1 MB 处。
    let mut long = "中文abc😀".repeat(80_000).into_bytes();
    let at = long.len();
    long.push(0x80);
    assert_eq!(Utf8::default().feed(&long), Err(at));
}

#[test]
fn stop_at_same_as_position() {
    let old = |buf: &[u8]| {
        buf.iter()
            .position(|&b| b == b'"' || b == b'\\' || b < 0x20)
    };
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..5000 {
        let v = sample(&mut rng);
        for from in [0, v.len() / 3, v.len() / 2] {
            assert_eq!(stop_at(&v[from..]), old(&v[from..]), "{v:?} 从 {from}");
        }
    }
    // 停下来的字节正好在 32 字节一块的边界前后。
    for len in 0..100 {
        for stop in [b'"', b'\\', b'\n', 0x00, 0x1f] {
            let mut v = vec![b'a'; len];
            v.push(stop);
            v.extend_from_slice(b"tail\"");
            assert_eq!(stop_at(&v), Some(len));
        }
        assert_eq!(stop_at(&vec![b'z'; len]), None);
        assert_eq!(stop_at(&vec![0x7f; len]), None);
    }
}
