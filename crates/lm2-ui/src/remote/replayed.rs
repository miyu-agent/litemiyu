//! 载入旧会话时，写进会话的那几种回报重放成和现场同形的样子（2026-12-04 帮手五十四，手机应用的约定「核心经 ACP 补的几样（四续）」
//! 第十二节）：后台命令结束、子代理交回报告、子代理留言、监视的命令出了一批行，原来重放成「你说的话」（`user_message_chunk`，字是
//! 交给模型的原文）；别的会话发来的话（AD-54）同样；现在照现场 `_litemiyu/session/woke` 的 `causes`（[`super::live::written`]，同一段代码写那一行）发一条带
//! `_meta.litemiyu.woke` 的 `user_message_chunk`。连着的几条（轮号一样）并成一条，同现场一次叫醒带上几条回报。
//!
//! 落在一轮里的回报（读到它时那一轮还没收尾）先攒着，看这一轮后面的请求带没带上它（回答记的 `seen`）：带上了的照原来带
//! `inTurn`；到这一轮收尾都没带上、紧接着开了叫醒的一轮的，是开这一轮的那几条（现场的 `started` 就是因为它们），照一轮结束以后
//! 落的那样发，放在收尾的明细后面、带它们自己的轮号（2026-12-05 帮手八十六：原来带 `inTurn` 和上一轮的轮号，应用不另开一轮，
//! 叫醒那一行没了，叫醒的那一轮的回答、收尾行并进了上一轮）。
//!
//! 标题照日志里派它的那一步认（[`Scan`]，同后台任务的列表），认不到的照任务表；用时：后台命令照回报里记的，子代理照派出去、
//! 交回两条记录的时刻。只有 Android 的程序（和本机的单元测试）用它；ACP 那一层（`lm2` 的 `cli/acp/replay.rs`）把交回的发出去。

use lm2_core::jobs::Listed;
use lm2_core::record::read::{Kind, Record};
use lm2_core::store::Log;

use super::jobs::Scan;
use super::live::{Cause, Report, written};
use super::usage::Words;
use super::wire::obj;
use crate::json::Value;

/// 日志第 `from` 行起（到 `upto` 以前）头一条没跳过的记录开了一轮、又不是你说的话开的：回答、出错的收尾（一次都没答成）、
/// 一轮里的自动压缩（同终端 `Replay` 认一轮开头的办法）；不进对话的 `spent` 跳过（AD-116）。读不出、读到头了的是假。调的一方
/// 读一轮的收尾以前看一眼，交给 [`Marks::next_opens`]（`lm2` 的 `cli/acp/replay/resume.rs`；放在这里本机的单元测试编得到）。
#[must_use]
pub fn opens_woke(log: &Log, from: usize, upto: usize) -> bool {
    let mut buf = Vec::new();
    for next in (from..upto).filter(|&j| !log.skipped(j)) {
        if log.read(next, &mut buf).is_err() {
            return false;
        }
        let Ok(rec) = Record::parse(&buf, true) else {
            return false;
        };
        return match rec.kind {
            // 不进对话的一次请求记的账（主线 SU-1 的 `spent`）：不开轮，看它后面那一条（同主线 SU-2 的 `Turns`）。
            Kind::Spent => continue,
            Kind::Assistant | Kind::End => true,
            Kind::Compact => matches!(rec.trigger.as_str(), "auto" | "overflow"),
            _ => false,
        };
    }
    false
}

/// 读到哪了：派过的任务（[`Scan`]），攒着还没发的那几条回报。
#[derive(Default)]
pub struct Marks {
    scan: Scan,
    group: Option<Group>,
    /// 数据目录：别的会话发来的话照它认那个会话的名字（[`Marks::with_data`]；没给的不写名字）。
    data: Option<std::path::PathBuf>,
    /// 重放的是子代理的会话时它的父会话：父会话交代的、发来的话照原来的样子（不是别的会话来的话）。
    parent: Option<String>,
    /// 下一条（调的一方读 `end` 以前看过一眼）开了一轮、又不是你说的话开的（回答、出错的收尾、一轮里的自动压缩）：叫醒的一轮
    /// （[`Marks::next_opens`]）。
    opens: bool,
    /// 重放的是被停下的子代理自己的会话时，它停下的原因（[`Marks::stopped`]）。
    stopped: Option<String>,
}

