//! 跟跳转（2026-11-28 帮手九十三，C-405；照旧程序 `lm-engine/src/http/resend.rs` 和它下面的 reqwest 0.12 的规矩）：
//!
//! - 307、308：方法、正文不变，照原样重发（正文 [`crate::Body`] 本来就能从头再写一遍）。
//! - 301、302、303：改成不带正文的 `GET`（`HEAD` 照旧是 `HEAD`），去掉说正文的头（`Content-Type`、`Content-Encoding`）。
//! - `Location` 照当前的地址解析：绝对的、`//主机/…`、`/路径`、相对的都认；解析不了的、不是 `http`、`https` 的，把这个 3xx 照原样
//!   交回调的一方（它照出错办）。
//! - 最多跟 [`MAX_REDIRECTS`] 次，再跳报 [`Error::Protocol`]（「跳转太多」）。
//! - **跳到别的主机**（协议、主机名、端口有一样不同）以后，认证和密钥的头一律不再带，之后再跳回来也不带：`Authorization`、
//!   `Proxy-Authorization`、`Cookie`，和名字里带 `key`、`token`、`secret`、`auth`、`session` 的（`x-api-key`、`x-goog-api-key`、
//!   `api-key` 这类供应商的密钥头）。旧程序只去掉前几个，`x-api-key` 这类照带给了别的主机；这里不照它。也不带 `Referer`（旧程序
//!   带；上一个地址的查询里可能有密钥）。

use std::io::{self, Write};

use crate::{Body, Cancel, Client, Error, Request, Response, Until, Url};

/// 借来的正文，照原样转（见 [`Client::send_following`] 里借的那一处）。
struct Again<'s, 'a>(&'s mut (dyn Body + 'a));

impl Body for Again<'_, '_> {
    fn len(&mut self) -> io::Result<u64> {
        self.0.len()
    }
    fn write_to(&mut self, out: &mut dyn Write) -> io::Result<()> {
        self.0.write_to(out)
    }
}

/// 最多跟几次（同 reqwest 默认的 `Policy::limited(10)`）。
pub const MAX_REDIRECTS: usize = 10;

impl Client {
    /// 同 [`Client::send_until`]，另跟 HTTP 跳转（见模块的说明）。交回最后一跳的回应。
    ///
    /// # Errors
    ///
    /// 同 [`Client::send_until`]；跳转超过 [`MAX_REDIRECTS`] 次的是 [`Error::Protocol`]。
    pub fn send_following(
        &self,
        request: Request<'_>,
        cancel: &Cancel,
        until: Option<Until>,
    ) -> Result<Response, Error> {
        let Request {
            method: first,
            url: start,
            headers: given,
            mut body,
        } = request;
        let mut url = start.clone();
        let mut method = first;
        let mut with_body = true;
        let mut crossed = false;
        for hop in 0..=MAX_REDIRECTS {
            let headers: Vec<(&str, &str)> = given
                .iter()
                .filter(|(name, _)| !(crossed && secret(name)) && (with_body || !about_body(name)))
                .copied()
                .collect();
            // 每一跳借一次正文（`Request` 只有一个生命周期，直接借会把正文借到整个函数那么长）。
            let mut again = match (with_body, body.as_deref_mut()) {
                (true, Some(body)) => Some(Again(body)),
                _ => None,
            };
            let response = self.send_until(
                Request {
                    method,
                    url: &url,
                    headers: &headers,
                    body: again.as_mut().map(|a| a as &mut dyn Body),
                },
                cancel,
                until.clone(),
            )?;
            if !matches!(response.status, 301 | 302 | 303 | 307 | 308) {
                return Ok(response);
            }
            let Some(next) = response.header("location").and_then(|at| resolve(&url, at)) else {
                return Ok(response);
            };
            if hop == MAX_REDIRECTS {
                return Err(Error::Protocol("跳转太多"));
            }
            if (next.https, &next.host, next.port) != (url.https, &url.host, url.port) {
                crossed = true;
            }
            if matches!(response.status, 301..=303) && !method.eq_ignore_ascii_case("HEAD") {
                method = "GET";
                with_body = false;
            }
            url = next;
        }
        Err(Error::Protocol("跳转太多"))
    }
}

