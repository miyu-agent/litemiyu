//! 会话属于哪个项目（PM-1，2026-12-17）：项目记忆放在哪一处照它定。
//!
//! - 项目根（[`root`]）：会话开始时的工作目录先解析成真实路径（符号链接解开；解析不了的照原样）；从它往上找 `.git`（目录或者
//!   文件都算，工作树里是文件），找到的最近那一层是项目根；一路都没有 `.git` 的，再往上找最近一层带 `AGENTS.md` 或 `.litemiyu/`
//!   的目录（家目录本身和 `/` 不算）；都没有就是这个工作目录本身。有 `.git` 的不看第二步（仓库里子目录的 `AGENTS.md` 不把仓库
//!   拆开）。只看文件系统，不调 git 程序。
//! - 只在会话开头的那一块（[`crate::prompt`] 的记忆）和文件工具碰到 `<数据目录>/projects/` 下面时算，不留缓存。
//! - 键（[`key`]）：`<项目根最后一段>-<真实路径字节的 FNV-1a 64 位，16 位十六进制>`。最后一段截到不超过 [`NAME_BYTES`] 字节（按
//!   字符边界），只留字母数字、`.`、`_`、`-` 和非 ASCII 字符，别的换成 `_`；根目录 `/` 没有最后一段，写成 `_`。
//! - 项目记忆（[`memory_folder`]）：`<数据目录>/projects/<键>/memory/`，格式同全局的 `<数据目录>/memory/`。到头一次写的时候才建；
//!   建了以后 `<数据目录>/projects/<键>/origin` 记下项目根的真实路径（[`stamp`]，给人看、以后认领用），程序不拿它做判断。

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// 键里项目根最后一段最多几个字节。
pub const NAME_BYTES: usize = 60;

/// 工作目录 `cwd` 所在的项目根（真实路径）。家目录照 `HOME`。
#[optimize(size)]
pub fn root(cwd: &Path) -> PathBuf {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty());
    root_in(cwd, home.as_deref().map(Path::new))
}

/// 同 [`root`]，家目录由调的一方给（`None` 的没有家目录）。
#[optimize(size)]
pub fn root_in(cwd: &Path, home: Option<&Path>) -> PathBuf {
    within(cwd, home, None)
}

/// 同 [`root_in`]，往上找只找到 `top`（含）为止（测试用：测试的临时目录在仓库里面，往上总有仓库的 `.git`）；`None` 的找到 `/`。
#[optimize(size)]
fn within(cwd: &Path, home: Option<&Path>, top: Option<&Path>) -> PathBuf {
    let real = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    let home = home.map(|h| std::fs::canonicalize(h).unwrap_or_else(|_| h.to_path_buf()));
    let has = |dir: &Path, name: &str| std::fs::symlink_metadata(dir.join(name)).is_ok();
    let marked = |dir: &&Path| {
        dir.parent().is_some()
            && home.as_deref() != Some(*dir)
            && (has(dir, "AGENTS.md")
                || std::fs::metadata(dir.join(".litemiyu")).is_ok_and(|m| m.is_dir()))
    };
    up(&real, top)
        .find(|dir| has(dir, ".git"))
        .or_else(|| up(&real, top).find(marked))
        .map_or_else(|| real.clone(), Path::to_path_buf)
}

/// `real` 和它往上的几层，到 `top`（含）为止。
#[optimize(size)]
fn up<'a>(real: &'a Path, top: Option<&'a Path>) -> impl Iterator<Item = &'a Path> {
    let mut done = false;
    real.ancestors().take_while(move |dir| {
        let go = !done;
        done = top == Some(*dir);
        go
    })
}

/// 项目根 `root`（真实路径）的键。
#[optimize(size)]
pub fn key(root: &Path) -> String {
    let last = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut name = String::new();
    for c in last.chars() {
        if name.len() + c.len_utf8() > NAME_BYTES {
            break;
        }
        let kept = !c.is_ascii() || c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
        name.push(if kept { c } else { '_' });
    }
    if name.is_empty() {
        name.push('_');
    }
    format!(
        "{name}-{}",
        crate::peers::spot::hex(root.as_os_str().as_bytes())
    )
}

/// 数据目录 `data` 下项目根 `root` 的那一处（`projects/<键>`）。
#[optimize(size)]
fn place(data: &Path, root: &Path) -> PathBuf {
    data.join("projects").join(key(root))
}

/// 工作目录 `cwd` 的项目根和它的项目记忆的文件夹（还没建的照样交回）。
#[optimize(size)]
pub fn memory_folder(data: &Path, cwd: &Path) -> (PathBuf, PathBuf) {
    let root = root(cwd);
    let folder = place(data, &root).join("memory");
    (root, folder)
}

/// 工作目录 `cwd` 的项目记忆的文件夹已经建了、还没有 `origin` 的：写上项目根的真实路径（一行）。写不了的不算错。
#[optimize(size)]
pub fn stamp(data: &Path, cwd: &Path) {
    let root = root(cwd);
    let place = place(data, &root);
    let origin = place.join("origin");
    if !place.join("memory").is_dir() || std::fs::symlink_metadata(&origin).is_ok() {
        return;
    }
    let mut text = root.as_os_str().as_bytes().to_vec();
    text.push(b'\n');
    let _ = crate::fs::replace(&origin, &text);
}

#[cfg(test)]
#[path = "project_tests.rs"]
mod tests;
