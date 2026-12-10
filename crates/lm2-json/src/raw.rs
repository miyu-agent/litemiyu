//! 不解码地拆 JSON：把一个对象拆成「键 + 值的原文」、把一个数组拆成「每个元素的原文」。
//!
//! 拼请求时，日志里的一条记录要换成某一种接口的写法。字符串在日志里本来就是转义好的 JSON，照原文拼进请求就行，不用先解码
//! 再转义一遍：一次请求要过整段历史（几 MB），解码、转义一遍的 CPU 比照搬字节多出好几倍。
//!
//! 这里只认出每个值从哪里开始、到哪里结束（字符串里的转义、嵌套的括号都认），不核对内容是不是合法的 JSON：拆的是程序自己
//! 写的日志。认不出结构（括号不配、缺冒号、半截）时报 [`Error::Syntax`]，不会越界、不会 panic。键里有转义的照规矩解码。

use crate::Error;

/// [`fields`] 每个字段调一次的回调：键、值的原文。
pub type Field<'s, 'a> = dyn FnMut(&str, &'s [u8]) -> Result<(), Error> + 'a;

/// [`elements`] 每个元素调一次的回调：元素的原文。
pub type Element<'s, 'a> = dyn FnMut(&'s [u8]) -> Result<(), Error> + 'a;

fn bad(at: usize, what: &'static str) -> Error {
    Error::Syntax {
        at: at as u64,
        what,
    }
}

fn space(s: &[u8], mut i: usize) -> usize {
    while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | b'\r') {
        i += 1;
    }
    i
}

/// 从 `i`（一个值的开头）找到这个值结束后的位置。
fn value_end(s: &[u8], i: usize) -> Result<usize, Error> {
    match s.get(i) {
        Some(b'"') => string_end(s, i),
        Some(b'{' | b'[') => {
            let mut depth = 0usize;
            let mut j = i;
            while j < s.len() {
                match s[j] {
                    b'"' => {
                        j = string_end(s, j)?;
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

/// 从 `i`（开头的引号）找到字符串结束后的位置。
///
/// 拼请求时日志里的每一行（连同几百 kB 的工具输出）每次请求都要过一遍，大半的字节在字符串里。这里用 [`memchr::memchr`] 成块地
/// （SIMD）只找引号，不一个字节一个字节地比；找到一个引号，往回数它前面连着几个反斜杠：双数个（含 0 个）的是收尾的引号，单数个
/// 的是转义的引号，接着往后找。不停在反斜杠上：工具输出里每一行都有一个 `\n`，停在反斜杠上就是每一行停一次。
///
/// 这和从前往后逐字节「反斜杠连同后面一个字节一起跳过」的结果一样：一串连着的反斜杠前面那个字节不是反斜杠（是开头的引号，或者
/// 别的字、被转义掉的那个字），所以这一串总是从头开始两两配对，配完剩一个的才转义了后面的引号。没有收尾引号的（连结尾正好是
/// 反斜杠的）都是「字符串没有收尾」，报在开头的引号上。一串反斜杠只在它后面的那个引号上数一次，整段还是线性的。
fn string_end(s: &[u8], i: usize) -> Result<usize, Error> {
    let mut j = i + 1;
    while j < s.len() {
        let Some(k) = memchr::memchr(b'"', &s[j..]) else {
            break;
        };
        let q = j + k;
        // `s[i]` 是开头的引号，往回数到它就停。
        let slashes = s[i + 1..q]
            .iter()
            .rev()
            .take_while(|&&b| b == b'\\')
            .count();
        if slashes % 2 == 0 {
            return Ok(q + 1);
        }
        j = q + 1;
    }
    Err(bad(i, "字符串没有收尾"))
}

/// 把对象 `obj` 的每个字段交给 `each(键, 值的原文)`。
pub fn fields<'s>(obj: &'s [u8], each: &mut Field<'s, '_>) -> Result<(), Error> {
    let mut i = space(obj, 0);
    if obj.get(i) != Some(&b'{') {
        return Err(bad(i, "这里要一个对象"));
    }
    i = space(obj, i + 1);
    if obj.get(i) == Some(&b'}') {
        return Ok(());
    }
    let mut key = String::new();
    loop {
        if obj.get(i) != Some(&b'"') {
            return Err(bad(i, "这里要一个键"));
        }
        let end = string_end(obj, i)?;
        key.clear();
        decode_key(&obj[i..end], &mut key, i)?;
        i = space(obj, end);
        if obj.get(i) != Some(&b':') {
            return Err(bad(i, "键后面要有冒号"));
        }
        i = space(obj, i + 1);
        let end = value_end(obj, i)?;
        each(&key, &obj[i..end])?;
        i = space(obj, end);
        match obj.get(i) {
            Some(b',') => i = space(obj, i + 1),
            Some(b'}') => return Ok(()),
            _ => return Err(bad(i, "字段之间要有逗号")),
        }
    }
}

/// 把数组 `arr` 的每个元素的原文交给 `each`。
pub fn elements<'s>(arr: &'s [u8], each: &mut Element<'s, '_>) -> Result<(), Error> {
    let mut i = space(arr, 0);
    if arr.get(i) != Some(&b'[') {
        return Err(bad(i, "这里要一个数组"));
    }
    i = space(arr, i + 1);
    if arr.get(i) == Some(&b']') {
        return Ok(());
    }
    loop {
        let end = value_end(arr, i)?;
        each(&arr[i..end])?;
        i = space(arr, end);
        match arr.get(i) {
            Some(b',') => i = space(arr, i + 1),
            Some(b']') => return Ok(()),
            _ => return Err(bad(i, "元素之间要有逗号")),
        }
    }
}

/// 键（带两边的引号）：没有转义的照原文，有转义的照 JSON 的规矩解码。
fn decode_key(raw: &[u8], out: &mut String, at: usize) -> Result<(), Error> {
    let inner = &raw[1..raw.len() - 1];
    if memchr::memchr(b'\\', inner).is_none() {
        out.push_str(std::str::from_utf8(inner).map_err(|_| bad(at, "键不是 UTF-8"))?);
        return Ok(());
    }
    let mut src = raw;
    let mut r = crate::Reader::new(&mut src);
    r.string_into(out)
}

#[cfg(test)]
mod edge;

#[cfg(test)]
mod tests {
    use super::*;

    fn split(obj: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        fields(obj.as_bytes(), &mut |k, v| {
            out.push((k.to_owned(), String::from_utf8(v.to_vec()).expect("utf8")));
            Ok(())
        })
        .expect("拆得开");
        out
    }

    #[test]
    fn splits_fields_without_decoding() {
        let got = split(
            r#" {"k":"user","text":"a\"b\\c}]","n":-1.5e3,"o":{"x":[1,{"y":"]"}]},"t":true,"z":null} "#,
        );
        let want = [
            ("k", r#""user""#),
            ("text", r#""a\"b\\c}]""#),
            ("n", "-1.5e3"),
            ("o", r#"{"x":[1,{"y":"]"}]}"#),
            ("t", "true"),
            ("z", "null"),
        ];
        assert_eq!(
            got,
            want.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect::<Vec<_>>()
        );
        assert_eq!(split("{}"), vec![]);
        assert_eq!(
            split(r#"{"ab":1}"#),
            vec![("ab".to_owned(), "1".to_owned())]
        );
    }

    #[test]
    fn splits_elements() {
        let mut out = Vec::new();
        elements(br#"[ {"a":"]"} , "x" ,3,[]]"#, &mut |e| {
            out.push(String::from_utf8(e.to_vec()).expect("utf8"));
            Ok(())
        })
        .expect("拆得开");
        assert_eq!(out, vec![r#"{"a":"]"}"#, r#""x""#, "3", "[]"]);
        elements(b"[]", &mut |_| panic!("空的")).expect("空数组");
    }

    #[test]
    fn broken_input_is_an_error_not_a_panic() {
        for bad in [
            "",
            "{",
            r#"{"a""#,
            r#"{"a":"#,
            r#"{"a":"x"#,
            r#"{"a":1 "b":2}"#,
            r#"{"a":[1,2}"#,
            "[1,",
            r#"{"a":"\"#,
            "[",
            "x",
        ] {
            let r = fields(bad.as_bytes(), &mut |_, _| Ok(()));
            let r2 = elements(bad.as_bytes(), &mut |_| Ok(()));
            assert!(r.is_err() || r2.is_err(), "{bad:?}");
            assert!(r.is_err(), "对象 {bad:?}");
        }
    }
}
