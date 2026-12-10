//! 代理：照环境变量选，`NO_PROXY` 和回环地址直连。规矩照旧程序用的 `hyper-util` 的 `Matcher`（reqwest 照环境变量走代理用的
//! 就是它）：大写的变量先于小写的；`HTTPS_PROXY`/`HTTP_PROXY` 先于 `ALL_PROXY`；设了 `REQUEST_METHOD`（在 CGI 里跑）的不走
//! 代理；代理的地址没写协议的当 `http://`，写不对的当没设。和它不同的两处：`socks5://`、`https://` 这类代理这里不会走，
//! 发请求时报 [`Error::Connect`]（不悄悄直连）；`NO_PROXY` 里带端口的一项只管那个端口（旧的那样写永远对不上）。

use std::fmt;
use std::net::IpAddr;

use crate::url::{host_port, parse_port, split_authority};
use crate::{Error, Url};

/// 代理怎么走。
#[derive(Clone, Debug, Default)]
pub struct Proxies {
    http: Option<Proxy>,
    https: Option<Proxy>,
    /// `NO_PROXY` 原样，用的时候再拆。
    no: String,
}

/// 一个代理。
#[derive(Clone)]
pub(crate) struct Proxy {
    pub host: String,
    pub port: u16,
    /// `Proxy-Authorization` 的值（`Basic …`）。
    pub auth: Option<String>,
    /// 不是 `http://` 的代理：这里不会走。
    unsupported: bool,
}

/// 不印认证。
impl fmt::Debug for Proxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Proxy")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("auth", &self.auth.as_ref().map(|_| "…"))
            .field("unsupported", &self.unsupported)
            .finish()
    }
}

impl Proxies {
    /// 照环境变量（见模块的说明）。
    pub fn from_env() -> Proxies {
        Proxies::from_lookup(&|name| std::env::var(name).ok())
    }

    /// 不走代理。
    pub fn none() -> Proxies {
        Proxies::default()
    }

    /// 同 [`Proxies::from_env`]，变量的值由 `get` 给（测试用它，不改进程的环境变量）。
    pub fn from_lookup(get: &dyn Fn(&str) -> Option<String>) -> Proxies {
        if get("REQUEST_METHOD").is_some() {
            return Proxies::default();
        }
        let first = |upper: &str, lower: &str| get(upper).or_else(|| get(lower));
        let all = first("ALL_PROXY", "all_proxy").and_then(|v| parse_proxy(&v));
        let http = first("HTTP_PROXY", "http_proxy").and_then(|v| parse_proxy(&v));
        let https = first("HTTPS_PROXY", "https_proxy").and_then(|v| parse_proxy(&v));
        Proxies {
            http: http.or_else(|| all.clone()),
            https: https.or(all),
            no: first("NO_PROXY", "no_proxy").unwrap_or_default(),
        }
    }

    /// `url` 走哪个代理；直连的是 `None`。
    pub(crate) fn pick(&self, url: &Url) -> Result<Option<&Proxy>, Error> {
        if is_loopback(&url.host) || no_proxy(&self.no, &url.host, url.port) {
            return Ok(None);
        }
        let proxy = if url.https { &self.https } else { &self.http };
        match proxy {
            Some(p) if p.unsupported => Err(Error::Connect(
                "环境变量里的代理不是 http:// 的，这里不会走".into(),
            )),
            other => Ok(other.as_ref()),
        }
    }
}

/// 读代理的地址：`[http://][user[:pass]@]host[:port][/…]`，端口默认 80。
fn parse_proxy(text: &str) -> Option<Proxy> {
    let text = text.trim();
    let (unsupported, rest) = match text.split_once("://") {
        Some((scheme, rest)) => (!scheme.eq_ignore_ascii_case("http"), rest),
        None => (false, text),
    };
    let (authority, _) = split_authority(rest);
    let (userinfo, hostport) = match authority.rsplit_once('@') {
        Some((userinfo, hostport)) => (Some(userinfo), hostport),
        None => (None, authority),
    };
    let (host, port) = host_port(hostport, 80).ok()?;
    Some(Proxy {
        host,
        port,
        auth: userinfo.map(basic),
        unsupported,
    })
}

