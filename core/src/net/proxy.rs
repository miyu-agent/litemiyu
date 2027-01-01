//! 经不经代理，照环境变量定：`HTTPS_PROXY`、`HTTP_PROXY`、`ALL_PROXY`、`NO_PROXY`，小写的先算。只认 `http://` 的代理。
//! 平常没有设这几个变量，只有 [`find`] 会走到。

use std::net::IpAddr;

use super::http::{BEGUN, Layer, SHAKES, Url, WAITS, parse_url};
use crate::base::{fmt, fsx, sys};

pub struct Proxy {
    pub host: String,
    pub port: u16,
    /// 代理的网址里写的 `名字:口令`，原样。
    user: String,
}

/// 头一个设了的。
fn env(names: &[&str]) -> Option<String> {
    names.iter().find_map(|n| std::env::var_os(n).and_then(|v| v.into_string().ok()).filter(|v| !v.trim().is_empty()))
}

/// 连这个地址要经的代理；直接连的没有。变量写得不对的交回为什么（再试也没有用）。
pub fn find(url: &Url) -> Result<Option<Proxy>, (String, bool)> {
    let (lower, upper) = if url.tls { ("https_proxy", "HTTPS_PROXY") } else { ("http_proxy", "HTTP_PROXY") };
    match env(&[lower, upper, "all_proxy", "ALL_PROXY"]) {
        Some(at) if !direct(url.host, url.port, &env(&["no_proxy", "NO_PROXY"]).unwrap_or_default()) => read(at.trim()).map(Some).map_err(|why| (why.into(), true)),
        _ => Ok(None),
    }
}

/// 拆 `[http://][名字:口令@]主机[:端口]`。报错里不带网址：里面可能有口令。
#[cold]
#[inline(never)]
fn read(at: &str) -> Result<Proxy, &'static str> {
    let (scheme, rest) = at.split_once("://").unwrap_or(("http", at));
    if !scheme.eq_ignore_ascii_case("http") {
        return Err("the proxy address must start with http://");
    }
    let (user, rest) = rest.rsplit_once('@').unwrap_or(("", rest));
    let whole = ["http://", rest].concat();
    let url = parse_url(&whole).map_err(|_| "the proxy address is not valid")?;
    Ok(Proxy { host: url.host.into(), port: url.port, user: user.into() })
}

/// 不经代理的：本机（`0.0.0.0` 连的也是它），和 `NO_PROXY` 里列的。用逗号或者空格隔开；`*` 是全部，域名连同它下面的都算，IP 可以带
/// `/位数`；后面写了 `:端口` 的，端口也要对。
#[cold]
#[inline(never)]
fn direct(host: &str, port: u16, list: &str) -> bool {
    // 左边对齐的地址，一共几位。
    let bits = |ip: IpAddr| match ip {
        IpAddr::V4(a) => (u128::from(u32::from(a)) << 96, 32),
        IpAddr::V6(a) => (u128::from(a), 128),
    };
    let me = host.parse::<IpAddr>().ok();
    if host.eq_ignore_ascii_case("localhost") || me.is_some_and(|ip| ip.is_loopback() || ip.is_unspecified()) {
        return true;
    }
    list.split([',', ' ']).filter(|one| !one.is_empty()).any(|one| {
        // IPv6 地址带端口时写在方括号里；没有方括号又不止一个冒号的，整个是地址。
        let (one, only) = one.rsplit_once(':').filter(|(a, _)| !a.contains(':') || a.ends_with(']')).unwrap_or((one, ""));
        if !only.is_empty() && fmt::parse_u64(only) != Some(port as u64) {
            return false;
        }
        let one = one.trim_start_matches('[').trim_end_matches(']');
        if one == "*" {
            return true;
        }
        let Some(me) = me else {
            let name = one.trim_start_matches('*').trim_start_matches('.').as_bytes();
            let at = host.len().wrapping_sub(name.len());
            return host.as_bytes().get(at..).is_some_and(|end| end.eq_ignore_ascii_case(name)) && (at == 0 || host.as_bytes()[at - 1] == b'.');
        };
        let (net, n) = one.split_once('/').unwrap_or((one, "128"));
        let (Ok(net), Some(n)) = (net.parse(), fmt::parse_u64(n)) else { return false };
        let ((a, whole), (b, other)) = (bits(me), bits(net));
        whole == other && (a ^ b).checked_shr(128 - whole.min(n as u32)).unwrap_or(0) == 0
    })
}

