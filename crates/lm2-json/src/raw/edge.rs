//! [`string_end`]、[`value_end`] 成块地找（`memchr`）以后的边界：空串、结尾正好是反斜杠、转义的引号、`\u` 转义、多字节的字
//! 落在块的边界上、超长的、没收尾的；再拿原来逐字节的写法（留在这里当对照）对一批随机字节，结果（连报错的位置）都一样。

use super::*;

/// 原来逐字节找字符串结尾的写法（2026-11-26 以前），只当对照。
fn old_string_end(s: &[u8], i: usize) -> Result<usize, Error> {
    let mut j = i + 1;
    while j < s.len() {
        match s[j] {
            b'\\' => j += 2,
            b'"' => return Ok(j + 1),
            _ => j += 1,
        }
    }
    Err(bad(i, "字符串没有收尾"))
}

/// 原来的 `value_end`，里面的字符串照 [`old_string_end`] 找。
fn old_value_end(s: &[u8], i: usize) -> Result<usize, Error> {
    match s.get(i) {
        Some(b'"') => old_string_end(s, i),
        Some(b'{' | b'[') => {
            let mut depth = 0usize;
            let mut j = i;
            while j < s.len() {
                match s[j] {
                    b'"' => {
                        j = old_string_end(s, j)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Ok(j + 1);
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            Err(bad(j, "对象或数组没有收尾"))
        }
        Some(_) => {
            let mut j = i;
            while j < s.len() && !matches!(s[j], b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r')
            {
                j += 1;
            }
            if j == i {
                Err(bad(i, "这里要一个值"))
            } else {
                Ok(j)
            }
        }
        None => Err(bad(i, "这里要一个值")),
    }
}

/// 结果连报错的位置、说法一起比（`Error` 只有 `Debug`）。
fn same(a: Result<usize, Error>, b: Result<usize, Error>) -> bool {
    format!("{a:?}") == format!("{b:?}")
}

fn end(s: &[u8]) -> Result<usize, Error> {
    let new = string_end(s, 0);
    let old = old_string_end(s, 0);
    assert_eq!(
        format!("{new:?}"),
        format!("{old:?}"),
        "{:?}",
        String::from_utf8_lossy(s)
    );
    new
}

fn at_of(e: &Error) -> usize {
    match e {
        Error::Syntax { at, .. } => *at as usize,
        _ => usize::MAX,
    }
}

#[test]
fn string_end_edges() {
    // 空串。
    assert_eq!(end(br#""""#).ok(), Some(2));
    assert_eq!(end(br#""" tail"#).ok(), Some(2));
    // 只有开头的引号、结尾正好是反斜杠、反斜杠吃掉了收尾的引号：都没收尾，报在开头的引号上。
    for broken in [&br#"""#[..], br#""\"#, br#""\""#, br#""abc\"#, br#""abc"#] {
        assert_eq!(end(broken).map_err(|e| at_of(&e)), Err(0), "{broken:?}");
    }
    // 转义的引号、两个反斜杠、`\u` 转义。
    assert_eq!(end(br#""\"""#).ok(), Some(4));
    assert_eq!(end(br#""a\\"b"#).ok(), Some(5));
    assert_eq!(end(br#""\\\"x" "#).ok(), Some(7));
    assert_eq!(end(br#""\u00e9\u4f60\ud83d\ude00""#).ok(), Some(26));
    // 一串反斜杠：单数个的把引号转义掉，双数个的不。
    for n in 0..70 {
        let mut s = b"\"".to_vec();
        s.extend(std::iter::repeat_n(b'\\', n));
        s.extend_from_slice(b"\"x\"");
        let want = if n % 2 == 0 { n + 2 } else { n + 4 };
        assert_eq!(end(&s).ok(), Some(want), "{n} 个反斜杠");
    }
}

/// 引号、反斜杠、多字节的字落在 16、32、64 字节（SIMD 一块）边界的前后。
#[test]
fn string_end_at_block_boundaries() {
    for len in 0..200 {
        for tail in [
            &b"\""[..],
            b"\\\"\"",
            b"\\\\\"",
            "中\"".as_bytes(),
            "😀\\\"\"".as_bytes(),
        ] {
            let mut s = b"\"".to_vec();
            // 前面垫多字节的字，让它们一个个跨过块的边界。
            let mut k = 0;
            while s.len() < len + 1 {
                if k % 3 == 0 {
                    s.extend_from_slice("中".as_bytes());
                } else {
                    s.push(b'a' + (k % 26) as u8);
                }
                k += 1;
            }
            s.extend_from_slice(tail);
            s.extend_from_slice(b",\"next\"");
            end(&s).expect("收得了尾");
            // 截掉收尾的引号以后都没收尾。
            let cut = &s[..s.len() - 8];
            let _ = end(cut);
        }
    }
}

#[test]
fn string_end_long() {
    let mut s = b"\"".to_vec();
    while s.len() < (1 << 20) + 3 {
        s.extend_from_slice("abc\\\"中文😀\\\\\\u4f60 ".as_bytes());
    }
    let body = s.len();
    s.push(b'"');
    assert_eq!(end(&s).ok(), Some(body + 1));
    // 超长、没收尾的（最后是一个反斜杠）。
    s.pop();
    s.push(b'\\');
    assert!(end(&s).is_err());
    s.pop();
    assert!(end(&s).is_err());
}

/// 拆对象：几种边界的字符串当键、当值，拆出来的同原文。
#[test]
fn fields_with_edge_strings() {
    let doc = format!(
        r#"{{"a":"","b\"k":"\\","c":"x\"y","d":"\u00e9中","e":["\\\"",{{"f":"]}}\"}}"}}],"g":"{}"}}"#,
        "长".repeat(5000)
    );
    let mut got = Vec::new();
    fields(doc.as_bytes(), &mut |k, v| {
        got.push((k.to_owned(), v.len()));
        Ok(())
    })
    .expect("拆得开");
    let keys: Vec<&str> = got.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["a", "b\"k", "c", "d", "e", "g"]);
    assert_eq!(got[0].1, 2);
    assert_eq!(got[1].1, 4);
    assert_eq!(got[5].1, 5000 * 3 + 2);
    // 值的字符串没收尾。
    assert!(fields(br#"{"a":"x\"}"#, &mut |_, _| Ok(())).is_err());
    assert!(fields(br#"{"a":["x\\\"]}"#, &mut |_, _| Ok(())).is_err());
}

/// 简单的 xorshift：测试里要一批可重现的随机字节，不为它加依赖。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// 新旧两种写法对一批随机字节（偏向引号、反斜杠、括号、多字节的字）在每一个起点上给出一样的结果，连报错的位置。
#[test]
fn same_as_byte_by_byte() {
    const ALPHABET: &[&[u8]] = &[
        b"\"",
        b"\"",
        b"\\",
        b"\\",
        b"{",
        b"}",
        b"[",
        b"]",
        b",",
        b":",
        b" ",
        b"a",
        b"1",
        "中".as_bytes(),
        "😀".as_bytes(),
        b"\\u4f60",
        b"\n",
    ];
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut checked = 0;
    for round in 0..3000 {
        let len = (rng.next() % if round % 10 == 0 { 400 } else { 60 }) as usize;
        let mut s = Vec::with_capacity(len * 2);
        while s.len() < len {
            // 有时连着一长段普通的字，让引号落在块的各个位置。
            if rng.next() % 8 == 0 {
                let run = (rng.next() % 70) as usize;
                s.extend(std::iter::repeat_n(b'x', run));
            } else {
                s.extend_from_slice(ALPHABET[(rng.next() % ALPHABET.len() as u64) as usize]);
            }
        }
        for i in 0..=s.len() {
            if s.get(i) == Some(&b'"') {
                assert!(
                    same(string_end(&s, i), old_string_end(&s, i)),
                    "{s:?} @ {i}"
                );
            }
            assert!(same(value_end(&s, i), old_value_end(&s, i)), "{s:?} @ {i}");
            checked += 1;
        }
    }
    assert!(checked > 10_000);
}
