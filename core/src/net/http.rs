//! 非阻塞的 HTTP/1.1 客户端状态机：`（域名先 Asking）→ Connecting → Sending → Head → Body → Done/Failed`。
//!
//! 请求体由调用方一段段流出来（[`BodySource`]），发送缓冲不随请求体变长；响应正文解出来一段就交给回调一段
//! （不认行、不攒着：一行多长是上面一层的事）。读缓冲由调用方借给 [`Conn::drive`]（多个连接共用一块）。连接和请求是两步（[`Conn::open`]、[`Conn::request`]）：
//! 一个请求完了，连接可以留着（[`Conn::rest`]），有下一个请求时再调 `request`。
//!
//! 套接字和 HTTP 之间可以夹一层（[`Layer`]）：TLS、代理的隧道。连 `http` 的没有这一层，也不碰它的代码。

use crate::base::split::lean;
use std::cell::Cell;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use super::dns::{Addrs, Lookup};
use super::trust::{Held, Trust};
use super::{proxy, tls};
use crate::base::ev;
use crate::base::{fmt, fsx, json, sys};

/// 请求体的来源：内容一段段给（长度在排请求头时已经报过）。
pub trait BodySource {
    /// 往 `buf` 后面接，接到它快满为止（不让它变长）；交回后面还有没有。还有而一点都没接的，这一次 [`Conn::drive`] 就到这里。
    /// `scratch` 是借给它读东西用的。
    fn fill(&mut self, scratch: &mut [u8], buf: &mut Vec<u8>) -> bool;
}

pub struct Url<'a> {
    /// 网址里写的主机和端口，原样写进 `Host`（IPv6 的带着方括号）。
    pub at: &'a str,
    pub host: &'a str,
    pub port: u16,
    pub tls: bool,
    pub path: &'a str,
    /// 查询，带着 `?`；没有的是空的。
    pub query: &'a str,
}

/// 拆 `http://host[:port][/path][?query]`（或者 `https://`），两头的空白、`#` 后面的不要。报错里不带网址：里面可能有口令。
pub fn parse_url(u: &str) -> Result<Url<'_>, &'static str> {
    let u = u.trim();
    let (scheme, rest) = fmt::find(u.as_bytes(), b"://").map_or_else(Default::default, |i| (&u[..i], &u[i + 3..]));
    let tls = is(scheme.as_bytes(), "https");
    if !tls && !is(scheme.as_bytes(), "http") {
        return Err("the url must start with http:// or https://");
    }
    let rest = &rest[..until(rest.as_bytes(), b"#")];
    let (rest, query) = rest.split_at(until(rest.as_bytes(), b"?"));
    let (at, path) = rest.split_at(until(rest.as_bytes(), b"/"));
    if at.contains('@') {
        return Err("the url must not contain a user name or password");
    }
    let (host, port) = match at.rfind(':') {
        Some(i) if !at.ends_with(']') => {
            let p = fmt::parse_u64(&at[i + 1..]).filter(|&p| p > 0 && p < 65536).ok_or("the port in the url must be an integer from 1 to 65535")?;
            (&at[..i], p as u16)
        }
        _ => (at, if tls { 443 } else { 80 }),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() {
        return Err("the url has no host name");
    }
    Ok(Url { at, host, port, tls, path: path.trim_end_matches('/'), query })
}

/// 夹在套接字和 HTTP 之间的一层。`send`、`recv` 的样子同 [`sys`] 的两个；交回负数、错误号是 [`sys::EPROTO`] 的，原因在 `why` 里。
pub trait Layer {
    /// 还没和对面说好的，先说好，`bytes` 等着。`bytes` 是空的，意思是把攒着没发完的发掉：都发掉了交回 0。
    fn send(&mut self, fd: sys::Fd, bytes: &[u8]) -> isize;
    fn recv(&mut self, fd: sys::Fd, buf: &mut [u8]) -> isize;
    /// 现在怎么样：[`WAITS`]、[`LEFT`]、[`BEGUN`]、[`SHAKES`] 拼起来。
    fn now(&self) -> u8;
    /// 为什么没成；再试是不是也没有用。
    fn why(&mut self) -> (String, bool);
}

/// 发送途中其实在等对面说话。
pub const WAITS: u8 = 1;
/// 收下的还没有都交出来，或者对面说过再见了：套接字不会为它们叫醒循环。
pub const LEFT: u8 = 2;
/// 已经开始和对面说了：不能换到另一条连接上接着说。
pub const BEGUN: u8 = 4;
/// 还没和对面说好。
pub const SHAKES: u8 = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// 域名还没解析出来，套接字也还没有（fd 是 -1）。
    Asking,
    /// 第一个字节发出去了才算连上：没连上就去发，系统说的是还在连（`EAGAIN`），或者为什么连不上。
    Connecting,
    Sending,
    Head,
    Body,
    Done,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Pending,
    Done,
    Failed,
}

