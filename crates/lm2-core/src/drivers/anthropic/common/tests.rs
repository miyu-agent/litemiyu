//! [`super`] 的几样：照字节数切、`kept` 的读写、认参数。

use super::*;

#[test]
fn the_cursor_cuts_by_decoded_bytes_through_escapes() {
    // `a` 和换行两个字节、U+00E9 转义两个、U+1F600（代理对转义）四个、转义的引号一个、`中` 三个。
    let bs = char::from(0x5c);
    let (e, smile) = (format!("{bs}u00e9"), format!("{bs}ud83d{bs}ude00"));
    let literal = format!("\"a{bs}n{e}{smile}{bs}\"中\"");
    let mut c = Cursor::new(Some(literal.as_bytes()));
    let s = c.s;
    assert_eq!(
        &s[c.take(2).expect("a、换行")],
        format!("a{bs}n").as_bytes()
    );
    assert_eq!(&s[c.take(2).expect("U+00E9")], e.as_bytes());
    // 落在代理对中间的切不了，也不往前走。
    assert_eq!(c.take(2), None);
    assert_eq!(
        &s[c.take(5).expect("U+1F600、引号")],
        format!("{smile}{bs}\"").as_bytes()
    );
    assert_eq!(c.take(4), None, "不够长");
    assert_eq!(&s[c.rest()], "中".as_bytes());
    assert_eq!(c.take(0), Some(s.len()..s.len()));
}

#[test]
fn kept_is_read_only_for_its_own_family() {
    let raw = br#"{"family":"anthropic","blocks":[{"reasoning":3,"signature":"\"s\""},{"redacted":"d"},{"text":2},{"call":1}]}"#;
    assert_eq!(
        kept(Some(raw), "anthropic", "blocks"),
        Some(vec![
            Entry::Reasoning {
                len: 3,
                signature: Some(br#""\"s\"""#),
                id: None,
                encrypted: None
            },
            Entry::Redacted(br#""d""#),
            Entry::Text(2),
            Entry::Call(1),
        ])
    );
    assert_eq!(kept(Some(raw), "openai-responses", "items"), None);
    assert_eq!(
        kept(
            Some(br#"{"family":"anthropic","blocks":[{"x":1}]}"#),
            "anthropic",
            "blocks"
        ),
        None
    );
    let written = kept_json(
        "anthropic",
        "blocks",
        &[
            Kept::Reasoning {
                len: 3,
                signature: "\"s\"".into(),
                id: String::new(),
                encrypted: String::new(),
            },
            Kept::Redacted("d".into()),
            Kept::Text(2),
            Kept::Call(1),
        ],
    );
    assert_eq!(written, raw);
}

#[test]
fn only_an_object_is_an_object() {
    assert_eq!(object(br#"" {\"a\":1}\n""#).as_deref(), Some(r#"{"a":1}"#));
    for bad in [
        br#""[1,2]""#.as_slice(),
        br#""not json""#,
        br#""""#,
        br#""{\"a\":}""#,
        br#""{} {}""#,
    ] {
        assert_eq!(object(bad), None, "{}", String::from_utf8_lossy(bad));
    }
}
