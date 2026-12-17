//! CT-3 的几样（2026-12-14）：子代理留言等回复报 `waiting`。从 `tests.rs` 挪出来：那一份超了 500 行。

use super::super::Notice;
use super::scratch;
use std::sync::{Arc, Mutex};

/// CT-3（2026-12-14 项目主人定）：子代理给父会话留了言（`Jobs::agent_asked` 记着，父会话回了话去掉），这一轮结束报 `waiting`：
/// 作为一句别处来的话进日志、叫醒父会话（CT-9f2 起经命令派的也一样，不再交给等它的命令），表里同 `done` 不算在跑（`ask` 不干
/// 等它），还收留言、叫得醒，再报的照样作为一句别处来的话交。
#[test]
fn a_waiting_report_comes_as_a_message_and_so_does_the_next_one() {
    let dir = scratch("waiting");
    let mut session = crate::store::create(&dir, "s1", &dir, "p/m").expect("建得了");
    let jobs = session.attach_jobs(None);
    let link = super::super::AgentLink {
        session: "s1-kid".into(),
        log: Box::new(|| None),
        stop: Box::new(|| {}),
        tell: Box::new(|_| true),
        pulse: Arc::default(),
    };
    let id = jobs.reserve().expect("领得到编号");
    jobs.add_agent(&id, "Look", "call_1", link);
    jobs.landed("call_1");
    assert!(!jobs.agent_asked(&id), "没留过言");
    jobs.agent_message(&id, "要用哪个版本？😀");
    jobs.agent_answered(&id);
    assert!(!jobs.agent_asked(&id), "回过话了");
    jobs.agent_message(&id, "要用哪个版本？😀");
    assert!(jobs.agent_asked(&id), "留了言、还没回");
    assert!(!jobs.agent_asked(&id), "记号取过就没了");
    let waiting = super::super::Report {
        reason: "waiting",
        text: "要用哪个版本？😀".into(),
        ..super::super::Report::default()
    };
    jobs.agent_reported(&id, &waiting);
    let mut last = Vec::new();
    session.read(session.len() - 1, &mut last).expect("读得了");
    let last = String::from_utf8(last).expect("UTF-8");
    assert!(last.starts_with(r#"{"k":"user","text":"#), "{last}");
    assert!(last.contains(r#"reason=\"waiting\""#), "{last}");
    assert!(!last.contains(r#""quiet""#), "{last}");
    assert_eq!(jobs.agents_running(), 0, "不算在跑");
    assert_eq!(jobs.running(), 0);
    assert!(!jobs.agent_stopped(&id), "还收留言");
    jobs.agent_resumed(&id);
    assert_eq!(jobs.agents_running(), 1, "父会话回了话叫醒了它");
    let seen: Arc<Mutex<Vec<Notice>>> = Arc::default();
    let into = Arc::clone(&seen);
    jobs.on_notice(Arc::new(move |n| into.lock().unwrap().push(n)));
    let done = super::super::Report {
        reason: "done",
        text: "做完了".into(),
        ..super::super::Report::default()
    };
    jobs.agent_reported(&id, &done);
    let notices = seen.lock().unwrap();
    assert!(
        notices
            .iter()
            .any(|n| n.wakes && matches!(&n.what, super::super::What::Agent { reason: "done", .. })),
        "{notices:?}"
    );
    drop(notices);
    drop(jobs);
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}
