//! 旁白、人点开过的不再钉住整段（帮手六十五，`transcript/kept.rs`）：界面那一头写进正文的旁白（这里用监视的命令出了一批行那一行，
//! 走 `updates.rs` 的 `pin_written`）落在段的开头、中间、末尾，回答进行中来的回报落在一段时间线里；人点开过一步。只留几屏的
//! 那一份照样把这些段放掉，翻到顶再翻回来，每一屏和全留的那一份逐行一样；回到底以后带旁白的段确实放掉了。补发时日志里记着
//! 的粘贴块照看着发时那样收成块，旧日志没记的照原样整段。字里有中文、表情、组合字符。

use crate::config::Config;
use crate::core::{Core, Push, Update};
use crate::term::event::KeyCode;
use crate::ui::rows::Target;

use super::undo::page_up_and_back;
use super::{Event, SESSION, Ui, line, replayed, session};
use crate::app::App;

/// 同 [`Ui::open`]，补发的第 `k` 条推送以后（`asides` 里的每一个）交一条「监视的命令出了一批行」：界面那一头写一行旁白。
fn open_with(events: &[Event], keep: usize, asides: &[usize]) -> Ui {
    let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), Core::idle());
    app.media.keep_screens = keep;
    app.config.layout.relayout_budget_ms = 60_000;
    app.talk.workdir = Some(std::path::PathBuf::from("/tmp"));
    let mut ui = Ui {
        app,
        events: events.to_vec(),
        width: 72,
        height: 20,
        child: None,
    };
    ui.draw();
    ui.app.core(Update::Ready(SESSION.to_string()));
    for (k, push) in replayed(events).into_iter().enumerate() {
        ui.app.core(Update::Push(push));
        if asides.contains(&k) {
            ui.app.core(Update::Push(Push::JobLines {
                job: format!("任务{k}"),
                text: format!("🙂第 {k} 批：e\u{301} 中间的字 a\u{308}"),
                lines: 1,
            }));
        }
    }
    ui.settle();
    ui
}

/// 补发的推送里各处的下标：每一句你说的话以后（段的开头）、每一轮结束以后（段的末尾）、每一次工具结果以后（一轮进行中）。
fn spots(events: &[Event]) -> (Vec<usize>, Vec<usize>, Vec<usize>) {
    let (mut said, mut ended, mut tool) = (Vec::new(), Vec::new(), Vec::new());
    for (k, push) in replayed(events).iter().enumerate() {
        match push {
            Push::Said { .. } => said.push(k),
            Push::TurnEnded(_) => ended.push(k),
            Push::ToolResult { .. } => tool.push(k),
            _ => {}
        }
    }
    (said, ended, tool)
}

fn notes(ui: &Ui) -> usize {
    let t = &ui.app.talk.transcript;
    let steps = t
        .entries
        .iter()
        .flat_map(|e| e.segment.iter().flat_map(|s| &s.steps))
        .filter(|s| matches!(s.kind, crate::transcript::StepKind::Report { .. }))
        .count();
    t.entries.iter().filter(|e| e.aside).count() + steps
}

#[test]
fn asides_at_the_start_middle_and_end_of_pieces_are_shed_and_come_back_in_place() {
    let events = session(80);
    let (said, ended, tool) = spots(&events);
    // 前面几段里：段的开头、末尾，一轮进行中（回报进时间线）；各几处。
    let mut at = vec![
        said[3], said[10], ended[5], ended[12], ended[20], tool[2], tool[9],
    ];
    at.sort_unstable();
    let mut full = open_with(&events, usize::MAX, &at);
    let mut kept = open_with(&events, super::super::SCREENS, &at);
    assert_eq!(full.draw(), kept.draw(), "打开以后底下一样");
    assert_eq!(notes(&full), at.len(), "全留的那一份旁白、回报都在");
    assert!(
        notes(&kept) < at.len(),
        "只留几屏的：带旁白的段放掉了（原来整段钉住、一段都不放）"
    );
    // 留下来的只有旁白那几条（一条一两百字节），不是整段。
    let left = kept.app.talk.transcript.kept_bytes();
    assert!(
        left > 0 && left < at.len() * 2048,
        "留下来的旁白 {left} 字节"
    );
    page_up_and_back(&mut full, &mut kept);
    assert!(
        kept.resident() * 4 < full.resident(),
        "回到底以后又放掉了：常驻 {} 条",
        kept.resident()
    );
}