enum Dec {
    Len(u64),
    UntilClose,
    /// 块长度那一行：已经读到的长度、是不是进了扩展（分号后面，不看）。
    ChunkSize(Option<u64>, bool),
    ChunkData(u64),
    ChunkEnd,
    /// 结尾的拖车行；值是当前这一行有没有内容。
    Trailer(bool),
}

/// 发送缓冲的目标大小。
const SEND: usize = 8 * 1024;

/// 发送缓冲里还放得下多少：至多 [`SEND`]。它要得多得多（[`sys::ALONE`]），写到的只有这么多。
pub fn room(out: &Vec<u8>) -> usize {
    out.capacity().min(SEND).saturating_sub(out.len())
}

const HEAD_MAX: usize = 64 * 1024;

pub struct Conn {
    fd: sys::Fd,
    st: State,
    /// 连的是谁，见 [`Url::at`]。
    at: String,
    out: Vec<u8>,
    sent: usize,
    more: bool,
    status: u16,
    dec: Dec,
    /// 先攒响应头（至多 [`HEAD_MAX`]）；不是 200 的回应接着攒正文的头 `err_max` 个字节当报错。
    line: Vec<u8>,
    err: String,
    /// 头一个连不上的地址是为什么（错误号，见 [`blame`]）；0 是还没有。
    first: i32,
    err_max: u32,
    /// 还没连上的时候：解析出来的、没试过的地址在这里。网址里写的是 IP 的没有。
    name: Option<Arc<Lookup>>,
    layer: Option<Box<dyn Layer>>,
    /// 加密的：系统信任哪些根证书，问好以前不握手。
    trust: Held,
    /// 经代理的：要带给代理的认证那一行（没有口令的是空的）。不经代理的没有。
    via: Option<String>,
    /// 这一次的回应收完以后，对面还接着听。正文后面多出来的不知道是什么，那样的也不能留。
    stays: bool,
    /// 用的是留下来的连接：发这个请求以前，对面确认收到过多少字节（系统说不出来的是 `None`）。新开的连接是最大的数。
    was: Option<u64>,
    /// 请求没有交完，对面就不收了。
    cut: bool,
    /// 收到的不是 HTTP 的样子（连接没断，是对面写错了）。
    pub broken: bool,
    /// 再试也没有用（证书不对、代理不让过、回应的 `x-should-retry` 是 `false`）。
    pub fatal: bool,
    /// 回应的 `x-should-retry` 是 `true`。
    pub again: bool,
    /// 回应的 `Retry-After-Ms`、`Retry-After`：对面要求过多少毫秒再来。写成日期的不认。
    pub after: Option<u64>,
    /// 非 200 的回应说的，分是哪一种错用（见 [`reason`]）。
    pub said: String,
    /// 要留下回应的哪一条头，和它的值（没有来的是空的）。
    pub want: Option<Box<(&'static str, String)>>,
}

impl Drop for Conn {
    fn drop(&mut self) {
        if self.layer.take().is_some() {
            tls::over();
        }
        if self.fd >= 0 {
            sys::close(self.fd);
        }
    }
}

/// `前缀: 系统的说法`。
#[lean]
fn os_err(prefix: &str, errno: i32) -> String {
    let mut s = String::from(prefix);
    s.push_str(": ");
    s.push_str(&fsx::strerror(errno));
    s
}

#[inline(never)]
fn put(out: &mut Vec<u8>, parts: &[&str]) {
    parts.iter().for_each(|p| out.extend_from_slice(p.as_bytes()));
}

/// 连不上：是连代理的时候，还是连模型服务的时候。
fn no_way(proxy: bool, errno: i32) -> String {
    os_err(if proxy { "cannot connect to the proxy" } else { "cannot connect to the provider" }, errno)
}

/// 记下一个地址为什么不行。只留头一个的：系统把去不了的排在最后（没有 IPv6 的机器上的 IPv6 地址），报它的会让人去查网络，
/// 其实是服务没开。这里只记错误号：后面的地址多半连得上，不用先写成一句话。
fn blame(why: &mut i32, errno: i32) {
    if *why == 0 {
        *why = errno;
    }
}

// 前面的地址去不了、接着试的是哪个：下次先试它，不然前面那个一直不回话的，每次都要从头等一遍。
thread_local!(static NEXT: Cell<Option<SocketAddr>> = const { Cell::new(None) });

#[lean]
fn favour(a: Option<SocketAddr>) {
    NEXT.set(a);
}

/// `addrs` 里有 [`NEXT`] 的，把它换到最前面。
#[lean]
fn first(addrs: &mut [SocketAddr]) {
    let Some(a) = NEXT.get() else { return };
    if let Some(k) = addrs.iter().position(|x| *x == a) {
        addrs.swap(0, k);
    }
}

/// 从 `addrs` 里往下试，到有一个开始连了为止；都不行的，原因在 `why` 里。
fn dial(addrs: &mut Addrs, why: &mut i32) -> Option<sys::Fd> {
    if NEXT.get().is_some() {
        first(addrs.as_mut_slice());
    }
    addrs.find_map(|a| {
        // 当场拒绝的不用记：连 `localhost` 的，`::1` 上多半没有人听，每次都是这样。
        if !matches!(*why, 0 | sys::ECONNREFUSED) {
            favour(Some(a));
        }
        sys::tcp_connect(&a).map_err(|errno| blame(why, errno)).ok()
    })
}

impl Conn {
    /// 开始非阻塞的连接，要经代理的连代理。主机不是 IP 的先解析：没有 fd 的时候等的是 [`ev::LANDED`]，来了调 [`Conn::drive`]。解析出来的地址照先后
    /// 一个一个试，一个连不上就换下一个，都不行才算没成；一个地址等多久由系统定。`threads` 是同时解析的至多几条线程。加密的，信任哪些根证书问
    /// `trust`，等它的时候同等解析。没成的交回为什么、再试是不是也没有用。
    #[optimize(size)]
    pub fn open(url: &Url, threads: u32, trust: Trust) -> Result<Box<Conn>, (String, bool)> {
        let trust = trust.ask(url.tls);
        let mut layer = None;
        if url.tls {
            tls::ready();
            layer = Some(tls::open(url.host, trust.clone())?);
            tls::over(); // 招呼写好了，连上了才发：拼请求、等连上的时候都不占着
        }
        let (mut host, mut port, mut via) = (url.host, url.port, None);
        let proxy = proxy::find(url)?;
        if let Some(p) = &proxy {
            (host, port) = (&p.host, p.port);
            layer = layer.map(|inner| p.tunnel(url, inner));
            via = Some(p.auth());
        }
        let (mut fd, mut st, mut name) = (-1, State::Asking, None);
        match host.parse::<IpAddr>() {
            Ok(ip) => {
                fd = sys::tcp_connect(&SocketAddr::new(ip, port)).map_err(|errno| (no_way(via.is_some(), errno), false))?;
                st = State::Connecting;
            }
            _ => name = Some(Lookup::new(host, port, threads)),
        }
        Ok(Box::new(Conn { fd, st, at: url.at.into(), out: Vec::new(), sent: 0, more: false, status: 0, dec: Dec::UntilClose, line: Vec::new(), err: String::new(), first: 0, err_max: 0, name, layer, trust, via, stays: false, was: Some(u64::MAX), cut: false, broken: false, fatal: false, again: false, after: None, said: String::new(), want: None }))
    }

