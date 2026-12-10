//! 工具那一步的输出不整份留在界面里（帮手三十四，`transcript/output.rs`、`app/outputs.rs`）：打开一份会话，收着的那一步只占
//! 几十个字节、和输出多长无关；点开它照日志读回来，画出来和整份留着时一样；读不回来的写一句为什么。

use super::{Event, Ui, at, line};
use crate::core::{Command, Update};
use crate::transcript::Kind;
use crate::ui::rows::Target;

impl Ui {
    /// 照引擎的做法交回点开的那一步放掉了的输出（`Command::ToolOutput`，`core/engine/outputs.rs`）：那一截日志里那个编号的
    /// 第几条工具结果。
    pub(super) fn output(&mut self, command: Command) {
        let Command::ToolOutput {
            session,
            piece,
            call,
            nth,
            after,
            upto,
        } = command
        else {
            panic!("要的不是工具的输出：{command:?}");
        };
        let text = self
            .slice(&session, after, upto)
            .iter()
            .filter_map(|e| lm2_core::record::Record::parse(e.line.as_bytes(), false).ok())
            .filter(|r| r.kind == lm2_core::record::read::Kind::Tool && r.id == call)
            .nth(nth as usize)
            .map(|r| r.output)
            .ok_or_else(|| "session log not read: not there".to_string());
        self.app.core(Update::ToolOutput {
            session,
            piece,
            call,
            nth,
            text,
        });
    }
}

/// 一轮：你说一句，她读一个文件（结果是 `lines` 行），再说一句。
fn session(lines: usize) -> Vec<Event> {
    let output: String = (1..=lines)
        .map(|n| format!("{n}\\t第 {n} 行的内容"))
        .collect::<Vec<_>>()
        .join("\\n");
    vec![
        line(
            1,
            format!(r#"{{"k":"user","text":"读一下","at":{}}}"#, at(1)),
        ),
        line(
            2,
            format!(
                r#"{{"k":"assistant","calls":[{{"id":"c1","name":"read","args":"{{\"file_path\":\"/tmp/a.txt\"}}"}}],"usage":{{"input":116,"output":10,"cache_read":56,"cache_write":0}},"model":"fake/m1","seen":1,"first":300,"ms":500,"at":{}}}"#,
                at(2)
            ),
        ),
        line(
            3,
            format!(
                r#"{{"k":"tool","id":"c1","name":"read","ok":true,"output":"{output}","at":{}}}"#,
                at(3)
            ),
        ),
        line(
            4,
            format!(
                r#"{{"k":"assistant","text":"读完了。","usage":{{"input":207,"output":10,"cache_read":147,"cache_write":0}},"model":"fake/m1","seen":3,"first":200,"ms":300,"at":{}}}"#,
                at(4)
            ),
        ),
        line(
            5,
            format!(r#"{{"k":"end","reason":"completed","at":{}}}"#, at(5)),
        ),
    ]
}

/// 时间线那一段是第几条。
fn steps_at(ui: &Ui) -> usize {
    ui.app
        .talk
        .transcript
        .entries
        .iter()
        .position(|e| e.kind == Kind::Steps)
        .expect("有时间线那一段")
}

#[test]
fn a_folded_tool_step_holds_the_same_few_bytes_however_long_its_output() {
    let small = Ui::open(&session(1), 5, 100, 30);
    let large = Ui::open(&session(20_000), 5, 100, 30);
    let size = |ui: &Ui| format!("{:?}", ui.app.talk.transcript.entries).len();
    let (small, large) = (size(&small), size(&large));
    assert!(
        large.abs_diff(small) < 256,
        "收着的工具那一步不整份留着输出：一行 {small} 字节、两万行 {large} 字节"
    );
}

#[test]
fn opening_a_folded_tool_step_reads_its_output_back_and_draws_it_in_full() {
    let mut ui = Ui::open(&session(200), 5, 100, 30);
    let i = steps_at(&ui);
    ui.app.toggle(Target::Segment(i));
    let screen = ui.settle().join("\n");
    assert!(
        screen.contains("第 199 行的内容"),
        "点开看到输出（视口跟着底下，看得到最后几行）：\n{screen}"
    );
    // 整份留着的那一份（开着同一份会话、点开以后不放）画的一样。
    let mut kept = Ui::open(&session(200), usize::MAX, 100, 30);
    let i = steps_at(&kept);
    kept.app.toggle(Target::Segment(i));
    assert_eq!(
        kept.settle().join("\n"),
        screen,
        "读回来的和留着的画出来一样"
    );
    // 收起来再点开：又放掉、又读回，还是一样。
    let i = steps_at(&ui);
    ui.app.toggle(Target::Segment(i));
    ui.settle();
    ui.app.toggle(Target::Segment(i));
    assert_eq!(ui.settle().join("\n"), screen, "再点开一次一样");
}

#[test]
fn a_tool_output_that_cannot_be_read_back_opens_with_a_sentence_saying_so() {
    let mut ui = Ui::open(&session(3), 5, 100, 30);
    let i = steps_at(&ui);
    ui.app.toggle(Target::Segment(i));
    // 引擎读不回来（日志读不了）：交原因，不交字。
    let wanted = std::mem::take(&mut ui.app.talk.wanted);
    let Some(Command::ToolOutput {
        session,
        piece,
        call,
        nth,
        ..
    }) = wanted
        .into_iter()
        .find(|c| matches!(c, Command::ToolOutput { .. }))
    else {
        panic!("收着的那一步放掉了输出，点开要向引擎要");
    };
    ui.app.core(Update::ToolOutput {
        session,
        piece,
        call,
        nth,
        text: Err("session log not read: Input/output error".into()),
    });
    let screen = ui.settle().join("\n");
    assert!(
        screen.contains("会话暂时无法读取"),
        "写一句为什么：\n{screen}"
    );
    assert!(!screen.contains("行的内容"), "没有字：\n{screen}");
}
