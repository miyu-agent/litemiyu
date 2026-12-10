//! 第二遍：照第一遍记下的骨架（[`Skeleton`]），把旧日志一条条换成新主干的记录，边读边写进新日志。每一条记录都经 `lm2-core` 里
//! 主程序自己写日志的那些函数写出来（[`lm2_core::record`]、[`lm2_core::migrate`]），写法不会走样；只把记录末尾的时刻 `at`
//! 换成旧事件的时刻（[`stamp`]）。
//!
//! 行号的对照：旧程序照事件的序号说「请求带上了前几条」（`seen`）、「压缩换掉了第几条以前的」（`upto`），新日志照行说。每一条
//! 事件开始处理时记下新日志这时有几行（`start`），出了一行的事件另记它的行号（`line`）；`seen`、`upto` 照 `start[序号 + 1]` 换，
//! 撤回的几段照拿走的那几条事件的行号连成段。

mod reply;
mod rest;

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use lm2_core::record;
use lm2_core::store::Log;

use crate::json;
use crate::old::{self, Event, Problem};
use crate::skeleton::{self, Skeleton};

/// 记下的行号里「没有」。
const NONE: u32 = u32::MAX;

/// 写新日志的那一头。
pub struct Convert<'a> {
    log: &'a Log,
    sk: &'a Skeleton,
    /// 数据目录里的 blob（附的图、重读的文件、策略快照）。
    blobs: PathBuf,
    /// 序号 → 处理它之前新日志有几行；序号 → 它出的第一行。下标是序号减一。
    start: Vec<u32>,
    line: Vec<u32>,
    /// 旧的调用编号 → 新日志里的调用编号、工具名、子代理的子会话（结果的「给人看的那一句」要它）。
    calls: HashMap<String, (String, String)>,
    reply: Option<reply::Pending>,
    tools: rest::Results,
    /// 人用 `!` 打的命令：那一句的序号 → 命令行（等它的 `shell.ran`）。
    shells: HashMap<u64, String>,
    /// 这一轮最近一次请求出的错：种类、原话。
    failure: Option<(String, String)>,
    /// 从别处来、给人看的那一句的键（`said` 要 `'static` 的字）：一种只留一份。
    interned: HashMap<String, &'static str>,
    /// 重做：旧的命令编号 → 新日志里撤回和重发的那句话共用的 `cause`。
    redo: HashMap<String, String>,
    /// 撤回记下的那一轮和跳过的几段（照 `turn.reverted` 的序号）。
    undone: rest::Undone,
    /// 只转到第几条为止（数 fork 子会话接着父会话的前几行时用）。
    until: u64,
    /// 最近一次摘要请求的输入、输出（token）：压缩那一条照它写压之前、压完的用量。
    summary: Option<(u64, u64)>,
    /// 第一条事件的序号（fork 的子会话接着父会话的序号）。
    first: u64,
    /// fork 的子会话：新日志前面接着父会话新日志的几行（自己的行号从它往后数），父会话那几条事件处理以前的行数。
    base: Base,
}

/// fork 子会话的底子：父会话新日志的前几行有多少行、父会话每条事件处理以前的行数、那时父会话收着的调用编号（子会话一开头替
/// 父会话那一步的调用记了占位的结果）。
#[derive(Debug, Default)]
pub struct Base {
    pub lines: usize,
    pub start: Vec<u32>,
    pub calls: HashMap<String, (String, String)>,
}

/// 第 `seq` 条（父会话的那几条，从 1 数）在父会话 `Base::start` 里的下标；0 和 32 位上装不进 `usize` 的是 `None`（原来
/// `seq as usize` 在 32 位上把大于 2³² 的序号截成小数，取到父会话里另一条的位置，2026-11-28 帮手七十一）。
fn parent_index(seq: u64) -> Option<usize> {
    usize::try_from(seq).ok()?.checked_sub(1)
}