    /// 这个请求说完了，连接能不能留给下一个。正文后面的收尾可能还没到，见 [`Conn::rested`]。
    pub fn rest(&self) -> bool {
        self.stays && self.status == 200 && matches!(self.st, State::Body | State::Done)
    }

    /// 留着的连接有了动静（正文的收尾到了、对面关了），或者要用它了：收下来。交回还能不能留、现在能不能用。
    pub fn rested(&mut self, scratch: &mut [u8]) -> (bool, bool) {
        if self.st == State::Body {
            let step = self.receive(scratch, &mut |_| ());
            return (step != Step::Failed && self.stays, step == Step::Done);
        }
        // 没有请求的时候对面不该说话：说了什么、关了，都不能再用。
        let quiet = self.st == State::Done && self.read(scratch) < 0 && fsx::errno() == sys::EAGAIN;
        (quiet, quiet)
    }

    /// 暂时没有事了：加密那一层的代码放掉，下一次用到时再载入（没有这一层的不动）。
    pub fn doze(&self) {
        if self.layer.is_some() {
            tls::over();
        }
    }

    /// 要连的还是它连着的那一个，中间也没有换过网络。
    pub fn fits(&self, url: &Url) -> bool {
        self.layer.is_some() == url.tls && self.at == url.at && sys::at_home(self.fd)
    }

