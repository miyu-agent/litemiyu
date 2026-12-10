//! 窗口缩到很小、或者很宽很高时的鼠标（帮手七十四，2026-11-28，审计第一批第 7 条）：0 行、1 行、1 列，6 行（空闲时正文区排成
//! `(y=1, h=0)`），按住以后窗口变了再拖、松开；首页、开着命令列表、输入历史列表、提问抽屉的各来一遍。每一处的移动、按下、拖、
//! 松开、滚轮都不许崩。

use crate::term::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use super::{Ui, session};
use crate::core::{Asking, Push, Update};

const KINDS: [MouseEventKind; 6] = [
    MouseEventKind::Moved,
    MouseEventKind::Down(MouseButton::Left),
    MouseEventKind::Drag(MouseButton::Left),
    MouseEventKind::Up(MouseButton::Left),
    MouseEventKind::ScrollUp,
    MouseEventKind::ScrollDown,
];

/// 0 行、1 行、1 列、空闲时正文区高 0 的那几个高度、很宽、很高。
const SIZES: [(u16, u16); 16] = [
    (0, 0),
    (1, 0),
    (0, 1),
    (1, 1),
    (80, 1),
    (80, 2),
    (80, 3),
    (80, 4),
    (80, 5),
    (80, 6),
    (80, 7),
    (80, 8),
    (1, 40),
    (3, 12),
    (400, 6),
    (30, 300),
];

/// 要点的那几格：矮的每一行都点，宽的、高的取边上和当中；窗口外面一格也点。
fn spots(width: u16, height: u16) -> Vec<(u16, u16)> {
    let pick = |n: u16, all: bool| -> Vec<u16> {
        if all {
            (0..=n).collect()
        } else {
            vec![0, 1, 2, n / 2, n.saturating_sub(2), n.saturating_sub(1), n]
        }
    };
    let xs = pick(width, width <= 3);
    let ys = pick(height, height <= 12);
    xs.iter()
        .flat_map(|&x| ys.iter().map(move |&y| (x, y)))
        .collect()
}

fn event(kind: MouseEventKind, (column, row): (u16, u16)) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

/// 在这个界面上每一格来一遍每一种事件，每一格画一帧（下一格照新画的版面认）。
fn sweep(ui: &mut Ui, (width, height): (u16, u16)) {
    for at in spots(width, height) {
        for kind in KINDS {
            ui.app.mouse(event(kind, at));
        }
        ui.app
            .mouse(event(MouseEventKind::Up(MouseButton::Left), at));
        ui.draw();
    }
}

/// 两道题的提问抽屉开着。
fn ask(ui: &mut Ui) {
    let asked = crate::json::from_value(crate::json::json!({
        "call_id": "call_9_1",
        "questions": [
            {"header": "甲", "question": "第一道 👍🏽", "options": [{"label": "删掉"}, {"label": "保留"}]},
            {"header": "乙", "question": "第二道 e\u{301}", "options": [{"label": "新的"}, {"label": "旧的"}]},
        ],
    }))
    .expect("事件读得懂");
    ui.app
        .core(Update::Push(Push::Asking(Asking::Asked(asked))));
}

#[test]
fn no_mouse_event_crashes_a_tiny_or_huge_window() {
    let events = session(6);
    for size in SIZES {
        for page in 0..5 {
            // 第 0 种是首页（空会话）。
            let shown = if page == 0 { &events[..0] } else { &events[..] };
            let mut ui = Ui::open(shown, usize::MAX, size.0, size.1);
            match page {
                2 => {
                    ui.key(KeyCode::Char('/'));
                }
                3 => {
                    ui.app
                        .key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
                    ui.settle();
                }
                4 => {
                    ask(&mut ui);
                    ui.settle();
                }
                _ => {}
            }
            sweep(&mut ui, size);
        }
    }
}

#[test]
fn a_window_shrunk_while_the_mouse_is_held_does_not_crash_on_drag_or_release() {
    let events = session(6);
    let sizes = [
        (80, 12),
        (80, 8),
        (80, 6),
        (80, 5),
        (80, 1),
        (80, 0),
        (1, 1),
        (0, 5),
        (400, 7),
    ];
    for from in sizes {
        for to in sizes {
            // 按在正文当中、正文左上角、滚动条那一列、输入框里（照画出来的版面取）。
            let areas = Ui::open(&events, usize::MAX, from.0, from.1)
                .app
                .screen
                .areas;
            let (body, text) = (areas.body, areas.text);
            let presses = [
                (body.x + body.width / 2, body.y + body.height / 2),
                (body.x, body.y),
                (body.right().saturating_sub(1), body.y + body.height / 2),
                (text.x + text.width / 2, text.y),
            ];
            for at in presses {
                let mut ui = Ui::open(&events, usize::MAX, from.0, from.1);
                ui.app
                    .mouse(event(MouseEventKind::Down(MouseButton::Left), at));
                ui.resize(to.0, to.1);
                for there in spots(to.0, to.1) {
                    ui.app
                        .mouse(event(MouseEventKind::Drag(MouseButton::Left), there));
                }
                ui.app
                    .mouse(event(MouseEventKind::Up(MouseButton::Left), at));
                ui.draw();
            }
        }
    }
}
