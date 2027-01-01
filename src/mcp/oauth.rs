//! 网址的服务要登录的，照规范 2026-07-28 的 authorization 办的几步：找到登录服务、说清自己是哪个程序、换来令牌、撤销，和存下来的 [`Login`]。怎样和人打交道在 [`super::login`]。
//!
//! 规范：<https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization>，和它下面的 authorization-server-discovery、client-registration、
//! security-considerations 三页；里面说的 RFC 9728（服务归谁登录）、8414（登录服务的说明）、7591（登记）、8707（`resource`）、9207（`iss`）、7636（PKCE）、7009（撤销）。
//!
//! 交回的错是给人看的一句，已经照界面的语言写好；对面说的先过 [`one`]，里面交出去的密钥换成 `***`。3xx 一概不跟着走。
use std::io::ErrorKind;
use std::path::Path;

use super::book::text;
use super::conf::{Spec, value};
use super::net::{self, Body};
use super::{clean, say, serve};
use crate::base::ev::Loop;
use crate::base::fmt::{self, Arg::{N, S}, fill};
use crate::base::json::{self, Raw};
use crate::base::split::lean;
use crate::base::{fsx, sys};
use crate::head::tui::words;
use crate::net::http::{Conn, Step, parse_url};
use crate::net::trust::Trust;

/// 我们的客户端说明文件，登录服务自己去读（规范的 “Client ID Metadata Documents”）。配置里写 `client_id` 换成别的。
pub const CLIENT: &str = concat!("https://miyu-agent.github.io/", home!(), "/client.json");
/// 说明、令牌这些回应最多多大。
const MOST: usize = 1 << 20;
/// 对面说的一句最多给人看多少个字。
const SAID: usize = 300;

/// 一次问答的回应。
pub struct Reply {
    pub status: u16,
    pub body: String,
    /// `WWW-Authenticate`。有几条的是最后一条。
    auth: String,
    /// 不是 200 的，是怎么说的。
    why: String,
}

/// 问一句等一句。没有网络超时，人等不及就按 `Ctrl+C`。
pub struct Web {
    lp: Loop,
    trust: Trust,
}

impl Web {
    #[cold]
    pub fn new() -> Web {
        let mut lp = Loop::new();
        // 域名解析完了从这里叫醒。
        lp.signals(&[]);
        Web { lp, trust: Trust::default() }
    }