#[test]
fn a_step_opened_by_hand_stays_open_after_its_piece_is_shed_and_read_back() {
    let events = session(70);
    let mut full = Ui::open(&events, usize::MAX, 72, 20);
    let mut kept = Ui::open(&events, super::super::SCREENS, 72, 20);
    // 翻到顶，两边都点开最前面那一段时间线里的第一步。
    while full.first() > 0 {
        super::both(&mut full, &mut kept, KeyCode::PageUp, "上翻");
    }
    for ui in [&mut full, &mut kept] {
        let i = ui
            .app
            .talk
            .transcript
            .entries
            .iter()
            .position(|e| e.segment.as_ref().is_some_and(|s| !s.steps.is_empty()))
            .expect("有时间线");
        ui.app.toggle(Target::Segment(i));
        ui.app.toggle(Target::Step(i, 0));
        ui.settle();
    }
    assert_eq!(full.draw(), kept.draw(), "点开以后一样");
    let opened = |ui: &Ui| {
        ui.app.talk.transcript.entries.iter().any(|e| {
            e.segment
                .as_ref()
                .is_some_and(|s| s.steps.first().is_some_and(|st| st.open == Some(true)))
        })
    };
    // 翻回底：点开过的那一段放掉了（原来整段钉住）；再翻到顶，读回来照旧开着，每一屏一样。
    while full.app.screen.view.top.is_some() {
        super::both(&mut full, &mut kept, KeyCode::PageDown, "下翻");
    }
    assert!(!opened(&kept), "点开过的那一段放掉了");
    page_up_and_back(&mut full, &mut kept);
    while full.first() > 0 {
        super::both(&mut full, &mut kept, KeyCode::PageUp, "再上翻");
    }
    assert!(opened(&kept), "读回来照旧开着");
}

/// 第 `seq` 行是带着粘贴块的你说的一句：`before` 粘贴 `pasted` `after`，日志里记不记块的范围。
fn pasted_line(seq: u64, before: &str, pasted: &str, after: &str, record: bool) -> Event {
    let text = format!("{before}{pasted}{after}");
    let from = before.len();
    let to = from + pasted.len();
    let label = "[已粘贴 3 行]";
    let one = [(from, to, label)];
    let blocks: &[(usize, usize, &str)] = if record { &one } else { &[] };
    let raw = lm2_core::record::user_pasted(&text, None, None, &[], blocks);
    line(seq, String::from_utf8(raw).expect("utf-8"))
}

#[test]
fn a_paste_recorded_in_the_log_is_drawn_as_a_block_again_and_an_old_log_shows_it_whole() {
    let paste = "粘进来的第一行🙂\n第二行 e\u{301}\n第三行 a\u{308} 末尾😀";
    for record in [true, false] {
        let mut events = session(40);
        // 放在中间：前后都有好几段（放掉、读回都会碰到它）。
        let at = events
            .iter()
            .position(|e| e.line.contains("第 20 轮的第 0 行"))
            .expect("第 20 轮");
        let seq = events[at].seq.get();
        events[at] = pasted_line(seq, "😀看看这段：", paste, " 怎么样", record);
        let mut full = Ui::open(&events, usize::MAX, 72, 20);
        let mut kept = Ui::open(&events, super::super::SCREENS, 72, 20);
        let entry = full
            .app
            .talk
            .transcript
            .entries
            .iter()
            .find(|e| e.seq == Some(seq))
            .expect("那一句");
        match record {
            true => {
                assert_eq!(entry.text, "😀看看这段：[已粘贴 3 行] 怎么样", "收成块");
                assert_eq!(entry.pasted.len(), 1);
                assert_eq!(&*entry.pasted[0].full, paste, "块里是原文");
            }
            false => {
                assert!(
                    entry.text.contains("第二行"),
                    "旧日志照原样整段：{:?}",
                    entry.text
                );
                assert!(entry.pasted.is_empty());
            }
        }
        page_up_and_back(&mut full, &mut kept);
    }
}
