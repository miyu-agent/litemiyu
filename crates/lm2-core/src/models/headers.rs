//! 另配的头（2026-11-27 帮手四十三，照 litemiyu `lm-kernel/src/models/headers.rs`、`models/provider.rs` 的 `headers`、
//! `lm-engine/src/session/route/choice.rs`）：出厂的档案给 opencode、opencode-go 写了会话头（`resources/models/profiles.toml`），
//! 这两家缺了它会拒掉请求；施工 PH-1 起人也能在配置里给一家另配（`providers.<编号>.headers`，[`written`]），同名的盖过档案的。
//!
//! 值是模板，认这几种占位（同 Miyu 的 `miyu-models/src/headers.rs`，名字一个字不差）：
//!
//! - `{session_digest}`：26 位小写十六进制，照 opencode 的会话编号的样子，前 12 位是种子里的时间照 opencode 的倒序编法，后 14 位
//!   是种子的 SHA-256 的十六进制前 14 位。
//! - `{secret:<名字>}`、`{env:<变量>}`（施工 PH-1）：令牌照 `key` 的取法放进 `secrets.toml`、环境变量，配置里只有占位，拼供应商
//!   的时候才取真值（[`resolve`]）。
//! - `{model}`、`{context_window}`、`{max_output}`（施工 PH-3）：真发模型请求的那一刻照这一次的实际值填（[`Sent`]），有一格这一次
//!   没有值、或者根本不是模型请求（试连接）的，这一条整条不发（[`Template::finish`]）。
//!
//! 别的 `{…}`、没配对的括号读配置时就算写错（[`check`]），报错不带值（值里可能就是令牌）。
//!
//! 种子（[`seed`]）照旧程序：会话的请求（主请求、摘要）是会话编号；fork 的子代理照派它的会话（前缀和父会话一样，上游认
//! 同一个会话头才吃得到它的缓存）；普通子代理是它自己的编号；试连接那一句是 [`PROBE_SEED`]。种子不是 UUIDv7 的照一个固定的
//! 时间编前 12 位。

mod written;

pub use written::{MAX_CHARS, configured, header_name, line, resolved, written};

/// 试连接（配置界面的「测试连接」）用的种子：不属于哪个会话，固定一个（同旧程序）。
pub const PROBE_SEED: &str = "provider.test";

/// 种子不是 UUIDv7 的照这个时间编前 12 位：2026-01-01T00:00:00Z 的毫秒数（同旧程序 `FIXED_MS`）。
const FIXED_MS: u64 = 1_767_225_600_000;

/// 模板里能写的几种占位，报错时照它说（不带值；同 Miyu 的 `KNOWN`）。
const KNOWN: &str =
    "{session_digest}, {model}, {context_window}, {max_output}, {secret:<name>}, {env:<name>}";

/// 不许手写的头（同 Miyu 的 `RESERVED`，不分大小写）：发请求的一方自己写的，盖了请求就发不对。
pub const RESERVED: [&str; 6] = [
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "content-type",
    "accept",
];

/// 这个会话的请求照哪个种子换模板：fork 的子代理照派它的会话，别的照自己的编号。
pub fn seed(meta: &crate::store::Meta) -> &str {
    match meta.fork {
        Some(_) if !meta.parent.is_empty() => &meta.parent,
        _ => &meta.id,
    }
}

/// 种子 `seed` 的摘要（同旧程序 `digest`）。
pub fn digest(seed: &str) -> String {
    let hash = crate::drivers::media::sha256(seed.as_bytes());
    format!(
        "{}{}",
        time_part(uuid_v7_ms(seed).unwrap_or(FIXED_MS)),
        &hash[..14]
    )
}

/// 毫秒数 `ms` 照 opencode 的会话编号的前 12 位编：`ms × 4096` 按位取反，留低 48 位，写成 12 位十六进制。
fn time_part(ms: u64) -> String {
    let descending = !ms.wrapping_mul(0x1000) & 0xFFFF_FFFF_FFFF;
    format!("{descending:012x}")
}

/// `seed` 是 UUIDv7（`xxxxxxxx-xxxx-7xxx-…`）的，交回它前 48 位记的毫秒数。
fn uuid_v7_ms(seed: &str) -> Option<u64> {
    let hex: String = seed.chars().filter(|c| *c != '-').collect();
    match seed.len() == 36 && hex.len() == 32 && hex.as_bytes()[12] == b'7' {
        true => u64::from_str_radix(hex.get(..12)?, 16).ok(),
        false => None,
    }
}

