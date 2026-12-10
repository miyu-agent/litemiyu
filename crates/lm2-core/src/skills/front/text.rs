//! 技能开头的读法里字面的几样（从 [`super`] 拆出来，那边放不下了）：折行、认 `键:`、引号里的字、一行的列表、不加引号的值认成什么。

use super::{Line, Unreadable, Value};

/// 把 `>` 的行折起来：相邻两行都是平常的行（不往里多缩）中间是一个空格；空行是一个换行；多缩进的行前后的换行照留。
pub(super) fn fold(lines: &[&str]) -> String {
    let mut out = String::new();
    let mut previous: Option<&str> = None;
    let mut empties = 0;
    for line in lines {
        if line.is_empty() {
            empties += 1;
            continue;
        }
        if let Some(before) = previous {
            let more = |l: &str| l.starts_with([' ', '\t']);
            if more(before) || more(line) {
                out.push_str(&"\n".repeat(empties + 1));
            } else if empties == 0 {
                out.push(' ');
            } else {
                out.push_str(&"\n".repeat(empties));
            }
        } else {
            out.push_str(&"\n".repeat(empties));
        }
        out.push_str(line);
        previous = Some(line);
        empties = 0;
    }
    out
}

/// 一行里 `键:` 的位置：冒号后面是空白或者行尾；键不加引号。
pub(super) fn split_key<'a>(line: &Line<'a>) -> Result<(&'a str, &'a str), Unreadable> {
    let text = line.text;
    if opens_quote(text) {
        return Err(line.unreadable("quoted keys are not supported"));
    }
    if text.starts_with(['?', '&', '*', '!', '|', '>', '%', '@', '`', '{', '[', ',']) {
        return Err(
            line.unreadable("anchors, aliases, tags, flow maps and complex keys are not supported")
        );
    }
    let at = split_key_at(text).ok_or_else(|| line.unreadable("expected `key: value`"))?;
    let key = text[..at].trim_end();
    if key.is_empty() {
        return Err(line.unreadable("empty key"));
    }
    Ok((key, text[at + 1..].trim_start()))
}

/// `键:` 的冒号在哪：后面是空白或行尾的第一个冒号，注释（空白后面的 `#`）以前。
pub(super) fn split_key_at(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'#' && i > 0 && matches!(bytes[i - 1], b' ' | b'\t') {
            return None;
        }
        if b == b':' && matches!(bytes.get(i + 1), None | Some(b' ' | b'\t')) {
            return Some(i);
        }
    }
    None
}

pub(super) fn opens_quote(text: &str) -> bool {
    text.starts_with(['"', '\''])
}

/// 收尾的引号后面只能是空白或注释。
pub(super) fn only_comment(after: &str) -> bool {
    let after = after.trim_start();
    after.is_empty() || after.starts_with('#')
}

/// 不加引号的一句：去掉注释和行尾空白。里面有 `: ` 或者以 `:` 结尾的 YAML 当成又一层键值，读不了（宽松重读会给它加引号）。
pub(super) fn plain(text: &str) -> Result<&str, &'static str> {
    let bytes = text.as_bytes();
    let mut end = text.len();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'#' && (i == 0 || matches!(bytes[i - 1], b' ' | b'\t')) {
            end = i;
            break;
        }
    }
    let text = text[..end].trim_end();
    if split_key_at(text).is_some() {
        return Err("mapping values are not allowed here (a `: ` inside unquoted text)");
    }
    Ok(text)
}

/// 双引号里的（开头的引号已经去掉）：交回转义好的字和收尾引号后面的；这一行没收尾的没有。
pub(super) fn double_quoted(text: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = text.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((out, &text[i + 1..])),
            '\\' => {
                let (_, e) = chars.next()?;
                let simple = match e {
                    '0' => '\0',
                    'a' => '\u{7}',
                    'b' => '\u{8}',
                    't' | '\t' => '\t',
                    'n' => '\n',
                    'v' => '\u{b}',
                    'f' => '\u{c}',
                    'r' => '\r',
                    'e' => '\u{1b}',
                    ' ' => ' ',
                    '"' => '"',
                    '/' => '/',
                    '\\' => '\\',
                    'N' => '\u{85}',
                    '_' => '\u{a0}',
                    'L' => '\u{2028}',
                    'P' => '\u{2029}',
                    'x' | 'u' | 'U' => {
                        let len = match e {
                            'x' => 2,
                            'u' => 4,
                            _ => 8,
                        };
                        let mut code = 0u32;
                        for _ in 0..len {
                            let (_, d) = chars.next()?;
                            code = code * 16 + d.to_digit(16)?;
                        }
                        char::from_u32(code)?
                    }
                    _ => return None,
                };
                out.push(simple);
            }
            c => out.push(c),
        }
    }
    None
}

/// 单引号里的（开头的引号已经去掉）：`''` 是一个 `'`。
pub(super) fn single_quoted(text: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c == '\'' {
            if chars.peek().is_some_and(|(_, n)| *n == '\'') {
                chars.next();
                out.push('\'');
                continue;
            }
            return Some((out, &text[i + 1..]));
        }
        out.push(c);
    }
    None
}

/// 一行写完的 `[…]`（开头的 `[` 已经去掉）：每一项是不加引号的或加引号的一句。
pub(super) fn flow_list(text: &str) -> Option<Value> {
    let mut items = Vec::new();
    let mut rest = text.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix(']') {
            return only_comment(after).then_some(Value::List(items));
        }
        let (item, after) = match rest.chars().next()? {
            '"' => {
                let (text, after) = double_quoted(&rest[1..])?;
                (Value::Text(text), after)
            }
            '\'' => {
                let (text, after) = single_quoted(&rest[1..])?;
                (Value::Text(text), after)
            }
            '[' | '{' | '&' | '*' | '!' | '#' => return None,
            _ => {
                let end = rest.find([',', ']'])?;
                let text = rest[..end].trim_end();
                if text.contains(['[', '{', '}', '#']) || split_key_at(text).is_some() {
                    return None;
                }
                (resolve(text), &rest[end..])
            }
        };
        items.push(item);
        rest = after.trim_start();
        if let Some(after) = rest.strip_prefix(',') {
            rest = after.trim_start();
        } else if !rest.starts_with(']') {
            return None;
        }
    }
}

/// 不加引号的一句认成什么（同 yaml-rust2 0.13 的 `Yaml::from_str`）。
pub(super) fn resolve(text: &str) -> Value {
    let integer = |digits: &str, radix| i64::from_str_radix(digits, radix).is_ok();
    if let Some(digits) = text.strip_prefix("0x") {
        if integer(digits, 16) {
            return Value::Number;
        }
    } else if let Some(digits) = text.strip_prefix("0o") {
        if integer(digits, 8) {
            return Value::Number;
        }
    } else if let Some(digits) = text.strip_prefix('+')
        && digits.parse::<i64>().is_ok()
    {
        return Value::Number;
    }
    match text {
        "" | "~" | "null" => Value::Null,
        "true" | "True" | "TRUE" => Value::Bool(true),
        "false" | "False" | "FALSE" => Value::Bool(false),
        ".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF" | "-.inf" | "-.Inf" | "-.INF"
        | ".nan" | ".NaN" | ".NAN" => Value::Number,
        _ if text.parse::<i64>().is_ok() => Value::Number,
        _ if text.bytes().any(|b| b.is_ascii_digit()) && text.parse::<f64>().is_ok() => {
            Value::Number
        }
        _ => Value::Text(text.to_string()),
    }
}
