//! 回合里压缩过以后补回合开始带的那几块（阶段 3；旧程序压完照有效历史查一遍的 `refresh_facts`；SY-1 起连本机、版本、用户身份、
//! 场所说明、技能列表、MCP 服务的说明，记忆的目录除外）：压掉了带着它们的那几句，
//! 压完的头一次请求照旧带上（[`crate::prompt::refreshed`]）。记一条 `facts`（紧跟着那一条压缩）：这一轮还没回答过的，排在触发
//! 这一轮的那一句前面（旧程序「压完再注入的事实照样和触发的那句放在一起」），回答过的照它在日志里的位置排（`body/plan.rs`）。

use std::path::Path;

use super::Conn;
use crate::prompt::{self, Identity};
use crate::record::{self, Record};
use crate::store::Session;

/// 刚记下一条压缩：有要补的就补一条。`replied` 是这一轮已经有过回答。
pub(super) fn after_compaction(s: &Session, conn: &Conn, cwd: &Path, replied: bool) {
    let mcp = conn.mcp_blocks();
    let who = Identity {
        cwd,
        session: &s.meta.id,
        provider: &conn.provider_shown,
        model: &conn.model,
        effort: conn.effort(),
        paths: conn.paths(),
        model_after: false,
        preset: conn.preset(),
        venue: conn.venue(),
        mcp: (!conn.preset().is_bare()).then_some(&mcp[..]),
    };
    let Some(context) = prompt::refreshed(s.log(), &who) else {
        return;
    };
    let before = (!replied).then(|| trigger(s)).flatten();
    // 写不进去的话这一次请求里没有这几行，下一个回合开始照旧补。
    let _ = s.append(&prompt::refreshed_record(&context, before));
}

/// 记下一条换掉前 `upto` 行的压缩以后要补的那几行、排在哪一句前面（[`after_compaction`] 会记的那一条，压完估的用量要算上它，
/// `compact.rs`）。会话的工作目录照 `meta.json` 记的。
pub(super) fn pending(s: &Session, conn: &Conn, upto: usize) -> Option<(String, Option<usize>)> {
    let cwd = Path::new(&s.meta.cwd);
    let mcp = conn.mcp_blocks();
    let who = Identity {
        cwd,
        session: &s.meta.id,
        provider: &conn.provider_shown,
        model: &conn.model,
        effort: conn.effort(),
        paths: conn.paths(),
        model_after: false,
        preset: conn.preset(),
        venue: conn.venue(),
        mcp: (!conn.preset().is_bare()).then_some(&mcp[..]),
    };
    let context = prompt::refreshed_from(s.log(), &who, upto)?;
    // 这一轮还没回答过的排在触发它的那一句前面；认不出那一句的（回答过了）照位置排在最后。
    Some((context, trigger(s)))
}

/// 触发这一轮的那一句：最近一次回答带上的那几行以后，头一句还算数的你说的话。
fn trigger(s: &Session) -> Option<usize> {
    let log = s.log();
    let mut buf = Vec::new();
    let mut heard = 0;
    for i in (0..s.len()).rev() {
        if log.skipped(i) || s.read(i, &mut buf).is_err() {
            continue;
        }
        if buf.starts_with(br#"{"k":"assistant""#) {
            heard = Record::parse(&buf, true)
                .ok()
                .and_then(|r| r.timing)
                .map_or(i + 1, |t| t.seen as usize);
            break;
        }
    }
    (heard..s.len())
        .find(|&i| !log.skipped(i) && s.read(i, &mut buf).is_ok() && record::is_user(&buf))
}
