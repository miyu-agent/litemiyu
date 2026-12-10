//! 工具的输出不整份留着（`output.rs`）：落了盘、画不到的放掉，只占几十个字节，和输出多长无关；点开的、刚交来还没落盘的整份
//! 留着；读回来的照人看到的那一截补回，读不回来的记下原因。

use super::super::{Kind, StepKind, Transcript};
use super::{Then, shown};
use crate::config::Config;
use crate::core::{Block, Push, ToolStatus, Update};

fn apply(t: &mut Transcript, pushes: Vec<Push>) {
    let texts = Config::builtin().expect("出厂的配置读得懂").text().clone();
    for p in pushes {
        t.update(Update::Push(p), &texts);
    }
}

fn result(call: &str, text: &str) -> Push {
    Push::ToolResult {
        call_id: call.into(),
        status: ToolStatus::Ok,
        text: text.into(),
        said: None,
        display: Default::default(),
        detail: None,
    }
}

/// 一轮：你说一句，她调一次 `read`，结果是 `output`。
fn one_call(output: &str) -> Transcript {
    let mut t = Transcript::default();
    apply(
        &mut t,
        vec![
            Push::Said {
                seq: 1,
                text: "看看".into(),
            },
            Push::TurnStarted(1, None),
            Push::BlockStart {
                index: 0,
                block: Block::ToolCall("read".into()),
            },
            Push::Delta {
                index: 0,
                text: r#"{"file_path":"a.txt"}"#.into(),
            },
            Push::BlockEnd(0),
            Push::Calls(vec!["c1".into()]),
            result("c1", output),
        ],
    );
    t
}

/// 照出厂的配置判画不画得到。
fn leave(t: &mut Transcript) {
    let config = Config::builtin().expect("出厂的配置读得懂");
    let timeline = config.timeline.clone();
    t.leave_outputs(&|segment, step| shown(segment, step, &timeline));
}

fn step(t: &Transcript) -> &super::super::Step {
    let entry = t
        .entries
        .iter()
        .find(|e| e.kind == Kind::Steps)
        .expect("有时间线那一段");
    &entry.segment.as_ref().expect("有段").steps[0]
}

fn output(t: &Transcript) -> &str {
    match &step(t).kind {
        StepKind::Tool { output, .. } => output,
        _ => panic!("不是工具"),
    }
}

#[test]
fn a_settled_tool_step_holds_a_few_bytes_whatever_its_output() {
    let mut sizes = Vec::new();
    for len in [10, 1_000_000] {
        let mut t = one_call(&"读".repeat(len));
        leave(&mut t);
        assert_eq!(
            output(&t).len(),
            3 * len,
            "刚交来、日志里可能还没有它：整份留着"
        );
        apply(
            &mut t,
            vec![Push::TurnEnded(crate::core::EndReason::Completed)],
        );
        leave(&mut t);
        assert_eq!(output(&t), "", "这一轮结束了，日志里一定有它：放掉");
        assert_eq!(step(&t).output_len(), 3 * len, "长度照旧，行缓存的指纹不变");
        sizes.push(format!("{:?}", t.entries).len());
    }
    assert!(
        sizes[1].abs_diff(sizes[0]) < 64,
        "放掉以后一步占的和输出多长无关：{sizes:?}"
    );
}

#[test]
fn an_opened_step_keeps_its_output_and_closing_it_lets_go() {
    let mut t = one_call("内容");
    let at = t
        .entries
        .iter()
        .position(|e| e.kind == Kind::Steps)
        .expect("有段");
    t.entries[at].segment.as_mut().expect("有段").steps[0].open = Some(true);
    apply(
        &mut t,
        vec![Push::TurnEnded(crate::core::EndReason::Completed)],
    );
    leave(&mut t);
    assert_eq!(output(&t), "内容", "人点开着：画得到，留着");
    t.entries[at].segment.as_mut().expect("有段").steps[0].open = Some(false);
    t.recheck_outputs(at);
    leave(&mut t);
    assert_eq!(output(&t), "", "收起来了：放掉");
}

#[test]
fn read_back_output_keeps_only_what_was_shown_and_opens_when_it_arrives() {
    let mut t = one_call("人看到的");
    t.session = Some("s".into());
    apply(
        &mut t,
        vec![Push::TurnEnded(crate::core::EndReason::Completed)],
    );
    leave(&mut t);
    let at = t
        .entries
        .iter()
        .position(|e| e.kind == Kind::Steps)
        .expect("有段");
    let ask = t.want(at, 0, Then::Step(None)).expect("放掉了，要得了");
    assert_eq!((ask.call.as_str(), ask.nth, ask.after), ("c1", 0, 0));
    assert_eq!(step(&t).open, None, "到之前不点开");
    // 日志那一份后面接了子目录里的项目说明（以前的会话，`turn/below.rs` 接的）：只留人看到的那一截。
    let logged = "人看到的\n<system-reminder>项目说明</system-reminder>".to_string();
    assert!(
        t.output_back(ask.piece, &ask.call, ask.nth, Ok(logged))
            .is_some()
    );
    assert_eq!(output(&t), "人看到的");
    assert_eq!(step(&t).open, Some(true), "到了才点开");
}

#[test]
fn an_output_that_cannot_be_read_back_says_why_instead_of_staying_blank() {
    let mut t = one_call("看不到了");
    t.session = Some("s".into());
    apply(
        &mut t,
        vec![Push::TurnEnded(crate::core::EndReason::Completed)],
    );
    leave(&mut t);
    let at = t
        .entries
        .iter()
        .position(|e| e.kind == Kind::Steps)
        .expect("有段");
    let ask = t.want(at, 0, Then::Segment(None)).expect("要得了");
    assert!(
        t.output_back(
            ask.piece,
            &ask.call,
            ask.nth,
            Err("session log not read: gone".into())
        )
        .is_some()
    );
    let left = step(&t).left().expect("还是放掉的");
    assert!(left.lost.is_some(), "记下读不回来");
    assert_eq!(
        t.entries[at].segment.as_ref().expect("有段").open,
        Some(true),
        "照样点开，写一句为什么"
    );
}
