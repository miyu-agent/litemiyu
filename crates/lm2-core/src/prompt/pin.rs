//! 技能列表（阶段 3 的 P10）。SY-1（2026-12-13）起不进系统提示：是用户一侧的事实（[`super::facts`]）。有效历史里还没有列表的
//! （会话的头一轮、压缩和撤销拿走了、以前开的会话列表在系统提示里）交原文（`skills/open.txt` 那一行接每个技能一行）；有效历史里
//! 最近的那一份和这时的不一样的，交一份外壳里的完整列表（[`changed`]，旧程序 `skills/watch.rs` 的 `tail`），一个都没有了的说一句。
//! 以前会话头一句话时记一条 `{"k":"skills","listing":"…"}`（「定下的那一份」，系统提示照它写）；现在不记、不读，迁移工具照旧写
//! （`record`），旧日志里的那一条照设置行跳过。

use crate::store::Log;

/// 新列表的外壳、一个都没有了的那一句。
const CHANGED_OPEN: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/skills/changed-open.txt"
));
const CHANGED_CLOSE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/skills/changed-close.txt"
));
const NONE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/skills/none.txt"
));

/// 记下的那一条的开头。
#[cfg(feature = "migrate")]
const HEAD: &[u8] = br#"{"k":"skills""#;

/// 定下的那一条（只给迁移工具：旧程序的会话快照里冻着的那一份照旧记下）。
#[cfg(feature = "migrate")]
pub(super) fn record(listing: Option<&str>) -> Vec<u8> {
    let mut out = HEAD.to_vec();
    if let Some(listing) = listing {
        out.extend_from_slice(br#","listing":"#);
        // 写进 Vec 不会出错。
        let _ = lm2_json::Writer::new(&mut out).string(listing);
    }
    out.push(b'}');
    out
}

/// 列表变了的那一块：外壳里的完整列表，一个都没有了的说一句；以换行结尾。
pub(super) fn changed(now: Option<&str>) -> String {
    let body = now.unwrap_or(NONE.trim_end());
    format!("{CHANGED_OPEN}{body}\n{CHANGED_CLOSE}")
}

/// 外壳的头一行、收尾一行（[`super::facts`] 照它们认出一块）。
pub(super) fn open_line() -> &'static str {
    CHANGED_OPEN
}
pub(super) fn close_line() -> &'static str {
    CHANGED_CLOSE
}

/// 一块里的列表（外壳里面那几行，去掉最后的换行）：是「一个都没有了」那一句的是 `None`。
pub(super) fn listing_of(inner: &str) -> Option<String> {
    let inner = inner.strip_suffix('\n').unwrap_or(inner);
    (inner != NONE.trim_end()).then(|| inner.to_owned())
}

/// 原文那一份的头一行（`skills/open.txt`，以换行结尾）：后面跟着的、`- ` 开头的几行是一个个技能（[`crate::skills::listing`]：每一项
/// 照模板转义成一行）。
pub(super) fn raw_open_line() -> &'static str {
    crate::skills::OPEN
}

/// 会话当中换了预设（2026-11-30，`/preset`）：忘掉上一次量的指纹和照它列出来的那一份（[`crate::store::Log::skills_stamp`]），
/// 下一个回合开始照新的预设再找一遍，和有效历史里最近交过的那一份不一样的再交一份（`facts.rs`）。
pub fn forget(log: &Log) {
    *log.skills_stamp() = None;
}