    /// 请求发完了，在等回应、在收回应。
    pub fn asked(&self) -> bool {
        matches!(self.st, State::Head | State::Body)
    }

    /// 没成的这个请求，对面一定没有办过：用的是留下来的连接，对面其实早就关了。请求没有交完的，它办不了；交完了的，看它的系统
    /// 有没有确认收到过哪怕一个字节，说不准的不算。换一条新的连接再发一次，不会办两遍。
    #[cold]
    pub fn unseen(&self) -> bool {
        let reused = self.was != Some(u64::MAX);
        reused && self.status == 0 && self.line.is_empty() && !self.broken && (self.cut || sys::unmoved(self.fd, self.was))
    }

    /// 试解析出来的下一个地址。没有了的报头一个的原因；一个都没有过的是解析不出来。
    fn next(&mut self) -> Step {
        let Some(name) = &self.name else { return self.fail(&no_way(self.via.is_some(), self.first)) };
        let mut found = name.found();
        let Some(addrs) = &mut *found else { return Step::Pending };
        let Some(fd) = dial(addrs, &mut self.first) else {
            drop(found);
            return self.nowhere();
        };
        if self.fd < 0 {
            self.fd = fd;
        } else {
            sys::renew(self.fd, fd);
        }
        self.st = State::Connecting;
        Step::Pending
    }

    /// 排一个请求的头；正文有 `len` 个字节，在 [`Conn::drive`] 里从 `body` 流出来，没有正文的是 GET。`headers` 是别的几条头，每一条以 `\r\n` 收尾。
    /// 报错的回应最多留 `err_max` 个字节的正文。
    pub fn request(&mut self, path: &str, headers: &str, len: u64, err_max: u32) {
        if !matches!(self.st, State::Asking | State::Connecting) {
            (self.st, self.was) = (State::Sending, sys::acked(self.fd));
        }
        let o = &mut self.out;
        o.clear();
        o.reserve(sys::ALONE);
        // 明文的请求整个交给代理，网址要写全；加密的在隧道里走（[`proxy::Proxy::tunnel`]），代理看不见。
        let auth = self.via.as_deref().filter(|_| self.layer.is_none());
        let whole = if auth.is_some() { ["http://", &self.at] } else { [""; 2] };
        put(o, &[if len > 0 { "POST " } else { "GET " }, whole[0], whole[1], path, " HTTP/1.1\r\nHost: ", &self.at, "\r\n", auth.unwrap_or(""), headers]);
        if len > 0 {
            put(o, &["Content-Length: "]);
            fmt::u64(len, o);
            put(o, &["\r\n"]);
        }
        put(o, &["\r\n"]);
        self.sent = 0;
        self.more = len > 0;
        self.status = 0;
        self.line.clear();
        self.err.clear();
        (self.broken, self.fatal, self.again, self.after, self.err_max) = (false, false, false, None, err_max);
    }

    /// 要等的描述符。没有的是负数：等着解析，或者连接在连、信任哪些证书还没有问好。
    pub fn fd(&self) -> sys::Fd {
        if self.trust.waits() { -1 } else { self.fd }
    }

    /// 事件循环该替它等什么。
    pub fn interest(&self) -> u8 {
        match self.st {
            State::Connecting | State::Sending if self.now() & WAITS != 0 => ev::READ,
            State::Connecting | State::Sending => ev::WRITE,
            State::Head | State::Body => ev::READ,
            State::Asking | State::Done | State::Failed => 0,
        }
    }

    fn now(&self) -> u8 {
        self.layer.as_ref().map_or(0, |l| l.now())
    }

    fn read(&mut self, buf: &mut [u8]) -> isize {
        match &mut self.layer {
            None => sys::recv(self.fd, buf),
            Some(l) => l.recv(self.fd, buf),
        }
    }