/// 模板里引用的一个密钥、环境变量（施工 PH-1）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ref {
    /// `{secret:<名字>}`：`secrets.toml` 里的那一行，名字照 [`crate::secrets::valid_name`]。
    Secret(String),
    /// `{env:<变量>}`：这个进程的环境变量。
    Env(String),
}

impl Ref {
    /// 括号里冒号两边写的认成引用；写法不对的没有（同 Miyu 的 `Reference::of`）。
    fn of(kind: &str, name: &str) -> Option<Ref> {
        match kind {
            "secret" if crate::secrets::valid_name(name) => Some(Ref::Secret(name.to_owned())),
            "env" if !name.is_empty() && !name.contains(['=', '\0']) => {
                Some(Ref::Env(name.to_owned()))
            }
            _ => None,
        }
    }
}

impl std::fmt::Display for Ref {
    /// 照模板里的写法：`{secret:<名字>}`、`{env:<变量>}`。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Ref::Secret(name) => write!(f, "{{secret:{name}}}"),
            Ref::Env(name) => write!(f, "{{env:{name}}}"),
        }
    }
}

/// 照这一次请求填的一格（施工 PH-3）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    /// `{model}`：真发给上游的模型名（请求体里 `model` 写的那个）。
    Model,
    /// `{context_window}`：这个模型这一次的上下文窗口，十进制的 token 数。
    ContextWindow,
    /// `{max_output}`：这一次的最大输出，十进制的 token 数。
    MaxOutput,
}

impl Field {
    /// 括号里写的名字认成哪一格。
    fn of(name: &str) -> Option<Field> {
        match name {
            "model" => Some(Field::Model),
            "context_window" => Some(Field::ContextWindow),
            "max_output" => Some(Field::MaxOutput),
            _ => None,
        }
    }

    /// 这一格在 `sent` 里的值；没有的没有。
    fn value(self, sent: &Sent<'_>) -> Option<String> {
        match self {
            Field::Model => Some(sent.model.to_owned()),
            Field::ContextWindow => sent.context_window.map(|tokens| tokens.to_string()),
            Field::MaxOutput => sent.max_output.map(|tokens| tokens.to_string()),
        }
    }
}

/// 这一次模型请求的实际值（施工 PH-3）：发的那一刻交（`turn/request.rs` 的 `send`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sent<'a> {
    /// 真发给上游的模型名。
    pub model: &'a str,
    /// 这个模型这一次的上下文窗口；不知道的没有。
    pub context_window: Option<u64>,
    /// 这一次的最大输出：请求里写了输出上限的照它，没写的照模型资料；都没有的没有。
    pub max_output: Option<u64>,
}

/// 模板里的一段。
enum Piece<'a> {
    Text(&'a str),
    Digest,
    Ref(Ref),
    Field(Field),
}

/// 把模板 `template` 切成段（同 Miyu 的 `pieces`）。认不出的占位、没配对的括号交回原话：只说第几个占位、哪一种毛病，不带
/// 模板里的任何一段（值里可能就是令牌）。
fn pieces(template: &str) -> Result<Vec<Piece<'_>>, String> {
    let mut pieces = Vec::new();
    let mut rest = template;
    let mut nth = 0;
    let unpaired = || format!("a brace is not paired (only {KNOWN} go in braces)");
    while let Some(open) = rest.find(['{', '}']) {
        if rest[open..].starts_with('}') {
            return Err(unpaired());
        }
        let inside = &rest[open + 1..];
        let close = inside.find(['{', '}']).ok_or_else(unpaired)?;
        if inside[close..].starts_with('{') {
            return Err(unpaired());
        }
        nth += 1;
        let field = &inside[..close];
        let piece = match field.split_once(':') {
            None if field == "session_digest" => Some(Piece::Digest),
            None => Field::of(field).map(Piece::Field),
            Some((kind, name)) => Ref::of(kind, name).map(Piece::Ref),
        }
        .ok_or_else(|| format!("placeholder {nth} is not one of {KNOWN}"))?;
        if open > 0 {
            pieces.push(Piece::Text(&rest[..open]));
        }
        pieces.push(piece);
        rest = &inside[close + 1..];
    }
    if !rest.is_empty() {
        pieces.push(Piece::Text(rest));
    }
    Ok(pieces)
}

/// 模板写得对不对：括号配对，括号里只有 `{session_digest}`、`{model}`、`{context_window}`、`{max_output}`、`{secret:<名字>}`、`{env:<变量>}`。不对的交回原话，原话不带模板里的任何一段。出厂的档案读进来时照它挑，
/// 不对的那一个头不带（门禁的测试守着档案每一条都查得过）；配置里写的照它报「已忽略」（[`written`]）。
///
/// # Errors
///
/// 写了别的占位、括号没配对。
pub fn check(template: &str) -> Result<(), String> {
    pieces(template).map(|_| ())
}

