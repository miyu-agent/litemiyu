//! Android 的时区文件：几百个地方的全在一份 `tzdata` 里，开头有一张照名字找的表；现在是哪个地方，写在系统属性里。写法照 bionic 的
//! `libc/tzcode/bionic.cpp`，数都是大端：头 24 个字节（`tzdata` 和版本 12 个，表从哪起，数据从哪起，没有用的），表里一行 52 个（名字 40 个，不满的补
//! 0；从数据的开头起第几个，多长，没有用的）。
//!
//! 自己读，因为 C 库头一次用要申请约 250 kB，用完放掉了，它的分配器还占着 65 kB。读不了的、表里没有的（`GMT+08:00` 这种写法、POSIX 的规则）、
//! 写坏了的，照旧由 C 库算，它怎么说就是怎么说。

use std::fs::File;

use super::{MOST, Zone};
use crate::base::fsx;
use crate::base::split::lean;

/// 按这个先后，用打得开的头一份：照模块更新的（Android 10 起），Android 10 自带的，早先照安装包更新的，更早的自带的。10 以前没有模块，14 起
/// 不再看 `/data`，挑出来的都和 C 库一样；10 到 13 的 C 库先看 `/data`，照它的注释，是为了在有模块的设备上也能测试那种更新，所以这里不照它。
/// 一行一个，不写成几个字符串：那样每个都要一个启动时改写的指针（`GNU_RELRO`）。
pub const FILES: &str = "/apex/com.android.tzdata/etc/tz/tzdata
/apex/com.android.runtime/etc/tz/tzdata
/data/misc/zoneinfo/current/tzdata
/system/usr/share/zoneinfo/tzdata";

const ROW: usize = 52;
const NAME: usize = 40;

/// 读过的是哪个地方，和它的时间；要由 C 库算的是 `None`。
pub type Held = Option<(Vec<u8>, Option<Zone>)>;

/// `name` 这个地方在 `t` 的时候，本地时间比 UTC 早几秒；要由 C 库算的是 `None`。换了地方才看盘。
#[lean]
pub fn offset(had: &mut Held, name: Vec<u8>, files: &str, t: i64) -> Option<i64> {
    if had.as_ref().is_none_or(|h| h.0 != name) {
        let zone = find(files, &name);
        *had = Some((name, zone));
    }
    Some(had.as_ref()?.1.as_ref()?.offset(t))
}

#[lean]
fn find(files: &str, name: &[u8]) -> Option<Zone> {
    if name.is_empty() || name.len() > NAME {
        return None;
    }
    let f = files.lines().find_map(|p| File::open(p).ok())?;
    let n = |b: &[u8], at: usize| u32::from_be_bytes(core::array::from_fn(|k| b[at + k])) as u64;
    let mut head = [0; 24];
    fsx::read_at(&f, &mut head, 0).ok()?;
    let (mut at, data) = (n(&head, 12), n(&head, 16));
    if !head.starts_with(b"tzdata") || !data.checked_sub(at)?.is_multiple_of(ROW as u64) {
        return None;
    }
    // 一共三十来 kB，分着看：找的时候只占栈上的一页。
    let mut rows = [0; 64 * ROW];
    while at < data {
        let rows = &mut rows[..(data - at).min(64 * ROW as u64) as usize];
        fsx::read_at(&f, rows, at).ok()?;
        if let Some(row) = rows.chunks_exact(ROW).find(|r| r[..NAME].strip_prefix(name).is_some_and(|rest| rest.first().is_none_or(|&b| b == 0))) {
            let (from, len) = (n(row, NAME), n(row, NAME + 4));
            let mut raw = vec![0; Some(len).filter(|&n| n <= MOST)? as usize];
            fsx::read_at(&f, &mut raw, data + from).ok()?;
            return Zone::read(raw);
        }
        at += rows.len() as u64;
    }
    None
}

#[cfg(test)]
#[path = "pack_tests.rs"]
mod tests;