    /// 响应的状态码（还没读到头时是 0）。
    pub fn status(&self) -> u16 {
        self.status
    }

    /// 失败的原因；非 200 时带正文里给人看的那一句。
    pub fn error(&self) -> &str {
        &self.err
    }

    /// 非 200 的回应的正文，至多 [`Conn::request`] 的 `err_max` 个字节。
    #[cold]
    pub fn raw(&self) -> &[u8] {
        &self.line
    }

    fn fail(&mut self, why: &str) -> Step {
        if self.err.is_empty() {
            self.err.push_str(why);
        }
        self.st = State::Failed;
        Step::Failed
    }

    /// 地址都试完了；一个都没有过的，是解析不出来。
    #[lean]
    fn nowhere(&mut self) -> Step {
        favour(None);
        let why = match self.first {
            0 => String::from("cannot resolve ") + self.name.as_ref().map_or("", |n| &n.host),
            e => no_way(self.via.is_some(), e),
        };
        self.fail(&why)
    }

    /// 中间那一层说不行。
    #[cold]
    fn refused(&mut self) -> Step {
        if let Some(l) = &mut self.layer {
            (self.err, self.fatal) = l.why();
        }
        self.broken = true;
        self.fail("")
    }

    /// fd 就绪时调，不阻塞：请求能发多少发多少，回应一次只读一块。`scratch` 是借来的读缓冲；200 的回应的正文解出来一段
    /// 交给 `on_data` 一段（每段不超过 `scratch` 那么长）。
    pub fn drive(&mut self, scratch: &mut [u8], body: &mut dyn BodySource, on_data: &mut dyn FnMut(&[u8])) -> Step {
        #[cfg(any(target_os = "macos", test))]
        if let Err((why, fatal)) = self.trust.look() {
            self.fatal = fatal;
            return self.fail(why);
        }
        loop {
            match self.st {
                State::Done => return Step::Done,
                State::Failed => return Step::Failed,
                State::Asking => return self.next(),
                #[cfg(any(target_os = "macos", test))]
                State::Connecting if self.trust.waits() => return Step::Pending,
                State::Connecting | State::Sending => {
                    if self.sent == self.out.len() {
                        self.out.clear();
                        self.sent = 0;
                    }
                    // 加密的先说好再填：压缩过的会话，生成正文要用少用的那段代码，不和握手的叠在一起占着。
                    let shakes = self.now() & SHAKES != 0;
                    // 缓冲里剩得不多就接着填（请求头和正文的第一段因此一起发）。
                    if !shakes && self.sent == 0 && self.more && self.out.len() < SEND / 2 {
                        self.more = body.fill(scratch, &mut self.out);
                    }
                    let over = self.out.is_empty();
                    if over && self.more {
                        return Step::Pending;
                    }
                    let n = match &mut self.layer {
                        None if over => 0,
                        None => sys::send(self.fd, &self.out[self.sent..]),
                        Some(l) => l.send(self.fd, if shakes { &[] } else { &self.out[self.sent..] }),
                    };
                    if n < 0 {
                        match fsx::errno() {
                            sys::EAGAIN => return Step::Pending,
                            sys::EINTR => continue,
                            sys::EPROTO if self.layer.is_some() => return self.refused(),
                            e if self.now() & BEGUN != 0 && self.st == State::Connecting => return self.fail(&no_way(false, e)),
                            e if self.st == State::Connecting => {
                                // 一个字节都没发出去，换一个地址不会让谁收到两遍；排着的那一段原样留给它。
                                blame(&mut self.first, e);
                                return self.next();
                            }
                            e => {
                                // 对面不收了。它多半先回了一句为什么（请求太大之类）才关的：记下这个错，去读回应，
                                // 读得到就报它说的，读不到报这个。
                                (self.err, self.cut) = (os_err("cannot send the request", e), true);
                                self.out = Vec::new();
                                self.st = State::Head;
                                continue;
                            }
                        }
                    }
                    if over {
                        // 发完了：发送缓冲不留着。
                        self.out = Vec::new();
                        self.st = State::Head;
                        // 先回一趟循环：生成正文用过的少用的代码在那里放掉，不和解开回应的叠在一起；回应也多半还没有来。中间那一层已经解开了的，循环看不见，接着读。
                        if self.now() & LEFT == 0 {
                            return Step::Pending;
                        }
                        continue;
                    }
                    if self.st == State::Connecting {
                        (self.st, self.name) = (State::Sending, None);
                    }
                    self.sent += n as usize;
                }
                State::Head | State::Body => return self.receive(scratch, on_data),
            }
        }
    }

