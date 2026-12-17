//! 重开的主会话，以前派的子代理（连孙代理）一共用掉的（2026-11-28 帮手九十二，C-104；旧程序 `session/handle/meter.rs` 的
//! `earlier_agents`，2026-09-30 项目主人：子代理用的也算进主会话）：底栏、侧边栏、`/status` 照它加上（`app/meter.rs`）。
//!
//! 旧程序记在主会话的 `summary.json` 里（`agents`）；新程序不另记，数据都在子会话自己的日志里：照主会话日志里派子代理的那几步
//! （工具结果给人看的那一句 `agent/started` 记着子会话的编号）找到子会话，读它的日志把每一次回答的用量加起来，再照同样的办法找孙
//! 代理。fork 的子会话日志开头接着父会话的那一截（`Log::base`），跳过不算。只读、不拿锁，在一条短命的线程里读完交一次，开会话
//! 不等它。
//!
//! 金额（SU-1）：每一条照它记的模型当时的价（原来照主会话这时的价），子代理的 `spent`（压缩的摘要请求这些）照辅助请求算进去；
//! 找子会话、读它们的日志照核心的 [`lm2_core::price::bill::agents`]，`session_usage` 照同一份算。

use std::path::Path;
use std::sync::Arc;

use lm2_core::price::bill::{self, Prices};
use lm2_core::store::Log;

use super::super::meter::Tally;
use super::super::{Deliver, Update};

/// 起一条短命的线程算 `session`（日志 `log`）以前派的子代理用掉的，算出来有的交 [`Update::EarlierAgents`]。`priced` 是主会话的账
/// 和照每一条的模型取价的 [`Prices`]。起不了线程的不交。
pub(super) fn tell(
    deliver: &Deliver,
    data: &Path,
    (session, log): (&str, &Arc<Log>),
    priced: (Tally, Prices),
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
            let (tally, prices) = priced;
            if let Some(meter) = earlier(&data, &log, tally, Some(prices)) {
                let _ = deliver(Update::EarlierAgents {
                    session,
                    meter: Box::new(meter),
                });
            }
        });
    if spawned.is_err() {}
}

/// 照主会话的日志 `log` 找到它派过的子代理（连孙代理），把它们日志里花了钱的每一条加起来（给了 `prices` 的照每一条记的模型取价，
/// 没给的照 `priced` 的价）；一个都没派过的是 `None`。
pub(super) fn earlier(
    data: &Path,
    log: &Log,
    priced: Tally,
    mut prices: Option<Prices>,
) -> Option<crate::compat::session::Meter> {
    let mut tally = priced.emptied();
    let found = bill::agents(data, log, &mut |rec| {
        tally.add_record(rec, prices.as_mut());
    });
    found.then(|| tally.meter())
}

#[cfg(test)]
#[path = "same_bill.rs"]
mod same_bill;

#[cfg(test)]
mod tests {
    use super::*;
    use lm2_core::openai::Reply;
    use lm2_core::record::{self, Usage};
    use lm2_core::store::{self, Lineage};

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
            earlier(&data, parent.log(), Tally::default(), None).is_none(),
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
        let meter = earlier(&data, parent.log(), Tally::default(), None).expect("派过");
        assert_eq!(meter.total.input(), 234, "{meter:?}");
        assert_eq!(meter.total.output, 30);
        drop((parent, kid, grand, fork));
        drop(std::fs::remove_dir_all(&data));
    }
}
