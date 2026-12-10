use super::written::written;

#[test]
fn only_finished_blocks_of_a_reply_being_written_count_as_written() {
    // 一个空行都没有：一块都没写完。
    assert_eq!(written("第一段的头一行\n第二行"), 0);
    // 表头那一行要等下一行到了才认得出是表格：空行以后的都不算。
    let text = "一段话。\n\n| 名称 | 用途 |\n|-";
    assert_eq!(&text[..written(text)], "一段话。\n\n");
    // 最后的空行还没换行（只到了几个空格）：不算空行。
    assert_eq!(written("一段话。\n   "), 0);
    // 代码写到一半、只到了缩进的那一行：整段代码都不算，到它的开头为止（2026-11-23 真终端里那一行印成了空行）。
    let text = "说明。\n\n```rust\nfn main() {\n\n    let a = 1;\n        ";
    assert_eq!(&text[..written(text)], "说明。\n\n");
    // 代码写完了、后面空了一行：连代码一起算。
    let text = "说明。\n\n```rust\nfn main() {}\n```\n\n接着";
    assert_eq!(
        &text[..written(text)],
        "说明。\n\n```rust\nfn main() {}\n```\n\n"
    );
    // 围栏紧跟在一段话后面、中间没有空行：那段话还不算写完（没有空行隔开）。
    assert_eq!(written("说明。\n~~~\ncode\n"), 0);
}

/// 照 `shellhook/run/frame.rs` 的 `paint` 记「印进滚动历史的有几行」：每画一帧，定下来的那几行接着印；`last` 的全印。
struct Printed {
    lines: Vec<String>,
    count: usize,
}

impl Printed {
    fn paint(&mut self, app: &crate::app::App, mark: (u64, Option<u64>), last: bool) {
        let now = std::time::Instant::now();
        let clock = crate::ui::live::Clock {
            now,
            started: now,
            spin_ms: 1,
            marks: false,
        };
        let laid = app.lay_inline(&super::Laying::default(), mark, 78, clock);
        let total = laid.lines.len();
        let from = self.count.min(total);
        let settled = match last {
            true => total,
            false => laid.settled.clamp(from, total),
        };
        self.lines
            .extend(laid.lines[from..settled].iter().map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            }));
        self.count = settled;
    }
}

#[test]
fn a_frame_painted_between_the_undo_and_the_resent_sentence_does_not_eat_the_answer() {
    // shell 集成里 `/edit` 改过以后回车（`--redo`）：会话线程先推「撤掉了上一轮」（界面画一行撤销说明），落好重发的那句再推
    // 「重发」（那一行说明藏起来）。机器慢的时候两条中间画了一帧（2026-11-26 在 aarch64 等的模拟器里 9 遍红 9 遍）：那一行
    // 说明不能先印进滚动历史，不然藏起来以后照行数记着的「印到哪」越过了后来的回答，回答没印出来。
    use crate::config::Config;
    use crate::core::{Block, Core, EndReason, Push, Update};
    let mut app = crate::app::App::new(Config::builtin().expect("出厂的配置读得懂"), Core::idle());
    app.core(Update::Ready("01a1d25d-b0db-733a-a362-186ba586969e".into()));
    let log = [
        r#"{"k":"user","text":"写错了的一句","at":1794470400000}"#,
        r#"{"k":"assistant","text":"第一句的回答","usage":{"input":10,"output":3,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":1,"first":100,"ms":200,"at":1794470401000}"#,
        r#"{"k":"end","reason":"completed","at":1794470402000}"#,
    ];
    let replayed = crate::core::replay_lines(
        log.iter()
            .enumerate()
            .map(|(at, line)| (at, line.as_bytes())),
        false,
    );
    for push in replayed {
        app.core(Update::Push(push));
    }
    // 同 `shellhook/run/step.rs` 的 `go`。
    let before = app.last_entry_inline();
    app.redo_inline(crate::input::Draft::plain("改对了的一句"));
    assert!(
        app.editing_inline() || app.answering_inline(),
        "照重做发出去了"
    );
    let mark = (
        before,
        Some(app.last_entry_inline()).filter(|id| *id > before),
    );
    let mut printed = Printed {
        lines: Vec::new(),
        count: 0,
    };
    printed.paint(&app, mark, false);
    let cause = "redo-1-1794470403000".to_string();
    app.core(Update::Push(Push::Reverted {
        turns: vec![1],
        seq: 4,
        cause: Some(cause.clone()),
    }));
    // 慢的时候：撤销说明到了、重发的那句还没到，画了一帧。
    printed.paint(&app, mark, false);
    for push in [
        Push::Resent(cause),
        Push::UserMessage(5),
        Push::TurnStarted(5, Some(5)),
        Push::BlockStart {
            index: 0,
            block: Block::Text,
        },
        Push::Delta {
            index: 0,
            text: "改过以后的回答".into(),
        },
        Push::BlockEnd(0),
    ] {
        app.core(Update::Push(push));
    }
    // 下一帧时回答已经写完：同模拟器里红的那几遍，回答和重发的那句是同一帧到的。
    app.core(Update::Push(Push::TurnEnded(EndReason::Completed)));
    printed.paint(&app, mark, true);
    let all = printed.lines.join("\n");
    assert!(all.contains("改过以后的回答"), "回答印出来了：\n{all}");
    assert!(!all.contains("已撤回"), "重做不留撤销说明：\n{all}");
}
