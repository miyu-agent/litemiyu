//! gzip（RFC 1952）的流式解压：边从底下的 [`BufRead`]（回应的正文）读边解，解出来的照 [`BufRead`] 交出去，不把压缩的、解开的
//! 整份放进内存（一块 64 KiB 的缓冲，前一半是回看窗口）。取模型目录时请求压缩用它（`lm2_core::catalog`）。
//!
//! 只认一段 gzip：头（魔数 `1f 8b`、压缩方法 8，`FEXTRA`、`FNAME`、`FCOMMENT` 跳过，`FHCRC` 核对，保留位不是 0 的不认），
//! DEFLATE 的身子（[`inflate`]），尾（CRC-32 和长度都要对上）。尾后面还有字节的（多塞的、第二段 gzip）、没到尾就没了的，一律
//! 报错，不把半截、坏了的数据当成正文交出去。错是 [`io::Error`]：坏数据是 `InvalidData`，截断是 `UnexpectedEof`。出过一次错
//! 以后再读照样报错。

use std::io::{self, BufRead, Read};

mod inflate;

use inflate::{Inflate, bad};

/// CRC-32（IEEE，反射的多项式 `0xedb88320`）的表。
const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

/// 接着算 CRC-32。
fn crc32(crc: u32, bytes: &[u8]) -> u32 {
    let mut c = !crc;
    for &b in bytes {
        c = CRC_TABLE[((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8);
    }
    !c
}

/// 头里 `FEXTRA`、`FNAME`、`FCOMMENT` 三样合起来最多多少字节。
const HEADER_EXTRA: usize = 64 * 1024;

/// 读到哪一段了。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    Header,
    Body,
    Trailer,
    Done,
    Failed,
}

/// 边读边解的 gzip：`src` 是压缩的字节。
pub struct Gunzip<R> {
    src: R,
    inflate: Inflate,
    stage: Stage,
    crc: u32,
    /// 解出来的字节数（模 2^32，同 gzip 的尾）。
    size: u32,
    /// 一共解出来多少字节。
    out: u64,
}

impl<R: BufRead> Gunzip<R> {
    pub fn new(src: R) -> Gunzip<R> {
        Gunzip {
            src,
            inflate: Inflate::new(),
            stage: Stage::Header,
            crc: 0,
            size: 0,
            out: 0,
        }
    }

    /// 一共解出来了多少字节。
    pub fn total_out(&self) -> u64 {
        self.out
    }

    /// 底下那一份。
    pub fn into_inner(self) -> R {
        self.src
    }

    fn byte(&mut self) -> io::Result<u8> {
        let mut one = [0u8; 1];
        self.src.read_exact(&mut one).map_err(|e| match e.kind() {
            io::ErrorKind::UnexpectedEof => {
                io::Error::new(io::ErrorKind::UnexpectedEof, "gzip: cut off")
            }
            _ => e,
        })?;
        Ok(one[0])
    }

    /// 头：照 RFC 1952 第 2.3 节。`FHCRC` 要的校验边读边算，不攒头的字节；`FEXTRA`、`FNAME`、`FCOMMENT` 的长度是对方定的，
    /// 三样合起来超过 [`HEADER_EXTRA`] 的算坏数据。
    fn header(&mut self) -> io::Result<()> {
        let mut crc = 0u32;
        let mut extra = 0usize;
        let mut next = |me: &mut Self| -> io::Result<u8> {
            let b = me.byte()?;
            crc = crc32(crc, &[b]);
            Ok(b)
        };
        let mut more = || -> io::Result<()> {
            extra += 1;
            if extra > HEADER_EXTRA {
                return Err(bad("header too long"));
            }
            Ok(())
        };
        if next(self)? != 0x1f || next(self)? != 0x8b {
            return Err(bad("not gzip"));
        }
        if next(self)? != 8 {
            return Err(bad("unknown compression method"));
        }
        let flags = next(self)?;
        if flags & 0xe0 != 0 {
            return Err(bad("reserved flags set"));
        }
        for _ in 0..6 {
            next(self)?;
        }
        if flags & 0x04 != 0 {
            let len = u16::from(next(self)?) | (u16::from(next(self)?) << 8);
            for _ in 0..len {
                more()?;
                next(self)?;
            }
        }
        for flag in [0x08, 0x10] {
            if flags & flag != 0 {
                loop {
                    more()?;
                    if next(self)? == 0 {
                        break;
                    }
                }
            }
        }
        if flags & 0x02 != 0 {
            let want = crc & 0xffff;
            let got = u32::from(self.byte()?) | (u32::from(self.byte()?) << 8);
            if got != want {
                return Err(bad("header checksum does not match"));
            }
        }
        Ok(())
    }

    /// 尾：CRC-32、长度，后面不许再有字节。
    fn trailer(&mut self) -> io::Result<()> {
        // 解码只按需一个字节一个字节地取，位读法里剩的不满一个字节，丢掉，尾从底下直接读。
        self.inflate.bits.align();
        let mut word = || -> io::Result<u32> {
            let mut v = 0u32;
            for shift in [0, 8, 16, 24] {
                v |= u32::from(self.byte()?) << shift;
            }
            Ok(v)
        };
        let (crc, size) = (word()?, word()?);
        if crc != self.crc {
            return Err(bad("checksum does not match"));
        }
        if size != self.size {
            return Err(bad("length does not match"));
        }
        if !self.src.fill_buf()?.is_empty() {
            return Err(bad("bytes after the end"));
        }
        Ok(())
    }

    /// 往前走，直到有解出来的字节可交、或者读完了。
    fn advance(&mut self) -> io::Result<()> {
        loop {
            let step = match self.stage {
                Stage::Failed => return Err(bad("failed earlier")),
                Stage::Done => return Ok(()),
                Stage::Header => self.header().map(|()| Stage::Body),
                Stage::Trailer => self.trailer().map(|()| Stage::Done),
                Stage::Body => {
                    if !self.inflate.pending().is_empty() {
                        return Ok(());
                    }
                    if self.inflate.ended() {
                        Ok(Stage::Trailer)
                    } else {
                        let ran = self.inflate.run(&mut self.src);
                        let fresh = self.inflate.pending();
                        self.crc = crc32(self.crc, fresh);
                        self.size = self.size.wrapping_add(fresh.len() as u32);
                        self.out += fresh.len() as u64;
                        ran.map(|()| Stage::Body)
                    }
                }
            };
            match step {
                Ok(stage) => self.stage = stage,
                Err(e) => {
                    self.stage = Stage::Failed;
                    return Err(e);
                }
            }
        }
    }
}

impl<R: BufRead> BufRead for Gunzip<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.advance()?;
        Ok(self.inflate.pending())
    }

    fn consume(&mut self, amount: usize) {
        self.inflate.consume(amount);
    }
}

impl<R: BufRead> Read for Gunzip<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let got = self.fill_buf()?;
        let n = got.len().min(buf.len());
        buf[..n].copy_from_slice(&got[..n]);
        self.consume(n);
        Ok(n)
    }
}

#[cfg(test)]
mod tests;
