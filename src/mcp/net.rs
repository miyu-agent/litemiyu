//! 网址的服务怎么连：每一句是一次 POST，回来的是一份 JSON 或者一段事件流；旧式的另有一条一直开着的 GET，回答从那里来。这里只管收发，哪一句是谁的由 [`super::serve`] 认。
//!
//! 规范：<https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http>，它的 “Backward Compatibility” 说怎样认旧的。
//! 不设网络超时：对面没了由系统的 keepalive 发现。
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use crate::base::ev::Loop;
use crate::base::fmt::{self, Arg::{N, S}, fill};
use crate::base::json::Raw;
use crate::base::split::lean;
use crate::net::http::{BodySource, Conn, Step, parse_url, room};
use crate::net::trust::Trust;

use super::LINE;
use super::book::text;

/// 一次 POST 的连接，编号跟在后面。
pub const POST: u32 = 8 << 24;
/// 留着的连接，和它最多留多久。
pub const KEPT: u32 = 9 << 24;
pub const T_KEPT: u32 = 10 << 24;
const KEEP: u64 = 600_000;
/// 报错的正文最多看多少字节。
const WRONG: u32 = 64 << 10;
/// 一次读多少。
pub const READ: usize = 16 << 10;
/// 参数要抄进请求头的标记，规范的 “Custom Headers from Tool Parameters”。
const MARK: &str = "x-mcp-header";

/// 没有登录的是哪一次。
pub const NONE: &str = "-";

/// 收下的一件：事件流里的事件，或者整份 JSON（`event` 是空的）。
pub struct Got {
    pub event: String,
    pub data: String,
}

/// 把正文认成一件一件的。头一个字是括号的是 JSON，别的是事件流：<https://html.spec.whatwg.org/multipage/server-sent-events.html#event-stream-interpretation>。
#[derive(Default)]
pub struct Events {
    /// 0 是还不知道，1 是 JSON，2 是事件流。
    kind: u8,
    /// 还没有收完的一行；JSON 的是整份。
    line: Vec<u8>,
    event: String,
    data: Vec<u8>,
    /// 前一个字是 `\r`：跟着的 `\n` 不算另一行。
    cr: bool,
    /// 超过了 [`LINE`]，后面的不要了。
    pub over: bool,
}

