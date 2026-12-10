//! DEFLATE（RFC 1951）的解码：存储块、固定码表、动态码表，32 KiB 的回看窗口。照 zlib 附带的 `puff.c` 的读法（逐位解码、
//! 码表照「每个长度几个码」排），不求快，求每一处坏数据都认得出来。
//!
//! 输入从调的一方交来的 [`BufRead`] 里一个字节一个字节地取（只取用得到的，不多读：gzip 的尾紧跟在最后一块后面）；输出写进
//! 一块 64 KiB 的缓冲，前一半留着当回看窗口，读的一方读完了再往前挪。

use std::io::{self, BufRead};

/// 回看最远多少字节。
const WINDOW: usize = 32 * 1024;
/// 输出的缓冲多大：满了、读完了，把后 32 KiB 挪到前面接着写。
const CAP: usize = 2 * WINDOW;
/// 码最长几位。
const MAX_BITS: usize = 15;

/// 长度码 257..285 的起点和多读几位。
const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
/// 距离码 0..29 的起点和多读几位。
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// 动态块里码长的码长照这个先后写。
const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// 坏数据。
pub(super) fn bad(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("gzip: {why}"))
}

/// 一张码表：每个长度有几个码，码照（长度，符号）排好的符号。
struct Huffman {
    count: [u16; MAX_BITS + 1],
    symbol: [u16; 288],
}

impl Huffman {
    fn empty() -> Huffman {
        Huffman {
            count: [0; MAX_BITS + 1],
            symbol: [0; 288],
        }
    }

    /// 照每个符号的码长建表：交回 0 是正好用满，正数是没用满（还缺几个），负数是超额（坏的）。
    fn build(&mut self, lengths: &[u8]) -> i32 {
        self.count = [0; MAX_BITS + 1];
        for &len in lengths {
            self.count[usize::from(len)] += 1;
        }
        if usize::from(self.count[0]) == lengths.len() {
            return 0;
        }
        let mut left: i32 = 1;
        for &count in &self.count[1..] {
            left <<= 1;
            left -= i32::from(count);
            if left < 0 {
                return left;
            }
        }
        let mut offs = [0u16; MAX_BITS + 1];
        for len in 1..MAX_BITS {
            offs[len + 1] = offs[len] + self.count[len];
        }
        for (sym, &len) in lengths.iter().enumerate() {
            if len != 0 {
                let at = &mut offs[usize::from(len)];
                self.symbol[usize::from(*at)] = u16::try_from(sym).unwrap_or(u16::MAX);
                *at += 1;
            }
        }
        left
    }

    /// 只有一个码、码长是 1 的那种没用满（RFC 1951 许的）。
    fn lone(&self, n: usize) -> bool {
        n == usize::from(self.count[0]) + usize::from(self.count[1])
    }
}

/// 位读法：低位先出。
#[derive(Default)]
pub(super) struct Bits {
    buf: u64,
    cnt: u32,
}

impl Bits {
    /// 取 `n`（不超过 16）位。
    fn bits(&mut self, src: &mut dyn BufRead, n: u32) -> io::Result<u32> {
        while self.cnt < n {
            let byte = take(src)?;
            self.buf |= u64::from(byte) << self.cnt;
            self.cnt += 8;
        }
        let value = (self.buf & ((1u64 << n) - 1)) as u32;
        self.buf >>= n;
        self.cnt -= n;
        Ok(value)
    }

    /// 丢掉不满一个字节的那几位。
    pub(super) fn align(&mut self) {
        let drop = self.cnt % 8;
        self.buf >>= drop;
        self.cnt -= drop;
    }

    /// 照码表解一个符号（逐位）。
    fn decode(&mut self, src: &mut dyn BufRead, h: &Huffman) -> io::Result<usize> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..=MAX_BITS {
            code |= self.bits(src, 1)? as i32;
            let count = i32::from(h.count[len]);
            if code - count < first {
                return Ok(usize::from(h.symbol[(index + code - first) as usize]));
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(bad("bad code"))
    }
}

/// 从 `src` 取一个字节：没有了是截断。
fn take(src: &mut dyn BufRead) -> io::Result<u8> {
    let byte = *src
        .fill_buf()?
        .first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "gzip: cut off"))?;
    src.consume(1);
    Ok(byte)
}

