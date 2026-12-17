//! 子代理的单元测试（阶段 3 P1）：回报的时机、截法，工具说明去掉几件。

use super::{Duty, cut, fork_point, without};
use crate::turn::End;

#[test]
fn a_report_is_owed_by_the_parent_and_waits_for_its_own_subagents() {
    let mut duty = Duty::default();
    duty.started();
    duty.replied("first");
    duty.ended(End::Completed);
    assert!(duty.take(0).is_none(), "父会话没发话：不欠");
    duty.from_parent();
    duty.started();
    duty.replied("working");
    duty.replied("  ");
    duty.ended(End::Completed);
    assert!(duty.take(1).is_none(), "自己派的还没报完");
    let report = duty.take(0).expect("该报了");
    assert_eq!((report.reason, report.text.as_str()), ("done", "working"));
    assert!(!report.person && !report.truncated);
    assert!(duty.take(0).is_none(), "报过了不再欠");
}

#[test]
fn an_interrupted_turn_does_not_report_and_a_person_is_noted() {
    let mut duty = Duty::default();
    duty.from_parent();
    duty.from_person();
    duty.started();
    duty.ended(End::Interrupted);
    assert!(duty.take(0).is_none(), "被打断的那一轮不报");
    duty.started();
    duty.replied("again");
    duty.ended(End::MaxSteps);
    let report = duty.take(0).expect("到了上限也算结束");
    assert!(report.person, "欠着的几轮里人说过话");
}

/// 子代理这一轮给父会话留了言（CT-3，2026-12-14 项目主人定）：报 `waiting`，接着欠着；父会话回了话、它接着做完的那一份照
/// `done` 报。
#[test]
fn a_turn_that_asked_the_parent_reports_waiting_and_still_owes() {
    let mut duty = Duty::default();
    duty.from_parent();
    duty.started();
    duty.replied("要用哪个版本？");
    duty.ended(End::Completed);
    duty.asked();
    assert!(duty.take(1).is_none(), "自己派的还没报完：照旧等");
    let report = duty.take(0).expect("该报了");
    assert_eq!(
        (report.reason, report.text.as_str()),
        ("waiting", "要用哪个版本？")
    );
    assert!(duty.owes(), "接着欠着");
    duty.from_parent();
    duty.started();
    duty.replied("做完了😀");
    duty.ended(End::Completed);
    let report = duty.take(0).expect("做完了报");
    assert_eq!((report.reason, report.text.as_str()), ("done", "做完了😀"));
    assert!(!duty.owes());
}

/// 子代理这一轮结束时还定着下一次醒来（CT-4c，2026-12-14 项目主人定）：报 `scheduled`，接着欠着；醒来的那几轮又定下一次的，
/// 父会话没再发话就不再报；父会话发了话的照样报；最后不再定的那一轮照 `done` 报。两样都有的照 `scheduled`。
#[test]
fn a_turn_that_scheduled_a_wakeup_reports_scheduled_and_still_owes() {
    let mut duty = Duty::default();
    duty.from_parent();
    duty.started();
    duty.replied("CI 还在跑，十分钟后再看🚀");
    duty.ended(End::Completed);
    duty.scheduled();
    assert!(duty.take(1).is_none(), "自己派的还没报完：照旧等");
    let report = duty.take(0).expect("该报了");
    assert_eq!(
        (report.reason, report.text.as_str()),
        ("scheduled", "CI 还在跑，十分钟后再看🚀")
    );
    assert!(duty.owes(), "接着欠着");
    // 到点醒来，又定了下一次：父会话没再发话，不再报。
    duty.started();
    duty.replied("还在跑");
    duty.ended(End::Completed);
    duty.scheduled();
    assert!(duty.take(0).is_none(), "报过 scheduled 了，不再报");
    assert!(duty.owes());
    // 父会话发了话、这一轮又留了言又定了下一次：照 `scheduled` 报。
    duty.from_parent();
    duty.started();
    duty.replied("收到，接着盯着");
    duty.ended(End::Completed);
    duty.asked();
    duty.scheduled();
    let report = duty.take(0).expect("父会话发了话：报");
    assert_eq!(report.reason, "scheduled");
    // 最后一轮不再定：照 `done` 报，不再欠。
    duty.started();
    duty.replied("CI 过了✅");
    duty.ended(End::Completed);
    let report = duty.take(0).expect("做完了报");
    assert_eq!((report.reason, report.text.as_str()), ("done", "CI 过了✅"));
    assert!(!duty.owes());
}

#[test]
fn a_long_report_keeps_head_and_tail() {
    let text: String = "字".repeat(30_010);
    let (cut, truncated) = cut(&text);
    assert!(truncated);
    assert!(
        cut.contains("[... 10 characters omitted ...]"),
        "{}",
        &cut[..60]
    );
    assert_eq!(cut.chars().filter(|&c| c == '字').count(), 30_000);
    assert_eq!(super::cut("短的"), ("短的".to_owned(), false));
}

#[test]
fn tools_are_dropped_by_name() {
    let tools = r#"[{"type":"function","function":{"name":"ask_user"}},{"type":"function","function":{"name":"read"}},{"type":"function","function":{"name":"sessions"}}]"#;
    assert_eq!(
        without(tools, &["ask_user", "sessions"]),
        r#"[{"type":"function","function":{"name":"read"}}]"#
    );
}

/// CT-3：经命令派的 fork（外层是放在后台跑的 `shell`），分叉点是调了那次 `shell` 的回答，不是会话后来又说的；原生派的、找不到
/// 外层调用的照最后一条回答。
#[test]
fn a_fork_from_a_command_forks_at_the_answer_that_ran_the_command() {
    let session = crate::store::create_memory("s1", std::path::Path::new("/"), "fake/m1");
    let log = session.log();
    let lines: [&str; 5] = [
        r#"{"k":"user","text":"派一个 fork 😀"}"#,
        r#"{"k":"assistant","text":"","calls":[{"id":"c1","name":"shell","args":"{}"},{"id":"c2","name":"view","args":"{}"}]}"#,
        r#"{"k":"tool","id":"c1","name":"shell","ok":true,"output":"j1\r\n"}"#,
        r#"{"k":"assistant","text":"派出去了。","calls":[{"id":"c3","name":"shell","args":"{}"}]}"#,
        r#"{"k":"assistant","text":"还在等。"}"#,
    ];
    for line in lines {
        log.append(line.as_bytes()).expect("写得进");
    }
    let names =
        |calls: Vec<(String, String)>| calls.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
    let (at, calls) = fork_point(log, Some("c1")).expect("找得到");
    assert_eq!(
        (at, names(calls)),
        (2, vec!["c1".to_owned(), "c2".to_owned()])
    );
    let (at, calls) = fork_point(log, None).expect("找得到");
    assert_eq!((at, names(calls)), (5, vec![]));
    let (at, _) = fork_point(log, Some("c9")).expect("找得到");
    assert_eq!(at, 5, "找不到外层调用的照最后一条回答");
}
