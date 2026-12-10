//! 读法：记号、数字的文法、结构上的错、嵌套深度、按类型读、偷看。

use super::{describe, dump, is_syntax};
use crate::{Error, MAX_DEPTH, Reader, Token};

#[test]
fn tokens_of_a_document() {
    let doc = br#" { "a" : [ 1 , -2.5e+3 , true , false , null , "x" ] , "b" : { } , "c" : [ ] } "#;
    assert_eq!(
        dump(doc).unwrap(),
        r#"{ k"a" [ n1 n-2.5e+3 true false null s"x" ] k"b" { } k"c" [ ] }"#
    );
    for (doc, want) in [
        (&b"0"[..], "n0"),
        (b"\"\"", r#"s"""#),
        (b"true", "true"),
        (b"null\r\n\t ", "null"),
        (b"[[[]]]", "[ [ [ ] ] ]"),
        (b"{\"\":{\"\":[]}}", r#"{ k"" { k"" [ ] } }"#),
    ] {
        assert_eq!(dump(doc).unwrap(), want, "{doc:?}");
    }
}

#[test]
fn valid_numbers() {
    for lit in [
        "0",
        "-0",
        "1e5",
        "1.5E-3",
        "-12.5e+10",
        "123",
        "0.0",
        "1E+2",
        "0e0",
        "-0.5",
        "10",
        "1e-0",
        "9007199254740993",
    ] {
        assert_eq!(dump(lit.as_bytes()).unwrap(), format!("n{lit}"), "{lit}");
        assert_eq!(
            dump(format!("[{lit}]").as_bytes()).unwrap(),
            format!("[ n{lit} ]"),
            "[{lit}]"
        );
        assert_eq!(
            dump(format!("{{\"k\":{lit}}}").as_bytes()).unwrap(),
            format!("{{ k\"k\" n{lit} }}"),
            "{lit}"
        );
        // 字面交给 f64 换得出来。
        let mut s = lit.as_bytes();
        let v = Reader::new(&mut s).f64().unwrap();
        assert_eq!(v, lit.parse::<f64>().unwrap(), "{lit}");
    }
}

#[test]
fn invalid_numbers() {
    for lit in [
        "01", "00", "-01", "1.", "1.e5", ".5", "+1", "1e", "1e+", "1E-", "-", "-a", "0x1", "1.5.",
        "--1", "-.5", "1e5.0", "01.5", "1ee5",
    ] {
        // 顶层：`next` 或者 `finish` 一定有一个报错。
        let top = dump(lit.as_bytes());
        assert!(top.is_err(), "顶层的 {lit} 该算错：{}", describe(&top));
        // 数组里：两个位置都算错。
        let arr = dump(format!("[{lit}]").as_bytes());
        assert!(
            is_syntax(&arr),
            "[{lit}] 该算 Syntax 错：{}",
            describe(&arr)
        );
        let mid = dump(format!("[{lit},1]").as_bytes());
        assert!(
            is_syntax(&mid),
            "[{lit},1] 该算 Syntax 错：{}",
            describe(&mid)
        );
    }
    // 打头的 0 后面跟数字，就在数字里报，位置是那个数字。
    assert_eq!(describe(&dump(b"[01]")), "syntax 2 数字不能以 0 打头");
    // 输入在数字中间完了。
    assert!(matches!(dump(b"1e"), Err(Error::Eof)));
    assert!(matches!(dump(b"-"), Err(Error::Eof)));
}

#[test]
fn invalid_structure() {
    for doc in [
        "[1,]",
        "{\"a\":1,}",
        "[1 2]",
        "{\"a\" 1}",
        "{1:2}",
        "{'a':1}",
        "['a']",
        "// c\n1",
        "/*c*/1",
        "[1]//",
        "NaN",
        "[NaN]",
        "Infinity",
        "[-Infinity]",
        "[nul]",
        "[tru]",
        "[truex]",
        "[nulll]",
        "{\"a\":}",
        "[",
        "{\"a\":1",
        "\"abc",
        "",
        "   ",
        "]",
        "}",
        "[}",
        "{]",
        "[1]]",
        "{\"a\":1}}",
        "[,1]",
        "{,}",
        "[1,,2]",
        "{\"a\"}",
        "{\"a\":1 \"b\":2}",
        "{\"a\"::1}",
        "[True]",
        "[undefined]",
        "\u{feff}1",
        "[1;2]",
        "{\"a\":1,,\"b\":2}",
        ",",
        ":",
        "[\"a\":1]",
    ] {
        let r = dump(doc.as_bytes());
        assert!(r.is_err(), "{doc:?} 该算错：{}", describe(&r));
    }
    // 尾逗号、单引号、注释都是 Syntax，位置在出毛病的那个字节。
    assert_eq!(describe(&dump(b"[1,]")), "syntax 3 这里要一个值");
    assert_eq!(
        describe(&dump(b"{\"a\":1,}")),
        "syntax 7 这里要一个键（带双引号的字符串）"
    );
    assert_eq!(describe(&dump(b"['a']")), "syntax 1 这里要一个值");
    assert_eq!(describe(&dump(b"/*c*/1")), "syntax 0 这里要一个值");
    assert_eq!(
        describe(&dump(b"[tru]")),
        "syntax 4 认不得的字（不是 true、false、null）"
    );
    assert!(matches!(dump(b"[1"), Err(Error::Eof)));
    assert!(matches!(dump(b""), Err(Error::Eof)));
}

#[test]
fn trailing_content_after_top_level() {
    for doc in [
        "1 x",
        "{} {}",
        "\"a\"\"b\"",
        "[]]",
        "null,",
        "{}\0",
        "true false",
        "0 1",
    ] {
        let r = dump(doc.as_bytes());
        assert!(is_syntax(&r), "{doc:?} 该算 Syntax 错：{}", describe(&r));
    }
    assert_eq!(describe(&dump(b"{} {}")), "syntax 3 顶层的值后面还有东西");
    // 后面只有空白的不算错。
    assert_eq!(dump(b"{}  \n\t\r ").unwrap(), "{ }");
    // 顶层的值还没读完就 finish。
    let mut s = &b"[1]"[..];
    let mut r = Reader::new(&mut s);
    r.next().unwrap();
    assert!(matches!(
        r.finish(),
        Err(Error::Syntax {
            what: "顶层的值还没读完",
            ..
        })
    ));
}

/// 顶层的值读完以后不多吃：一行一个 JSON 的日志，读完一行，下一行原封不动。
#[test]
fn does_not_read_past_the_top_level_value() {
    let mut s = &b"{\"a\":[1,2]}\n{\"b\":2}\n"[..];
    let mut r = Reader::new(&mut s);
    r.skip().unwrap();
    assert_eq!(r.next().unwrap(), None);
    assert_eq!(r.offset(), 11);
    // 读法手上拷着一截，放掉的时候才照读到的告诉底下（2026-11-28 帮手六十六）：借着 `s` 的时候看不了 `s`，先放掉再看。
    drop(r);
    assert_eq!(s, b"\n{\"b\":2}\n");
    let mut r = Reader::new(&mut s);
    assert_eq!(r.next().unwrap(), Some(Token::BeginObject));
}

#[test]
fn nesting_depth_limit() {
    let ok = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
    assert!(dump(ok.as_bytes()).is_ok());
    let deep = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
    let at = MAX_DEPTH as u64;
    assert_eq!(
        describe(&dump(deep.as_bytes())),
        format!("syntax {at} 嵌套太深")
    );
    // 对象一样数。
    let objs = format!(
        "{}1{}",
        "{\"a\":".repeat(MAX_DEPTH + 1),
        "}".repeat(MAX_DEPTH + 1)
    );
    assert!(matches!(
        dump(objs.as_bytes()),
        Err(Error::Syntax {
            what: "嵌套太深",
            ..
        })
    ));
    // 跳过也一样拦住。
    let mut s = deep.as_bytes();
    assert!(matches!(
        Reader::new(&mut s).skip(),
        Err(Error::Syntax {
            what: "嵌套太深",
            ..
        })
    ));
    // 一百万层的恶意输入：读到第 129 层就停，不往下读。
    let evil = "[".repeat(1_000_000);
    let mut s = evil.as_bytes();
    let mut r = Reader::new(&mut s);
    assert!(matches!(
        r.skip(),
        Err(Error::Syntax {
            what: "嵌套太深",
            ..
        })
    ));
    assert_eq!(r.offset(), at);
}

fn reader_of(doc: &str, f: &mut dyn FnMut(&mut Reader<'_>)) {
    let mut s = doc.as_bytes();
    f(&mut Reader::new(&mut s));
}

fn type_err<T: std::fmt::Debug>(r: Result<T, Error>) -> bool {
    matches!(r, Err(Error::Type { .. }))
}

#[test]
fn unsigned_integers() {
    reader_of("18446744073709551615", &mut |r| {
        assert_eq!(r.u64().unwrap(), u64::MAX)
    });
    reader_of("0", &mut |r| assert_eq!(r.u64().unwrap(), 0));
    for bad in [
        "18446744073709551616",
        "99999999999999999999999",
        "-1",
        "-0",
        "1.0",
        "1e2",
        "1E2",
        "0.5",
    ] {
        reader_of(bad, &mut |r| {
            assert!(type_err(r.u64()), "u64 读 {bad} 该算 Type 错")
        });
    }
}

#[test]
fn signed_integers() {
    reader_of("-9223372036854775808", &mut |r| {
        assert_eq!(r.i64().unwrap(), i64::MIN)
    });
    reader_of("9223372036854775807", &mut |r| {
        assert_eq!(r.i64().unwrap(), i64::MAX)
    });
    reader_of("-0", &mut |r| assert_eq!(r.i64().unwrap(), 0));
    for bad in [
        "-9223372036854775809",
        "9223372036854775808",
        "1.5",
        "1e3",
        "-2.0",
    ] {
        reader_of(bad, &mut |r| {
            assert!(type_err(r.i64()), "i64 读 {bad} 该算 Type 错")
        });
    }
}

#[test]
fn floats() {
    reader_of("3", &mut |r| assert_eq!(r.f64().unwrap(), 3.0));
    reader_of("-0", &mut |r| assert!(r.f64().unwrap().is_sign_negative()));
    reader_of("1.5E-3", &mut |r| assert_eq!(r.f64().unwrap(), 0.0015));
    reader_of("18446744073709551616", &mut |r| {
        assert_eq!(r.f64().unwrap(), 18446744073709551616.0)
    });
    for bad in ["1e400", "-1e400"] {
        reader_of(bad, &mut |r| {
            assert!(type_err(r.f64()), "f64 读 {bad} 该算 Type 错")
        });
    }
}

/// 类型不对的不吃掉那个值，还能换一种读法读它。
#[test]
fn wrong_type_leaves_the_value() {
    reader_of("[\"5\",null,1,true,{},[]]", &mut |r| {
        r.next().unwrap();
        assert!(type_err(r.u64()));
        assert!(type_err(r.bool()));
        assert!(!r.null().unwrap());
        assert!(type_err(r.object(&mut |_, _| Ok(()))));
        assert_eq!(r.string().unwrap(), "5");
        assert!(type_err(r.string()));
        assert!(type_err(r.f64()));
        assert!(r.null().unwrap());
        assert!(type_err(r.bool()));
        assert_eq!(r.i64().unwrap(), 1);
        assert!(r.bool().unwrap());
        assert!(type_err(r.array(&mut |_| Ok(()))));
        r.object(&mut |_, _| panic!("空对象没有键")).unwrap();
        r.array(&mut |_| panic!("空数组没有元素")).unwrap();
        assert_eq!(r.next().unwrap(), Some(Token::EndArray));
        // 顶层读完以后，读值都算 Type 错，null 交回 false。
        assert!(type_err(r.u64()));
        assert!(type_err(r.skip()));
        assert!(!r.null().unwrap());
        r.finish().unwrap();
    });
    // Type 错的位置是那个值开头。
    reader_of("  \"x\"", &mut |r| {
        assert!(matches!(r.u64(), Err(Error::Type { at: 2, .. })))
    });
}

#[test]
fn skip_needs_a_value() {
    reader_of("{\"a\":1}", &mut |r| {
        r.next().unwrap();
        // 键的位置上不是值。
        assert!(type_err(r.skip()));
        assert_eq!(r.next().unwrap(), Some(Token::Key));
        r.skip().unwrap();
        // 收尾的位置上也不是。
        assert!(type_err(r.skip()));
        assert_eq!(r.next().unwrap(), Some(Token::EndObject));
    });
    // 跳过的部分也核对文法。
    for bad in [
        "[1,]",
        "{\"a\":01}",
        "[tru]",
        "{\"a\" 1}",
        "[\"\\x\"]",
        "[1 2]",
    ] {
        reader_of(bad, &mut |r| {
            assert!(
                matches!(r.skip(), Err(Error::Syntax { .. })),
                "跳过 {bad} 该算错"
            )
        });
    }
}

#[test]
fn peek_does_not_consume() {
    reader_of(r#"["a", 1, {"k": true}, "b"]"#, &mut |r| {
        assert_eq!(r.next().unwrap(), Some(Token::BeginArray));
        assert_eq!(r.next().unwrap(), Some(Token::Str));
        assert_eq!(r.text(), "a");
        assert_eq!(r.peek().unwrap(), Some(Token::Number));
        assert_eq!(r.peek().unwrap(), Some(Token::Number));
        // 偷看不动 text。
        assert_eq!(r.text(), "a");
        assert_eq!(r.next().unwrap(), Some(Token::Number));
        assert_eq!(r.text(), "1");
        assert_eq!(r.peek().unwrap(), Some(Token::BeginObject));
        assert_eq!(r.text(), "1");
        assert_eq!(r.next().unwrap(), Some(Token::BeginObject));
        assert_eq!(r.text(), "");
        assert_eq!(r.peek().unwrap(), Some(Token::Key));
        assert_eq!(r.text(), "");
        assert_eq!(r.next().unwrap(), Some(Token::Key));
        assert_eq!(r.text(), "k");
        assert_eq!(r.peek().unwrap(), Some(Token::True));
        assert_eq!(r.text(), "k");
        assert!(r.bool().unwrap());
        assert_eq!(r.peek().unwrap(), Some(Token::EndObject));
        assert_eq!(r.next().unwrap(), Some(Token::EndObject));
        // 偷看以后跳过。
        assert_eq!(r.peek().unwrap(), Some(Token::Str));
        r.skip().unwrap();
        assert_eq!(r.text(), "");
        assert_eq!(r.peek().unwrap(), Some(Token::EndArray));
        assert_eq!(r.next().unwrap(), Some(Token::EndArray));
        assert_eq!(r.peek().unwrap(), None);
        assert_eq!(r.next().unwrap(), None);
        r.finish().unwrap();
    });
    // 偷看只认头一个字节，后面不对的到 next 再报。
    reader_of("[trux]", &mut |r| {
        r.next().unwrap();
        assert_eq!(r.peek().unwrap(), Some(Token::True));
        assert!(matches!(r.next(), Err(Error::Syntax { .. })));
    });
}

#[test]
fn text_is_empty_after_other_tokens() {
    reader_of(r#"["s",null]"#, &mut |r| {
        r.next().unwrap();
        r.next().unwrap();
        assert_eq!(r.text(), "s");
        r.next().unwrap();
        assert_eq!(r.text(), "");
    });
}
