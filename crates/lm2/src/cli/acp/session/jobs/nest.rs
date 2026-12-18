//! 子代理再派的（孙辈，一层层往下）进父会话的列表（2026-12-06 帮手九十八，约定第十一节「孙辈」，`jobs = 2`）：终端主线 TR-1
//! 把框下面的子代理列表照树画了（孙辈能看、能切、能停），手机应用的侧边栏要画同样的树。父会话的列表连一串里每一层一起列：每个
//! 子代理派的照它的日志（醒着的是它开着的那一份，歇下了、以前的运行里派的照盘上现读一份；fork 的从它自己的那一行读起）和它醒着
//! 时的任务表（`children/agents.rs` 记下的）照会话自己的那一套拼一层（[`remote::snapshot`]），再摊成一份（[`remote::tree`]：每一项
//! 带 `parent`）。孙辈派出去、结束了、在做什么变了，发父会话的列表的通知（`changed` 是孙辈的编号）；停一个、取输出、切进去看
//! 照它所在的那一层的任务表办（同 TR-1 的 `core/engine/children.rs` 的 `stop_job`：主会话的表不认得的，照醒着的子会话的表找）。
//!
//! 只有 Android 的程序编它；摊成一份的那一段在 `lm2-ui`（本机的单元测试守着），这里是薄壳，由模拟器上的走查守着。

use std::sync::Arc;

use lm2_core::jobs::Jobs;
use lm2_ui::json::Value;
use lm2_ui::remote::jobs::{self as remote, Live, Scan, Seen};

use super::{Board, Started, locked, now, of};
use crate::cli::acp::children::agents;

/// 在跑的子代理这会儿的样子（列表项的 `activity`）：照它的日志读最近的回答、在调的工具，照内存里的 `Pulse`（主线 XM-1）记在等
/// 模型回答等了多久、父会话的留言几条没读（2026-12-10 帮手一百三十八）。日志读不了的（会话被删了）是 `None`。
pub(super) fn peek_of(link: &lm2_core::jobs::AgentLink) -> Option<remote::Peek> {
    let log = (link.log)()?;
    let peek = remote::Peek::of(lm2_core::jobs::peek(&log), lm2_core::jobs::doing(&log));
    Some(peek.pulsed(&link.pulse.now()))
}

/// 最多往下看几层（防读不懂的日志让它转不出来）：子代理连主会话最多五层（主线 DP-1，`lm2_core::agents` 的 `DEPTH` 是 4），
/// 这里多留几层。
const DEPTH: usize = 8;

/// 任务 `job` 的上一级：`j2.1` 是 `j2`；会话自己派的（`j2`）没有。
fn owner_of(job: &str) -> Option<&str> {
    job.rsplit_once('.').map(|(owner, _)| owner)
}

impl Board {
    /// 会话自己那一层拼好以后（`top`），一层层往下接上子代理派的，摊成一份。
    pub(super) fn grow(&self, words: &lm2_ui::remote::usage::Words, top: Value) -> Value {
        let mut queue: Vec<(String, String, usize)> = agents_in(&top, 1);
        let mut levels = vec![(None, top)];
        let mut kids = locked(&self.kids);
        while let Some((job, session, depth)) = queue.pop() {
            let Some(level) = self.kid_level(&mut kids, (&job, &session), words) else {
                continue;
            };
            if depth < DEPTH {
                queue.extend(agents_in(&level, depth + 1));
            }
            levels.push((Some(job), level));
        }
        remote::tree(words, levels)
    }