    /// `head` 是几条头，`body` 是空的就是 GET；`brief` 是只要状态码和头，正文不等（事件流的没有完）。
    #[lean]
    fn ask(&mut self, url: &str, head: &str, body: String, brief: bool) -> Result<Reply, String> {
        let at = parse_url(url).map_err(told)?;
        let mut conn = Conn::open(&at, 1, self.trust.clone()).map_err(#[cold] |e| told(&e.0))?;
        conn.want = Some(Box::new(("www-authenticate", String::new())));
        conn.request(&[net::path(url, at.at), at.query].concat(), head, body.len() as u64, MOST as u32);
        let (mut body, mut got, mut events) = (Body(body.into_bytes(), 0), Vec::new(), Vec::new());
        let step = loop {
            let step = conn.drive(&mut [0; net::READ], &mut body, &mut #[cold] |b| fmt::keep(&mut got, b, MOST + 1));
            if step != Step::Pending || brief && conn.status() != 0 || got.len() > MOST {
                break step;
            }
            if conn.fd() >= 0 {
                self.lp.set(conn.fd(), 1, conn.interest());
            }
            self.lp.wait(&mut events);
            events.clear();
        };
        self.lp.del(conn.fd());
        let status = conn.status();
        if status == 0 || status == 200 && step != Step::Done && !brief {
            return Err(if got.len() > MOST { say::BAD_REPLY.get().into() } else { told(conn.error()) });
        }
        if status != 200 {
            got = conn.raw().to_vec();
        }
        let auth = conn.want.take().map_or_else(String::new, #[cold] |w| w.1);
        Ok(Reply { status, body: String::from_utf8_lossy(&got).into(), auth, why: told(conn.error()) })
    }

    /// 要一份 JSON。
    #[cold]
    fn get(&mut self, url: &str) -> Result<Reply, String> {
        self.ask(url, "Accept: application/json\r\n", String::new(), false)
    }

    #[cold]
    fn post(&mut self, url: &str, kind: &str, more: &str, body: String) -> Result<Reply, String> {
        self.ask(url, &["Accept: application/json\r\nContent-Type: application/", kind, "\r\n", more].concat(), body, false)
    }
}

/// 连接那一层的错给人看：那里的话是给模型服务写的，这里连的不是。状态码也不照那里解释。
#[lean]
fn told(why: &str) -> String {
    if why.starts_with("HTTP ") {
        let (head, to) = why.split_once(": redirected to ").unwrap_or((why, ""));
        return if to.is_empty() { one(why) } else { [head, &put(say::MOVED, &[S(&one(&bare(to)))])].concat() };
    }
    one(&words::told(why).replace("模型服务", "服务器").replace("the provider", "the server"))
}

/// 照界面的语言写一句。
#[cold]
pub fn put(form: say::T, args: &[fmt::Arg]) -> String {
    let mut out = String::new();
    form.put(args, &mut out);
    out
}

/// 外来的字写成一行，太长的截掉。
#[cold]
pub fn one(said: &str) -> String {
    let all = clean(said);
    super::book::head(all.split_whitespace().collect::<Vec<_>>().join(" ").as_str(), SAID).into()
}

/// 网址 `url` 里给人看的一截：`@` 前面的、`?` 和 `#` 后面的可能是密钥，去掉。
#[cold]
pub fn bare(url: &str) -> String {
    let url = &url[..url.find(['?', '#']).unwrap_or(url.len())];
    let from = url.find("://").map_or(0, #[cold] |i| i + 3);
    let end = url[from..].find('/').map_or(url.len(), #[cold] |i| from + i);
    let host = url[from..end].rfind('@').map_or(from, #[cold] |i| from + i + 1);
    [&url[..from], &url[host..]].concat()
}

/// `said` 里的 `secrets` 换成 `***`。写成网址那样的也换。
#[cold]
fn hide(said: &str, secrets: &[&str]) -> String {
    secrets.iter().filter(#[cold] |s| s.len() > 3).fold(said.into(), #[cold] |all: String, s| all.replace(s, "***").replace(&code(s), "***"))
}

/// 一次请求没有成，是怎么说的：照 RFC 6749 的 `error`、`error_description`，没有的用状态码那一句。
#[cold]
fn fault(r: &Reply, secrets: &[&str]) -> String {
    let doc = Doc::of(&r.body);
    let said = doc.as_ref().map_or(String::new(), #[cold] |d| reason(&d.text("error"), &d.text("error_description")));
    // 先换再截：截在密钥中间的，剩下的半截换不掉。
    match (one(&hide(&said, secrets)), r.status) {
        (s, _) if !s.is_empty() => s,
        (_, 200) => say::BAD_REPLY.get().into(),
        _ => one(&hide(&r.why, secrets)),
    }
}

/// 登录服务的错误代号和说明写成一句。
#[cold]
pub fn reason(error: &str, about: &str) -> String {
    if about.is_empty() { error.into() } else { [error, if error.is_empty() { "" } else { ": " }, about].concat() }
}

/// 收下的一份 JSON 对象。
pub struct Doc(String);

impl Doc {
    #[cold]
    fn of(body: &str) -> Option<Doc> {
        let body = body.trim();
        (json::valid(body) && json::root(body).is_some_and(Raw::is_object)).then(#[cold] || Doc(body.into()))
    }

    #[cold]
    fn child(&self, key: &str) -> Option<Raw<'_>> {
        json::get(&self.0, &[key])
    }

    /// 写着 `true`。
    #[cold]
    pub fn says(&self, key: &str) -> bool {
        self.child(key).is_some_and(#[cold] |v| v.0 == "true")
    }

    /// 一格字；没有的、不是字的是空的。
    #[cold]
    pub fn text(&self, key: &str) -> String {
        text(self.child(key).filter(#[cold] |v| v.0.starts_with('"')))
    }

    /// 一串字；没有写的是 `None`。
    #[cold]
    fn list(&self, key: &str) -> Option<Vec<String>> {
        let mut all = Vec::new();
        self.child(key).filter(#[cold] |v| v.0.starts_with('['))?.each(&mut #[cold] |v| all.push(text(Some(v))));
        Some(all)
    }

    #[cold]
    fn lists(&self, key: &str, want: &str) -> bool {
        self.list(key).is_some_and(#[cold] |l| l.iter().any(#[cold] |s| s == want))
    }
}

// ---- 网址 ----

#[cold]
fn loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(#[cold] |ip| ip.is_loopback())
}

/// 服务自己就在本机。
#[cold]
fn near(url: &str) -> bool {
    parse_url(url).is_ok_and(#[cold] |u| loopback(u.host))
}

/// 令牌、验证码能不能交给它，能不能交给浏览器：要是 `https`；`local`（服务自己在本机）时本机的可以是 `http`。只收平常的字：换行、改变方向的字都不要。
#[cold]
pub fn safe(url: &str, local: bool) -> bool {
    url.bytes().all(#[cold] |b| (b'!'..=b'~').contains(&b)) && !url.contains(['#', '"', '\\', '<', '>']) && parse_url(url).is_ok_and(#[cold] |u| u.tls || local && loopback(u.host))
}

/// 协议和主机：`https://host:port`。
#[cold]
fn origin(url: &str) -> String {
    parse_url(url).map_or(String::new(), #[cold] |u| [if u.tls { "https://" } else { "http://" }, u.at].concat())
}

/// 照 RFC 8414 第 3.1 节、9728 第 3.1 节：`/.well-known/<name>` 插在主机和路径中间，末尾的 `/` 去掉。
#[cold]
pub fn known(url: &str, name: &str) -> String {
    [&*origin(url), "/.well-known/", name, parse_url(url).map_or("", #[cold] |u| u.path)].concat()
}

/// `a` 和 `b` 是不是同一个主机上的；是的交回两边的路径，末尾的 `/` 去掉了。
#[cold]
fn paths<'a>(a: &'a str, b: &'a str) -> Option<(&'a str, &'a str)> {
    let (a, b) = (parse_url(a).ok()?, parse_url(b).ok()?);
    (a.tls == b.tls && a.port == b.port && a.host.eq_ignore_ascii_case(b.host) && (a.query.is_empty() || a.query == b.query)).then_some((a.path, b.path))
}

/// 从 `from` 取来的说明写着归 `resource`，它是不是说的服务 `url`。RFC 9728 第 3.3 节要两个一模一样；另外认一种：写的是上一级（`https://host`），而说明正是从那一级自己的
/// 地方取来的，官方的 TypeScript SDK 也收。那样的令牌对整个上一级都有效，而这个服务也拿得到它：同一台主机上有别人的服务时，这里分不出来，所以打开浏览器以前告诉人，见 [`Found::wider`]。
#[cold]
pub fn belongs(resource: &str, url: &str, from: &str) -> bool {
    let up = #[cold] |(a, b): (&str, &str)| a == b || b.strip_prefix(a).is_some_and(#[cold] |rest| rest.starts_with('/')) && known(resource, RESOURCE) == from;
    paths(resource, url).is_some_and(up)
}

/// 写成网址里的一格（RFC 3986 的 unreserved 以外都换）。
#[cold]
pub fn code(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        let hex = #[cold] |n: u8| char::from_digit(n as u32, 16).unwrap_or('0').to_ascii_uppercase();
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { out.push(b as char) } else { out.extend(['%', hex(b >> 4), hex(b & 15)]) }
    }
    out
}

/// 几格写成 `名字=值&…`，空的不写。
#[cold]
pub fn form(all: &[(&str, &str)]) -> String {
    all.iter().filter(#[cold] |(_, v)| !v.is_empty()).map(#[cold] |(k, v)| [k, "=", &code(v)].concat()).collect::<Vec<_>>().join("&")
}

/// 反过来。
#[lean]
pub fn fields(query: &str) -> Vec<(String, String)> {
    let plain = #[cold] |s: &str| {
        let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
        while i < b.len() {
            let hex = #[cold] |k: usize| b.get(i + k).and_then(#[cold] |&c| (c as char).to_digit(16));
            let (c, n) = match (b[i], hex(1), hex(2)) {
                (b'%', Some(a), Some(b)) => ((a * 16 + b) as u8, 3),
                (b'+', ..) => (b' ', 1),
                (c, ..) => (c, 1),
            };
            out.push(c);
            i += n;
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    query.split('&').filter(#[cold] |f| !f.is_empty()).map(#[cold] |f| f.split_once('=').unwrap_or((f, ""))).map(#[cold] |(k, v)| (plain(k), plain(v))).collect()
}

/// base64 的网址写法，末尾不补 `=`。
#[cold]
fn slim(b: &[u8]) -> String {
    let mut out = Vec::new();
    fmt::base64(b, &mut out);
    String::from_utf8(out).unwrap_or_default().trim_end_matches('=').replace('+', "-").replace('/', "_")
}

/// 猜不到的 43 个字。
#[cold]
pub fn random() -> Result<String, String> {
    let mut b = [0; 32];
    if sys::random(&mut b) { Ok(slim(&b)) } else { Err(say::NO_RANDOM.get().into()) }
}

/// PKCE 的 `code_challenge`，只用 `S256`。不带加密的版本算不出来。
#[cold]
pub fn challenge(verifier: &str) -> Option<String> {
    crate::net::digest(verifier.as_bytes()).map(#[cold] |d| slim(&d))
}

/// `WWW-Authenticate` 里 `Bearer` 那一段的参数 `want`；没有的是空的。
#[lean]
pub fn param(header: &str, want: &str) -> String {
    let (mut rest, mut bearer) = (header, false);
    loop {
        rest = rest.trim_start_matches([' ', '\t', ',']);
        let end = rest.find([' ', '\t', ',', '=']).unwrap_or(rest.len());
        let (word, after) = (&rest[..end], rest[end..].trim_start_matches([' ', '\t']));
        if rest.is_empty() {
            return String::new();
        }
        let Some(val) = after.strip_prefix('=') else {
            (bearer, rest) = (word.eq_ignore_ascii_case("bearer"), after);
            continue;
        };
        let val = val.trim_start_matches([' ', '\t']);
        let mut got = String::new();
        rest = if let Some(quoted) = val.strip_prefix('"') {
            let mut all = quoted.chars();
            while let Some(c) = all.next().filter(#[cold] |&c| c != '"') {
                got.extend(if c == '\\' { all.next() } else { Some(c) });
            }
            all.as_str()
        } else {
            let end = val.find([' ', '\t', ',']).unwrap_or(val.len());
            got += &val[..end];
            &val[end..]
        };
        if bearer && word.eq_ignore_ascii_case(want) {
            return got;
        }
    }
}

// ---- 找 ----

const RESOURCE: &str = "oauth-protected-resource";

/// 服务归哪个登录服务管。
pub struct Found {
    /// 令牌给谁用的，两次都要带。
    pub resource: String,
    pub issuer: String,
    pub scope: String,
    /// 登录服务的说明。
    pub doc: Doc,
    /// 见 [`safe`]。
    pub local: bool,
}

/// 先不带令牌问服务一句，照它说的找。
#[lean]
pub fn find(web: &mut Web, spec: &Spec, secrets: &str) -> Result<Found, String> {
    let (url, local) = (&*spec.url, near(&spec.url));
    let mut head = String::new();
    for (name, val) in &spec.headers {
        if let Some(v) = value(val, secrets).filter(#[cold] |v| net::fits(v)) {
            fmt::put(&mut head, &[name, ": ", v.trim(), "\r\n"]);
        }
    }
    let r = if spec.sse {
        web.ask(url, &(head + "Accept: text/event-stream\r\n"), String::new(), true)?
    } else {
        let hello = serve::hello();
        web.ask(url, &(head + "Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n"), hello, true)?
    };
    let (hint, mut scope) = (param(&r.auth, "resource_metadata"), param(&r.auth, "scope"));
    let mut docs = vec![known(url, RESOURCE), known(&origin(url), RESOURCE)];
    docs.dedup();
    if !hint.is_empty() {
        docs = vec![hint.clone()];
    }
    let mut got = None;
    for from in docs {
        if !safe(&from, local) {
            return Err(put(say::UNSAFE, &[S(&one(&bare(&from)))]));
        }
        let r = web.get(&from)?;
        if let Some(doc) = Doc::of(&r.body).filter(#[cold] |_| r.status == 200) {
            got = Some((from, doc));
            break;
        }
        if !hint.is_empty() {
            return Err(put(say::NO_ABOUT, &[S(&fault(&r, &[]))]));
        }
    }
    let (resource, servers);
    if let Some((from, doc)) = &got {
        resource = doc.text("resource");
        if !safe(&resource, local) || !belongs(&resource, url, from) {
            return Err(put(say::BAD_RESOURCE, &[S(&one(&bare(&resource)))]));
        }
        servers = doc.list("authorization_servers").unwrap_or_default();
        if scope.is_empty() {
            scope = doc.list("scopes_supported").unwrap_or_default().join(" ");
        }
    } else if r.status == 401 {
        // 2025-03-26 的服务没有上面那一份：登录服务就是它自己那台主机，<https://modelcontextprotocol.io/specification/2025-03-26/basic/authorization>。网址里的查询可能是密钥，不带。
        resource = url.split(['?', '#']).next().unwrap_or(url).into();
        servers = vec![origin(url)];
    } else {
        return Err(say::NO_LOGIN.get().into());
    }
    let mut why = String::new();
    // 一份说明能列几千个，每一个都要连一遍。
    for issuer in servers.into_iter().take(3) {
        match about(web, &issuer, got.is_none(), local) {
            Ok(doc) => {
                // 只有它的话，等于不要别的范围，那样的不加。
                if !scope.is_empty() && doc.lists("scopes_supported", OFFLINE) && !scope.split(' ').any(#[cold] |s| s == OFFLINE) {
                    fmt::put(&mut scope, &[" ", OFFLINE]);
                }
                return Ok(Found { resource, issuer: doc.text("issuer"), scope, doc, local });
            }
            Err(e) if why.is_empty() => why = e,
            Err(_) => {}
        }
    }
    Err(if why.is_empty() { say::NO_LOGIN.get().into() } else { why })
}

/// 要续期令牌的范围。
pub const OFFLINE: &str = "offline_access";

/// 登录服务 `issuer` 的说明，照规范的先后找。里面写的 `issuer` 要一个字都不差；`old` 是我们自己从服务的网址写出来的，末尾差一个 `/` 的也算。
#[lean]
fn about(web: &mut Web, issuer: &str, old: bool, local: bool) -> Result<Doc, String> {
    if !safe(issuer, local) || issuer.contains('?') {
        return Err(put(say::UNSAFE, &[S(&one(&bare(issuer)))]));
    }
    let openid = "openid-configuration";
    let mut all = vec![known(issuer, "oauth-authorization-server"), known(issuer, openid), [issuer.trim_end_matches('/'), "/.well-known/", openid].concat()];
    all.dedup();
    let mut why = String::new();
    for at in all {
        let r = web.get(&at)?;
        match Doc::of(&r.body).filter(#[cold] |_| r.status == 200) {
            Some(doc) => {
                let said = doc.text("issuer");
                if said == issuer || old && said.strip_suffix('/') == Some(issuer) {
                    return Ok(doc);
                }
                why = put(say::OTHER_ISSUER, &[S(&one(issuer)), S(&one(&said))]);
            }
            None if why.is_empty() => why = put(say::NO_SERVER, &[S(&one(issuer)), S(&fault(&r, &[]))]),
            None => {}
        }
    }
    Err(why)
}

impl Found {
    /// 令牌管的不只是服务 `url`。
    #[cold]
    pub fn wider(&self, url: &str) -> bool {
        self.resource.trim_end_matches('/').len() < url.split(['?', '#']).next().unwrap_or(url).trim_end_matches('/').len()
    }

    /// 说明里的一个网址；没有的、不能用的说一声。
    #[cold]
    pub fn at(&self, key: &str) -> Result<String, String> {
        let url = self.doc.text(key);
        if safe(&url, self.local) { Ok(url) } else { Err(if url.is_empty() { put(say::LACKS, &[S(key)]) } else { put(say::UNSAFE, &[S(&one(&bare(&url)))]) }) }
    }

    /// 没有写支持 `S256` 的，照规范停下。
    #[cold]
    pub fn proves(&self) -> Result<(), String> {
        if self.doc.lists("code_challenge_methods_supported", "S256") { Ok(()) } else { Err(say::NO_PKCE.get().into()) }
    }

    /// 我们在它那里是谁，照规范的先后：配置里写的、说明文件、当场登记。
    #[lean]
    pub fn client(&self, web: &mut Web, spec: &Spec, secrets: &str, back: &str) -> Result<Client, String> {
        const HOW: &str = "token_endpoint_auth_methods_supported";
        let list = self.doc.list(HOW);
        let has = #[cold] |how: &str| list.as_ref().is_some_and(#[cold] |l| l.iter().any(#[cold] |s| s == how));
        if !spec.client.is_empty() {
            let mut c = Client { id: spec.client.clone(), ..Client::default() };
            if let Some((_, val)) = spec.secret.first() {
                c.secret = value(val, secrets).ok_or(say::NO_SECRET.get())?;
                // 没有写的是 `client_secret_basic`（RFC 8414 第 2 节）。
                c.how = if has(POST) && !has(BASIC) { POST } else { BASIC }.into();
            }
            return Ok(c);
        }
        if self.doc.says("client_id_metadata_document_supported") {
            return Ok(Client { id: CLIENT.into(), ..Client::default() });
        }
        if self.doc.child("registration_endpoint").is_none() {
            return Err(put(say::NO_CLIENT, &[S(&spec.name)]));
        }
        let how = if list.is_none() || has("none") { "none" } else if has(BASIC) { BASIC } else if has(POST) { POST } else { "none" };
        let scope = if self.scope.is_empty() { String::new() } else { fill(",\"scope\":\"@\"", &[S(&self.scope)]) };
        let ask = fill(concat!("{\"client_name\":\"", title!(), "\",\"application_type\":\"native\",\"redirect_uris\":[\"@\"],\"grant_types\":[\"authorization_code\",\"refresh_token\"],\"response_types\":[\"code\"],\"token_endpoint_auth_method\":\"@\"%}"), &[S(back), S(how), S(&scope)]);
        let r = web.post(&self.at("registration_endpoint")?, "json", "", ask)?;
        let got = Doc::of(&r.body).filter(#[cold] |d| matches!(r.status, 200 | 201) && !d.text("client_id").is_empty());
        let Some(got) = got else { return Err(put(say::NOT_REGISTERED, &[S(&fault(&r, &[]))])) };
        let mut c = Client { id: got.text("client_id"), secret: got.text("client_secret"), how: got.text("token_endpoint_auth_method") };
        if c.secret.is_empty() || c.how == "none" {
            (c.secret, c.how) = Default::default();
        } else if c.how != POST {
            c.how = BASIC.into();
        }
        Ok(c)
    }
}

const BASIC: &str = "client_secret_basic";
const POST: &str = "client_secret_post";

/// 登录服务那里的我们。`how` 是怎样证明，没有 `secret` 的是空的。
#[derive(Default, Clone)]
pub struct Client {
    pub id: String,
    pub secret: String,
    pub how: String,
}

/// 往登录服务的 `url` 交一份表单，带上我们是谁；交回它说的，没有成的是它的错误代号（没有的是空的）和为什么。`shy` 是不许印出来的几样。
#[lean]
pub fn send(web: &mut Web, url: &str, c: &Client, more: &[(&str, &str)], shy: &[&str]) -> Result<String, (String, String)> {
    let (mut all, mut head) = (more.to_vec(), String::new());
    let shy = [shy, &[&c.secret]].concat();
    if c.how == BASIC {
        let mut b = Vec::new();
        fmt::base64([code(&c.id), ":".into(), code(&c.secret)].concat().as_bytes(), &mut b);
        head = fill("Authorization: Basic %\r\n", &[S(&String::from_utf8_lossy(&b))]);
    } else {
        all.extend([("client_id", &*c.id), ("client_secret", &c.secret)]);
    }
    let r = web.post(url, "x-www-form-urlencoded", &head, form(&all)).map_err(#[cold] |e| (String::new(), e))?;
    if r.status == 200 { Ok(r.body) } else { Err((Doc::of(&r.body).map_or(String::new(), #[cold] |d| d.text("error")), fault(&r, &shy))) }
}

/// 告诉登录服务 `l` 的令牌不要了；没有给撤销地址的不说。没有办成的交回为什么。
#[cold]
pub fn revoke(web: &mut Web, l: &Login, c: &Client) -> Option<String> {
    let mut why = None;
    // 先撤续期的：有的服务撤了它，别的就一起不能用了。
    for (token, kind) in [(&l.refresh, "refresh_token"), (&l.access, "access_token")] {
        if !token.is_empty() && !l.revoke_at.is_empty() {
            why = send(web, &l.revoke_at, c, &[("token", token), ("token_type_hint", kind)], &[token]).err().map(#[cold] |e| e.1).or(why);
        }
    }
    why
}

/// 要来的令牌填进 `l`；这一份里没有的续期令牌、范围，照原来的。
#[lean]
pub fn fill_in(l: &mut Login, body: &str, shy: &[&str]) -> Result<(), String> {
    let Some(doc) = Doc::of(body) else { return Err(say::BAD_REPLY.get().into()) };
    let (access, kind) = (doc.text("access_token"), doc.text("token_type"));
    if access.is_empty() {
        return Err(fault(&Reply { status: 200, body: body.into(), auth: String::new(), why: String::new() }, shy));
    }
    // 要写进 `Authorization: Bearer …`。
    if !kind.eq_ignore_ascii_case("bearer") || !access.bytes().all(#[cold] |b| (b'!'..=b'~').contains(&b)) {
        return Err(say::BAD_REPLY.get().into());
    }
    let life = doc.child("expires_in").and_then(#[cold] |v| fmt::parse_u64(v.0.trim_matches('"').split('.').next()?));
    l.until = life.map_or(String::new(), #[cold] |s| fill("%", &[N(fmt::now_ms().saturating_add(s.saturating_mul(1000)))]));
    l.access = access;
    for (to, key) in [(&mut l.refresh, "refresh_token"), (&mut l.scope, "scope")] {
        let new = doc.text(key);
        if !new.is_empty() {
            *to = new;
        }
    }
    Ok(())
}

// ---- 存 ----

/// 登录了的一个服务。照名字和网址认：换了网址的不拿去用。
#[derive(Default, Clone)]
pub struct Login {
    pub name: String,
    pub url: String,
    pub resource: String,
    pub issuer: String,
    /// 换令牌、撤销的网址；后一个可能没有。
    pub token_at: String,
    pub revoke_at: String,
    /// `secret` 只有登记来的才有，配置里写的不抄一份。
    pub client: Client,
    pub access: String,
    pub refresh: String,
    /// 到什么时候过期，毫秒；没有说的是空的。
    pub until: String,
    pub scope: String,
    /// 是哪一次的：存下来的时候，毫秒。登录一次、续一次都换。
    pub round: String,
    /// 服务说过还要的范围，重新登录时一起要。
    pub wanted: String,
    /// 登录服务不让再续了，它说的为什么。换了一次的没有。
    pub ended: String,
}

impl Login {
    /// 每一格在文件里叫什么。
    #[cold]
    fn cells(&mut self) -> [(&'static str, &mut String); 16] {
        [("name", &mut self.name), ("url", &mut self.url), ("resource", &mut self.resource), ("issuer", &mut self.issuer), ("token_endpoint", &mut self.token_at), ("revocation_endpoint", &mut self.revoke_at),
            ("client_id", &mut self.client.id), ("client_secret", &mut self.client.secret), ("auth_method", &mut self.client.how), ("access_token", &mut self.access), ("refresh_token", &mut self.refresh), ("expires_at", &mut self.until), ("scope", &mut self.scope), ("saved_at", &mut self.round), ("wanted_scope", &mut self.wanted), ("ended", &mut self.ended)]
    }

    /// 续期令牌作废了，再试也一样。别的（`invalid_client`）改好了 `client_secret` 还能续。
    #[cold]
    pub fn over(&self) -> bool {
        self.ended.starts_with(OVER)
    }

    /// 不能再用，也续不了。
    #[cold]
    pub fn stale(&self) -> bool {
        !self.ended.is_empty() || self.refresh.is_empty() && fmt::parse_u64(&self.until).is_some_and(#[cold] |t| t <= fmt::now_ms())
    }
}

/// 续期令牌不算数了（RFC 6749 第 5.2 节）。
pub const OVER: &str = "invalid_grant";

/// `login.json` 的原文里的几个；读不懂的是 `None`，空的是一个也没有。
#[lean]
pub fn read(text_of: &str) -> Option<Vec<Login>> {
    let mut all = Vec::new();
    if !text_of.trim().is_empty() {
        let list = json::get(text_of, &["logins"]).filter(#[cold] |v| json::valid(text_of) && v.0.starts_with('['))?;
        list.each(&mut #[cold] |v| {
            let mut l = Login::default();
            l.cells().into_iter().for_each(#[cold] |(key, to)| *to = text(v.child(key)));
            all.push(l);
        });
    }
    Some(all)
}

/// 读存着的几个。没有这个文件的是一个也没有；读不了、读不懂的报错，不当成没有：照着它写回去，别的登录就丢了。
#[cold]
pub fn load(path: &Path) -> std::io::Result<Vec<Login>> {
    match std::fs::read_to_string(path) {
        Ok(s) => read(&s).ok_or_else(#[cold] || ErrorKind::InvalidData.into()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

#[lean]
pub fn write(all: &mut [Login]) -> String {
    let mut out = String::from("{\"logins\":[");
    for (i, l) in all.iter_mut().enumerate() {
        out.push_str(if i == 0 { "\n{" } else { ",\n{" });
        for (n, (key, val)) in l.cells().into_iter().filter(#[cold] |c| !c.1.is_empty()).enumerate() {
            out += &fill("%\"%\":\"@\"", &[S(if n == 0 { "" } else { "," }), S(key), S(val)]);
        }
        out.push('}');
    }
    out + "\n]}\n"
}

/// 见 [`save`]，错误原样交回。写到盘上才算存好：续期令牌多半只能用一次，断电退回旧的那一个，整个登录就作废了。没有改的不写。
#[lean]
pub fn rewrite(path: &Path, change: &mut dyn FnMut(&mut Vec<Login>)) -> std::io::Result<()> {
    fsx::private(path);
    let mut odd = false;
    fsx::replace::<true>(path, &mut #[cold] |was| {
        let all = read(was);
        odd = all.is_none();
        let mut all = all?;
        change(&mut all);
        Some(write(&mut all)).filter(#[cold] |new| new != was)
    })?;
    if odd { Err(ErrorKind::InvalidData.into()) } else { Ok(()) }
}

/// `more` 里 `all` 没有的几个范围接上去。
#[cold]
pub fn join(all: &mut String, more: &str) {
    for one in more.split(' ').filter(#[cold] |s| !s.is_empty()) {
        if !all.split(' ').any(#[cold] |s| s == one) {
            let sep = if all.is_empty() { "" } else { " " };
            fmt::put(all, &[sep, one]);
        }
    }
}

/// 改存着的几个，只有自己读得到。`change` 可能叫两遍，见 [`fsx::rewrite`]。
#[cold]
pub fn save(path: &Path, change: &mut dyn FnMut(&mut Vec<Login>)) -> Result<(), String> {
    rewrite(path, change).map_err(#[cold] |e| odd(path, &e, say::NOT_SAVED))
}

/// `path` 读不了、写不了（`how`）的为什么；内容读不懂的说怎么办。
#[cold]
pub fn odd(path: &Path, e: &std::io::Error, how: say::T) -> String {
    let path = path.to_string_lossy();
    if e.kind() == ErrorKind::InvalidData { put(say::BROKEN, &[S(&path)]) } else { put(how, &[S(&path), S(&crate::head::line::cause(e))]) }
}