/// 正在读的那一块。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Block {
    /// 等下一块的头。
    Head,
    /// 存储块还剩几个字节。
    Stored(usize),
    /// 照码表解：固定的（真）或动态的。
    Codes(bool),
    /// 最后一块读完了。
    End,
}

/// DEFLATE 解码器。
pub(super) struct Inflate {
    pub(super) bits: Bits,
    buf: Vec<u8>,
    read: usize,
    write: usize,
    /// 一共解出了多少字节（距离不许超过它）。
    total: u64,
    block: Block,
    /// 正在读的是最后一块。
    last: bool,
    /// 没抄完的那一段：长度、距离。
    copy: (usize, usize),
    fixed: (Huffman, Huffman),
    dynamic: (Huffman, Huffman),
}

impl Inflate {
    pub(super) fn new() -> Inflate {
        let mut lengths = [0u8; 288];
        for (sym, len) in lengths.iter_mut().enumerate() {
            *len = match sym {
                0..=143 => 8,
                144..=255 => 9,
                256..=279 => 7,
                _ => 8,
            };
        }
        let (mut lit, mut dist) = (Huffman::empty(), Huffman::empty());
        lit.build(&lengths);
        dist.build(&[5; 30]);
        Inflate {
            bits: Bits::default(),
            buf: vec![0; CAP],
            read: 0,
            write: 0,
            total: 0,
            block: Block::Head,
            last: false,
            copy: (0, 0),
            fixed: (lit, dist),
            dynamic: (Huffman::empty(), Huffman::empty()),
        }
    }

    /// 解出来、还没交出去的。
    pub(super) fn pending(&self) -> &[u8] {
        &self.buf[self.read..self.write]
    }

    pub(super) fn consume(&mut self, n: usize) {
        self.read = (self.read + n).min(self.write);
    }

    /// 最后一块读完、都交出去了。
    pub(super) fn ended(&self) -> bool {
        self.block == Block::End && self.copy.0 == 0 && self.read == self.write
    }

    /// 接着解，直到缓冲满了或者最后一块读完。交出去的都读完了才调。
    pub(super) fn run(&mut self, src: &mut dyn BufRead) -> io::Result<()> {
        if self.write == CAP && self.read == CAP {
            self.buf.copy_within(CAP - WINDOW..CAP, 0);
            self.read = WINDOW;
            self.write = WINDOW;
        }
        while self.write < CAP {
            if self.copy.0 > 0 {
                self.copy_out();
                continue;
            }
            match self.block {
                Block::End => return Ok(()),
                Block::Head => self.head(src)?,
                Block::Stored(0) => self.finish_block(),
                Block::Stored(n) => self.stored(src, n)?,
                Block::Codes(fixed) => self.codes(src, fixed)?,
            }
        }
        Ok(())
    }

    fn finish_block(&mut self) {
        self.block = if self.last { Block::End } else { Block::Head };
    }

    fn put(&mut self, byte: u8) {
        self.buf[self.write] = byte;
        self.write += 1;
        self.total += 1;
    }

    fn copy_out(&mut self) {
        let (len, dist) = self.copy;
        let n = len.min(CAP - self.write);
        for _ in 0..n {
            let byte = self.buf[self.write - dist];
            self.put(byte);
        }
        self.copy.0 -= n;
    }

    fn head(&mut self, src: &mut dyn BufRead) -> io::Result<()> {
        self.last = self.bits.bits(src, 1)? == 1;
        self.block = match self.bits.bits(src, 2)? {
            0 => {
                self.bits.align();
                let len = self.bits.bits(src, 16)?;
                let not = self.bits.bits(src, 16)?;
                if len != !not & 0xffff {
                    return Err(bad("stored block length does not match"));
                }
                Block::Stored(len as usize)
            }
            1 => Block::Codes(true),
            2 => {
                self.tables(src)?;
                Block::Codes(false)
            }
            _ => return Err(bad("reserved block type")),
        };
        Ok(())
    }

