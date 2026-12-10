//! fork 子会话接着读父会话日志的那一截（从 `log.rs` 挪出来：那一份到了 500 行，2026-11-28 帮手八十四）。

use std::io;

use super::{Base, scan};

/// fork 子会话：扫父会话的日志，前 `base.lines` 行接在自己扫出来的前面（几样标记的行号跟着往后挪）。交回底子有几行、
/// 底子最后一行之后在父会话文件里的位置。父会话的日志比记着的短（被截过、换过）的，读不了。
pub(super) fn based(
    base: &Base,
    (lines, marked, contexts, settings): (
        &mut Vec<u64>,
        &mut Vec<usize>,
        &mut Vec<usize>,
        &mut Vec<usize>,
    ),
) -> io::Result<(usize, u64)> {
    let (mut head, head_end, mut m, mut c, mut s) = scan(&base.file)?;
    let n = base.lines;
    if head.len() < n {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the parent session log is shorter than where the fork started",
        ));
    }
    let end = head.get(n).copied().unwrap_or(head_end);
    head.truncate(n);
    for (own, from) in [(marked, &mut m), (contexts, &mut c), (settings, &mut s)] {
        from.retain(|&i| i < n);
        from.extend(own.iter().map(|&i| i + n));
        *own = std::mem::take(from);
    }
    head.append(lines);
    *lines = head;
    Ok((n, end))
}
