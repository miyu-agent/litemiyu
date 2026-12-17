//! 文件工具（`read`、`write`、`edit`）怎么碰文件（2026-11-27 帮手三十九，照 litemiyu `lm-engine/src/fs/` 搬：`resolve.rs`、
//! `nofollow.rs`、`open.rs`、`replace.rs`，和 `session/guard.rs` 的第 3 条）。文件工具跑在程序自己的进程里，没有沙盒，所以要
//! 自己守住几样：
//!
//! - [`resolve()`]：把模型给的路径换成真实的位置（相对的照工作目录接上，`~` 开头的照家目录，链接照它指的地方算，还不存在的
//!   照最近的、已经存在的上级目录算）。判边界、打开都照换出来的这一个。
//! - [`open_file`]：打开一份要读的文件，路上一层链接都不跟（[`nofollow`]，Linux 用 `openat2` 带 `RESOLVE_NO_SYMLINKS`，macOS 用
//!   `O_NOFOLLOW_ANY`，别的 Unix 一层一层打开）、不阻塞（没人写的 FIFO 不卡住），开了以后看是不是普通文件：目录、FIFO、设备、
//!   套接字都不当文件读（读 `/dev/zero` 不会一直读下去）。
//! - [`replace()`]：把一份文件整体换成新的内容：上级目录路上一层链接都不跟地打开，相对它建临时文件、写好、同步，再改名盖上去；
//!   原来的权限照留，原来是只读的不写。
//!
//! 换真实位置和打开之间路径被换过（工作区里的目录换成了指到别处的链接）：换出来的位置路上本来没有链接，打开时碰到链接就不开，
//! 报「是一个链接」，不会开到判过的以外的地方去。

#[cfg(all(target_os = "android", target_pointer_width = "32"))]
mod android32;
mod nofollow;
mod open;
mod replace;
mod resolve;

pub use open::{Kind, OpenError, open_file};
pub use replace::replace;
pub use resolve::{ResolveError, real_path, resolve, tilde};

#[cfg(test)]
pub(crate) mod tests;
