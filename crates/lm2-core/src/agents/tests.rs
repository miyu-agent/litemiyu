//! 子代理的单元测试（阶段 3 P1）：回报的时机、截法，工具说明去掉几件。

use super::{Duty, cut, without};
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
