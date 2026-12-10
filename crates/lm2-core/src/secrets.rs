//! 密钥文件 `secrets.toml`（阶段 2 块五 T2，照 litemiyu `lm-kernel/src/config/secret.rs`、`lm-engine/src/settings.rs` 的
//! `store_secret`）：在配置那一处，一行一个 `名字 = "值"`，平铺、没有表。配置里写的是引用（`key = { secret = "<名字>" }`）。
//!
//! - 读：名字合写法（小写字母开头，只有小写字母、数字、`-`、`_`，最长 64 个字符）、值是去掉前后空白不空的字的才收，别的那一行
//!   不算。TOML 写法不对的整份读不了，报的话里只有第几行，不带原文（原文就是密钥）。
//! - 存（[`store`]）：起一个不撞已有的名字（撞了接 `-2`、`-3`……），在原来的字上加一行（注释、别的行一个字节不动，
//!   [`crate::toml::edit`]），文件一律 0600（[`crate::conf::Mode::Private`]），替换前有人手改的重来。
//!
//! 密钥的值不进任何一句报错的话、日志。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::conf::{self, Failed, Mode};
use crate::setup::Paths;
use crate::toml::{self, edit};

/// 名字最长几个字符。
pub const NAME_CHARS: usize = 64;

/// 名字合不合写法。合写法的名字在 TOML 里是裸键，不用加引号。
pub fn valid_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.len() <= NAME_CHARS
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// 读不了、存不进。都不带密钥。
#[derive(Debug)]
pub enum Error {
    /// 名字不合写法、接不出不撞的名字。
    BadName,
    /// 整份读不懂（TOML 写法不对）、这个名字在文件里写成了一张表：第几行（读不懂的）。
    Broken(Option<usize>),
    /// 读不了、写不进：系统的原话。
    Io(String),
    /// 存的时候一直有人在手改。
    Conflict,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::BadName => write!(f, "bad secret name"),
            Error::Broken(Some(line)) => write!(f, "secrets.toml cannot be read at line {line}"),
            Error::Broken(None) => write!(f, "secrets.toml cannot be edited"),
            Error::Io(error) => write!(f, "{error}"),
            Error::Conflict => write!(f, "secrets.toml kept changing while saving"),
        }
    }
}

impl std::error::Error for Error {}

/// 读好的一份：名字到值。`Debug` 只印名字。
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Stored(BTreeMap<String, String>);

impl fmt::Debug for Stored {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl Stored {
    /// 有哪几个名字。
    pub fn names(&self) -> BTreeSet<String> {
        self.0.keys().cloned().collect()
    }

    /// 一个名字的密钥。
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }
}

/// 读密钥文件的字。
///
/// # Errors
///
/// TOML 写法不对：第几行。
pub fn parse(text: &str) -> Result<Stored, Error> {
    let doc = toml::parse(text).map_err(|e| Error::Broken(Some(e.line)))?;
    Ok(Stored(
        doc.entries
            .into_iter()
            .filter_map(|(path, value)| match (path.as_slice(), value) {
                ([name], toml::Value::Str(value)) if valid_name(name) => {
                    let value = value.trim();
                    (!value.is_empty()).then(|| (name.clone(), value.to_owned()))
                }
                _ => None,
            })
            .collect(),
    ))
}

/// 读 `paths` 那一处的密钥文件。没有的是空的。
///
/// # Errors
///
/// 读不了、太大、不是 UTF-8、TOML 写法不对。
pub fn read(paths: &Paths) -> Result<Stored, Error> {
    match conf::read(&paths.secrets_file()) {
        Ok(None) => Ok(Stored::default()),
        Ok(Some(text)) => parse(&text.text),
        Err(error) => Err(Error::Io(error.to_string())),
    }
}

/// 一个名字的密钥：读不了、没有的是 `None`。
pub fn get(paths: &Paths, name: &str) -> Option<String> {
    read(paths).ok()?.get(name).map(str::to_owned)
}

/// 存一个密钥 `value`（调的一方查过不空、没有控制字符），名字照 `wanted`，撞了接 `-2`、`-3`……交回存成的名字。
///
/// # Errors
///
/// 名字不合写法；密钥文件读不了、读不懂、写不进；一直有人在手改。
pub fn store(paths: &Paths, wanted: &str, value: &str) -> Result<String, Error> {
    if !valid_name(wanted) {
        return Err(Error::BadName);
    }
    let mut stored = String::new();
    let written = conf::update(&paths.secrets_file(), Mode::Private, &mut |text| {
        let now = parse(text)?;
        let name = free_name(wanted, |name| now.0.contains_key(name)).ok_or(Error::BadName)?;
        let path = [name.clone()];
        let edited = edit::apply(text, edit::Change::Set(&path, &toml::quoted(value)))
            .map_err(|_| Error::Broken(None))?;
        stored = name;
        Ok(Some(edited))
    });
    match written {
        Ok(_) => Ok(stored),
        Err(Failed::Edit(error)) => Err(error),
        Err(Failed::Read(error)) => Err(Error::Io(error.to_string())),
        Err(Failed::Write(error)) => Err(Error::Io(error.to_string())),
        Err(Failed::Conflict) => Err(Error::Conflict),
    }
}

/// 不撞 `taken` 的名字：`wanted`，撞了接 `-2`、`-3`……接上以后不合写法（太长）的没有（同旧程序 `free_name`）。
pub fn free_name(wanted: &str, taken: impl Fn(&str) -> bool) -> Option<String> {
    if !taken(wanted) {
        return Some(wanted.to_owned());
    }
    (2..)
        .map(|n| format!("{wanted}-{n}"))
        .take_while(|name| valid_name(name))
        .find(|name| !taken(name))
}

#[cfg(test)]
mod tests;
