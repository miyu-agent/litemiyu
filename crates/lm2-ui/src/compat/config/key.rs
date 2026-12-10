//! 键（旧 `lm-kernel/src/config/key.rs`）：清单里的键可以有一段是人起的名字（`providers.<id>.base_url`）。真的键照 TOML 点号
//! 连着的写法，裸着能写的一段照写，别的写成带双引号的一段（`providers.dev.models."deepseek-v4.1-flash".window`）。
//!
//! 旧的拆键照 `toml_edit` 读；这里自己拆：只认 [`join`] 写出来的那种（裸的一段、带双引号和转义的一段），够界面用。

use super::Item;

/// 供应商编号的占位。
pub const ID: &str = "<id>";
/// 模型名的占位。
pub const MODEL: &str = "<model>";
/// 外部名字的占位（旧的有，这里登记的项没有用到，照旧认）。
pub const EXTERNAL: &str = "<external>";
/// 长一些的名字的占位。
pub const NAME: &str = "<name>";

/// Windows 里不能当文件名的几个（供应商的编号要能当文件名）。
const WINDOWS_RESERVED: [&str; 22] = [
    "con", "nul", "aux", "prn", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// 这一段是不是占位。
#[optimize(size)]
pub fn is_placeholder(segment: &str) -> bool {
    segment == ID || segment == MODEL || segment == EXTERNAL || segment == NAME
}

/// 键里有没有占位。
#[optimize(size)]
pub fn is_pattern(pattern: &str) -> bool {
    pattern.split('.').any(is_placeholder)
}

/// 供应商的编号合不合写法。
#[optimize(size)]
pub fn valid_provider(id: &str) -> bool {
    valid(ID, id)
}

/// 名字合不合占位 `placeholder` 的写法。
#[optimize(size)]
pub fn valid(placeholder: &str, name: &str) -> bool {
    match placeholder {
        ID => {
            name.starts_with(|c: char| c.is_ascii_lowercase())
                && name.len() <= 32
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
                && !WINDOWS_RESERVED.contains(&name)
        }
        MODEL | EXTERNAL => {
            !name.is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
        }
        NAME => {
            !name.is_empty()
                && name.chars().count() <= 128
                && !name.chars().any(|c| c == '.' || c.is_control())
        }
        _ => false,
    }
}

/// 真的键（拆好的几段）对不对得上样子 `pattern`：对得上的交回占位那几段的名字（名字不合写法的也算对不上）。
#[optimize(size)]
pub fn fit(pattern: &str, segments: &[String]) -> Option<Vec<String>> {
    let parts: Vec<&str> = pattern.split('.').collect();
    if parts.len() != segments.len() {
        return None;
    }
    let mut names = Vec::new();
    for (part, segment) in parts.iter().zip(segments) {
        if is_placeholder(part) {
            if !valid(part, segment) {
                return None;
            }
            names.push(segment.clone());
        } else if part != segment {
            return None;
        }
    }
    Some(names)
}

/// 一组键对样子的开头那几段对得上没有（旧 `Fit`，只留 [`fit_start`] 用的两样）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// 对上了。
    Yes,
    /// 段数、写死的几段都对上了，可第几段（从 0 数）填的名字不合那个占位的写法（只记第一个）。
    BadName(usize),
    /// 对不上。
    No,
}

/// 同 [`fit`]，只比前面几段（旧 `fit_start`）：`segments` 是样子开头那几段（一组键），要比样子短。读 Miyu 的配置时照它认
/// 「人起的名字写法不对」（`providers."Bad Name"`）。
#[optimize(size)]
pub fn fit_start(pattern: &str, segments: &[String]) -> Start {
    let parts: Vec<&str> = pattern.split('.').collect();
    if parts.len() <= segments.len() {
        return Start::No;
    }
    let mut bad = None;
    for (at, (part, segment)) in parts.iter().zip(segments).enumerate() {
        if is_placeholder(part) {
            if bad.is_none() && !valid(part, segment) {
                bad = Some(at);
            }
        } else if part != segment {
            return Start::No;
        }
    }
    match bad {
        Some(at) => Start::BadName(at),
        None => Start::Yes,
    }
}

