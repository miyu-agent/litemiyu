//! 读旧日志时用的几样小零件：照原文拆对象、数组（[`lm2_json::raw`]），把一个值的原文解成字符串、数、布尔。读不懂的交回 `None`
//! 或者假，由调的一方决定这一条算不算坏。

use lm2_json::Reader;
use lm2_json::raw::{elements, fields};

/// 一个对象的每个字段（键、值的原文）；不是对象、拆不开的交回假。
pub fn object<'s>(raw: &'s [u8], each: &mut dyn FnMut(&str, &'s [u8])) -> bool {
    fields(raw, &mut |k, v| {
        each(k, v);
        Ok(())
    })
    .is_ok()
}

/// 一个数组的每个元素的原文；不是数组、拆不开的交回假。
pub fn array<'s>(raw: &'s [u8], each: &mut dyn FnMut(&'s [u8])) -> bool {
    elements(raw, &mut |v| {
        each(v);
        Ok(())
    })
    .is_ok()
}

/// 一个字符串值的原文解成字；不是字符串的交回 `None`。
pub fn text(raw: &[u8]) -> Option<String> {
    if raw.first() != Some(&b'"') {
        return None;
    }
    // 没有转义的不过读法，直接切（日志里绝大多数字段是这样）。
    let inner = &raw[1..raw.len().saturating_sub(1)];
    if !inner.contains(&b'\\') {
        return std::str::from_utf8(inner).ok().map(str::to_owned);
    }
    let mut src = raw;
    Reader::new(&mut src).string().ok()
}

/// 一个非负整数；不是的交回 `None`。
pub fn u64_of(raw: &[u8]) -> Option<u64> {
    std::str::from_utf8(raw).ok()?.parse().ok()
}

/// 一个整数（可以是负的）；不是的交回 `None`。
pub fn i64_of(raw: &[u8]) -> Option<i64> {
    std::str::from_utf8(raw).ok()?.parse().ok()
}

/// `true`。
pub fn yes(raw: &[u8]) -> bool {
    raw == b"true"
}

/// 一个对象里键 `key` 的值的原文；没有的交回 `None`。
pub fn get<'s>(raw: &'s [u8], key: &str) -> Option<&'s [u8]> {
    let mut found = None;
    object(raw, &mut |k, v| {
        if k == key && found.is_none() {
            found = Some(v);
        }
    });
    found
}

/// 一个对象里键 `key` 的字符串值。
pub fn get_text(raw: &[u8], key: &str) -> Option<String> {
    get(raw, key).and_then(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_numbers_and_fields_read_back() {
        let raw = br#"{"a":"x\"y\n","b":12,"c":-3,"d":true,"e":[1,2]}"#;
        assert_eq!(get_text(raw, "a").as_deref(), Some("x\"y\n"));
        assert_eq!(get(raw, "b").and_then(u64_of), Some(12));
        assert_eq!(get(raw, "c").and_then(i64_of), Some(-3));
        assert!(get(raw, "d").is_some_and(yes));
        let mut n = 0;
        assert!(array(get(raw, "e").unwrap_or(b"[]"), &mut |_| n += 1));
        assert_eq!(n, 2);
        assert_eq!(text(b"12"), None);
        assert!(!object(b"[1]", &mut |_, _| {}));
    }
}