impl Events {
    #[lean]
    pub fn feed(&mut self, mut b: &[u8], out: &mut Vec<Got>) {
        if self.kind == 0 {
            b = b.trim_ascii_start();
            let Some(&first) = b.first() else { return };
            self.kind = if matches!(first, b'{' | b'[') { 1 } else { 2 };
        }
        while !b.is_empty() && !self.over {
            let end = if self.kind == 1 { None } else { b.iter().position(#[cold] |c| matches!(c, b'\r' | b'\n')) };
            let part = &b[..end.unwrap_or(b.len())];
            self.over = self.line.len() + self.data.len() + part.len() > LINE;
            if self.over {
                (self.line, self.data) = (Vec::new(), Vec::new());
                return;
            }
            self.line.extend_from_slice(part);
            let Some(end) = end else { return };
            // `\r\n` 里的 `\n`：前面没有字，不是空行。
            if !(core::mem::replace(&mut self.cr, b[end] == b'\r') && b[end] == b'\n' && self.line.is_empty()) {
                self.row(out);
            }
            b = &b[end + 1..];
        }
    }

    /// 收完了一行。
    #[lean]
    fn row(&mut self, out: &mut Vec<Got>) {
        let line = core::mem::take(&mut self.line);
        if line.is_empty() {
            return self.give(out);
        }
        let at = line.iter().position(#[cold] |&c| c == b':').unwrap_or(line.len());
        let (name, val) = (&line[..at], line.get(at + 1..).unwrap_or(b""));
        let val = val.strip_prefix(b" ").unwrap_or(val);
        match name.strip_prefix("\u{feff}".as_bytes()).unwrap_or(name) {
            b"data" => {
                if !self.data.is_empty() {
                    self.data.push(b'\n');
                }
                self.data.extend_from_slice(val);
            }
            b"event" => self.event = String::from_utf8_lossy(val).into(),
            _ => {}
        }
    }

    #[cold]
    fn give(&mut self, out: &mut Vec<Got>) {
        let (event, data) = (core::mem::take(&mut self.event), core::mem::take(&mut self.data));
        if !data.is_empty() {
            out.push(Got { event, data: String::from_utf8(data).unwrap_or_default() });
        }
    }

    /// 正文完了：最后一件没有收尾的也算。
    #[cold]
    pub fn end(&mut self, out: &mut Vec<Got>) {
        if self.kind == 1 {
            self.data = core::mem::take(&mut self.line);
        } else if !self.line.is_empty() {
            self.row(out);
        }
        self.give(out);
    }
}

/// 要发的正文，和发到了哪里。
#[derive(Default)]
pub struct Body(pub Vec<u8>, pub usize);

impl BodySource for Body {
    #[cold]
    fn fill(&mut self, _: &mut [u8], buf: &mut Vec<u8>) -> bool {
        let n = room(buf).min(self.0.len() - self.1);
        buf.extend_from_slice(&self.0[self.1..self.1 + n]);
        self.1 += n;
        self.1 < self.0.len()
    }
}

#[derive(Default)]
pub struct Post {
    id: u32,
    /// 替哪一句请求发的；0 是通知，或者旧式的那条事件流。
    pub ask: u32,
    /// 是旧式的那条事件流。
    pub stream: bool,
    /// 用的是哪一个会话。
    pub session: String,
    /// 带着哪一次的登录，见 [`Net::round`]；为它续过登录了；一共发过几遍。
    pub round: String,
    pub renewed: bool,
    pub tries: u32,
    conn: Option<Box<Conn>>,
    /// 连不成的是为什么。
    why: String,
    head: String,
    body: Body,
    events: Events,
}

impl Post {
    /// 收下的超过了上限。
    #[cold]
    pub fn events_over(&self) -> bool {
        self.events.over
    }
}

/// 一次 POST 说完了：对面的状态码（没有回应的是 0）、为什么没成（成了的是空的）、报错的正文。
pub struct Over {
    pub post: Post,
    pub status: u16,
    pub why: String,
    pub raw: String,
    /// `WWW-Authenticate`，说 `initialize` 的那一句没有留。
    pub asks: String,
}

/// 连着的一个网址。
pub struct Net {
    serve: u32,
    url: String,
    /// 旧式的事件流给的地址，POST 都发到那里。
    pub to: String,
    pub sse: bool,
    /// 配置里写的几条头，每一条以 `\r\n` 收尾。
    headers: String,
    /// 服务给的会话编号，旧的时代才有。
    pub session: String,
    /// 说 `initialize` 的是第几句：编号只认它的回应里的，旧会话的回应可能迟到。
    pub first: u32,
    /// 没有令牌的可以登录：配置里没有写 `bearer`，也没有自己写 `Authorization`。
    pub open: bool,
    /// 登录的那条头，和它是哪一次的；没有登录的是空的和 [`NONE`]。
    auth: String,
    pub round: String,
    /// 正在续登录：要发的都先留在 `held`。
    pub wait: bool,
    held: Vec<Post>,
    posts: Vec<Post>,
    kept: Option<Box<Conn>>,
    /// 系统信任哪些证书，只有 macOS 要先问。
    trust: Trust,
}

// 每个进程只有一个帮手，编号在几个服务之间也不重。
static NEXT: AtomicU32 = AtomicU32::new(0);

impl Net {
    #[cold]
    pub fn new(serve: u32, url: &str, headers: String, sse: bool, open: bool) -> Net {
        Net { serve, url: url.into(), to: String::new(), sse, headers, session: String::new(), first: 0, open, auth: String::new(), round: NONE.into(), wait: false, held: Vec::new(), posts: Vec::new(), kept: None, trust: Trust::default() }
    }

    /// 发一句 `body`；`head` 是这一句自己的几条头。空的 `body` 是旧式的那条 GET。连不成的也从 [`Net::turn`] 交回，这里不报。
    #[lean]
    pub fn post(&mut self, ask: u32, head: &str, body: String, lp: &mut Loop) {
        let id = NEXT.fetch_add(1, Relaxed) % ((1 << 24) - 1) + 1;
        let stream = body.is_empty();
        let mut all = String::from(if stream { "Accept: text/event-stream\r\nCache-Control: no-cache\r\n" } else { "Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n" });
        fmt::put(&mut all, &[head, &self.headers]);
        if !self.session.is_empty() {
            fmt::put(&mut all, &["Mcp-Session-Id: ", &self.session, "\r\n"]);
        }
        let p = Post { id, ask, stream, session: self.session.clone(), round: String::new(), renewed: false, tries: 0, conn: None, why: String::new(), head: all, body: Body(body.into_bytes(), 0), events: Events::default() };
        self.send(p, lp);
    }

    /// 发出去；正在续登录的，等续好了。
    #[cold]
    fn send(&mut self, mut p: Post, lp: &mut Loop) {
        if self.wait {
            return self.held.push(p);
        }
        let kept = self.unkeep(lp);
        self.dial(&mut p, kept, lp);
        self.posts.push(p);
    }

    /// 对面没有收下的，照现在的登录从头再发一遍。
    #[cold]
    pub fn again(&mut self, mut p: Post, lp: &mut Loop) {
        (p.body.1, p.events) = (0, Events::default());
        self.send(p, lp);
    }

    /// 有没有要等续好了才发的。
    #[cold]
    pub fn waits(&self) -> bool {
        !self.held.is_empty()
    }

    /// 续完了，不管成没成：留着的几句交回去。
    #[cold]
    pub fn release(&mut self) -> Vec<Post> {
        self.wait = false;
        core::mem::take(&mut self.held)
    }

    /// 换成这一次登录的令牌；空的是没有登录。
    #[cold]
    pub fn sign(&mut self, token: &str, round: &str) {
        self.auth = if token.is_empty() { String::new() } else { ["Authorization: Bearer ", token, "\r\n"].concat() };
        self.round = round.into();
    }

    #[cold]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// 替 `p` 连上，排好请求头；`kept` 还能用就用它。
    #[lean]
    fn dial(&self, p: &mut Post, kept: Option<Box<Conn>>, lp: &mut Loop) {
        p.round.clone_from(&self.round);
        p.tries += 1;
        let open = #[cold] || -> Result<Box<Conn>, String> {
            let at = if p.stream || self.to.is_empty() { &self.url } else { &self.to };
            let url = parse_url(at)?;
            let kept = kept.and_then(#[cold] |mut c| (c.fits(&url) && c.rested(&mut [0; 1024]).1).then_some(c));
            let mut conn = kept.map_or_else(#[cold] || Conn::open(&url, 1, self.trust.clone()), Ok).map_err(#[cold] |e| e.0)?;
            conn.want = Some(Box::new((if p.ask == self.first { "mcp-session-id" } else { "www-authenticate" }, String::new())));
            // 令牌只在这里接上：留着的、要再发的句子里都没有。
            conn.request(&[path(at, url.at), url.query].concat(), &[&*p.head, &self.auth].concat(), p.body.0.len() as u64, WRONG);
            Ok(conn)
        };
        match open() {
            Ok(conn) => {
                watch(p.id, &conn, lp);
                p.conn = Some(conn);
            }
            // 马上叫一次 [`Net::turn`]，由它报。
            Err(why) => {
                p.why = why;
                lp.timer(1, POST | p.id);
            }
        }
    }

    #[cold]
    pub fn has(&self, id: u32) -> bool {
        self.posts.iter().any(#[cold] |p| p.id == id)
    }

    /// 正在解析域名的几条：它们没有描述符，解析完了叫一声。
    #[cold]
    pub fn asking(&self) -> Vec<u32> {
        self.posts.iter().filter(#[cold] |p| p.conn.as_ref().is_some_and(#[cold] |c| c.fd() < 0)).map(#[cold] |p| p.id).collect()
    }

    /// 第 `id` 条有动静：收下的接到 `got` 后面。说完了的（没成的也算）交回 [`Over`]，不在这里留着了。
    #[lean]
    pub fn turn(&mut self, id: u32, lp: &mut Loop, got: &mut Vec<Got>) -> Option<Over> {
        let k = self.posts.iter().position(#[cold] |p| p.id == id)?;
        let p = &mut self.posts[k];
        let mut step = Step::Failed;
        if let Some(conn) = &mut p.conn {
            let events = &mut p.events;
            step = conn.drive(&mut [0; READ], &mut p.body, &mut #[cold] |data| events.feed(data, got));
            if step == Step::Pending && !events.over {
                watch(id, conn, lp);
                return None;
            }
            // 用的是留着的连接，对面其实早就关了，一定没有收到：换一条新的再发。
            if step == Step::Failed && conn.unseen() {
                lp.del(conn.fd());
                p.conn = None;
                p.body.1 = 0;
                let mut p = self.posts.remove(k);
                self.dial(&mut p, None, lp);
                self.posts.push(p);
                return None;
            }
        }
        let mut p = self.posts.remove(k);
        let conn = p.conn.take();
        let ask = p.ask;
        let mut over = Over { status: 0, why: core::mem::take(&mut p.why), raw: String::new(), asks: String::new(), post: p };
        if let Some(mut conn) = conn {
            lp.del(conn.fd());
            over.status = conn.status();
            self.named(ask, &conn);
            over.asks = conn.want.take().filter(#[cold] |w| w.0 == "www-authenticate").map_or_else(String::new, #[cold] |w| w.1);
            if over.post.events.over {
                over.why = fill("it sent a message longer than % bytes", &[N(LINE as u64)]);
            } else if step == Step::Done {
                over.post.events.end(got);
                self.keep(conn, lp);
            } else {
                // 那一层是给模型服务写的，这里连的不是。
                over.why = conn.error().replace("the provider", "the server");
                over.raw = String::from_utf8_lossy(conn.raw()).into();
            }
        }
        Some(over)
    }

    /// 第 `ask` 句答完了，或者不要了：那条连接还能用的留给下一句，别的关掉。`cut` 是不要了，一定关掉：断开就是告诉服务不用做了。
    /// 交回它发出去过没有：还在等续登录的没有。
    #[lean]
    pub fn finish(&mut self, ask: u32, cut: bool, lp: &mut Loop) -> bool {
        let had = self.held.len();
        self.held.retain(#[cold] |p| p.ask != ask);
        let Some(k) = self.posts.iter().position(#[cold] |p| p.ask == ask) else { return had == self.held.len() };
        let mut p = self.posts.remove(k);
        lp.timer_del(POST | p.id);
        let Some(conn) = p.conn.take() else { return true };
        lp.del(conn.fd());
        self.named(ask, &conn);
        if !cut && conn.rest() {
            self.keep(conn, lp);
        }
        true
    }

    /// 第 `ask` 句的回应里有没有会话编号。
    #[cold]
    fn named(&mut self, ask: u32, conn: &Conn) {
        if let Some(w) = conn.want.as_ref().filter(#[cold] |w| ask == self.first && w.0 == "mcp-session-id" && !w.1.is_empty() && fits(&w.1)) {
            self.session.clone_from(&w.1);
        }
    }

    #[lean]
    fn keep(&mut self, mut conn: Box<Conn>, lp: &mut Loop) {
        self.unkeep(lp);
        if conn.rest() && conn.rested(&mut [0; 1024]).0 {
            conn.doze();
            lp.set(conn.fd(), KEPT | self.serve, crate::base::ev::READ);
            lp.timer(KEEP, T_KEPT | self.serve);
            self.kept = Some(conn);
        }
    }

    #[cold]
    pub fn unkeep(&mut self, lp: &mut Loop) -> Option<Box<Conn>> {
        let conn = self.kept.take()?;
        lp.del(conn.fd());
        lp.timer_del(T_KEPT | self.serve);
        Some(conn)
    }

    /// 留着的连接有动静：多半是对面关了。
    #[cold]
    pub fn stir(&mut self, lp: &mut Loop) {
        if self.kept.as_mut().is_some_and(#[cold] |c| !c.rested(&mut [0; 1024]).0) {
            self.unkeep(lp);
        }
    }

    /// 全断开。
    #[cold]
    pub fn close(&mut self, lp: &mut Loop) {
        self.unkeep(lp);
        self.held.clear();
        for p in self.posts.drain(..) {
            lp.timer_del(POST | p.id);
            if let Some(c) = p.conn {
                lp.del(c.fd());
            }
        }
    }

    /// 旧式的事件流说往 `given` 发：照 RFC 3986 接在网址后面；换了主机、端口、协议的不认，不然服务能让我们把令牌交给别人。
    #[lean]
    pub fn point(&mut self, given: &str) -> bool {
        let Ok(base) = parse_url(&self.url) else { return false };
        let whole = path(&self.url, base.at);
        let dir = &whole[..whole.rfind('/').map_or(0, #[cold] |i| i + 1)];
        let by = if base.tls { "https:" } else { "http:" };
        let given = given.trim();
        let head = &given[..given.find(['/', '?']).unwrap_or(given.len())];
        let to = match given {
            _ if head.contains(':') => given.into(),
            _ if given.starts_with("//") => [by, given].concat(),
            _ if given.starts_with('/') => [by, "//", base.at, given].concat(),
            _ if given.starts_with('?') => [by, "//", base.at, whole, given].concat(),
            _ => [by, "//", base.at, dir, given].concat(),
        };
        let same = !given.is_empty() && !to.contains(#[cold] |c: char| c.is_whitespace() || c.is_control()) && parse_url(&to).is_ok_and(#[cold] |u| (u.tls, u.port) == (base.tls, base.port) && u.host.eq_ignore_ascii_case(base.host));
        if same {
            self.to = to;
        }
        same
    }
}

/// `whole` 照写的路径，`host` 是认它得来的那一截；空的是 `/`。[`parse_url`] 交回的去掉了末尾的 `/`，那是给模型服务接着往后写的，这里差一个 `/` 就是另一个地址。
#[cold]
pub fn path<'a>(whole: &'a str, host: &str) -> &'a str {
    let from = host.as_ptr() as usize - whole.as_ptr() as usize + host.len();
    let rest = &whole[from..];
    let path = &rest[..rest.find(['?', '#']).unwrap_or(rest.len())];
    if path.is_empty() { "/" } else { path }
}

#[cold]
fn watch(id: u32, conn: &Conn, lp: &mut Loop) {
    if conn.fd() >= 0 {
        lp.set(conn.fd(), POST | id, conn.interest());
    }
}

/// 能放进请求头的字。
#[cold]
pub fn fits(s: &str) -> bool {
    s.bytes().all(#[cold] |b| b == b'\t' || (b' '..=b'~').contains(&b))
}

/// 一条头 `名字: 值`，值照规范的 “Value Encoding”：放不进去的写成 base64。
#[lean]
pub fn header(name: &str, val: &str) -> String {
    let odd = !fits(val) || val.trim() != val || val.starts_with("=?base64?") && val.ends_with("?=");
    let mut code = Vec::new();
    if odd {
        fmt::base64(val.as_bytes(), &mut code);
    }
    let code = core::str::from_utf8(&code).unwrap_or("");
    if odd { [name, ": =?base64?", code, "?=\r\n"].concat() } else { [name, ": ", val, "\r\n"].concat() }
}

/// 参数格式 `schema` 里带着标记的几个参数：头的名字、从根上走到它的几个键。有一处不照规范写的，整件工具不要，交回为什么。
#[lean]
pub fn marks(schema: Raw) -> Result<Vec<(String, Vec<String>)>, String> {
    let mut all = Vec::new();
    walk(schema, Some(&mut Vec::new()), &mut all)?;
    for (i, a) in all.iter().enumerate() {
        if all[..i].iter().any(#[cold] |b| b.0.eq_ignore_ascii_case(&a.0)) {
            return Err(fill("% \"%\" is used twice", &[S(MARK), S(&a.0)]));
        }
    }
    Ok(all)
}

/// 走一层；`path` 是只经过 `properties` 走到这里的键，经过别的才到这里的没有。层数由 [`crate::base::json::valid`] 限着。
#[lean]
fn walk(node: Raw, mut path: Option<&mut Vec<String>>, all: &mut Vec<(String, Vec<String>)>) -> Result<(), String> {
    let mut bad = Ok(());
    if node.0.starts_with('[') {
        node.each(&mut #[cold] |v| if bad.is_ok() { bad = walk(v, None, all) });
        return bad;
    }
    if !node.is_object() {
        return Ok(());
    }
    if let Some(mark) = node.child(MARK) {
        let name = text(Some(mark));
        let named = !name.is_empty() && name.bytes().all(#[cold] |b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
        let plain = matches!(&*text(node.child("type")), "string" | "integer" | "boolean");
        match path.as_deref().filter(#[cold] |p| !p.is_empty() && named && plain) {
            Some(p) => all.push((name, p.clone())),
            None => return Err(fill("% % is not allowed here", &[S(MARK), S(mark.0)])),
        }
    }
    node.fields(&mut #[cold] |key, v| {
        // 里面写的是数据，不是格式。
        if bad.is_err() || matches!(key, MARK | "const" | "default" | "enum" | "examples") {
            return;
        }
        if key != "properties" || !v.is_object() {
            bad = walk(v, None, all);
            return;
        }
        v.fields(&mut #[cold] |key, v| {
            if bad.is_ok() {
                bad = match path.as_deref_mut() {
                    Some(p) => {
                        p.push(text(crate::base::json::root(&["\"", key, "\""].concat())));
                        let got = walk(v, Some(p), all);
                        p.pop();
                        got
                    }
                    None => walk(v, None, all),
                };
            }
        });
    });
    bad
}

/// 调用参数 `args` 里要抄进请求头的几格。没有给的、是 `null` 的不带。
#[lean]
pub fn mirror(schema: Raw, args: &str) -> String {
    let mut out = String::new();
    for (name, path) in marks(schema).unwrap_or_default() {
        let mut at = crate::base::json::root(args);
        for key in &path {
            at = at.and_then(#[cold] |v| {
                let mut found = None;
                if v.is_object() {
                    v.fields(&mut #[cold] |k, v| if found.is_none() && text(crate::base::json::root(&["\"", k, "\""].concat())) == *key { found = Some(v) });
                }
                found
            });
        }
        let val = match at {
            Some(v) if v.0.starts_with('"') => text(Some(v)),
            // `42.0` 也是整数。
            Some(v) if v.0 != "null" && !v.0.starts_with(['{', '[']) => v.0.split_once('.').filter(#[cold] |n| n.1.bytes().all(#[cold] |b| b == b'0')).map_or(v.0, #[cold] |n| n.0).into(),
            _ => continue,
        };
        out += &header(&["Mcp-Param-", &name].concat(), &val);
    }
    out
}
