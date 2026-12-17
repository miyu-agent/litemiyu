//! 写法：转义、逗号冒号、数的写法、写出去再读回来。

use super::OneByte;
use crate::{Reader, Writer, escape, quote, quote_bytes};

fn written(f: &mut dyn FnMut(&mut Writer<'_>) -> std::io::Result<()>) -> String {
    let mut out = Vec::new();
    f(&mut Writer::new(&mut out)).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn escape_rules() {
    let mut out = Vec::new();
    escape(
        &mut out,
        "a\"b\\c\n\r\t\u{0}\u{1}\u{8}\u{c}\u{1b}\u{1f} \u{7f}é😀/\u{2028}",
    )
    .unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "a\\\"b\\\\c\\n\\r\\t\\u0000\\u0001\\u0008\\u000c\\u001b\\u001f \u{7f}é😀/\u{2028}"
    );
    let mut out = Vec::new();
    escape(&mut out, "").unwrap();
    assert!(out.is_empty());
}

/// 照 `serde_json` 写的那一份（CL-2 起三处共用）：`\b`、`\f` 写短的，带两边的引号；写进字和写进字节的一样。
#[test]
fn quote_like_serde_json() {
    let text = "a\"b\\c\n\r\t\u{0}\u{1}\u{8}\u{c}\u{1b}\u{1f} \u{7f}é😀/\u{2028}中文结尾🙂";
    let want =
        "\"a\\\"b\\\\c\\n\\r\\t\\u0000\\u0001\\b\\f\\u001b\\u001f \u{7f}é😀/\u{2028}中文结尾🙂\"";
    let mut out = String::from("前面");
    quote(&mut out, text);
    assert_eq!(out, format!("前面{want}"));
    let mut bytes = Vec::new();
    quote_bytes(&mut bytes, text);
    assert_eq!(String::from_utf8(bytes).unwrap(), want);
    let mut out = String::new();
    quote(&mut out, "");
    assert_eq!(out, "\"\"");
}

#[test]
fn commas_and_colons() {
    let s = written(&mut |w| {
        w.begin_object()?;
        w.key("s")?;
        w.string("v\"")?;
        w.key("n")?;
        w.u64(u64::MAX)?;
        w.key("a\nb")?;
        w.begin_array()?;
        w.i64(i64::MIN)?;
        w.f64(1.5)?;
        w.bool(true)?;
        w.bool(false)?;
        w.null()?;
        w.raw(r#"{"x":[1]}"#)?;
        w.begin_array()?;
        w.end_array()?;
        w.end_array()?;
        w.key("o")?;
        w.begin_object()?;
        w.end_object()?;
        w.key("e")?;
        w.begin_array()?;
        w.begin_object()?;
        w.key("k")?;
        w.null()?;
        w.end_object()?;
        w.end_array()?;
        w.end_object()
    });
    assert_eq!(
        s,
        r#"{"s":"v\"","n":18446744073709551615,"a\nb":[-9223372036854775808,1.5,true,false,null,{"x":[1]},[]],"o":{},"e":[{"k":null}]}"#
    );
    assert_eq!(written(&mut |w| w.string("x")), "\"x\"");
    assert_eq!(written(&mut |w| w.u64(0)), "0");
}

#[test]
fn floats_are_written_readably() {
    assert_eq!(written(&mut |w| w.f64(3.0)), "3.0");
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(written(&mut |w| w.f64(bad)), "null");
    }
    let values = [
        3.0,
        -0.0,
        0.0,
        0.1,
        1e300,
        1e-7,
        -2.5e-10,
        123456.789,
        f64::MAX,
        f64::MIN,
        f64::MIN_POSITIVE,
        5e-324,
        9007199254740993.0,
        1e16,
        1e15,
        0.30000000000000004,
    ];
    let s = written(&mut |w| {
        w.begin_array()?;
        for v in values {
            w.f64(v)?;
        }
        w.end_array()
    });
    let mut src = s.as_bytes();
    let mut r = Reader::new(&mut src);
    let mut back = Vec::new();
    r.array(&mut |r| {
        back.push(r.f64()?);
        Ok(())
    })
    .unwrap();
    r.finish().unwrap();
    // 一位不差（连 -0 的符号）。
    assert_eq!(
        back.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        values.map(f64::to_bits),
        "{s}"
    );
}

/// 各种难写的字符串、键、整数写出去再读回来，一样；每次 1 字节读也一样。
#[test]
fn round_trip() {
    let mut strings: Vec<String> = (0u8..0x20)
        .map(|b| format!("{}x{}", b as char, b as char))
        .collect();
    strings.extend(
        [
            "",
            "\"",
            "\\",
            "\\\"",
            "/",
            "中文",
            "😀",
            "\u{10FFFF}",
            "\u{FFFD}",
            "\u{2028}\u{2029}",
            "\u{7f}",
            "a\r\nb",
            "\\u0041",
        ]
        .map(str::to_owned),
    );
    strings.push("长".repeat(10_000));
    let ints = [0i64, 1, -1, i64::MIN, i64::MAX];
    let s = written(&mut |w| {
        w.begin_object()?;
        w.key("strings")?;
        w.begin_array()?;
        for t in &strings {
            w.string(t)?;
        }
        w.end_array()?;
        w.key("map")?;
        w.begin_object()?;
        for t in &strings {
            w.key(t)?;
            w.string(t)?;
        }
        w.end_object()?;
        w.key("ints")?;
        w.begin_array()?;
        for v in ints {
            w.i64(v)?;
        }
        w.u64(u64::MAX)?;
        w.end_array()?;
        w.key("flags")?;
        w.begin_array()?;
        w.bool(true)?;
        w.bool(false)?;
        w.null()?;
        w.end_array()?;
        w.end_object()
    });
    // 写出去的没有原始的控制字符。
    assert!(!s.bytes().any(|b| b < 0x20), "{s}");
    for interrupt in [None, Some(false), Some(true)] {
        let mut slice = s.as_bytes();
        let mut one;
        let src: &mut dyn std::io::BufRead = match interrupt {
            None => &mut slice,
            Some(i) => {
                one = OneByte::new(s.as_bytes(), i);
                &mut one
            }
        };
        let mut r = Reader::new(src);
        let (mut got, mut pairs, mut nums, mut flags) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        r.object(&mut |k, r| match k {
            "strings" => r.array(&mut |r| {
                got.push(r.string()?);
                Ok(())
            }),
            "map" => r.object(&mut |k, r| {
                pairs.push((k.to_owned(), r.string()?));
                Ok(())
            }),
            "ints" => r.array(&mut |r| {
                nums.push(if nums.len() < ints.len() {
                    r.i64()? as i128
                } else {
                    r.u64()? as i128
                });
                Ok(())
            }),
            "flags" => r.array(&mut |r| {
                flags.push(if r.null()? { None } else { Some(r.bool()?) });
                Ok(())
            }),
            _ => panic!("多出来的键 {k}"),
        })
        .unwrap();
        r.finish().unwrap();
        assert_eq!(got, strings);
        assert_eq!(
            pairs,
            strings
                .iter()
                .map(|t| (t.clone(), t.clone()))
                .collect::<Vec<_>>()
        );
        let mut want: Vec<i128> = ints.iter().map(|&v| v as i128).collect();
        want.push(u64::MAX as i128);
        assert_eq!(nums, want);
        assert_eq!(flags, [Some(true), Some(false), None]);
    }
}

/// 写错顺序：调试版拦住。
#[cfg(debug_assertions)]
mod misuse {
    use super::written;

    #[test]
    #[should_panic(expected = "对象里的值前面要有键")]
    fn value_without_key() {
        written(&mut |w| {
            w.begin_object()?;
            w.u64(1)
        });
    }

    #[test]
    #[should_panic(expected = "收尾和开头对不上")]
    fn mismatched_end() {
        written(&mut |w| {
            w.begin_array()?;
            w.end_object()
        });
    }

    #[test]
    #[should_panic(expected = "收尾和开头对不上")]
    fn end_after_key() {
        written(&mut |w| {
            w.begin_object()?;
            w.key("a")?;
            w.end_object()
        });
    }

    #[test]
    #[should_panic(expected = "顶层只许一个值")]
    fn two_top_level_values() {
        written(&mut |w| {
            w.null()?;
            w.null()
        });
    }

    #[test]
    #[should_panic(expected = "键只能写在对象里")]
    fn key_in_array() {
        written(&mut |w| {
            w.begin_array()?;
            w.key("a")
        });
    }
}

/// 改以前逐字节找的转义（2026-11-28 帮手六十六改成一次看 8 个字节以前），只当对照。
fn old_escape(out: &mut Vec<u8>, text: &str) {
    let bytes = text.as_bytes();
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let short: &[u8] = match b {
            b'"' => b"\\\"",
            b'\\' => b"\\\\",
            b'\n' => b"\\n",
            b'\r' => b"\\r",
            b'\t' => b"\\t",
            0..=0x1F => b"",
            _ => continue,
        };
        out.extend_from_slice(&bytes[start..i]);
        if short.is_empty() {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            out.extend_from_slice(&[
                b'\\',
                b'u',
                b'0',
                b'0',
                HEX[(b >> 4) as usize],
                HEX[(b & 15) as usize],
            ]);
        } else {
            out.extend_from_slice(short);
        }
        start = i + 1;
    }
    out.extend_from_slice(&bytes[start..]);
}

/// 一批随机的字（多字节的字、表情、组合字符在开头、中间、结尾，夹着要转义的字节，长短不一）新旧转义写出来一样。
#[test]
fn escaping_is_the_same_as_byte_by_byte() {
    const PIECES: &[&str] = &[
        "a",
        "abcdefghijk",
        "中文",
        "😀",
        "e\u{301}",
        "\u{7f}",
        "\u{80}",
        "\u{2028}",
        "\"",
        "\\",
        "\n",
        "\r",
        "\t",
        "\u{0}",
        "\u{1}",
        "\u{1f}",
        " ",
        "/",
        "\u{10FFFF}",
        "{}[]",
    ];
    let mut rng = 0x1234_5678_u64;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    for round in 0..20_000 {
        let n = (next() % if round % 50 == 0 { 300 } else { 20 }) as usize;
        let mut text = String::new();
        for _ in 0..n {
            text.push_str(PIECES[(next() % PIECES.len() as u64) as usize]);
        }
        let mut want = Vec::new();
        old_escape(&mut want, &text);
        let mut got = Vec::new();
        escape(&mut got, &text).unwrap();
        assert_eq!(got, want, "{text:?}");
    }
}
