//! 任务表（`jobs.rs`）的单元测试：从 `jobs.rs` 挪出来，那一份超了 500 行。

use std::time::{Duration, Instant};

use super::{Jobs, PanelItem};
use crate::core::{ChildEnd, JobEnd, JobStart};

fn started(job: &str, agent: bool) -> JobStart {
    JobStart {
        call_id: format!("call_{job}"),
        job: job.into(),
        agent,
        title: format!("做 {job}"),
        session: agent.then(|| format!("s-{job}")),
        fork: false,
        at: None,
    }
}

#[test]
fn commands_list_running_first_and_agents_are_found_by_session() {
    let now = Instant::now();
    let mut jobs = Jobs::default();
    jobs.start(&started("j1", false), "sleep 9".into(), now);
    jobs.start(&started("j2", true), "做 j2".into(), now);
    jobs.start(&started("j3", false), "make".into(), now);
    jobs.start(&started("j1", false), "又来一次".into(), now);
    assert_eq!(jobs.running_commands(), 2);
    let end = JobEnd {
        job: "j1".into(),
        reason: "exited".into(),
        exit_code: Some(0),
        signal: None,
        duration_ms: Some(1500),
    };
    let ended = jobs.end(&end, now).expect("认识");
    assert_eq!(ended.title, "sleep 9", "同一个编号不重记");
    assert_eq!(
        ended.ended.as_ref().map(|e| e.took),
        Some(Duration::from_millis(1500))
    );
    let order = jobs.panel_items(false);
    assert_eq!(
        order,
        [PanelItem::Job("j3".into()), PanelItem::Job("j1".into())],
        "在跑的在前"
    );
    assert_eq!(jobs.running_commands(), 1);
    assert_eq!(jobs.agent("s-j2").map(|j| j.id.as_str()), Some("j2"));
    let report = ChildEnd {
        job: "j2".into(),
        session: "s-j2".into(),
        reason: "done".into(),
        text: "好了".into(),
        at: None,
    };
    assert!(jobs.report(&report, now).is_some_and(|j| j.ended.is_some()));
    assert!(
        jobs.end(
            &JobEnd {
                job: "j9".into(),
                ..end
            },
            now
        )
        .is_none(),
        "不认识的"
    );
}

/// SA-1a：读回的带着派出去的时刻，读秒照它接着算，不从收到的那一刻算起；报回来的照报的时刻算用时。
#[test]
fn replayed_jobs_count_from_when_they_were_sent() {
    let now = Instant::now();
    let mut jobs = Jobs::default();
    let mut start = started("j1", true);
    start.at = Some(lm2_core::store::now_ms() - 90_000);
    jobs.start(&start, "做 j1".into(), now);
    let took = jobs.by_id("j1").map(|j| j.elapsed(now).as_secs());
    assert!(took.is_some_and(|s| (89..=91).contains(&s)), "{took:?}");
    let report = ChildEnd {
        job: "j1".into(),
        session: "s-j1".into(),
        reason: "done".into(),
        text: String::new(),
        at: Some(lm2_core::store::now_ms() - 30_000),
    };
    let ended = jobs.report(&report, now).and_then(|j| j.ended.clone());
    let took = ended.map(|e| e.took.as_secs());
    assert!(took.is_some_and(|s| (59..=61).contains(&s)), "{took:?}");
    let later = now + Duration::from_secs(600);
    assert_eq!(
        jobs.by_id("j1").map(|j| j.elapsed(later).as_secs()),
        took,
        "报完了的不再走"
    );
}

