//! 一条连接：明文的或者 TLS 的，带一块固定大小的读缓冲；读回应的头。建连接在 [`crate::dial`]。

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rustls::{ClientConnection, StreamOwned};

use crate::{Cancel, Error};

/// 读、写缓冲的大小。
pub(crate) const BUF: usize = 16 * 1024;
/// 回应的头最多多少字节、多少个。
const HEAD_BYTES: usize = 64 * 1024;
const HEAD_COUNT: usize = 128;

pub(crate) enum Io {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Io {
    pub fn tcp(&self) -> &TcpStream {
        match self {
            Io::Plain(tcp) => tcp,
            Io::Tls(tls) => &tls.sock,
        }
    }
}

impl Read for Io {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Io::Plain(tcp) => tcp.read(buf),
            Io::Tls(tls) => tls.read(buf),
        }
    }
}

impl Write for Io {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Io::Plain(tcp) => tcp.write(buf),
            Io::Tls(tls) => tls.write(buf),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Io::Plain(tcp) => tcp.flush(),
            Io::Tls(tls) => tls.flush(),
        }
    }
}

/// 读这一次回应最晚读到什么时候（[`crate::Client::send_until`]）：调用的一方随时往后挪、往前挪，每次真去读连接以前照它定这一次
/// 最多等多久；到了还没读到的算 [`Error::Timeout`]（2026-11-28 帮手四十九：「卡住」照多久没解出新的内容算，不照多久没来字节）。
pub type Until = Arc<Mutex<Option<Instant>>>;

/// 一条连接和它的读缓冲。缓冲里 `pos..end` 是读进来还没用的字节。空着放进池子时缓冲还掉，拿出来再要一块。
pub(crate) struct Conn {
    pub io: Io,
    pub buf: Box<[u8]>,
    pub pos: usize,
    pub end: usize,
    /// 只用缓冲里已有的，不再读连接（扔掉回应时看分块的结尾是不是已经到了）。
    pub no_io: bool,
    /// 这一次最晚读到什么时候（[`Until`]）；没有的照客户端的读时限。
    pub until: Option<Until>,
}

impl Conn {
    pub fn new(io: Io) -> Conn {
        Conn::with_buf(io, vec![0; BUF].into_boxed_slice())
    }

    /// 接着用一块已有的读缓冲（明文的连接换成 TLS 的时候：不另要一块再扔掉旧的）。缓冲里原来的字节不算数。
    pub fn with_buf(io: Io, buf: Box<[u8]>) -> Conn {
        Conn {
            io,
            buf,
            pos: 0,
            end: 0,
            no_io: false,
            until: None,
        }
    }

    /// 放进池子：缓冲还掉。
    pub fn idle(&mut self) {
        self.until = None;
        self.buf = Box::default();
        self.pos = 0;
        self.end = 0;
    }

    /// 从池子拿出来：再要一块缓冲。
    pub fn wake(&mut self) {
        if self.buf.is_empty() {
            self.buf = vec![0; BUF].into_boxed_slice();
        }
        self.no_io = false;
    }