    /// 收一块回应。
    fn receive(&mut self, scratch: &mut [u8], on_data: &mut dyn FnMut(&[u8])) -> Step {
        loop {
            let n = self.read(scratch);
            if n < 0 {
                match fsx::errno() {
                    sys::EAGAIN => return Step::Pending,
                    sys::EINTR => continue,
                    sys::EPROTO if self.layer.is_some() => return self.refused(),
                    e => return self.fail(&os_err("cannot receive the reply", e)),
                }
            }
            if n == 0 {
                self.stays = false;
                return self.eof();
            }
            let data = &scratch[..n as usize];
            let done = if self.st == State::Head { self.feed_head(data, on_data) } else { self.feed_body(data, on_data) };
            match done {
                Err(why) => {
                    self.broken = true;
                    return self.fail(why);
                }
                Ok(true) => return self.finish(),
                // 没读完的下一轮再读（还可读，循环会再叫）：对面写得快、或者停了一阵攒下几 MB 的时候，一口气读到空为止
                // 就回不去事件循环，按键没有回显，界面也来不及把收下的字排掉。平常一次来一点，正好少一次读空的调用。
                // 中间那一层里还留着的（至多一条 TLS 记录，16 kB）循环看不见，接着交完。
                Ok(false) if self.now() & LEFT == 0 => return Step::Pending,
                Ok(false) => {}
            }
        }
    }

    fn eof(&mut self) -> Step {
        if self.st == State::Head {
            return self.fail("connection closed before the response");
        }
        if matches!(self.dec, Dec::UntilClose) || self.status != 200 {
            return self.finish();
        }
        self.fail("connection closed in the middle of the response")
    }

    fn finish(&mut self) -> Step {
        // 回应收全了：发送途中记下的错不算数了。
        self.err.clear();
        if self.status == 200 {
            self.st = State::Done;
            return Step::Done;
        }
        self.told()
    }

    /// 回应收全了，状态码说没成：对面是怎么说的。
    #[lean]
    fn told(&mut self) -> Step {
        let (mut s, mut why) = (String::from("HTTP "), String::new());
        fmt::num(self.status as u64, &mut s);
        reason(b"", &self.line, &mut why, &mut self.said);
        if !why.is_empty() {
            s.push_str(": ");
            s.push_str(&why);
        }
        self.fail(&s)
    }

    #[inline(never)]
    fn feed_head(&mut self, data: &[u8], on_data: &mut dyn FnMut(&[u8])) -> Result<bool, &'static str> {
        let from = self.line.len().saturating_sub(3);
        self.line.extend_from_slice(data);
        let Some(p) = self.line[from..].windows(4).position(|w| w == b"\r\n\r\n") else {
            if self.line.len() > HEAD_MAX {
                return Err("the provider's response header is too large");
            }
            return Ok(false);
        };
        let end = from + p;
        let head = core::mem::take(&mut self.line);
        let mut lines = head[..end].split(|&c| c == b'\n');
        let first = lines.next().unwrap_or(b"");
        // `HTTP/1.1 200 OK`
        let code = first.get(9..12).and_then(|c| core::str::from_utf8(c).ok()).and_then(fmt::parse_u64);
        let Some(code) = code.filter(|_| first.starts_with(b"HTTP/1.")) else {
            return Err("the provider's response is not HTTP");
        };
        self.status = code as u16;
        self.dec = Dec::UntilClose;
        self.stays = first.starts_with(b"HTTP/1.1");
        for l in lines {
            let Some(colon) = l.iter().position(|&c| c == b':') else { continue };
            let (name, value) = (&l[..colon], trim_ascii(&l[colon + 1..]));
            if is(name, "transfer-encoding") {
                if value.windows(7).any(|w| w.eq_ignore_ascii_case(b"chunked")) {
                    self.dec = Dec::ChunkSize(None, false);
                }
            } else if is(name, "content-length") && !matches!(self.dec, Dec::ChunkSize(..)) {
                let n = core::str::from_utf8(value).ok().and_then(fmt::parse_u64).ok_or("the provider's response has a bad Content-Length")?;
                self.dec = Dec::Len(n);
            } else if is(name, "connection") {
                self.stays &= !is(value, "close");
            } else if code != 200 || self.want.is_some() {
                self.hint(name, value);
            }
        }
        self.stays &= !matches!(self.dec, Dec::UntilClose);
        self.st = State::Body;
        if matches!(self.dec, Dec::Len(0)) {
            return Ok(true);
        }
        self.feed_body(&head[end + 4..], on_data)
    }

