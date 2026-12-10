//! 重开的主会话，以前派的子代理（连孙代理）一共用掉的（2026-11-28 帮手九十二，C-104；旧程序 `session/handle/meter.rs` 的
//! `earlier_agents`，2026-09-30 项目主人：子代理用的也算进主会话）：底栏、侧边栏、`/status` 照它加上（`app/meter.rs`）。
//!
//! 旧程序记在主会话的 `summary.json` 里（`agents`）；新程序不另记，数据都在子会话自己的日志里：照主会话日志里派子代理的那几步
//! （工具结果给人看的那一句 `agent/started` 记着子会话的编号）找到子会话，读它的日志把每一次回答的用量加起来，再照同样的办法找孙
//! 代理。fork 的子会话日志开头接着父会话的那一截（`Log::base`），跳过不算。只读、不拿锁，在一条短命的线程里读完交一次，开会话
//! 不等它。
//!
//! 和旧程序不一样的：金额照主会话这时的价格算（子代理用的是同一个模型，阶段 3 P1；中途换过模型的照现在的价算），旧程序照每一次
//! 请求当时的价；子代理的压缩摘要请求不进日志，不算（主会话的也是这样）。

use std::path::Path;
use std::sync::Arc;

use lm2_core::record::read::{Kind, Record};
use lm2_core::store::{self, Log};

use super::super::meter::Tally;
use super::super::{Deliver, Update};

/// 子会话最多找多少个（防日志里写坏的编号绕圈；真的会话远到不了）。
const MOST: usize = 10_000;

/// 起一条短命的线程算 `session`（日志 `log`）以前派的子代理用掉的，算出来有的交 [`Update::EarlierAgents`]。`priced` 是主会话的账
/// （照它的价格算金额）。起不了线程的不交。
pub(super) fn tell(
    deliver: &Deliver,
    data: &Path,
    (session, log): (&str, &Arc<Log>),
    priced: Tally,
) {
    let (deliver, data, log, session) = (
        Arc::clone(deliver),
        data.to_path_buf(),
        Arc::clone(log),
        session.to_owned(),
    );
    let spawned = std::thread::Builder::new()
        .name("earlier".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            if let Some(meter) = earlier(&data, &log, priced) {
                let _ = deliver(Update::EarlierAgents {
                    session,
                    meter: Box::new(meter),
                });
            }
        });
    if spawned.is_err() {}
}

/// 照主会话的日志 `log` 找到它派过的子代理（连孙代理），把它们日志里每一次回答的用量加起来；一个都没派过的是 `None`。
pub(super) fn earlier(
    data: &Path,
    log: &Log,
    priced: Tally,
) -> Option<crate::compat::session::Meter> {
    let mut tally = priced.emptied();
    let mut queue = kids(log, 0, &mut tally, false);
    let mut seen: Vec<String> = Vec::new();
    while let Some(id) = queue.pop() {
        if seen.len() >= MOST || seen.contains(&id) {
            continue;
        }
        let Ok(child) = store::peek(data, &id) else {
            continue;
        };
        seen.push(id);
        queue.extend(kids(&child, child.base(), &mut tally, true));
    }
    (!seen.is_empty()).then(|| tally.meter())
}

/// 日志 `log` 从第 `from` 行起派的子代理的会话编号；`count` 的另把每一次回答的用量加进 `tally`。
fn kids(log: &Log, from: usize, tally: &mut Tally, count: bool) -> Vec<String> {
    let mut found = Vec::new();
    let mut buf = Vec::new();
    for i in from..log.len() {
        if log.read(i, &mut buf).is_err() {
            continue;
        }
        let assistant = buf.starts_with(br#"{"k":"assistant""#);
        let tool = buf.starts_with(br#"{"k":"tool""#);
        if !(tool || (count && assistant)) {
            continue;
        }
        let Ok(rec) = Record::parse(&buf, true) else {
            continue;
        };
        match rec.kind {
            Kind::Assistant => tally.add(&rec.usage),
            Kind::Tool => {
                let started = rec.said.iter().filter(|s| s.key == "agent/started");
                found.extend(started.flat_map(|s| {
                    s.fields
                        .iter()
                        .filter(|(k, _)| k == "session")
                        .map(|(_, v)| v.clone())
                }));
            }
            _ => {}
        }
        if buf.capacity() > 256 * 1024 {
            buf = Vec::new();
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use lm2_core::openai::Reply;
    use lm2_core::record::{self, Usage};
    use lm2_core::store::Lineage;

    fn answer(input: u64) -> Vec<u8> {
        let reply = Reply {
            text: "子代理说完了 ✅".into(),
            usage: Usage {
                input,
                output: 10,
                ..Usage::default()
            },
            ..Reply::default()
        };
        record::assistant(&reply, "p/m")
    }

    fn started(session: &str) -> Vec<u8> {
        let said = lm2_core::tools::Said {
            key: "agent/started",
            fields: vec![
                ("job", "j1".to_owned()),
                ("title", "查一下".to_owned()),
                ("session", session.to_owned()),
            ],
            one: false,
        };
        record::tool_said("c1", "subagent", true, "Started j1.", Some(&said), false)
    }

    /// C-104：子代理、孙代理日志里的回答都加上；fork 的子会话接过来的父会话那一截不算；没派过的是 `None`。
    #[test]
    fn children_and_grandchildren_count_once_and_forks_skip_the_parent_s_lines() {
        let data = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/earlier-agents"
        ))
        .join(std::process::id().to_string());
        drop(std::fs::remove_dir_all(&data));
        let w = Path::new("/w");
        let parent = store::create(&data, "p0000001", w, "p/m").expect("建得了");
        parent
            .append(&record::user("派两个子代理 🙂", None))
            .expect("写得进");
        parent.append(&answer(1000)).expect("写得进");
        assert!(
            earlier(&data, parent.log(), Tally::default()).is_none(),
            "没派过"
        );
        parent.append(&started("k0000001")).expect("写得进");
        parent.append(&started("f0000001")).expect("写得进");
        let lineage = |fork| Lineage {
            parent: "p0000001".into(),
            job: "j1".into(),
            depth: 1,
            fork,
        };
        let kid =
            store::create_child(&data, ("k0000001", w, "p/m"), lineage(None)).expect("建得了");
        kid.append(&answer(200)).expect("写得进");
        kid.append(&started("g0000001")).expect("写得进");
        let grand =
            store::create_child(&data, ("g0000001", w, "p/m"), lineage(None)).expect("建得了");
        grand.append(&answer(30)).expect("写得进");
        // fork 的：开头两行接着父会话（里面那一次 1000 的回答不算）。
        let fork =
            store::create_child(&data, ("f0000001", w, "p/m"), lineage(Some(2))).expect("建得了");
        fork.append(&answer(4)).expect("写得进");
        let meter = earlier(&data, parent.log(), Tally::default()).expect("派过");
        assert_eq!(meter.total.input(), 234, "{meter:?}");
        assert_eq!(meter.total.output, 30);
        drop((parent, kid, grand, fork));
        drop(std::fs::remove_dir_all(&data));
    }
}
