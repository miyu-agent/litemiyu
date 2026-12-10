//! 被杀掉的进程留下的临时文件（2026-11-28 帮手八十五，审计戊 1）：写模型目录、附件时先写一个名字里带进程号的临时文件，写好再
//! 改名；进程写到一半被杀掉的，那个临时文件就一直留着（模型目录的最大约 32 MiB）。贴进来的图暂存在 `tui/pasted/<进程号>/`，
//! 界面退出时删，崩了的留着，原来要等哪个界面下一次贴图时才清。
//!
//! 每个进程头一回开会话时（`turn::Conn::new`）清一遍：只认下面几种确切的名字，名字里的进程号不是自己、那个进程也
//! 不在了的才删；名字认不准的、进程还在的（包括进程号被别的进程重用了的）一律不碰，不用通配符删。应急模式什么都不写盘，也不删。
//!
//! 「进程不在了」只在同一个进程号的命名空间里认得准（2026-11-30 帮手一百零四，复核第四节第 1 条）：家目录挂进一个不共用进程号
//! 的容器、两台机器共用一个网络家目录时，另一边活着的 litemiyu 在这边看不见，照「不在了」认。所以另加一条：临时文件一个小时
//! （[`TEMP_QUIET`]）、贴图暂存一天（[`STAGED_QUIET`]）没动过的才删。写一个临时文件要不了一个小时；贴进来的图在发出去以前
//! 一直留在暂存目录里，等得更久。
//!
//! | 在哪 | 名字 |
//! |---|---|
//! | `<缓存>/models/` | `.catalog-meta.json.<进程号>-<序号>.tmp`，`.catalog-providers.tsv.…`、`.catalog-answers.tsv.…`、`.catalog-p-<…>.tsv.…` 同样；2026-12-01 以前的版本留下的 `.models-dev.json.…`、`.models-dev.index.…`、`.models-dev.meta.json.…` 也认 |
//! | `<数据>/blobs/` | `.attach.<进程号>.tmp` |
//! | `<缓存>/tui/pasted/<进程号>/` | 里面的 `<16 个十六进制字>.<扩展名>`，删空了再删这个目录 |
//!
//! blob 分在几百个子目录里，写 blob 留下的 `.<哈希>.<进程号>.tmp` 不逐个目录去扫（开会话时多几百次读目录），留着。

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use crate::setup::Paths;

/// 临时文件多久没动过才删：一个小时。
const TEMP_QUIET: Duration = Duration::from_secs(60 * 60);

/// 贴图暂存的文件多久没动过才删：一天。
const STAGED_QUIET: Duration = Duration::from_secs(24 * 60 * 60);

/// 这个进程清过了。
static SWEPT: AtomicBool = AtomicBool::new(false);

/// 头一回调的清一遍（见模块的说明），之后的不做。
#[optimize(size)]
pub fn sweep_once(paths: &Paths) {
    if crate::rescue::on() || SWEPT.swap(true, Ordering::AcqRel) {
        return;
    }
    // 2026-12-01 以前的版本留下的模型目录原文、名字索引、小文件是缓存，新的用不上：删掉（`catalog::upgrade`）。
    crate::catalog::upgrade(&crate::catalog::dir(&paths.cache));
    sweep(paths, std::process::id(), alive);
}

/// 清 `paths` 下的那几种：`me` 是自己的进程号，`alive` 判一个进程在不在。
#[optimize(size)]
fn sweep(paths: &Paths, me: u32, alive: fn(u32) -> bool) {
    let dead = |pid: u32| pid != me && !alive(pid);
    let names = [
        crate::catalog::META,
        crate::catalog::PROVIDERS,
        crate::catalog::ANSWERS_FILE,
        "models-dev.json",
        "models-dev.index",
        "models-dev.meta.json",
    ];
    files_in(&paths.cache.join("models"), TEMP_QUIET, &|name| {
        names
            .iter()
            .any(|known| catalog_temp(name, known).is_some_and(dead))
            || block_temp(name).is_some_and(dead)
    });
    files_in(&paths.data.join("blobs"), TEMP_QUIET, &|name| {
        number(
            name.strip_prefix(".attach.")
                .and_then(|r| r.strip_suffix(".tmp")),
        )
        .is_some_and(dead)
    });
    let pasted = paths.cache.join("tui").join("pasted");
    let Ok(entries) = std::fs::read_dir(&pasted) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        if is_dir && number(name.to_str()).is_some_and(dead) {
            let dir = entry.path();
            files_in(&dir, STAGED_QUIET, &staged);
            // 删空了才删得掉；里面还有认不得的就留着。
            let _ = std::fs::remove_dir(&dir);
        }
    }
}

/// 删 `dir` 里名字对得上 `doomed`、`quiet` 以上没动过的普通文件（不跟链接）。
#[optimize(size)]
fn files_in(dir: &Path, quiet: Duration, doomed: &dyn Fn(&str) -> bool) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let file = entry.file_type().is_ok_and(|t| t.is_file());
        if file && entry.file_name().to_str().is_some_and(doomed) && idle(&entry, now, quiet) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// `quiet` 以上没动过（照修改时刻）。读不出时刻的、时刻在以后的当刚动过。
#[optimize(size)]
fn idle(entry: &std::fs::DirEntry, now: SystemTime, quiet: Duration) -> bool {
    entry
        .metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|at| now.duration_since(at).ok())
        .is_some_and(|age| age >= quiet)
}

/// `.<known>.<进程号>-<序号>.tmp`（`catalog/meta.rs` 的 `temp`）：交回进程号。
#[optimize(size)]
fn catalog_temp(name: &str, known: &str) -> Option<u32> {
    let rest = name
        .strip_prefix('.')?
        .strip_prefix(known)?
        .strip_prefix('.')?;
    let (pid, n) = rest.strip_suffix(".tmp")?.split_once('-')?;
    number(Some(n))?;
    number(Some(pid))
}

/// `.catalog-p-<编号>-<散列>.tsv.<进程号>-<序号>.tmp`（一家的资料的临时文件）：交回进程号。
#[optimize(size)]
fn block_temp(name: &str) -> Option<u32> {
    let rest = name.strip_prefix(".catalog-p-")?;
    let (stem, tail) = rest.split_once(".tsv.")?;
    if stem.is_empty() || stem.contains('/') {
        return None;
    }
    catalog_temp(&format!(".x.{tail}"), "x")
}

/// 贴进来的图暂存的名字：16 个十六进制字、一个点、1 到 5 个小写字母或数字的扩展名（`clipboard/staging.rs` 照内容起的）。
#[optimize(size)]
fn staged(name: &str) -> bool {
    let Some((stem, ext)) = name.split_once('.') else {
        return false;
    };
    stem.len() == 16
        && stem
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && (1..=5).contains(&ext.len())
        && ext
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// 全是数字的、读得成进程号的。
#[optimize(size)]
fn number(text: Option<&str>) -> Option<u32> {
    let text = text?;
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// 这个进程还在不在：发一个空信号试试，没权限的也算在（同 `lm2-ui` 的 `clipboard/staging.rs`）。
#[optimize(size)]
fn alive(pid: u32) -> bool {
    use rustix::process::{Pid, test_kill_process};
    let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return false;
    };
    match test_kill_process(pid) {
        Ok(()) => true,
        Err(error) => error == rustix::io::Errno::PERM,
    }
}

#[cfg(test)]
mod tests;
