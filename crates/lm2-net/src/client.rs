//! 客户端：建连接（直连、经代理、CONNECT 隧道、TLS），写请求，读回应的头，管空着的连接。

use std::io::{self, BufWriter, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rustls::pki_types::ServerName;
use rustls::{ClientConnection, StreamOwned};

use crate::cancel::lock;
use crate::conn::{BUF, Conn, Io, Until, classify, is_token, read_head};
use crate::dial::connect;
use crate::proxy::Proxy;
use crate::response::framing;
use crate::url::authority;
use crate::{Cancel, Error, Proxies, Request, Response};

/// 整个客户端最多留几条空着的连接（每个主机一条）。
const MAX_IDLE: usize = 4;

/// 空着的连接：哪个主机的、连接本身。走不走代理由主机定，所以主机就够分。
pub(crate) type Pool = Mutex<Vec<(Key, Conn)>>;

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Key {
    https: bool,
    host: String,
    port: u16,
}

/// 读完了的连接放回池子；缓冲里还有多的字节的（对方多发了）不放。
pub(crate) fn put_back(pool: &Pool, key: Key, mut conn: Conn) {
    if conn.pos != conn.end {
        return;
    }
    conn.idle();
    let mut idle = lock(pool);
    idle.retain(|(k, _)| *k != key);
    if idle.len() >= MAX_IDLE {
        idle.remove(0);
    }
    idle.push((key, conn));
}

/// 造 TLS 配置的一方（[`Client::later`]）：第一次真要连 HTTPS 时才调。
type Load = Box<dyn Fn() -> Result<Arc<rustls::ClientConfig>, String> + Send + Sync>;

/// 客户端的 TLS 配置：建的时候就给了的，或者第一次连 HTTPS 时才造的（造成了留着，没造成的下次再造）。
enum Tls {
    Ready(Arc<rustls::ClientConfig>),
    Later(Load, Mutex<Option<Arc<rustls::ClientConfig>>>),
}

/// ALPN 换成 `http/1.1`（本来就是的原样）。
fn http11(tls: Arc<rustls::ClientConfig>) -> Arc<rustls::ClientConfig> {
    if tls.alpn_protocols == [b"http/1.1"] {
        tls
    } else {
        let mut config = (*tls).clone();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Arc::new(config)
    }
}

/// 客户端：拿着 TLS 的配置、代理、超时和空着的连接。可以在线程之间共用（`&Client` 就能发请求）。
pub struct Client {
    tls: Tls,
    proxies: Proxies,
    connect: Option<Duration>,
    read: Option<Duration>,
    pool: Arc<Pool>,
}

impl Client {
    /// `tls` 由调用的一方建（信哪些根证书由它定），这里会把 ALPN 换成 `http/1.1`。
    pub fn new(tls: Arc<rustls::ClientConfig>, proxies: Proxies) -> Client {
        Client::with(Tls::Ready(http11(tls)), proxies)
    }

    /// 同 [`Client::new`]，TLS 的配置第一次真要连 HTTPS 时才调 `load` 造（连 HTTP 明文的不读根证书、不留着，2026-12-04 帮手
    /// 一百三十九）。造不成的这一次连接报 [`Error::Tls`]（`load` 交回的原话），下一次连 HTTPS 再造。
    pub fn later(
        load: impl Fn() -> Result<Arc<rustls::ClientConfig>, String> + Send + Sync + 'static,
        proxies: Proxies,
    ) -> Client {
        Client::with(Tls::Later(Box::new(load), Mutex::new(None)), proxies)
    }

    fn with(tls: Tls, proxies: Proxies) -> Client {
        Client {
            tls,
            proxies,
            connect: Some(Duration::from_secs(30)),
            read: Some(Duration::from_secs(300)),
            pool: Arc::default(),
        }
    }

    /// 连 HTTPS 用的配置：[`Client::later`] 的头一次在这里造。
    fn tls(&self) -> Result<Arc<rustls::ClientConfig>, Error> {
        match &self.tls {
            Tls::Ready(config) => Ok(Arc::clone(config)),
            Tls::Later(load, made) => {
                let mut made = lock(made);
                if let Some(config) = made.as_ref() {
                    return Ok(Arc::clone(config));
                }
                let config = http11(load().map_err(Error::Tls)?);
                *made = Some(Arc::clone(&config));
                Ok(config)
            }
        }
    }

    /// 建一条连接最多等多久（TCP 连接每个地址各算一次；代理的 CONNECT、TLS 握手每次读也照它）。0 是不限。
    pub fn connect_timeout(mut self, timeout: Duration) -> Client {
        self.connect = Some(timeout).filter(|t| !t.is_zero());
        self
    }

    /// 两次读到字节之间最多等多久（写也照它）。0 是不限。
    pub fn read_timeout(mut self, timeout: Duration) -> Client {
        self.read = Some(timeout).filter(|t| !t.is_zero());
        self
    }

    /// 发一次请求，读到回应的头为止。正文在交回的 [`Response`] 上读。状态码不是 2xx 也交回 `Ok`，由调用的一方看。
    pub fn send(&self, request: Request<'_>, cancel: &Cancel) -> Result<Response, Error> {
        self.send_until(request, cancel, None)
    }

    /// 同 [`Client::send`]，读回应的头、正文最晚读到 `until` 说的时候（[`Until`]，没有的照读时限）。
    pub fn send_until(
        &self,
        mut request: Request<'_>,
        cancel: &Cancel,
        until: Option<Until>,
    ) -> Result<Response, Error> {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        check(&request)?;
        let url = request.url;
        let via = self.proxies.pick(url)?;
        let len = match request.body.as_deref_mut() {
            Some(body) => Some(body.len().map_err(Error::Io)?),
            None => None,
        };
        let key = Key {
            https: url.https,
            host: url.host.clone(),
            port: url.port,
        };
        let mut reuse = true;
        loop {
            let idle = if reuse { self.take(&key) } else { None };
            let reused = idle.is_some();
            let (mut conn, token) = match idle {
                Some(conn) => {
                    let token = cancel.arm(conn.io.tcp())?;
                    (conn, token)
                }
                None => self.open(&request, via, cancel)?,
            };
            conn.until = until.clone();
            let sent =
                write_request(&mut conn, &mut request, len, via).map_err(|e| classify(e, cancel));
            let written = sent.is_ok();
            match sent.and_then(|()| read_head(&mut conn, cancel)) {
                Ok(head) => {
                    let head_only = request.method.eq_ignore_ascii_case("HEAD");
                    let (state, keep) = match framing(&head, head_only) {
                        Ok(framing) => framing,
                        Err(e) => {
                            cancel.disarm(token);
                            return Err(e);
                        }
                    };
                    let home = (Arc::clone(&self.pool), key);
                    return Ok(Response::new(
                        head,
                        conn,
                        state,
                        keep,
                        cancel.clone(),
                        token,
                        home,
                    ));
                }
                Err(e) => {
                    cancel.disarm(token);
                    // 空着的连接对方已经关了、请求还没写完：对方没收全，换一条新连接重发一次。请求写完以后才断的不重发（清单乙 3：
                    // 对方可能已经收下、开始算了，再发一遍可能计两遍费），照出错交给调的一方（回合那一层有自己的重试和提示）。
                    // 放久了被关掉的连接在拿出来时就认出来扔掉了（[`Conn::alive`]）。
                    if reused && !written && stale(&e) {
                        reuse = false;
                        continue;
                    }
                    return Err(e);
                }
            }
        }
    }

    fn take(&self, key: &Key) -> Option<Conn> {
        let mut idle = lock(&self.pool);
        let at = idle.iter().position(|(k, _)| k == key)?;
        let (_, mut conn) = idle.remove(at);
        drop(idle);
        // 对方已经关了的不用（清单乙 3）：扔掉，换一条新的。
        if !conn.alive() {
            return None;
        }
        conn.wake();
        // 上一次照 [`Until`] 改过读时限的，换回客户端的。
        timeouts(conn.io.tcp(), self.read).ok()?;
        Some(conn)
    }

    /// 建一条新连接，交回它和取消用的记号。
    fn open(
        &self,
        request: &Request<'_>,
        via: Option<&Proxy>,
        cancel: &Cancel,
    ) -> Result<(Conn, u64), Error> {
        let url = request.url;
        let (host, port) = via.map_or((url.host.as_str(), url.port), |p| (p.host.as_str(), p.port));
        let tcp = connect(host, port, self.connect, cancel)?;
        let token = cancel.arm(&tcp)?;
        match self.setup(tcp, request, via, cancel) {
            Ok(conn) => Ok((conn, token)),
            Err(e) => {
                cancel.disarm(token);
                Err(e)
            }
        }
    }

    /// 连上以后：限时、CONNECT、TLS 握手。握手时读写照连接的时限，握完换成读的时限。
    fn setup(
        &self,
        tcp: TcpStream,
        request: &Request<'_>,
        via: Option<&Proxy>,
        cancel: &Cancel,
    ) -> Result<Conn, Error> {
        let url = request.url;
        tcp.set_nodelay(true).map_err(Error::Io)?;
        timeouts(&tcp, self.connect)?;
        let mut conn = Conn::new(Io::Plain(tcp));
        if url.https {
            if let Some(proxy) = via {
                tunnel(&mut conn, request, proxy, cancel)?;
            }
            let Conn {
                io: Io::Plain(tcp),
                buf,
                ..
            } = conn
            else {
                return Err(Error::Protocol("连接已经是 TLS 的"));
            };
            let name = ServerName::try_from(url.host.clone())
                .map_err(|_| Error::Tls("主机名不能拿来验证书".into()))?;
            let tls =
                ClientConnection::new(self.tls()?, name).map_err(|e| Error::Tls(e.to_string()))?;
            let mut stream = StreamOwned::new(tls, tcp);
            while stream.conn.is_handshaking() {
                stream
                    .conn
                    .complete_io(&mut stream.sock)
                    .map_err(|e| classify(e, cancel))?;
            }
            conn = Conn::with_buf(Io::Tls(Box::new(stream)), buf);
        }
        timeouts(conn.io.tcp(), self.read)?;
        Ok(conn)
    }
}

fn timeouts(tcp: &TcpStream, timeout: Option<Duration>) -> Result<(), Error> {
    tcp.set_read_timeout(timeout)
        .and_then(|()| tcp.set_write_timeout(timeout))
        .map_err(Error::Io)
}

/// 经代理开一条到目标的隧道（`CONNECT`）。
fn tunnel(
    conn: &mut Conn,
    request: &Request<'_>,
    proxy: &Proxy,
    cancel: &Cancel,
) -> Result<(), Error> {
    let target = authority(&request.url.host, request.url.port, None);
    let mut head = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some(auth) = &proxy.auth {
        head.push_str("Proxy-Authorization: ");
        head.push_str(auth);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    conn.io
        .write_all(head.as_bytes())
        .map_err(|e| classify(e, cancel))?;
    let answer = read_head(conn, cancel)?;
    match answer.status {
        200..=299 if conn.pos == conn.end => Ok(()),
        200..=299 => Err(Error::Protocol("代理在 CONNECT 的回应后面多发了字节")),
        407 => Err(Error::Connect(format!(
            "代理要认证（407），没让 CONNECT {target}"
        ))),
        status => Err(Error::Connect(format!(
            "代理没让 CONNECT {target}（{status}）"
        ))),
    }
}

/// 发请求之前查一遍：方法、头的名字是 token，头的值、路径里没有换行这类控制字（防头注入）。错里不带头的值。
fn check(request: &Request<'_>) -> Result<(), Error> {
    if request.method.is_empty() || !request.method.bytes().all(is_token) {
        return Err(Error::Request("方法不对"));
    }
    if !request.url.path.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Error::Request("路径里有空白或者控制字"));
    }
    for (name, value) in request.headers {
        if name.is_empty() || !name.bytes().all(is_token) {
            return Err(Error::Request("头的名字不对"));
        }
        if value.bytes().any(|b| matches!(b, b'\r' | b'\n' | 0)) {
            return Err(Error::Request("头的值里有换行或者空字"));
        }
    }
    Ok(())
}

