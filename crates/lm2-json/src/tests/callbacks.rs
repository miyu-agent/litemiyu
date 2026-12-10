//! `object`、`array` 的回调：键的缓冲、没读掉值、读过了头、回调出的错。

use super::OneByte;
use crate::{Error, Reader, Token};

fn with(doc: &str, f: &mut dyn FnMut(&mut Reader<'_>) -> Result<(), Error>) -> Result<(), Error> {
    let mut s = doc.as_bytes();
    let mut r = Reader::new(&mut s);
    f(&mut r)?;
    r.finish()
}

fn what(r: Result<(), Error>) -> &'static str {
    match r {
        Err(Error::Syntax { what, .. }) => what,
        other => panic!("该是 Syntax 错，得到 {other:?}"),
    }
}

const NOT_READ: &str = "回调没读掉交给它的那一个值";
const OVER_READ: &str = "回调读过了交给它的那一个值";

/// 键和字符串值同时拿着：键在单独的一块缓冲里，读值不会盖掉它。
#[test]
fn keys_and_string_values() {
    let mut got = Vec::new();
    with(
        r#"{"k1":"v1","k\"2":"v\n2","":"","长键":{"inner":"x"}}"#,
        &mut |r| {
            r.object(&mut |k, r| {
                if k == "长键" {
                    let mut inner = String::new();
                    r.object(&mut |k2, r| {
                        inner = format!("{k2}={}", r.string()?);
                        Ok(())
                    })?;
                    got.push((k.to_owned(), inner));
                } else {
                    let v = r.string()?;
                    // 读过值以后键还是对的。
                    got.push((k.to_owned(), v));
                }
                Ok(())
            })
        },
    )
    .unwrap();
    let want = [
        ("k1", "v1"),
        ("k\"2", "v\n2"),
        ("", ""),
        ("长键", "inner=x"),
    ];
    assert_eq!(got, want.map(|(a, b)| (a.to_owned(), b.to_owned())));
}

/// 键的缓冲在同一层对象里复用、读完放回去给下一个对象用，不是每个键分配一块。
#[test]
fn key_buffer_is_reused() {
    let doc = format!(
        "[{}]",
        vec![r#"{"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa":1,"b":2}"#; 50].join(",")
    );
    let mut s = doc.as_bytes();
    let mut r = Reader::new(&mut s);
    let mut ptrs = std::collections::HashSet::new();
    r.array(&mut |r| {
        r.object(&mut |k, r| {
            ptrs.insert(k.as_ptr() as usize);
            r.skip()
        })
    })
    .unwrap();
    // 一百个键都在同一块缓冲里。
    assert_eq!(ptrs.len(), 1);
}

#[test]
fn callback_that_reads_nothing() {
    assert_eq!(
        what(with(r#"{"a":1}"#, &mut |r| r.object(&mut |_, _| Ok(())))),
        NOT_READ
    );
    assert_eq!(
        what(with("[1]", &mut |r| r.array(&mut |_| Ok(())))),
        NOT_READ
    );
    // 嵌套的那一层没读掉，报在那一层。
    let r = with(r#"{"a":[1,2]}"#, &mut |r| {
        r.object(&mut |_, r| r.array(&mut |_| Ok(())))
    });
    assert_eq!(what(r), NOT_READ);
}

#[test]
fn callback_that_reads_half_a_value() {
    let r = with(r#"{"a":{"b":1},"c":2}"#, &mut |r| {
        r.object(&mut |_, r| {
            r.next()?;
            Ok(())
        })
    });
    assert_eq!(what(r), NOT_READ);
    let r = with(r#"[[1,2]]"#, &mut |r| {
        r.array(&mut |r| {
            r.next()?;
            r.next()?;
            Ok(())
        })
    });
    assert_eq!(what(r), NOT_READ);
}

#[test]
fn callback_that_reads_too_far() {
    // 读掉值以后又去看下一个键。
    let r = with(r#"{"a":1,"b":2}"#, &mut |r| {
        r.object(&mut |_, r| {
            r.skip()?;
            r.next()?;
            Ok(())
        })
    });
    assert_eq!(what(r), OVER_READ);
    // 最后一个值以后去看收尾，也算。
    let r = with(r#"{"a":1}"#, &mut |r| {
        r.object(&mut |_, r| {
            r.u64()?;
            r.peek()?;
            Ok(())
        })
    });
    assert_eq!(what(r), OVER_READ);
    // 数组里一次读两个元素。
    let r = with("[1,2]", &mut |r| {
        r.array(&mut |r| {
            r.u64()?;
            r.u64()?;
            Ok(())
        })
    });
    assert_eq!(what(r), OVER_READ);
    let r = with("[1]", &mut |r| {
        r.array(&mut |r| r.skip().and_then(|_| r.skip()))
    });
    assert_eq!(what(r), OVER_READ);
}

