//! 本机套接字放在哪：shell 集成里留下来的进程在这里等同一个终端的下一句话。建目录、核对、地址多长照 `lm2-core` 的
//! `peers/spot.rs`（和窗口之间的门铃共用一套，SK-1）。照先后三处，第一处合用、地址放得下的：
//!
//! 1. `$XDG_RUNTIME_DIR/litemiyu-<name>.sock`：那个目录得是绝对路径、属主是自己、别人进不去。
//! 2. 设了 `LITEMIYU_HOME` 的：`$LITEMIYU_HOME/litemiyu-<uid>/<name>.sock`（同旧程序的 `Paths::under`）。
//! 3. `/tmp/litemiyu-<uid>/<name>.sock`（SK-1：前两处地址都太长时还有这一处）。
//!
//! 后两处的目录 `create` 的没有就照 0700 建；建了的、本来有的都照不跟链接地打开核对属主是自己、别人没有权限，不对就不用
//! （[`Missed`] 记下 `/tmp` 那一处为什么不用，好跟人说）。三处都不合用的交回 [`Missed`]：那样的终端不留下来。

use std::path::PathBuf;

use lm2_core::peers::spot::{self, Refused};

/// 三处都不合用：`/tmp` 那一处是因为什么不用的（地址太长的是 `None`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missed {
    /// `/tmp` 下自己的目录、为什么不用（有人事先放了链接、属主不对、权限放给了别人……）。
    pub tmp: Option<(PathBuf, Refused)>,
}

/// 第三处的底：`/tmp`。测试换成自己的目录（`LITEMIYU_TEST_TMP`），不碰机器上真的 `/tmp/litemiyu-<uid>`。
#[optimize(size)]
fn tmp() -> PathBuf {
    std::env::var_os("LITEMIYU_TEST_TMP")
        .filter(|value| !value.is_empty())
        .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
}

/// `name` 这个套接字放在哪：照上面的三处，第一处合用的；`create` 的没有目录就建。
#[optimize(size)]
pub fn private_spot(name: &str, create: bool) -> Result<PathBuf, Missed> {
    let uid = spot::euid();
    if let Some(path) = spot::runtime(uid)
        .map(|run| run.join(format!("litemiyu-{name}.sock")))
        .filter(|path| spot::fits(path))
    {
        return Ok(path);
    }
    let home = std::env::var_os("LITEMIYU_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    if let Some(path) = home
        .and_then(|home| spot::folder(&home, uid, create).ok())
        .map(|folder| folder.join(format!("{name}.sock")))
        .filter(|path| spot::fits(path))
    {
        return Ok(path);
    }
    let base = tmp();
    let probe = base
        .join(format!("litemiyu-{uid}"))
        .join(format!("{name}.sock"));
    if !spot::fits(&probe) {
        return Err(Missed { tmp: None });
    }
    match spot::folder(&base, uid, create) {
        Ok(folder) => Ok(folder.join(format!("{name}.sock"))),
        Err(why) => Err(Missed {
            tmp: Some((base.join(format!("litemiyu-{uid}")), why)),
        }),
    }
}

/// `name` 这个套接字可能在的几处（不建目录，只看已经合用的），照先后：连一个已经在听的进程时挨着试（升级以前的名字也照它找）。
#[optimize(size)]
pub fn spots(name: &str) -> Vec<PathBuf> {
    let uid = spot::euid();
    let mut out = Vec::new();
    if let Some(run) = spot::runtime(uid) {
        out.push(run.join(format!("litemiyu-{name}.sock")));
    }
    if let Some(home) = std::env::var_os("LITEMIYU_HOME").filter(|value| !value.is_empty())
        && let Ok(folder) = spot::folder(&PathBuf::from(home), uid, false)
    {
        out.push(folder.join(format!("{name}.sock")));
    }
    if let Ok(folder) = spot::folder(&tmp(), uid, false) {
        out.push(folder.join(format!("{name}.sock")));
    }
    out.retain(|path| spot::fits(path));
    out
}
