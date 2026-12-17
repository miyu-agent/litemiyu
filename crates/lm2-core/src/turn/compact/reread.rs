//! 压完重读（2026-11-27 帮手四十一，照旧程序内核 `kernel/session/rebuild.rs` 的 `reread_paths`、`rebuild`、`room`，引擎
//! `session/reread.rs`，组装 `assemble/render.rs` 的 `checkpoint_block`）：压掉的那一截里读过、改过的文件，最近的在前，挑几个
//! 重读一遍，原文接在摘要那一块代码写的几段后面（`<file path="…">…</file>`），模型压完不用再读一遍。
//!
//! 触发的条件同旧程序：这个模型的窗口不小于 32000（没写窗口的不重读）；候选是压掉的那一截里碰过的文件，尾巴（留着没压的那几行）
//! 里又碰过的不算，同一个文件换了写法的算一个，最多 10 个；照先后挑，单个不超过 5000 token、合计不超过 50000、加上以后压完的整份请求不超过压缩线的一半，
//! 挑满 5 个为止（技能的 `SKILL.md` 另算一组：单个 5000、合计 25000，不占这 5 个）；超过 20000 字节的、放不下的写进「太大没
//! 重读的」那一句，没有了、读不了、不是 UTF-8 的不提。重读的原文和那一句一起记进压缩那一条的 `notes`（旧程序另存成 blob），所以
//! 重开会话照样在。

use std::path::Path;

use super::super::Conn;
use super::super::estimate::tokens;
use crate::store::Session;

macro_rules! compaction_text {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/core/compaction/",
            $path
        ))
    };
}

const OPEN: &str = compaction_text!("restored-open.txt");
const CLOSE: &str = compaction_text!("restored-close.txt");
const TOO_LARGE: &str = compaction_text!("notes-too-large.txt");

/// 出厂的数（旧程序 `policy/rebuild.rs` 的 `REBUILD`）。
const FILES: usize = 5;
const FILE_TOKENS: u64 = 5_000;
const TOTAL: u64 = 50_000;
const MIN_WINDOW: u64 = 32_000;
const CANDIDATES: usize = 10;
const SKILL_TOKENS: u64 = 5_000;
const SKILL_TOTAL: u64 = 25_000;

/// 重读一份的结局（旧程序 `Reread`）。
enum Reread {
    Read(String),
    TooLarge,
    Unreadable,
}

/// 照先后重读 `paths`（模型给的写法，照会话的工作目录换成真实的位置，同文件工具），尾巴里碰过的（`tail`，真实的位置）跳过。
/// `room` 是还放得下多少 token（压缩线的一半减去不带重读的压完的整份请求）。交回「太大没重读的」那一句（接在代码写的几段
/// 后面）和重读的几份（接在最后）；窗口不够、没有可重读的是空的。
pub(super) fn restored(
    conn: &Conn,
    s: &Session,
    paths: &[String],
    upto: usize,
    room: Option<u64>,
) -> (String, String) {
    let Some(room) = room.filter(|_| conn.window.is_some_and(|w| w >= MIN_WINDOW)) else {
        return (String::new(), String::new());
    };
    let cwd = Path::new(&s.meta.cwd);
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(std::path::PathBuf::from);
    let mut tail = Vec::new();
    let mut buf = Vec::new();
    for i in upto..s.len() {
        if !s.log().skipped(i) && s.read(i, &mut buf).is_ok() {
            tail.extend(crate::record::tool_files(&buf).into_iter().map(|(p, _)| p));
        }
    }
    let real = |given: &str| crate::fs::resolve(cwd, home.as_deref(), given).ok();
    // 同一个文件换了写法的（`a.txt` 和它的绝对位置：`view` 的参数常写绝对位置，`apply_patch` 照记下的真实位置认，CT-6）只算最近的那一次。
    let mut candidates: Vec<(&String, std::path::PathBuf)> = Vec::new();
    for (given, r) in paths
        .iter()
        .filter_map(|given| real(given).map(|r| (given, r)))
    {
        if candidates.len() == CANDIDATES {
            break;
        }
        if !tail.contains(&r) && !candidates.iter().any(|(_, seen)| *seen == r) {
            candidates.push((given, r));
        }
    }
    let (mut files, mut total, mut skill_total, mut all) = (0usize, 0u64, 0u64, 0u64);
    let mut too_large = Vec::new();
    let mut blocks = String::new();
    for (given, path) in candidates {
        let skill = path.file_name().is_some_and(|n| n == crate::skills::FILE);
        if !skill && files == FILES {
            continue;
        }
        match one(&path, FILE_TOKENS.max(SKILL_TOKENS) * 4) {
            Reread::Read(text) => {
                let n = tokens(text.len() as u64);
                let fits = match skill {
                    true => n <= SKILL_TOKENS && skill_total.saturating_add(n) <= SKILL_TOTAL,
                    false => n <= FILE_TOKENS && total.saturating_add(n) <= TOTAL,
                } && all.saturating_add(n) <= room;
                if !fits {
                    too_large.push(given.clone());
                    continue;
                }
                all += n;
                if skill {
                    skill_total += n;
                } else {
                    files += 1;
                    total += n;
                }
                blocks.push_str(&crate::jobs::render::fill(OPEN, &[("path", given)]));
                blocks.push_str(&super::texts::defuse(
                    &text,
                    &["</file", "</conversation-checkpoint"],
                ));
                blocks.push_str(CLOSE);
            }
            Reread::TooLarge => too_large.push(given.clone()),
            Reread::Unreadable => {}
        }
    }
    let mut named = String::new();
    if !too_large.is_empty() {
        named = crate::jobs::render::fill(TOO_LARGE, &[("files", &too_large.join(", "))]);
    }
    (named, blocks)
}

/// 读一份（旧程序 `session/reread.rs` 的 `one`）：照「安全地打开」开，超过 `limit` 字节的报太大，不是 UTF-8 的读不到。
fn one(path: &Path, limit: u64) -> Reread {
    use std::io::Read;
    let Ok(file) = crate::fs::open_file(path) else {
        return Reread::Unreadable;
    };
    let mut bytes = Vec::new();
    if file
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .is_err()
    {
        return Reread::Unreadable;
    }
    if bytes.len() as u64 > limit {
        return Reread::TooLarge;
    }
    match String::from_utf8(bytes) {
        Ok(text) => Reread::Read(text),
        Err(_) => Reread::Unreadable,
    }
}

#[cfg(test)]
mod tests;
