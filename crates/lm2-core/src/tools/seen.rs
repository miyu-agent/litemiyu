//! 模型看过的文件（2026-11-27 帮手四十一，照旧程序 `tool.rs` 的 `Seen`、`session/effects.rs`、`basesystem/shell/touched.rs`）：
//! 真实的位置 → 她看到的整份内容的哈希（SHA-256）。`read` 读到的记读的时候的哈希，`write`、`edit` 写过的记写好的；`write`、`edit`
//! 改一个已经在了的文件之前照它核对（[`super::common::stale`]）：看过、可现在的内容不一样的不改；没看过的 `edit` 照改，`write`
//! 不写、叫她先读（[`super::common::not_read`]，2026-11-28 帮手八十五）。
//!
//! 记在日志里：每条工具结果另记这一步读过、写过的（`files`，[`crate::record::tool_with`]）；回合里照日志里没撤掉的那几条重建
//! （[`crate::turn`] 的 `seen`），所以重开会话、`ask -c`、压缩以后都还在（同旧程序：压缩不清它，撤掉的那几轮里的不算）。
//!
//! 前台的 `shell` 跑完（到时被杀的也算，被叫停的、挪到后台的不算）：她看过的文件里修改时刻、大小变了的重读、算哈希，和她看过的
//! 不一样的照新的记（[`after_shell`]）：命令改了的当是她自己改的，`edit`、`write` 不要她重读。命令跑着时人在别处改了的也这样
//! 记（分不出是谁改的），之后她照先前读到的整份 `write` 回去不拦：审计丁 1 的这一半还留着，要另外设计。命令新建的文件不在这张
//! 表里（只重看她看过的），`write` 盖它之前要先读。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::Done;

/// 她看过的文件。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen(BTreeMap<PathBuf, String>);

/// 修改时刻和大小。
type Stamp = (SystemTime, u64);

/// 命令起来之前她看过的那些文件：路径、她看过的哈希、那时的修改时刻和大小。
pub struct Before(Vec<(PathBuf, String, Option<Stamp>)>);

impl Seen {
    /// 一个文件她看过的哈希。
    pub fn get(&self, path: &Path) -> Option<&str> {
        self.0.get(path).map(String::as_str)
    }

    /// 记下一步读过、写过的（后来的盖掉先前的）。
    pub fn note(&mut self, files: &[(PathBuf, String)]) {
        for (path, hash) in files {
            self.0.insert(path.clone(), hash.clone());
        }
    }

    /// 有几个。
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// 每个文件这一刻的修改时刻和大小（不读内容）。
    pub fn stamps(&self) -> Before {
        Before(
            self.0
                .iter()
                .map(|(path, hash)| (path.clone(), hash.clone(), stamp(path)))
                .collect(),
        )
    }
}

/// 前台命令跑完了：修改时刻、大小变了的重读，内容和她看过的不一样的记进这一步（不在了、不是文件、读不了的不记）。只认跑完了的
/// （没跑完、被叫停、挪到后台的那几种结果原样交回）。
pub fn after_shell(mut done: Done, before: Before) -> Done {
    let finished = done.said.as_ref().is_some_and(|s| {
        matches!(
            s.key,
            "shell/quiet" | "shell/done" | "shell/exited" | "shell/signal" | "shell/timed-out"
        )
    });
    if !finished {
        return done;
    }
    for (path, seen, then) in before.0 {
        if stamp(&path).is_none_or(|now| Some(now) == then) {
            continue;
        }
        let Ok(hash) = file_sha256(&path) else {
            continue;
        };
        if hash != seen {
            done.saw(path, hash);
        }
    }
    done
}

/// 一个文件整份内容的 SHA-256（十六进制），边读边算（2026-11-28 帮手七十一：原来整份读进内存再算，命令改过的大文件在 32 位上
/// 一两 GB 就分配不出来、跳过不记，64 位上也白占一份文件那么大的内存）。
fn file_sha256(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut h = crate::drivers::media::Hasher::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        match file.read(&mut chunk) {
            Ok(0) => return Ok(h.finish()),
            Ok(n) => h.update(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// 一个普通文件的修改时刻和大小；不在的、不是文件的是空的。
fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    meta.is_file()
        .then_some((meta.modified().ok()?, meta.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_steps_override_earlier_ones() {
        let mut seen = Seen::default();
        seen.note(&[(PathBuf::from("/a"), "1".into())]);
        seen.note(&[
            (PathBuf::from("/a"), "2".into()),
            (PathBuf::from("/b"), "3".into()),
        ]);
        assert_eq!(seen.get(Path::new("/a")), Some("2"));
        assert_eq!(seen.len(), 2);
    }

    /// 边读边算的和整份算的一样：跨过几个 64 kB 的块，开头、中间、结尾都是多字节的字（中文、表情、组合字），块的边界落在字中间。
    #[test]
    fn a_file_is_hashed_in_chunks_like_the_whole() {
        let dir = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/seen"
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建得了");
        let mut text = String::from("开头😀é́");
        while text.len() < 3 * 64 * 1024 + 7 {
            text.push_str("中间的字🙂e\u{301}");
        }
        text.push_str("结尾是中文");
        let path = dir.join("big.txt");
        std::fs::write(&path, &text).expect("写得了");
        assert_eq!(
            file_sha256(&path).expect("读得了"),
            crate::drivers::media::sha256(text.as_bytes())
        );
        assert!(file_sha256(&dir.join("nothing")).is_err());
        std::fs::write(&path, "").expect("写得了");
        assert_eq!(
            file_sha256(&path).expect("读得了"),
            crate::drivers::media::sha256(b"")
        );
    }
}
