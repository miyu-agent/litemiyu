//! 载入旧会话时把日志从头报给编辑器（`session/load` 要的重放，照 litemiyu `cli/acp/session.rs` 的 `replay`、`replay_log`）：
//! 一行一行读、读完就放，不另存。比平常多报一样：你说过的话（`user_message_chunk`；平常那一句是编辑器自己发来的）。撤掉了、
//! 退回了的行不报；确认、提问是过去的事，不办。压缩、清空、换模型这些标记不报。
//!
//! 分段重放（PG-1，`pages.rs`）只报日志的几段行，一行怎么报同整份重放（[`Lines`]，两处共用）。

use std::path::Path;

use lm2_core::record::Record;
use lm2_core::record::read::Kind;
use lm2_core::store::Log;
use lm2_ui::json::Value;

use super::rpc::Rpc;
use super::wire::{call_id, chunk, tool_call, tool_done};
use crate::cli::ask::steps::Human;

/// 把日志 `log` 报给编辑器。读不了的一行跳过。
pub fn replay(rpc: &Rpc, session: &str, cwd: &Path, human: &Human, log: &Log) {
    let mut lines = Lines::new(cwd, human);
    let mut buf = Vec::new();
    for i in 0..log.len() {
        if log.skipped(i) || log.read(i, &mut buf).is_err() {
            continue;
        }
        let Ok(rec) = Record::parse(&buf, false) else {
            continue;
        };
        lines.line(i, rec, &mut |update| rpc.update(session, update));
    }
}

/// 一行一行报成 `session/update`（整份重放、分段重放共用）：记着回答里开了、还没见到结果的调用（报给编辑器的编号、工具名、
/// 参数原文、模型起的编号），结果那一条照它报。
pub struct Lines<'a> {
    cwd: &'a Path,
    human: &'a Human,
    calls: Vec<(String, String, String, String)>,
    /// 回答里每一次调用在第几行（模型起的编号、行）：内层调用（CT-5）的编号照外层那一次的行。最近的在后。
    outer: Vec<(String, usize)>,
    /// 经命令派的子代理（`tool agent`，CT-5）的任务编号：交给命令的那一份报告（`k` 是 `job`、`quiet`）不当你说的话报，命令的
    /// 输出里已经有它。
    commanded: Vec<String>,
}

impl<'a> Lines<'a> {
    pub fn new(cwd: &'a Path, human: &'a Human) -> Lines<'a> {
        Lines {
            cwd,
            human,
            calls: Vec::new(),
            outer: Vec::new(),
            commanded: Vec::new(),
        }
    }

    /// 报日志第 `i` 行（从 0 数）的记录 `rec`：报出的每一条交给 `out`。
    pub fn line(&mut self, i: usize, rec: Record, out: &mut dyn FnMut(Value)) {
        let (cwd, human) = (self.cwd, self.human);
        match rec.kind {
            // 交给 `tool agent` 那条命令的报告（CT-5）：命令的输出里有，不再当你说的话报一遍。
            Kind::User
                if rec
                    .job
                    .as_ref()
                    .is_some_and(|n| n.agent && n.quiet && self.commanded.contains(&n.job)) => {}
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
                    self.outer.push((call.id.clone(), i));
                    out(tool_call(human, cwd, (&id, &call.name, &call.args)));
                    self.calls.push((id, call.name, call.args, call.id));
                }
            }
            // 经通道办的内层调用（CT-5）：同看着办的时候，一张卡片开头、一张结果。
            Kind::Inner => {
                let line = self
                    .outer
                    .iter()
                    .rev()
                    .find(|(id, _)| *id == rec.parent)
                    .map_or(i, |o| o.1);
                let id = call_id(line, &rec.id);
                // 补丁里的相对路径照调用时的目录补全（CT-9d）；没记的照会话的工作目录。
                let there = Path::new(&rec.cwd);
                let here = if there.is_absolute() { there } else { cwd };
                out(tool_call(human, here, (&id, &rec.name, &rec.args)));
                out(tool_done(
                    cwd,
                    (&id, &rec.name, &rec.args),
                    rec.ok,
                    &rec.output,
                ));
                if rec.name == "subagent"
                    && let Some(job) = rec.said.as_ref().and_then(|s| {
                        s.fields
                            .iter()
                            .find(|(k, _)| k == "job")
                            .map(|(_, v)| v.clone())
                    })
                {
                    self.commanded.push(job);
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