/// 空着的连接被对方关掉的样子。
fn stale(e: &Error) -> bool {
    use io::ErrorKind::*;
    matches!(e, Error::Io(e) if matches!(e.kind(), UnexpectedEof | ConnectionReset | ConnectionAborted | BrokenPipe | NotConnected))
}

/// 客户端自己定的头，调用的一方给了的不写。
fn ours(name: &str) -> bool {
    ["host", "content-length", "transfer-encoding", "connection"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
}

/// 写请求：头和正文过一块固定大小的写缓冲。
fn write_request(
    conn: &mut Conn,
    request: &mut Request<'_>,
    len: Option<u64>,
    via: Option<&Proxy>,
) -> io::Result<()> {
    let url = request.url;
    let host = url.host_header();
    // 明文的目标经代理：请求行写绝对网址，带上代理的认证。
    let proxied = via.filter(|_| !url.https);
    let mut out = BufWriter::with_capacity(BUF, &mut conn.io);
    out.write_all(request.method.as_bytes())?;
    out.write_all(b" ")?;
    if proxied.is_some() {
        out.write_all(b"http://")?;
        out.write_all(host.as_bytes())?;
    }
    out.write_all(url.path.as_bytes())?;
    out.write_all(b" HTTP/1.1\r\nHost: ")?;
    out.write_all(host.as_bytes())?;
    out.write_all(b"\r\n")?;
    if let Some(auth) = proxied.and_then(|p| p.auth.as_deref()) {
        out.write_all(b"Proxy-Authorization: ")?;
        out.write_all(auth.as_bytes())?;
        out.write_all(b"\r\n")?;
    }
    for (name, value) in request.headers.iter().filter(|(name, _)| !ours(name)) {
        out.write_all(name.as_bytes())?;
        out.write_all(b": ")?;
        out.write_all(value.as_bytes())?;
        out.write_all(b"\r\n")?;
    }
    let wants_len = ["POST", "PUT", "PATCH"]
        .iter()
        .any(|m| request.method.eq_ignore_ascii_case(m));
    match len {
        Some(n) => write!(out, "Content-Length: {n}\r\n")?,
        None if wants_len => out.write_all(b"Content-Length: 0\r\n")?,
        None => {}
    }
    out.write_all(b"\r\n")?;
    if let (Some(body), Some(len)) = (request.body.as_deref_mut(), len) {
        let mut counted = Counted {
            out: &mut out,
            n: 0,
        };
        body.write_to(&mut counted)?;
        if counted.n != len {
            return Err(io::Error::other(Error::Request(
                "正文写出的长度和先报的不一样",
            )));
        }
    }
    out.flush()
}

/// 数写了多少字节。
struct Counted<'a> {
    out: &'a mut dyn Write,
    n: u64,
}

impl Write for Counted<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.out.write(buf)?;
        self.n += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}
