//! 一段段接在同一个 `String` 后面（流式的回答、思考、调用的参数）：每接一段只核新解出来的那一截 UTF-8，总共核的字节和接上的
//! 字节成正比，不跟着已经接上的长度涨（[`crate::reader::checked`] 只在测试里编，记 `decode_into` 核了多少字节）。

use super::OneByte;
use crate::reader::checked;
use crate::{Error, Reader};

/// 一段增量写成 JSON 字符串的原文。
fn literal(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    crate::Writer::new(&mut out).string(text).unwrap();
    out
}

/// 照 `openai.rs` 的 `delta`：每一段一个新的 `Reader`，`string_into` 接在 `reply.text` 后面。
fn append(doc: &[u8], out: &mut String) -> Result<(), Error> {
    let mut src = doc;
    Reader::new(&mut src).string_into(out)
}

/// 接 4000 段（约 20 kB）：核的字节不超过接上的字节的两倍。改之前每一段都核整段，核了约 4100 万字节（2026-11-26 在改之前的代码上量的）。
#[test]
fn appending_checks_only_the_new_piece() {
    let pieces: Vec<String> = (0..4000)
        .map(|i| match i % 4 {
            0 => format!("词{i} "),
            1 => "😀\n".to_owned(),
            2 => "a\"b\\c".to_owned(),
            _ => format!("é{}", i % 10),
        })
        .collect();
    let mut text = String::new();
    checked::take();
    let mut want = String::new();
    for p in &pieces {
        append(&literal(p), &mut text).unwrap();
        want.push_str(p);
    }
    let n = checked::take();
    assert_eq!(text, want);
    assert!(
        n <= 2 * want.len() as u64,
        "接了 {} 字节，核了 {n} 字节的 UTF-8",
        want.len()
    );
    assert!(n >= want.len() as u64, "核得比接上的还少：{n}");
}

/// 接在后面的一截带转义、代理对、落单的代理，同一次解整段一样；每次 1 字节读也一样。
#[test]
fn appending_matches_decoding_at_once() {
    let raws: [&[u8]; 7] = [
        "\"前\"".as_bytes(),
        br#""""#,
        br#""\u00e9\ud83d\ude00""#,
        br#""\ud800x""#,
        br#""\"\\\/\b\f\n\r\t""#,
        "\"中文😀\"".as_bytes(),
        br#""\udc00""#,
    ];
    let mut whole = String::new();
    let mut by_one = String::new();
    let mut want = String::new();
    for raw in raws {
        append(raw, &mut whole).unwrap();
        let mut one = OneByte::new(raw, false);
        Reader::new(&mut one).string_into(&mut by_one).unwrap();
        let mut src = raw;
        want.push_str(&Reader::new(&mut src).string().unwrap());
    }
    assert_eq!(whole, want);
    assert_eq!(by_one, want);
    assert_eq!(want, "前é😀\u{FFFD}x\"\\/\u{8}\u{c}\n\r\t中文😀\u{FFFD}");
}

/// 接在后面的一截不合法（不是 UTF-8、没收尾、认不得的转义）：报错，已有的字原样，后面接着能接。
#[test]
fn appending_a_bad_piece_keeps_what_was_there() {
    let mut text = String::from("已有😀");
    for bad in [
        &b"\"x\xFFy\""[..],
        b"\"\xE4\xB8\"",
        b"\"\xED\xA0\x80\"",
        b"\"abc",
        b"\"ab\\",
        b"\"a\\qb\"",
        b"\"a\\u12\"",
        b"\"a\x01b\"",
    ] {
        assert!(
            matches!(
                append(bad, &mut text),
                Err(Error::Syntax { .. } | Error::Eof)
            ),
            "{bad:?}"
        );
        assert_eq!(text, "已有😀", "{bad:?}");
    }
    append("\"接着\"".as_bytes(), &mut text).unwrap();
    assert_eq!(text, "已有😀接着");
}
