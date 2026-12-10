//! 读写照 `serde_json` 的样子（`json/mod.rs` 开头写的几条）。

use super::{Fields, FromJson, Value, from_str, json, to_string};

#[test]
fn reading_and_writing_round_trip_like_serde_json() {
    let text = r#"{"b":[1,-2,3.5,1.0,true,null],"a":"字\n\"引号\"\u0001","c":{}}"#;
    let value: Value = from_str(text).expect("读得懂");
    assert_eq!(
        value.to_string(),
        r#"{"a":"字\n\"引号\"\u0001","b":[1,-2,3.5,1.0,true,null],"c":{}}"#,
        "键照字典序，1.0 带 .0，控制字符写 \\u00XX"
    );
    assert_eq!(value["b"][0].as_u64(), Some(1));
    assert_eq!(value["b"][1].as_i64(), Some(-2));
    assert_eq!(value["b"][2].as_f64(), Some(3.5));
    assert_eq!(value["b"][3].as_u64(), None, "1.0 不是整数");
    assert!(value["没有"].is_null());
    assert!(
        from_str::<Value>("{\"a\":1} x").is_err(),
        "后面不许再有别的"
    );
    assert!(from_str::<Value>("[1,]").is_err());
    assert_eq!(
        to_string(&json!("\u{8}\u{c}")).expect("写得成"),
        r#""\b\f""#
    );
}

#[test]
fn the_macro_builds_like_serde_json() {
    let n = 3_i64;
    let name = "x";
    let value = json!({
        "list": [1, "二", null, {"k": [true]}, [], {}],
        "n": n,
        (name): format!("{n}!"),
        "none": null,
        "neg": -1,
    });
    assert_eq!(
        value.to_string(),
        r#"{"list":[1,"二",null,{"k":[true]},[],{}],"n":3,"neg":-1,"none":null,"x":"3!"}"#
    );
    let mut body = json!({"call_id": "c1"});
    body["expires_at"] = json!(1_800_000_272_000_i64);
    assert_eq!(body["expires_at"], 1_800_000_272_000_i64);
}

struct Two {
    a: String,
    b: Option<u64>,
    c: Vec<String>,
}

impl FromJson for Two {
    fn from_json(value: Value) -> Result<Self, super::Error> {
        let mut f = Fields::of(value, "struct Two")?;
        let two = Two {
            a: f.take("a")?,
            b: f.take("b")?,
            c: f.or_default("c")?,
        };
        f.deny_unknown()?;
        Ok(two)
    }
}

#[test]
fn hand_written_readers_follow_the_derive_rules() {
    let two: Two = from_str(r#"{"a":"x"}"#).expect("缺了 Option 和 default 的照样读");
    assert_eq!((two.a.as_str(), two.b, two.c.len()), ("x", None, 0));
    assert!(from_str::<Two>(r#"{"b":1}"#).is_err(), "缺了要的格");
    assert!(from_str::<Two>(r#"{"a":"x","z":1}"#).is_err(), "不认得的格");
    assert!(from_str::<Two>(r#"{"a":1}"#).is_err(), "类型不对");
}

/// 帮手补的几样（七之四 serde 换手写）：单元变体的枚举、两个一对、定长的一列、一个字、要有但不读的格，照 serde 的规矩。
#[test]
fn enums_tuples_arrays_chars_and_ignored_fields_read_like_serde() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Run {
        Once,
        TwoWords,
    }
    let table = [("once", Run::Once), ("two_words", Run::TwoWords)];
    let read = |text: &str| super::variant(from_str::<Value>(text).expect("读得懂"), &table);
    assert_eq!(read(r#""two_words""#), Ok(Run::TwoWords));
    assert_eq!(
        read(r#"{"once":null}"#),
        Ok(Run::Once),
        "同 serde：一格、值是 null 的也认"
    );
    for bad in [
        r#""TwoWords""#,
        r#""twowords""#,
        "1",
        r#"{"once":1}"#,
        "null",
    ] {
        assert!(read(bad).is_err(), "{bad}");
    }
    let pair: (String, String) = from_str(r#"["a","b"]"#).expect("两个");
    assert_eq!(pair, ("a".to_string(), "b".to_string()));
    for bad in [r#"["a"]"#, r#"["a","b","c"]"#, r#"{"a":"b"}"#, r#"["a",1]"#] {
        assert!(from_str::<(String, String)>(bad).is_err(), "{bad}");
    }
    assert_eq!(from_str::<[u64; 2]>("[1,2]"), Ok([1, 2]));
    for bad in ["[1]", "[1,2,3]", "[1,-2]", "{}"] {
        assert!(from_str::<[u64; 2]>(bad).is_err(), "{bad}");
    }
    let map: std::collections::HashMap<char, char> =
        from_str(r#"{"2":"²","n":"ₙ"}"#).expect("一个字对一个字");
    assert_eq!((map[&'2'], map[&'n']), ('²', 'ₙ'));
    for bad in [
        r#"{"ab":"x"}"#,
        r#"{"a":"xy"}"#,
        r#"{"":"x"}"#,
        r#"{"a":1}"#,
    ] {
        assert!(
            from_str::<std::collections::HashMap<char, char>>(bad).is_err(),
            "{bad}"
        );
    }
    let mut f = Fields::of(json!({"names": [1, {"x": null}], "k": 1}), "s").expect("对象");
    assert!(f.ignore("names").is_ok(), "什么样的值都行");
    assert!(f.ignore("names").is_err(), "要有");
    assert!(f.ignore("k").is_ok() && f.deny_unknown().is_ok());
}
