//! 有调用没有结果的（那一轮跑着时会话被切走、程序没了，结果没写进日志）：拼请求时照调用的先后补一条占位的结果，紧跟着那条回答
//! （[`Group`]）。不补的话供应商回 400（OpenAI Chat：带 `tool_calls` 的那一条后面要有每个调用的结果），这个会话再也接不下去。
//!
//! 补在拼请求这一层、不写进日志：日志里缺在中间的（后面还有好几轮）也补得在该在的位置，已经坏了的旧会话不用改日志；同一段历史
//! 每次拼出来的逐字节一样（补的字是固定的，不带时刻），提示词缓存照常；没有缺的会话拼出来的和以前一样。拼请求只在一轮里的调用
//! 都跑完以后（或者这一轮已经不在跑了），跑着的调用不会被当成缺的。

use std::ops::Range;

use super::{ASSISTANT, Part, Planner, TOOL};
use crate::record;
use crate::turn::Conn;

/// 回答里的调用 `(第几行, 编号, 工具名)`、工具结果 `(第几行, 调用的编号)`，都照行号的先后（长度缓存的一格，[`super::fill_lens`]）。
#[derive(Default)]
pub(in crate::turn) struct Calls {
    pub(super) calls: Vec<(usize, String, String)>,
    pub(super) results: Vec<(usize, String)>,
}

/// 补的那一条结果的字。
pub(in crate::turn::body) const NO_RESULT: &str =
    include_str!("../../../../../../resources/core/tool-results/no-result.txt");

/// 回答里的调用、工具结果对的是哪个调用记进 `calls`（读不懂的不记：那一行编请求时另报错）。
pub(super) fn note_calls(calls: &mut Calls, i: usize, kind: u8, line: &[u8]) {
    if !matches!(kind, ASSISTANT | TOOL) {
        return;
    }
    let Ok(rec) = record::Record::parse(line, true) else {
        return;
    };
    match kind {
        ASSISTANT => calls
            .calls
            .extend(rec.calls.into_iter().map(|c| (i, c.id, c.name))),
        _ => calls.results.push((i, rec.id)),
    }
}

/// 第 `k` 个调用（[`Calls`] 的 `calls`）没有结果：补的那一条，写成日志里工具结果的样子，编请求时同真的结果
/// 一样编。字是 `resources/core/tool-results/no-result.txt`，只在请求里，不写进日志；同一个调用每次补的逐字节一样。
pub(in crate::turn::body) fn missing_line(conn: &Conn, k: usize) -> Vec<u8> {
    let cache = conn.lens.borrow();
    let (id, name) = cache
        .5
        .calls
        .get(k)
        .map_or(("", ""), |(_, id, name)| (id.as_str(), name.as_str()));
    let mut line = record::tool_said(id, name, false, NO_RESULT, None, false);
    // 记录末尾的时刻（`"at"`）编请求时不用；去掉它，同一个调用补的那一行每次一样。
    if let Some(at) = line.windows(6).rposition(|w| w == br#","at":"#) {
        line.truncate(at);
        line.push(b'}');
    }
    line
}

/// 一条带调用的回答和它后面到了的工具结果（[`Planner::close`] 交出去）。
pub(super) struct Group {
    /// 这条回答的调用在 [`Calls`] 的 `calls` 里是哪几个。
    pub(super) calls: Range<usize>,
    /// 每个调用的结果在第几行。
    pub(super) filled: Vec<Option<usize>>,
    /// 到了的结果，照到的先后。
    pub(super) arrived: Vec<usize>,
}

impl Planner<'_> {
    /// 交出攒着的那一串工具结果（[`Group`]），排进 `ready`：都到了的照到的先后（同以前一样）；有调用没有结果的照调用的先后排，
    /// 缺的补一条（[`Part::Missing`]），对不上调用的排在后面。
    pub(super) fn close(&mut self) {
        let Some(group) = self.group.take() else {
            return;
        };
        if group.filled.iter().all(Option::is_some) {
            self.ready
                .extend(group.arrived.into_iter().map(Part::Model));
            return;
        }
        for (k, at) in group.calls.zip(&group.filled) {
            self.ready
                .push_back(at.map_or(Part::Missing(k), Part::Model));
        }
        let extra = group
            .arrived
            .into_iter()
            .filter(|i| !group.filled.contains(&Some(*i)));
        self.ready.extend(extra.map(Part::Model));
    }

    /// 第 `i` 行是回答：它的调用另开一串（[`Group`]）。
    pub(super) fn open(&mut self, i: usize) {
        let cache = self.conn.lens.borrow();
        let calls = &cache.5.calls;
        let from = calls.partition_point(|c| c.0 < i);
        let to = calls.partition_point(|c| c.0 <= i);
        drop(cache);
        self.group = (from < to).then(|| Group {
            calls: from..to,
            filled: vec![None; to - from],
            arrived: Vec::new(),
        });
    }

    /// 第 `i` 行是工具结果：攒进这一串，对上了哪个调用记下；没有攒着的一串的照以前当场排。
    pub(super) fn result(&mut self, i: usize) {
        let Some(group) = self.group.as_mut() else {
            self.ready.push_back(Part::Model(i));
            return;
        };
        group.arrived.push(i);
        let cache = self.conn.lens.borrow();
        let (calls, results) = (&cache.5.calls, &cache.5.results);
        let Ok(at) = results.binary_search_by_key(&i, |r| r.0) else {
            return;
        };
        let id = &results[at].1;
        let slot = group
            .calls
            .clone()
            .zip(group.filled.iter_mut())
            .find(|(k, f)| f.is_none() && calls[*k].1 == *id);
        if let Some((_, f)) = slot {
            *f = Some(i);
        }
    }
}

/// 这一块是工具结果（日志里的、补的）：OpenAI Chat 挪图要等这一串结果完了。
pub(in crate::turn::body) fn is_result(conn: &Conn, part: Part) -> bool {
    match part {
        Part::Model(i) => super::is_tool(conn, i),
        Part::Missing(_) => true,
        _ => false,
    }
}