/// SA-1a：「运行中」只照引擎说的（`running`）：报完了的又在跑、不欠回报的那一轮跑完又照完成算；被停掉的不算回来。
#[test]
fn only_the_engine_says_whether_an_agent_runs_again() {
    let now = Instant::now();
    let mut jobs = Jobs::default();
    jobs.start(&started("j1", true), "做 j1".into(), now);
    let report = ChildEnd {
        job: "j1".into(),
        session: "s-j1".into(),
        reason: "done".into(),
        text: String::new(),
        at: None,
    };
    jobs.report(&report, now);
    jobs.running("s-j1", true, now);
    assert!(
        jobs.agent("s-j1").is_some_and(|j| j.ended.is_none()),
        "又在跑"
    );
    jobs.running("s-j1", false, now + Duration::from_secs(3));
    let ended = jobs.agent("s-j1").and_then(|j| j.ended.clone());
    assert_eq!(ended.as_ref().map(|e| e.reason.as_str()), Some("done"));
    assert_eq!(ended.map(|e| e.took), Some(Duration::from_secs(3)));
    let stopped = ChildEnd {
        reason: "stopped".into(),
        ..report
    };
    jobs.report(&stopped, now);
    jobs.running("s-j1", true, now);
    assert!(
        jobs.agent("s-j1").is_some_and(|j| j.ended.is_some()),
        "被停掉的不算回来"
    );
    jobs.tokens("s-j1", 500);
    jobs.tokens("s-j1", 200);
    assert_eq!(
        jobs.agent("s-j1").map(|j| j.activity.tokens),
        Some(500),
        "少的不要"
    );
}

/// 经通道派的子代理（`litemiyu tool agent`）由一条条后台命令派，谁先连上通道没准。
fn sent_from(call: &str, job: &str, title: &str) -> JobStart {
    JobStart {
        call_id: call.into(),
        job: job.into(),
        agent: true,
        title: title.into(),
        session: Some(format!("s-{job}")),
        fork: false,
        at: None,
    }
}

fn shell(call: &str, job: &str) -> JobStart {
    JobStart {
        call_id: call.into(),
        job: job.into(),
        agent: false,
        title: String::new(),
        session: None,
        fork: false,
        at: None,
    }
}

/// CT-3b：子代理状态行照派出它的外层调用的先后排，和它连上通道的先后无关；外层调用没记过的（前台命令里派的）、人用 `!` 打的
/// 命令里派的照到的先后排在后面。子代理自己派的一层也一样。
#[test]
fn subagents_follow_the_order_of_the_calls_that_sent_them_not_when_they_arrived() {
    let now = Instant::now();
    let mut jobs = Jobs::default();
    for (call, job) in [("call_0", "j1"), ("call_1", "j2"), ("call_2", "j3")] {
        jobs.start(&shell(call, job), format!("命令 {call}"), now);
    }
    let arrived = [
        sent_from("call_2.i1", "j4", "活三😀"),
        sent_from("call_0.i2", "j5", "活一"),
        sent_from("call_9.i3", "j6", "前台里派的"),
        sent_from("call_1.i4", "j7", "活二"),
        sent_from("i5", "j8", "人打的命令里派的"),
        sent_from("call_0.i6", "j9", "活一又一个"),
    ];
    for one in &arrived {
        jobs.start(one, one.title.clone(), now);
    }
    let titles = |jobs: &Jobs, viewing: Option<&str>| -> Vec<String> {
        jobs.listed(viewing)
            .iter()
            .map(|j| j.title.clone())
            .collect()
    };
    assert_eq!(
        titles(&jobs, None),
        [
            "活一",
            "活一又一个",
            "活二",
            "活三😀",
            "前台里派的",
            "人打的命令里派的"
        ]
    );
    assert_eq!(
        jobs.agents().map(|j| j.id.as_str()).collect::<Vec<_>>(),
        ["j5", "j9", "j7", "j4", "j6", "j8"]
    );
    assert_eq!(jobs.running_commands(), 3, "后台命令照旧");
    // 「活二」自己派的两个：它的两条后台命令照先后起，子代理反着到。
    let kid = "s-j7";
    jobs.start_nested(kid, &shell("call_0", "j7.a"), now);
    jobs.start_nested(kid, &shell("call_1", "j7.b"), now);
    jobs.start_nested(kid, &sent_from("call_1.i1", "j7.1", "孙二"), now);
    jobs.start_nested(kid, &sent_from("call_0.i2", "j7.2", "孙一"), now);
    assert_eq!(
        titles(&jobs, Some(kid)),
        [
            "活一",
            "活一又一个",
            "活二",
            "孙一",
            "孙二",
            "活三😀",
            "前台里派的",
            "人打的命令里派的"
        ]
    );
}
