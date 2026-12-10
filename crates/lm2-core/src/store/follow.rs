//! 只读地跟着别的进程开着、正在写的会话的日志（LM-17，2026-11-28 帮手八十九）：`ask -c`、`ask -s` 对着开在全屏窗口里的会话说话时，
//! 每 100 ms 看一眼它的日志。原来每看一眼都整份从头扫一遍（[`super::peek`]），几十 MB 的日志一直占着三分之一个核；现在头一次整份
//! 扫，往后只从上次读到的最后一个完整行之后接着扫（[`Log::grow`]）。`log.jsonl` 被换掉（编号变了）、比读到的短了的，从头再来；
//! 看到的和每次整份重扫一遍的一样。

use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::{Log, dir_of, family, meta};

/// 跟着的一份日志。
pub struct Follow {
    data: PathBuf,
    id: String,
    /// 读着的那一份、它的设备号和节点号。
    log: Option<(Log, (u64, u64))>,
    /// 一共读了几个字节（测试照它数）。
    read: u64,
}

impl Follow {
    /// 跟着数据目录 `data` 里的会话 `id`（还没读）。
    pub fn new(data: &Path, id: &str) -> Follow {
        Follow {
            data: data.to_path_buf(),
            id: id.to_owned(),
            log: None,
            read: 0,
        }
    }

    /// 这时的日志：和这时 [`super::peek`] 交回的一样。读不了的交回错，下一次从头来。
    ///
    /// # Errors
    ///
    /// 同 [`super::peek`]。
    pub fn log(&mut self) -> io::Result<&Log> {
        if let Err(e) = self.fresh() {
            self.log = None;
            return Err(e);
        }
        self.log
            .as_ref()
            .map(|(log, _)| log)
            .ok_or_else(|| io::Error::other("no log"))
    }

    /// 一共读了几个字节（头一次整份的也算）。
    pub fn read(&self) -> u64 {
        self.read
    }

    fn fresh(&mut self) -> io::Result<()> {
        let dir = dir_of(&self.data, &self.id).map_err(|_| io::Error::other("no such session"))?;
        let path = dir.join("log.jsonl");
        let now = std::fs::metadata(&path)?;
        if let Some((log, (dev, ino))) = &self.log
            && (now.dev(), now.ino()) == (*dev, *ino)
            && now.len() >= log.own_end()
        {
            self.read += log.grow()?;
            return Ok(());
        }
        // 头一次，或者日志被换掉、截短了：同 [`super::peek`] 整份读。
        self.log = None;
        let (meta, _) = meta::load(&dir)?;
        let base = family::base_of(&self.data, &meta)?;
        let file = File::open(&path)?;
        let opened = file.metadata()?;
        let ident = (opened.dev(), opened.ino());
        self.read += opened.len()
            + base
                .as_ref()
                .map_or(0, |b| b.file.metadata().map_or(0, |m| m.len()));
        self.log = Some((Log::peek(file, base)?, ident));
        Ok(())
    }
}

#[cfg(test)]
mod tests;
