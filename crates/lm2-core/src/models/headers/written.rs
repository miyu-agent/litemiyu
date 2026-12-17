//! 配置里手写的另配的头（施工 PH-1，同 Miyu 的 `miyu-models/src/provider/written.rs`）：`providers.<编号>.headers` 是一张字的列表，
//! 每一条写成 `名字: 值`，名字照 HTTP 头的写法（RFC 9110 的 token），值是模板（[`super::check`]），去掉前后空白。一条最多
//! [`MAX_CHARS`] 个字符。同名的（不分大小写）盖过档案里那一份，不两条一起发。只在配置文件里写，设置页不画。
//!
//! 有一条写得不对（不是 `名字: 值`、名字不是 HTTP 头的名字、是不许写的头 [`super::RESERVED`]、值里有控制字符、模板认不出），整个
//! `headers` 照写错的配置项办：不收，第一句话以后的「以下内容无效，已忽略」和配置界面主菜单最下面列它（`lm2-ui` 的
//! `compat/config/problems.rs`）。报的原话只带头名、不带值。

use super::{Ref, Template, resolve};
use crate::toml;

/// 一条最多几个字符（同 Miyu `providers.<id>.headers` 的上限，放得下 JWT）。
pub const MAX_CHARS: usize = 8192;

/// 认一条 `名字: 值`：交回去掉前后空白的名字、值。
///
/// # Errors
///
/// 写得不对：原话只带头名、不带值。
pub fn line(entry: &str) -> Result<(String, String), String> {
    if entry.chars().count() > MAX_CHARS {
        return Err(format!("a header is longer than {MAX_CHARS} characters"));
    }
    let Some((name, value)) = entry.split_once(':') else {
        return Err("a header is not written as \"name: value\"".to_owned());
    };
    let name = name.trim();
    if !header_name(name) {
        return Err(format!("{name:?} is not an HTTP header name"));
    }
    if super::RESERVED
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(name))
    {
        return Err(format!(
            "header {name:?} is set by LiteMiyu and cannot be written"
        ));
    }
    let value = value.trim();
    if value.chars().any(char::is_control) {
        return Err(format!(
            "the value of header {name:?} has a control character"
        ));
    }
    super::check(value).map_err(|why| format!("header {name:?}: {why}"))?;
    Ok((name.to_owned(), value.to_owned()))
}

/// 配置 `doc` 里 `id` 这一家手写的头（名字、模板），照写的先后；同名的后写的算。没写的是空的。
///
/// # Errors
///
/// `headers` 不是字的列表，或者有一条写得不对（[`line`]）：原话带供应商，不带值。
pub fn written(doc: &toml::Doc, id: &str) -> Result<Vec<(String, String)>, String> {
    let items = match doc.get(&["providers", id, "headers"]) {
        None => return Ok(Vec::new()),
        Some(toml::Value::Array(items)) => items,
        Some(_) => {
            return Err(format!(
                "provider {id:?}: headers must be a list of \"name: value\""
            ));
        }
    };
    let mut found: Vec<(String, String)> = Vec::new();
    for item in items {
        let toml::Value::Str(entry) = item else {
            return Err(format!(
                "provider {id:?}: headers must be a list of \"name: value\""
            ));
        };
        let (name, value) = line(entry).map_err(|why| format!("provider {id:?}: {why}"))?;
        found.retain(|(k, _)| !k.eq_ignore_ascii_case(&name));
        found.push((name, value));
    }
    Ok(found)
}

/// 配置 `doc` 里 `id` 这一家手写的头，引用的密钥、环境变量照 `lookup` 取好（拼供应商时，同 `key` 的取法）。写错了的整个不收
/// （已忽略），交回空的。
///
/// # Errors
///
/// 有一个引用取不到：这一家这一次用不上，原话同 Miyu 的 `Unfilled`：`provider "<编号>" header "<名字>" has no usable
/// {secret:<名字>}`，不带值。
pub fn resolved(
    doc: &toml::Doc,
    id: &str,
    lookup: &dyn Fn(&Ref) -> Option<String>,
) -> Result<Vec<(String, Template)>, String> {
    let Ok(lines) = written(doc, id) else {
        return Ok(Vec::new());
    };
    lines
        .into_iter()
        .map(|(name, template)| match resolve(&template, lookup) {
            Ok(filled) => Ok((name, filled)),
            Err(missing) => Err(format!(
                "provider {id:?} header {name:?} has no usable {missing}"
            )),
        })
        .collect()
}

/// 同 [`resolved`]，引用照 `key` 的取法取：`{secret:…}` 照 `paths` 那一处的 `secrets.toml`，`{env:…}` 照这个进程的环境
/// （拼模型时，`crate::setup::resolve`）。
///
/// # Errors
///
/// 同 [`resolved`]。
pub fn configured(
    paths: &crate::setup::Paths,
    doc: &toml::Doc,
    id: &str,
) -> Result<Vec<(String, Template)>, String> {
    resolved(doc, id, &|wanted| match wanted {
        Ref::Secret(name) => crate::secrets::get(paths, name),
        Ref::Env(name) => std::env::var(name).ok(),
    })
}

/// `name` 是 HTTP 头的名字：RFC 9110 的 token（非空）。
pub fn header_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}
