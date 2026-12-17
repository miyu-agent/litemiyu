//! 把算好的几个文件写下去（CT-2）：照头一次碰到的先后一个一个写，每一个都先写临时文件再改名（[`crate::fs::replace`]），删的
//! 直接删。写到一半出错的，把前面写过的还原：原来有的写回原来的内容，原来没有的删掉；还原不了的在结果里列出哪些改了、哪些没改。

use super::{Done, Entry};
use crate::tools::{common, said, say};

/// 写一个：现在的内容写下去，删掉的删掉；本来就没有、现在也没有的什么都不做。删链接的（[`Entry::link`]）先删链接本身，
/// 同一个补丁里又在这个路径上新建的再照新文件写。
fn put(entry: &Entry) -> std::io::Result<()> {
    if entry.link.is_some() {
        gone(&entry.real)?;
    }
    match &entry.now {
        Some(bytes) => {
            if let Some(dir) = entry.real.parent()
                && !dir.exists()
            {
                std::fs::create_dir_all(dir)?;
            }
            crate::fs::replace(&entry.real, bytes)
        }
        None => gone(&entry.real),
    }
}

/// 删一个（不跟链接）；本来就没有的不算错。
fn gone(real: &std::path::Path) -> std::io::Result<()> {
    match std::fs::remove_file(real) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// 还原一个：原来有的写回去，原来没有的删掉；删过的链接照原来指的重建。
fn restore(entry: &Entry) -> std::io::Result<()> {
    if let Some(target) = &entry.link {
        gone(&entry.real)?;
        return std::os::unix::fs::symlink(target, &entry.real);
    }
    match &entry.original {
        Some(bytes) => crate::fs::replace(&entry.real, bytes),
        None => gone(&entry.real),
    }
}

/// 全部写下去；有一个写不了的，还原前面写过的，交回出错的结果。
pub(super) fn commit(entries: &[Entry]) -> Result<(), Done> {
    for (at, entry) in entries.iter().enumerate() {
        let Err(error) = put(entry) else {
            continue;
        };
        let mut done = common::write_failed(&entry.given, &error);
        let error = error.to_string();
        // 倒着还原；还原不了的还是改过的。
        let stuck: Vec<&Entry> = entries[..at]
            .iter()
            .rev()
            .filter(|e| restore(e).is_err())
            .collect();
        if stuck.is_empty() {
            done.output
                .push_str(&say(text!("apply_patch/rolled-back.txt"), &[]));
            done.said = Some(said("apply_patch/rolled-back", &[("error", error)]));
            return Err(done);
        }
        let changed: Vec<&str> = stuck.iter().rev().map(|e| e.given.as_str()).collect();
        let unchanged: Vec<&str> = entries
            .iter()
            .filter(|e| !stuck.iter().any(|s| std::ptr::eq(*s, *e)))
            .map(|e| e.given.as_str())
            .collect();
        done.output.push_str(&say(
            text!("apply_patch/partial.txt"),
            &[
                ("changed", &changed.join(", ")),
                ("unchanged", &unchanged.join(", ")),
            ],
        ));
        done.said = Some(said("apply_patch/partial", &[("error", error)]));
        return Err(done);
    }
    Ok(())
}
