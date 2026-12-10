//! 字符串：转义、代理对、控制字符、UTF-8、跳过长字符串不长缓冲、缓冲边界。

use super::{OneByte, describe, dump, is_syntax};
use crate::{Error, Reader};

/// 读一个顶层的字符串：整块读、每次 1 字节读，结果一样。
fn decode(doc: &[u8]) -> Result<String, Error> {
    match dump(doc)? {
        s if s.starts_with('s') => {
            let mut one = OneByte::new(doc, false);
            let v = Reader::new(&mut one).string()?;
            assert_eq!(format!("s{v:?}"), s);
            Ok(v)
        }
        other => panic!("不是字符串：{other}"),
    }
}

/// 跳过一个顶层的值（不解码），整块读、每次 1 字节读。
fn skip(doc: &[u8]) -> Result<(), Error> {
    let mut s = doc;
    let mut r = Reader::new(&mut s);
    let a = r.skip().and_then(|_| r.finish());
    let mut one = OneByte::new(doc, true);
    let mut r = Reader::new(&mut one);
    let b = r.skip().and_then(|_| r.finish());
    let d = |x: &Result<(), Error>| describe(&x.as_ref().map(|_| String::new()).map_err(clone_err));
    assert_eq!(d(&a), d(&b), "跳过 {doc:?}：整块读和每次 1 字节读不一样");
    a
}

fn clone_err(e: &Error) -> Error {
    match e {
        Error::Io(e) => Error::Io(std::io::Error::new(e.kind(), e.to_string())),
        Error::Syntax { at, what } => Error::Syntax { at: *at, what },
        Error::Type { at, wanted } => Error::Type { at: *at, wanted },
        Error::Eof => Error::Eof,
    }
}

