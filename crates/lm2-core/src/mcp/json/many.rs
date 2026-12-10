//! 键很多的对象的去重（LM-37，2026-11-28 帮手八十九）：和原来挨个比的写法逐字节一样，10 万个键排一遍就完。

use super::{J, KEY_COMPARES, quote};

/// 原来的去重（LM-37 以前）：每个键和后面的键挨个比，同名的留后一个，再照字节排。对照用。
#[optimize(size)]
fn canon_before(value: &J, out: &mut Vec<u8>) {
    match value {
        J::Arr(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                canon_before(item, out);
            }
            out.push(b']');
        }
        J::Obj(fields) => {
            let mut kept: Vec<&(String, J)> = Vec::new();
            for (i, field) in fields.iter().enumerate() {
                if !fields[i + 1..].iter().any(|(k, _)| *k == field.0) {
                    kept.push(field);
                }
            }
            kept.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
            out.push(b'{');
            for (i, (k, v)) in kept.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                quote(out, k);
                out.push(b':');
                canon_before(v, out);
            }
            out.push(b'}');
        }
        other => assert!(other.canonical(out)),
    }
}

/// 键很多、同名的很多的对象（LM-37）：排出来的和原来的去重逐字节一样；中文、表情的键，同名的键在开头、中间、结尾。
#[test]
#[optimize(size)]
fn many_keys_come_out_as_before() {
    let names = ["甲", "🙂", "a", "ab", "表情😀", "", "z", "é"];
    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for round in 0..2000 {
        let mut text = String::from("{");
        for i in 0..next(40) {
            if i > 0 {
                text.push(',');
            }
            let key = format!("{}{}", names[next(names.len())], next(5));
            let value = match next(3) {
                0 => format!("{i}"),
                1 => format!(r#"{{"{key}":{i},"{key}":"值{i}"}}"#),
                _ => format!(r#"["{key}",{i}]"#),
            };
            text.push_str(&format!(r#""{key}":{value}"#));
        }
        text.push('}');
        let value = J::parse(text.as_bytes()).unwrap();
        let mut before = Vec::new();
        canon_before(&value, &mut before);
        let mut now = Vec::new();
        assert!(value.canonical(&mut now));
        assert_eq!(
            String::from_utf8(now).unwrap(),
            String::from_utf8(before).unwrap(),
            "第 {round} 组：{text}"
        );
    }
}

/// 键很多的对象（LM-37，数法照审计 v8）：数去重时比了多少次键，不看毫秒。原来比 n(n-1)/2 次（1 万个键 49 995 000 次）；排序再去重是
/// n log n，断言不超过 40n。另走一遍工具结果只交 `structuredContent` 的那一路（`result::done`）。
#[test]
#[optimize(size)]
fn objects_with_many_keys_are_not_deduplicated_quadratically() {
    for n in [10_000u64, 100_000] {
        let mut text = String::from(r#"{"structuredContent":{"#);
        for i in 0..n {
            if i > 0 {
                text.push(',');
            }
            text.push_str(&format!(r#""键{}🙂":"值{i}""#, (i * 7919) % 100_003));
        }
        text.push_str(r#","键0🙂":"最后一个"}}"#);
        let result = J::parse(text.as_bytes()).unwrap();
        KEY_COMPARES.with(|c| c.set(0));
        let done = crate::mcp::result::done(&result);
        let compares = KEY_COMPARES.with(std::cell::Cell::get);
        assert!(done.ok);
        assert!(compares <= 40 * n, "{n} 个键比了 {compares} 次");
        assert!(
            done.output.contains(r#""键0🙂":"最后一个""#),
            "同名的留后一个"
        );
        assert!(!done.output.contains(r#""键0🙂":"值0""#));
    }
}

/// 同名的键照旧留后一个、键照字节序排（「乙」E4 B9 99 排在「甲」E7 94 B2 前面；审计 v8 的护栏）。
#[test]
#[optimize(size)]
fn duplicate_keys_still_keep_the_last_one() {
    let value = J::parse(r#"{"乙":1,"甲":2,"乙":3}"#.as_bytes()).unwrap();
    let mut out = Vec::new();
    assert!(value.canonical(&mut out));
    assert_eq!(String::from_utf8(out).unwrap(), r#"{"乙":3,"甲":2}"#);
}