    /// 从池子拿出来以后、写请求以前看一眼它还能不能用（清单乙 3）：不阻塞地读一下，读不到东西（还没来字）的能用；读到结尾（对方
    /// 关了）、读到字（空着的连接上不该有）、出错的都不能用，换一条新的。TLS 的连接照 TLS 读：对方后补的会话票照常收下，
    /// `close_notify` 算关了。放久了被对方关掉的连接这样就在发请求以前认出来，不用靠写完以后断了再重发。
    pub fn alive(&mut self) -> bool {
        if self.io.tcp().set_nonblocking(true).is_err() {
            return false;
        }
        let mut probe = [0u8; 1];
        let open = loop {
            match self.io.read(&mut probe) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break true,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                _ => break false,
            }
        };
        self.io.tcp().set_nonblocking(false).is_ok() && open
    }

    /// 往缓冲里再读一些，交回读到的字节数；0 是对方关了。
    pub fn fill(&mut self, cancel: &Cancel) -> Result<usize, Error> {
        if self.no_io {
            return Err(Error::Protocol("不再读连接"));
        }
        if self.pos == self.end {
            self.pos = 0;
            self.end = 0;
        } else if self.end == self.buf.len() {
            if self.pos == 0 {
                return Err(Error::Protocol("一行比缓冲还长"));
            }
            self.buf.copy_within(self.pos..self.end, 0);
            self.end -= self.pos;
            self.pos = 0;
        }
        // 照最晚读到的时候定这一次最多等多久（读时限是每次读各算一次的）。
        let at = self
            .until
            .as_ref()
            .and_then(|u| *u.lock().unwrap_or_else(|e| e.into_inner()));
        if let Some(at) = at {
            let left = at.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout);
            }
            self.io
                .tcp()
                .set_read_timeout(Some(left))
                .map_err(Error::Io)?;
        }
        loop {
            match self.io.read(&mut self.buf[self.end..]) {
                // 取消时 `shutdown` 了的连接读出来是 0，先看标志，不能当对方好好地关了。
                Ok(0) if cancel.is_cancelled() => return Err(Error::Cancelled),
                Ok(n) => {
                    self.end += n;
                    return Ok(n);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted && !cancel.is_cancelled() => {}
                Err(e) => return Err(classify(e, cancel)),
            }
        }
    }

    /// 读一行（到 `\n`，去掉前面的 `\r`），交回它在缓冲里的位置。连接断了算 [`crate::error::cut`]。
    pub fn line(&mut self, cancel: &Cancel) -> Result<(usize, usize), Error> {
        loop {
            if let Some(i) = self.buf[self.pos..self.end]
                .iter()
                .position(|&b| b == b'\n')
            {
                let start = self.pos;
                let mut end = start + i;
                self.pos = end + 1;
                if end > start && self.buf[end - 1] == b'\r' {
                    end -= 1;
                }
                return Ok((start, end));
            }
            if self.fill(cancel)? == 0 {
                return Err(crate::error::cut());
            }
        }
    }
}

/// 读写出的错归类：取消了的先算取消。
pub(crate) fn classify(e: io::Error, cancel: &Cancel) -> Error {
    if cancel.is_cancelled() {
        Error::Cancelled
    } else {
        Error::from(e)
    }
}

/// 回应的头。
pub(crate) struct Head {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// 对方说的是 HTTP/1.1（1.0 的连接不复用）。
    pub v11: bool,
}

/// 读回应的状态行和头，`1xx` 跳过。
pub(crate) fn read_head(conn: &mut Conn, cancel: &Cancel) -> Result<Head, Error> {
    loop {
        let (start, end) = conn.line(cancel)?;
        let (status, v11) =
            status_line(&conn.buf[start..end]).ok_or(Error::Protocol("状态行不对"))?;
        let headers = read_headers(conn, cancel)?;
        if !(100..200).contains(&status) {
            return Ok(Head {
                status,
                headers,
                v11,
            });
        }
    }
}

/// `HTTP/1.x 200 原因`：交回状态码和是不是 1.1。
fn status_line(line: &[u8]) -> Option<(u16, bool)> {
    let rest = line.strip_prefix(b"HTTP/1.")?;
    let (&minor, rest) = rest.split_first()?;
    let rest = rest.strip_prefix(b" ")?;
    let code = rest.get(..3)?;
    if !matches!(minor, b'0' | b'1')
        || !code.iter().all(u8::is_ascii_digit)
        || !matches!(rest.get(3), None | Some(b' '))
    {
        return None;
    }
    let status = code.iter().fold(0u16, |n, &d| n * 10 + u16::from(d - b'0'));
    Some((status, minor == b'1'))
}

fn read_headers(conn: &mut Conn, cancel: &Cancel) -> Result<Vec<(String, String)>, Error> {
    let mut headers = Vec::new();
    let mut total = 0;
    loop {
        let (start, end) = conn.line(cancel)?;
        let line = &conn.buf[start..end];
        let Some(&first) = line.first() else {
            return Ok(headers);
        };
        total += line.len();
        if total > HEAD_BYTES || headers.len() >= HEAD_COUNT {
            return Err(Error::Protocol("回应的头太多"));
        }
        if first == b' ' || first == b'\t' {
            return Err(Error::Protocol("回应的头折了行"));
        }
        let colon = line
            .iter()
            .position(|&b| b == b':')
            .ok_or(Error::Protocol("回应的头没有冒号"))?;
        let name = &line[..colon];
        if name.is_empty() || !name.iter().all(|&b| is_token(b)) {
            return Err(Error::Protocol("回应的头的名字不对"));
        }
        let value = line[colon + 1..].trim_ascii();
        headers.push((
            String::from_utf8_lossy(name).into_owned(),
            String::from_utf8_lossy(value).into_owned(),
        ));
    }
}

/// HTTP 的 token 字（方法、头的名字）。
pub(crate) fn is_token(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}
