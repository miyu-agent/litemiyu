//! 回应：正文的三种读法（定长、分块、读到关），读完还回连接。

use std::io::{self, BufRead, Read};
use std::sync::Arc;

use crate::client::{Key, Pool, put_back};
use crate::conn::{Conn, Head};
use crate::error::{cut, to_io};
use crate::{Cancel, Error};

/// 正文读到哪了。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum State {
    /// 定长，还剩多少字节。
    Len(u64),
    /// 分块：这一块还剩多少字节。
    Chunk(u64),
    /// 分块：一块读完，等它后面的换行。
    ChunkEnd,
    /// 分块：等下一块的长度那一行。
    ChunkSize,
    /// 分块：`0` 块读完了，读尾部的头直到空行。
    Trailer,
    /// 读到对方关连接。
    Close,
    /// 读完了。
    Done,
    /// 出过错，连接扔了。
    Failed,
}

/// 照回应的头定正文怎么读，交回读法和连接能不能复用（RFC 9112 第 6.3 节）。
pub(crate) fn framing(head: &Head, head_only: bool) -> Result<(State, bool), Error> {
    let named = |name: &'static str| {
        head.headers
            .iter()
            .filter(move |(n, _)| n.eq_ignore_ascii_case(name))
    };
    let close = named("connection")
        .any(|(_, v)| v.split(',').any(|t| t.trim().eq_ignore_ascii_case("close")));
    let keep = head.v11 && !close;
    if head_only || head.status == 204 || head.status == 304 {
        return Ok((State::Len(0), keep));
    }
    // 有 `Transfer-Encoding` 的不看 `Content-Length`；最后一种编码不是 chunked 的只能读到关。
    if let Some((_, te)) = named("transfer-encoding").next_back() {
        let last = te.rsplit(',').next().unwrap_or("").trim();
        return Ok(if last.eq_ignore_ascii_case("chunked") {
            (State::ChunkSize, keep)
        } else {
            (State::Close, false)
        });
    }
    let mut len = None;
    for (_, value) in named("content-length") {
        for part in value.split(',').map(str::trim) {
            let n = digits(part).ok_or(Error::Protocol("Content-Length 不是数"))?;
            if len.is_some_and(|len| len != n) {
                return Err(Error::Protocol("几个 Content-Length 不一样"));
            }
            len = Some(n);
        }
    }
    Ok(match len {
        Some(n) => (State::Len(n), keep),
        None => (State::Close, false),
    })
}

