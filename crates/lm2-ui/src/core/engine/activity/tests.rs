//! 这个窗口有没有事在运行、后台的跑完了记「已完成」（SA-1b）。

use std::sync::{Arc, Mutex};

use super::Activity;
use crate::core::{Running, Update};

/// 一个只在内存里的会话（不写盘）和它的「还有事在运行」。
fn session(id: &str) -> (lm2_core::store::Session, Arc<lm2_core::store::Busy>) {
    let mut s = lm2_core::store::create_memory(id, std::path::Path::new("/"), "fake/m1");
    let jobs = s.attach_jobs(None);
    let busy = jobs.busy().expect("会话的表带着");
    (s, busy)
}

#[test]
fn a_parked_session_that_finishes_is_done_until_it_is_current_again() {
    let seen: Arc<Mutex<Vec<Running>>> = Arc::default();
    let log = Arc::clone(&seen);
    let activity = Activity::new(Arc::new(move |u| {
        if let Update::Running(r) = u {
            log.lock().unwrap().push(r);
        }
        true
    }));
    let last = || seen.lock().unwrap().last().cloned().unwrap_or_default();
    let (a, busy_a) = session("a");
    let (b, busy_b) = session("b");
    activity.set(
        vec![("a".into(), Arc::clone(&busy_a), true)],
        Some("a".into()),
    );
    assert_eq!(last(), Running::default(), "闲着");
    a.mark_busy(true);
    assert_eq!(last().busy, ["a"], "正在说话的这一轮在跑：工作中");
    // 换到 b，a 留在后台接着跑。
    activity.set(
        vec![
            ("b".into(), Arc::clone(&busy_b), true),
            ("a".into(), Arc::clone(&busy_a), true),
        ],
        Some("b".into()),
    );
    assert_eq!(last().busy, ["a"], "后台的在跑也算");
    a.mark_busy(false);
    assert_eq!(
        last(),
        Running {
            busy: vec![],
            done: vec!["a".into()]
        },
        "后台跑完了：已完成"
    );
    a.mark_busy(true);
    assert_eq!(
        last().done,
        Vec::<String>::new(),
        "又跑起来了：不再是已完成"
    );
    a.mark_busy(false);
    assert_eq!(last().done, ["a"]);
    // 正在说话的跑完了不记。
    b.mark_busy(true);
    b.mark_busy(false);
    assert_eq!(last().done, ["a"]);
    // 切回 a：消掉。
    activity.set(
        vec![("a".into(), Arc::clone(&busy_a), true)],
        Some("a".into()),
    );
    assert_eq!(last(), Running::default());
}