    /// 子代理 `job`（子会话 `session`）派的那一层：它的日志接着读（照子会话编号记着读到哪了），照它的任务表认在不在跑。
    fn kid_level(
        &self,
        kids: &mut Vec<(String, Scan)>,
        (job, session): (&str, &str),
        words: &lm2_ui::remote::usage::Words,
    ) -> Option<Value> {
        let log = agents::log_of(&self.id, job).or_else(|| {
            let paths = lm2_core::setup::Paths::from_env().ok()?;
            lm2_core::store::peek(&paths.data, session)
                .ok()
                .map(Arc::new)
        })?;
        let table = agents::table(&self.id, job);
        let at = match kids.iter().position(|(s, _)| s == session) {
            Some(at) => at,
            None => {
                // fork 出来的子会话前几行是父会话的：从它自己的那一行读起。
                let mut scan = Scan::default();
                scan.lines = log.base();
                kids.push((session.to_owned(), scan));
                kids.len() - 1
            }
        };
        let scan = &mut kids[at].1;
        Self::catch_up(scan, &log);
        let listed = table.as_ref().map(|t| t.list()).unwrap_or_default();
        let known = |j: &str| table.as_ref().and_then(|t| t.known(j));
        let peek = |j: &str| peek_of(&*table.as_ref()?.agent_link(j)?);
        let doing = |j: &str| agents::doing(&self.id, j);
        let live = Live {
            listed: &listed,
            known: &known,
            peek: &peek,
            doing: &doing,
            talkable: &lm2_core::agents::runner::control::talkable,
            now: now(),
        };
        Some(remote::snapshot(words, scan, &live))
    }

    /// 任务 `job` 所在那一层的任务表：会话自己的认得它的是会话自己的；孙辈的是派它的那个子代理醒着时的（歇下了、以前的运行里
    /// 派的没有）。
    pub(super) fn table_of(&self, own: &Arc<Jobs>, job: &str) -> Option<Arc<Jobs>> {
        if own.known(job).is_some() {
            return Some(Arc::clone(own));
        }
        let table = agents::table(&self.id, owner_of(job)?)?;
        table.known(job).map(|_| table)
    }

    /// 日志里读到的孙辈 `job`（子会话、名字、是不是子代理）：会话自己的那一层没有的照各子代理那一层找。
    pub(super) fn seen_nested(&self, job: &str) -> Option<Seen> {
        let kids = locked(&self.kids);
        kids.iter()
            .flat_map(|(_, scan)| scan.seen())
            .find(|s| s.job == job)
            .cloned()
    }
}

/// 一层里的子代理：任务编号、子会话编号、第几层（没有子会话编号的接不下去）。
fn agents_in(level: &Value, depth: usize) -> Vec<(String, String, usize)> {
    let jobs = level["jobs"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    jobs.iter()
        .filter(|j| j["kind"] == "agent")
        .filter_map(|j| {
            let job = j["job"].as_str()?.to_owned();
            let session = j["session"].as_str()?.to_owned();
            Some((job, session, depth))
        })
        .collect()
}

/// 子代理（子会话 `kid`）派出去了一个、给报完了的孙辈发了话（`agents.rs` 照它的 `StepDone` 交来）：它那一层记下，发父会话的
/// 列表（`changed` 是孙辈的编号）。
pub fn nested(
    session: &str,
    (kid, log): (&str, &Arc<lm2_core::store::Log>),
    (call, key, fields): Started,
) {
    let Some(board) = of(session) else {
        return;
    };
    let field = |name: &str| {
        (fields.iter())
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.clone())
    };
    let job = match key {
        "send_message/sent" => field("to"),
        _ => field("job"),
    };
    let Some(job) = job else {
        return;
    };
    // 发话的对象不是它派的（父会话、别的会话）的不报。
    if key == "send_message/sent" {
        let ours = owner_of(&job).and_then(|owner| agents::table(session, owner));
        if !ours.is_some_and(|t| t.agent_link(&job).is_some()) {
            return;
        }
    } else {
        let mut kids = locked(&board.kids);
        if let Some((_, scan)) = kids.iter_mut().find(|(s, _)| s == kid) {
            Board::catch_up(scan, log);
            scan.dispatched(&call, key, &field, now());
        }
    }
    nested_changed(session, &job);
}

/// 孙辈 `job` 变了（派出去、结束了、在做什么变了）、子代理被人说话叫起来的那一轮完了回到报完了（`children/agents.rs`）：发父会话的
/// 整份列表。
pub fn nested_changed(session: &str, job: &str) {
    if let Some(board) = of(session) {
        board.changed(&mut locked(&board.scan), job);
    }
}
