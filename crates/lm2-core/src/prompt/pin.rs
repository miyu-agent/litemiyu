//! 系统提示里的技能列表在会话头一句话时定下（阶段 3 的 P10；旧程序造会话时冻进快照的 `skills` 那一块）：记一条
//! `{"k":"skills","listing":"…"}`（一个都没有的不写 `listing`），不是消息，拼请求不读。系统提示照它写（[`crate::turn::Conn::pin`]），
//! 重开会话、换模型以后照旧是这一份；会话中途列表变了，回合开始在那一句前面交一份新的完整列表（[`changed`]，旧程序
//! `skills/watch.rs` 的 `tail`）。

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
const HEAD: &[u8] = br#"{"k":"skills""#;

/// 会话定下的那一份：最后一条还算数的 `skills` 记录里的列表（一个都没有的是 `Some(None)`）；还没定的是 `None`。
pub fn pinned(log: &Log) -> Option<Option<String>> {
    let line = log.setting("skills")?;
    let mut buf = Vec::new();
    log.read(line, &mut buf).ok()?;
    let mut listing = None;
    let mut src = &buf[..];
    lm2_json::Reader::new(&mut src)
        .object(&mut |k, r| match k {
            "listing" => r.string().map(|text| listing = Some(text)),
            _ => r.skip(),
        })
        .ok()?;
    Some(listing)
}

/// 定下的那一条。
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

/// 会话当中换了预设（2026-11-30，`/preset`）：照新的预设 `preset` 重新定下技能列表（和定下的那一份不一样的另记一条，系统提示下一个
/// 回合照它写，[`crate::turn::Conn::pin`]），清掉上一次量的指纹（下一个回合开始照有效历史再比一次：会话中途交过的列表和新定的
/// 不一样的再交一份，`facts.rs`）。还没定过的（这一步以前开的会话、无功能开的会话）不补记：系统提示每个回合照这时找得到的、
/// 照这时的预设写。换成无功能的、应急模式不找技能。
///
/// # Errors
///
/// 写不进日志。
pub fn repin(
    log: &Log,
    paths: &crate::setup::Paths,
    preset: &crate::presets::Chosen,
) -> std::io::Result<()> {
    if preset.is_bare() || crate::rescue::on() {
        return Ok(());
    }
    let Some(pinned) = pinned(log) else {
        return Ok(());
    };
    let doc = crate::setup::config(paths)
        .ok()
        .flatten()
        .unwrap_or_default();
    let (mut skills, _) = crate::skills::look(paths, &doc);
    // 列技能要读文件的工具（同 `facts.rs`、`Conn::pin`）。
    let reads = preset.allows("read");
    skills.retain(|s| reads && preset.allows(&crate::skills::feature_id(&s.head.name)));
    let now = crate::skills::listing(&skills);
    if now != pinned {
        log.append(&record(now.as_deref()))?;
    }
    *log.skills_stamp() = None;
    Ok(())
}