    /// 没成的回应才看的几条头：过多久再来、还要不要再来、搬去了哪里；和点名要留下的一条（[`Conn::want`]）。
    #[lean]
    fn hint(&mut self, name: &[u8], value: &[u8]) {
        if let Some(w) = self.want.as_deref_mut().filter(#[cold] |w| is(name, w.0)) {
            w.1 = String::from_utf8_lossy(value).into();
        }
        if is(name, "retry-after-ms") {
            self.after = fmt::span(value, 1).or(self.after);
        } else if is(name, "retry-after") {
            self.after = self.after.or(fmt::span(value, 1000));
        } else if is(name, "x-should-retry") {
            (self.fatal, self.again) = (is(value, "false"), is(value, "true"));
        } else if is(name, "location") && self.status / 100 == 3 {
            // 不跟过去，告诉人去了哪里，代替正文（里面常常也有这个地址）。`?`、`#` 后面的不印，有 `@` 的整个不印：里面可能有口令。
            self.err_max = 0;
            if !value.contains(&b'@') {
                self.line = b"redirected to ".to_vec();
                self.line.extend_from_slice(&value[..until(value, b"?#")]);
            }
        }
    }

    /// 解一段正文；交回正文是不是到头了。
    fn feed_body(&mut self, mut data: &[u8], on_data: &mut dyn FnMut(&[u8])) -> Result<bool, &'static str> {
        while !data.is_empty() {
            match self.dec {
                Dec::UntilClose => {
                    self.sink(data, on_data);
                    return Ok(false);
                }
                Dec::Len(rem) | Dec::ChunkData(rem) => {
                    let take = (rem.min(data.len() as u64)) as usize;
                    self.sink(&data[..take], on_data);
                    data = &data[take..];
                    let left = rem - take as u64;
                    self.dec = match self.dec {
                        Dec::Len(_) if left == 0 => {
                            self.stays &= data.is_empty();
                            return Ok(true);
                        }
                        Dec::Len(_) => Dec::Len(left),
                        _ if left == 0 => Dec::ChunkEnd,
                        _ => Dec::ChunkData(left),
                    };
                }
                Dec::ChunkSize(mut n, mut ext) => {
                    let mut i = 0;
                    let mut end = false;
                    while i < data.len() {
                        let c = data[i];
                        i += 1;
                        if c == b'\n' {
                            end = true;
                            break;
                        }
                        // 长度是十六进制数，后面可以跟着分号起头的扩展（不看）；别的都是坏的，不当成 0（那是「正文完了」）。
                        match (c as char).to_digit(16) {
                            _ if ext || matches!(c, b'\r' | b' ' | b'\t') => {}
                            Some(d) => n = Some(n.unwrap_or(0).checked_mul(16).and_then(|n| n.checked_add(d as u64)).ok_or("the provider's response has a bad chunk size")?),
                            None if c == b';' => ext = true,
                            None => return Err("the provider's response has a bad chunk size"),
                        }
                    }
                    data = &data[i..];
                    self.dec = match (end, n) {
                        (false, _) => Dec::ChunkSize(n, ext),
                        (true, None) => return Err("the provider's response has a bad chunk size"),
                        (true, Some(0)) => Dec::Trailer(false),
                        (true, Some(n)) => Dec::ChunkData(n),
                    };
                }
                Dec::ChunkEnd => {
                    match data.iter().position(|&c| c == b'\n') {
                        Some(p) => {
                            data = &data[p + 1..];
                            self.dec = Dec::ChunkSize(None, false);
                        }
                        None => data = &[],
                    }
                }
                Dec::Trailer(mut some) => {
                    let mut i = 0;
                    while i < data.len() {
                        let c = data[i];
                        i += 1;
                        if c == b'\n' {
                            if !some {
                                self.stays &= i == data.len();
                                return Ok(true);
                            }
                            some = false;
                        } else if c != b'\r' {
                            some = true;
                        }
                    }
                    data = &[];
                    self.dec = Dec::Trailer(some);
                }
            }
        }
        Ok(false)
    }

    /// 解出来的一段正文：200 的交出去，别的把开头一段留作报错。
    fn sink(&mut self, data: &[u8], on_data: &mut dyn FnMut(&[u8])) {
        if self.status == 200 {
            return on_data(data);
        }
        fmt::keep(&mut self.line, data, self.err_max as usize);
    }
}

