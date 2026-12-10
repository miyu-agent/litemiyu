//! 输入历史追加一行时写到一半写不进（2026-11-28 审计第 4 条一并查的，帮手七十六）。

use std::io::Write;

/// 把 `bytes`（一整行）接在 `file` 后面。写到一半写不进的（盘满这一类）截掉写进去的那一截、交回 `None`：留着的话下一句接在它
/// 后面，两截合成读不懂的一行，下一句也跟着丢了（2026-11-28 审计第 4 条一并查的）。
pub(super) fn whole(file: &mut std::fs::File, bytes: &[u8]) -> Option<()> {
    let mut done = 0;
    while done < bytes.len() {
        match file.write(&bytes[done..]) {
            Ok(n) if n > 0 => done += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            _ => {
                if done > 0
                    && let Ok(now) = file.metadata()
                {
                    let _ = file.set_len(now.len().saturating_sub(done as u64));
                }
                return None;
            }
        }
    }
    Some(())
}
