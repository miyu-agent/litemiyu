//! 调用编号重复的会话（帮手三十四；假模型、一些本机起的模型服务每次回答都用同一串调用编号，比如每一轮都是 `call_1`）：
//! 重开以后每一轮照它自己那几条记录画，同编号的不互相盖掉；收着的那一步点开读回的是它自己那一轮的输出。

use super::{Event, Ui, at, line};
use crate::transcript::Kind;
use crate::ui::rows::Target;

/// 一轮：你说 `said`，她调 `shell`（编号一律 `call_1`），要人确认，人照 `decision` 答，结果是 `output`，再说一句。
fn turn(
    seq: &mut u64,
    said: &str,
    decision: &str,
    reason: Option<&str>,
    output: &str,
    ok: bool,
) -> Vec<Event> {
    let mut next = || {
        *seq += 1;
        *seq
    };
    let user = next();
    let reply = next();
    let ask = next();
    let answer = next();
    let tool = next();
    let words = next();
    let end = next();
    let reason = reason.map_or(String::new(), |r| format!(r#","reason":"{r}""#));
    vec![
        line(
            user,
            format!(r#"{{"k":"user","text":"{said}","at":{}}}"#, at(user)),
        ),
        line(
            reply,
            format!(
                r#"{{"k":"assistant","calls":[{{"id":"call_1","name":"shell","args":"{{\"command\":\"git push --force\",\"description\":\"Push\"}}"}}],"usage":{{"input":116,"output":10,"cache_read":56,"cache_write":0}},"model":"fake/m1","seen":{user},"first":300,"ms":500,"at":{}}}"#,
                at(reply)
            ),
        ),
        line(
            ask,
            format!(
                r#"{{"k":"ask","id":"call_1","hazard":"git_force_push","at":{}}}"#,
                at(ask)
            ),
        ),
        line(
            answer,
            format!(
                r#"{{"k":"answer","id":"call_1","decision":"{decision}"{reason},"at":{}}}"#,
                at(answer)
            ),
        ),
        line(
            tool,
            format!(
                r#"{{"k":"tool","id":"call_1","name":"shell","ok":{ok},"output":"{output}","at":{}}}"#,
                at(tool)
            ),
        ),
        line(
            words,
            format!(
                r#"{{"k":"assistant","text":"好的。","usage":{{"input":207,"output":10,"cache_read":147,"cache_write":0}},"model":"fake/m1","seen":{tool},"first":200,"ms":300,"at":{}}}"#,
                at(words)
            ),
        ),
        line(
            end,
            format!(r#"{{"k":"end","reason":"completed","at":{}}}"#, at(end)),
        ),
    ]
}

fn session() -> Vec<Event> {
    let mut seq = 0;
    let mut events = turn(&mut seq, "推一下", "once", None, "第一轮的输出", true);
    events.extend(turn(
        &mut seq,
        "再推",
        "deny",
        Some("先别推"),
        "第二轮被拒了",
        false,
    ));
    events
}

#[test]
fn reopening_a_session_with_repeated_call_ids_keeps_the_second_turns_refusal() {
    let ui = Ui::open(&session(), usize::MAX, 100, 60);
    let screen = ui
        .app
        .talk
        .transcript
        .entries
        .iter()
        .map(|e| e.text.clone())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        screen.contains("不允许 · 先别推"),
        "第二轮的「不允许」那一行在：\n{screen}"
    );
}

#[test]
fn opening_steps_with_the_same_call_id_reads_back_each_ones_own_output() {
    let mut ui = Ui::open(&session(), 5, 100, 60);
    let steps: Vec<usize> = ui
        .app
        .talk
        .transcript
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.kind == Kind::Steps)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(steps.len(), 2, "两轮各一段");
    for (k, want) in [(0, "第一轮的输出"), (1, "第二轮被拒了")] {
        let i = ui
            .app
            .talk
            .transcript
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.kind == Kind::Steps)
            .map(|(i, _)| i)
            .nth(k)
            .expect("有这一段");
        ui.app.toggle(Target::Segment(i));
        let screen = ui.settle().join("\n");
        assert!(
            screen.contains(want),
            "第 {} 段点开看到它自己的输出：\n{screen}",
            k + 1
        );
        let other = ["第一轮的输出", "第二轮被拒了"][1 - k];
        assert!(
            !screen.contains(other),
            "没读成别的轮同编号的那一份：\n{screen}"
        );
        let i = ui
            .app
            .talk
            .transcript
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.kind == Kind::Steps)
            .map(|(i, _)| i)
            .nth(k)
            .expect("有这一段");
        let opened = ui.app.talk.transcript.entries[i]
            .segment
            .as_ref()
            .and_then(|s| s.open);
        assert_eq!(opened, Some(true), "点开了");
        ui.app.toggle(Target::Segment(i));
        ui.settle();
    }
}
