//! 子代理列表项的 `activity` 带等模型多久、几条没读（主线 XM-1 的 `Pulse`，2026-12-10 帮手一百三十八）。

use super::super::{Live, Peek, Scan, Words, snapshot};
use super::{listed, reply, result};

/// 子代理在等模型回答、父会话的留言没读完时，`activity` 照主线 XM-1 的 `Pulse` 带 `askingMs`、`unread`（2026-12-10 帮手一百三十八）：
/// 没在等的不带 `askingMs`，都读了的 `unread` 是 0，没有现场的（`Pulse` 拿不到）两样都不带；别的格不变。
#[test]
fn a_running_agent_says_how_long_it_has_waited_and_how_many_messages_it_has_not_read() {
    let zh = Words::load("zh").expect("编进程序的字");
    let mut scan = Scan::default();
    scan.feed(&reply(&[("a1", "agent", "{}")]));
    let fields: &[(&str, &str)] = &[("job", "j1"), ("title", "等模型⏳"), ("session", "s-1")];
    scan.feed(&result("a1", "agent/started", fields, 10));
    let listed = [listed("j1", "agent", None, 990)];
    let shown = |now: Option<lm2_core::jobs::Now>| {
        let peek = |_: &str| {
            let peek = Peek {
                working: true,
                doing: vec!["shell".into()],
                ..Peek::default()
            };
            Some(match &now {
                Some(now) => peek.pulsed(now),
                None => peek,
            })
        };
        let live = Live {
            listed: &listed,
            known: &|_| Some(true),
            peek: &peek,
            doing: &|_| None,
            talkable: &|_| true,
            now: 1_000,
        };
        snapshot(&zh, &scan, &live)["jobs"][0]["activity"].clone()
    };
    let waiting = lm2_core::jobs::Now {
        asking: Some(std::time::Duration::from_millis(83_250)),
        tools: Vec::new(),
        unread: 2,
        working: true,
    };
    let activity = shown(Some(waiting));
    assert_eq!(
        (&activity["askingMs"], &activity["unread"]),
        (&83_250u64.into(), &2u64.into())
    );
    assert_eq!(
        (&activity["working"], &activity["tools"][0]),
        (&true.into(), &"shell".into()),
        "原来的几格不变"
    );
    let read = lm2_core::jobs::Now {
        working: true,
        ..lm2_core::jobs::Now::default()
    };
    let activity = shown(Some(read));
    assert!(
        activity.get("askingMs").is_none(),
        "没在等模型的不带：{activity:?}"
    );
    assert_eq!(activity["unread"], 0u64, "都读了的是 0");
    let activity = shown(None);
    assert!(activity.get("askingMs").is_none() && activity.get("unread").is_none());
    assert_eq!(
        activity.as_object().map(|m| m.len()),
        Some(2),
        "{activity:?}"
    );
}