/// 回调自己的错原样交回来；读到一半出错，后面就不再叫回调。
#[test]
fn callback_errors_propagate() {
    let mut calls = 0;
    let r = with("[1,2,3]", &mut |r| {
        r.array(&mut |r| {
            calls += 1;
            r.u64()?;
            if calls == 2 {
                Err(Error::Type {
                    at: 99,
                    wanted: "自己的错",
                })
            } else {
                Ok(())
            }
        })
    });
    assert!(matches!(
        r,
        Err(Error::Type {
            at: 99,
            wanted: "自己的错"
        })
    ));
    assert_eq!(calls, 2);
    // 回调出错以后键的缓冲还能接着用（放回去了）。
    let mut s = &br#"[{"a":1},{"b":2}]"#[..];
    let mut r = Reader::new(&mut s);
    r.next().unwrap();
    assert!(r.object(&mut |_, _| Err(Error::Eof)).is_err());
}

/// 结构上的错在回调里冒出来，也照样报。
#[test]
fn syntax_errors_inside_objects() {
    for doc in [
        r#"{"a":1,}"#,
        r#"{"a" 1}"#,
        r#"{"a":1"#,
        r#"{"a":[1,]}"#,
        r#"{"a":1}}"#,
    ] {
        let r = with(doc, &mut |r| r.object(&mut |_, r| r.skip()));
        assert!(r.is_err(), "{doc} 该算错");
    }
}

/// 照调用的一方真用的样子：只抽几个格，别的跳过；每次 1 字节读也一样。
#[test]
fn extract_fields_like_a_caller() {
    let doc = br#"{"choices":[{"delta":{"content":"\u4f60\u597d","reasoning_content":null,
        "tool_calls":[{"index":0,"function":{"arguments":"{\"p\":1}"}}]}}],"usage":{"prompt_tokens":12,"x":[1,{"y":2}]}}"#;
    for interrupt in [None, Some(false), Some(true)] {
        let mut s = &doc[..];
        let mut one;
        let src: &mut dyn std::io::BufRead = match interrupt {
            None => &mut s,
            Some(i) => {
                one = OneByte::new(doc, i);
                &mut one
            }
        };
        let mut r = Reader::new(src);
        let (mut content, mut args, mut tokens, mut reasoning_null) =
            (String::new(), String::new(), 0, false);
        r.object(&mut |k, r| match k {
            "choices" => r.array(&mut |r| {
                r.object(&mut |k, r| match k {
                    "delta" => r.object(&mut |k, r| match k {
                        "content" => r.string_into(&mut content),
                        "reasoning_content" => {
                            reasoning_null = r.null()?;
                            Ok(())
                        }
                        "tool_calls" => r.array(&mut |r| {
                            r.object(&mut |k, r| match k {
                                "function" => r.object(&mut |_, r| r.string_into(&mut args)),
                                _ => r.skip(),
                            })
                        }),
                        _ => r.skip(),
                    }),
                    _ => r.skip(),
                })
            }),
            "usage" => r.object(&mut |k, r| {
                if k == "prompt_tokens" {
                    tokens = r.u64()?;
                    Ok(())
                } else {
                    r.skip()
                }
            }),
            _ => r.skip(),
        })
        .unwrap();
        r.finish().unwrap();
        assert_eq!(
            (content.as_str(), args.as_str(), tokens, reasoning_null),
            ("你好", "{\"p\":1}", 12, true)
        );
    }
    // 手动的记号和 object 混着用。
    let mut s = &br#"{"a":{"b":1}}"#[..];
    let mut r = Reader::new(&mut s);
    assert_eq!(r.next().unwrap(), Some(Token::BeginObject));
    assert_eq!(r.next().unwrap(), Some(Token::Key));
    r.object(&mut |k, r| {
        assert_eq!(k, "b");
        r.skip()
    })
    .unwrap();
    assert_eq!(r.next().unwrap(), Some(Token::EndObject));
}