/// 攒着的连着的几条回报：轮号、是不是落在一轮进行中、几条；`opening` 的是一轮里没被带上、开了下一轮（叫醒的一轮）的那几条。
struct Group {
    turn: Option<u64>,
    in_turn: bool,
    causes: Vec<Cause>,
    opening: bool,
}

impl Marks {
    /// 照数据目录 `data` 认别的会话的名字（AD-54）；`parent` 是重放的这个会话的父会话（子代理的会话才有）。
    #[must_use]
    pub fn with_data(mut self, data: Option<std::path::PathBuf>, parent: Option<String>) -> Marks {
        self.data = data;
        self.parent = parent;
        self
    }

    /// 读日志第 `seq` 行（从 1 数）的 `rec`：`turn` 是重放给它的轮号（你说的话带的那种），`in_turn` 是读到它以前已经在一轮里
    /// （上一轮收了尾以后还有你说的话、回报）；`listed` 是任务表这一刻列出来的（认不到标题时照它）。交回要先发的（攒着的那一组
    /// 到头了）和这一条是不是回报（是的由这里发，调的一方不再照你说的话发）。
    pub fn read(
        &mut self,
        words: &Words,
        (seq, rec): (u64, &Record),
        (turn, in_turn): (Option<u64>, bool),
        listed: &[Listed],
    ) -> (Option<Value>, bool) {
        // 不进对话的一次请求记的账（主线 SU-1 的 `spent`：断了重来的那一次、压缩的摘要请求）：不是回报，也说明不了哪次请求带上
        // 了哪几条回报，当它不在（同主线 SU-2 的 `Turns`）；不然落在一轮里时攒着的那几条马上发了、带 `inTurn`（AD-116）。
        if rec.kind == Kind::Spent {
            return (None, false);
        }
        self.scan.feed(rec);
        let opens = std::mem::take(&mut self.opens);
        let Some(cause) = self.cause(words, (seq, rec), listed) else {
            return (self.settle(rec, opens), false);
        };
        let joins = self.group.as_ref().is_some_and(|g| g.turn == turn);
        let out = if joins { None } else { self.flush() };
        let group = self.group.get_or_insert(Group {
            turn,
            in_turn,
            causes: Vec::new(),
            opening: false,
        });
        group.causes.push(cause);
        (out, true)
    }

    /// 重放的是被停下的子代理自己的会话（`agents/view`），它停下的原因是 `reason`（人停的 `stopped`、撤回时停的 `undone`……）：
    /// 它停下时它的任务表收摊写进它自己日志的回报（在跑的子代理记 `aborted`、后台命令记 `restarted`）照字会写成「上次退出时已停止」，
    /// 这里照它的原因写，同父会话的列表（`jobs/tree.rs`，AD-72）。交完、上次退出时停的照原样（2026-12-07 帮手一百一十四）。
    pub fn stopped(&mut self, reason: Option<&str>) {
        self.stopped = reason
            .filter(|r| !matches!(*r, "done" | "aborted" | "restarted"))
            .map(str::to_owned);
    }

    /// 读完了：还攒着的发出去。
    pub fn finish(&mut self) -> Option<Value> {
        self.flush()
    }

    /// 调的一方读到一轮的收尾（`end`）以前看一眼下一条：`opens` 是它开了一轮、又不是你说的话开的（叫醒的一轮）。这一轮里没被
    /// 带上的那几条回报照它定：真的是开下一轮的那几条，假的（后面是你说的话、读到头了）照原来带 `inTurn`。只管紧接着读的那一条，
    /// 不调的照假。
    pub fn next_opens(&mut self, opens: bool) {
        self.opens = opens;
    }

    /// 读到一条不是回报的：攒着的这一组什么时候发。落在一轮里、这一轮后面的请求还没带上的先留着（见开头）；别的照原来马上发。
    fn settle(&mut self, rec: &Record, opens: bool) -> Option<Value> {
        let group = self.group.as_mut()?;
        if !group.in_turn || group.opening {
            return self.flush();
        }
        let last = group.causes.iter().map(|c| c.seq).max().unwrap_or(0);
        match rec.kind {
            // 带上了的（旧日志没记 `seen` 的照带上了）发；没带上的等后面的请求。
            Kind::Assistant if rec.timing.as_ref().is_none_or(|t| t.seen >= last) => self.flush(),
            Kind::Assistant | Kind::Tool => None,
            // 到收尾都没带上：紧接着开了叫醒的一轮的，是开它的那几条。
            Kind::End if opens => {
                let first = group.causes.iter().map(|c| c.seq).min();
                group.in_turn = false;
                group.opening = true;
                group.turn = first;
                None
            }
            _ => self.flush(),
        }
    }