/// `Basic base64(user:pass)`，用户名、密码先解开 `%XX`。
fn basic(userinfo: &str) -> String {
    let (user, pass) = userinfo.split_once(':').unwrap_or((userinfo, ""));
    let mut raw = percent_decode(user);
    raw.push(b':');
    raw.extend(percent_decode(pass));
    let mut out = String::from("Basic ");
    base64(&raw, &mut out);
    out
}

fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let hex = |at: usize| bytes.get(at).and_then(|&b| char::from(b).to_digit(16));
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match (bytes[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (byte, _, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    out
}

/// 标准的 base64，带 `=`。
pub(crate) fn base64(input: &[u8], out: &mut String) {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for chunk in input.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
}

/// 回环：`localhost`、`*.localhost`、`127.0.0.0/8`、`::1`、IPv4 映射的 `::ffff:127.x.x.x`。`host` 是小写、不带方括号的。
pub(crate) fn is_loopback(host: &str) -> bool {
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => v4.is_loopback(),
        Ok(IpAddr::V6(v6)) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Err(_) => host == "localhost" || host.ends_with(".localhost"),
    }
}

/// `NO_PROXY` 里有没有对得上 `host:port` 的一项。逗号隔开，每项可以是：`*`（全部）；域名（连同它的子域名，前面带 `.` 或者
/// `*.` 的一样）；IP；`IP/前缀长度`；以上加 `:端口`（IPv6 写成 `[…]:端口`），带端口的只管那个端口。主机是 IP 的只和 IP、网段
/// 比，是域名的只和域名比。写不对的一项不管。
pub(crate) fn no_proxy(list: &str, host: &str, port: u16) -> bool {
    let ip = host.parse::<IpAddr>().ok();
    list.split(',')
        .map(str::trim)
        .filter(|rule| !rule.is_empty())
        .any(|rule| {
            if rule == "*" {
                return true;
            }
            let Some((name, want)) = split_rule(rule) else {
                return false;
            };
            if want.is_some_and(|want| want != port) {
                return false;
            }
            if let Some((net, bits)) = name.split_once('/') {
                return match (ip, net.parse::<IpAddr>(), bits.parse::<u8>()) {
                    (Some(ip), Ok(net), Ok(bits)) => in_net(ip, net, bits),
                    _ => false,
                };
            }
            if let Ok(rule_ip) = name.parse::<IpAddr>() {
                return ip == Some(rule_ip);
            }
            if ip.is_some() {
                return false;
            }
            let name = name
                .strip_prefix('*')
                .filter(|rest| rest.starts_with('.'))
                .unwrap_or(name);
            let bare = name.strip_prefix('.').unwrap_or(name);
            let cut = host.len().wrapping_sub(bare.len());
            host.eq_ignore_ascii_case(bare)
                || (host.len() > bare.len()
                    && host.as_bytes()[cut - 1] == b'.'
                    && host
                        .get(cut..)
                        .is_some_and(|tail| tail.eq_ignore_ascii_case(bare)))
        })
}

/// 一项拆成名字和端口；端口写得不对的交回 `None`（这一项不管）。
fn split_rule(rule: &str) -> Option<(&str, Option<u16>)> {
    if let Some(rest) = rule.strip_prefix('[') {
        let (name, after) = rest.split_once(']')?;
        return match after {
            "" => Some((name, None)),
            _ => Some((name, Some(parse_port(after.strip_prefix(':')?)?))),
        };
    }
    match rule.split_once(':') {
        // 只有一个冒号的是 `名字:端口`；多个冒号的是不带方括号的 IPv6。
        Some((name, port)) if !port.contains(':') => Some((name, Some(parse_port(port)?))),
        _ => Some((rule, None)),
    }
}

fn in_net(ip: IpAddr, net: IpAddr, bits: u8) -> bool {
    match (ip, net) {
        (IpAddr::V4(ip), IpAddr::V4(net)) if bits <= 32 => {
            let mask = u32::MAX.checked_shl(32 - u32::from(bits)).unwrap_or(0);
            u32::from(ip) & mask == u32::from(net) & mask
        }
        (IpAddr::V6(ip), IpAddr::V6(net)) if bits <= 128 => {
            let mask = u128::MAX.checked_shl(128 - u32::from(bits)).unwrap_or(0);
            u128::from(ip) & mask == u128::from(net) & mask
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