#[test]
fn simple_escapes() {
    assert_eq!(
        decode(br#""a\"b\\c\/d\b\f\n\r\t""#).unwrap(),
        "a\"b\\c/d\u{8}\u{c}\n\r\t"
    );
    assert_eq!(decode(br#""""#).unwrap(), "");
    assert_eq!(
        decode("\"中文 é 😀 \u{7f}\"".as_bytes()).unwrap(),
        "中文 é 😀 \u{7f}"
    );
}

#[test]
fn unicode_escapes_and_surrogates() {
    for (doc, want) in [
        (r#""\u0041\u00e9\u4F60\u0000""#, "Aé你\0"),
        (r#""\uD83D\uDE00""#, "😀"),
        (r#""\ud83d\ude00x""#, "😀x"),
        (r#""x\uDBFF\uDFFF""#, "x\u{10FFFF}"),
        // 落单的代理换成 U+FFFD。
        (r#""\uD800""#, "\u{FFFD}"),
        (r#""\uDC00""#, "\u{FFFD}"),
        (r#""\uDC00\uD800""#, "\u{FFFD}\u{FFFD}"),
        (r#""\uD800\u0041""#, "\u{FFFD}A"),
        (r#""\uD800\uD800\uDC00""#, "\u{FFFD}\u{10000}"),
        (r#""\uD800x""#, "\u{FFFD}x"),
        (r#""\uD800\n""#, "\u{FFFD}\n"),
        (r#""\uD800\"""#, "\u{FFFD}\""),
        (r#""a\uDE00b""#, "a\u{FFFD}b"),
        (r#""\uD83D中""#, "\u{FFFD}中"),
    ] {
        assert_eq!(decode(doc.as_bytes()).unwrap(), want, "{doc}");
        skip(doc.as_bytes()).unwrap();
    }
}

#[test]
fn bad_escapes() {
    for doc in [
        r#""\x""#,
        r#""\u12""#,
        r#""\u12G4""#,
        r#""\U0041""#,
        r#""\'""#,
        r#""\ ""#,
        r#""\u+123""#,
    ] {
        let r = dump(doc.as_bytes());
        assert!(is_syntax(&r), "{doc} 该算 Syntax 错：{}", describe(&r));
        assert!(
            matches!(skip(doc.as_bytes()), Err(Error::Syntax { .. })),
            "跳过 {doc} 该算错"
        );
    }
    assert_eq!(describe(&dump(br#""ab\x""#)), "syntax 4 认不得的转义");
    for doc in [&br#""\u00"#[..], br#""\"#, br#""abc"#, br#"""#] {
        assert!(matches!(dump(doc), Err(Error::Eof)), "{doc:?} 该算 Eof");
        assert!(matches!(skip(doc), Err(Error::Eof)), "{doc:?} 该算 Eof");
    }
}

#[test]
fn raw_control_characters_are_errors() {
    for b in 0u8..0x20 {
        let doc = [b'"', b'a', b, b'"'];
        assert_eq!(
            describe(&dump(&doc)),
            "syntax 2 字符串里有没转义的控制字符",
            "{b:#x}"
        );
        assert!(
            matches!(skip(&doc), Err(Error::Syntax { at: 2, .. })),
            "{b:#x}"
        );
    }
    // 键里也一样。
    assert!(is_syntax(&dump(b"{\"a\tb\":1}")));
}

#[test]
fn invalid_utf8_is_an_error() {
    let bad: [&[u8]; 10] = [
        &[0xFF],
        &[0xC0, 0x80],
        &[0xC1, 0xBF],
        &[0xE0, 0x80, 0x80],
        &[0xED, 0xA0, 0x80],
        &[0xE4, 0xB8],
        &[0xF5, 0x80, 0x80, 0x80],
        &[0xF4, 0x90, 0x80, 0x80],
        &[0x80],
        &[0xF0, 0x9F, 0x98],
    ];
    for b in bad {
        for (pre, post) in [
            (&b"\"x"[..], &b"\""[..]),
            (b"\"", b"\\n\""),
            (b"{\"", b"\":1}"),
        ] {
            let doc = [pre, b, post].concat();
            let r = dump(&doc);
            assert!(is_syntax(&r), "{doc:?} 该算 Syntax 错：{}", describe(&r));
            assert!(
                matches!(skip(&doc), Err(Error::Syntax { .. })),
                "跳过 {doc:?} 该算错"
            );
        }
    }
    // 跳过时报的位置是不对的那个字节。
    assert!(matches!(
        skip(b"\"ab\xFFc\""),
        Err(Error::Syntax { at: 3, .. })
    ));
    // 字符串外面的非 ASCII 也算错。
    assert!(is_syntax(&dump(b"[\xC3\xA9]")));
    // 合法的四字节、三字节的字，跳过时被切开也认得。
    skip("[\"😀中é\",{\"键😀\":\"\u{10FFFF}\u{FFFD}\"}]".as_bytes()).unwrap();
}

/// string_into 追加到后面；出错时 out 回到原样。
#[test]
fn string_into_appends_and_restores() {
    let mut s = &br#"["b",1,"c\x","d"#[..];
    let mut r = Reader::new(&mut s);
    r.next().unwrap();
    let mut out = String::from("前");
    r.string_into(&mut out).unwrap();
    assert_eq!(out, "前b");
    assert!(matches!(r.string_into(&mut out), Err(Error::Type { .. })));
    r.skip().unwrap();
    assert!(matches!(r.string_into(&mut out), Err(Error::Syntax { .. })));
    assert_eq!(out, "前b");
    let mut s = &b"\"x\xFFy\""[..];
    assert!(matches!(
        Reader::new(&mut s).string_into(&mut out),
        Err(Error::Syntax { .. })
    ));
    assert_eq!(out, "前b");
}

/// 跳过 1 MB 的字符串（连同里面的转义、多字节的字）：解码缓冲不长；string_into 直接解进调用的一方的 String。
#[test]
fn skipping_a_long_string_does_not_grow_the_buffer() {
    // `big` 是写在 JSON 里的样子，`plain` 是解出来的。
    let (mut big, mut plain) = (String::new(), String::new());
    while big.len() < 1 << 20 {
        big.push_str("abcdefgh中文😀\\n\\u4f60\\\"");
        plain.push_str("abcdefgh中文😀\n你\"");
    }
    let doc = format!(r#"{{"big":"{big}","arr":["{big}",{{"k":"{big}"}}],"n":7,"s":"短"}}"#);
    let mut s = doc.as_bytes();
    let mut r = Reader::new(&mut s);
    let mut n = 0;
    let mut short = String::new();
    r.object(&mut |k, r| match k {
        "n" => {
            n = r.u64()?;
            Ok(())
        }
        "s" => r.string_into(&mut short),
        _ => r.skip(),
    })
    .unwrap();
    r.finish().unwrap();
    assert_eq!((n, short.as_str()), (7, "短"));
    let cap = r.text_capacity();
    assert!(
        cap < 1024,
        "跳过 1 MB 的字符串以后解码缓冲长到了 {cap} 字节"
    );

    // 每次 1 字节读也一样。
    let mut one = OneByte::new(doc.as_bytes(), false);
    let mut r = Reader::new(&mut one);
    r.skip().unwrap();
    assert!(r.text_capacity() < 1024);

    // string_into 解进调用的一方的 String，不经过解码缓冲。
    let mut s = doc.as_bytes();
    let mut r = Reader::new(&mut s);
    let mut out = String::new();
    r.object(&mut |k, r| {
        if k == "big" {
            r.string_into(&mut out)
        } else {
            r.skip()
        }
    })
    .unwrap();
    assert_eq!(out, plain);
    assert!(r.text_capacity() < 1024);

    // 用 next 读的大字符串进了解码缓冲；下一个记号开始时放掉，不一直攥着。
    let mut s = doc.as_bytes();
    let mut r = Reader::new(&mut s);
    r.next().unwrap();
    r.next().unwrap();
    r.next().unwrap();
    assert_eq!(r.text(), plain);
    r.next().unwrap();
    assert!(r.text_capacity() < 1024);
}

/// 同一份带多字节字、转义、长数字的 JSON，每次 1 字节读和整块读一样（`dump` 里核对）。
#[test]
fn chunk_boundaries() {
    let doc = "{\"中文键😀\" : [\"é\\u00e9\\ud83d\\ude00\\n\\\"\", -12345.678e+90, 0, 123456789012345678,\n\
               true,false,null, {\"\\u4f60\":\"\\uD800x\"}, \"𝄞\", 1E-7, \"\"], \"z\":[[],{}]}";
    let got = dump(doc.as_bytes()).unwrap();
    assert_eq!(
        got,
        "{ k\"中文键😀\" [ s\"ééD83D\\n\\\"\" n-12345.678e+90 n0 n123456789012345678 true false null { k\"你\" s\"\u{FFFD}x\" } \
         s\"𝄞\" n1E-7 s\"\" ] k\"z\" [ [ ] { } ] }"
            .replace("D83D", "😀")
    );
}
