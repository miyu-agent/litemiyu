//! 文件工具（`read`、`write`、`edit`）怎么碰文件（2026-11-27 帮手三十九，照 litemiyu `lm-engine/src/fs/` 搬：`resolve.rs`、
//! `nofollow.rs`、`open.rs`、`replace.rs`，和 `session/guard.rs` 的第 3 条）。文件工具跑在程序自己的进程里，没有沙盒，所以要
//! 自己守住几样：
//!
//! - [`resolve()`]：把模型给的路径换成真实的位置（相对的照工作目录接上，`~` 开头的照家目录，链接照它指的地方算，还不存在的
//!   照最近的、已经存在的上级目录算）。判边界、打开都照换出来的这一个。
//! - [`forbidden`]：换出来的落在 LiteMiyu 自己的数据目录里（配置、数据、缓存、状态四处），又不在记忆、人放技能的文件夹里的，
//!   不让碰；自带技能写出来的那一处只许读。预设关了记忆的（2026-11-30，[`Own::without_memory`]），记忆的文件夹也不让碰。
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

use std::path::{Path, PathBuf};

/// 不让文件工具碰的几处，照真实的位置记（[`real_path`]：目录还没建的照最近的上级算，上级里的链接照指到的地方算）。
pub struct Own {
    /// 配置、数据、缓存、状态四个目录。
    own: Vec<PathBuf>,
    /// 里面让碰的：人放技能的文件夹。
    open: Vec<PathBuf>,
    /// 里面让碰的：记忆的文件夹（预设关了记忆的没有）。
    memory: Option<PathBuf>,
    /// 只许读的：自带技能写出来的那一处。
    shelves: Vec<PathBuf>,
}

impl Own {
    /// 照数据目录 `paths` 记（同旧程序 `Guard::new`）。
    pub fn of(paths: &crate::setup::Paths) -> Own {
        let real = |path: PathBuf| real_path(&path).unwrap_or(path);
        Own {
            own: [&paths.config, &paths.data, &paths.cache, &paths.state]
                .into_iter()
                .map(|dir| real(dir.clone()))
                .collect(),
            open: vec![real(paths.skills())],
            memory: Some(real(paths.data.join("memory"))),
            shelves: vec![real(paths.cache.join("skills"))],
        }
    }

    /// 照这时的环境找数据目录记；找不到的（应急模式以外没有家目录）一处都不拦，同旧程序没有数据目录时。
    pub fn from_env() -> Own {
        match crate::setup::Paths::from_env() {
            Ok(paths) => Own::of(&paths),
            Err(_) => Own {
                own: Vec::new(),
                open: Vec::new(),
                memory: None,
                shelves: Vec::new(),
            },
        }
    }

    /// 预设关了记忆的（2026-11-30，`crate::presets::Chosen::remembers`）：记忆的文件夹不再放开，同数据目录里别的地方一样不让碰。
    pub fn without_memory(mut self) -> Own {
        self.memory = None;
        self
    }
}

/// 真实的位置 `real` 落在自己的数据目录里、又不在让碰的文件夹里（要写的，也不在只许读的那几处）：不让碰。照字面比
/// （同旧程序：`Path::starts_with` 一段一段比，macOS 上也不换大小写）。
pub fn forbidden(own: &Own, real: &Path, write: bool) -> bool {
    let inside = |dirs: &[PathBuf]| dirs.iter().any(|dir| real.starts_with(dir));
    let open = inside(&own.open) || own.memory.as_ref().is_some_and(|dir| real.starts_with(dir));
    !open && (write || !inside(&own.shelves)) && inside(&own.own)
}

#[cfg(test)]
pub(crate) mod tests;
