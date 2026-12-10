//! 载入旧会话时把日志从头报给编辑器（`session/load` 要的重放，照 litemiyu `cli/acp/session.rs` 的 `replay`、`replay_log`）：
//! 一行一行读、读完就放，不另存。比平常多报一样：你说过的话（`user_message_chunk`；平常那一句是编辑器自己发来的）。撤掉了、
//! 退回了的行不报；确认、提问是过去的事，不办。压缩、清空、换模型这些标记不报。
//!
//! 分段重放（PG-1，`pages.rs`）只报日志的几段行，一行怎么报同整份重放（[`Lines`]，两处共用）。

use std::path::Path;

use lm2_core::record::read::Kind;
use lm2_core::record::{Record, Usage};
use lm2_core::store::Log;
use lm2_ui::json::Value;

use super::rpc::Rpc;
use super::wire::{call_id, chunk, tool_call, tool_done};
use crate::cli::ask::steps::Human;

/// 把日志 `log` 报给编辑器（`report` 是假的只读账，`session/resume` 用）：交回读到的每次回答的用量（会话的账照它算）。读不了的
/// 一行跳过。
pub fn replay(
    rpc: &Rpc,
    session: &str,
    cwd: &Path,
    human: &Human,
    log: &Log,
    report: bool,
) -> Vec<Usage> {
    let mut used = Vec::new();
    let mut lines = Lines::new(cwd, human);
    let mut buf = Vec::new();
    for i in 0..log.len() {
        if log.skipped(i) || log.read(i, &mut buf).is_err() {
            continue;
        }
        let Ok(rec) = Record::parse(&buf, !report) else {
            continue;
        };
        if rec.kind == Kind::Assistant {
            used.push(rec.usage);
        }
        if report {
            lines.line(i, rec, &mut |update| rpc.update(session, update));
        }
    }
    used
}

/// 一行一行报成 `session/update`（整份重放、分段重放共用）：记着回答里开了、还没见到结果的调用（报给编辑器的编号、工具名、
/// 参数原文、模型起的编号），结果那一条照它报。
pub struct Lines<'a> {
    cwd: &'a Path,
    human: &'a Human,
    calls: Vec<(String, String, String, String)>,
}

impl<'a> Lines<'a> {
    pub fn new(cwd: &'a Path, human: &'a Human) -> Lines<'a> {
        Lines {
            cwd,
            human,
            calls: Vec::new(),
        }
    }

    /// 报日志第 `i` 行（从 0 数）的记录 `rec`：报出的每一条交给 `out`。
    pub fn line(&mut self, i: usize, rec: Record, out: &mut dyn FnMut(Value)) {
        let (cwd, human) = (self.cwd, self.human);
        match rec.kind {
            Kind::User => {
                let said = match &rec.shell {
                    Some(shell) => shell.command.as_str(),
                    None => rec.text.as_str(),
                };
                if !said.is_empty() {
                    out(chunk("user_message_chunk", said));
                }
            }
            Kind::Tool => {
                let at = self.calls.iter().position(|c| c.3 == rec.id);
                let (id, name, args, _) = at.map_or_else(
                    || {
                        (
                            rec.id.clone(),
                            rec.name.clone(),
                            String::new(),
                            String::new(),
                        )
                    },
                    |at| self.calls.remove(at),
                );
                out(tool_done(cwd, (&id, &name, &args), rec.ok, &rec.output));
            }
            Kind::Assistant => {
                if !rec.reasoning.is_empty() {
                    out(chunk("agent_thought_chunk", &rec.reasoning));
                }
                if !rec.text.is_empty() {
                    out(chunk("agent_message_chunk", &rec.text));
                }
                for call in rec.calls {
                    let id = call_id(i, &call.id);
                    out(tool_call(human, cwd, (&id, &call.name, &call.args)));
                    self.calls.push((id, call.name, call.args, call.id));
                }
            }
            _ => {}
        }
    }
}

/// 报日志第 `from` 到 `to` 行（半开）里没跳过的（分段重放的一轮）：报出的每一条交给 `out`。
pub fn range(
    log: &Log,
    (from, to): (usize, usize),
    lines: &mut Lines<'_>,
    out: &mut dyn FnMut(Value),
) {
    let mut buf = Vec::new();
    for i in from..to.min(log.len()) {
        if log.skipped(i) || log.read(i, &mut buf).is_err() {
            continue;
        }
        if let Ok(rec) = Record::parse(&buf, false) {
            lines.line(i, rec, out);
        }
        // 一行特别长的（大的命令输出）读完了不留着那一大块。
        if buf.capacity() > 256 * 1024 {
            buf = Vec::new();
        }
    }
}