/// 模板里引用的密钥、环境变量，照先后。写得不对的模板没有。
pub fn references(template: &str) -> Vec<Ref> {
    pieces(template)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|piece| match piece {
            Piece::Ref(found) => Some(found),
            _ => None,
        })
        .collect()
}

/// 取好密钥的模板（[`resolve`]）：只差种子和这一次请求的几格。里面可能有密钥的真值：`Debug` 不写值。
#[derive(Clone, PartialEq, Eq)]
pub struct Template(Vec<Part>);

/// [`Template`] 的一段。
#[derive(Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    Digest,
    Field(Field),
}

/// 取好模板 `template` 里引用的密钥、环境变量（`lookup` 照 `key` 的取法取，取到空的算取不到）。写得不对的模板（读配置时已经
/// 挑掉）照原样当字。
///
/// # Errors
///
/// 有一个引用取不到：交回它（不带值）。
pub fn resolve(template: &str, lookup: &dyn Fn(&Ref) -> Option<String>) -> Result<Template, Ref> {
    let Ok(pieces) = pieces(template) else {
        return Ok(Template(vec![Part::Text(template.to_owned())]));
    };
    let mut parts = Vec::with_capacity(pieces.len());
    for piece in pieces {
        parts.push(match piece {
            Piece::Text(text) => Part::Text(text.to_owned()),
            Piece::Digest => Part::Digest,
            Piece::Field(field) => Part::Field(field),
            Piece::Ref(wanted) => match lookup(&wanted).filter(|v| !v.is_empty()) {
                Some(value) => Part::Text(value),
                None => return Err(wanted),
            },
        });
    }
    Ok(Template(parts))
}

impl Template {
    /// 照种子 `seed`、这一次请求 `sent` 换好；不是模型请求的（试连接）交 `None`。用到的哪一格这一次没有值，整条不发，交回
    /// `None`；没用到这几格的不看 `sent`，和施工 PH-3 以前换出来的一个字节不差。
    pub fn finish(&self, seed: &str, sent: Option<&Sent<'_>>) -> Option<String> {
        let mut value = String::new();
        for part in &self.0 {
            match part {
                Part::Text(text) => value.push_str(text),
                Part::Digest => value.push_str(&digest(seed)),
                Part::Field(field) => value.push_str(&field.value(sent?)?),
            }
        }
        Some(value)
    }
}

impl std::fmt::Debug for Template {
    /// 值里可能有密钥：只写用到了哪几格。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let fields: Vec<Field> = self
            .0
            .iter()
            .filter_map(|part| match part {
                Part::Field(field) => Some(*field),
                _ => None,
            })
            .collect();
        f.debug_tuple("Template").field(&fields).finish()
    }
}

/// 档案的头 `profile`（名字、模板的字，[`super::Compat::headers`]）并上配置里手写的、取好密钥的 `written`（[`resolved`]）：
/// 同名的（不分大小写）手写的盖掉档案的，接在后面。
pub fn with_written(
    profile: &[(String, String)],
    written: &[(String, Template)],
) -> Vec<(String, Template)> {
    let mut all: Vec<(String, Template)> = profile
        .iter()
        .filter_map(|(name, template)| Some((name.clone(), resolve(template, &|_| None).ok()?)))
        .collect();
    for (name, template) in written {
        all.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
        all.push((name.clone(), template.clone()));
    }
    all
}

/// 一组头（名字、取好的模板）照种子 `seed`、这一次请求 `sent` 换好接到 `headers` 后面：同名的（不分大小写）盖掉前面的（同旧程序
/// `http/send.rs`「另配的头换掉同名的，不是再加一个」）；这一次不发的那一条（[`Template::finish`] 交 `None`）不盖、不加。
pub fn apply(
    headers: &mut Vec<(String, String)>,
    extra: &[(String, Template)],
    seed: &str,
    sent: Option<&Sent<'_>>,
) {
    for (name, template) in extra {
        let Some(value) = template.finish(seed, sent) else {
            continue;
        };
        headers.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
        headers.push((name.clone(), value));
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod seed_tests {
    use super::seed;

    #[test]
    fn a_fork_child_uses_its_parents_seed() {
        let mut meta = crate::store::Meta {
            id: "child".into(),
            ..crate::store::Meta::default()
        };
        assert_eq!(seed(&meta), "child");
        meta.parent = "parent".into();
        assert_eq!(seed(&meta), "child", "普通子代理照自己的编号");
        meta.fork = Some(3);
        assert_eq!(seed(&meta), "parent");
    }
}