/// `%41` 这样写的换回一个字节。
#[cold]
#[inline(never)]
fn plain(s: &str) -> Vec<u8> {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        let hex = |k| b.get(i + k).and_then(|&c| (c as char).to_digit(16));
        match (b[i], hex(1), hex(2)) {
            (b'%', Some(a), Some(b)) => (out.push((a * 16 + b) as u8), i += 3).1,
            (c, ..) => (out.push(c), i += 1).1,
        }
    }
    out
}

impl Proxy {
    /// 请求头里给代理的认证；没有写名字、口令的是空的。
    #[cold]
    #[inline(never)]
    pub fn auth(&self) -> String {
        if self.user.is_empty() {
            return String::new();
        }
        let mut code = Vec::new();
        fmt::base64(&plain(&self.user), &mut code);
        ["Proxy-Authorization: Basic ", core::str::from_utf8(&code).unwrap_or(""), "\r\n"].concat()
    }

    /// 请代理接通 `url` 的主机，接通以后里面走 `inner`（TLS）。
    #[cold]
    #[inline(never)]
    pub fn tunnel(&self, url: &Url, inner: Box<dyn Layer>) -> Box<dyn Layer> {
        // `at` 里没写端口的补上：`CONNECT` 一定要带。
        let mut port = String::new();
        if url.at.ends_with(url.host) || url.at.ends_with(']') {
            port.push(':');
            fmt::num(url.port as u64, &mut port);
        }
        let ask = ["CONNECT ", url.at, &port, " HTTP/1.1\r\nHost: ", url.at, &port, "\r\n", &self.auth(), "\r\n"].concat().into_bytes();
        Box::new(Tunnel { inner, ask, sent: 0, got: Vec::new(), up: false })
    }
}

struct Tunnel {
    inner: Box<dyn Layer>,
    ask: Vec<u8>,
    sent: usize,
    /// 代理的回应（只有头）；没成的留着，原因是它的状态码。
    got: Vec<u8>,
    up: bool,
}

impl Tunnel {
    /// 请代理接通。交回 0 是通了。
    #[cold]
    #[inline(never)]
    fn knock(&mut self, fd: sys::Fd) -> isize {
        while self.sent < self.ask.len() {
            let n = sys::send(fd, &self.ask[self.sent..]);
            if n < 0 {
                return n;
            }
            self.sent += n as usize;
        }
        while !self.got.windows(4).any(|w| w == b"\r\n\r\n") {
            let mut buf = [0; 512];
            let n = sys::recv(fd, &mut buf);
            if n <= 0 || self.got.len() > 64 * 1024 {
                return if n < 0 { n } else { fsx::fail(sys::ECONNRESET) };
            }
            self.got.extend_from_slice(&buf[..n as usize]);
        }
        if self.got.get(9) != Some(&b'2') {
            return fsx::fail(sys::EPROTO);
        }
        (self.up, self.ask, self.got) = (true, Vec::new(), Vec::new());
        0
    }
}

impl Layer for Tunnel {
    #[cold]
    fn send(&mut self, fd: sys::Fd, bytes: &[u8]) -> isize {
        if !self.up && self.knock(fd) < 0 {
            return -1;
        }
        self.inner.send(fd, bytes)
    }

    #[cold]
    fn recv(&mut self, fd: sys::Fd, buf: &mut [u8]) -> isize {
        self.inner.recv(fd, buf)
    }

    #[cold]
    fn now(&self) -> u8 {
        match self.up {
            true => BEGUN | self.inner.now(), // 代理答应过的只有这一条连接
            false if self.sent == self.ask.len() => SHAKES | BEGUN | WAITS,
            false => SHAKES | BEGUN * (self.sent > 0) as u8,
        }
    }

    #[cold]
    #[inline(never)]
    fn why(&mut self) -> (String, bool) {
        if self.up {
            return self.inner.why();
        }
        // 只说状态码：后面的字是代理写的，可以很长，也可能把口令抄回来。5xx 是它连不上那边，过一会儿可能就好了；别的（要口令、不让过）再试也一样。
        let code = self.got.get(9..12).filter(|c| c.iter().all(u8::is_ascii_digit)).and_then(|c| core::str::from_utf8(c).ok()).unwrap_or("?");
        (["the proxy refused the connection: HTTP ", code].concat(), !code.starts_with('5'))
    }
}

#[cfg(test)]
#[path = "proxy_tests.rs"]
mod tests;
