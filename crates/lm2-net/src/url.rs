//! 网址。

use std::net::Ipv6Addr;

use crate::Error;

/// 一个网址。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    pub https: bool,
    /// 主机名或者地址，小写。IPv6 不带方括号。
    pub host: String,
    pub port: u16,
    /// 路径连同查询，以 `/` 开头。`#` 后面的不要（不发给对方）。
    pub path: String,
}

impl Url {
    /// 认 `http://…`、`https://…`（协议名不分大小写，前后的空白不算）。没写端口的照协议的默认端口。
    pub fn parse(text: &str) -> Result<Url, Error> {
        let (https, rest) = scheme(text.trim()).ok_or(Error::Url("只认 http:// 和 https://"))?;
        let (authority, path) = split_authority(rest);
        if authority.contains('@') {
            return Err(Error::Url("网址里不能带用户名和密码"));
        }
        let (host, port) = host_port(authority, default_port(https))?;
        Ok(Url {
            https,
            host,
            port,
            path: path_of(path)?,
        })
    }

    /// 在路径后面接一段：`https://a/v1` 接 `/chat/completions` 得 `https://a/v1/chat/completions`（中间的 `/` 不重复）。
    /// 原来带查询的，查询挪到接好的路径后面。
    pub fn join(&self, tail: &str) -> Url {
        let (path, query) = match self.path.split_once('?') {
            Some((path, query)) => (path, Some(query)),
            None => (self.path.as_str(), None),
        };
        let mut joined = path.trim_end_matches('/').to_owned();
        if !tail.starts_with('/') {
            joined.push('/');
        }
        joined.push_str(tail);
        if let Some(query) = query {
            joined.push('?');
            joined.push_str(query);
        }
        Url {
            path: joined,
            ..self.clone()
        }
    }

    /// `Host` 头的值：IPv6 带方括号，不是默认端口的带端口。
    pub(crate) fn host_header(&self) -> String {
        authority(&self.host, self.port, Some(default_port(self.https)))
    }
}

pub(crate) fn default_port(https: bool) -> u16 {
    if https { 443 } else { 80 }
}

/// `主机:端口`，IPv6 带方括号；端口等于 `default` 的不写。
pub(crate) fn authority(host: &str, port: u16, default: Option<u16>) -> String {
    let mut out = String::with_capacity(host.len() + 8);
    if host.contains(':') {
        out.push('[');
        out.push_str(host);
        out.push(']');
    } else {
        out.push_str(host);
    }
    if default != Some(port) {
        out.push(':');
        out.push_str(&port.to_string());
    }
    out
}

/// 协议名：`https` 是 `true`。
fn scheme(text: &str) -> Option<(bool, &str)> {
    let (name, rest) = text.split_once("://")?;
    if name.eq_ignore_ascii_case("https") {
        Some((true, rest))
    } else if name.eq_ignore_ascii_case("http") {
        Some((false, rest))
    } else {
        None
    }
}

/// `主机:端口` 和后面的路径分开。
pub(crate) fn split_authority(rest: &str) -> (&str, &str) {
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    rest.split_at(end)
}

/// 路径连同查询：去掉 `#` 后面的，空的是 `/`。只许可见的 ASCII 字（空白、控制字、非 ASCII 的要先编码）。
fn path_of(rest: &str) -> Result<String, Error> {
    let rest = rest.split_once('#').map_or(rest, |(path, _)| path);
    if !rest.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Error::Url("路径里有空白、控制字或者没编码的非 ASCII 字"));
    }
    Ok(match rest.as_bytes().first() {
        None => "/".to_owned(),
        Some(b'/') => rest.to_owned(),
        Some(_) => format!("/{rest}"),
    })
}

/// 读 `主机[:端口]`、`[IPv6][:端口]`；主机名交回小写的。
pub(crate) fn host_port(text: &str, default: u16) -> Result<(String, u16), Error> {
    let (host, port) = if let Some(rest) = text.strip_prefix('[') {
        let (host, after) = rest
            .split_once(']')
            .ok_or(Error::Url("IPv6 地址缺右方括号"))?;
        if host.parse::<Ipv6Addr>().is_err() {
            return Err(Error::Url("方括号里不是 IPv6 地址"));
        }
        let port = match after {
            "" => None,
            _ => Some(
                after
                    .strip_prefix(':')
                    .ok_or(Error::Url("方括号后面只能跟端口"))?,
            ),
        };
        (host, port)
    } else {
        let (host, port) = match text.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (text, None),
        };
        let name_byte = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_');
        if !host.bytes().all(name_byte) {
            return Err(Error::Url("主机名里有不许有的字（IPv6 要带方括号）"));
        }
        (host, port)
    };
    if host.is_empty() {
        return Err(Error::Url("没有主机名"));
    }
    let port = match port {
        None | Some("") => default,
        Some(digits) => parse_port(digits).ok_or(Error::Url("端口不对"))?,
    };
    Ok((host.to_ascii_lowercase(), port))
}

/// 1～65535 的十进制数，只许数字。
pub(crate) fn parse_port(digits: &str) -> Option<u16> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|&port| port != 0)
}

#[cfg(test)]
mod tests;
