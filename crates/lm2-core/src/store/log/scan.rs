//! 扫日志（从 `log.rs` 挪出来）：打开时整份扫一遍；只读地跟着别的进程正在写的日志时，从上次读到的地方接着扫（LM-17，2026-11-28
//! 帮手八十九：`ask -c` 对着开在全屏窗口里的会话说话时，原来每 100 ms 整份从头扫一遍）。

use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::os::unix::fs::FileExt;

use super::backing::Backing;
use super::{CONTEXTS, HEAD, Log, MARKS, SETTINGS, Scanned};

impl Log {
    /// 自己的日志文件里最后一个完整行之后的位置（[`crate::store::Follow`] 照它看文件有没有被截短）。
    pub(in crate::store) fn own_end(&self) -> u64 {
        self.index().end
    }

    /// 只读地看着的日志（[`Log::peek`]，别的进程开着、正在写）又长了（LM-17，2026-11-28 帮手八十九）：从上次读到的最后一个完整行之后
    /// 接着扫，新的行、几样标记接在后面，和整份重新 [`Log::peek`] 一遍得到的一样。交回这一次读了几个字节。文件被截短、被换掉的
    /// 认不出来，由调的一方照文件的长度、编号核对（[`crate::store::Follow`]）。
    pub(in crate::store) fn grow(&self) -> io::Result<u64> {
        let Backing::Disk(file) = &self.file else {
            return Ok(0);
        };
        let (from, before) = {
            let index = self.index();
            (index.end, index.lines.len())
        };
        let mut read = 0;
        let reader = At {
            file,
            at: from,
            read: &mut read,
        };
        let (lines, end, marked, contexts, settings) = scan_from(reader, from)?;
        {
            let mut index = self.index();
            index.lines.extend(lines);
            index.end = end;
            index
                .contexts
                .extend(contexts.into_iter().map(|i| i + before));
            index
                .settings
                .extend(settings.into_iter().map(|i| i + before));
        }
        let mut buf = Vec::new();
        for i in marked {
            self.read(i + before, &mut buf)?;
            self.marked(i + before, &buf);
        }
        Ok(read)
    }
}

/// 照位置往后读一份文件（`pread`，不动文件自己的读写位置），记下读了几个字节（[`Log::grow`]）。
struct At<'a> {
    file: &'a File,
    at: u64,
    read: &'a mut u64,
}

impl io::Read for At<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read_at(buf, self.at)?;
        self.at += n as u64;
        *self.read += n as u64;
        Ok(n)
    }
}

/// 从 `reader` 读到的，当作日志从第 `from` 个字节起的那一截扫：位置照整份文件记，标记的几行照这一截里的先后数（从 0 起）。
pub(super) fn scan_from(reader: impl io::Read, from: u64) -> io::Result<Scanned> {
    let mut r = BufReader::with_capacity(64 * 1024, reader);
    let mut lines = Vec::new();
    let mut marked = Vec::new();
    let mut contexts = Vec::new();
    let mut settings = Vec::new();
    let mut head = [0u8; HEAD];
    let mut seen = 0usize;
    let mut at = from;
    let mut start = from;
    loop {
        let buf = r.fill_buf()?;
        if buf.is_empty() {
            lines.shrink_to_fit();
            return Ok((lines, start, marked, contexts, settings));
        }
        let n = buf.len();
        for (i, &b) in buf.iter().enumerate() {
            if b != b'\n' {
                if seen < HEAD {
                    head[seen] = b;
                }
                seen += 1;
                continue;
            }
            let end = at + i as u64;
            u32::try_from(end - start).map_err(|_| io::Error::other("日志里有一行超过 4 GB"))?;
            let shown = &head[..seen.min(HEAD)];
            if MARKS
                .iter()
                .any(|m| shown.starts_with(&m[..m.len().min(HEAD)]))
            {
                marked.push(lines.len());
            }
            if CONTEXTS
                .iter()
                .any(|c| shown.starts_with(&c[..c.len().min(HEAD)]))
            {
                contexts.push(lines.len());
            }
            if SETTINGS.iter().any(|s| shown.starts_with(s)) {
                settings.push(lines.len());
            }
            lines.push(start);
            start = end + 1;
            seen = 0;
        }
        at += n as u64;
        r.consume(n);
    }
}
