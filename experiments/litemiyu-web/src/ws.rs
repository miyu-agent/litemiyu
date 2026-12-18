//! WebSocket（RFC 6455）服务端这一头用到的那一小部分：握手的应答键（SHA-1、Base64），读浏览器发来的帧（带掩码，可能分片），
//! 写不带掩码的帧。只收文本消息；二进制消息照「不支持的数据」关掉连接。

use std::io::{self, Read, Write};
use std::net::TcpStream;

/// 握手时拼在浏览器给的键后面的固定字符串（RFC 6455 第 1.3 节）。
const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// 一条消息最大多少字节。浏览器发来的是一行 JSON，这个上限只防有人发特别大的东西把内存撑满。
pub const MAX_MESSAGE: usize = 64 * 1024 * 1024;

/// 握手应答里的 `Sec-WebSocket-Accept`。
pub fn accept_key(key: &str) -> String {
    let mut joined = key.trim().as_bytes().to_vec();
    joined.extend_from_slice(GUID.as_bytes());
    base64(&sha1(&joined))
}

/// 从浏览器读到的一样东西。
#[derive(Debug, PartialEq)]
pub enum Incoming {
    /// 一条完整的文本消息（分片的已经拼好）。
    Text(String),
    /// 心跳，要原样回一个 pong。
    Ping(Vec<u8>),
    /// 浏览器要关连接，带着它给的状态码（没给的是 `None`）。
    Close(Option<u16>),
}

/// 读不下去了。
#[derive(Debug, PartialEq)]
pub enum Stop {
    /// 连接断了（读到结尾或者出错）。
    Gone,
    /// 对方不守协议：用这个状态码和原因关连接。
    Broken(u16, &'static str),
}

/// 读浏览器发来的帧。
pub struct Reader<R> {
    inner: R,
    /// 分片发来、还没收齐的文本消息。
    partial: Option<Vec<u8>>,
}

impl<R: Read> Reader<R> {
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            partial: None,
        }
    }

    fn fill(&mut self, buf: &mut [u8]) -> Result<(), Stop> {
        self.inner.read_exact(buf).map_err(|_| Stop::Gone)
    }

    /// 读到下一样东西为止。pong 不交出来，直接跳过。
    pub fn next(&mut self) -> Result<Incoming, Stop> {
        loop {
            let mut head = [0u8; 2];
            self.fill(&mut head)?;
            let fin = head[0] & 0x80 != 0;
            if head[0] & 0x70 != 0 {
                return Err(Stop::Broken(1002, "RSV bits set"));
            }
            let opcode = head[0] & 0x0f;
            if head[1] & 0x80 == 0 {
                return Err(Stop::Broken(1002, "client frames must be masked"));
            }
            let len = match head[1] & 0x7f {
                126 => {
                    let mut b = [0u8; 2];
                    self.fill(&mut b)?;
                    u64::from(u16::from_be_bytes(b))
                }
                127 => {
                    let mut b = [0u8; 8];
                    self.fill(&mut b)?;
                    u64::from_be_bytes(b)
                }
                short => u64::from(short),
            };
            let control = opcode >= 8;
            if control && (!fin || len > 125) {
                return Err(Stop::Broken(1002, "bad control frame"));
            }
            let had = self.partial.as_ref().map_or(0, Vec::len) as u64;
            if !control && had.saturating_add(len) > MAX_MESSAGE as u64 {
                return Err(Stop::Broken(1009, "message too big"));
            }
            let mut mask = [0u8; 4];
            self.fill(&mut mask)?;
            let mut payload = vec![0u8; len as usize];
            self.fill(&mut payload)?;
            for (i, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[i % 4];
            }
            match opcode {
                0x1 => {
                    if self.partial.is_some() {
                        return Err(Stop::Broken(1002, "new message inside a fragmented one"));
                    }
                    if fin {
                        return text(payload);
                    }
                    self.partial = Some(payload);
                }
                0x0 => {
                    let Some(partial) = self.partial.as_mut() else {
                        return Err(Stop::Broken(1002, "continuation without a message"));
                    };
                    partial.extend_from_slice(&payload);
                    if fin {
                        let whole = self.partial.take().unwrap_or_default();
                        return text(whole);
                    }
                }
                0x2 => return Err(Stop::Broken(1003, "only text messages")),
                0x8 => {
                    let code = (payload.len() >= 2).then(|| u16::from_be_bytes([payload[0], payload[1]]));
                    return Ok(Incoming::Close(code));
                }
                0x9 => return Ok(Incoming::Ping(payload)),
                0xA => {}
                _ => return Err(Stop::Broken(1002, "unknown opcode")),
            }
        }
    }
}

