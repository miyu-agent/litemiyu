//! 现在上下文里装了多少（底栏、侧边栏、`/status` 的上下文那一格）：照日志里还算数的那几行认，同界面一路收推送时的规矩——
//! 最近一条报了用量的回答的输入加输出；它前面最近一次压缩、清空以后没有的，照压缩记的压完估的数，清空的是 0。撤回、恢复、
//! 重做不发请求、不报用量，做完照这里当场交一个数（[`crate::core::Push::Context`]），不等下一句话的回答。重开会话补发完了
//! 也照这里交一次：补发照先后收每一条回答的用量，撤掉了的那一轮的也收了。

use lm2_core::record::Usage;
use lm2_core::record::read::{Kind, Record};
use lm2_core::store::Log;

/// 前 `upto` 行里跳过的几行不算，从末尾往前认；读不了日志的是 `None`。
pub(super) fn now(log: &Log, upto: usize) -> Option<u64> {
    let len = upto.min(log.len());
    let checkpoint = log.checkpoint(len);
    let low = checkpoint.map_or(0, |c| c.line + 1);
    let mut buf = Vec::new();
    for i in (low..len).rev() {
        if log.skipped(i) {
            continue;
        }
        log.read(i, &mut buf).ok()?;
        if !buf.starts_with(br#"{"k":"assistant""#) {
            continue;
        }
        match Record::parse(&buf, true) {
            Ok(rec) if rec.usage != Usage::default() => {
                return Some(rec.usage.input + rec.usage.output);
            }
            _ => {}
        }
    }
    match checkpoint {
        Some(c) if !c.clear => {
            log.read(c.line, &mut buf).ok()?;
            let rec = Record::parse(&buf, true).ok()?;
            Some(if rec.kind == Kind::Compact {
                rec.after
            } else {
                0
            })
        }
        _ => Some(0),
    }
}