/// 报错的正文里给人看的那一句接到 `out` 后面，交回它带的 `code`（是数字的；没有的是 0）、找没找到。依次认 `error` 里的 `message`、是字符串的
/// `error`、`message`（`msg`）、`detail`，套在里面、数组里的也认，外面的先算；都没有的用原文。转述别家的（`metadata.raw`），别家那一句
/// 接在后面。网页只要标题。JSON 可能只有开头的一截（见 [`Conn::request`] 的 `err_max`），读到哪算哪。`head` 是 `raw` 前面已经读掉了的，
/// 不算在原文里。
///
/// `said` 后面接上分是哪一种错用的：各层的 `code`、`type`、`error_code`，和给人看的那一句。整份 JSON 都没说哪里错了的，里面可能是人、模型写的字，不算。
#[lean]
pub fn reason(head: &[u8], raw: &[u8], out: &mut String, said: &mut String) -> (u16, bool) {
    let page = raw.trim_ascii_start().starts_with(b"<") && fmt::find(raw, b"<html").is_some();
    let (at, mut best, mut code, mut inner) = (out.len(), usize::MAX, 0, String::new());
    let mut look = #[cold] |w: &json::Walk, ev: json::Ev| {
        let d = w.depth() as usize;
        let key = |d: usize| if (1..5).contains(&d) && w.in_object(d) { w.key(d) } else { "" };
        let up = key(d.wrapping_sub(1));
        if let ("code" | "type" | "error_code", json::Ev::Str(s)) = (key(d), &ev) {
            said.push_str(s);
            said.push(' ');
        }
        match (key(d), ev) {
            ("raw", json::Ev::Str(s)) if up == "metadata" => json::unescape(s, &mut inner),
            ("code", json::Ev::Str(n) | json::Ev::Scalar(n)) if code == 0 && (d == 1 || up == "error") => code = fmt::parse_u64(n).map_or(0, |n| n.min(999) as u16),
            (k, json::Ev::Str(s)) if !s.trim().is_empty() => {
                let rank = match k {
                    "message" if up == "error" => 4 * d - 8,
                    "error" => 4 * d - 3,
                    "message" | "msg" => 4 * d - 2,
                    "detail" => 4 * d - 1,
                    _ => return,
                };
                if rank < best {
                    best = rank;
                    out.truncate(at);
                    json::unescape(s, out);
                }
            }
            _ => {}
        }
    };
    let mut w = json::Walk::default();
    w.feed(head, false, &mut look);
    w.feed(if page { b"" } else { raw }, true, &mut look);
    if best == usize::MAX {
        out.push_str(String::from_utf8_lossy(if page { title(raw) } else { raw }).trim());
    } else if !inner.trim().is_empty() {
        out.push_str(": ");
        reason(b"", inner.as_bytes(), out, said);
    }
    if best != usize::MAX || !matches!(raw.trim_ascii_start(), [b'{' | b'[', ..]) {
        said.push_str(&out[at..]);
    }
    (code, page || best != usize::MAX)
}

/// 网页的标题；没有的是空的。
fn title(page: &[u8]) -> &[u8] {
    let Some(from) = fmt::find(page, b"<title").and_then(|i| Some(i + fmt::find(&page[i..], b">")? + 1)) else { return b"" };
    let text = &page[from..];
    &text[..fmt::find(text, b"</").unwrap_or(text.len())]
}

/// 不分大小写，是不是这个词。
#[inline(never)]
fn is(s: &[u8], word: &str) -> bool {
    s.len() == word.len() && fmt::find(s, word.as_bytes()).is_some()
}

/// 这几个字节里头一个出现在哪里；没有的是末尾。
fn until(s: &[u8], stop: &[u8]) -> usize {
    s.iter().position(|c| stop.contains(c)).unwrap_or(s.len())
}

fn trim_ascii(mut s: &[u8]) -> &[u8] {
    while let [b' ' | b'\t' | b'\r', rest @ ..] = s {
        s = rest;
    }
    while let [rest @ .., b' ' | b'\t' | b'\r'] = s {
        s = rest;
    }
    s
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