/// 只有十进制数字的非负整数。
fn digits(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// 分块的长度那一行：十六进制，`;` 后面的扩展不管。
fn chunk_size(line: &[u8]) -> Result<u64, Error> {
    let end = line.iter().position(|&b| b == b';').unwrap_or(line.len());
    let hex = line[..end].trim_ascii();
    if hex.is_empty() || hex.len() > 16 || !hex.iter().all(u8::is_ascii_hexdigit) {
        return Err(Error::Protocol("分块的长度不对"));
    }
    Ok(hex.iter().fold(0u64, |n, &b| {
        n << 4 | u64::from(char::from(b).to_digit(16).unwrap_or(0))
    }))
}

/// 回应：状态、头，正文边读边交。正文读到尽头以后连接还回客户端复用；没读到尽头就扔掉的连接关掉。
pub struct Response {
    pub status: u16,
    /// 照收到的顺序，名字原样。
    pub headers: Vec<(String, String)>,
    conn: Option<Conn>,
    state: State,
    keep: bool,
    cancel: Cancel,
    token: u64,
    home: (Arc<Pool>, Key),
}

impl Response {
    pub(crate) fn new(
        head: Head,
        conn: Conn,
        state: State,
        keep: bool,
        cancel: Cancel,
        token: u64,
        home: (Arc<Pool>, Key),
    ) -> Response {
        let mut response = Response {
            status: head.status,
            headers: head.headers,
            conn: Some(conn),
            state,
            keep,
            cancel,
            token,
            home,
        };
        if state == State::Len(0) {
            response.finish();
        }
        response
    }

    /// 第一个叫这个名字的头（名字不分大小写）。
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// 读完了这个连接能不能还回去复用（照回应的头定的）：不能的（对方关连接才算正文完了、对方说了要关）读到哪里停都一样，
    /// 放下时关掉。
    pub fn reusable(&self) -> bool {
        self.keep
    }

    /// 正文读完了：连接能复用的还回去。
    fn finish(&mut self) {
        self.state = State::Done;
        self.cancel.disarm(self.token);
        if let Some(conn) = self.conn.take().filter(|_| self.keep) {
            put_back(&self.home.0, std::mem::take(&mut self.home.1), conn);
        }
    }

    /// 出错：连接扔掉，错换成 `io::Error`。
    fn fail(&mut self, e: Error) -> io::Error {
        self.state = State::Failed;
        self.conn = None;
        self.cancel.disarm(self.token);
        to_io(e)
    }

    /// 分块里不交正文的那几步：读一行，往前走一步。
    fn step(&mut self) -> Result<(), Error> {
        let Some(conn) = self.conn.as_mut() else {
            return Err(Error::Protocol("连接已经没了"));
        };
        let (start, end) = conn.line(&self.cancel)?;
        let line = &conn.buf[start..end];
        match self.state {
            State::ChunkEnd if line.is_empty() => self.state = State::ChunkSize,
            State::ChunkEnd => return Err(Error::Protocol("分块后面少了换行")),
            State::ChunkSize => {
                self.state = match chunk_size(line)? {
                    0 => State::Trailer,
                    n => State::Chunk(n),
                }
            }
            State::Trailer if line.is_empty() => self.finish(),
            // 尾部的头不要。
            _ => {}
        }
        Ok(())
    }
}

impl BufRead for Response {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        loop {
            let left = match self.state {
                State::Done => return Ok(&[]),
                State::Failed => return Err(to_io(Error::Protocol("这个回应前面已经出过错"))),
                State::Len(0) => {
                    self.finish();
                    continue;
                }
                State::Len(n) | State::Chunk(n) => n,
                State::Close => u64::MAX,
                State::ChunkEnd | State::ChunkSize | State::Trailer => {
                    if let Err(e) = self.step() {
                        return Err(self.fail(e));
                    }
                    continue;
                }
            };
            let Some(conn) = self.conn.as_mut() else {
                return Err(self.fail(Error::Protocol("连接已经没了")));
            };
            if conn.pos == conn.end {
                let to_close = self.state == State::Close;
                match conn.fill(&self.cancel) {
                    Ok(0) if to_close => {
                        self.finish();
                        continue;
                    }
                    Ok(0) => return Err(self.fail(cut())),
                    Ok(_) => {}
                    // rustls 在对方没发 close_notify 就关了连接时报这个：读到关的正文当读完了，别的正文这是截断了。
                    Err(Error::Io(e)) if to_close && e.kind() == io::ErrorKind::UnexpectedEof => {
                        self.finish();
                        continue;
                    }
                    Err(e) => return Err(self.fail(e)),
                }
            }
            let conn = self.conn.as_ref().map_or(&[][..], |c| &c.buf[c.pos..c.end]);
            let n = conn.len().min(usize::try_from(left).unwrap_or(usize::MAX));
            return Ok(&conn[..n]);
        }
    }

    fn consume(&mut self, amount: usize) {
        let Some(conn) = self.conn.as_mut() else {
            return;
        };
        let amount = amount.min(conn.end - conn.pos);
        conn.pos += amount;
        match &mut self.state {
            State::Len(n) => {
                *n -= (amount as u64).min(*n);
                if *n == 0 {
                    self.finish();
                }
            }
            State::Chunk(n) => {
                *n -= (amount as u64).min(*n);
                if *n == 0 {
                    self.state = State::ChunkEnd;
                }
            }
            _ => {}
        }
    }
}

impl Read for Response {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let src = self.fill_buf()?;
        let n = src.len().min(buf.len());
        buf[..n].copy_from_slice(&src[..n]);
        self.consume(n);
        Ok(n)
    }
}

impl Drop for Response {
    /// 分块的数据都读完了、只差结尾的：结尾已经在缓冲里的，读掉它，连接照样还回去（不再读连接）。别的没读完的连接关掉。
    fn drop(&mut self) {
        if matches!(
            self.state,
            State::ChunkEnd | State::ChunkSize | State::Trailer
        ) {
            if let Some(conn) = self.conn.as_mut() {
                conn.no_io = true;
            }
            while matches!(
                self.state,
                State::ChunkEnd | State::ChunkSize | State::Trailer
            ) {
                if self.step().is_err() {
                    break;
                }
            }
        }
        if self.state != State::Done {
            self.cancel.disarm(self.token);
        }
    }
}
