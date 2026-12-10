//! 只给迁移工具（`crates/lm2-migrate`，程序名 `litemiyu-migrate`，阶段 4）用的两个写入口：在给定的路径上新建一份空日志、照主程序的
//! 写法写 `meta.json`。主程序不调它们；迁移工具经它们写，日志、`meta.json` 的格式和主程序写的一样，不会走样。

use std::io;
use std::path::Path;

use super::log::Log;
use super::{Meta, meta};
use crate::presets::Chosen;

/// 在 `path` 新建一份空的日志（文件已经有了的报错，只给自己读写）：不建会话目录、不拿锁、不写 `meta.json`。交回的把手照
/// [`Log::append`] 一行行写，照 [`Log::sync`] 刷盘。主会话给 `preset`：头一行带上它（同主程序建的会话，`store/preset.rs`），
/// `meta.json` 坏了照日志补得出来；子会话不给。
pub fn log_at(path: &Path, preset: Option<&Chosen>) -> io::Result<Log> {
    let file = crate::private::options()
        .create_new(true)
        .read(true)
        .append(true)
        .open(path)?;
    let log = Log::empty(file, None)?;
    if let Some(p) = preset {
        log.tag_first(super::preset::field(p));
    }
    Ok(log)
}

/// 照主程序的写法把 `meta` 写进会话目录 `dir`（写到旁边的 `meta.json.tmp` 再改名）。`updated` 照给的写，不换成现在。
pub fn write_meta(dir: &Path, meta: &Meta) -> io::Result<()> {
    meta::write(dir, meta)
}
