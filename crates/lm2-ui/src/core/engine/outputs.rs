//! 读回正文里一步工具的输出（`Command::ToolOutput`，帮手三十四，2026-11-26；`transcript/output.rs`）：界面放掉了画不到的输出，
//! 人点开时照它在第几段、调用编号、这一段里同一个编号的第几个，在日志里那一段找那一条工具结果，交回它的输出。照位置读，同
//! 读回放掉的段（`reading.rs`）走同一份日志：正在说话的、只读打开的、切进去看着的子会话；应急模式的日志在内存里，读法一样。

use lm2_core::record::read::{Kind, Record};
use lm2_core::store::Log;

use super::{Engine, Update};

/// 工具结果那一行的开头（`lm2-core` 的 `record::tool_said` 第一格写 `k`）：别的行不用整行读成记录。
const TOOL_HEAD: &[u8] = br#"{"k":"tool""#;
/// 别的种类的行的开头。
const ANY_HEAD: &[u8] = br#"{"k":""#;

impl Engine {
    /// 会话 `session` 第 `piece` 段里调用 `call` 的第 `nth` 个结果：日志的第 `after` 行到第 `upto` 行以前里找，交回界面。
    pub(super) fn tool_output(
        &self,
        session: String,
        (piece, call, nth): (u32, String, u32),
        (after, upto): (u64, u64),
    ) {
        let text = match self.log_of(&session) {
            Some(log) => find(log, &call, nth, (after, upto)),
            None => Err("session log not read: the session is closed".to_string()),
        };
        let _ = (self.deliver)(Update::ToolOutput {
            session,
            piece,
            call,
            nth,
            text,
        });
    }
}

/// 日志的第 `after` 行到第 `upto` 行以前（读到日志末尾为止）里，调用编号是 `call` 的第 `nth` 条工具结果的输出。
pub(super) fn find(
    log: &Log,
    call: &str,
    nth: u32,
    (after, upto): (u64, u64),
) -> Result<String, String> {
    let end = usize::try_from(upto).unwrap_or(usize::MAX).min(log.len());
    let from = usize::try_from(after).unwrap_or(usize::MAX).min(end);
    let mut line = Vec::new();
    let mut seen = 0u32;
    for i in from..end {
        log.read(i, &mut line)
            .map_err(|e| format!("session log not read: {e}"))?;
        if line.starts_with(ANY_HEAD) && !line.starts_with(TOOL_HEAD) {
            continue;
        }
        let Ok(rec) = Record::parse(&line, false) else {
            continue;
        };
        if rec.kind != Kind::Tool || rec.id != call {
            continue;
        }
        if seen == nth {
            return Ok(rec.output);
        }
        seen += 1;
    }
    Err("session log not read: the tool result is not in the log".to_string())
}

#[cfg(test)]
mod tests;