    /// 攒着的那一组写成一条 `user_message_chunk`。
    fn flush(&mut self) -> Option<Value> {
        let group = self.group.take()?;
        let text = (group.causes.iter())
            .map(|c| c.line.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let mut woke = obj([(
            "causes",
            Value::Array(group.causes.iter().map(Cause::json).collect()),
        )]);
        if group.in_turn
            && let Value::Object(map) = &mut woke
        {
            map.insert("inTurn".into(), true.into());
        }
        let mut lm = obj([("woke", woke)]);
        if let (Some(turn), Value::Object(map)) = (group.turn, &mut lm) {
            map.insert("turn".into(), turn.into());
        }
        Some(obj([
            ("sessionUpdate", "user_message_chunk".into()),
            (
                "content",
                obj([("type", "text".into()), ("text", text.into())]),
            ),
            ("_meta", obj([("litemiyu", lm)])),
        ]))
    }

    /// 这一条是回报的写成 [`Cause`]：后台任务表写下的（`job`），对得上这个会话派过的子代理的留言（`from`）。别的是 `None`。
    fn cause(&self, words: &Words, (seq, rec): (u64, &Record), listed: &[Listed]) -> Option<Cause> {
        if rec.kind != Kind::User {
            return None;
        }
        // 到点交进来的（循环、定时触发，`looping.rs`）。
        if let Some(cause) = super::looping::cause(words, seq, rec) {
            return Some(cause);
        }
        let seen = self.scan.seen();
        if let Some(note) = &rec.job {
            let found = seen.iter().find(|s| s.job == note.job);
            let row = listed.iter().find(|l| l.job == note.job);
            let title = (found.map(|s| s.title.as_str()))
                .filter(|t| !t.trim().is_empty())
                .or(row.map(|l| l.title.as_str()))
                .unwrap_or_default();
            // 子代理照派出去、交回两条记录的时刻算；后台命令回报里记了用时的照记的（`written` 里），这里的只在没记时用。
            let since = found.and_then(|s| s.at).zip(rec.at);
            let took = since.map(|(from, to)| to.saturating_sub(from));
            let took = took.or(row.map(|l| l.took_ms)).unwrap_or(0);
            let report = match (note.report.as_str(), self.stopped.as_deref()) {
                ("aborted" | "restarted", Some(reason)) => reason,
                (report, _) => report,
            };
            let report = match (note.agent, report) {
                (true, reason) => Report::Agent { reason },
                (false, "lines") => Report::Lines(note.lines),
                (false, reason) => Report::Ended {
                    reason,
                    exit: note.exit,
                    signal: note.signal,
                    ms: note.ms,
                },
            };
            return Some(written(
                words,
                (seq, &note.job),
                report,
                Some((title, took)),
            ));
        }
        // 「空了告诉我」等到了、等不到了（AD-54；2026-12-05 帮手八十六：原来照交给模型的原文重放成你说的话）。
        if let Some(peer) = rec.peer.as_deref() {
            let title = self.data.as_deref().and_then(|data| title_of(data, peer));
            let note = (rec.reason.as_str(), rec.status.as_deref());
            return Some(super::live::peer_note(
                words,
                (seq, peer),
                title.as_deref(),
                note,
            ));
        }
        let from = rec.from.as_deref()?;
        let Some(agent) = seen
            .iter()
            .find(|s| s.agent && s.session.as_deref() == Some(from))
        else {
            // 父会话交代的、发来的话照原来的样子。
            if self.parent.as_deref() == Some(from) {
                return None;
            }
            // 别的会话发来的话（AD-54）：同现场叫醒那一轮的起因，名字照那个会话这一刻的。
            let title = self.data.as_deref().and_then(|data| title_of(data, from));
            return Some(super::live::from_session(
                words,
                seq,
                from,
                title.as_deref(),
                None,
            ));
        };
        Some(written(
            words,
            (seq, &agent.job),
            Report::Message,
            Some((&agent.title, 0)),
        ))
    }
}

/// 数据目录 `data` 里会话 `id` 这一刻的名字（没起名的、没有这个会话的是 `None`）。
pub fn title_of(data: &std::path::Path, id: &str) -> Option<String> {
    let listed = lm2_core::store::list(data).ok()?;
    let meta = listed.into_iter().find(|m| m.id == id)?;
    (!meta.title.trim().is_empty()).then_some(meta.title)
}

#[cfg(test)]
mod tests;