    fn stored(&mut self, src: &mut dyn BufRead, n: usize) -> io::Result<()> {
        let room = n.min(CAP - self.write);
        let mut done = 0;
        while done < room && self.bits.cnt >= 8 {
            let byte = self.bits.bits(src, 8)? as u8;
            self.put(byte);
            done += 1;
        }
        while done < room {
            let got = src.fill_buf()?;
            if got.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "gzip: cut off",
                ));
            }
            let k = got.len().min(room - done);
            self.buf[self.write..self.write + k].copy_from_slice(&got[..k]);
            src.consume(k);
            self.write += k;
            self.total += k as u64;
            done += k;
        }
        self.block = Block::Stored(n - room);
        Ok(())
    }

    /// 读动态块的两张码表。
    fn tables(&mut self, src: &mut dyn BufRead) -> io::Result<()> {
        let nlen = self.bits.bits(src, 5)? as usize + 257;
        let ndist = self.bits.bits(src, 5)? as usize + 1;
        let ncode = self.bits.bits(src, 4)? as usize + 4;
        if nlen > 286 || ndist > 30 {
            return Err(bad("too many codes"));
        }
        let mut lengths = [0u8; 320];
        for &at in &ORDER[..ncode] {
            lengths[at] = self.bits.bits(src, 3)? as u8;
        }
        let mut lencode = Huffman::empty();
        if lencode.build(&lengths[..19]) != 0 {
            return Err(bad("incomplete code length code"));
        }
        let mut index = 0;
        lengths = [0u8; 320];
        while index < nlen + ndist {
            let sym = self.bits.decode(src, &lencode)?;
            if sym < 16 {
                lengths[index] = sym as u8;
                index += 1;
                continue;
            }
            let (value, times) = match sym {
                16 => {
                    let Some(&prev) = index.checked_sub(1).map(|at| &lengths[at]) else {
                        return Err(bad("repeat with no previous length"));
                    };
                    (prev, 3 + self.bits.bits(src, 2)? as usize)
                }
                17 => (0, 3 + self.bits.bits(src, 3)? as usize),
                _ => (0, 11 + self.bits.bits(src, 7)? as usize),
            };
            if index + times > nlen + ndist {
                return Err(bad("too many lengths"));
            }
            lengths[index..index + times].fill(value);
            index += times;
        }
        if lengths[256] == 0 {
            return Err(bad("no end-of-block code"));
        }
        let (lit, dist) = &mut self.dynamic;
        let err = lit.build(&lengths[..nlen]);
        if err < 0 || (err > 0 && !lit.lone(nlen)) {
            return Err(bad("bad literal/length lengths"));
        }
        let err = dist.build(&lengths[nlen..nlen + ndist]);
        if err < 0 || (err > 0 && !dist.lone(ndist)) {
            return Err(bad("bad distance lengths"));
        }
        Ok(())
    }

    /// 照码表解，直到这一块完了、缓冲满了、或者有一段要抄。
    fn codes(&mut self, src: &mut dyn BufRead, fixed: bool) -> io::Result<()> {
        loop {
            if self.write == CAP {
                return Ok(());
            }
            let (lit, dist) = if fixed { &self.fixed } else { &self.dynamic };
            let sym = self.bits.decode(src, lit)?;
            if sym < 256 {
                self.put(sym as u8);
                continue;
            }
            if sym == 256 {
                self.finish_block();
                return Ok(());
            }
            let at = sym - 257;
            if at >= LEN_BASE.len() {
                return Err(bad("bad length code"));
            }
            let len =
                usize::from(LEN_BASE[at]) + self.bits.bits(src, u32::from(LEN_EXTRA[at]))? as usize;
            let code = self.bits.decode(src, dist)?;
            if code >= DIST_BASE.len() {
                return Err(bad("bad distance code"));
            }
            let far = usize::from(DIST_BASE[code])
                + self.bits.bits(src, u32::from(DIST_EXTRA[code]))? as usize;
            if far as u64 > self.total {
                return Err(bad("distance too far back"));
            }
            self.copy = (len, far);
            return Ok(());
        }
    }
}
