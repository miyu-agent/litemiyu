//! 回合开始看技能变没变（照旧程序 `lm-engine/src/skills/watch.rs`、`session/actor/skills.rs`）：不起文件监视，先量一个小指纹
//! （[`Stamp`]），和这个会话上一次量的一样就当没变，什么都不读；不一样的再找一遍（[`again`]）。只看人放的那一处：自带的在会话的
//! 头一句话时写好，中途不变。上一次的指纹记在会话的日志上（[`crate::store::Log::skills_stamp`]，只在内存里）：重开的会话还没有，
//! 头一个回合再找一遍（关着时可能变了）。

use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;

use super::{FILE, Skill, feature_id, find};
use crate::setup::Paths;
use crate::toml::{self, Value};

/// 量过的指纹和照它、照会话的预设列出来的那一份（[`super::listing`]；一个都没有的是 `None`）：记在会话的日志上
/// （[`crate::store::Log::skills_stamp`]），指纹没变的照这一份，不再找（SY-1，`prompt/facts.rs`）。
pub type Seen = (Stamp, Option<String>);

/// 一个 `SKILL.md` 的样子：inode、修改时刻（秒、纳秒）、大小。工具写文件是写临时文件再改名，inode 跟着换。
type Look = (u64, i64, i64, u64);

/// 人放技能的文件夹这一刻的指纹和技能的开关：一样的就当没变。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    /// 文件夹里的每一项（照名字排）和它的 `SKILL.md`（没有、读不了的没有）。
    entries: Vec<(OsString, Option<Look>)>,
    /// 配置里写了的 `features.skill-<名字>`（同旧程序 `switches::of` 只留 `skill-` 开头的）。
    switches: Vec<(String, bool)>,
}

impl Stamp {
    /// 照这一刻的文件夹和配置 `doc` 量一个：只列目录、看文件的样子，不读文件；文件夹不在的照空的。
    pub fn of(paths: &Paths, doc: &toml::Doc) -> Stamp {
        let dir = paths.skills();
        let mut entries: Vec<(OsString, Option<Look>)> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| {
                let name = entry.file_name();
                // 跟着链接看（技能的文件夹可以是链接）。
                let look = std::fs::metadata(dir.join(&name).join(FILE))
                    .ok()
                    .map(|meta| (meta.ino(), meta.mtime(), meta.mtime_nsec(), meta.size()));
                (name, look)
            })
            .collect();
        entries.sort();
        let mut switches: Vec<(String, bool)> = doc
            .entries
            .iter()
            .filter_map(|(path, value)| match (path.as_slice(), value) {
                ([features, id], Value::Bool(on))
                    if features == "features" && id.starts_with(&feature_id("")) =>
                {
                    Some((id.clone(), *on))
                }
                _ => None,
            })
            .collect();
        switches.sort();
        Stamp { entries, switches }
    }
}

/// 变了以后照 `doc` 里的开关再找一遍（同会话头一句话时的 [`super::look`]，不再写自带的）：开着的技能。
pub fn again(paths: &Paths, doc: &toml::Doc) -> Vec<Skill> {
    find(paths)
        .0
        .into_iter()
        .filter(|s| crate::mcp::config::switched_on(doc, &feature_id(&s.head.name)))
        .collect()
}