/// 把记录末尾的 `"at":<毫秒>}` 换成 `at`；末尾不是这个样子的（不带时刻的几种标记）原样交回。
pub fn stamp(mut rec: Vec<u8>, at: u64) -> Vec<u8> {
    let Some(close) = rec.len().checked_sub(1).filter(|&i| rec[i] == b'}') else {
        return rec;
    };
    let digits = rec[..close]
        .iter()
        .rev()
        .take_while(|b| b.is_ascii_digit())
        .count();
    let head = close - digits;
    if digits == 0 || !rec[..head].ends_with(br#","at":"#) {
        return rec;
    }
    rec.splice(head..close, at.to_string().into_bytes());
    rec
}

impl<'a> Convert<'a> {
    pub fn new(log: &'a Log, sk: &'a Skeleton, data: &Path, base: Base) -> Convert<'a> {
        let n = usize::try_from(sk.tail.count()).unwrap_or(0);
        Convert {
            log,
            sk,
            blobs: data.join("blobs"),
            start: vec![NONE; n + 1],
            line: vec![NONE; n + 1],
            calls: base.calls.clone(),
            reply: None,
            tools: rest::Results::default(),
            shells: HashMap::new(),
            failure: None,
            interned: HashMap::new(),
            redo: HashMap::new(),
            undone: rest::Undone::new(),
            until: u64::MAX,
            summary: None,
            first: sk.tail.first.max(1),
            base,
        }
    }

    /// 第 `seq` 条在 `start`、`line` 里的下标。
    fn slot(&self, seq: u64) -> Option<usize> {
        usize::try_from(seq.checked_sub(self.first)?).ok()
    }

    /// 新日志现在有几行（fork 的子会话连着接过来的父会话那几行）。
    fn len(&self) -> usize {
        self.base.lines + self.log.len()
    }

    /// 写一行：时刻换成 `at`，记下它是第 `seq` 条事件出的。
    fn emit(&mut self, seq: u64, rec: Vec<u8>, at: u64) -> io::Result<()> {
        let i = self.base.lines + self.log.append(&stamp(rec, at))?;
        if let Some(k) = self.slot(seq)
            && let Some(slot) = self.line.get_mut(k)
            && *slot == NONE
        {
            *slot = u32::try_from(i).unwrap_or(NONE);
        }
        Ok(())
    }

    /// 处理第 `seq` 条以前新日志有几行（旧的「前几条」换成新的「前几行」）：父会话的那几条照父会话的算，超出的照现在的行数。
    fn lines_before(&self, seq: u64) -> usize {
        let at = match self.slot(seq) {
            Some(k) => self.start.get(k).copied().unwrap_or(NONE),
            None => self
                .base
                .start
                .get(parent_index(seq).unwrap_or(usize::MAX))
                .copied()
                .unwrap_or(self.base.lines as u32),
        };
        if at == NONE { self.len() } else { at as usize }
    }

    /// 第 `seq` 条事件出的那一行（父会话的那几条没有）。
    fn line_of(&self, seq: u64) -> Option<usize> {
        let v = *self.line.get(self.slot(seq)?)?;
        (v != NONE).then_some(v as usize)
    }

    fn intern(&mut self, key: &str) -> &'static str {
        if let Some(k) = self.interned.get(key) {
            return k;
        }
        let k: &'static str = Box::leak(key.to_owned().into_boxed_str());
        self.interned.insert(key.to_owned(), k);
        k
    }

    /// 只转到第 `seq` 条为止。
    pub fn stop_after(&mut self, seq: u64) {
        self.until = seq;
    }

    /// 转完以后：照它造 fork 子会话的底子（转到 [`Convert::stop_after`] 那一条为止的父会话）。
    pub fn into_base(self) -> Base {
        let lines = self.len();
        // 照全局的序号排：父会话自己是 fork 的，前面接着它的底子。
        let mut start = self.base.start;
        start.resize(
            usize::try_from(self.first - 1).unwrap_or(0),
            self.base.lines as u32,
        );
        start.extend(self.start);
        start.truncate(usize::try_from(self.until.min(self.sk.tail.events)).unwrap_or(0));
        Base {
            lines,
            start,
            calls: self.calls,
        }
    }

    /// 读第二遍、写完。
    pub fn run(&mut self, dir: &Path) -> Result<(), Problem> {
        // 会话定下的技能列表（旧程序造会话时冻进策略快照的 `skills`）：最前面一行，同新主干在头一句话以前记的那一条。fork 的
        // 子会话照父会话的（接在父会话的日志后面）。
        let forked = self.sk.forked.is_some();
        if !forked
            && let Some(listing) = rest::skills(&self.blobs, &self.sk.policy, self.sk.no_tools)
        {
            self.emit(
                self.first,
                lm2_core::prompt::skills_record(listing.as_deref()),
                self.sk.created_at,
            )
            .map_err(Problem::Io)?;
        }
        old::read(dir, &mut |e| self.event(e).map_err(Problem::Io))?;
        self.flush_reply().map_err(Problem::Io)?;
        self.flush_tools(true).map_err(Problem::Io)?;
        self.log.sync().map_err(Problem::Io)
    }

    fn event(&mut self, e: &Event<'_>) -> io::Result<()> {
        // 两遍之间旧日志又长了的（旧程序这时开着它）：只转第一遍读到的那些。
        if e.seq > self.sk.tail.events || e.seq > self.until || e.seq < self.first {
            return Ok(());
        }
        let kind = e.kind.as_str();
        if kind != "model.called" {
            self.flush_reply()?;
        }
        if matches!(
            kind,
            "message.assistant"
                | "turn.ended"
                | "turn.started"
                | "context.compacted"
                | "turn.reverted"
                | "turn.unreverted"
        ) {
            self.flush_tools(true)?;
        }
        if kind == "model.called" {
            self.called(e)?;
        }
        let now = u32::try_from(self.len()).unwrap_or(NONE);
        if let Some(k) = self.slot(e.seq)
            && let Some(slot) = self.start.get_mut(k)
        {
            *slot = now;
        }
        match kind {
            "message.user" => self.user(e),
            "shell.ran" => self.shell_ran(e),
            "message.assistant" => {
                self.reply = Some(reply::Pending::read(self, e));
                Ok(())
            }
            "tool.result" => self.tool_result(e),
            "tool.approval_requested"
            | "tool.approval_decided"
            | "question.asked"
            | "question.answered" => self.asking(e),
            "turn.started" => {
                self.failure = None;
                self.summary = None;
                Ok(())
            }
            "turn.ended" => self.ended(e),
            "turn.reverted" => self.reverted(e),
            "turn.unreverted" => self.unreverted(e),
            "message.withdrawn" => self.withdrawn(e),
            "context.compacted" => self.compacted(e),
            "context.injected" => self.cut(e),
            "session.policy_changed" => self.policy(e),
            "job.reported" | "job.lines" | "child.reported" => self.report(e),
            "peer.idle" => self.idle(e),
            "image.described" => self.described(e),
            _ => Ok(()),
        }
    }

    /// 替看不了图的模型看过的一张图：照新主干的写法记一条（新主干照它把图换成转述，同旧程序）。
    fn described(&mut self, e: &Event<'_>) -> io::Result<()> {
        let b = e.body;
        let blob = json::get_text(b, "blob").unwrap_or_default();
        let blob = blob.strip_prefix("sha256:").unwrap_or(&blob);
        let (Some(text), false) = (json::get_text(b, "text"), blob.is_empty()) else {
            return Ok(());
        };
        let model = format!(
            "{}/{}",
            json::get_text(b, "endpoint").unwrap_or_default(),
            json::get_text(b, "model").unwrap_or_default()
        );
        self.emit(
            e.seq,
            lm2_core::migrate::described(blob, &model, &text),
            e.at,
        )
    }

    /// 这一句话的开头注入的事实（它触发了一轮的才有）。
    fn context(&self, seq: u64) -> Option<&'a str> {
        self.sk.contexts.get(&seq).map(String::as_str)
    }

    fn user(&mut self, e: &Event<'_>) -> io::Result<()> {
        let b = e.body;
        let text = skeleton::words(b);
        if json::get(b, "shell").is_some_and(json::yes) {
            self.shells.insert(e.seq, text);
            return Ok(());
        }
        let ctx = self.context(e.seq);
        let images = rest::images(b);
        let rec = match e.by.kind.as_str() {
            // 子会话里人直接说的话包一层（旧程序 `assemble/jobs.rs` 的 `message`）。
            "person" if !self.sk.parent.is_empty() => {
                record::user_told(&lm2_core::agents::person_said(&text), ctx, &text)
            }
            "person" => {
                let cause = self.redo_cause(e);
                record::user_with(&text, ctx, cause.as_deref(), &images)
            }
            // 父会话写的交代、留言：原样交给模型，另记是哪个会话发的（同新主干 `agents.rs` 写的）。
            "session" if e.by.id == self.sk.parent => record::user_from(&text, ctx, &e.by.id, None),
            "session" => match self.sk.jobs.iter().find(|(_, j)| j.session == e.by.id) {
                Some((job, j)) => lm2_core::migrate::agent_message(
                    job,
                    &j.title,
                    &text,
                    &e.by.id,
                    self.sk.hidden.contains(&e.seq),
                ),
                None => record::user_from(
                    &lm2_core::peers::render::message(&e.by.id, &text),
                    ctx,
                    &e.by.id,
                    Some(&text),
                ),
            },
            "schedule" => {
                use lm2_core::schedule::{Kind, wrapped};
                let kind = match e.by.looping.as_str() {
                    "dynamic" => Kind::Dynamic,
                    "fixed" => Kind::Fixed,
                    _ => Kind::Once,
                };
                let id = &e.by.schedule;
                record::user_woke(&wrapped(id, kind, &text), ctx, (id, kind), &text, None)
            }
            _ => record::user_with(&text, ctx, None, &images),
        };
        self.emit(e.seq, rec, e.at)
    }

    /// 重做重发的那一句（和撤掉那一轮的 `turn.reverted` 同一个命令编号）：新日志两头带同一个 `cause`。
    fn redo_cause(&self, e: &Event<'_>) -> Option<String> {
        let cause = e.cause.as_deref()?;
        self.redo.get(cause).cloned()
    }

    fn shell_ran(&mut self, e: &Event<'_>) -> io::Result<()> {
        let b = e.body;
        let Some(message) = json::get(b, "message").and_then(json::u64_of) else {
            return Ok(());
        };
        let Some(command) = self.shells.remove(&message) else {
            return Ok(());
        };
        let reason = json::get_text(b, "reason").and_then(|r| match r.as_str() {
            "timed_out" => Some("timed_out"),
            "interrupted" => Some("interrupted"),
            "aborted" => Some("aborted"),
            _ => None,
        });
        let ran = lm2_core::bang::Ran {
            exit: json::get(b, "exit")
                .and_then(json::i64_of)
                .map(|v| v as i32),
            signal: json::get(b, "signal")
                .and_then(json::i64_of)
                .map(|v| v as i32),
            ms: json::get(b, "duration_ms")
                .and_then(json::u64_of)
                .unwrap_or(0),
            text: json::get_text(b, "text").unwrap_or_default(),
            reason,
        };
        let block = lm2_core::bang::block(&command, &ran);
        let ctx = self.context(message);
        let rec = record::shell(&block, ctx, &command, &ran);
        // 记在那一句话的位置（旧程序拼请求时照那一句的位置放）。
        self.emit(message, rec, e.at)
    }
}

#[cfg(test)]
mod tests {
    use super::parent_index;

    #[test]
    fn parent_sequence_numbers_that_do_not_fit_are_not_wrapped() {
        assert_eq!(parent_index(0), None);
        assert_eq!(parent_index(1), Some(0));
        assert_eq!(parent_index(5), Some(4));
        // 32 位上是 `None`（照现在的行数算），64 位上是那个下标：不会截成第 0 条。
        let big = (1u64 << 32) + 1;
        assert_eq!(parent_index(big), usize::try_from(big - 1).ok());
    }
}
