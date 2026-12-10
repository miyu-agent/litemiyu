//! 从底下取字节（2026-11-28 帮手六十六）：拷一截到读法自己手上读，读完这一截才告诉底下吃掉了多少。
//!
//! 原来每看一眼都要 `fill_buf` 两次（一次在循环里认被信号打断的，一次拿那一块）、每吃一个字节都要 `consume` 一次，都是隔着
//! `dyn BufRead` 的调用：读 6.7 MB 的模型目录建索引时一共几百万次，比扫字节本身还贵。现在一截里的字节直接从 `win` 读，
//! 读完一截才去底下取下一截。

use std::io::{self, BufRead};

use super::Reader;
use crate::Error;

/// 一截最多拷多少字节。底下那一块（`BufReader` 的缓冲、一整块内存）比它大的分几截拷。
pub(super) const WINDOW: usize = 4 * 1024;

/// 头一截最多拷多少：一行一个 JSON 的日志、一小段内存，底下那一块常常比要读的这个值大得多，头一截拷小的，不为一个
/// 几十字节的值拷 4 kB；以后每一截翻一倍，到 [`WINDOW`] 为止。
const FIRST: usize = 256;

/// 从 `src` 取一块：读到头交回空的。读的时候被信号打断的照规矩重来。
///
/// 要两次 `fill_buf`：头一次的借用不能在循环里交出去（借用检查认不出来），第二次拿的是已经填好的那一块。
fn fill(src: &mut dyn BufRead) -> Result<&[u8], Error> {
    loop {
        match src.fill_buf() {
            // 读到头的不再读第二次（终端上第二次会等着）。
            Ok([]) => return Ok(&[]),
            Ok(_) => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Error::Io(e)),
        }
    }
    src.fill_buf().map_err(Error::Io)
}

impl Reader<'_> {
    /// 手上的这一截还有没读的就交回 `true`；读完了的告诉底下吃掉了这一截，再取下一截。读到头交回 `false`。
    ///
    /// 只在手上一个字节都不剩、又要往下看的时候才去底下取，和原来每次看一眼都 `fill_buf` 去底下取的时机一样：原来在这时
    /// `fill_buf` 也一定要往下读（前面的都 `consume` 了），不会多等、不会早读。
    #[inline]
    pub(super) fn more(&mut self) -> Result<bool, Error> {
        if self.lo < self.win.len() {
            return Ok(true);
        }
        self.refill()
    }

    /// [`Reader::more`] 手上读完了的那一半：告诉底下吃掉了这一截，取下一截。单拆出来，`more` 小到能编进每一个调它的地方
    /// （一截 4 kB 里要看几百次「还有没有」，只有一次要去取）。
    #[inline(never)]
    fn refill(&mut self) -> Result<bool, Error> {
        let done = self.win.len();
        let size = (done * 2).clamp(FIRST, WINDOW);
        self.win.clear();
        self.lo = 0;
        if done > 0 {
            self.src.consume(done);
        }
        let buf = fill(&mut *self.src)?;
        if buf.is_empty() {
            return Ok(false);
        }
        self.win.extend_from_slice(&buf[..buf.len().min(size)]);
        Ok(true)
    }

    /// 吃掉 `n` 个字节（手上那一截里的）。
    pub(super) fn eat(&mut self, n: usize) {
        self.lo += n;
        self.pos += n as u64;
    }

    /// 吃掉空白，交回下一个字节（不吃它）；读到头交回 `None`。
    pub(super) fn ws(&mut self) -> Result<Option<u8>, Error> {
        while self.more()? {
            let buf = &self.win[self.lo..];
            match buf
                .iter()
                .position(|&b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
            {
                Some(n) => {
                    let b = buf[n];
                    self.eat(n);
                    return Ok(Some(b));
                }
                None => {
                    let n = buf.len();
                    self.eat(n);
                }
            }
        }
        Ok(None)
    }
}

/// 放掉读法的时候把手上这一截里读到的告诉底下（没读的留在底下，下一个读的接着读）。
impl Drop for Reader<'_> {
    fn drop(&mut self) {
        if self.lo > 0 {
            self.src.consume(self.lo);
        }
    }
}
