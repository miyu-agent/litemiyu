//! 经命令派的子代理进列表（AD-104）。

use lm2_core::record::read::{JobNote, Kind, Record};

use super::super::Scan;
use super::{reply, report, result, shell};

/// 经命令派的子代理（`"$LITEMIYU_BIN" tool agent …`，CT-5：日志里是外层 `shell` 调用下面的一条 `k:"inner"`）同原生那一步记进列表：
/// 名字、子会话、派出去的时刻、交回以后怎么结束的（AD-104）。
#[test]
fn a_subagent_started_through_tool_agent_is_listed() {
    let mut scan = Scan::default();
    scan.feed(&reply(&[(
        "c1",
        "shell",
        &shell("\"$LITEMIYU_BIN\" tool agent 查一查", "派一个😀"),
    )]));
    let mut inner = result(
        "c1.i1",
        "agent/started",
        &[
            ("job", "j1"),
            ("title", "查一查🔎"),
            ("session", "子会话-j1"),
        ],
        1_000,
    );
    inner.kind = Kind::Inner;
    inner.parent = "c1".into();
    inner.name = "subagent".into();
    scan.feed(&inner);
    scan.feed(&result("c1", "shell/done", &[], 1_100));
    scan.feed(&Record {
        job: Some(JobNote {
            agent: true,
            session: "子会话-j1".into(),
            ..report("j1", "done", (None, None, None), 2_000)
                .job
                .expect("有")
        }),
        ..report("j1", "done", (None, None, None), 2_000)
    });
    let seen = scan.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(
        (
            seen[0].job.as_str(),
            seen[0].agent,
            seen[0].title.as_str(),
            seen[0].session.as_deref(),
            seen[0].at,
            seen[0].command.as_deref(),
        ),
        ("j1", true, "查一查🔎", Some("子会话-j1"), Some(1_000), None)
    );
    assert_eq!(
        seen[0].end.as_ref().map(|e| e.reason.as_str()),
        Some("done")
    );
}