/// 真的键是清单里的哪一项。
#[optimize(size)]
pub fn item_of<'a>(items: &'a [Item], key: &str) -> Option<&'a Item> {
    if let Some(item) = items.iter().find(|item| item.key == key) {
        return Some(item);
    }
    let segments = split(key)?;
    items_of_segments(items, &segments)
}

/// 拆好的几段是清单里的哪一项。
#[optimize(size)]
pub fn items_of_segments<'a>(items: &'a [Item], segments: &[String]) -> Option<&'a Item> {
    items.iter().find(|item| fit(item.key, segments).is_some())
}

/// 照样子 `pattern` 把占位换成 `names`，写成真的键。
#[optimize(size)]
pub fn fill(pattern: &str, names: &[&str]) -> String {
    let mut names = names.iter();
    let segments: Vec<String> = pattern
        .split('.')
        .map(|part| match is_placeholder(part) {
            true => names.next().map_or(part, |name| name).to_string(),
            false => part.to_string(),
        })
        .collect();
    join(&segments)
}

/// 裸着能写的一段：只有字母、数字、`-`、`_`。
#[optimize(size)]
fn bare(segment: &str) -> bool {
    !segment.is_empty()
        && segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// 几段接成真的键（`lm2_core::toml::join`）。
pub use lm2_core::toml::join;

/// 真的键拆成几段：裸的一段、带双引号的一段（认 `\"`、`\\`、`\n`、`\t`、`\r`、`\uXXXX`）。拆不成的是 `None`。
#[optimize(size)]
pub fn split(key: &str) -> Option<Vec<String>> {
    let mut segments = Vec::new();
    let mut chars = key.chars().peekable();
    loop {
        let mut segment = String::new();
        if chars.peek() == Some(&'"') {
            chars.next();
            loop {
                match chars.next()? {
                    '"' => break,
                    '\\' => segment.push(match chars.next()? {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        'u' => {
                            let hex: String = (0..4).filter_map(|_| chars.next()).collect();
                            char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?
                        }
                        other => other,
                    }),
                    c => segment.push(c),
                }
            }
        } else {
            while let Some(&c) = chars.peek() {
                if c == '.' {
                    break;
                }
                segment.push(c);
                chars.next();
            }
            if !bare(&segment) {
                return None;
            }
        }
        segments.push(segment);
        match chars.next() {
            None => return Some(segments),
            Some('.') => {}
            Some(_) => return None,
        }
    }
}

/// `keys` 里照样子 `pattern` 往下还有一段的那些键，前几个占位照 `filled` 填好，交回下一个占位的那一段（去重、照名字排）：
/// `names(keys, "providers.<id>.models.<model>", &["dev"])` 是 `dev` 这一家写了的模型。
#[optimize(size)]
pub fn names<'a>(
    keys: impl IntoIterator<Item = &'a str>,
    pattern: &str,
    filled: &[&str],
) -> Vec<String> {
    let parts: Vec<&str> = pattern.split('.').collect();
    let mut found = std::collections::BTreeSet::new();
    for key in keys {
        let Some(segments) = split(key) else {
            continue;
        };
        if segments.len() <= parts.len() {
            continue;
        }
        let mut filled = filled.iter();
        let mut last = None;
        let fits = parts.iter().zip(&segments).all(|(part, segment)| {
            if !is_placeholder(part) {
                return part == segment;
            }
            match filled.next() {
                Some(name) => name == segment,
                None => {
                    last = Some(segment.clone());
                    true
                }
            }
        });
        if fits && let Some(name) = last {
            found.insert(name);
        }
    }
    found.into_iter().collect()
}