/// 认证、密钥的头：跳到别的主机以后不带。
fn secret(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "authorization" | "proxy-authorization" | "cookie" | "cookie2"
    ) || ["key", "token", "secret", "auth", "session"]
        .iter()
        .any(|word| lower.contains(word))
}

/// 说正文的头：改成不带正文的 `GET` 以后不带。
fn about_body(name: &str) -> bool {
    name.eq_ignore_ascii_case("content-type") || name.eq_ignore_ascii_case("content-encoding")
}

/// `Location` 的值照当前的地址 `base` 解析成下一个地址。解析不了的是 `None`。
fn resolve(base: &Url, at: &str) -> Option<Url> {
    let at = at.trim();
    if at.is_empty() || at.bytes().any(|b| b.is_ascii_control() || b == b' ') {
        return None;
    }
    let lower = at.get(..8).unwrap_or(at).to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Url::parse(at).ok();
    }
    if at.contains("://") {
        return None;
    }
    let scheme = if base.https { "https:" } else { "http:" };
    if at.starts_with("//") {
        return Url::parse(&format!("{scheme}{at}")).ok();
    }
    // 不带 `#` 后面的（不发给对方）。
    let at = at.split('#').next().unwrap_or_default();
    let path = match at.strip_prefix('/') {
        Some(_) => at.to_owned(),
        None => {
            let current = base.path.split('?').next().unwrap_or("/");
            let dir = &current[..current.rfind('/').map_or(0, |i| i + 1)];
            match at.strip_prefix('?') {
                Some(_) => format!("{current}{at}"),
                None => format!("{dir}{at}"),
            }
        }
    };
    let path = if path.starts_with('/') {
        path
    } else {
        format!("/{path}")
    };
    Some(Url {
        path,
        ..base.clone()
    })
}

#[cfg(test)]
mod tests {
    use super::{about_body, resolve, secret};
    use crate::Url;

    fn url(text: &str) -> Url {
        Url::parse(text).expect("网址对")
    }

    #[test]
    fn locations_resolve_against_the_current_address() {
        let base = url("https://api.example.com:8443/v1/chat/completions?x=1");
        assert_eq!(
            resolve(&base, "http://other:9/v2/x"),
            Some(url("http://other:9/v2/x"))
        );
        assert_eq!(
            resolve(&base, "/v2/chat"),
            Some(Url {
                path: "/v2/chat".into(),
                ..base.clone()
            })
        );
        assert_eq!(
            resolve(&base, "next?y=2#片段😀"),
            Some(Url {
                path: "/v1/chat/next?y=2".into(),
                ..base.clone()
            })
        );
        assert_eq!(
            resolve(&base, "//cdn.example.com/a"),
            Some(url("https://cdn.example.com/a"))
        );
        assert_eq!(resolve(&base, "ftp://x/y"), None);
        assert_eq!(resolve(&base, "😀://x/y"), None);
        assert_eq!(resolve(&base, ""), None);
        assert_eq!(resolve(&base, "/a\r\nX-Injected: 1"), None);
    }

    #[test]
    fn credentials_are_known_by_name() {
        for name in [
            "Authorization",
            "proxy-authorization",
            "Cookie",
            "x-api-key",
            "X-Goog-Api-Key",
            "api-key",
            "anthropic-auth-token",
            "x-session-secret",
        ] {
            assert!(secret(name), "{name}");
        }
        for name in ["content-type", "user-agent", "anthropic-version", "accept"] {
            assert!(!secret(name), "{name}");
        }
        assert!(about_body("Content-Type") && !about_body("accept"));
    }
}