fn text(bytes: Vec<u8>) -> Result<Incoming, Stop> {
    String::from_utf8(bytes)
        .map(Incoming::Text)
        .map_err(|_| Stop::Broken(1007, "text is not UTF-8"))
}

/// 往浏览器写帧。几条线程共用一个（放在锁里），关过以后不再写数据。
pub struct Writer {
    stream: TcpStream,
    closed: bool,
}

impl Writer {
    pub fn new(stream: TcpStream) -> Self {
        Self {
            stream,
            closed: false,
        }
    }

    /// 发一条文本消息。
    pub fn text(&mut self, text: &str) -> io::Result<()> {
        if self.closed {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.frame(0x1, text.as_bytes())
    }

    /// 回心跳。
    pub fn pong(&mut self, payload: &[u8]) -> io::Result<()> {
        if self.closed {
            return Ok(());
        }
        self.frame(0xA, payload)
    }

    /// 发关闭帧（只发一次）。`code` 为 `None` 时不带状态码。
    pub fn close(&mut self, code: Option<u16>, reason: &str) {
        if self.closed {
            return;
        }
        self.closed = true;
        let mut payload = Vec::new();
        if let Some(code) = code {
            payload.extend_from_slice(&code.to_be_bytes());
            let mut end = reason.len().min(123);
            while !reason.is_char_boundary(end) {
                end -= 1;
            }
            payload.extend_from_slice(&reason.as_bytes()[..end]);
        }
        let _ = self.frame(0x8, &payload);
    }

    fn frame(&mut self, opcode: u8, payload: &[u8]) -> io::Result<()> {
        self.stream.write_all(&frame(opcode, payload))?;
        self.stream.flush()
    }
}

/// 服务端发出的一帧（不分片、不带掩码）。
pub fn frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 10);
    out.push(0x80 | opcode);
    match payload.len() {
        n if n < 126 => out.push(n as u8),
        n if n <= 0xffff => {
            out.push(126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(payload);
    out
}

/// SHA-1（只用在握手上，不当作安全用途）。
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[4 * i], block[4 * i + 1], block[4 * i + 2], block[4 * i + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (slot, add) in h.iter_mut().zip([a, b, c, d, e]) {
            *slot = slot.wrapping_add(add);
        }
    }
    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// 标准的 Base64（带补齐的 `=`）。
pub fn base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// 浏览器那一头的帧：带掩码。
    fn masked(first: u8, payload: &[u8]) -> Vec<u8> {
        let mask = [0x37, 0xfa, 0x21, 0x3d];
        let mut out = vec![first];
        match payload.len() {
            n if n < 126 => out.push(0x80 | n as u8),
            n => {
                out.push(0x80 | 126);
                out.extend_from_slice(&(n as u16).to_be_bytes());
            }
        }
        out.extend_from_slice(&mask);
        out.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        out
    }

    #[test]
    fn sha1_and_base64_match_known_values() {
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        // RFC 6455 第 1.3 节的例子。
        assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn reads_the_rfc_example_and_fragments() {
        // RFC 6455 第 5.7 节：带掩码的「Hello」。
        let one = [0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58];
        let mut r = Reader::new(&one[..]);
        assert_eq!(r.next(), Ok(Incoming::Text("Hello".into())));
        assert_eq!(r.next(), Err(Stop::Gone));
        // 分两片的中文，中间夹一个 ping；末尾是关闭帧。
        let words = "你好，世界".as_bytes();
        let mut wire = masked(0x01, &words[..4]);
        wire.extend(masked(0x89, b"hb"));
        wire.extend(masked(0x80, &words[4..]));
        wire.extend(masked(0x88, &1000u16.to_be_bytes()));
        let mut r = Reader::new(&wire[..]);
        assert_eq!(r.next(), Ok(Incoming::Ping(b"hb".to_vec())));
        assert_eq!(r.next(), Ok(Incoming::Text("你好，世界".into())));
        assert_eq!(r.next(), Ok(Incoming::Close(Some(1000))));
    }

    #[test]
    fn rejects_unmasked_binary_and_long_frames() {
        let mut r = Reader::new(&[0x81u8, 0x01, b'a'][..]);
        assert!(matches!(r.next(), Err(Stop::Broken(1002, _))));
        let wire = masked(0x82, b"x");
        assert!(matches!(Reader::new(&wire[..]).next(), Err(Stop::Broken(1003, _))));
        let long = vec![b'a'; 300];
        let wire = masked(0x81, &long);
        assert_eq!(Reader::new(&wire[..]).next(), Ok(Incoming::Text("a".repeat(300))));
        assert_eq!(frame(0x1, &long)[..4], [0x81, 126, 1, 44]);
    }
}
