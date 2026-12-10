//! 后台命令的输出放在哪（[`Place`]）：平常是会话目录下的 `jobs/<编号>.out`；应急模式（阶段 3 的 P14，日志只在内存里的会话）
//! 放在内存里，至多 [`MEMORY_LIMIT`]（同旧程序 `MEMORY_OUTPUT_LIMIT`，过了同写盘的过了上限一样叫停；会话关了才放，不算进一个会话的总量）。写的一头是 [`Out`]，
//! 读的一头（数字数、末尾一截、`jobs output` 一页页读）照 [`Place::open`]。

use std::fs::File;
use std::io::{self, Cursor, Read, Seek, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::locked;

/// 应急模式输出留在内存里，最多多少字节：8 MB。给模型看的照旧是一页页截的，再大的该让命令自己写进文件。
pub(crate) const MEMORY_LIMIT: u64 = 8 * 1024 * 1024;

/// 内存里的一份输出（应急模式）：写的一头、读的一头共用。
pub(crate) type Held = Arc<Mutex<Vec<u8>>>;

/// 一条命令的输出在哪。
#[derive(Clone)]
pub(crate) enum Place {
    File(PathBuf),
    Memory(Arc<Mutex<Vec<u8>>>),
}

/// 往输出里写的那一头。
pub(crate) enum Out {
    File(File),
    Memory(Arc<Mutex<Vec<u8>>>),
}

/// 读输出的那一头。
pub(crate) trait Reading: Read + Seek + Send {}
impl<T: Read + Seek + Send> Reading for T {}

impl Place {
    /// 建好写的那一头：文件的连同上一层目录（会话目录下的 `jobs/`）。
    pub(crate) fn create(&self) -> io::Result<Out> {
        match self {
            Place::File(path) => {
                if let Some(dir) = path.parent() {
                    crate::private::dirs(dir)?;
                }
                crate::private::create(path).map(Out::File)
            }
            Place::Memory(bytes) => Ok(Out::Memory(Arc::clone(bytes))),
        }
    }

    /// 从头读（内存里的拷一份这时的）。
    pub(crate) fn open(&self) -> io::Result<Box<dyn Reading>> {
        match self {
            Place::File(path) => Ok(Box::new(File::open(path)?)),
            Place::Memory(bytes) => Ok(Box::new(Cursor::new(locked(bytes).clone()))),
        }
    }
}

impl Out {
    /// 写过多少字节叫停。
    pub(crate) fn limit(&self, file: u64) -> u64 {
        match self {
            Out::File(_) => file,
            Out::Memory(_) => MEMORY_LIMIT,
        }
    }
}

impl Write for Out {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Out::File(file) => file.write(buf),
            Out::Memory(bytes) => {
                locked(bytes).extend_from_slice(buf);
                Ok(buf.len())
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Out::File(file) => file.flush(),
            Out::Memory(_) => Ok(()),
        }
    }
}
