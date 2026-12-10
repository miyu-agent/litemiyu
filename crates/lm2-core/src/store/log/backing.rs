//! 日志的字节放在哪（[`Backing`]）：平常是会话目录里的文件，应急模式（阶段 3 的 P14）是内存。

use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::FileExt;
use std::sync::Mutex;

/// 日志的字节在哪：会话目录里的 `log.jsonl`，或者（应急模式）内存里一块块定长的缓冲（一块 64 kB，只追加，不整块搬：
/// 长对话不会因为扩容拷一份、多攥一倍）。
pub(super) enum Backing {
    Disk(File),
    Memory(Mutex<Vec<Vec<u8>>>),
}

/// 内存里的一块多大。
const CHUNK: usize = 64 * 1024;

/// 截不回去以后再写时报的（[`Backing::append_whole`]）。
const TORN: &str = "会话日志末尾留着写了一半的一行，截不回去：这个会话不再往日志里写，关掉重开（重开时截掉那半行）再接着说";

impl Backing {
    /// 追加一行（[`Backing::append_line`]）。写到一半写不进的（盘满、配额、文件大小上限、`EIO`）截回这一行以前的 `end`：文件里
    /// 一个字节都不留，空间回来了照旧接在 `end` 上写（文件是接在末尾写的）。不截的话下一行接在半行后面，两截合成读不懂的一行，
    /// 索引照 `end` 记的起点从此全错开一截（2026-11-28 审计第 4 条；旧程序 `store/log.rs` 审计 #053 同样做）。截不回去的记在
    /// `torn`，以后一律不写，报给人；`torn` 已经记着的直接报。正常写成的一次系统调用都不多。
    pub(super) fn append_whole(&self, record: &[u8], end: u64, torn: &mut bool) -> io::Result<()> {
        if *torn {
            return Err(io::Error::other(TORN));
        }
        let Err(e) = self.append_line(record) else {
            return Ok(());
        };
        if let Backing::Disk(file) = self
            && file.set_len(end).is_err()
        {
            *torn = true;
            return Err(io::Error::new(e.kind(), format!("{e}; {TORN}")));
        }
        Err(e)
    }

    /// 追加一行：`record` 后面接一个换行。写进文件的一次交两截（`writev`），写不完的接着写，不另拷一份带换行的（一条工具结果
    /// 有几十上百 kB，拷的那一份正好落在运行中的最高点上，帮手四十）。
    pub(super) fn append_line(&self, record: &[u8]) -> io::Result<()> {
        match self {
            Backing::Disk(file) => {
                let mut file = file;
                // 换行放在堆上，不交只读数据里的那个字节：排只读数据时（`tools/rodata.py`）只读数据整段不可读，内核替程序读
                // 它会报地址不对，写不进日志。
                let newline: Box<[u8]> = Box::from(&b"\n"[..]);
                let total = record.len() + 1;
                let mut done = 0;
                while done < total {
                    let n = if done < record.len() {
                        file.write_vectored(&[
                            io::IoSlice::new(&record[done..]),
                            io::IoSlice::new(&newline),
                        ])
                    } else {
                        file.write(&newline)
                    };
                    match n {
                        Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                        Ok(n) => done += n,
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                        Err(e) => return Err(e),
                    }
                }
                Ok(())
            }
            Backing::Memory(_) => {
                self.append(record)?;
                self.append(b"\n")
            }
        }
    }

    pub(super) fn append(&self, bytes: &[u8]) -> io::Result<()> {
        match self {
            Backing::Disk(file) => {
                let mut file = file;
                file.write_all(bytes)
            }
            Backing::Memory(chunks) => {
                let mut chunks = chunks
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let mut rest = bytes;
                while !rest.is_empty() {
                    if chunks.last().is_none_or(|c| c.len() == CHUNK) {
                        chunks.push(Vec::with_capacity(CHUNK));
                    }
                    let Some(last) = chunks.last_mut() else {
                        break;
                    };
                    let n = rest.len().min(CHUNK - last.len());
                    last.extend_from_slice(&rest[..n]);
                    rest = &rest[n..];
                }
                Ok(())
            }
        }
    }

    pub(super) fn read_at(&self, buf: &mut [u8], start: u64) -> io::Result<()> {
        match self {
            Backing::Disk(file) => file.read_exact_at(buf, start),
            Backing::Memory(chunks) => {
                let chunks = chunks
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let mut at = usize::try_from(start).map_err(io::Error::other)?;
                let mut filled = 0;
                while filled < buf.len() {
                    let chunk = chunks
                        .get(at / CHUNK)
                        .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
                    let from = at % CHUNK;
                    let n = (buf.len() - filled).min(chunk.len().saturating_sub(from));
                    if n == 0 {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                    buf[filled..filled + n].copy_from_slice(&chunk[from..from + n]);
                    filled += n;
                    at += n;
                }
                Ok(())
            }
        }
    }
}
